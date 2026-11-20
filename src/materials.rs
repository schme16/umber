//! Starter materials: steel, rust, wood, leather and the rest, drawn here as tiling texture
//! sets (colour, height, roughness, metalness), so the brush paints every channel of one at
//! once and a layer can be filled with one.

use glam::Vec2;

use crate::brush_texture::{Pixels, smoothstep, to8};
use crate::mesh::Image;

/// Drawn at this size, and tile.
const SIZE: u32 = 512;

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

/// One texel: sRGB colour, height (0.5 flat), roughness, metalness.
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
    let smudge = noise(p, 4, 4, seed);
    let scratch = lines(p, 96, seed + 7) * 0.6 + noise(p, 16, 2, seed + 9) * 0.4;
    let scratches = smoothstep(0.72, 0.8, scratch);
    let tone = 0.9 + 0.12 * smudge;
    Texel { colour: base.map(|c| c * tone), height: 0.5 - 0.01 * scratches, rough: (rough + wander * (smudge - 0.5) * 2.0 - 0.1 * scratches).clamp(0.02, 1.0), metal: 1.0 }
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
        Material::Steel => metal(p, [0.62, 0.63, 0.65], 0.35, 0.12, 11),
        Material::Gold => metal(p, [1.0, 0.78, 0.34], 0.25, 0.08, 13),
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
            // Fine lines running one way.
            let l = wavy_lines(p, 192, 0.01, 31) * 0.7 + wavy_lines(p, 48, 0.01, 33) * 0.3;
            Texel { colour: [0.56 + 0.12 * l, 0.57 + 0.12 * l, 0.59 + 0.12 * l], height: 0.5 + 0.01 * (l - 0.5), rough: 0.28 + 0.18 * l, metal: 1.0 }
        }
        Material::PaintedMetal => {
            // Paint over steel, chipped through in places.
            let chips = smoothstep(0.66, 0.7, noise(p, 6, 5, 37));
            let paint = [0.18, 0.32, 0.46];
            let steel = metal(p, [0.55, 0.56, 0.58], 0.4, 0.1, 41);
            Texel {
                colour: mix3(paint.map(|c| c * (0.95 + 0.08 * noise(p, 8, 3, 43))), steel.colour, chips),
                height: 0.52 - 0.04 * chips,
                rough: 0.45 * (1.0 - chips) + steel.rough * chips,
                metal: chips,
            }
        }
        Material::Rust => {
            let deep = noise(p, 4, 5, 47);
            let flakes = noise(p, 24, 3, 53);
            let colour = mix3([0.45, 0.2, 0.08], [0.2, 0.08, 0.04], deep);
            let colour = mix3(colour, [0.62, 0.32, 0.12], smoothstep(0.6, 0.8, flakes) * 0.6);
            Texel { colour, height: 0.47 + 0.08 * flakes - 0.04 * deep, rough: 0.85 + 0.1 * flakes, metal: 0.0 }
        }
        Material::Wood => {
            // Rings that wander, running along the picture, with darker grain lines.
            let warp = noise(p, 3, 3, 59) * 4.0;
            let ring = ((p.y * 10.0 + warp).fract() - 0.5).abs() * 2.0;
            let grain = lines(p, 64, 61) * 0.6 + noise(p, 16, 2, 63) * 0.4;
            let colour = mix3([0.56, 0.36, 0.2], [0.36, 0.2, 0.1], smoothstep(0.2, 0.9, ring) * 0.8 + 0.2 * grain);
            Texel { colour, height: 0.5 + 0.02 * (ring - 0.5) - 0.02 * smoothstep(0.75, 0.9, grain), rough: 0.65 + 0.1 * grain, metal: 0.0 }
        }
        Material::Concrete => {
            let base = noise(p, 6, 5, 67);
            let pits = smoothstep(0.78, 0.85, noise(p, 48, 2, 71));
            let tone = 0.5 + 0.12 * (base - 0.5);
            Texel { colour: [tone, tone * 0.98, tone * 0.95].map(|c| c * (1.0 - 0.4 * pits)), height: 0.5 + 0.03 * (base - 0.5) - 0.08 * pits, rough: 0.9, metal: 0.0 }
        }
        Material::Leather => {
            // Pebbled: little cells with creases between them.
            let cells = crate::brush_texture::fbm(p.x, p.y, 40, 1, 73);
            let crease = smoothstep(0.35, 0.5, cells) * (1.0 - smoothstep(0.5, 0.65, cells));
            let tone = noise(p, 4, 3, 79);
            let colour = mix3([0.42, 0.24, 0.14], [0.3, 0.16, 0.09], tone).map(|c| c * (1.0 - 0.3 * crease));
            Texel { colour, height: 0.5 + 0.05 * (cells - 0.5) - 0.03 * crease, rough: 0.55 + 0.15 * crease, metal: 0.0 }
        }
        Material::Slate => {
            // Layers of split stone across the picture.
            let layer = lines(p, 12, 83) * 0.7 + noise(p, 6, 3, 85) * 0.3;
            let tone = 0.28 + 0.1 * layer + 0.04 * noise(p, 16, 2, 89);
            Texel { colour: [tone * 0.92, tone * 0.96, tone], height: 0.5 + 0.12 * (layer - 0.5), rough: 0.7 - 0.2 * smoothstep(0.6, 0.8, layer), metal: 0.0 }
        }
        Material::Moss => {
            let clump = noise(p, 8, 4, 97);
            let fuzz = noise(p, 64, 2, 101);
            let colour = mix3([0.12, 0.22, 0.05], [0.4, 0.5, 0.12], clump * 0.7 + fuzz * 0.3);
            Texel { colour, height: 0.5 + 0.15 * (clump - 0.5) + 0.03 * fuzz, rough: 0.95, metal: 0.0 }
        }
        Material::Rubber => {
            let wear = noise(p, 6, 4, 103);
            Texel { colour: [0.07 + 0.03 * wear; 3], height: 0.5 + 0.01 * (wear - 0.5), rough: 0.7 + 0.15 * wear, metal: 0.0 }
        }
        Material::Fabric => {
            // A plain weave: threads over and under.
            let (u, v) = (p.x * 48.0, p.y * 48.0);
            let warp = (u * std::f32::consts::TAU).sin().abs();
            let weft = (v * std::f32::consts::TAU).sin().abs();
            let over = if ((u.floor() + v.floor()) as i32).rem_euclid(2) == 0 { warp } else { weft };
            let tone = 0.85 + 0.15 * noise(p, 8, 3, 107);
            Texel { colour: [0.42 * tone, 0.36 * tone, 0.3 * tone], height: 0.5 + 0.06 * (over - 0.5), rough: 0.9, metal: 0.0 }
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
        Material::Aluminium => metal(p, [0.8, 0.81, 0.83], 0.42, 0.08, 217),
        Material::Chrome => {
            let mut t = metal(p, [0.88, 0.89, 0.9], 0.06, 0.03, 219);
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
            // Zinc spangle: flat crystals, each catching the light a little differently.
            let (_, _, id) = cells(p, 18, 229);
            let shade = 0.66 + 0.08 * id + 0.03 * noise(p, 32, 2, 231);
            Texel { colour: [shade * 0.97, shade * 0.98, shade], height: 0.5, rough: 0.28 + 0.16 * (1.0 - id) + 0.05 * noise(p, 6, 3, 232), metal: 1.0 }
        }
        Material::Corrugated => {
            // Ridges running down the sheet, painted, with rust bleeding down from the top.
            let ridge = (p.x * 16.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let streak = noise(Vec2::new(p.x, p.y * 0.25), 24, 3, 233);
            let rust = smoothstep(0.55, 0.85, streak * 0.7 + noise(p, 6, 4, 237) * 0.5);
            let paint = [0.55, 0.57, 0.58].map(|c| c * (0.85 + 0.2 * ridge));
            Texel {
                colour: mix3(paint, [0.42, 0.2, 0.08], rust),
                height: 0.35 + 0.3 * ridge,
                rough: 0.5 + 0.4 * rust,
                metal: 0.6 * (1.0 - rust),
            }
        }
        Material::Marble => {
            // White stone with grey veins that wander and branch.
            let warp = noise(p, 3, 5, 241) * 3.0;
            let vein = ((p.x + p.y * 0.6) * 6.0 + warp).sin().abs();
            let fine = ((p.x * 0.4 - p.y) * 14.0 + noise(p, 6, 4, 243) * 5.0).sin().abs();
            let dark = smoothstep(0.08, 0.0, vein) * 0.6 + smoothstep(0.05, 0.0, fine) * 0.3;
            let cloud = noise(p, 4, 4, 245);
            let colour = mix3([0.92, 0.91, 0.89].map(|c| c - 0.06 * cloud), [0.45, 0.46, 0.5], dark);
            Texel { colour, height: 0.5, rough: 0.12 + 0.08 * cloud, metal: 0.0 }
        }
        Material::Granite => {
            // Speckled: grey ground, black mica, pink feldspar, glints of quartz.
            let (f1, _, id) = cells(p, 90, 247);
            let fleck = smoothstep(0.45, 0.25, f1);
            let base = [0.55, 0.53, 0.52].map(|c| c * (0.9 + 0.15 * noise(p, 8, 3, 249)));
            let grain = if id < 0.3 { [0.12, 0.12, 0.13] } else if id < 0.5 { [0.72, 0.55, 0.5] } else if id < 0.6 { [0.85, 0.85, 0.83] } else { base };
            Texel { colour: mix3(base, grain, fleck), height: 0.5 + 0.01 * fleck, rough: 0.35 - 0.15 * fleck * (id < 0.6 && id >= 0.5) as u8 as f32, metal: 0.0 }
        }
        Material::Sandstone => {
            let bed = lines(p, 18, 251) * 0.6 + noise(p, 8, 4, 253) * 0.4;
            let grit = noise(p, 96, 2, 255);
            let colour = mix3([0.78, 0.62, 0.42], [0.62, 0.45, 0.28], bed).map(|c| c * (0.92 + 0.12 * grit));
            Texel { colour, height: 0.5 + 0.06 * (bed - 0.5) + 0.02 * grit, rough: 0.92, metal: 0.0 }
        }
        Material::Asphalt => {
            // Black binder with pale stones in it, lighter where it's worn.
            let (inside, id) = stones(p, 72, 257);
            let stone = smoothstep(0.2, 0.45, inside) * (id > 0.6) as u8 as f32 * 0.7;
            let wear = noise(p, 4, 4, 259);
            let binder = [0.08, 0.08, 0.085].map(|c| c + 0.1 * wear);
            let rock = [0.4 + 0.2 * id, 0.39 + 0.2 * id, 0.37 + 0.2 * id];
            Texel { colour: mix3(binder, rock, stone * (0.4 + 0.6 * wear)), height: 0.47 + 0.06 * stone, rough: 0.9, metal: 0.0 }
        }
        Material::Plaster => {
            // Off-white with the soft bumps of a trowelled finish.
            let trowel = noise(p, 6, 5, 261);
            let fine = noise(p, 64, 2, 263);
            let tone = 0.84 + 0.05 * (trowel - 0.5) + 0.03 * fine;
            Texel { colour: [tone, tone * 0.98, tone * 0.94], height: 0.5 + 0.05 * (trowel - 0.5) + 0.01 * fine, rough: 0.85, metal: 0.0 }
        }
        Material::Cobblestone => {
            // Rounded stones set in dark mortar.
            let (inside, id) = stones(p, 7, 265);
            let dome = smoothstep(0.0, 0.6, inside);
            let tone = 0.38 + 0.18 * id + 0.06 * noise(p, 24, 3, 267);
            let stone = [tone, tone * 0.97, tone * 0.92];
            Texel { colour: mix3([0.16, 0.14, 0.12], stone.map(|c| c * (0.8 + 0.2 * dome)), smoothstep(0.03, 0.12, inside)), height: 0.3 + 0.45 * dome, rough: 0.8 - 0.15 * dome, metal: 0.0 }
        }
        Material::Dirt => {
            let clod = noise(p, 8, 5, 269);
            let (inside, id) = stones(p, 30, 271);
            let pebble = smoothstep(0.2, 0.4, inside) * (id > 0.8) as u8 as f32;
            let colour = mix3([0.36, 0.26, 0.17], [0.22, 0.15, 0.09], clod);
            Texel { colour: mix3(colour, [0.5, 0.45, 0.38], pebble), height: 0.5 + 0.12 * (clod - 0.5) + 0.05 * pebble, rough: 0.95, metal: 0.0 }
        }
        Material::Sand => {
            // Fine grain over low wind ripples.
            let ripple = ((p.y * 22.0 + noise(p, 4, 3, 273) * 3.0) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let grain = noise(p, 128, 2, 275);
            let colour = [0.8, 0.69, 0.5].map(|c| c * (0.9 + 0.08 * ripple + 0.08 * grain));
            Texel { colour, height: 0.5 + 0.06 * (ripple - 0.5) + 0.02 * grain, rough: 0.95, metal: 0.0 }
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
            // Soft drifts, faintly blue in the hollows, with a sparkle.
            let drift = noise(p, 4, 5, 279);
            let sparkle = smoothstep(0.92, 0.97, noise(p, 160, 1, 281));
            let colour = mix3([0.78, 0.83, 0.9], [0.96, 0.97, 0.98], drift);
            Texel { colour: mix3(colour, [1.0; 3], sparkle), height: 0.5 + 0.12 * (drift - 0.5), rough: 0.6 - 0.4 * sparkle, metal: 0.0 }
        }
        Material::Ice => {
            // Clear blue with white cracks and trapped bubbles.
            let (f1, f2, _) = cells(p, 5, 283);
            let crack = smoothstep(0.04, 0.0, f2 - f1 + 0.02 * noise(p, 32, 2, 285));
            let bubbles = smoothstep(0.85, 0.9, noise(p, 48, 1, 287));
            let depth = noise(p, 4, 4, 289);
            let colour = mix3([0.45, 0.62, 0.72], [0.75, 0.86, 0.92], depth);
            Texel { colour: mix3(colour, [0.93, 0.96, 0.98], (crack * 0.8).max(bubbles * 0.5)), height: 0.5 - 0.02 * crack, rough: 0.05 + 0.3 * crack, metal: 0.0 }
        }
        Material::Plastic => {
            // Smooth, a little scuffed.
            let scuff = smoothstep(0.7, 0.9, noise(p, 12, 4, 291));
            Texel { colour: [0.8, 0.2, 0.15].map(|c| c * (0.97 + 0.03 * noise(p, 4, 2, 293))), height: 0.5, rough: 0.25 + 0.3 * scuff, metal: 0.0 }
        }
        Material::CarbonFibre => {
            // A two-by-two twill of black tows under a clear coat.
            let (u, v) = (p.x * 24.0, p.y * 24.0);
            let step = ((u.floor() + v.floor()) as i32).rem_euclid(4) < 2;
            let along = if step { (u * std::f32::consts::TAU).sin().abs() } else { (v * std::f32::consts::TAU).sin().abs() };
            let shade = if step { 0.09 + 0.06 * along } else { 0.05 + 0.04 * along };
            Texel { colour: [shade, shade, shade * 1.05], height: 0.5 + 0.02 * (along - 0.5), rough: 0.15, metal: 0.0 }
        }
        Material::Ceramic => {
            // White glaze, glossy, with a fine craze of cracks.
            let (f1, f2, _) = cells(p, 20, 295);
            let craze = smoothstep(0.02, 0.0, f2 - f1) * 0.45;
            let tone = 0.9 + 0.03 * noise(p, 6, 3, 297);
            Texel { colour: [tone, tone, tone * 0.97].map(|c| c * (1.0 - 0.15 * craze)), height: 0.5 - 0.01 * craze, rough: 0.08 + 0.2 * craze, metal: 0.0 }
        }
        Material::Bark => {
            // Deep furrows running up the trunk, between rough plates.
            let warp = noise(p, 4, 4, 299) * 0.15;
            let furrow = ((p.x + warp) * 9.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let plates = noise(Vec2::new(p.x, p.y * 0.3), 12, 4, 301);
            let ridge = (furrow * 0.6 + plates * 0.4).powf(1.5);
            let colour = mix3([0.12, 0.08, 0.05], [0.42, 0.32, 0.24], ridge);
            Texel { colour, height: 0.2 + 0.6 * ridge, rough: 0.95, metal: 0.0 }
        }
        Material::Grass => {
            // Short blades seen from above: many thin streaks over darker soil.
            let blade = noise(Vec2::new(p.x, p.y * 0.25), 96, 2, 303);
            let tuft = noise(p, 8, 4, 305);
            let dry = smoothstep(0.6, 0.85, noise(p, 3, 4, 307));
            let green = mix3([0.18, 0.32, 0.08], [0.42, 0.55, 0.16], blade);
            let colour = mix3(mix3([0.15, 0.12, 0.07], green, smoothstep(0.3, 0.55, blade * 0.6 + tuft * 0.4)), [0.55, 0.5, 0.25], dry * 0.6);
            Texel { colour, height: 0.4 + 0.25 * blade * tuft, rough: 0.9, metal: 0.0 }
        }
        Material::Skin => {
            // Warm and even, with pores and faint blotches.
            let pores = smoothstep(0.8, 0.92, noise(p, 140, 1, 309));
            let blotch = noise(p, 5, 4, 311);
            let colour = mix3([0.8, 0.62, 0.53], [0.76, 0.56, 0.48], blotch).map(|c| c * (1.0 - 0.06 * pores));
            Texel { colour, height: 0.5 - 0.02 * pores + 0.02 * (noise(p, 24, 3, 313) - 0.5), rough: 0.5 + 0.15 * pores, metal: 0.0 }
        }
        Material::Bone => {
            // Ivory, faintly grained, yellowed in patches.
            let grain = lines(p, 40, 315);
            let age = noise(p, 4, 4, 317);
            let colour = mix3([0.9, 0.86, 0.76], [0.76, 0.68, 0.5], age * 0.6 + 0.15 * grain);
            Texel { colour, height: 0.5 + 0.02 * (grain - 0.5), rough: 0.45 + 0.1 * age, metal: 0.0 }
        }
    }
}

/// A material's maps. Each is drawn once and kept.
pub fn pixels(m: Material) -> Pixels {
    static DRAWN: std::sync::Mutex<Vec<(Material, Pixels)>> = std::sync::Mutex::new(Vec::new());
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, px)) = drawn.iter().find(|(k, _)| *k == m) {
        return px.clone();
    }
    let n = SIZE;
    let mut colour = Vec::with_capacity((n * n * 4) as usize);
    let mut surface = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let t = texel(m, Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32));
            colour.extend_from_slice(&[to8(t.colour[0]), to8(t.colour[1]), to8(t.colour[2]), 255]);
            surface.extend_from_slice(&[to8(t.height), to8(t.rough), to8(t.metal), 255]);
        }
    }
    let px = Pixels {
        colour: Image { width: n, height: n, rgba: colour },
        height: Image { width: n, height: n, rgba: surface },
        rough_map: true,
        metal_map: true,
        found: vec!["colour", "height", "roughness", "metal"],
    };
    drawn.push((m, px.clone()));
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every material tiles: its left column matches its right closely, and its top its bottom.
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
}

