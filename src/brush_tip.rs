//! Brush tips: the shape each dab stamps, how dabs wander along a stroke, and the grain a
//! stroke shows through.
//!
//! The round tip is drawn by the shader from the hardness slider. Every other tip is a
//! greyscale stamp (white paints, black leaves alone) that the shader samples inside each dab,
//! turned to the dab's angle. Built-in stamps are drawn here; any image can be one too.
//!
//! Grain is a tiling texture fixed to the surface. Paint lands on its high points first, and
//! needs more opacity (or more passes at low flow) to reach the low ones, so a chalk stroke
//! stays grainy rather than filling in.

use std::path::{Path, PathBuf};

use crate::brush_texture::{fbm, hash, noise, smoothstep, to8};
use crate::mesh::Image;

/// Stamps and grains are drawn at this size.
pub const TIP: u32 = 256;
const GRAIN: u32 = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Stamp {
    Square,
    Chalk,
    Charcoal,
    Sponge,
    Splatter,
    Bristles,
    Spray,
    Leaf,
    Grass,
    Hatching,
    Scratches,
    Grunge,
    Cloud,
}

impl Stamp {
    pub const ALL: [Stamp; 13] = [
        Stamp::Square,
        Stamp::Chalk,
        Stamp::Charcoal,
        Stamp::Sponge,
        Stamp::Splatter,
        Stamp::Bristles,
        Stamp::Spray,
        Stamp::Leaf,
        Stamp::Grass,
        Stamp::Hatching,
        Stamp::Scratches,
        Stamp::Grunge,
        Stamp::Cloud,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stamp::Square => "Square",
            Stamp::Chalk => "Chalk",
            Stamp::Charcoal => "Charcoal",
            Stamp::Sponge => "Sponge",
            Stamp::Splatter => "Splatter",
            Stamp::Bristles => "Dry brush",
            Stamp::Spray => "Spray",
            Stamp::Leaf => "Leaf",
            Stamp::Grass => "Grass",
            Stamp::Hatching => "Hatching",
            Stamp::Scratches => "Scratches",
            Stamp::Grunge => "Grunge",
            Stamp::Cloud => "Cloud",
        }
    }
}

/// The shape each dab lays down. Saved with the brush settings.
#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Tip {
    /// A disc, soft or hard by the brush's hardness.
    #[default]
    Round,
    Stamp(Stamp),
    /// Any image, as a stamp.
    File(PathBuf),
}

impl Tip {
    /// Every built-in tip, round first.
    pub fn built_in() -> Vec<Tip> {
        std::iter::once(Tip::Round).chain(Stamp::ALL.into_iter().map(Tip::Stamp)).collect()
    }

