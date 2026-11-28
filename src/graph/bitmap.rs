//! A picture kept inside a material graph, for the Image node: read from a file once, kept as
//! PNG bytes in the graph (so it travels with the project, the library and `.umbermat` files
//! and doesn't depend on the file staying where it was), and drawn at whatever size the graph
//! is drawn at.

use std::sync::{Arc, Mutex};

use crate::mesh::Image;

/// The most a picture's sides are kept at: more than any map made from it, and a graph that
/// carries it stays a sensible size.
const KEEP: u32 = 2048;

#[derive(Clone, Debug)]
pub struct Bitmap {
    /// The file it came from, for the node to say.
    pub name: String,
    png: Arc<Vec<u8>>,
    /// A number for the bytes, so two bitmaps compare without comparing pictures.
    id: u64,
}

impl Default for Bitmap {
    fn default() -> Self {
        Self { name: String::new(), png: Arc::new(Vec::new()), id: 0 }
    }
}

impl PartialEq for Bitmap {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id && self.name == o.name && (Arc::ptr_eq(&self.png, &o.png) || self.png == o.png)
    }
}

fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

impl Bitmap {
    /// A picture from `rgba` (`w` by `h`), kept as it is, or shrunk to [`KEEP`] a side.
    pub fn from_rgba(name: impl Into<String>, rgba: image::RgbaImage) -> anyhow::Result<Self> {
        let rgba = if rgba.width().max(rgba.height()) > KEEP {
            let k = KEEP as f32 / rgba.width().max(rgba.height()) as f32;
            image::imageops::resize(&rgba, ((rgba.width() as f32 * k) as u32).max(1), ((rgba.height() as f32 * k) as u32).max(1), image::imageops::FilterType::Lanczos3)
        } else {
            rgba
        };
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(rgba).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
        let id = hash_of(&png);
        Ok(Self { name: name.into(), png: Arc::new(png), id })
    }

    /// Read a picture file (PNG, JPEG, TGA, WebP...).
    pub fn from_file(path: &std::path::Path) -> anyhow::Result<Self> {
        let img = image::open(path).map_err(|e| anyhow::anyhow!("couldn't read {}: {e}", path.display()))?;
        let name = path.file_name().map_or_else(|| "image".to_owned(), |n| n.to_string_lossy().into_owned());
        Self::from_rgba(name, img.to_rgba8())
    }

    pub fn is_empty(&self) -> bool {
        self.png.is_empty()
    }

    /// The kept PNG, for writing out beside an exported shader.
    pub fn png(&self) -> &[u8] {
        &self.png
    }

    /// The picture drawn `size` by `size` (stretched if it isn't square, wrapping like the rest
    /// of the graph): a mid grey where there's none.
    pub fn at_size(&self, size: u32) -> Arc<Image> {
        static CACHE: Mutex<Vec<((u64, u32), Arc<Image>)>> = Mutex::new(Vec::new());
        let size = size.max(1);
        if let Some((_, img)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == (self.id, size)) {
            return img.clone();
        }
        let made = match image::load_from_memory_with_format(&self.png, image::ImageFormat::Png) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let fitted = if rgba.width() == size && rgba.height() == size {
                    rgba
                } else if size > rgba.width() && size > rgba.height() {
                    // Made bigger the way a Godot shader samples it (linear, wrapping at the edges), so
                    // the two draw the same picture; a sharper filter would ring at hard edges.
                    magnified(&rgba, size)
                } else {
                    image::imageops::resize(&rgba, size, size, image::imageops::FilterType::Lanczos3)
                };
                Image { width: size, height: size, rgba: fitted.into_raw() }
            }
            Err(_) => Image { width: size, height: size, rgba: [128, 128, 128, 255].repeat((size * size) as usize) },
        };
        let made = Arc::new(made);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push(((self.id, size), made.clone()));
        made
    }
}

// ---------------------------------------------------------------- saving

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=' && !c.is_ascii_whitespace()) {
        let v = ALPHABET.iter().position(|a| *a == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    name: String,
    #[serde(default)]
    png: String,
}

