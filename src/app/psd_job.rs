//! Photoshop files from the app: write the selected material's layers out, or bring a file's
//! layers in. Both run on a worker, since a 4K layer is 64 MB of pixels to read back or
//! unpack. The file format is in [`crate::psd`], and how it meets Umber's layers in
//! [`crate::psd_stack`].
//!
//! `UMBER_PSD_EXPORT` (a file) and `UMBER_PSD_IMPORT` (a file) preset the dialogs, which
//! would otherwise open on the real desktop during captures and tests.

use super::*;
use crate::psd;
use crate::psd_stack::{self, Map, Prepared};

/// A Photoshop file being written or read.
pub struct PsdJob {
    what: PsdWork,
}

enum PsdWork {
    Export { file: PathBuf, layers: usize, notes: Vec<String>, result: mpsc::Receiver<anyhow::Result<()>> },
    Import { set: usize, size: u32, map: Map, result: mpsc::Receiver<anyhow::Result<(Vec<Prepared>, Vec<String>)>> },
}

/// A name that's safe in a file name.
fn file_word(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') { c } else { '-' }).collect();
    let cleaned = cleaned.trim().trim_matches('-').replace(' ', "-").to_lowercase();
    if cleaned.is_empty() { "material".into() } else { cleaned }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl UmberApp {
    /// Why a Photoshop command can't run now, if it can't.
    pub(super) fn psd_unavailable(&self, import: bool) -> Option<String> {
        if self.mesh.is_none() {
            return Some("Open a model first".into());
        }
        if self.psd_job.is_some() {
            return Some("Already working on a Photoshop file".into());
        }
        if !import && !self.sets.get(self.active_set).is_some_and(|s| s.layers.iter().any(|l| !matches!(l.kind, LayerKind::Filter(_)))) {
            return Some("This material has no layers to write yet".into());
        }
        if self.sets.get(self.active_set).is_none() {
            return Some("Pick a material first".into());
        }
        None
    }

    pub(super) fn export_psd(&mut self, map: Map) {
        if self.psd_unavailable(false).is_some() {
            return;
        }
        let Some(mesh) = &self.mesh else { return };
        let stem = Path::new(&mesh.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| mesh.name.clone());
        let set = &self.sets[self.active_set];
        let name = format!("{}-{}-{}.psd", file_word(&stem), file_word(&set.name), map.name());
        let preset = std::env::var_os("UMBER_PSD_EXPORT").map(PathBuf::from);
        let picked = preset.or_else(|| {
            let mut dialog = self.dialog().set_title(format!("Write {}'s {} layers as a Photoshop file", set.name, map.name())).set_file_name(&name).add_filter("Photoshop files", &["psd"]);
            if let Some(dir) = self.maps_dir.clone().or_else(|| self.start_folder()) {
                dialog = dialog.set_directory(dir);
            }
            dialog.save_file()
        });
        let Some(mut file) = picked else { return };
        if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("psd")) {
            let mut os = file.into_os_string();
            os.push(".psd");
            file = PathBuf::from(os);
        }
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let set = &mut self.sets[self.active_set];
        // The flattened picture in the file is the finished map, so it has to be up to date.
        self.compositor.update(device, queue, set);
        let (items, notes) = psd_stack::items(&set.layers);
        let layers = items.iter().filter(|i| !matches!(i.body, psd_stack::Body::GroupEnd | psd_stack::Body::Group { .. })).count();
        let (textures, size) = (set.maps(), set.size);
        let (device, queue) = (self.rs.device.clone(), self.rs.queue.clone());
        let (tx, rx) = mpsc::channel();
        let target = file.clone();
        std::thread::spawn(move || {
            let flat = psd_stack::flatten(&device, &queue, &textures, map);
            let _ = tx.send(psd_stack::write_file(&device, &queue, &target, size, map, &items, &flat));
        });
        self.toast = Some((format!("Writing {} to {}…", plural(layers, "layer", "layers"), home_relative(&file)), self.now));
        self.psd_job = Some(PsdJob { what: PsdWork::Export { file, layers, notes, result: rx } });
    }

    pub(super) fn import_psd(&mut self, map: Map) {
        if self.psd_unavailable(true).is_some() {
            return;
        }
        let preset = std::env::var_os("UMBER_PSD_IMPORT").map(PathBuf::from);
        let picked = preset.or_else(|| {
            let mut dialog = self.dialog().set_title(format!("Add a Photoshop file's layers to the {}", map.name())).add_filter("Photoshop files", &["psd"]);
            if let Some(dir) = self.maps_dir.clone().or_else(|| self.start_folder()) {
                dialog = dialog.set_directory(dir);
            }
            dialog.pick_file()
        });
        let Some(file) = picked else { return };
        let set = self.active_set;
        let size = self.sets[set].size;
        let (device, queue) = (self.rs.device.clone(), self.rs.queue.clone());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let made = std::fs::read(&file)
                .map_err(|e| anyhow::anyhow!("Couldn't open {}: {e}", file.display()))
                .and_then(psd::read)
                .and_then(|psd| psd_stack::prepare(&device, &queue, &psd, map, size));
            let _ = tx.send(made);
        });
        self.toast = Some(("Reading the Photoshop file…".into(), self.now));
        self.psd_job = Some(PsdJob { what: PsdWork::Import { set, size, map, result: rx } });
    }

    pub(super) fn poll_psd(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.psd_job else { return };
        enum Done {
            Wrote(anyhow::Result<()>),
            Read(anyhow::Result<(Vec<Prepared>, Vec<String>)>),
        }
        let done = match &job.what {
            PsdWork::Export { result, .. } => result.try_recv().map(Done::Wrote),
            PsdWork::Import { result, .. } => result.try_recv().map(Done::Read),
        };
        let done = match done {
            Ok(done) => done,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                let stopped = anyhow::anyhow!("The Photoshop file stopped unexpectedly");
                match &job.what {
                    PsdWork::Export { .. } => Done::Wrote(Err(stopped)),
                    PsdWork::Import { .. } => Done::Read(Err(stopped)),
                }
            }
        };
        let job = self.psd_job.take().expect("checked above");
        let text = match (job.what, done) {
            (PsdWork::Export { file, layers, notes, .. }, Done::Wrote(outcome)) => match outcome {
                Ok(()) => {
                    let mut text = format!("Wrote {} to {}.", plural(layers, "layer", "layers"), home_relative(&file));
                    for n in notes {
                        text.push(' ');
                        text.push_str(&n);
                    }
                    text
                }
                Err(e) => {
                    log::error!("{e:#}");
                    format!("{e:#}")
                }
            },
            (PsdWork::Import { set, size, map, .. }, Done::Read(outcome)) => match outcome {
                Ok((layers, notes)) => self.add_psd_layers(set, size, map, layers, notes),
                Err(e) => {
                    log::error!("{e:#}");
                    format!("{e:#}")
                }
            },
            _ => return,
        };
        self.toast = Some((text, self.now));
    }

    /// Put a file's layers on top of the material's stack, as one step to undo.
    fn add_psd_layers(&mut self, set: usize, size: u32, map: Map, layers: Vec<Prepared>, notes: Vec<String>) -> String {
        if self.sets.get(set).is_none_or(|s| s.size != size) {
            return "The material changed while its layers were coming in, so they weren't added. Try again.".into();
        }
        if layers.is_empty() {
            return format!("The file had no layers to bring in.{}", notes.iter().fold(String::new(), |a, n| a + " " + n));
        }
        self.history.record_stack_changes(&mut self.sets);
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let count = layers.iter().filter(|l| !l.is_folder()).count();
        let s = &mut self.sets[set];
        for l in layers {
            s.layers.push(l.into_layer(device, queue, size));
        }
        s.selected = s.layers.len() - 1;
        self.active_set = set;
        self.workspace = Workspace::Paint;
        let mut text = format!("Added {} to the {}, on top of the stack; Ctrl+Z takes them back.", plural(count, "layer", "layers"), map.name());
        for n in notes {
            text.push(' ');
            text.push_str(&n);
        }
        text
    }
}