    pub fn name(&self) -> String {
        match self {
            Tip::Round => "Round".to_owned(),
            Tip::Stamp(s) => s.name().to_owned(),
            Tip::File(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
        }
    }

    /// How the tip is best used: picking it sets these, and they can be changed after.
    pub fn suggested(&self) -> Dynamics {
        let d = Dynamics::default();
        match self {
            Tip::Round => d,
            Tip::Stamp(Stamp::Square) => Dynamics { spacing: 0.06, follow: true, ..d },
            Tip::Stamp(Stamp::Chalk) => Dynamics {
                spacing: 0.15,
                scatter: 0.04,
                size_jitter: 0.15,
                angle_jitter: 1.0,
                grain: Grain::Paper,
                grain_depth: 0.6,
                ..d
            },
            Tip::Stamp(Stamp::Charcoal) => Dynamics {
                spacing: 0.06,
                follow: true,
                angle: 90.0,
                angle_jitter: 0.03,
                grain: Grain::Paper,
                grain_depth: 0.75,
                ..d
            },
            Tip::Stamp(Stamp::Sponge) => Dynamics { spacing: 0.3, scatter: 0.12, size_jitter: 0.25, angle_jitter: 1.0, ..d },
            Tip::Stamp(Stamp::Splatter) => {
                Dynamics { spacing: 0.9, scatter: 0.5, size_jitter: 0.45, angle_jitter: 1.0, opacity_jitter: 0.3, ..d }
            }
            Tip::Stamp(Stamp::Bristles) => {
                Dynamics { spacing: 0.03, follow: true, size_jitter: 0.04, grain: Grain::Canvas, grain_depth: 0.35, ..d }
            }
            Tip::Stamp(Stamp::Spray) => Dynamics { spacing: 0.25, scatter: 0.15, size_jitter: 0.2, angle_jitter: 1.0, ..d },
            Tip::Stamp(Stamp::Leaf) => {
                Dynamics { spacing: 0.45, scatter: 0.45, size_jitter: 0.4, angle_jitter: 1.0, opacity_jitter: 0.25, ..d }
            }
            // Blades stay upright on screen, so a row of them reads as a tuft.
            Tip::Stamp(Stamp::Grass) => Dynamics { spacing: 0.22, scatter: 0.12, size_jitter: 0.35, angle_jitter: 0.06, opacity_jitter: 0.2, ..d },
            Tip::Stamp(Stamp::Hatching) => Dynamics { spacing: 0.55, scatter: 0.06, size_jitter: 0.1, angle_jitter: 0.02, grain: Grain::Paper, grain_depth: 0.3, ..d },
            Tip::Stamp(Stamp::Scratches) => {
                Dynamics { spacing: 0.5, scatter: 0.35, size_jitter: 0.3, follow: true, angle_jitter: 0.08, opacity_jitter: 0.4, ..d }
            }
            Tip::Stamp(Stamp::Grunge) => {
                Dynamics { spacing: 0.35, scatter: 0.2, size_jitter: 0.3, angle_jitter: 1.0, opacity_jitter: 0.35, grain: Grain::Rough, grain_depth: 0.4, ..d }
            }
            Tip::Stamp(Stamp::Cloud) => Dynamics { spacing: 0.3, scatter: 0.15, size_jitter: 0.3, angle_jitter: 1.0, opacity_jitter: 0.3, ..d },
            Tip::File(_) => Dynamics { spacing: 0.2, ..d },
        }
    }
}

/// A texture the whole stroke shows through, fixed to the surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Grain {
    #[default]
    None,
    Paper,
    Canvas,
    Rough,
    Wood,
    Cracks,
}

impl Grain {
    pub const ALL: [Grain; 6] = [Grain::None, Grain::Paper, Grain::Canvas, Grain::Rough, Grain::Wood, Grain::Cracks];

    pub fn name(self) -> &'static str {
        match self {
            Grain::None => "None",
            Grain::Paper => "Paper",
            Grain::Canvas => "Canvas",
            Grain::Rough => "Rough",
            Grain::Wood => "Wood",
            Grain::Cracks => "Cracks",
        }
    }
}

/// How dabs vary along a stroke, and the grain it shows. Saved with the brush settings.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Dynamics {
    /// Gap between dabs, as a fraction of the brush's size.
    pub spacing: f32,
    /// How far dabs stray from the path, as a fraction of the brush's size.
    pub scatter: f32,
    /// How much smaller a dab can come out, 0..1.
    pub size_jitter: f32,
    /// Degrees.
    pub angle: f32,
    /// 0 keeps every dab at `angle`; 1 turns each anywhere.
    pub angle_jitter: f32,
    /// The angle is measured from the stroke's direction rather than the screen.
    pub follow: bool,
    /// The angle turns with the way the pen leans.
    pub tilt: bool,
    /// How much fainter a dab can come out, 0..1.
    pub opacity_jitter: f32,
    pub grain: Grain,
    /// 0 paints flat; 1 leaves the grain's low points bare.
    pub grain_depth: f32,
    /// Times the grain's own size.
    pub grain_scale: f32,
}

