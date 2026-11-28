//! Fonts for lettering: any font installed on the computer, or a font file (.ttf, .otf, .ttc,
//! .woff or .woff2), set with its shaping, ligatures and fallbacks (so an emoji in a line of
//! text comes out in colour from whichever font has it, and scripts that need joining or
//! reordering come out right). cosmic-text does the layout and the drawing, over fontdb's
//! list of what's installed; WOFF files are unpacked to plain font data by wuff.
//!
//! A font file's bytes are kept in the project (see [`keep`] and [`restore`]), once per font
//! however many pieces of text use it, so lettering stays editable when the file moves, or the
//! project is opened on another computer. A project's own copy is used before the file at the
//! path it remembers.
//!
//! One font system is kept for the whole run, made the first time it's asked for (it reads
//! the list of installed fonts, which takes a moment), so [`warm`] starts that early.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use anyhow::{Context, Result, bail};
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};

/// The font Umber letters with when no other is chosen.
const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const INTER_FAMILY: &str = "Inter";

/// Which font lettering is set in. Saved with the decal.
#[derive(Clone, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Font {
    /// Inter SemiBold, which comes with Umber.
    #[default]
    Default,
    /// A font installed on the computer, by its family's name.
    System(String),
    /// A font file.
    File(PathBuf),
}

impl Font {
    pub fn name(&self) -> String {
        match self {
            Font::Default => "Inter (built in)".to_owned(),
            Font::System(family) => family.clone(),
            Font::File(p) => p.file_stem().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
        }
    }
}

struct Store {
    fs: FontSystem,
    swash: SwashCache,
    /// Every font file brought in, by the hash of its bytes.
    kept: HashMap<String, KeptFont>,
    /// Which of them a path means: what the project holds for it, or what the file held when
    /// it was first read.
    paths: HashMap<PathBuf, String>,
}

struct KeptFont {
    /// The file as it was, before any unpacking.
    bytes: Arc<Vec<u8>>,
    /// The family it gave, once it's been given to the font system.
    family: Option<String>,
}

/// A font file the project keeps: where it was, and the hash that names its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub path: PathBuf,
    pub hash: String,
}

fn store() -> MutexGuard<'static, Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let mut fs = FontSystem::new();
            fs.db_mut().load_font_data(INTER.to_vec());
            Mutex::new(Store { fs, swash: SwashCache::new(), kept: HashMap::new(), paths: HashMap::new() })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Start reading the installed fonts on a thread of their own, so the first piece of text
/// doesn't wait for them.
pub fn warm() {
    std::thread::spawn(|| drop(store()));
}

/// The families installed (and any font files brought in), by name.
pub fn families() -> Vec<String> {
    let mut s = store();
    let names: BTreeSet<String> = s.fs.db_mut().faces().filter_map(|f| f.families.first().map(|(n, _)| n.clone())).collect();
    names.into_iter().collect()
}

/// Whether `path` looks like a font file by its name.
pub fn is_font_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2"))
}

/// A font file's data as plain TrueType or OpenType, unpacking WOFF and WOFF2.
pub fn sfnt(bytes: &[u8]) -> Result<Vec<u8>> {
    match bytes.get(..4) {
        Some(b"wOFF") => wuff::decompress_woff1(bytes).map_err(|e| anyhow::anyhow!("the WOFF file is damaged: {e:?}")),
        Some(b"wOF2") => wuff::decompress_woff2(bytes).map_err(|e| anyhow::anyhow!("the WOFF2 file is damaged: {e:?}")),
        Some([0, 1, 0, 0]) | Some(b"OTTO") | Some(b"true") | Some(b"ttcf") => Ok(bytes.to_vec()),
        _ => bail!("it isn't a font file Umber can read (TrueType, OpenType, WOFF or WOFF2)"),
    }
}

/// The hash that names a font file's bytes in a project: 128 bits of SipHash, which is fixed
/// from one Umber to the next.
pub fn hash_of(bytes: &[u8]) -> String {
    use siphasher::sip128::{Hasher128, SipHasher24};
    use std::hash::Hasher;
    let mut h = SipHasher24::new_with_keys(0x756d_6265_7266_6f6e, 0x7473_2d6b_6570_7421);
    h.write(bytes);
    format!("{:032x}", h.finish128().as_u128())
}