/// `UMBER_MATERIAL_SHEET=out.png cargo test material_sheet -- --ignored` draws every material
/// lit from the top left by its height, with shine where it's smooth, to look them over.
#[cfg(test)]
#[test]
#[ignore]
fn material_sheet() {
    let Ok(out) = std::env::var("UMBER_MATERIAL_SHEET") else { return };
    let (cell, cols) = (SIZE / 2 + 12, 7u32);
    let rows = (Material::ALL.len() as u32).div_ceil(cols);
    let mut sheet = image::RgbImage::from_pixel(cell * cols, cell * rows, image::Rgb([40, 38, 36]));
    let l = glam::Vec3::new(-0.5, -0.5, 0.7).normalize();
    for (i, m) in Material::ALL.iter().enumerate() {
        let px = pixels(*m);
        let n = SIZE as usize;
        let (ox, oy) = ((i as u32 % cols) * cell + 6, (i as u32 / cols) * cell + 6);
        let at = |x: usize, y: usize, k: usize, img: &Image| img.rgba[((y % n) * n + (x % n)) * 4 + k] as f32 / 255.0;
        for y in 0..n / 2 {
            for x in 0..n / 2 {
                let (sx, sy) = (x * 2, y * 2);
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
    sheet.save(out).unwrap();
}
