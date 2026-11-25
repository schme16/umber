//! Starter materials: steel, rust, wood, leather and the rest, drawn here as tiling texture
//! sets (colour, height, roughness, metalness), so the brush paints every channel of one at
//! once and a layer can be filled with one.

use glam::Vec2;

use crate::brush_texture::{Pixels, smoothstep, to8};
use crate::mesh::Image;

/// Drawn at this size, and tile.
const SIZE: u32 = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Material {
    Steel,
    BrushedSteel,
    PaintedMetal,
    Rust,
    Brass,
    Copper,
    Gold,
    Wood,
    Concrete,
    Leather,
    Slate,
    Moss,
    Rubber,
    Fabric,
    Iron,
    Aluminium,
    Chrome,
    Silver,
    Galvanised,
    Corrugated,
    Marble,
    Granite,
    Sandstone,
    Asphalt,
    Plaster,
    Cobblestone,
    Dirt,
    Sand,
    Gravel,
    Snow,
    Ice,
    Plastic,
    CarbonFibre,
    Ceramic,
    Bark,
    Grass,
    Skin,
    Bone,
}

impl Material {
    pub const ALL: [Material; 38] = [
        Material::Steel,
        Material::BrushedSteel,
        Material::PaintedMetal,
        Material::Rust,
        Material::Brass,
        Material::Copper,
        Material::Gold,
        Material::Wood,
        Material::Concrete,
        Material::Leather,
        Material::Slate,
        Material::Moss,
        Material::Rubber,
        Material::Fabric,
        Material::Iron,
        Material::Aluminium,
        Material::Chrome,
        Material::Silver,
        Material::Galvanised,
        Material::Corrugated,
        Material::Marble,
        Material::Granite,
        Material::Sandstone,
        Material::Asphalt,
        Material::Plaster,
        Material::Cobblestone,
        Material::Dirt,
        Material::Sand,
        Material::Gravel,
        Material::Snow,
        Material::Ice,
        Material::Plastic,
        Material::CarbonFibre,
        Material::Ceramic,
        Material::Bark,
        Material::Grass,
        Material::Skin,
        Material::Bone,
    ];

    /// Words to find it by on the shelf, and the filters it shows under.
    pub fn tags(self) -> &'static [&'static str] {
        match self {
            Material::Steel | Material::BrushedSteel => &["metal"],
            Material::PaintedMetal => &["metal", "painted"],
            Material::Rust => &["metal", "worn"],
            Material::Brass | Material::Copper | Material::Gold => &["metal"],
            Material::Wood => &["wood"],
            Material::Concrete | Material::Slate => &["stone"],
            Material::Leather | Material::Fabric => &["cloth"],
            Material::Moss => &["nature"],
            Material::Rubber => &["synthetic"],
            Material::Iron => &["metal"],
            Material::Aluminium => &["metal"],
            Material::Chrome => &["metal"],
            Material::Silver => &["metal"],
            Material::Galvanised => &["metal"],
            Material::Corrugated => &["metal", "worn"],
            Material::Marble => &["stone"],
            Material::Granite => &["stone"],
            Material::Sandstone => &["stone"],
            Material::Asphalt => &["stone", "ground"],
            Material::Plaster => &["stone", "painted"],
            Material::Cobblestone => &["stone", "ground"],
            Material::Dirt => &["ground"],
            Material::Sand => &["ground"],
            Material::Gravel => &["ground", "stone"],
            Material::Snow => &["ground", "nature"],
            Material::Ice => &["nature"],
            Material::Plastic => &["synthetic"],
            Material::CarbonFibre => &["synthetic"],
            Material::Ceramic => &["synthetic"],
            Material::Bark => &["wood", "nature"],
            Material::Grass => &["nature", "ground"],
            Material::Skin => &["organic"],
            Material::Bone => &["organic"],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Material::Steel => "Steel",
            Material::BrushedSteel => "Brushed steel",
            Material::PaintedMetal => "Painted metal",
            Material::Rust => "Rust",
            Material::Brass => "Brass",
            Material::Copper => "Copper",
            Material::Gold => "Gold",
            Material::Wood => "Wood",
            Material::Concrete => "Concrete",
            Material::Leather => "Leather",
            Material::Slate => "Slate",
            Material::Moss => "Moss",
            Material::Rubber => "Rubber",
            Material::Fabric => "Fabric",
            Material::Iron => "Cast iron",
            Material::Aluminium => "Aluminium",
            Material::Chrome => "Chrome",
            Material::Silver => "Silver",
            Material::Galvanised => "Galvanised steel",
            Material::Corrugated => "Corrugated metal",
            Material::Marble => "Marble",
            Material::Granite => "Granite",
            Material::Sandstone => "Sandstone",
            Material::Asphalt => "Asphalt",
            Material::Plaster => "Plaster",
            Material::Cobblestone => "Cobblestone",
            Material::Dirt => "Dirt",
            Material::Sand => "Sand",
            Material::Gravel => "Gravel",
            Material::Snow => "Snow",
            Material::Ice => "Ice",
            Material::Plastic => "Plastic",
            Material::CarbonFibre => "Carbon fibre",
            Material::Ceramic => "Ceramic",
            Material::Bark => "Bark",
            Material::Grass => "Grass",
            Material::Skin => "Skin",
            Material::Bone => "Bone",
        }
    }
}

/// A starter material as it's laid: how old it is and how worn, each 0..1. Both 0 is the
/// material as it comes. Saved as just the material's name then, as before there was age.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Starter {
    pub material: Material,
    /// Tarnish, patina, rust, fading, drying and grime, creeping in from the low spots.
    pub age: f32,
    /// Scratches, chips and edges rubbed smooth or through to what's under.
    pub wear: f32,
}

impl Starter {
    pub fn new(material: Material) -> Self {
        Self { material, age: 0.0, wear: 0.0 }
    }

    pub fn name(self) -> &'static str {
        self.material.name()
    }

    /// As it comes: no age, no wear.
    pub fn fresh(self) -> bool {
        self.key().1 == 0 && self.key().2 == 0
    }

    /// Ages and wears a percent apart draw the same.
    fn key(self) -> Key {
        let pct = |v: f32| (v.clamp(0.0, 1.0) * 100.0).round() as u8;
        (self.material, pct(self.age), pct(self.wear))
    }
}

impl From<Material> for Starter {
    fn from(m: Material) -> Self {
        Self::new(m)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Aged {
    material: Material,
    #[serde(default)]
    age: f32,
    #[serde(default)]
    wear: f32,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum SavedStarter {
    Plain(Material),
    Aged(Aged),
}

impl serde::Serialize for Starter {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.fresh() { self.material.serialize(s) } else { Aged { material: self.material, age: self.age, wear: self.wear }.serialize(s) }
    }
}

impl<'de> serde::Deserialize<'de> for Starter {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match SavedStarter::deserialize(d)? {
            SavedStarter::Plain(material) => Self::new(material),
            SavedStarter::Aged(a) => Self { material: a.material, age: a.age.clamp(0.0, 1.0), wear: a.wear.clamp(0.0, 1.0) },
        })
    }
}

/// A surface's colour (sRGB), roughness and metalness.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Look {
    pub colour: [f32; 3],
    pub rough: f32,
    pub metal: f32,
}

pub const fn look(colour: [f32; 3], rough: f32, metal: f32) -> Look {
    Look { colour, rough, metal }
}

pub const RUST: Look = look([0.42, 0.2, 0.09], 0.88, 0.0);
const BARE_STEEL: Look = look([0.58, 0.58, 0.6], 0.3, 1.0);
pub const LICHEN: Look = look([0.6, 0.62, 0.47], 0.92, 0.0);
pub const SOIL: Look = look([0.29, 0.23, 0.17], 0.95, 0.0);

/// How a material ages and wears: the rules a Weather node in a graph carries.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Weathering {
    /// With age, all over: this colour multiplied in, unevenly, and this much rougher.
    pub tone: [f32; 3],
    pub dull: f32,
    /// Bleached towards a pale, chalky grey, as sun does to paint, plastic, cloth and timber.
    pub fade: f32,
    /// A film that creeps out of the low spots in patches: tarnish, patina, rust, lichen, a
    /// dried or dirtied top.
    pub film: Option<Look>,
    /// How far the film gets at full age, 0..1, and how big its patches are (across the picture).
    pub reach: f32,
    pub patches: i32,
    /// Dirt settling in the cracks and running down in streaks.
    pub grime: f32,
    /// A coat that wears through to this at its edges, chips and scratches.
    pub under: Option<Look>,
    /// What's under the coat rusts where it shows, with age.
    pub under_rusts: bool,
    /// What a scuff or scratch shows when there's no coat: fresh wood, broken stone. `None`:
    /// metal brightens, anything else goes a little paler.
    pub scuff: Option<Look>,
    /// High spots rubbed smooth and bright (and clean of the film).
    pub polish: f32,
    /// Chips knocked out, this many cells across (0: none).
    pub chips: i32,
    /// Trodden or worn flat.
    pub flatten: f32,
}

pub const AGES: Weathering = Weathering {
    tone: [1.0; 3],
    dull: 0.1,
    fade: 0.0,
    film: None,
    reach: 0.6,
    patches: 4,
    grime: 0.4,
    under: None,
    under_rusts: false,
    scuff: None,
    polish: 0.4,
    chips: 0,
    flatten: 0.0,
};

