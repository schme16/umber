//! Your decals: packs of decals added once and kept in the settings folder, so they're in the
//! decal picker in every project.
//!
//! Adding a pack reads every texture set in a folder (colour, opacity, normal or height,
//! roughness, metal; PNG, JPEG or TGA), crops each to where it can be seen, shrinks it to
//! [`SIDE`] pixels on its longer side and writes it back as small PNGs: the colour with its
//! opacity in alpha, then height, roughness and metal where the set had them. Height comes
//! from the normal map when there's no height map, worked out once here rather than every
//! time it's placed. Specular, packed and premultiplied maps are left out: the picker never
//! uses them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use anyhow::Result;

use crate::brush_texture::load_file_part;
use crate::texture_set::{Kind, classify, find_set};

/// Pixels on a kept decal's longer side.
pub const SIDE: u32 = 1024;
/// Opacity below this counts as clear when cropping.
const CLEAR: u8 = 4;

/// One kept decal.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Its colour map, which the rest of its set sits beside.
    pub path: PathBuf,
    pub name: String,
}

/// The decals of one pack, under the pack's name.
#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    pub name: String,
    pub dir: PathBuf,
    pub decals: Vec<Entry>,
    /// Came with Umber, rather than added by you: it can't be removed.
    pub bundled: bool,
}

pub fn dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("UMBER_DECAL_LIBRARY") {
        return Some(PathBuf::from(d));
    }
    crate::help::config_dir().map(|d| d.join("decals"))
}

/// Where the packs that come with Umber are: a `decals` folder beside the program, or the
/// source tree's `assets/decals` when it's run from there.
pub fn bundled_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("UMBER_BUNDLED_DECALS") {
        return Some(PathBuf::from(d));
    }
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("decals")));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/decals");
    beside.filter(|d| d.is_dir()).or_else(|| source.is_dir().then_some(source))
}

/// Every pack: those that came with Umber first, then yours, each by name with its decals
/// by name.
pub fn packs() -> Vec<Pack> {
    let mut all = bundled_dir().map(|d| packs_in(&d, true)).unwrap_or_default();
    let mine = dir().map(|d| packs_in(&d, false)).unwrap_or_default();
    // A pack of yours with the same name as one that came with Umber is the same pack.
    let shipped: Vec<String> = all.iter().map(|b| b.name.clone()).collect();
    all.extend(mine.into_iter().filter(|m| !shipped.contains(&m.name)));
    all
}

fn packs_in(root: &Path, bundled: bool) -> Vec<Pack> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut packs: Vec<Pack> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|dir| {
            let mut decals: Vec<Entry> = std::fs::read_dir(&dir)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .filter_map(|p| {
                    let stem = p.file_stem()?.to_str()?.strip_suffix("_colour")?.to_owned();
                    (p.extension()? == "png").then(|| Entry { name: stem.replace('_', " "), path: p })
                })
                .collect();
            decals.sort_by(|a, b| natural(&a.name).cmp(&natural(&b.name)));
            let name = dir.file_name()?.to_string_lossy().into_owned();
            (!decals.is_empty()).then_some(Pack { name, dir, decals, bundled })
        })
        .collect();
    packs.sort_by_key(|p| p.name.to_lowercase());
    packs
}

/// Sorts "Rust 2" before "Rust 10".
fn natural(s: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut num = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            if !num.is_empty() {
                out.push((std::mem::take(&mut text), num.parse().unwrap_or(0)));
                num.clear();
            }
            text.push(c);
        }
    }
    out.push((text, num.parse().unwrap_or(0)));
    out
}