/// Bring a font file in, and say which family it gave. A file that's been brought in already,
/// or that the project holds a copy of, gives the same family again, and the copy is used
/// even if the file has gone.
pub fn load_file(path: &Path) -> Result<String> {
    let known = store().paths.get(path).cloned();
    let hash = match known {
        Some(hash) => hash,
        None => {
            let bytes = std::fs::read(path).with_context(|| format!("couldn't read {}", path.display()))?;
            sfnt(&bytes)?;
            let hash = hash_of(&bytes);
            let mut s = store();
            s.kept.entry(hash.clone()).or_insert_with(|| KeptFont { bytes: Arc::new(bytes), family: None });
            s.paths.insert(path.to_owned(), hash.clone());
            hash
        }
    };
    family_of(&hash)
}

/// Use the font file at `path` as it is on disk now, even if a project's copy was held for the
/// path: what someone picks is what they get.
pub fn pick_file(path: &Path) -> Result<String> {
    store().paths.remove(path);
    load_file(path)
}

/// The family a kept font gives, handing it to the font system the first time.
fn family_of(hash: &str) -> Result<String> {
    let bytes = {
        let s = store();
        let Some(k) = s.kept.get(hash) else { bail!("the font isn't in the project") };
        if let Some(family) = &k.family {
            return Ok(family.clone());
        }
        k.bytes.clone()
    };
    let data = sfnt(&bytes)?;
    let mut s = store();
    let before: Vec<_> = s.fs.db_mut().faces().map(|f| f.id).collect();
    s.fs.db_mut().load_font_data(data);
    let family = s.fs.db_mut().faces().find(|f| !before.contains(&f.id)).and_then(|f| f.families.first().map(|(n, _)| n.clone()));
    let Some(family) = family else { bail!("there's no font in it") };
    if let Some(k) = s.kept.get_mut(hash) {
        k.family = Some(family.clone());
    }
    Ok(family)
}

/// The font files `paths` name, ready to save in a project: each path with its hash, and each
/// font's bytes once however many paths (or pieces of text) share it. A file nobody has read
/// yet (an older project's) is read now, if it's still there; one that's gone is left out.
pub fn keep(paths: &BTreeSet<PathBuf>) -> (Vec<Kept>, Vec<(String, Arc<Vec<u8>>)>) {
    let (mut files, mut fonts) = (Vec::new(), Vec::<(String, Arc<Vec<u8>>)>::new());
    for path in paths {
        let known = store().paths.contains_key(path);
        if !known && load_file(path).is_err() {
            continue;
        }
        let s = store();
        let Some(hash) = s.paths.get(path) else { continue };
        let Some(k) = s.kept.get(hash) else { continue };
        if !fonts.iter().any(|(h, _)| h == hash) {
            fonts.push((hash.clone(), k.bytes.clone()));
        }
        files.push(Kept { path: path.clone(), hash: hash.clone() });
    }
    (files, fonts)
}

/// Fonts a project held, as it opens: from now on, the paths they were at mean these. A copy
/// whose bytes don't match its hash is left out, so the file at the path is used instead.
pub fn restore(files: Vec<(Kept, Vec<u8>)>) {
    let mut s = store();
    s.paths.clear();
    for (kept, bytes) in files {
        if hash_of(&bytes) != kept.hash {
            continue;
        }
        s.kept.entry(kept.hash.clone()).or_insert_with(|| KeptFont { bytes: Arc::new(bytes), family: None });
        s.paths.insert(kept.path, kept.hash);
    }
}

/// Forget every font file brought in, as a program just started has: for tests that check
/// what a project holds.
#[cfg(test)]
pub fn forget_all() {
    let mut s = store();
    s.kept.clear();
    s.paths.clear();
}

/// Whether the font at `path` is being drawn from a project's copy because the file isn't
/// there any more.
pub fn kept_without_file(path: &Path) -> bool {
    store().paths.contains_key(path) && !path.exists()
}

/// Lettering drawn: how solid each texel is, and the colour of any texel a font drew in its
/// own colours (an emoji); the rest is for the decal's colour.
pub struct Lettering {
    pub width: u32,
    pub height: u32,
    pub cover: Vec<u8>,
    /// Each texel's own colour, where `own`.
    pub rgb: Vec<[u8; 3]>,
    pub own: Vec<bool>,
}

/// What a font draws with no colour of its own is drawn in this, so it can be told from what does.
const PLAIN: Color = Color::rgb(254, 1, 254);