/// What each material turns into with age, and what wear shows.
pub fn weathering(m: Material) -> Weathering {
    match m {
        Material::Steel => Weathering { tone: [0.9, 0.88, 0.86], dull: 0.15, film: Some(RUST), reach: 0.8, polish: 0.7, ..AGES },
        Material::BrushedSteel => Weathering { tone: [0.94, 0.92, 0.9], film: Some(look([0.52, 0.35, 0.2], 0.6, 0.3)), reach: 0.6, patches: 6, polish: 0.5, ..AGES },
        Material::PaintedMetal => Weathering {
            tone: [0.95, 0.95, 0.93],
            dull: 0.25,
            fade: 0.6,
            film: Some(RUST),
            reach: 0.35,
            patches: 5,
            grime: 0.5,
            under: Some(BARE_STEEL),
            under_rusts: true,
            chips: 18,
            polish: 0.0,
            ..AGES
        },
        Material::Rust => Weathering { tone: [0.8, 0.75, 0.7], dull: 0.05, film: Some(look([0.24, 0.11, 0.05], 0.95, 0.0)), reach: 0.7, patches: 5, grime: 0.3, under: Some(look([0.38, 0.37, 0.38], 0.45, 1.0)), chips: 24, ..AGES },
        Material::Brass => Weathering { tone: [0.78, 0.7, 0.52], dull: 0.15, film: Some(look([0.4, 0.33, 0.18], 0.5, 0.85)), reach: 0.6, grime: 0.35, polish: 0.8, ..AGES },
        Material::Copper => Weathering { tone: [0.72, 0.56, 0.48], dull: 0.15, film: Some(look([0.34, 0.6, 0.5], 0.85, 0.0)), reach: 0.8, grime: 0.3, polish: 0.8, ..AGES },
        Material::Gold => Weathering { tone: [0.97, 0.95, 0.9], dull: 0.05, grime: 0.3, polish: 0.6, ..AGES },
        Material::Wood => Weathering {
            tone: [0.85, 0.85, 0.88],
            dull: 0.15,
            fade: 0.55,
            film: Some(look([0.3, 0.29, 0.25], 0.85, 0.0)),
            reach: 0.35,
            patches: 6,
            grime: 0.45,
            scuff: Some(look([0.72, 0.56, 0.38], 0.6, 0.0)),
            ..AGES
        },
        Material::Concrete => Weathering {
            tone: [0.92, 0.92, 0.9],
            dull: 0.05,
            film: Some(look([0.26, 0.28, 0.22], 0.9, 0.0)),
            reach: 0.5,
            patches: 5,
            grime: 0.9,
            scuff: Some(look([0.66, 0.64, 0.6], 0.9, 0.0)),
            chips: 20,
            polish: 0.2,
            ..AGES
        },
        Material::Leather => Weathering {
            tone: [0.78, 0.72, 0.66],
            dull: 0.2,
            fade: 0.2,
            film: Some(look([0.5, 0.45, 0.38], 0.85, 0.0)),
            reach: 0.3,
            grime: 0.3,
            scuff: Some(look([0.62, 0.47, 0.34], 0.75, 0.0)),
            polish: 0.5,
            ..AGES
        },
        Material::Slate => Weathering { tone: [0.95, 0.95, 0.93], film: Some(LICHEN), reach: 0.45, patches: 9, scuff: Some(look([0.55, 0.56, 0.58], 0.6, 0.0)), chips: 16, polish: 0.3, ..AGES },
        Material::Moss => Weathering { tone: [0.9, 0.88, 0.75], fade: 0.2, film: Some(look([0.46, 0.38, 0.2], 0.95, 0.0)), reach: 0.85, grime: 0.1, under: Some(SOIL), polish: 0.0, flatten: 0.6, ..AGES },
        Material::Rubber => Weathering { fade: 0.55, scuff: Some(look([0.22, 0.22, 0.22], 0.75, 0.0)), polish: 0.6, ..AGES },
        Material::Fabric => Weathering { dull: 0.05, fade: 0.7, grime: 0.45, polish: 0.3, flatten: 0.4, ..AGES },
        Material::Iron => Weathering { tone: [0.9, 0.88, 0.86], film: Some(RUST), reach: 0.9, polish: 0.7, ..AGES },
        Material::Aluminium => Weathering { tone: [0.95; 3], dull: 0.2, film: Some(look([0.78, 0.78, 0.76], 0.85, 0.15)), reach: 0.7, patches: 6, grime: 0.35, polish: 0.6, ..AGES },
        Material::Chrome => Weathering {
            tone: [0.95, 0.94, 0.92],
            film: Some(look([0.42, 0.3, 0.2], 0.8, 0.3)),
            reach: 0.5,
            patches: 14,
            grime: 0.3,
            under: Some(look([0.5, 0.47, 0.43], 0.6, 1.0)),
            under_rusts: true,
            chips: 30,
            ..AGES
        },
        Material::Silver => Weathering { tone: [0.72, 0.65, 0.54], dull: 0.05, film: Some(look([0.3, 0.27, 0.23], 0.45, 0.9)), reach: 0.6, grime: 0.2, polish: 0.9, ..AGES },
        Material::Galvanised => Weathering { film: Some(look([0.76, 0.76, 0.73], 0.9, 0.05)), reach: 0.7, under: Some(BARE_STEEL), under_rusts: true, ..AGES },
        Material::Corrugated => Weathering { film: Some(RUST), reach: 0.9, grime: 0.5, polish: 0.5, ..AGES },
        Material::Marble => Weathering { tone: [0.97, 0.94, 0.85], dull: 0.3, grime: 0.5, scuff: Some(look([0.9, 0.9, 0.88], 0.6, 0.0)), chips: 18, polish: 0.0, flatten: 0.2, ..AGES },
        Material::Granite => Weathering { film: Some(LICHEN), reach: 0.4, patches: 8, polish: 0.6, chips: 16, ..AGES },
        Material::Sandstone => Weathering {
            tone: [0.9, 0.86, 0.8],
            film: Some(look([0.36, 0.31, 0.25], 0.95, 0.0)),
            reach: 0.4,
            grime: 0.7,
            scuff: Some(look([0.82, 0.68, 0.5], 0.9, 0.0)),
            chips: 14,
            polish: 0.0,
            flatten: 0.5,
            ..AGES
        },
        Material::Asphalt => Weathering { fade: 0.6, grime: 0.3, polish: 0.5, chips: 12, flatten: 0.5, ..AGES },
        Material::Plaster => Weathering {
            fade: 0.3,
            film: Some(look([0.5, 0.48, 0.4], 0.95, 0.0)),
            reach: 0.4,
            grime: 0.7,
            under: Some(look([0.6, 0.42, 0.35], 0.9, 0.0)),
            chips: 10,
            polish: 0.0,
            ..AGES
        },
        Material::Cobblestone => Weathering { film: Some(look([0.3, 0.38, 0.17], 0.95, 0.0)), reach: 0.6, patches: 10, grime: 0.5, polish: 0.8, ..AGES },
        Material::Dirt => Weathering { fade: 0.35, grime: 0.0, polish: 0.3, flatten: 0.7, ..AGES },
        Material::Sand => Weathering { fade: 0.2, film: Some(look([0.66, 0.6, 0.48], 0.95, 0.0)), reach: 0.4, grime: 0.0, polish: 0.0, flatten: 0.6, ..AGES },
        Material::Gravel => Weathering { film: Some(SOIL), reach: 0.6, patches: 8, grime: 0.3, flatten: 0.4, ..AGES },
        Material::Snow => Weathering { tone: [0.92; 3], film: Some(look([0.55, 0.54, 0.52], 0.5, 0.0)), reach: 0.6, grime: 0.6, under: Some(look([0.7, 0.76, 0.82], 0.08, 0.0)), polish: 0.0, flatten: 0.7, ..AGES },
        Material::Ice => Weathering { fade: 0.4, dull: 0.3, film: Some(look([0.88, 0.9, 0.93], 0.7, 0.0)), reach: 0.6, patches: 7, grime: 0.2, scuff: Some(look([0.9, 0.92, 0.95], 0.5, 0.0)), polish: 0.0, ..AGES },
        Material::Plastic => Weathering { fade: 0.6, dull: 0.2, polish: 0.3, ..AGES },
        Material::CarbonFibre => Weathering { tone: [1.04, 1.0, 0.92], dull: 0.25, fade: 0.25, grime: 0.2, scuff: Some(look([0.35, 0.35, 0.36], 0.5, 0.0)), chips: 30, polish: 0.0, ..AGES },
        Material::Ceramic => Weathering { tone: [0.97, 0.95, 0.9], dull: 0.08, grime: 0.6, under: Some(look([0.82, 0.74, 0.62], 0.9, 0.0)), chips: 14, polish: 0.0, ..AGES },
        Material::Bark => Weathering { fade: 0.4, film: Some(LICHEN), reach: 0.55, patches: 9, grime: 0.2, under: Some(look([0.55, 0.43, 0.31], 0.75, 0.0)), chips: 10, polish: 0.0, ..AGES },
        Material::Grass => Weathering { fade: 0.15, film: Some(look([0.58, 0.5, 0.27], 0.85, 0.0)), reach: 0.9, grime: 0.1, under: Some(SOIL), polish: 0.0, flatten: 0.6, ..AGES },
        Material::Skin => Weathering {
            tone: [0.95, 0.9, 0.85],
            dull: 0.15,
            film: Some(look([0.56, 0.4, 0.32], 0.6, 0.0)),
            reach: 0.25,
            patches: 30,
            grime: 0.25,
            scuff: Some(look([0.65, 0.3, 0.25], 0.4, 0.0)),
            polish: 0.0,
            ..AGES
        },
        Material::Bone => Weathering { tone: [0.95, 0.9, 0.78], film: Some(look([0.55, 0.42, 0.25], 0.7, 0.0)), reach: 0.6, patches: 5, grime: 0.5, polish: 0.6, chips: 14, ..AGES },
    }
}

/// Fine scratches lying four ways at odd angles, in short runs; more of them, and longer,
/// the higher `amount`.
/// The scratches' four sets of lines at `p` (how much of a line is there) and the noise that
/// decides which show: the part of [`scratches`] that doesn't depend on the amount.
fn scratch_lines(p: Vec2, seed: u32) -> ([f32; 4], [f32; 4]) {
    let line = |q: Vec2, n: i32, s: u32| (smoothstep(0.012, 0.0, (wavy_lines(q, n, 0.04, s) - 0.5).abs()), noise(p, 14, 2, s + 1));
    let l = [
        line(Vec2::new(p.x, p.x + 2.0 * p.y), 17, seed),
        line(Vec2::new(p.y, 2.0 * p.x - p.y), 13, seed + 4),
        line(Vec2::new(p.x, 3.0 * p.x + p.y), 11, seed + 8),
        line(Vec2::new(p.y, p.x - 3.0 * p.y), 9, seed + 12),
    ];
    (l.map(|(a, _)| a), l.map(|(_, b)| b))
}

/// Scratches at `amount` of wear, from [`scratch_lines`].
fn scratches(lines: &[f32; 4], noises: &[f32; 4], amount: f32) -> f32 {
    let from = 0.72 - 0.22 * amount;
    (0..4).map(|k| lines[k] * smoothstep(from, from + 0.12, noises[k])).sum::<f32>().min(1.0)
}

/// Noise in streaks running down the picture: `across` of them side by side, each changing
/// `down` times on its way down. Tiles.
fn drips(p: Vec2, across: i32, down: i32, seed: u32) -> f32 {
    let (x, y) = (p.x * across as f32, p.y * down as f32);
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |i: i32, j: i32| crate::brush_texture::hash(i.rem_euclid(across), j.rem_euclid(down), seed);
    let a = at(xi, yi) + (at(xi + 1, yi) - at(xi, yi)) * sx;
    let b = at(xi, yi + 1) + (at(xi + 1, yi + 1) - at(xi, yi + 1)) * sx;
    a + (b - a) * sy
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The noise [`weather`] reads at a texel. None of it depends on how old or worn, so it's
/// worked out once a material (see [`weather_noise`]) and dragging Age or Wear is only sums.
#[derive(Clone, Copy, Default)]
struct WeatherNoise {
    ragged: f32,
    /// The chip cell's distance and id, and its raggedness.
    chip_f1: f32,
    chip_id: f32,
    chip_jag: f32,
    lines: [f32; 4],
    line_noise: [f32; 4],
    age: f32,
    /// The film's patches and its ragged edge; its blotches.
    film: f32,
    film_fine: f32,
    streak: f32,
    grime: f32,
    rust: f32,
}

fn weather_noise_at(w: &Weathering, p: Vec2, seed: u32) -> WeatherNoise {
    let mut n = WeatherNoise { ragged: noise(p, 24, 4, seed + 20), age: noise(p, 3, 3, seed), ..Default::default() };
    if w.chips > 0 {
        // Cells pushed about, so chips come out ragged rather than round.
        let k = 0.6 / w.chips as f32;
        let q = p + k * Vec2::new(noise(p, w.chips * 3, 3, seed + 25) - 0.5, noise(p, w.chips * 3, 3, seed + 26) - 0.5);
        let (f1, _, id) = cells(q, w.chips, seed + 21);
        (n.chip_f1, n.chip_id, n.chip_jag) = (f1, id, noise(p, w.chips * 8, 3, seed + 22));
    }
    (n.lines, n.line_noise) = scratch_lines(p, seed + 23);
    if w.film.is_some() {
        // Ragged at its edge, and a faint stain ahead of it.
        n.film = 0.7 * noise(p, w.patches, 5, seed + 1) + 0.3 * noise(p, w.patches * 5, 3, seed + 2) + 0.06 * (noise(p, 160, 2, seed + 7) - 0.5);
        n.film_fine = 0.82 + 0.3 * noise(p, 64, 2, seed + 3) + 0.12 * (noise(p, w.patches * 3, 3, seed + 8) - 0.5);
    }
    if w.grime > 0.0 {
        // Streaks run down the picture, broken up.
        n.streak = smoothstep(0.62, 0.9, drips(p, 90, 5, seed + 4)) * smoothstep(0.4, 0.65, drips(p, 30, 3, seed + 5));
        n.grime = noise(p, 6, 4, seed + 6);
    }
    if w.under_rusts {
        n.rust = noise(p, 9, 3, seed + 24);
    }
    n
}

/// A material's weathering noise for every texel, kept for the last material asked for (72 MB
/// at 1024), so dragging Age or Wear doesn't work it out again.
fn weather_noise(m: Material, n: u32) -> std::sync::Arc<Vec<WeatherNoise>> {
    use std::sync::{Arc, Mutex};
    static KEPT: Mutex<Option<(Material, u32, Arc<Vec<WeatherNoise>>)>> = Mutex::new(None);
    if let Some((_, _, f)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(k, size, _)| *k == m && *size == n) {
        return f.clone();
    }
    let w = weathering(m);
    let seed = weather_seed(m);
    let mut f = vec![WeatherNoise::default(); (n * n) as usize];
    by_rows(&mut f, n, |f, x, y| *f = weather_noise_at(&w, Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32), seed));
    let f = Arc::new(f);
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((m, n, f.clone()));
    f
}