impl Default for Dynamics {
    fn default() -> Self {
        Self {
            spacing: 0.1,
            scatter: 0.0,
            size_jitter: 0.0,
            angle: 0.0,
            angle_jitter: 0.0,
            follow: false,
            tilt: false,
            opacity_jitter: 0.0,
            grain: Grain::None,
            grain_depth: 0.5,
            grain_scale: 1.0,
        }
    }
}

/// A cheap repeatable random sequence for scattering dabs.
pub struct Jitter(u32);

impl Jitter {
    pub fn new(seed: u32) -> Self {
        Self(seed | 1)
    }

    /// 0..1.
    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / 16_777_216.0
    }

    /// -1..1.
    pub fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }
}

// ---------------------------------------------------------------- stamps

/// The stamp for a tip, greyscale RGBA at [`TIP`] square. `None` for the round tip, which the
/// shader draws itself.
pub fn stamp(tip: &Tip) -> anyhow::Result<Option<Image>> {
    match tip {
        Tip::Round => Ok(None),
        Tip::Stamp(s) => Ok(Some(built_in(*s))),
        Tip::File(path) => load_stamp(path).map(Some),
    }
}

fn built_in(s: Stamp) -> Image {
    static DRAWN: std::sync::Mutex<Vec<(Stamp, Image)>> = std::sync::Mutex::new(Vec::new());
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, img)) = drawn.iter().find(|(q, _)| *q == s) {
        return img.clone();
    }
    let img = draw(TIP, |x, y| {
        let v = match s {
            Stamp::Square => square(x, y),
            Stamp::Chalk => chalk(x, y),
            Stamp::Charcoal => charcoal(x, y),
            Stamp::Sponge => sponge(x, y),
            Stamp::Splatter => splatter(x, y),
            Stamp::Bristles => bristles(x, y),
            Stamp::Spray => spray(x, y),
            Stamp::Leaf => leaf(x, y),
            Stamp::Grass => grass(x, y),
            Stamp::Hatching => hatching(x, y),
            Stamp::Scratches => scratches(x, y),
            Stamp::Grunge => grunge(x, y),
            Stamp::Cloud => cloud(x, y),
        };
        // Nothing reaches the border, so dabs never show a square edge.
        v * (1.0 - smoothstep(0.94, 0.985, x.abs().max(y.abs())))
    });
    drawn.push((s, img.clone()));
    img
}

