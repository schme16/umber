//! Talking to other programs about the model. Two things live here: the open model's file,
//! watched so Umber can offer to update the model when it changes on disk, and the folder
//! Blender's "Send to Umber" add-on (tools/blender) leaves its sends in, so a running Umber
//! opens or updates the model without anyone touching its window.
//!
//! A send is a small JSON file dropped in `<config folder>/bridge/inbox`: `{"file": "/path/to/model.glb",
//! "mode": "auto"}`. Mode `open` always opens it, `update` runs Update model on the open one, and `auto`
//! (the default) updates when that file is the one open and opens it otherwise. While Umber runs,
//! `<config folder>/bridge/umber.pid` holds its process number, which is how a sender knows
//! one is there to hear it.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result};
use notify::{RecursiveMode, Watcher};

/// How long a file stays quiet before it counts as saved: Blender and others write a model in
/// several steps, and Update model should read the finished one.
const SETTLE: Duration = Duration::from_millis(700);
/// How often a file is looked at when the system can't tell us it changed.
const LOOK: Duration = Duration::from_secs(2);

/// What a file looked like: when it was last written and how long it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp { modified: meta.modified().ok(), len: meta.len() })
}

/// Watches the file the open model was read from.
pub struct ModelWatch {
    path: PathBuf,
    watcher: Option<notify::RecommendedWatcher>,
    events: mpsc::Receiver<()>,
    /// The file as it was when the model was read, or last said yes or no to.
    seen: Option<Stamp>,
    /// When the file last stirred, while it's still settling.
    stirred: Option<Instant>,
    last_look: Instant,
    changed: bool,
}

impl ModelWatch {
    /// Start watching `path`; `ctx` is woken when the file stirs, so an idle window still shows the banner.
    pub fn new(ctx: &egui::Context, path: &Path) -> Self {
        let (tx, events) = mpsc::channel();
        let name = path.file_name().map(|n| n.to_owned());
        let ctx = ctx.clone();
        let watcher = path.parent().filter(|p| p.is_dir()).and_then(|dir| {
            let mut w = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                // Saving through a temporary file and renaming it names the real file in the event too.
                if let Ok(e) = event
                    && !e.kind.is_access()
                    && e.paths.iter().any(|p| p.file_name().map(|n| n.to_owned()) == name)
                {
                    let _ = tx.send(());
                    ctx.request_repaint();
                }
            })
            .ok()?;
            w.watch(dir, RecursiveMode::NonRecursive).ok()?;
            Some(w)
        });
        Self { path: path.to_owned(), watcher, events, seen: stamp(path), stirred: None, last_look: Instant::now(), changed: false }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file has changed since the model was read (or since it was last answered).
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// The model is up to date with the file as it is now, or the change was waved away.
    pub fn acknowledge(&mut self) {
        self.seen = stamp(&self.path);
        self.changed = false;
        self.stirred = None;
    }

    /// Take in what the watcher heard; a change counts once the file's been quiet a moment.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while self.events.try_recv().is_ok() {
            self.stirred = Some(Instant::now());
        }
        if self.watcher.is_none() {
            // Nothing to listen with (a network drive, say): look now and then instead.
            if self.last_look.elapsed() >= LOOK {
                self.last_look = Instant::now();
                self.stirred = Some(Instant::now() - SETTLE);
            }
            ctx.request_repaint_after(LOOK);
        }
        let Some(at) = self.stirred else { return };
        let wait = SETTLE.saturating_sub(at.elapsed());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        self.stirred = None;
        let now = stamp(&self.path);
        if now.is_some() && now != self.seen {
            self.changed = true;
        }
    }
}

// ---------------------------------------------------------------- sends from other programs

/// What a send asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Update the open model if this file is the one open, otherwise open it.
    #[default]
    Auto,
    Open,
    Update,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Open => "open",
            Mode::Update => "update",
        }
    }

    fn of(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "open" => Mode::Open,
            "update" => Mode::Update,
            _ => Mode::Auto,
        }
    }
}

pub struct Request {
    pub file: PathBuf,
    pub mode: Mode,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Wire {
    file: String,
    #[serde(default)]
    mode: String,
}

/// Where sends are left for a running Umber.
pub fn folder() -> Option<PathBuf> {
    crate::help::config_dir().map(|d| d.join("bridge"))
}

fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        Path::new("/proc").join(pid.to_string()).exists()
    } else if cfg!(unix) {
        std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
    } else {
        // Nothing cheap to ask on Windows; a Umber that crashed leaves a send unanswered.
        true
    }
}

/// Whether an Umber is running that would hear a send in `folder`.
fn listening(folder: &Path) -> bool {
    std::fs::read_to_string(folder.join("umber.pid")).ok().and_then(|t| t.trim().parse::<u32>().ok()).is_some_and(alive)
}

/// Leave `file` for a running Umber to open or update. `Ok(false)` when none is running (nothing is left).
pub fn send(file: &Path, mode: Mode) -> Result<bool> {
    send_in(&folder().context("Umber has no folder for settings here")?, file, mode)
}

