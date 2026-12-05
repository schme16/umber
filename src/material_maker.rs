//! Material Maker (github.com/RodZill4/material-maker, MIT): its `.ptex` materials come in by
//! having Material Maker itself draw them to texture maps (its own command-line export, to the
//! Godot 4 ORM layout Umber reads), and maps it has already exported come in as they are.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

pub const EXTENSION: &str = "ptex";

pub fn is_ptex(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Material Maker's program: `remembered` (picked once by you), `UMBER_MATERIAL_MAKER`, or one
/// on the PATH.
pub fn find(remembered: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("UMBER_MATERIAL_MAKER").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Some(p) = remembered.filter(|p| p.is_file()) {
        return Some(p.to_owned());
    }
    let names = if cfg!(windows) { &["material_maker.exe", "Material Maker.exe"][..] } else { &["material_maker", "material-maker", "material_maker.x86_64"][..] };
    std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file()))
}

/// Have Material Maker draw `ptex` to maps at `size` px in `out`. Returns the maps it wrote.
/// It's watched rather than waited on: once it has written the material file it writes last
/// and the maps have stopped growing, it's done (and is closed, should it linger).
pub fn export(program: &Path, ptex: &Path, out: &Path, size: u32) -> Result<Vec<PathBuf>> {
    let stem = ptex.file_stem().context("the file has no name")?.to_string_lossy().into_owned();
    export_named(program, &ptex.to_string_lossy(), &stem, out, size)
}

/// [`export`] of `what` (a file, or `website:<id>`), whose maps are named after `stem`.
fn export_named(program: &Path, what: &str, stem: &str, out: &Path, size: u32) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out)?;
    let stem = stem.to_owned();
    let tres = out.join(format!("{stem}.tres"));
    let _ = std::fs::remove_file(&tres);
    let mut cmd = Command::new(program);
    // Its window, if one opens, out of sight and small.
    cmd.args(["--position", "-20000,-20000", "--resolution", "64x64"]);
    if let Ok(extra) = std::env::var("UMBER_MATERIAL_MAKER_ARGS") {
        cmd.args(extra.split_whitespace());
    }
    cmd.arg("--export").args(["-t", "Godot/Godot 4 ORM", "-o"]).arg(out).args(["--size", &size.to_string()]).arg(what);
    if let Some(dir) = program.parent() {
        cmd.current_dir(dir);
    }
    let mut child = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn().with_context(|| format!("couldn't start {}", program.display()))?;
    let started = Instant::now();
    let maps = || -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(out)
            .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "png") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&stem))).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    let sizes = |v: &[PathBuf]| v.iter().map(|p| std::fs::metadata(p).map_or(0, |m| m.len())).collect::<Vec<u64>>();
    let mut last = (Vec::new(), Instant::now());
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let exited = child.try_wait()?.is_some();
        let found = maps();
        let now = sizes(&found);
        if now != last.0 {
            last = (now, Instant::now());
        }
        let settled = tres.exists() && !found.is_empty() && last.1.elapsed() > Duration::from_millis(800);
        if settled || exited {
            let _ = child.kill();
            let _ = child.wait();
            if found.is_empty() {
                bail!("Material Maker didn't write any maps for it");
            }
            return Ok(found);
        }
        if started.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            bail!("Material Maker took more than three minutes, so it was stopped");
        }
    }
}

/// The colour map among a set of maps (`_albedo`, `_basecolor`...), which names the set.
pub fn colour_map(maps: &[PathBuf]) -> Option<PathBuf> {
    maps.iter().find(|p| matches!(crate::texture_set::classify(p), Some((crate::texture_set::Kind::Colour, _)))).cloned()
}

