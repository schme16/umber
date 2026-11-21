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
    std::fs::create_dir_all(out)?;
    let stem = ptex.file_stem().context("the file has no name")?.to_string_lossy().into_owned();
    let tres = out.join(format!("{stem}.tres"));
    let _ = std::fs::remove_file(&tres);
    let mut cmd = Command::new(program);
    // Its window, if one opens, out of sight and small.
    cmd.args(["--position", "-20000,-20000", "--resolution", "64x64"]);
    if let Ok(extra) = std::env::var("UMBER_MATERIAL_MAKER_ARGS") {
        cmd.args(extra.split_whitespace());
    }
    cmd.arg("--export").args(["-t", "Godot/Godot 4 ORM", "-o"]).arg(out).args(["--size", &size.to_string()]).arg(ptex);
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