/// Age and wear laid over a texel, `soft` being the height around it.
fn weather(w: &Weathering, t: &mut Texel, nz: &WeatherNoise, soft: f32, age: f32, wear: f32) {
    // Below the height around it is a crack or a pit; above it, an edge or a bump.
    let cavity = ((soft - t.height) * 14.0).clamp(0.0, 1.0);
    let ridge = ((t.height - soft) * 14.0).clamp(0.0, 1.0);
    // Worn first: the masks, so polish can take off the film where it rubs.
    let (mut worn, mut chip, mut scratch) = (0.0, 0.0, 0.0);
    if wear > 0.0 {
        let from = 1.02 - 0.5 * wear;
        worn = smoothstep(from, from + 0.2, 0.7 * ridge + nz.ragged);
        if w.chips > 0 {
            let (f1, id) = (nz.chip_f1, nz.chip_id);
            if id < wear * 0.45 {
                let r = 0.12 + 0.3 * (id / (wear * 0.45).max(1e-3)) * wear + 0.35 * (nz.chip_jag - 0.5);
                chip = smoothstep(r, r - 0.03, f1);
            }
        }
        scratch = scratches(&nz.lines, &nz.line_noise, wear) * smoothstep(0.0, 0.25, wear);
    }
    if age > 0.0 {
        let a = age * (0.7 + 0.6 * nz.age);
        for (c, k) in t.colour.iter_mut().zip(w.tone) {
            *c *= 1.0 + (k - 1.0) * a;
        }
        t.rough += w.dull * a;
        if w.fade > 0.0 {
            let lum = 0.3 * t.colour[0] + 0.59 * t.colour[1] + 0.11 * t.colour[2];
            let pale = 0.38 + 0.55 * lum;
            t.colour = mix3(t.colour, [pale, pale, pale * 0.97], w.fade * a * 0.75);
            t.rough += 0.15 * w.fade * a;
        }
        if let Some(f) = w.film {
            let field = nz.film + 0.3 * cavity - 0.15 * ridge;
            let from = 0.74 - 0.44 * age * w.reach;
            let clean = 1.0 - w.polish * worn;
            let film = smoothstep(from, from + 0.025, field) * clean;
            let stain = smoothstep(from - 0.07, from, field) * clean * 0.3;
            // Thicker and darker towards the middle of a patch, and blotchy all through.
            let depth = smoothstep(from, from + 0.18, field);
            let fine = nz.film_fine;
            let colour = f.colour.map(|c| c * fine * (1.08 - 0.22 * depth));
            t.colour = mix3(t.colour, colour, stain.max(film));
            t.rough = lerp(t.rough, f.rough, film);
            t.metal = lerp(t.metal, f.metal, film);
            t.height += 0.004 * film + 0.006 * depth * film;
        }
        if w.grime > 0.0 {
            let g = (w.grime * age * (1.2 * cavity + 0.5 * nz.streak + 0.3 * nz.grime) * (1.0 - 0.7 * worn)).min(0.85);
            t.colour = mix3(t.colour, [0.15, 0.12, 0.09], g * 0.75);
            t.rough += 0.15 * g;
            t.metal *= 1.0 - 0.6 * g;
        }
    }
    if wear > 0.0 {
        if let Some(u) = w.under {
            let mut u = u;
            if w.under_rusts {
                let r = age * smoothstep(0.35, 0.6, nz.rust);
                u = Look { colour: mix3(u.colour, RUST.colour, r), rough: lerp(u.rough, RUST.rough, r), metal: lerp(u.metal, RUST.metal, r) };
            }
            let bare = worn.max(chip).max(scratch);
            t.colour = mix3(t.colour, u.colour, bare);
            t.rough = lerp(t.rough, u.rough, bare);
            t.metal = lerp(t.metal, u.metal, bare);
            t.height -= 0.03 * worn.max(chip) + 0.006 * scratch;
        } else {
            let polish = w.polish * worn;
            t.rough *= 1.0 - 0.65 * polish;
            let scuffed = (scratch + chip).min(1.0);
            match w.scuff {
                Some(s) => {
                    let k = scuffed * 0.8 + worn * (1.0 - w.polish) * 0.4;
                    t.colour = mix3(t.colour, s.colour, k);
                    t.rough = lerp(t.rough, s.rough, k);
                }
                None if t.metal > 0.5 => {
                    t.colour = t.colour.map(|c| c * (1.0 + 0.08 * polish + 0.2 * scratch));
                    t.rough += 0.1 * scratch;
                }
                None => {
                    let k = scuffed * 0.5 + worn * (1.0 - w.polish) * 0.25;
                    t.colour = mix3(t.colour, t.colour.map(|c| 0.25 + 0.75 * c), k);
                    t.rough += 0.15 * k;
                }
            }
            t.height -= 0.035 * chip + 0.005 * scratch;
        }
        t.height = lerp(t.height, soft, w.flatten * wear);
    }
    t.rough = t.rough.clamp(0.02, 1.0);
    t.metal = t.metal.clamp(0.0, 1.0);
}

/// Heights averaged over about 1% of the picture (a box, twice each way, wrapping).
fn soften(t: &[Texel], n: u32) -> Vec<f32> {
    let heights: Vec<f32> = t.iter().map(|t| t.height).collect();
    soften_heights(&heights, n, (n / 96).max(2) as usize)
}

/// How wide, in texels, a Soften of `radius` (a fraction of the picture) averages at size `n`.
pub(crate) fn soften_reach(radius: f32, n: u32) -> usize {
    ((radius.clamp(0.0, 0.2) * n as f32) as usize).max(2)
}

/// `heights` (`n` across) averaged by a box `2r + 1` wide, twice each way, wrapping.
pub(crate) fn soften_heights(heights: &[f32], n: u32, r: usize) -> Vec<f32> {
    let n = n as usize;
    let w = (2 * r + 1) as f32;
    // One pass along rows of `src`, written transposed, so two passes cover both ways. A band
    // of rows per core, each writing its own band of columns, stitched together after.
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, n);
    let band = n.div_ceil(threads);
    let pass = |src: &[f32]| -> Vec<f32> {
        let parts: Vec<(usize, Vec<f32>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..n)
                .step_by(band)
                .map(|y0| {
                    scope.spawn(move || {
                        let rows = band.min(n - y0);
                        // Transposed: for each x, this band's rows in order.
                        let mut part = vec![0.0; rows * n];
                        for (j, y) in (y0..y0 + rows).enumerate() {
                            let row = &src[y * n..(y + 1) * n];
                            let mut sum: f32 = (0..=2 * r).map(|k| row[(k + n * 8 - r) % n]).sum();
                            for x in 0..n {
                                part[x * rows + j] = sum / w;
                                sum += row[(x + r + 1) % n] - row[(x + n * 8 - r) % n];
                            }
                        }
                        (y0, part)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("blur worker")).collect()
        });
        let mut out = vec![0.0; src.len()];
        for (y0, part) in parts {
            let rows = part.len() / n;
            for x in 0..n {
                out[x * n + y0..x * n + y0 + rows].copy_from_slice(&part[x * rows..(x + 1) * rows]);
            }
        }
        out
    };
    pass(&pass(&pass(&pass(heights))))
}

/// One texel: sRGB colour, height (0.5 flat), roughness, metalness.
#[derive(Clone)]
struct Texel {
    colour: [f32; 3],
    height: f32,
    rough: f32,
    metal: f32,
}

/// Noise that tiles over the picture, `cells` across it.
fn noise(p: Vec2, cells: i32, octaves: u32, seed: u32) -> f32 {
    crate::brush_texture::fbm(p.x, p.y, cells, octaves, seed)
}

/// Noise that changes only down the picture, `cells` times, and tiles: for grain, brushing and
/// layers that run one way.
fn lines(p: Vec2, cells: i32, seed: u32) -> f32 {
    wavy_lines(p, cells, 0.15, seed)
}