/// Greyscale image from `f(x, y)`, with x and y running -1..1 across it.
fn draw(n: u32, f: impl Fn(f32, f32) -> f32) -> Image {
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for j in 0..n {
        for i in 0..n {
            let x = (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let y = (j as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let v = to8(f(x, y));
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    Image { width: n, height: n, rgba }
}

/// Noise that doesn't need to tile: `scale` cells across the stamp.
fn wobble(x: f32, y: f32, scale: f32, octaves: u32, seed: u32) -> f32 {
    fbm(x * 0.5 + 0.5, y * 0.5 + 0.5, scale.max(1.0) as i32, octaves, seed)
}

fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32, soft: f32) -> f32 {
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    1.0 - smoothstep(r - soft, r, d)
}

fn square(x: f32, y: f32) -> f32 {
    1.0 - smoothstep(0.86, 0.9, x.abs().max(y.abs()))
}

/// A rough-edged blob, broken up by grit, densest in the middle.
fn chalk(x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let edge = 0.78 + 0.32 * (wobble(x, y, 5.0, 3, 101) - 0.5);
    let body = 1.0 - smoothstep(edge - 0.12, edge, r);
    let grit = wobble(x, y, 40.0, 2, 103);
    let cut = 0.38 + 0.22 * r;
    body * smoothstep(cut, cut + 0.12, grit)
}

/// A flat stick laid on its side: a thin bar with streaks along it.
fn charcoal(x: f32, y: f32) -> f32 {
    let wide = 0.88 + 0.1 * (wobble(x, 0.0, 4.0, 2, 201) - 0.5);
    let thick = 0.22 + 0.06 * (wobble(x, y, 6.0, 2, 203) - 0.5);
    let bar = (1.0 - smoothstep(wide - 0.12, wide, x.abs())) * (1.0 - smoothstep(thick - 0.08, thick, y.abs()));
    // Dark and light patches along the bar, the same across its thickness, so dragging it
    // sideways leaves lines that run with the stroke.
    let streak = noise(x * 22.0 + 8.0, y * 1.5 + 8.0, 4096, 205);
    let grit = wobble(x, y, 48.0, 2, 207);
    bar * smoothstep(0.12, 0.42, streak * 0.5 + grit * 0.5)
}

/// A soft round pad full of holes.
fn sponge(x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let edge = 0.8 + 0.2 * (wobble(x, y, 4.0, 2, 301) - 0.5);
    let body = 1.0 - smoothstep(edge - 0.2, edge, r);
    let pores = wobble(x, y, 26.0, 2, 303) * 0.7 + wobble(x, y, 7.0, 2, 305) * 0.3;
    body * smoothstep(0.42, 0.5, pores)
}

/// One wobbly blob with drops thrown out around it.
fn splatter(x: f32, y: f32) -> f32 {
    // Wobbly edges: every drop is pushed in and out by the same noise.
    let wob = 0.12 * (wobble(x, y, 6.0, 2, 401) - 0.5) + 0.04 * (wobble(x, y, 24.0, 2, 409) - 0.5);
    let mut v = disc(x, y, 0.0, 0.0, 0.3 + wob, 0.03);
    for k in 0..44 {
        let a = hash(k, 0, 403) * std::f32::consts::TAU;
        // Big drops land near the middle, the fine spray furthest out.
        let t = hash(k, 1, 405);
        let dist = 0.3 + 0.58 * t.sqrt();
        let size = (0.11 * (1.0 - t) + 0.012) * (0.6 + 0.6 * hash(k, 2, 407));
        v = v.max(disc(x, y, a.cos() * dist, a.sin() * dist, size * (1.0 + wob * 2.5), 0.012));
    }
    v
}

/// A column of bristle points. Dragged along a stroke, each draws its own line.
fn bristles(x: f32, y: f32) -> f32 {
    let mut v: f32 = 0.0;
    let count = 18;
    for k in 0..count {
        let t = (k as f32 + 0.5) / count as f32;
        let cy = (t * 2.0 - 1.0) * 0.82 + 0.03 * (hash(k, 0, 501) - 0.5);
        let cx = 0.12 * (hash(k, 1, 503) - 0.5);
        let r = 0.025 + 0.035 * hash(k, 2, 505);
        let ink = 0.45 + 0.55 * hash(k, 3, 507);
        // Stretched along x a little, so bristles read as short strokes even alone.
        let d = (((x - cx) * 0.35).powi(2) + (y - cy).powi(2)).sqrt();
        v = v.max(ink * (1.0 - smoothstep(r * 0.6, r, d)));
    }
    v
}

/// Fine dots, thickest in the middle.
fn spray(x: f32, y: f32) -> f32 {
    let mut v: f32 = 0.0;
    for k in 0..160 {
        let a = hash(k, 0, 601) * std::f32::consts::TAU;
        let dist = 0.88 * hash(k, 1, 603).powf(0.7);
        let r = 0.012 + 0.02 * hash(k, 2, 605);
        v = v.max(disc(x, y, a.cos() * dist, a.sin() * dist, r, 0.008));
    }
    v
}

/// Distance from `p` to the segment `a`..`b`, and how far along it the nearest point is, 0..1.
fn to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / (abx * abx + aby * aby).max(1e-9)).clamp(0.0, 1.0);
    let (dx, dy) = (p.0 - a.0 - abx * t, p.1 - a.1 - aby * t);
    ((dx * dx + dy * dy).sqrt(), t)
}

/// A leaf lying along x, stalk to the left, with a paler midrib and veins.
fn leaf(x: f32, y: f32) -> f32 {
    let (start, end) = (-0.78, 0.86);
    let t = (x - start) / (end - start);
    let stalk = (1.0 - smoothstep(0.012, 0.03, y.abs())) * (1.0 - smoothstep(-0.92, -0.9, -x)) * (1.0 - smoothstep(start, start + 0.02, x));
    if !(0.0..=1.0).contains(&t) {
        return stalk;
    }
    // Widest a third of the way along, coming to a point at the tip.
    let half = 0.4 * t.powf(0.6) * (1.0 - t) / 0.347;
    let body = 1.0 - smoothstep(half - 0.03, half, y.abs());
    let midrib = 1.0 - smoothstep(0.008, 0.025, y.abs());
    // Veins run out and forward from the midrib.
    let vein = (x - y.abs() * 1.1) * 7.0;
    let veins = (1.0 - smoothstep(0.03, 0.09, (vein - vein.round()).abs())) * smoothstep(0.03, 0.06, y.abs()) * (1.0 - smoothstep(half * 0.6, half * 0.95, y.abs()));
    let ink = 0.85 + 0.15 * wobble(x, y, 8.0, 2, 1101);
    (body * ink * (1.0 - 0.45 * midrib) * (1.0 - 0.3 * veins)).max(stalk)
}

/// A tuft of blades fanning up from the bottom.
fn grass(x: f32, y: f32) -> f32 {
    let base_y = 0.88;
    let mut v: f32 = 0.0;
    for k in 0..9 {
        let base = 0.5 * (k as f32 / 8.0 * 2.0 - 1.0) * (0.7 + 0.3 * hash(k, 0, 1201));
        let tip_y = -0.88 + 0.5 * hash(k, 1, 1203);
        // Outer blades lean further out, and every blade bends a little more near its tip.
        let lean = base * 0.9 + 0.35 * (hash(k, 2, 1205) - 0.5);
        let s = (base_y - y) / (base_y - tip_y);
        if !(0.0..=1.0).contains(&s) {
            continue;
        }
        let cx = base + lean * s * s;
        let width = 0.065 * (1.0 - s).powf(0.8) + 0.004;
        // Fading in from the root, so tufts laid in a row don't leave a hard line along their feet.
        let ink = (0.6 + 0.4 * hash(k, 3, 1207)) * smoothstep(0.0, 0.3, s);
        v = v.max(ink * (1.0 - smoothstep(width * 0.6, width, (x - cx).abs())));
    }
    v
}

/// Short parallel lines on a slant, tapered at the ends like pen strokes.
fn hatching(x: f32, y: f32) -> f32 {
    let r = std::f32::consts::FRAC_1_SQRT_2;
    let (u, w) = ((x + y) * r, (x - y) * r);
    let mut v: f32 = 0.0;
    for k in 0..6 {
        let at = (k as f32 - 2.5) * 0.19 + 0.02 * (hash(k, 0, 1301) - 0.5);
        let len = 0.5 + 0.25 * hash(k, 1, 1303);
        let shift = 0.12 * (hash(k, 2, 1305) - 0.5);
        let (d, t) = to_segment((w, u), (shift - len, at), (shift + len, at));
        let thick = 0.026 * (1.0 - smoothstep(0.75, 1.0, (t * 2.0 - 1.0).abs()) * 0.7);
        v = v.max((0.75 + 0.25 * hash(k, 3, 1307)) * (1.0 - smoothstep(thick * 0.5, thick, d)));
    }
    v
}

/// Thin scratches running roughly one way, for wear on edges and metal.
fn scratches(x: f32, y: f32) -> f32 {
    let mut v: f32 = 0.0;
    for k in 0..12 {
        let (cx, cy) = (0.5 * (hash(k, 0, 1401) - 0.5), 1.3 * (hash(k, 1, 1403) - 0.5));
        let dir = 0.4 * (hash(k, 2, 1405) - 0.5);
        let len = 0.25 + 0.4 * hash(k, 3, 1407);
        let (dx, dy) = (dir.cos() * len, dir.sin() * len);
        let (d, t) = to_segment((x, y), (cx - dx, cy - dy), (cx + dx, cy + dy));
        let thick = (0.012 + 0.018 * hash(k, 4, 1409)) * (1.0 - (t * 2.0 - 1.0).powi(4)).max(0.0);
        let ink = 0.55 + 0.45 * hash(k, 5, 1411);
        v = v.max(ink * (1.0 - smoothstep(thick * 0.4, thick, d)));
    }
    v
}

/// A blotchy patch of dirt, patchy inside and ragged at the edge.
fn grunge(x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let edge = 0.72 + 0.4 * (wobble(x, y, 5.0, 3, 1501) - 0.5);
    let body = 1.0 - smoothstep(edge - 0.3, edge, r);
    let blotch = smoothstep(0.3, 0.58, wobble(x, y, 7.0, 4, 1503));
    let speck = 0.65 + 0.35 * wobble(x, y, 40.0, 2, 1505);
    body * blotch * speck
}

/// Soft puffs run together, for clouds, smoke and soft variation.
fn cloud(x: f32, y: f32) -> f32 {
    // Each puff adds to the others, so they run together rather than sit side by side.
    let mut v: f32 = 0.0;
    for k in 0..10 {
        let (a, d) = (hash(k, 0, 1601) * std::f32::consts::TAU, 0.5 * hash(k, 1, 1603).sqrt());
        let r = 0.22 + 0.18 * hash(k, 2, 1605);
        v = 1.0 - (1.0 - v) * (1.0 - 0.7 * disc(x, y, a.cos() * d, a.sin() * d, r, r * 0.8));
    }
    v * smoothstep(0.2, 0.7, wobble(x, y, 5.0, 4, 1607))
}

/// An image as a stamp. Where it has see-through parts, they're what it leaves alone;
/// otherwise its background is worked out from the border, so dark-on-light and light-on-dark
/// both paint the mark, not the background.
pub fn load_stamp(path: &Path) -> anyhow::Result<Image> {
    let img = crate::texture_set::read(path, None)?;
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 {
        anyhow::bail!("the image is empty");
    }
    let px = |i: usize| &img.rgba[i * 4..i * 4 + 4];
    let lum = |p: &[u8]| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0;
    let clear = img.rgba.chunks_exact(4).filter(|p| p[3] < 250).count();
    let alpha = clear * 100 > w * h;
    let mut border = 0.0;
    let mut count = 0.0;
    for x in 0..w {
        border += lum(px(x)) + lum(px((h - 1) * w + x));
        count += 2.0;
    }
    for y in 0..h {
        border += lum(px(y * w)) + lum(px(y * w + w - 1));
        count += 2.0;
    }
    let light_ground = border / count > 0.5;
    // Square it up around the middle, so a wide image isn't squashed.
    let side = w.max(h);
    let mut grey = image::GrayImage::new(side as u32, side as u32);
    let (ox, oy) = ((side - w) / 2, (side - h) / 2);
    for y in 0..h {
        for x in 0..w {
            let p = px(y * w + x);
            let v = if alpha {
                p[3] as f32 / 255.0
            } else if light_ground {
                1.0 - lum(p)
            } else {
                lum(p)
            };
            grey.put_pixel((x + ox) as u32, (y + oy) as u32, image::Luma([to8(v)]));
        }
    }
    let small = image::imageops::resize(&grey, TIP, TIP, image::imageops::FilterType::Triangle);
    Ok(draw(TIP, |x, y| {
        let i = (((x * 0.5 + 0.5) * TIP as f32) as u32).min(TIP - 1);
        let j = (((y * 0.5 + 0.5) * TIP as f32) as u32).min(TIP - 1);
        small.get_pixel(i, j)[0] as f32 / 255.0 * (1.0 - smoothstep(0.94, 0.985, x.abs().max(y.abs())))
    }))
}

/// A picture of a stamp for the picker: light marks on the panel colour.
pub fn thumbnail(stamp: &Image, size: u32) -> egui::ColorImage {
    let ink = crate::theme::pal().text;
    let rgba = stamp.rgba.chunks_exact(4).flat_map(|p| [ink.r(), ink.g(), ink.b(), p[0]]).collect();
    crate::brush_texture::thumbnail(&Image { width: stamp.width, height: stamp.height, rgba }, size)
}

/// The round tip's picture, with a soft edge.
pub fn round_thumbnail(size: u32) -> egui::ColorImage {
    thumbnail(&draw(TIP, |x, y| 1.0 - smoothstep(0.5, 0.85, (x * x + y * y).sqrt())), size)
}

// ---------------------------------------------------------------- grain

/// A grain's texture, greyscale RGBA at [`GRAIN`] square, tiling, with its values spread
/// evenly over 0..1 so depth means the same for every grain.
pub fn grain(g: Grain) -> Option<Image> {
    static DRAWN: std::sync::Mutex<Vec<(Grain, Image)>> = std::sync::Mutex::new(Vec::new());
    if g == Grain::None {
        return None;
    }
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, img)) = drawn.iter().find(|(q, _)| *q == g) {
        return Some(img.clone());
    }
    let n = GRAIN;
    let mut values = Vec::with_capacity((n * n) as usize);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            values.push(match g {
                Grain::None => 1.0,
                Grain::Paper => paper(u, v),
                Grain::Canvas => canvas(u, v),
                Grain::Rough => rough(u, v),
                Grain::Wood => wood(u, v),
                Grain::Cracks => cracks(u, v),
            });
        }
    }
    // Spread the values out by rank.
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
    let mut even = vec![0.0; values.len()];
    for (rank, i) in order.into_iter().enumerate() {
        even[i] = rank as f32 / (values.len() - 1) as f32;
    }
    let rgba = even.iter().flat_map(|v| [to8(*v), to8(*v), to8(*v), 255]).collect();
    let img = Image { width: n, height: n, rgba };
    drawn.push((g, img.clone()));
    Some(img)
}

