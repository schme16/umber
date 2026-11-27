//! Pictures kept on disk between sessions, so what takes a while to draw (the starter
//! materials, their balls on the shelf) is drawn once rather than every time Umber starts.
//!
//! Everything lives under a folder named for a hash of the code that draws it, worked out when
//! Umber is built: change how a material or the preview is drawn and the old pictures are
//! simply never looked at again (and [`sweep`] clears them away).

use std::path::{Path, PathBuf};

/// FNV-1a, usable at compile time.
const fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x100000001b3);
        i += 1;
    }
    h
}

/// The code that decides what a cached picture looks like.
const CODE: u64 = {
    let h = fnv(0xcbf29ce484222325, env!("CARGO_PKG_VERSION").as_bytes());
    let h = fnv(h, include_bytes!("materials.rs"));
    let h = fnv(h, include_bytes!("brush_texture.rs"));
    let h = fnv(h, include_bytes!("renderer.rs"));
    let h = fnv(h, include_bytes!("ibl.rs"));
    let h = fnv(h, include_bytes!("shaders/viewport.wgsl"));
    let h = fnv(h, include_bytes!("shaders/live_view.wgsl"));
    fnv(h, include_bytes!("shaders/prefilter.wgsl"))
};

fn root() -> Option<PathBuf> {
    crate::material_maker::cache_dir().map(|d| d.join("pictures"))
}

/// The folder for this build's pictures.
fn dir() -> Option<PathBuf> {
    // Tests draw what they need and leave the real cache alone.
    if cfg!(test) {
        return None;
    }
    root().map(|r| r.join(format!("{CODE:016x}")))
}

/// A short stable name for `key`, for a file name.
pub fn name(key: &str) -> String {
    format!("{:016x}", fnv(0xcbf29ce484222325, key.as_bytes()))
}

/// What a file says about itself for a key: its path, length and when it changed, so a
/// picture lit by an environment is drawn again if that file changes.
pub fn file_key(path: &Path) -> String {
    let meta = std::fs::metadata(path).ok();
    let len = meta.as_ref().map_or(0, |m| m.len());
    let modified = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    format!("{}:{len}:{modified}", path.display())
}

/// The picture kept for `key`, if there is one.
pub fn load(key: &str) -> Option<image::RgbaImage> {
    let path = dir()?.join(format!("{}.png", name(key)));
    let bytes = std::fs::read(path).ok()?;
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok().map(|i| i.into_rgba8())
}

/// Whether a picture is kept for `key`, without reading it.
pub fn has(key: &str) -> bool {
    dir().is_some_and(|d| d.join(format!("{}.png", name(key))).is_file())
}

/// Keep `img` for `key`. Written under a temporary name and renamed, so a picture is never
/// read half written; failing to keep one only means drawing it again next time.
pub fn store(key: &str, img: &image::RgbaImage) {
    let Some(dir) = dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(format!("{}.png", name(key)));
    let tmp = dir.join(format!("{}.{}.part", name(key), std::process::id()));
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(&mut bytes, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive);
    use image::ImageEncoder;
    if encoder.write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8).is_ok()
        && std::fs::write(&tmp, bytes).is_ok()
        && std::fs::rename(&tmp, &path).is_err()
    {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Clear away pictures from other builds, on a worker so start-up doesn't wait for it.
pub fn sweep() {
    std::thread::spawn(|| {
        let (Some(root), Some(keep)) = (root(), dir()) else { return };
        let Ok(entries) = std::fs::read_dir(&root) else { return };
        for e in entries.flatten() {
            if e.path() != keep {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_stable_and_differ() {
        assert_eq!(name("Steel"), name("Steel"));
        assert_ne!(name("Steel"), name("Gold"));
        assert_eq!(name("x").len(), 16);
    }
}