/// [`lines`] that wander by up to `wobble` of the picture.
fn wavy_lines(p: Vec2, cells: i32, wobble: f32, seed: u32) -> f32 {
    let wobble = wobble * noise(p, 4, 2, seed + 1);
    crate::brush_texture::noise(0.5, (p.y + wobble).rem_euclid(1.0) * cells as f32, cells, seed)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// A metal: `base` colour, its roughness wandering by `wander` over smudges and fine scratches.
fn metal(p: Vec2, base: [f32; 3], rough: f32, wander: f32, seed: u32) -> Texel {
    // Broad smudges: the tone and roughness drift over the sheet.
    let smudge = noise(p, 4, 4, seed);
    // Fingerprints and wipes: patches a little rougher, with a fine whorl in them.
    let prints = smoothstep(0.6, 0.85, noise(p, 7, 3, seed + 3)) * (0.5 + 0.5 * noise(p, 90, 2, seed + 4));
    // Fine scratches lying four ways at odd angles, sparse, in short runs.
    let scratch = |q: Vec2, n: i32, s: u32| {
        smoothstep(0.01, 0.0, (wavy_lines(q, n, 0.04, s) - 0.5).abs()) * smoothstep(0.62, 0.8, noise(p, 16, 2, s + 1))
    };
    let scratches = (scratch(Vec2::new(p.x, p.x + 2.0 * p.y), 13, seed + 7)
        + scratch(Vec2::new(p.y, 2.0 * p.x - p.y), 11, seed + 11)
        + scratch(Vec2::new(p.x, 3.0 * p.x + p.y), 9, seed + 15)
        + scratch(Vec2::new(p.y, p.x - 3.0 * p.y), 7, seed + 17))
        .min(1.0);
    // The odd small dent.
    let (f1, _, id) = cells(p, 12, seed + 19);
    let dent = smoothstep(0.12, 0.0, f1) * (id > 0.9) as u8 as f32;
    let tone = 0.9 + 0.12 * smudge - 0.04 * prints;
    Texel {
        colour: base.map(|c| c * tone),
        height: 0.5 - 0.008 * scratches - 0.03 * dent,
        rough: (rough + wander * (smudge - 0.5) * 2.0 + 0.12 * prints + 0.12 * scratches).clamp(0.02, 1.0),
        metal: 1.0,
    }
}

/// Scattered cells that tile, `n` across: the distance to the nearest centre and to the next
/// (as fractions of a cell), and a number 0..1 for the nearest.
fn cells(p: Vec2, n: i32, seed: u32) -> (f32, f32, f32) {
    let q = p * n as f32;
    let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
    let (mut f1, mut f2, mut id) = (f32::MAX, f32::MAX, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (ix + dx, iy + dy);
            let (wx, wy) = (cx.rem_euclid(n), cy.rem_euclid(n));
            let h = |k: u32| crate::brush_texture::hash(wx, wy, seed + k);
            let c = Vec2::new(cx as f32 + 0.1 + 0.8 * h(0), cy as f32 + 0.1 + 0.8 * h(1));
            let d = (q - c).length();
            if d < f1 {
                (f2, f1, id) = (f1, d, h(2));
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    (f1, f2, id)
}

/// Stones packed in a bed: how far into a stone (0 at its edge, about 1 at its middle), and
/// which stone.
fn stones(p: Vec2, n: i32, seed: u32) -> (f32, f32) {
    let (f1, f2, id) = cells(p, n, seed);
    (((f2 - f1) * 2.2).min(1.0), id)
}

fn texel(m: Material, p: Vec2) -> Texel {
    match m {
        Material::Steel => {
            // Rolled steel: faint mill streaks along the roll under the wear.
            let mut t = metal(p, [0.62, 0.63, 0.65], 0.35, 0.12, 11);
            let mill = wavy_lines(Vec2::new(p.y, p.x), 24, 0.02, 12);
            t.colour = t.colour.map(|c| c * (0.96 + 0.06 * mill));
            t.rough += 0.06 * (mill - 0.5);
            t
        }
        Material::Gold => {
            // Polished gold: smoother than the rest, warm in the low spots.
            let mut t = metal(p, [1.0, 0.78, 0.34], 0.2, 0.06, 13);
            let low = smoothstep(0.6, 0.8, noise(p, 5, 3, 14));
            t.colour = mix3(t.colour, [0.85, 0.55, 0.22], low * 0.35);
            t
        }
        Material::Brass => {
            let mut t = metal(p, [0.85, 0.68, 0.36], 0.32, 0.1, 17);
            // A little tarnish gathering in patches.
            let tarnish = smoothstep(0.55, 0.75, noise(p, 3, 4, 19));
            t.colour = mix3(t.colour, [0.42, 0.36, 0.22], tarnish * 0.6);
            t.rough += 0.25 * tarnish;
            t
        }
        Material::Copper => {
            let mut t = metal(p, [0.78, 0.42, 0.26], 0.3, 0.1, 23);
            // Green verdigris in the low spots.
            let verdigris = smoothstep(0.62, 0.78, noise(p, 4, 5, 29));
            t.colour = mix3(t.colour, [0.36, 0.62, 0.5], verdigris);
            t.metal = 1.0 - verdigris;
            t.rough = t.rough * (1.0 - verdigris) + 0.85 * verdigris;
            t.height += 0.03 * verdigris;
            t
        }
        Material::BrushedSteel => {
            // Brushed steel: fine lines running one way at several widths, the odd deeper
            // scratch across them, and the brushing a little uneven over the sheet.
            let fine = wavy_lines(p, 384, 0.006, 31);
            let mid = wavy_lines(p, 96, 0.008, 33);
            let broad = noise(p, 3, 3, 35);
            let l = fine * 0.55 + mid * 0.3 + broad * 0.15;
            let deep = smoothstep(0.01, 0.0, (wavy_lines(Vec2::new(p.x, p.x + p.y * 3.0), 23, 0.05, 36) - 0.5).abs()) * smoothstep(0.6, 0.75, noise(p, 5, 3, 37));
            let shade = 0.54 + 0.14 * l - 0.06 * deep;
            Texel { colour: [shade, shade * 1.01, shade * 1.04], height: 0.5 + 0.012 * (l - 0.5) - 0.02 * deep, rough: 0.26 + 0.16 * l + 0.1 * (broad - 0.5) + 0.15 * deep, metal: 1.0 }
        }
        Material::PaintedMetal => {
            // Industrial paint over steel: an orange-peel skin, small chips with a raised lip of
            // paint round them, and scratches through to the metal.
            let peel = noise(p, 160, 1, 36);
            let chip_field = noise(p, 14, 5, 37) * 0.75 + noise(p, 48, 2, 38) * 0.25;
            let chips = smoothstep(0.7, 0.74, chip_field);
            let lip = smoothstep(0.66, 0.7, chip_field) * (1.0 - chips);
            let scratch = smoothstep(0.012, 0.0, (wavy_lines(Vec2::new(p.x * 0.5 + p.y * 0.5, p.y - p.x * 0.5), 31, 0.05, 39) - 0.5).abs())
                * smoothstep(0.55, 0.7, noise(p, 6, 3, 40));
            let bare = (chips + scratch).min(1.0);
            let paint = [0.16, 0.3, 0.44].map(|c| c * (0.93 + 0.1 * noise(p, 8, 3, 43)));
            let steel = metal(p, [0.55, 0.56, 0.58], 0.4, 0.1, 41);
            Texel {
                colour: mix3(paint, steel.colour, bare),
                height: 0.52 + 0.008 * (peel - 0.5) + 0.015 * lip - 0.04 * bare,
                rough: (0.38 + 0.08 * peel) * (1.0 - bare) + steel.rough * bare,
                metal: bare,
            }
        }
        Material::Rust => {
            // Steel gone to rust: a dark crust, powdery orange blooms, flakes lifting at their
            // edges, and pits eaten into it.
            let crust = noise(p, 4, 5, 47);
            let bloom = smoothstep(0.5, 0.8, noise(p, 10, 4, 48)) * noise(p, 64, 2, 49);
            let (f1, f2, flake_id) = cells(p, 18, 50);
            let edge = smoothstep(0.08, 0.0, f2 - f1);
            let lifted = (flake_id > 0.6) as u8 as f32 * smoothstep(0.0, 0.35, f1);
            let pits = smoothstep(0.8, 0.88, noise(p, 90, 2, 53));
            let dark = mix3([0.3, 0.13, 0.06], [0.16, 0.07, 0.04], crust);
            let colour = mix3(dark, [0.66, 0.34, 0.13], bloom * 0.8).map(|c| c * (1.0 - 0.35 * pits) * (1.0 - 0.25 * edge));
            Texel {
                colour,
                height: 0.5 + 0.05 * (crust - 0.5) + 0.03 * lifted + 0.02 * bloom - 0.04 * edge - 0.05 * pits,
                rough: 0.82 + 0.12 * bloom,
                metal: 0.0,
            }
        }
        Material::Wood => {
            // Flat-sawn: growth rings warped into long arcs, pores running with the grain,
            // the dark latewood a little lower and rougher, and colour drifting board to board.
            let warp = noise(p, 2, 4, 59) * 0.7 + noise(p, 6, 3, 60) * 0.12;
            let ring = (p.x * 20.0 + warp * 6.0).rem_euclid(1.0);
            let late = smoothstep(0.6, 0.82, ring) * (1.0 - smoothstep(0.9, 1.0, ring));
            let pores = lines(Vec2::new(p.y, p.x), 180, 61);
            let pore = smoothstep(0.7, 0.85, pores);
            let streak = noise(p, 12, 2, 63);
            let early = mix3([0.66, 0.46, 0.27], [0.58, 0.38, 0.21], streak);
            let colour = mix3(early, [0.43, 0.27, 0.14], late * 0.6).map(|c| c * (1.0 - 0.2 * pore));
            Texel { colour, height: 0.5 - 0.025 * late - 0.03 * pore + 0.01 * (streak - 0.5), rough: 0.5 + 0.12 * late + 0.15 * pore, metal: 0.0 }
        }
        Material::Concrete => {
            // Cast concrete: broad stains and run-off, fine aggregate, sand grain and air pores.
            let stain = noise(p, 3, 4, 67);
            let runoff = wavy_lines(Vec2::new(p.y, p.x), 24, 0.05, 68) * noise(p, 2, 2, 69);
            let (inside, id) = stones(p, 40, 70);
            let aggregate = smoothstep(0.2, 0.5, inside) * (id > 0.55) as u8 as f32;
            let sand = noise(p, 192, 2, 72);
            let pores = smoothstep(0.82, 0.88, noise(p, 64, 2, 71));
            let tone = 0.52 + 0.1 * (stain - 0.5) - 0.06 * smoothstep(0.5, 0.8, runoff) + 0.06 * (sand - 0.5);
            let base = [tone * 1.0, tone * 0.98, tone * 0.94];
            let stone = [tone * 1.08, tone * 1.04, tone * 0.98];
            let colour = mix3(base, stone, aggregate * 0.6).map(|c| c * (1.0 - 0.45 * pores));
            Texel { colour, height: 0.5 + 0.03 * (stain - 0.5) + 0.015 * aggregate + 0.01 * (sand - 0.5) - 0.07 * pores, rough: 0.86 + 0.08 * sand - 0.1 * aggregate, metal: 0.0 }
        }
        Material::Leather => {
            // Full-grain leather: a pebbled grain of small domes with creases between, larger
            // wrinkles where it flexes, pores, and smoother, lighter patches worn by hands.
            let (f1, f2, id) = cells(p, 56, 73);
            let pebble = smoothstep(0.0, 0.45, f2 - f1);
            let wrinkle = smoothstep(0.02, 0.0, (wavy_lines(Vec2::new(p.x, p.x + p.y), 9, 0.3, 74) - 0.5).abs()) * noise(p, 5, 3, 75);
            let pores = smoothstep(0.82, 0.9, noise(p, 160, 1, 76));
            let wear = smoothstep(0.55, 0.8, noise(p, 4, 4, 77));
            let tone = noise(p, 4, 3, 79);
            let colour = mix3([0.42, 0.24, 0.14], [0.3, 0.16, 0.09], tone)
                .map(|c| c * (0.86 + 0.14 * pebble + 0.04 * id - 0.25 * wrinkle - 0.1 * pores));
            let colour = mix3(colour, [0.52, 0.33, 0.2], wear * 0.4);
            Texel {
                colour,
                height: 0.5 + 0.035 * pebble * (1.0 - 0.6 * wear) - 0.04 * wrinkle - 0.01 * pores,
                rough: 0.58 + 0.12 * (1.0 - pebble) + 0.1 * wrinkle - 0.2 * wear,
                metal: 0.0,
            }
        }
        Material::Slate => {
            // Cleft slate: stepped terraces where it split, dark blue-grey with ochre staining
            // along the steps.
            let layer = lines(p, 10, 83) * 0.65 + noise(p, 5, 3, 85) * 0.35;
            let step = (layer * 7.0).floor() / 7.0;
            let edge = smoothstep(0.85, 1.0, (layer * 7.0).fract());
            let grain = noise(p, 96, 2, 89);
            let stain = smoothstep(0.55, 0.8, noise(p, 6, 3, 87)) * edge;
            // Each terrace its own shade; the broken edges lighter where fresh stone shows.
            let shade = crate::brush_texture::hash((step * 7.0) as i32, 0, 88);
            let tone = 0.22 + 0.1 * shade + 0.05 * (grain - 0.5) + 0.08 * edge;
            let colour = mix3([tone * 0.9, tone * 0.95, tone * 1.05], [0.45, 0.33, 0.18], stain * 0.6);
            Texel { colour, height: 0.5 + 0.3 * (step - 0.5) + 0.02 * (grain - 0.5), rough: 0.62 + 0.1 * grain - 0.15 * edge, metal: 0.0 }
        }
        Material::Moss => {
            // Cushion moss: domed clumps of fine fronds, dark in the gaps, the tips catching the
            // light yellow-green, and a few brown dried patches.
            let warp = Vec2::new(noise(p, 8, 3, 95), noise(p, 8, 3, 96)) * 0.06;
            let (f1, _, id) = cells(p + warp, 10, 97);
            let lump = noise(p, 24, 3, 98);
            let dome = (smoothstep(0.75, 0.15, f1) * (0.7 + 0.3 * id) * 0.7 + lump * 0.3).min(1.0);
            let fronds = noise(p, 96, 2, 101) * 0.6 + noise(p, 200, 1, 102) * 0.4;
            let tips = smoothstep(0.6, 0.85, fronds) * dome;
            let dry = smoothstep(0.62, 0.8, noise(p, 5, 3, 103));
            let colour = mix3([0.06, 0.12, 0.03], [0.28, 0.42, 0.08], dome * 0.7 + fronds * 0.3);
            let colour = mix3(mix3(colour, [0.55, 0.62, 0.2], tips * 0.6), [0.4, 0.3, 0.14], dry * 0.6);
            Texel { colour, height: 0.3 + 0.45 * dome + 0.06 * fronds, rough: 0.9 + 0.05 * (1.0 - tips), metal: 0.0 }
        }
        Material::Rubber => {
            // Moulded rubber: a fine stipple, dusty where it's rough and rubbed smooth where
            // it wears.
            let stipple = noise(p, 160, 1, 103);
            let wear = noise(p, 5, 4, 104);
            let dust = smoothstep(0.55, 0.8, noise(p, 12, 3, 105)) * (1.0 - wear);
            let rubbed = smoothstep(0.6, 0.8, wear);
            let tone = 0.075 + 0.02 * stipple + 0.08 * dust;
            Texel { colour: [tone, tone, tone * 1.02], height: 0.5 + 0.02 * (stipple - 0.5) * (1.0 - rubbed), rough: 0.72 + 0.15 * dust - 0.25 * rubbed, metal: 0.0 }
        }
        Material::Fabric => {
            // Denim: a 2/1 twill of indigo warp over pale weft, each thread its own shade,
            // fibres along the threads and a little fuzz.
            let n = 128.0;
            let (u, v) = (p.x * n, p.y * n);
            let (ui, vi) = (u.floor(), v.floor());
            let warp_up = ((ui as i32 - vi as i32).rem_euclid(3)) < 2;
            let thread = crate::brush_texture::hash(ui as i32, if warp_up { 0 } else { vi as i32 }, 107);
            let across = if warp_up { u.fract() } else { v.fract() };
            let round = (across * std::f32::consts::PI).sin();
            let fibre = noise(p, 256, 1, 109);
            let fuzz = noise(p, 128, 2, 111);
            // Faded where it's worn, as denim goes.
            let fade = smoothstep(0.45, 0.85, noise(p, 4, 4, 113));
            let indigo = mix3(mix3([0.13, 0.19, 0.34], [0.2, 0.27, 0.43], thread * 0.6 + fibre * 0.4), [0.42, 0.5, 0.62], fade * 0.6);
            let weft = mix3([0.66, 0.66, 0.62], [0.56, 0.56, 0.54], thread);
            let colour = (if warp_up { indigo } else { mix3(weft, indigo, 0.25) }).map(|c| c * (0.8 + 0.2 * round) * (0.93 + 0.07 * fuzz));
            Texel { colour, height: 0.5 + 0.07 * (round - 0.5) + 0.015 * (fibre - 0.5), rough: 0.85 + 0.1 * fuzz, metal: 0.0 }
        }
        Material::Iron => {
            // Dark, sand-cast: a fine pitted skin, rougher than steel.
            let mut t = metal(p, [0.3, 0.3, 0.31], 0.62, 0.1, 211);
            let pits = smoothstep(0.7, 0.8, noise(p, 64, 2, 213));
            t.colour = t.colour.map(|c| c * (1.0 - 0.35 * pits));
            t.height -= 0.04 * pits;
            t.rough += 0.15 * pits;
            t
        }
        Material::Aluminium => {
            // Satin aluminium: a soft sheen with a faint brushed grain and a pale oxide bloom.
            let mut t = metal(p, [0.8, 0.81, 0.83], 0.42, 0.08, 217);
            let grain = wavy_lines(p, 220, 0.01, 218);
            let bloom = smoothstep(0.6, 0.85, noise(p, 4, 4, 216));
            t.colour = mix3(t.colour.map(|c| c * (0.97 + 0.05 * grain)), [0.76, 0.77, 0.78], bloom * 0.5);
            t.rough += 0.05 * (grain - 0.5) + 0.15 * bloom;
            t
        }
        Material::Chrome => {
            // Chrome: near-mirror, only smudges and the faintest wipe marks show.
            let mut t = metal(p, [0.88, 0.89, 0.9], 0.06, 0.03, 219);
            let wipe = wavy_lines(Vec2::new(p.x + p.y, p.y), 30, 0.2, 220);
            t.rough = (0.05 + 0.04 * smoothstep(0.5, 0.9, noise(p, 6, 3, 221)) + 0.02 * wipe).clamp(0.02, 1.0);
            t.height = 0.5;
            t
        }
        Material::Silver => {
            let mut t = metal(p, [0.95, 0.93, 0.88], 0.2, 0.06, 223);
            // Tarnish darkening in patches.
            let tarnish = smoothstep(0.55, 0.8, noise(p, 3, 4, 227));
            t.colour = mix3(t.colour, [0.42, 0.38, 0.34], tarnish * 0.55);
            t.rough += 0.2 * tarnish;
            t
        }
        Material::Galvanised => {
            // Zinc spangle: flat crystals with feathered edges, each catching the light a little
            // differently, dulled in patches by white rust.
            let (f1, f2, id) = cells(p, 18, 229);
            let edge = smoothstep(0.03, 0.0, f2 - f1);
            let feather = wavy_lines(Vec2::new(p.x + p.y * (id * 4.0).floor(), p.y), 120, 0.05, 230);
            let dull = smoothstep(0.6, 0.85, noise(p, 5, 4, 234));
            let shade = 0.64 + 0.09 * id + 0.03 * feather - 0.015 * edge;
            let colour = mix3([shade * 0.97, shade * 0.98, shade], [0.72, 0.73, 0.72], dull * 0.6);
            Texel { colour, height: 0.5 - 0.006 * edge, rough: 0.26 + 0.16 * (1.0 - id) + 0.04 * feather + 0.35 * dull, metal: 1.0 - 0.6 * dull }
        }
        Material::Corrugated => {
            // Ridges running down the sheet, painted, with rust bleeding down in streaks from
            // the top and gathering in the troughs.
            let ridge = (p.x * 16.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let streak = wavy_lines(Vec2::new(p.y, p.x), 48, 0.01, 233) * noise(p, 3, 3, 235);
            let rust = smoothstep(0.5, 0.8, streak * 0.6 + noise(p, 6, 4, 237) * 0.5 + (1.0 - ridge) * 0.15);
            let chips = smoothstep(0.75, 0.8, noise(p, 30, 3, 238)) * ridge;
            let paint = [0.55, 0.57, 0.58].map(|c| c * (0.85 + 0.2 * ridge));
            let colour = mix3(mix3(paint, [0.42, 0.2, 0.08], rust), [0.5, 0.5, 0.52], chips);
            Texel {
                colour,
                height: 0.35 + 0.3 * ridge - 0.01 * chips,
                rough: 0.5 + 0.4 * rust - 0.15 * chips,
                metal: chips,
            }
        }
        Material::Marble => {
            // Carrara: a network of warped grey veins with finer branches, faint warm clouds,
            // polished.
            let warp = noise(p, 3, 5, 241) * 2.5 + noise(p, 8, 3, 242) * 0.6;
            let main = ((p.x * 2.0 + p.y) * std::f32::consts::TAU + warp * 3.0).sin().abs();
            let branch = ((p.x - p.y * 2.0) * 2.0 * std::f32::consts::TAU + noise(p, 5, 4, 243) * 6.0).sin().abs();
            let hair = ((p.x * 3.0 + p.y * 2.0) * std::f32::consts::TAU + noise(p, 12, 3, 244) * 9.0).sin().abs();
            let vein = (1.0 - main).powf(14.0) * 0.75 + (1.0 - branch).powf(22.0) * 0.45 + (1.0 - hair).powf(40.0) * 0.3;
            let cloud = noise(p, 4, 4, 245);
            let white = [0.93, 0.92, 0.9].map(|c| c - 0.05 * cloud);
            let colour = mix3(mix3(white, [0.9, 0.86, 0.8], cloud * 0.3), [0.42, 0.43, 0.47], vein.min(1.0));
            Texel { colour, height: 0.5 - 0.004 * vein, rough: 0.1 + 0.05 * cloud + 0.06 * vein, metal: 0.0 }
        }
        Material::Granite => {
            // Polished granite: interlocking grains at two sizes, black mica, pink feldspar,
            // glassy grey quartz and white, with the odd pit in the polish.
            let (f1a, f2a, ida) = cells(p, 48, 247);
            let (f1b, _, idb) = cells(p, 110, 248);
            let big = smoothstep(0.02, 0.06, f2a - f1a);
            let (id, edge) = if (ida * 5.3).fract() < 0.45 { (ida, 1.0 - big) } else { (idb, smoothstep(0.3, 0.1, f1b)) };
            let mineral = |i: f32| {
                if i < 0.22 {
                    ([0.07, 0.07, 0.08], 0.1)
                } else if i < 0.48 {
                    ([0.7, 0.58, 0.54], 0.2)
                } else if i < 0.68 {
                    ([0.86, 0.86, 0.84], 0.18)
                } else {
                    ([0.5, 0.5, 0.52], 0.08)
                }
            };
            let (col, rough) = mineral(id);
            let pits = smoothstep(0.88, 0.94, noise(p, 120, 1, 250));
            let colour = col.map(|c| c * (0.9 + 0.12 * noise(p, 8, 3, 249)) * (1.0 - 0.15 * edge));
            Texel { colour, height: 0.5 - 0.02 * pits, rough: rough + 0.04 * edge + 0.5 * pits, metal: 0.0 }
        }
        Material::Sandstone => {
            // Sandstone: wavy bedding layers with cross-bedding between, iron staining in bands,
            // grit, and pits where softer grains weathered out.
            let warp = noise(p, 3, 4, 250) * 0.15;
            let bed = wavy_lines(Vec2::new(p.x, p.y + warp), 18, 0.03, 251);
            let cross = wavy_lines(Vec2::new(p.x, p.y + p.x), 40, 0.05, 252) * smoothstep(0.4, 0.7, noise(p, 4, 3, 253));
            let stain = smoothstep(0.45, 0.8, wavy_lines(Vec2::new(p.x, p.y + warp), 5, 0.1, 254));
            let grit = noise(p, 160, 1, 255) * 0.6 + noise(p, 64, 2, 256) * 0.4;
            let pits = smoothstep(0.82, 0.9, noise(p, 70, 2, 257));
            let band = bed * 0.7 + cross * 0.3;
            let colour = mix3([0.8, 0.65, 0.45], [0.64, 0.47, 0.3], band);
            let colour = mix3(colour, [0.6, 0.32, 0.16], stain * 0.45).map(|c| c * (0.88 + 0.16 * grit) * (1.0 - 0.3 * pits));
            Texel { colour, height: 0.5 + 0.06 * (band - 0.5) + 0.02 * grit - 0.05 * pits, rough: 0.9 + 0.05 * grit, metal: 0.0 }
        }
        Material::Asphalt => {
            // Road asphalt: stones at two sizes in a dark binder worn grey where tyres run, fine
            // grit, a network of cracks and a dark oil stain or two.
            let (inside, id) = stones(p, 40, 257);
            let (inside2, id2) = stones(p, 110, 258);
            let big = smoothstep(0.2, 0.45, inside) * (id > 0.55) as u8 as f32;
            let small = smoothstep(0.25, 0.5, inside2) * (id2 > 0.5) as u8 as f32 * (1.0 - big);
            let wear = noise(p, 4, 4, 259);
            let (f1, f2, _) = cells(p, 4, 260);
            let crack = smoothstep(0.012, 0.0, f2 - f1 + 0.01 * noise(p, 40, 2, 261)) * smoothstep(0.4, 0.6, noise(p, 3, 2, 262));
            let oil = smoothstep(0.7, 0.85, noise(p, 3, 3, 263));
            let grit = noise(p, 200, 1, 264);
            let binder = [0.07, 0.07, 0.075].map(|c| c + 0.12 * wear + 0.03 * grit);
            let rock = |i: f32| [0.38 + 0.25 * i, 0.37 + 0.25 * i, 0.35 + 0.25 * i];
            let colour = mix3(mix3(binder, rock(id), big * (0.35 + 0.65 * wear)), rock(id2), small * 0.6 * (0.4 + 0.6 * wear));
            let colour = colour.map(|c| c * (1.0 - 0.6 * crack) * (1.0 - 0.35 * oil));
            Texel { colour, height: 0.47 + 0.06 * big + 0.03 * small - 0.08 * crack, rough: 0.88 - 0.25 * oil, metal: 0.0 }
        }
        Material::Plaster => {
            // Hand-trowelled: arcs of ridges from the trowel, a few hairline cracks, and grime
            // settled low.
            let swirl = noise(p, 3, 4, 261) * 2.0;
            let trowel = (((p.x * std::f32::consts::TAU * 2.0 + swirl).sin() * 0.5 + p.y * 7.0) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let ridge = smoothstep(0.8, 1.0, trowel) * noise(p, 8, 3, 262);
            let (f1, f2, _) = cells(p, 4, 264);
            let crack = smoothstep(0.015, 0.0, f2 - f1 + 0.02 * noise(p, 32, 2, 266)) * smoothstep(0.6, 0.7, noise(p, 3, 2, 267));
            let fine = noise(p, 96, 2, 263);
            let grime = smoothstep(0.5, 0.9, noise(p, 4, 4, 268)) * 0.5;
            let tone = 0.86 - 0.06 * grime + 0.03 * (fine - 0.5);
            let colour = [tone, tone * 0.98, tone * 0.94].map(|c| c * (1.0 - 0.45 * crack));
            Texel { colour, height: 0.5 + 0.06 * ridge + 0.01 * (fine - 0.5) - 0.05 * crack, rough: 0.82 - 0.12 * ridge + 0.05 * fine, metal: 0.0 }
        }
        Material::Cobblestone => {
            // Old cobbles: rounded stones of varied tone, chipped at the edges, a fine stone
            // grain, and dirt and moss packed into the joints, damp and dark there.
            let warp = Vec2::new(noise(p, 6, 2, 264), noise(p, 6, 2, 266)) * 0.02;
            let (inside, id) = stones(p + warp, 7, 265);
            let dome = smoothstep(0.0, 0.6, inside);
            let chips = smoothstep(0.7, 0.8, noise(p, 40, 3, 268)) * (1.0 - smoothstep(0.1, 0.3, inside));
            let grain = noise(p, 90, 2, 267);
            let hue = (id * 6.1).fract();
            let tone = 0.36 + 0.2 * id + 0.06 * grain;
            let stone = if hue < 0.6 { [tone, tone * 0.97, tone * 0.92] } else { [tone * 1.05, tone * 0.92, tone * 0.8] };
            let joint = 1.0 - smoothstep(0.03, 0.14, inside);
            let moss = joint * smoothstep(0.45, 0.65, noise(p, 9, 3, 269));
            let dirt = mix3([0.14, 0.12, 0.1], [0.16, 0.24, 0.07], moss);
            let colour = mix3(stone.map(|c| c * (0.78 + 0.22 * dome) * (1.0 - 0.2 * chips)), dirt, joint);
            Texel { colour, height: 0.3 + 0.45 * dome - 0.05 * chips + 0.02 * grain + 0.04 * moss, rough: 0.82 - 0.17 * dome + 0.1 * chips + 0.1 * joint, metal: 0.0 }
        }
        Material::Dirt => {
            // Earth: damp clods and dry crumbs, small stones in earth tones, and roots.
            let clod = noise(p, 10, 5, 269);
            let damp = smoothstep(0.45, 0.75, noise(p, 3, 4, 270));
            let crumb = noise(p, 128, 2, 272);
            let (inside, id) = stones(p, 34, 271);
            let pebble = smoothstep(0.1, 0.6, inside) * (id > 0.88) as u8 as f32;
            let root = smoothstep(0.035, 0.0, (wavy_lines(p, 9, 0.35, 274) - 0.5).abs()) * smoothstep(0.55, 0.7, noise(p, 4, 2, 276));
            let dry = mix3([0.4, 0.31, 0.21], [0.3, 0.22, 0.14], clod);
            let soil = mix3(dry, [0.2, 0.14, 0.09], damp * 0.7).map(|c| c * (0.9 + 0.12 * crumb));
            // Stones dusted with the same earth, so they sit in it rather than on it.
            let stone = mix3(mix3([0.3, 0.26, 0.21], [0.24, 0.22, 0.19], (id - 0.88) * 8.0), dry, 0.3);
            let colour = mix3(mix3(soil, stone, pebble), [0.3, 0.22, 0.14], root * 0.8);
            Texel { colour, height: 0.5 + 0.2 * (clod - 0.5) + 0.08 * pebble + 0.03 * root + 0.04 * (crumb - 0.5), rough: 0.95 - 0.25 * damp, metal: 0.0 }
        }
        Material::Sand => {
            // Beach sand: wind ripples with darker mineral grains settled in the troughs, fine
            // grain, and a scatter of pale shell fragments.
            let ripple = ((p.y * 22.0 + noise(p, 4, 3, 273) * 3.0) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let grain = noise(p, 200, 1, 275) * 0.6 + noise(p, 90, 2, 276) * 0.4;
            let dark = smoothstep(0.2, 0.0, ripple) * smoothstep(0.55, 0.75, noise(p, 160, 1, 277)) * noise(p, 5, 3, 279);
            let shell = smoothstep(0.9, 0.95, noise(p, 70, 1, 278));
            let colour = [0.8, 0.69, 0.5].map(|c| c * (0.9 + 0.08 * ripple + 0.1 * grain));
            let colour = mix3(mix3(colour, [0.4, 0.34, 0.28], dark * 0.5), [0.94, 0.9, 0.84], shell);
            Texel { colour, height: 0.5 + 0.06 * (ripple - 0.5) + 0.02 * grain + 0.01 * shell, rough: 0.93 - 0.2 * shell, metal: 0.0 }
        }
        Material::Gravel => {
            // Round pebbles of two sizes and mixed colours, dark grit between.
            let pebble = |n: i32, seed: u32, shift: Vec2| {
                let (f1, _, id) = cells(p + shift, n, seed);
                let r = 0.4 + 0.14 * id;
                let wobble = 1.0 + 0.12 * (noise(p * 2.0, 16, 2, seed + 3) - 0.5);
                let d = f1 / (r * wobble);
                ((1.0 - d * d).max(0.0).sqrt(), id)
            };
            let (a, ia) = pebble(12, 277, Vec2::ZERO);
            let (b, ib) = pebble(26, 278, Vec2::splat(0.37));
            let (round, id) = if a > 0.0 { (a, ia) } else { (b, ib) };
            // Flat-topped, as river gravel is, in greys, beiges and browns.
            let flat = round.powf(0.4);
            let hue = (id * 7.3).fract();
            let base = if hue < 0.45 { [0.52, 0.51, 0.5] } else if hue < 0.75 { [0.62, 0.55, 0.45] } else { [0.45, 0.36, 0.28] };
            let stone = base.map(|c| c * (0.65 + 0.5 * id) * (0.92 + 0.12 * noise(p, 64, 2, 279)));
            let grit = [0.1, 0.09, 0.08].map(|c| c * (0.8 + 0.5 * noise(p, 96, 2, 280)));
            Texel { colour: mix3(grit, stone.map(|c| c * (0.85 + 0.15 * flat)), smoothstep(0.0, 0.2, round)), height: 0.38 + 0.18 * flat, rough: 0.8 - 0.1 * flat, metal: 0.0 }
        }
        Material::Snow => {
            // Wind-packed snow: soft drifts with a crust, ripples where the wind ran over it,
            // blue in the hollows, and a sparkle of crystals.
            let drift = noise(p, 4, 5, 279);
            let ripple = (((p.y * 14.0 + noise(p, 3, 3, 280) * 2.0) * std::f32::consts::TAU).sin() * 0.5 + 0.5) * smoothstep(0.4, 0.7, drift);
            let crust = noise(p, 48, 3, 282);
            let sparkle = smoothstep(0.93, 0.97, noise(p, 200, 1, 281));
            let colour = mix3([0.74, 0.8, 0.9], [0.95, 0.96, 0.98], drift * 0.7 + crust * 0.3);
            Texel { colour: mix3(colour, [1.0; 3], sparkle), height: 0.5 + 0.14 * (drift - 0.5) + 0.03 * ripple + 0.015 * (crust - 0.5), rough: 0.62 - 0.45 * sparkle + 0.1 * (crust - 0.5), metal: 0.0 }
        }
        Material::Ice => {
            // Lake ice: clear and blue in depth, deep cracks with white fractures, streams of
            // trapped bubbles, frost settling in patches, and fine skate scratches.
            let (f1, f2, _) = cells(p, 5, 283);
            let crack = smoothstep(0.04, 0.0, f2 - f1 + 0.02 * noise(p, 32, 2, 285));
            let bubbles = smoothstep(0.85, 0.9, noise(p, 48, 1, 287)) * smoothstep(0.4, 0.7, wavy_lines(Vec2::new(p.x, p.x + p.y), 6, 0.2, 288));
            let depth = noise(p, 4, 4, 289);
            let frost = smoothstep(0.6, 0.8, noise(p, 6, 4, 290)) * (0.6 + 0.4 * noise(p, 120, 1, 291));
            let scratch = smoothstep(0.01, 0.0, (wavy_lines(Vec2::new(p.x, 2.0 * p.x + p.y), 15, 0.1, 292) - 0.5).abs()) * smoothstep(0.55, 0.75, noise(p, 10, 2, 293));
            let colour = mix3([0.4, 0.58, 0.7], [0.75, 0.86, 0.92], depth);
            let colour = mix3(colour, [0.93, 0.96, 0.98], (crack * 0.8).max(bubbles * 0.6).max(frost * 0.8).max(scratch * 0.4));
            Texel { colour, height: 0.5 - 0.02 * crack + 0.01 * frost - 0.004 * scratch, rough: 0.04 + 0.3 * crack + 0.55 * frost + 0.15 * scratch, metal: 0.0 }
        }
        Material::Plastic => {
            // Moulded plastic: a fine stippled finish from the mould, scuffs that dull it in
            // patches, small scratches, and the colour very slightly uneven.
            let stipple = noise(p, 220, 1, 290);
            let scuff = smoothstep(0.65, 0.9, noise(p, 12, 4, 291));
            let scratch = smoothstep(0.01, 0.0, (wavy_lines(Vec2::new(p.y, p.x + 2.0 * p.y), 11, 0.05, 292) - 0.5).abs()) * smoothstep(0.6, 0.8, noise(p, 12, 2, 294));
            let colour = [0.8, 0.2, 0.15].map(|c| c * (0.96 + 0.04 * noise(p, 4, 2, 293)) * (1.0 + 0.12 * scratch + 0.05 * scuff));
            Texel { colour, height: 0.5 + 0.004 * (stipple - 0.5) - 0.004 * scratch, rough: 0.3 + 0.06 * stipple + 0.25 * scuff + 0.2 * scratch, metal: 0.0 }
        }
        Material::CarbonFibre => {
            // 2x2 twill carbon: tows passing over two and under two, each tow rounded across and
            // streaked with filaments along it, under a clear glossy resin.
            let (u, v) = (p.x * 24.0, p.y * 24.0);
            let step = ((u.floor() + v.floor()) as i32).rem_euclid(4) < 2;
            let along = if step { (u * std::f32::consts::TAU).sin().abs() } else { (v * std::f32::consts::TAU).sin().abs() };
            // Filaments run along each tow.
            let filaments = if step { wavy_lines(Vec2::new(p.y, p.x), 600, 0.0, 296) } else { wavy_lines(p, 600, 0.0, 297) };
            let shade = if step { 0.09 + 0.07 * along } else { 0.05 + 0.045 * along } + 0.02 * (filaments - 0.5);
            Texel { colour: [shade, shade, shade * 1.06], height: 0.5 + 0.02 * (along - 0.5), rough: 0.1 + 0.05 * noise(p, 6, 3, 298), metal: 0.0 }
        }
        Material::Ceramic => {
            // Glazed stoneware: a glossy glaze pooling darker where it's thick, flecks of iron in
            // the clay showing through, and a fine craze.
            let pool = noise(p, 5, 4, 296);
            let (f1, f2, _) = cells(p, 20, 295);
            let craze = smoothstep(0.02, 0.0, f2 - f1) * 0.45;
            let fleck = smoothstep(0.88, 0.94, noise(p, 90, 2, 298));
            let glaze = mix3([0.9, 0.9, 0.86], [0.7, 0.76, 0.76], smoothstep(0.5, 0.85, pool));
            let colour = mix3(glaze, [0.35, 0.25, 0.18], fleck * 0.7).map(|c| c * (1.0 - 0.15 * craze));
            Texel { colour, height: 0.5 + 0.01 * (pool - 0.5) - 0.01 * craze, rough: 0.07 + 0.2 * craze + 0.05 * fleck, metal: 0.0 }
        }
        Material::Bark => {
            // Oak-like bark: deep furrows wandering up the trunk between ridged plates cracked
            // across, with pale lichen and moss in the hollows.
            let furrow = wavy_lines(Vec2::new(p.y, p.x), 9, 0.25, 299);
            let ridge = smoothstep(0.25, 0.8, furrow);
            let (f1, f2, _) = cells(p, 14, 301);
            let crack = smoothstep(0.02, 0.0, f2 - f1) * ridge * 0.25;
            let grain = lines(Vec2::new(p.y, p.x), 90, 302);
            let lichen = smoothstep(0.66, 0.74, noise(p, 9, 4, 304)) * ridge * noise(p, 48, 2, 305);
            let moss = smoothstep(0.5, 0.7, noise(p, 5, 3, 306)) * (1.0 - ridge);
            let wood = mix3([0.1, 0.07, 0.05], [0.4, 0.31, 0.23], ridge * 0.8 + grain * 0.2).map(|c| c * (1.0 - 0.5 * crack));
            let colour = mix3(mix3(wood, [0.6, 0.62, 0.5], lichen * 0.7), [0.2, 0.28, 0.08], moss * 0.7);
            Texel { colour, height: 0.2 + 0.55 * ridge + 0.04 * grain - 0.15 * crack + 0.03 * lichen, rough: 0.92, metal: 0.0 }
        }
        Material::Grass => {
            // Lawn seen from above: dense blades of varied greens, yellow tips, clumps, and soil
            // showing between.
            // Blades lying three ways, wandering, each way in its own patches, so it reads as
            // turf rather than a weave.
            let up = wavy_lines(Vec2::new(p.y, p.x), 300, 0.08, 303);
            let lean = wavy_lines(Vec2::new(p.y, p.x + p.y), 220, 0.08, 311);
            let other = wavy_lines(Vec2::new(p.y, p.x - p.y), 220, 0.08, 308);
            let length = noise(p, 40, 2, 304);
            let clump = noise(p, 10, 4, 305);
            let dry = smoothstep(0.55, 0.85, noise(p, 3, 4, 307));
            let a = smoothstep(0.35, 0.65, noise(p, 24, 3, 309));
            let b = smoothstep(0.35, 0.65, noise(p, 24, 3, 312));
            let blades = up + (lean - up) * a;
            let blades = blades + (other - blades) * b * 0.7;
            let short = 0.45 + 0.55 * smoothstep(0.2, 0.6, noise(p, 110, 2, 310));
            let blade = blades * short * (0.55 + 0.3 * length + 0.35 * clump);
            let tip = smoothstep(0.75, 0.95, blade);
            let green = mix3([0.12, 0.24, 0.05], [0.34, 0.5, 0.12], blade);
            let green = mix3(green, [0.62, 0.62, 0.3], tip * 0.5 + dry * 0.4);
            let soil = [0.17, 0.13, 0.08];
            let colour = mix3(soil, green, smoothstep(0.12, 0.32, blade));
            Texel { colour, height: 0.35 + 0.35 * blade, rough: 0.82 + 0.1 * (1.0 - blade), metal: 0.0 }
        }
        Material::Skin => {
            // Skin: pores, fine creases, faint freckles and redness, veins showing blue-green
            // through in places. Pair it with Subsurface.
            let pores = smoothstep(0.8, 0.92, noise(p, 140, 1, 309));
            let crease = smoothstep(0.03, 0.0, (wavy_lines(Vec2::new(p.x * 0.7 + p.y * 0.3, p.y), 40, 0.2, 310) - 0.5).abs()) * noise(p, 6, 2, 312);
            let blotch = noise(p, 5, 4, 311);
            let freckle = smoothstep(0.86, 0.92, noise(p, 60, 2, 314)) * smoothstep(0.4, 0.7, noise(p, 3, 2, 315));
            let vein = smoothstep(0.03, 0.0, (wavy_lines(p, 3, 0.3, 316) - 0.5).abs()) * 0.12;
            let base = mix3([0.82, 0.63, 0.53], [0.8, 0.55, 0.48], blotch);
            let colour = mix3(mix3(base, [0.62, 0.42, 0.32], freckle * 0.6), [0.6, 0.6, 0.62], vein).map(|c| c * (1.0 - 0.07 * pores - 0.08 * crease));
            Texel { colour, height: 0.5 - 0.02 * pores - 0.015 * crease + 0.015 * (noise(p, 24, 3, 313) - 0.5), rough: 0.48 + 0.12 * pores + 0.08 * crease, metal: 0.0 }
        }
        Material::Bone => {
            // Old bone: ivory with a fine grain, porous in patches, hairline cracks and brown
            // staining that settles in them.
            let grain = lines(p, 60, 315);
            let age = noise(p, 4, 4, 317);
            let porous = smoothstep(0.55, 0.8, noise(p, 5, 3, 318)) * smoothstep(0.6, 0.85, noise(p, 120, 1, 319));
            let (f1, f2, _) = cells(p, 5, 320);
            let crack = smoothstep(0.012, 0.0, f2 - f1 + 0.02 * noise(p, 40, 2, 321));
            let stain = smoothstep(0.5, 0.85, noise(p, 6, 4, 322));
            let ivory = mix3([0.9, 0.86, 0.76], [0.78, 0.7, 0.54], age * 0.6 + 0.15 * grain);
            let colour = mix3(ivory, [0.45, 0.34, 0.22], stain * 0.45 + crack * 0.6).map(|c| c * (1.0 - 0.25 * porous));
            Texel { colour, height: 0.5 + 0.015 * (grain - 0.5) - 0.03 * porous - 0.04 * crack, rough: 0.42 + 0.12 * age + 0.2 * porous, metal: 0.0 }
        }
    }
}

/// What every material gets after it's drawn, the way scanned and Designer-made materials read
/// as real: broad drift in colour and roughness so no large area is one flat value, fine
/// roughness grain at a scale of its own, a tint of micro-occlusion in the cracks (from the
/// height against its own blur), and albedo kept in the range real surfaces have.
fn finish(m: Material, t: &mut [Texel], n: u32) {
    let seed = finish_seed(m);
    let at = |x: u32, y: u32| Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
    // What's below the height around it is a crack or a gap, and light reaches it less.
    let soft = soften(t, n);
    by_rows(t, n, |texel, x, y| finish_texel(seed, texel, at(x, y), soft[(y * n + x) as usize]));
}

/// The seed a material's finish pass draws its drift and grain with.
pub(crate) fn finish_seed(m: Material) -> u32 {
    m as u32 * 7919 + 17
}

/// The seed a material's age and wear draw their noise with.
pub(crate) fn weather_seed(m: Material) -> u32 {
    m as u32 * 6151 + 101
}

/// The finish pass on one texel at `p`, `soft` being the height around it.
fn finish_texel(seed: u32, texel: &mut Texel, p: Vec2, soft: f32) {
    let metal = texel.metal > 0.5;
    // Broad drift: a few blotches across the picture.
    let drift = noise(p, 3, 3, seed) - 0.5;
    let drift_rough = noise(p, 4, 3, seed + 3) - 0.5;
    let tone = 1.0 + drift * if metal { 0.08 } else { 0.14 };
    // Fine grain in roughness only, apart from the colour.
    let grain = noise(p, 96, 2, seed + 5) - 0.5;
    texel.rough = (texel.rough + drift_rough * 0.1 + grain * 0.06).clamp(0.02, 1.0);
    // Micro-occlusion: a tint, not a stain.
    let cavity = ((soft - texel.height) * 12.0).clamp(0.0, 1.0);
    let occlusion = 1.0 - cavity * if metal { 0.18 } else { 0.32 };
    texel.colour = texel.colour.map(|c| c * tone * occlusion);
    if !metal {
        // Real dielectrics don't go darker than about 30 sRGB or lighter than 240.
        texel.colour = texel.colour.map(|c| c.clamp(0.12, 0.94));
    }
}

/// A Finish node's sums on one texel: (colour, roughness, metal, height).
pub(crate) fn finish_values(seed: u32, colour: [f32; 3], rough: f32, metal: f32, height: f32, p: Vec2, soft: f32) -> ([f32; 3], f32, f32, f32) {
    let mut t = Texel { colour, height, rough, metal };
    finish_texel(seed, &mut t, p, soft);
    (t.colour, t.rough, t.metal, t.height)
}

/// A Weather node's sums on one texel: (colour, roughness, metal, height).
#[allow(clippy::too_many_arguments)]
pub(crate) fn weather_values(w: &Weathering, seed: u32, colour: [f32; 3], rough: f32, metal: f32, height: f32, p: Vec2, soft: f32, age: f32, wear: f32) -> ([f32; 3], f32, f32, f32) {
    let mut t = Texel { colour, height, rough, metal };
    let nz = weather_noise_at(w, p, seed);
    weather(w, &mut t, &nz, soft, age.clamp(0.0, 1.0), wear.clamp(0.0, 1.0));
    (t.colour, t.rough, t.metal, t.height)
}

/// A material at an age and wear, each in percent.
type Key = (Material, u8, u8);

/// Drawn maps: every material as it comes, kept, and the last few aged or worn ones.
static DRAWN: std::sync::Mutex<Vec<(Key, Pixels)>> = std::sync::Mutex::new(Vec::new());
/// Aged or worn maps kept at once.
const KEEP_WEATHERED: usize = 6;

/// Drawn already, without asking for it.
pub fn is_drawn(s: Starter) -> bool {
    let key = s.key();
    DRAWN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(k, _)| *k == key)
}

/// Drawn already; if not, it's asked for on the worker (see [`pixels_ready`]).
pub fn ready(s: Starter) -> bool {
    is_drawn(s) || pixels_ready(s).is_some()
}

fn drawn(s: Starter) -> Option<Pixels> {
    let key = s.key();
    DRAWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key).map(|(_, px)| px.clone())
}

/// The material's maps if they're drawn; otherwise they're queued to be drawn on a worker, and
/// `None` until they are. For the shelf, which mustn't wait for forty materials at once, and for
/// the Age and Wear sliders: a newer ask for the same material takes the place of one still
/// waiting, so dragging doesn't pile up drawings no one will see.
pub fn pixels_ready(s: impl Into<Starter>) -> Option<Pixels> {
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex};
    static QUEUE: Mutex<(VecDeque<Starter>, Vec<Key>, bool)> = Mutex::new((VecDeque::new(), Vec::new(), false));
    static WAKE: Condvar = Condvar::new();
    let s = s.into();
    if let Some(px) = drawn(s) {
        return Some(px);
    }
    let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if !q.1.contains(&s.key()) {
        if !s.fresh() {
            let (stale, keep): (Vec<Starter>, Vec<Starter>) = q.0.drain(..).partition(|w| !w.fresh() && w.material == s.material);
            q.0 = keep.into();
            q.1.retain(|k| !stale.iter().any(|w| w.key() == *k));
        }
        q.1.push(s.key());
        q.0.push_back(s);
        WAKE.notify_one();
    }
    if !q.2 {
        q.2 = true;
        std::thread::spawn(|| loop {
            let next = {
                let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if let Some(s) = q.0.pop_front() {
                        break s;
                    }
                    q = WAKE.wait(q).unwrap_or_else(|e| e.into_inner());
                }
            };
            pixels(next);
            // Aged ones can be let go of later, and asked for again.
            QUEUE.lock().unwrap_or_else(|e| e.into_inner()).1.retain(|k| *k != next.key() || next.fresh());
        });
    }
    None
}

/// Runs `f` over `n` rows of `n` texels, a band of rows per core.
fn by_rows<T: Send>(t: &mut [T], n: u32, f: impl Fn(&mut T, u32, u32) + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()) as u32;
    let band = n.div_ceil(threads) as usize;
    std::thread::scope(|scope| {
        for (b, rows) in t.chunks_mut(band * n as usize).enumerate() {
            let f = &f;
            scope.spawn(move || {
                for (i, texel) in rows.iter_mut().enumerate() {
                    let i = b * band * n as usize + i;
                    f(texel, i as u32 % n, i as u32 / n);
                }
            });
        }
    });
}

/// The material drawn as it comes, before [`finish`]. The last two are kept, so dragging Age or
/// Wear only weathers and finishes.
fn base(m: Material, n: u32) -> std::sync::Arc<Vec<Texel>> {
    use std::sync::{Arc, Mutex};
    static KEPT: Mutex<Vec<(Material, Arc<Vec<Texel>>)>> = Mutex::new(Vec::new());
    if let Some((_, t)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == m) {
        return t.clone();
    }
    let mut t: Vec<Texel> = (0..n * n).map(|_| Texel { colour: [0.0; 3], height: 0.5, rough: 0.5, metal: 0.0 }).collect();
    by_rows(&mut t, n, |texel, x, y| *texel = texel_at(m, x, y, n));
    let t = Arc::new(t);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|(k, _)| *k != m);
    kept.push((m, t.clone()));
    if kept.len() > 2 {
        kept.remove(0);
    }
    t
}