/// `text` set in `font`, lines `px` tall, with a margin round it. Lines break where the text does.
pub fn render(text: &str, font: &Font, px: f32) -> Result<Lettering> {
    let family = match font {
        Font::Default => INTER_FAMILY.to_owned(),
        Font::System(name) => name.clone(),
        Font::File(path) => load_file(path)?,
    };
    let weight = if *font == Font::Default { Weight::SEMIBOLD } else { Weight::NORMAL };
    let mut guard = store();
    let s = &mut *guard;
    let (mut px, mut laid) = (px, None);
    // Shrunk if a long line would come out wider than a texture holds.
    for _ in 0..3 {
        let attrs = Attrs::new().family(Family::Name(&family)).weight(weight);
        let mut buffer = Buffer::new(&mut s.fs, Metrics::new(px, px * 1.2));
        buffer.set_size(None, None);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut s.fs, false);
        let (mut across, mut lines) = (0.0f32, 0u32);
        for run in buffer.layout_runs() {
            across = across.max(run.line_w);
            lines += 1;
        }
        let margin = px * 0.12;
        if across + 2.0 * margin > MAX_SIDE as f32 {
            px *= (MAX_SIDE as f32 - 2.0 * margin) / across.max(1.0) * 0.98;
            continue;
        }
        laid = Some((buffer, across, lines.max(1), margin));
        break;
    }
    let Some((mut buffer, across, lines, margin)) = laid else { bail!("the text is too long to set") };
    let width = ((across + 2.0 * margin).ceil() as u32).clamp(1, MAX_SIDE);
    let height = ((lines as f32 * px * 1.2 + 2.0 * margin).ceil() as u32).clamp(1, MAX_SIDE);
    let n = (width * height) as usize;
    let mut out = Lettering { width, height, cover: vec![0; n], rgb: vec![[0; 3]; n], own: vec![false; n] };
    let off = margin.round() as i32;
    buffer.draw(&mut s.fs, &mut s.swash, PLAIN, |x, y, w, h, c| {
        for yy in y..y + h as i32 {
            for xx in x..x + w as i32 {
                let (px, py) = (xx + off, yy + off);
                if px < 0 || py < 0 || px as u32 >= width || py as u32 >= height {
                    continue;
                }
                let i = (py as u32 * width + px as u32) as usize;
                let a = c.a();
                if a >= out.cover[i] {
                    let own = (c.r(), c.g(), c.b()) != (PLAIN.r(), PLAIN.g(), PLAIN.b());
                    out.cover[i] = a;
                    out.rgb[i] = [c.r(), c.g(), c.b()];
                    out.own[i] = own;
                }
            }
        }
    });
    if out.cover.iter().all(|&a| a == 0) {
        bail!("{} has nothing to draw for that text", font.name());
    }
    Ok(out)
}