fn send_in(folder: &Path, file: &Path, mode: Mode) -> Result<bool> {
    if !listening(folder) {
        return Ok(false);
    }
    let file = std::fs::canonicalize(file).with_context(|| format!("{} isn't there", file.display()))?;
    let inbox = folder.join("inbox");
    std::fs::create_dir_all(&inbox)?;
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    // The counter keeps two sends in the same millisecond apart.
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!("{stamp}-{}-{:04}", std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 10000);
    let wire = Wire { file: file.to_string_lossy().into_owned(), mode: mode.name().to_owned() };
    // Written under another name and renamed, so Umber never reads half of it.
    let tmp = inbox.join(format!("{name}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&wire)?)?;
    std::fs::rename(&tmp, inbox.join(format!("{name}.json")))?;
    Ok(true)
}

/// A running Umber's end: the inbox, watched, and the pid file that says it's listening.
pub struct Bridge {
    folder: PathBuf,
    inbox: PathBuf,
    _watcher: Option<notify::RecommendedWatcher>,
    events: mpsc::Receiver<()>,
    /// Look in the inbox once at the start, for what was left while Umber wasn't running.
    first: bool,
}

impl Bridge {
    pub fn start(ctx: &egui::Context) -> Option<Self> {
        Self::start_in(ctx, folder()?)
    }

    fn start_in(ctx: &egui::Context, folder: PathBuf) -> Option<Self> {
        let inbox = folder.join("inbox");
        std::fs::create_dir_all(&inbox).ok()?;
        std::fs::write(folder.join("umber.pid"), std::process::id().to_string()).ok()?;
        let (tx, events) = mpsc::channel();
        let ctx = ctx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|e| !e.kind.is_access()) {
                let _ = tx.send(());
                ctx.request_repaint();
            }
        })
        .ok()
        .and_then(|mut w| w.watch(&inbox, RecursiveMode::NonRecursive).ok().map(|()| w));
        Some(Self { folder, inbox, _watcher: watcher, events, first: true })
    }

    /// What's been sent since last asked, oldest first. Each file is taken out of the inbox.
    pub fn poll(&mut self) -> Vec<Request> {
        let mut heard = std::mem::take(&mut self.first);
        while self.events.try_recv().is_ok() {
            heard = true;
        }
        if !heard {
            return Vec::new();
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.inbox)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        files
            .into_iter()
            .filter_map(|p| {
                let text = std::fs::read_to_string(&p).ok();
                let _ = std::fs::remove_file(&p);
                let wire: Wire = serde_json::from_str(&text?).ok()?;
                Some(Request { file: PathBuf::from(wire.file), mode: Mode::of(&wire.mode) })
            })
            .collect()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let pid = self.folder.join("umber.pid");
        // Another Umber may have started since and taken the file over.
        if std::fs::read_to_string(&pid).is_ok_and(|t| t.trim() == std::process::id().to_string()) {
            let _ = std::fs::remove_file(pid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-bridge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Poll until `done` or five seconds pass.
    fn wait(mut done: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn a_changed_model_file_is_noticed_once_it_settles() {
        let dir = temp("watch");
        let file = dir.join("model.glb");
        std::fs::write(&file, b"first").unwrap();
        let ctx = egui::Context::default();
        let mut watch = ModelWatch::new(&ctx, &file);
        watch.poll(&ctx);
        assert!(!watch.changed(), "nothing has happened yet");
        // Another file in the same folder isn't the model.
        std::fs::write(dir.join("other.txt"), b"x").unwrap();
        std::thread::sleep(Duration::from_millis(900));
        watch.poll(&ctx);
        assert!(!watch.changed());
        std::fs::write(&file, b"second, and longer").unwrap();
        assert!(wait(|| {
            watch.poll(&ctx);
            watch.changed()
        }));
        watch.acknowledge();
        assert!(!watch.changed());
        // Saved through a temporary file and a rename, as Blender does.
        std::fs::write(dir.join("model.tmp"), b"third version of it").unwrap();
        std::fs::rename(dir.join("model.tmp"), &file).unwrap();
        assert!(wait(|| {
            watch.poll(&ctx);
            watch.changed()
        }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_send_reaches_a_listening_umber_and_only_then() {
        let folder = temp("send");
        let model = folder.join("hero.glb");
        std::fs::write(&model, b"glb").unwrap();
        assert!(!send_in(&folder, &model, Mode::Auto).unwrap(), "nobody is listening, and nothing is left behind");
        assert!(!folder.join("inbox").exists());

        let ctx = egui::Context::default();
        let mut bridge = Bridge::start_in(&ctx, folder.clone()).expect("starts");
        assert!(bridge.poll().is_empty());
        assert!(send_in(&folder, &model, Mode::Update).unwrap());
        assert!(send_in(&folder, &model, Mode::Open).unwrap());
        let mut got = Vec::new();
        assert!(wait(|| {
            got.extend(bridge.poll());
            got.len() >= 2
        }));
        assert_eq!(got[0].mode, Mode::Update);
        assert_eq!(got[1].mode, Mode::Open);
        assert_eq!(got[0].file, std::fs::canonicalize(&model).unwrap());
        assert!(bridge.poll().is_empty(), "each send is heard once");
        drop(bridge);
        assert!(!folder.join("umber.pid").exists(), "and it stops listening when it closes");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn sends_left_while_umber_was_closed_are_heard_when_it_opens() {
        let folder = temp("late");
        std::fs::create_dir_all(folder.join("inbox")).unwrap();
        std::fs::write(folder.join("inbox/1-1.json"), br#"{"file": "/models/a.glb"}"#).unwrap();
        std::fs::write(folder.join("inbox/2-1.json"), b"not json").unwrap();
        let ctx = egui::Context::default();
        let mut bridge = Bridge::start_in(&ctx, folder.clone()).unwrap();
        let got = bridge.poll();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].file, PathBuf::from("/models/a.glb"));
        assert_eq!(got[0].mode, Mode::Auto);
        let _ = std::fs::remove_dir_all(folder);
    }
}