fn texel_at(m: Material, x: u32, y: u32, n: u32) -> Texel {
    texel(m, Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32))
}

fn maps(colour: Vec<u8>, surface: Vec<u8>, n: u32) -> Pixels {
    Pixels {
        colour: Image { width: n, height: n, rgba: colour },
        height: Image { width: n, height: n, rgba: surface },
        effects: None,
        rough_map: true,
        metal_map: true,
        found: vec!["colour", "height", "roughness", "metal"],
    }
}

/// Remember drawn maps for the session: every material as it comes, and the last few aged or
/// worn ones.
fn keep(s: Starter, px: &Pixels) {
    let mut all = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if !all.iter().any(|(k, _)| *k == s.key()) {
        all.push((s.key(), px.clone()));
        let weathered = all.iter().filter(|(k, _)| k.1 != 0 || k.2 != 0).count();
        if weathered > KEEP_WEATHERED
            && let Some(oldest) = all.iter().position(|(k, _)| k.1 != 0 || k.2 != 0)
        {
            all.remove(oldest);
        }
    }
}

/// A material's maps, aged and worn as asked. Each is drawn once and kept (the aged and worn
/// ones only for a while).
pub fn pixels(s: impl Into<Starter>) -> Pixels {
    let s = s.into();
    if let Some(px) = drawn(s) {
        return px;
    }
    let n = SIZE;
    let m = s.material;
    // As it comes, it was very likely drawn in an earlier session and kept on disk.
    let keys = [format!("starter colour {} {n}", m.name()), format!("starter surface {} {n}", m.name())];
    if s.fresh()
        && let (Some(c), Some(h)) = (crate::disk_cache::load(&keys[0]), crate::disk_cache::load(&keys[1]))
        && c.dimensions() == (n, n)
        && h.dimensions() == (n, n)
    {
        let px = maps(c.into_raw(), h.into_raw(), n);
        keep(s, &px);
        return px;
    }
    let mut texels: Vec<Texel> = base(m, n).as_ref().clone();
    if !s.fresh() {
        let soft = soften(&texels, n);
        let w = weathering(m);
        let nz = weather_noise(m, n);
        let (age, wear) = (s.age.clamp(0.0, 1.0), s.wear.clamp(0.0, 1.0));
        by_rows(&mut texels, n, |t, x, y| {
            let i = (y * n + x) as usize;
            weather(&w, t, &nz[i], soft[i], age, wear);
        });
    }
    finish(m, &mut texels, n);
    let mut colour = Vec::with_capacity((n * n * 4) as usize);
    let mut surface = Vec::with_capacity((n * n * 4) as usize);
    for t in &texels {
        colour.extend_from_slice(&[to8(t.colour[0]), to8(t.colour[1]), to8(t.colour[2]), 255]);
        surface.extend_from_slice(&[to8(t.height), to8(t.rough), to8(t.metal), 255]);
    }
    let px = maps(colour, surface, n);
    if s.fresh() {
        for (key, rgba) in keys.iter().zip([&px.colour.rgba, &px.height.rgba]) {
            if let Some(img) = image::RgbaImage::from_raw(n, n, rgba.clone()) {
                crate::disk_cache::store(key, &img);
            }
        }
    }
    keep(s, &px);
    px
}