/// The widest or tallest piece of lettering, in texels.
const MAX_SIDE: u32 = 4096;

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(l: &Lettering) -> usize {
        l.cover.iter().filter(|&&a| a > 128).count()
    }

    #[test]
    fn the_built_in_font_letters_with_no_colour_of_its_own() {
        let l = render("Rust 47", &Font::Default, 128.0).unwrap();
        assert!(l.width > 200 && l.height > 128);
        assert!(ink(&l) > 1000);
        assert!(!l.own.iter().any(|&o| o), "plain letters take the decal's colour");
        // More lines make it taller; a longer line, wider.
        let two = render("Rust\n47", &Font::Default, 128.0).unwrap();
        assert!(two.height > l.height + 100 && two.width < l.width);
    }

    #[test]
    fn a_file_in_any_wrapping_gives_the_same_letters() {
        use std::io::Write;
        let plain = render("Gg", &Font::Default, 96.0).unwrap();
        let dir = std::env::temp_dir().join(format!("umber-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // WOFF1: each table zipped, in the file's own table directory.
        let woff1 = {
            let tables = table_list(INTER);
            let mut dir_bytes = Vec::new();
            let mut data = Vec::new();
            let header_len = 44 + 20 * tables.len();
            for (tag, orig) in &tables {
                let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(orig).unwrap();
                let zipped = z.finish().unwrap();
                let (offset, comp) = if zipped.len() < orig.len() { ((header_len + data.len()) as u32, zipped) } else { ((header_len + data.len()) as u32, orig.clone()) };
                dir_bytes.extend(tag);
                dir_bytes.extend(offset.to_be_bytes());
                dir_bytes.extend((comp.len() as u32).to_be_bytes());
                dir_bytes.extend((orig.len() as u32).to_be_bytes());
                dir_bytes.extend(0u32.to_be_bytes());
                data.extend(&comp);
                while data.len() % 4 != 0 {
                    data.push(0);
                }
            }
            let mut f = Vec::new();
            f.extend(b"wOFF");
            f.extend(INTER[..4].iter());
            f.extend(((header_len + data.len()) as u32).to_be_bytes());
            f.extend((tables.len() as u16).to_be_bytes());
            f.extend(0u16.to_be_bytes());
            f.extend((INTER.len() as u32).to_be_bytes());
            f.extend([0u8; 24]);
            f.extend(dir_bytes);
            f.extend(data);
            f
        };
        let woff2 = ttf2woff2::encode(INTER, ttf2woff2::BrotliQuality::default()).unwrap();
        for (name, bytes) in [("a.ttf", INTER.to_vec()), ("b.woff", woff1), ("c.woff2", woff2)] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let family = load_file(&path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert_eq!(family, INTER_FAMILY, "{name}");
        }
        // A file that isn't a font says so.
        let junk = dir.join("junk.ttf");
        std::fs::write(&junk, b"not a font at all").unwrap();
        assert!(load_file(&junk).is_err());
        assert!(is_font_file(Path::new("x.WOFF2")) && !is_font_file(Path::new("x.png")));
        let _ = std::fs::remove_dir_all(dir);
        assert!(ink(&plain) > 100);
    }

    /// The tables of an sfnt file: tag and bytes.
    fn table_list(font: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        let n = u16::from_be_bytes([font[4], font[5]]) as usize;
        (0..n)
            .map(|i| {
                let e = 12 + 16 * i;
                let tag: [u8; 4] = font[e..e + 4].try_into().unwrap();
                let off = u32::from_be_bytes(font[e + 8..e + 12].try_into().unwrap()) as usize;
                let len = u32::from_be_bytes(font[e + 12..e + 16].try_into().unwrap()) as usize;
                (tag, font[off..off + len].to_vec())
            })
            .collect()
    }

    /// `UMBER_LETTERING_SHEET=out.png cargo test lettering_sheet -- --ignored` sets a few lines
    /// in different fonts (and a font file in `UMBER_LETTERING_FONT`) on a grey ground, to look at.
    #[test]
    #[ignore]
    fn lettering_sheet() {
        let Ok(out) = std::env::var("UMBER_LETTERING_SHEET") else { return };
        let mut fonts = vec![("Inter", Font::Default, "Serial A-113 🔥"), ("DejaVu Serif", Font::System("DejaVu Serif".into()), "Caution: wet paint ⚠ 😀"), ("Comic Sans", Font::System("Comic Sans MS".into()), "Hello, world 🚀")];
        if let Some(f) = std::env::var_os("UMBER_LETTERING_FONT") {
            fonts.push(("file", Font::File(PathBuf::from(f)), "Open file ♥ 07"));
        }
        let rows: Vec<Lettering> = fonts.iter().map(|(_, f, t)| render(t, f, 110.0).unwrap()).collect();
        let width = rows.iter().map(|r| r.width).max().unwrap();
        let height: u32 = rows.iter().map(|r| r.height).sum();
        let mut sheet = image::RgbImage::from_pixel(width, height, image::Rgb([92, 88, 84]));
        let mut y0 = 0;
        for r in &rows {
            for y in 0..r.height {
                for x in 0..r.width {
                    let i = (y * r.width + x) as usize;
                    let a = r.cover[i] as f32 / 255.0;
                    let c = if r.own[i] { r.rgb[i] } else { [240, 170, 40] };
                    let under = sheet.get_pixel(x, y0 + y).0;
                    let mix = |k: usize| (c[k] as f32 * a + under[k] as f32 * (1.0 - a)) as u8;
                    sheet.put_pixel(x, y0 + y, image::Rgb([mix(0), mix(1), mix(2)]));
                }
            }
            y0 += r.height;
        }
        sheet.save(out).unwrap();
    }

    #[test]
    fn an_installed_font_is_found_by_name_and_emoji_come_in_colour() {
        let families = families();
        assert!(families.iter().any(|f| f == INTER_FAMILY), "the built-in font is listed");
        // Emoji need a colour font on the computer, as a phone or a browser does.
        let has_emoji = families.iter().any(|f| f.to_lowercase().contains("emoji"));
        if has_emoji {
            let l = render("A🔥", &Font::Default, 128.0).unwrap();
            assert!(l.own.iter().any(|&o| o), "the flame keeps its colours");
            assert!(l.own.iter().zip(&l.cover).filter(|(o, a)| **o && **a > 128).count() > 500);
        }
        let missing = render("x", &Font::System("No Such Family 123".into()), 64.0);
        assert!(missing.is_ok(), "an unknown family falls back to another font rather than failing");
    }
}