/// A decal's name from its file, as a person would say it: "T_Blood_Splash_01_4K_TGA" is
/// "Blood splash 1".
pub fn tidy_name(raw: &str) -> String {
    let words: Vec<String> = raw
        .split(['_', '-', ' ', '.'])
        .filter(|w| !w.is_empty())
        .enumerate()
        .filter(|(i, w)| {
            let l = w.to_lowercase();
            // Engine prefixes, sizes, formats, the word decal itself, and date or time stamps.
            !(*i == 0 && matches!(l.as_str(), "t" | "tex" | "tx"))
                && !matches!(l.as_str(), "1k" | "2k" | "4k" | "8k" | "tga" | "png" | "jpg" | "decal" | "decals")
                && !(l.len() >= 6 && l.chars().all(|c| c.is_ascii_digit()))
        })
        .map(|(_, w)| w.to_owned())
        .collect();
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let w = match w.parse::<u64>() {
            Ok(n) => n.to_string(),
            Err(_) if i == 0 => {
                let mut c = w.chars();
                c.next().map_or(String::new(), |f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect())
            }
            Err(_) => w.to_lowercase(),
        };
        out.push(w);
    }
    if out.is_empty() { "Decal".to_owned() } else { out.join(" ") }
}

/// A pack's name from its folder: "grunge_pack" is "Grunge pack".
fn pack_name(folder: &Path) -> String {
    let raw = folder.file_name().map(|n| n.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
    let raw = raw.trim();
    let mut c = raw.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "Decals".to_owned(),
    }
}

/// How far an import has got, shared with the thread doing it.
#[derive(Clone, Default)]
pub struct Progress {
    pub done: Arc<AtomicU32>,
    pub total: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
}