/// A material drawn straight at `n` across, not kept and not read from the disk: how the
/// starters as graphs are held to account.
#[cfg(test)]
pub(crate) fn pixels_at(s: impl Into<Starter>, n: u32) -> Pixels {
    let s = s.into();
    let m = s.material;
    let mut texels: Vec<Texel> = (0..n * n).map(|i| texel_at(m, i % n, i / n, n)).collect();
    if !s.fresh() {
        let soft = soften(&texels, n);
        let w = weathering(m);
        let seed = weather_seed(m);
        let (age, wear) = (s.age.clamp(0.0, 1.0), s.wear.clamp(0.0, 1.0));
        for (i, t) in texels.iter_mut().enumerate() {
            let (x, y) = (i as u32 % n, i as u32 / n);
            let nz = weather_noise_at(&w, Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32), seed);
            weather(&w, t, &nz, soft[i], age, wear);
        }
    }
    finish(m, &mut texels, n);
    let mut colour = Vec::new();
    let mut surface = Vec::new();
    for t in &texels {
        colour.extend_from_slice(&[to8(t.colour[0]), to8(t.colour[1]), to8(t.colour[2]), 255]);
        surface.extend_from_slice(&[to8(t.height), to8(t.rough), to8(t.metal), 255]);
    }
    maps(colour, surface, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every material tiles: its left column matches its right closely, and its top its bottom.
    /// Blurring on every core gives what one pass after another did.
    #[test]
    fn soften_matches_the_plain_blur() {
        let n = 200u32;
        let t: Vec<Texel> = (0..n * n).map(|i| Texel { colour: [0.0; 3], height: ((i * 7919) % 101) as f32 / 100.0, rough: 0.5, metal: 0.0 }).collect();
        let (nn, r) = (n as usize, (n as usize / 96).max(2));
        let w = (2 * r + 1) as f32;
        let pass = |src: &[f32]| -> Vec<f32> {
            let mut out = vec![0.0; src.len()];
            for y in 0..nn {
                let row = &src[y * nn..(y + 1) * nn];
                let mut sum: f32 = (0..=2 * r).map(|k| row[(k + nn - r) % nn]).sum();
                for x in 0..nn {
                    out[x * nn + y] = sum / w;
                    sum += row[(x + r + 1) % nn] - row[(x + nn - r) % nn];
                }
            }
            out
        };
        let heights: Vec<f32> = t.iter().map(|t| t.height).collect();
        assert_eq!(soften(&t, n), pass(&pass(&pass(&pass(&heights)))));
    }

    #[test]
    fn materials_tile() {
        for m in Material::ALL {
            let px = pixels(m);
            let n = SIZE as usize;
            let at = |x: usize, y: usize, k: usize| px.height.rgba[(y * n + x) * 4 + k] as i32;
            let jump = (0..n).map(|y| (at(0, y, 0) - at(n - 1, y, 0)).abs()).max().unwrap_or(0);
            assert!(jump < 40, "{} jumps by {jump} where it wraps", m.name());
            let metals = (0..n).filter(|&x| at(x, 0, 2) > 128).count();
            if matches!(m, Material::Steel | Material::Gold) {
                assert_eq!(metals, n, "{} is metal", m.name());
            }
        }
    }

    /// Aged and worn, they still tile.
    #[test]
    fn weathered_tile() {
        for m in [Material::PaintedMetal, Material::Concrete, Material::Grass] {
            let px = pixels(Starter { material: m, age: 1.0, wear: 1.0 });
            let n = SIZE as usize;
            let at = |x: usize, y: usize, k: usize| px.colour.rgba[(y * n + x) * 4 + k] as i32;
            let jump = |a: &dyn Fn(usize) -> (usize, usize), b: &dyn Fn(usize) -> (usize, usize)| {
                let mut d: Vec<i32> = (0..n).map(|i| (0..3).map(|k| (at(a(i).0, a(i).1, k) - at(b(i).0, b(i).1, k)).abs()).max().unwrap_or(0)).collect();
                d.sort();
                d[n * 9 / 10]
            };
            assert!(jump(&|y| (0, y), &|y| (n - 1, y)) < 40, "{} jumps across", m.name());
            assert!(jump(&|x| (x, 0), &|x| (x, n - 1)) < 40, "{} jumps down", m.name());
        }
    }

    /// As it comes, a starter saves as just its name, as it did before there was age, so older
    /// files open and older Umbers read new ones; aged, with its age and wear.
    #[test]
    fn starter_saves() {
        let fresh = serde_json::to_string(&Starter::new(Material::Rust)).unwrap();
        assert_eq!(fresh, "\"Rust\"");
        let back: Starter = serde_json::from_str(&fresh).unwrap();
        assert_eq!(back, Starter::new(Material::Rust));
        let aged = Starter { material: Material::Copper, age: 0.5, wear: 0.25 };
        let back: Starter = serde_json::from_str(&serde_json::to_string(&aged).unwrap()).unwrap();
        assert_eq!(back, aged);
    }
}