/// Fine tooth with a few fibres.
fn paper(u: f32, v: f32) -> f32 {
    let tooth = fbm(u, v, 64, 2, 701);
    let fine = noise(u * 128.0, v * 128.0, 128, 703);
    let fibre = fbm(u, v * 0.25, 16, 2, 705);
    tooth * 0.55 + fine * 0.3 + fibre * 0.15
}

/// Threads over and under, with some slub.
fn canvas(u: f32, v: f32) -> f32 {
    let threads = 32.0;
    let (cu, cv) = ((u * threads).floor(), (v * threads).floor());
    let (fu, fv) = ((u * threads).fract(), (v * threads).fract());
    let over = ((cu + cv) as i32).rem_euclid(2) == 0;
    // The thread on top bulges across its cell.
    let bump = if over { (fv * std::f32::consts::PI).sin() } else { (fu * std::f32::consts::PI).sin() };
    let slub = fbm(u, v, 32, 2, 801);
    bump * 0.8 + slub * 0.2
}

/// Coarse, pitted, like rough plaster.
fn rough(u: f32, v: f32) -> f32 {
    let lumps = fbm(u, v, 8, 5, 901);
    let pits = smoothstep(0.62, 0.75, fbm(u, v, 32, 2, 903));
    lumps - pits * 0.35
}