/// What an import did.
#[derive(Debug, Default)]
pub struct Report {
    pub pack: String,
    pub added: usize,
    /// Sets that couldn't be read, with why.
    pub failed: Vec<(String, String)>,
    /// Bytes read and written, for the toast.
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// The colour map of every texture set under `folder` (and lone images with see-through
/// parts), each set once.
pub fn find_sets(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![folder.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = Vec::new();
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| matches!(x.to_string_lossy().to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "tga")) {
                files.push(p);
            }
        }
        files.sort();
        // The names this folder's sets share, so their other maps (specular, packed ones)
        // aren't taken for pictures of their own.
        let keys: Vec<String> = files.iter().filter(|p| find_set(p).is_some()).filter_map(|p| classify(p).map(|(_, k)| k)).collect();
        for p in files {
            match classify(&p) {
                Some((Kind::Colour, _)) if find_set(&p).is_some() => out.push(p),
                // A lone picture, not part of any set: a PNG or TGA can carry its own alpha.
                None => {
                    let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                    let tokens: Vec<&str> = stem.split(['_', '-', ' ', '.']).filter(|t| !t.is_empty()).collect();
                    if !keys.iter().any(|k| tokens.join("_").starts_with(k.as_str())) {
                        out.push(p);
                    }
                }
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// Add every set under `folder` to the library as one pack named after the folder.
pub fn import(folder: &Path, progress: &Progress) -> Result<Report> {
    let root = dir().ok_or_else(|| anyhow::anyhow!("no settings folder"))?;
    let pack = pack_name(folder);
    let out_dir = root.join(&pack);
    std::fs::create_dir_all(&out_dir)?;
    let sets = find_sets(folder);
    progress.total.store(sets.len() as u32, Ordering::Relaxed);
    // A few at a time: each holds its 4K maps while it works.
    let next = AtomicU32::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                    if i >= sets.len() || progress.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let colour = &sets[i];
                    let name = tidy_name(&set_name(colour));
                    let result = keep(colour, &out_dir, &name).map_err(|e| format!("{e:#}"));
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((name, set_bytes(colour), result));
                    progress.done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    let mut report = Report { pack, ..Default::default() };
    for (name, bytes_in, result) in results.into_inner().unwrap_or_else(|e| e.into_inner()) {
        report.bytes_in += bytes_in;
        match result {
            Ok(bytes) => {
                report.added += 1;
                report.bytes_out += bytes;
            }
            Err(e) => report.failed.push((name, e)),
        }
    }
    report.failed.sort();
    Ok(report)
}

/// The name a set's maps share ("T_Rust_Decal_02_4K_TGA"), or a lone file's own name.
fn set_name(colour: &Path) -> String {
    let stem = colour.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if find_set(colour).is_none() {
        return stem;
    }
    // classify gives the name lower-cased; keep the file's own case by cutting the colour word off.
    let tokens: Vec<&str> = stem.split(['_', '-', ' ', '.']).filter(|t| !t.is_empty()).collect();
    let kept: Vec<&str> = tokens
        .iter()
        .enumerate()
        .filter(|(i, t)| {
            let l = t.to_lowercase();
            let colour_word = matches!(l.as_str(), "color" | "colour" | "albedo" | "basecolor" | "basecolour" | "diffuse" | "diff" | "col");
            let base = l == "base" && tokens.get(i + 1).is_some_and(|n| matches!(n.to_lowercase().as_str(), "color" | "colour"));
            !colour_word && !base
        })
        .map(|(_, t)| *t)
        .collect();
    kept.join("_")
}

fn set_bytes(colour: &Path) -> u64 {
    let Some(dir) = colour.parent() else { return 0 };
    let Some((_, key)) = classify(colour) else { return std::fs::metadata(colour).map_or(0, |m| m.len()) };
    std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .filter(|e| classify(&e.path()).is_some_and(|(_, k)| k == key) || e.path().file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase().starts_with(&key)))
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Read, crop, shrink and write one decal. Returns the bytes written.
fn keep(colour: &Path, out_dir: &Path, name: &str) -> Result<u64> {
    let region = seen(colour)?.ok_or_else(|| anyhow::anyhow!("it's see-through all over"))?;
    let px = load_file_part(colour, Some(SIDE), Some(region))?;
    let file = name.replace(' ', "_");
    let mut written = 0;
    let mut save = |suffix: &str, img: image::DynamicImage| -> Result<()> {
        let path = out_dir.join(format!("{file}_{suffix}.png"));
        // The smallest PNGs the encoder makes: they're written once and shipped.
        let mut bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new_with_quality(&mut bytes, image::codecs::png::CompressionType::Best, image::codecs::png::FilterType::Adaptive);
        img.write_with_encoder(encoder)?;
        std::fs::write(&path, bytes)?;
        written += std::fs::metadata(&path)?.len();
        Ok(())
    };
    let (w, h) = (px.colour.width, px.colour.height);
    save("colour", image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, px.colour.rgba.clone()).expect("sized")))?;
    let channel = |c: usize| image::GrayImage::from_raw(w, h, px.height.rgba.chunks_exact(4).map(|v| v[c]).collect()).expect("sized");
    if px.found.iter().any(|f| f.starts_with("height")) {
        save("height", image::DynamicImage::ImageLuma8(channel(0)))?;
    }
    if px.rough_map {
        save("roughness", image::DynamicImage::ImageLuma8(channel(1)))?;
    }
    if px.metal_map && px.height.rgba.chunks_exact(4).any(|v| v[2] > 8) {
        save("metallic", image::DynamicImage::ImageLuma8(channel(2)))?;
    }
    Ok(written)
}

/// The part of a set that can be seen (left, top, right, bottom, 0 to 1), with a little
/// margin so soft edges aren't clipped; `None` when none of it can. Worked out from the
/// opacity map (or the colour's own alpha) at a small size.
fn seen(colour: &Path) -> Result<Option<[f32; 4]>> {
    const LOOK: u32 = 512;
    let set = find_set(colour);
    let alpha_from = set.as_ref().and_then(|s| s.opacity.clone());
    let img = image::open(alpha_from.as_deref().unwrap_or(colour))?;
    let small = img.resize_exact(LOOK, LOOK, image::imageops::FilterType::Triangle);
    let a: Vec<u8> = match alpha_from {
        Some(_) => small.to_luma8().into_raw(),
        None => small.to_rgba8().pixels().map(|p| p.0[3]).collect(),
    };
    let (mut x0, mut y0, mut x1, mut y1) = (LOOK, LOOK, 0, 0);
    for y in 0..LOOK {
        for x in 0..LOOK {
            if a[(y * LOOK + x) as usize] > CLEAR {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return Ok(None);
    }
    let m = 4.0 / LOOK as f32;
    let f = |v: u32| v as f32 / LOOK as f32;
    Ok(Some([(f(x0) - m).max(0.0), (f(y0) - m).max(0.0), (f(x1) + m).min(1.0), (f(y1) + m).min(1.0)]))
}

/// Take a pack out of the library.
pub fn remove_pack(pack: &Pack) -> Result<()> {
    std::fs::remove_dir_all(&pack.dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_like_words() {
        assert_eq!(tidy_name("T_Blood_Splash_01_4K_TGA"), "Blood splash 1");
        assert_eq!(tidy_name("T_Rust_Decal_02_4K_TGA"), "Rust 2");
        assert_eq!(tidy_name("T_Graffiti_04_4K_TGA_20251007_235603"), "Graffiti 4");
        assert_eq!(tidy_name("decals"), "Decal");
        assert_eq!(pack_name(Path::new("/x/decals")), "Decals");
        assert_eq!(pack_name(Path::new("/x/grunge_pack")), "Grunge pack");
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["Rust 10", "Rust 2", "Blood 1"];
        v.sort_by(|a, b| natural(a).cmp(&natural(b)));
        assert_eq!(v, ["Blood 1", "Rust 2", "Rust 10"]);
    }

    /// A tiny set on disk (colour, opacity, roughness) goes in cropped, with alpha from the
    /// opacity map and its roughness kept.
    #[test]
    fn imports_a_set() {
        let tmp = std::env::temp_dir().join(format!("umber-decal-test-{}", std::process::id()));
        let src = tmp.join("Grunge");
        let lib = tmp.join("library");
        std::fs::create_dir_all(&src).unwrap();
        let (w, h) = (64u32, 32u32);
        image::RgbImage::from_pixel(w, h, image::Rgb([200, 40, 30])).save(src.join("T_Splat_01_4K_TGA_BaseColor.tga")).unwrap();
        let mut op = image::GrayImage::new(w, h);
        for y in 10..20 {
            for x in 20..40 {
                op.put_pixel(x, y, image::Luma([255]));
            }
        }
        op.save(src.join("T_Splat_01_4K_TGA_opacity.tga")).unwrap();
        image::GrayImage::from_pixel(w, h, image::Luma([30])).save(src.join("T_Splat_01_4K_TGA_Roughness.tga")).unwrap();
        image::GrayImage::from_pixel(w, h, image::Luma([79])).save(src.join("T_Splat_01_4K_TGA_Specular.tga")).unwrap();
        // SAFETY: tests that read UMBER_DECAL_LIBRARY run in this one test only.
        unsafe {
            std::env::set_var("UMBER_DECAL_LIBRARY", &lib);
            std::env::set_var("UMBER_BUNDLED_DECALS", tmp.join("none"));
        }
        let report = import(&src, &Progress::default()).unwrap();
        assert_eq!((report.pack.as_str(), report.added, report.failed.len()), ("Grunge", 1, 0));
        let packs = packs();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].decals[0].name, "Splat 1");
        let colour = image::open(&packs[0].decals[0].path).unwrap().to_rgba8();
        // 20 x 10 seen, plus a 1 px margin each side.
        assert_eq!(colour.dimensions(), (22, 12));
        assert_eq!(colour.get_pixel(11, 6).0, [200, 40, 30, 255]);
        assert_eq!(colour.get_pixel(0, 0).0[3], 0);
        let dir = &packs[0].dir;
        assert!(dir.join("Splat_1_roughness.png").exists());
        assert!(!dir.join("Splat_1_metallic.png").exists());
        std::fs::remove_dir_all(&tmp).ok();
    }
}