/// One material, lit from the top left by its height with shine where it's smooth, drawn at
/// half size into `sheet` at `(ox, oy)`.
#[cfg(test)]
fn draw_lit(sheet: &mut image::RgbImage, px: &Pixels, ox: u32, oy: u32, step: usize) {
    let n = SIZE as usize;
    let l = glam::Vec3::new(-0.5, -0.5, 0.7).normalize();
    let at = |x: usize, y: usize, k: usize, img: &Image| img.rgba[((y % n) * n + (x % n)) * 4 + k] as f32 / 255.0;
    for y in 0..n / step {
        for x in 0..n / step {
            let (sx, sy) = (x * step, y * step);
            let h = |x: usize, y: usize| at(x, y, 0, &px.height);
            let nrm = glam::Vec3::new(-(h(sx + 1, sy) - h(sx + n - 1, sy)) * 30.0, -(h(sx, sy + 1) - h(sx, sy + n - 1)) * 30.0, 1.0).normalize();
            let diffuse = 0.35 + 0.75 * nrm.dot(l).max(0.0);
            let rough = at(sx, sy, 1, &px.height);
            let metal = at(sx, sy, 2, &px.height);
            let spec = nrm.dot((l + glam::Vec3::Z).normalize()).max(0.0).powf(2.0 + 60.0 * (1.0 - rough)) * (1.0 - rough) * (0.3 + 0.7 * metal);
            let c = |k: usize| ((at(sx, sy, k, &px.colour) * diffuse + spec * 0.8) * 255.0).clamp(0.0, 255.0) as u8;
            sheet.put_pixel(ox + x as u32, oy + y as u32, image::Rgb([c(0), c(1), c(2)]));
        }
    }
}