/// A material's name from its file: "rusted_metal" is "Rusted metal".
pub fn tidy_name(path: &Path) -> String {
    let raw = path.file_stem().map(|s| s.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
    let raw = raw.trim();
    let mut c = raw.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "Material Maker material".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With Material Maker at UMBER_MATERIAL_MAKER (and UMBER_MATERIAL_MAKER_ARGS for a hidden
    /// display: `--gpu-index 1`), one of its examples comes out as maps Umber reads as a set.
    #[test]
    #[ignore]
    fn exports_an_example() {
        let Some(mm) = find(None) else { return };
        let ptex = mm.parent().unwrap().join("examples/rusted_metal.ptex");
        let out = std::env::temp_dir().join(format!("umber-mm-test-{}", std::process::id()));
        let maps = export(&mm, &ptex, &out, 512).unwrap();
        let colour = colour_map(&maps).expect("a colour map");
        let px = crate::brush_texture::load_file(&colour).unwrap();
        assert!(px.rough_map && px.metal_map, "{:?}", px.found);
        std::fs::remove_dir_all(&out).ok();
    }

    #[test]
    fn names() {
        assert_eq!(tidy_name(Path::new("/x/rusted_metal.ptex")), "Rusted metal");
        assert!(is_ptex(Path::new("a.PTEX")));
    }
}

// ---------------------------------------------------------------- the online library

/// Material Maker's website, where people share materials.
pub const WEBSITE: &str = "https://www.materialmaker.org";

/// A material shared on Material Maker's website.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Online {
    pub id: u32,
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: u32,
    #[serde(default)]
    pub author: String,
    /// "CC0", "CC-BY" or "CC-BY-SA".
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: String,
}

impl Online {
    /// What the licence asks of you, in a few words.
    pub fn licence_note(&self) -> &'static str {
        match self.license.as_str() {
            "CC0" => "free to use for anything, no credit needed",
            "CC-BY" => "free to use; credit the author where you ship it",
            "CC-BY-SA" => "credit the author, and share what you make from it the same way",
            _ => "see its page on materialmaker.org",
        }
    }
}

/// Where downloads are kept between sessions.
pub fn cache_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("UMBER_CACHE_DIR") {
        return Some(PathBuf::from(d));
    }
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Umber").join("cache"));
    }
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches/Umber"));
    }
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache"))).map(|d| d.join("umber"))
}

/// Fetch `url` to `to` with curl (on Linux and macOS, and Windows 10 onwards).
fn fetch(url: &str, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = to.with_extension("part");
    let ok = Command::new("curl")
        .args(["-sfL", "--max-time", "30", "-A", "Umber", "-o"])
        .arg(&tmp)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("couldn't run curl to fetch it")?
        .success();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        bail!("couldn't reach materialmaker.org");
    }
    std::fs::rename(&tmp, to)?;
    Ok(())
}

/// The shared materials, newest first; fetched again once a day.
pub fn library() -> Result<Vec<Online>> {
    let cache = cache_dir().context("no cache folder")?.join("material-maker").join("materials.json");
    let fresh = std::fs::metadata(&cache).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(24 * 3600)));
    if !fresh {
        // Offline with an old list beats no list.
        if let Err(e) = fetch(&format!("{WEBSITE}/api/getMaterials"), &cache)
            && !cache.exists()
        {
            return Err(e);
        }
    }
    let mut all: Vec<Online> = serde_json::from_slice(&std::fs::read(&cache)?).context("the list from materialmaker.org didn't make sense")?;
    all.retain(|m| m.kind == 0);
    all.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(all)
}

/// A shared material's thumbnail, fetched once and kept.
pub fn thumbnail(id: u32) -> Result<PathBuf> {
    let path = cache_dir().context("no cache folder")?.join("material-maker").join(format!("material_{id}.webp"));
    if !path.exists() {
        fetch(&format!("{WEBSITE}/data/materials/material_{id}.webp"), &path)?;
    }
    Ok(path)
}

/// Have Material Maker draw shared material `id` to maps in `out` (it fetches it itself).
pub fn export_online(program: &Path, id: u32, out: &Path, size: u32) -> Result<Vec<PathBuf>> {
    export_named(program, &format!("website:{id}"), &format!("website_{id}"), out, size)
}