impl serde::Serialize for Bitmap {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Saved { name: self.name.clone(), png: encode(&self.png) }.serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Bitmap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let saved = Saved::deserialize(d)?;
        let png = decode(&saved.png).ok_or_else(|| serde::de::Error::custom("the picture in the graph isn't readable"))?;
        let id = if png.is_empty() { 0 } else { hash_of(&png) };
        Ok(Self { name: saved.name, png: Arc::new(png), id })
    }
}

/// `img` drawn `size` square by linear sampling between texel middles, wrapping at the edges, each
/// channel on its own (as a GPU samples a repeating texture).
fn magnified(img: &image::RgbaImage, size: u32) -> image::RgbaImage {
    let (w, h) = (img.width() as i64, img.height() as i64);
    // The two texels either side of a point and how far along between them.
    let axis = |i: u32, n: i64| {
        let at = (i as f32 + 0.5) * n as f32 / size as f32 - 0.5;
        let lo = at.floor();
        ((lo as i64).rem_euclid(n) as u32, ((lo as i64) + 1).rem_euclid(n) as u32, at - lo)
    };
    let xs: Vec<_> = (0..size).map(|x| axis(x, w)).collect();
    image::RgbaImage::from_fn(size, size, |x, y| {
        let (x0, x1, fx) = xs[x as usize];
        let (y0, y1, fy) = axis(y, h);
        let mut out = [0u8; 4];
        for (k, o) in out.iter_mut().enumerate() {
            let at = |tx: u32, ty: u32| img.get_pixel(tx, ty).0[k] as f32;
            let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
            let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
            *o = (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8;
        }
        image::Rgba(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Bitmap {
        let img = image::RgbaImage::from_fn(6, 4, |x, y| image::Rgba([(x * 40) as u8, (y * 60) as u8, 90, if x == 5 { 0 } else { 255 }]));
        Bitmap::from_rgba("bricks.png", img).unwrap()
    }

    #[test]
    fn base64_round_trips_every_length() {
        for n in 0..20u8 {
            let bytes: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect();
            assert_eq!(decode(&encode(&bytes)).unwrap(), bytes, "{n} bytes");
        }
    }

    #[test]
    fn a_picture_survives_saving_and_compares_equal() {
        let b = picture();
        let back: Bitmap = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
        assert_eq!(back.name, "bricks.png");
        assert_ne!(b, Bitmap::default());
        let img = back.at_size(6);
        assert_eq!(&img.rgba[..4], &[0, 0, 90, 255], "the first texel as it was");
        assert_eq!(img.rgba[(5 + 6 * 0) * 4 + 3], 0, "and its see-through column");
    }

    /// Made bigger, a picture blends linearly between its texels (no overshoot past them) and wraps at
    /// its edges, as a shader's sampler does.
    #[test]
    fn a_small_picture_is_magnified_the_way_a_shader_samples_it() {
        let img = image::RgbaImage::from_fn(2, 1, |x, _| if x == 0 { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([200, 100, 0, 128]) });
        let big = magnified(&img, 8);
        let at = |x: u32| big.get_pixel(x, 0).0;
        // The texels' middles fall 1.5 and 5.5 along the eight, so a quarter step is a quarter of 200.
        assert_eq!((at(2)[0], at(3)[0], at(5)[0]), (25, 75, 175));
        assert!(big.pixels().all(|p| p.0[0] <= 200 && p.0[3] >= 128), "nothing rings past the texels");
        // Wrapping: past the last texel's middle it blends back towards the first, and so does the left edge.
        assert_eq!((at(6)[0], at(0)[0]), (175, 75));
    }

    #[test]
    fn it_is_drawn_at_any_size_and_none_is_grey() {
        let img = picture().at_size(24);
        assert_eq!((img.width, img.rgba.len()), (24, 24 * 24 * 4));
        let none = Bitmap::default().at_size(8);
        assert_eq!(&none.rgba[..4], &[128, 128, 128, 255]);
        assert!(Bitmap::default().is_empty() && !picture().is_empty());
    }
}