/// `UMBER_MATERIAL_SHEET=out.png cargo test material_sheet -- --ignored` draws every material
/// lit, to look them over.
#[cfg(test)]
#[test]
#[ignore]
fn material_sheet() {
    let Ok(out) = std::env::var("UMBER_MATERIAL_SHEET") else { return };
    let (cell, cols) = (SIZE / 2 + 12, 7u32);
    let rows = (Material::ALL.len() as u32).div_ceil(cols);
    let mut sheet = image::RgbImage::from_pixel(cell * cols, cell * rows, image::Rgb([40, 38, 36]));
    for (i, m) in Material::ALL.iter().enumerate() {
        draw_lit(&mut sheet, &pixels(*m), (i as u32 % cols) * cell + 6, (i as u32 / cols) * cell + 6, 2);
    }
    sheet.save(out).unwrap();
}

/// `UMBER_WEATHER_SHEET=out.png cargo test weather_sheet -- --ignored` draws each material (or
/// those named in `UMBER_WEATHER_ONLY`, comma separated) as it comes, aged, worn, and both.
#[cfg(test)]
#[test]
#[ignore]
fn weather_sheet() {
    let Ok(out) = std::env::var("UMBER_WEATHER_SHEET") else { return };
    let only = std::env::var("UMBER_WEATHER_ONLY").unwrap_or_default().to_lowercase();
    let list: Vec<Material> = Material::ALL.into_iter().filter(|m| only.is_empty() || only.split(',').any(|o| m.name().to_lowercase() == o.trim())).collect();
    let looks = [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (0.0, 1.0), (1.0, 1.0)];
    let cell = SIZE / 4 + 6;
    let mut sheet = image::RgbImage::from_pixel(cell * looks.len() as u32, cell * list.len() as u32, image::Rgb([40, 38, 36]));
    for (r, m) in list.iter().enumerate() {
        for (c, (age, wear)) in looks.iter().enumerate() {
            let t = std::time::Instant::now();
            let px = pixels(Starter { material: *m, age: *age, wear: *wear });
            if c == 5 {
                eprintln!("{} aged and worn in {:?}", m.name(), t.elapsed());
            }
            draw_lit(&mut sheet, &px, c as u32 * cell + 3, r as u32 * cell + 3, 4);
        }
    }
    sheet.save(out).unwrap();
}