/// Growth rings running across, wavering, with fine fibres along them.
fn wood(u: f32, v: f32) -> f32 {
    let rings = 9.0;
    let t = v * rings + 0.9 * (fbm(u, v, 3, 3, 1001) - 0.5) + 0.25 * (fbm(u, v, 8, 2, 1003) - 0.5);
    // Pale early wood between thin dark bands of late wood.
    let ring = (0.5 + 0.5 * (t * std::f32::consts::TAU).cos()).powi(6);
    // A streak per row of texels, long along the rings.
    let row = (v * 128.0).floor() as i32 % 128;
    let fibre = noise(u * 8.0 + 8.0 * hash(row, 0, 1005), 8.0 * hash(row, 1, 1007), 8, 1009);
    1.0 - (ring * 0.7 + fibre * 0.3)
}

/// Flat cells divided by cracks, like dried mud or flagstones.
fn cracks(u: f32, v: f32) -> f32 {
    let cells = 7;
    let (px, py) = (u * cells as f32, v * cells as f32);
    let (ci, cj) = (px.floor() as i32, py.floor() as i32);
    let (mut d1, mut d2) = (f32::MAX, f32::MAX);
    for j in -1..=1 {
        for i in -1..=1 {
            let (a, b) = (ci + i, cj + j);
            let (wa, wb) = (a.rem_euclid(cells), b.rem_euclid(cells));
            let fx = a as f32 + 0.15 + 0.7 * hash(wa, wb, 1101);
            let fy = b as f32 + 0.15 + 0.7 * hash(wa, wb, 1103);
            let d = ((px - fx).powi(2) + (py - fy).powi(2)).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    let crack = smoothstep(0.0, 0.12, d2 - d1);
    crack * (0.75 + 0.25 * fbm(u, v, 16, 3, 1105))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_stay_off_their_border_and_have_ink() {
        for s in Stamp::ALL {
            let img = built_in(s);
            let n = TIP as usize;
            let at = |x: usize, y: usize| img.rgba[(y * n + x) * 4];
            for i in 0..n {
                assert_eq!(at(i, 0), 0, "{s:?} touches the top");
                assert_eq!(at(0, i), 0, "{s:?} touches the left");
                assert_eq!(at(i, n - 1), 0, "{s:?} touches the bottom");
                assert_eq!(at(n - 1, i), 0, "{s:?} touches the right");
            }
            let inked = img.rgba.chunks_exact(4).filter(|p| p[0] > 128).count();
            assert!(inked > n * n / 100, "{s:?} is nearly empty");
        }
    }

    #[test]
    fn grain_values_are_spread_evenly() {
        for g in Grain::ALL.into_iter().skip(1) {
            let img = grain(g).unwrap();
            let mean = img.rgba.chunks_exact(4).map(|p| p[0] as f32).sum::<f32>() / (img.rgba.len() / 4) as f32;
            assert!((mean - 127.5).abs() < 2.0, "{g:?} mean {mean}");
        }
    }

    #[test]
    fn image_stamps_paint_the_mark_not_the_background() {
        let dir = std::env::temp_dir().join(format!("umber-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A black dot on white, and a white dot on black: both should paint the dot.
        for (ground, mark) in [(255u8, 0u8), (0, 255)] {
            let path = dir.join(format!("dot-{ground}.png"));
            let img = image::RgbaImage::from_fn(64, 64, |x, y| {
                let d = ((x as f32 - 31.5).powi(2) + (y as f32 - 31.5).powi(2)).sqrt();
                let c = if d < 12.0 { mark } else { ground };
                image::Rgba([c, c, c, 255])
            });
            img.save(&path).unwrap();
            let s = load_stamp(&path).unwrap();
            let n = TIP as usize;
            assert!(s.rgba[(n / 2 * n + n / 2) * 4] > 200, "the dot paints");
            assert!(s.rgba[(n / 8 * n + n / 8) * 4] < 20, "the background doesn't");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `UMBER_DUMP_TIPS=dir cargo test dump_tips` writes every stamp and grain as a PNG, to look at.
    #[test]
    fn dump_tips() {
        let Ok(dir) = std::env::var("UMBER_DUMP_TIPS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let save = |name: &str, img: &Image| {
            image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone()).unwrap().save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
        };
        for s in Stamp::ALL {
            save(&format!("tip-{s:?}"), &built_in(s));
        }
        for g in Grain::ALL.into_iter().skip(1) {
            save(&format!("grain-{g:?}"), &grain(g).unwrap());
        }
    }
}
