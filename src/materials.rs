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
    let seed = m as u32 * 7919 + 17;
    let at = |x: u32, y: u32| Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
    // Height blurred across about 1% of the picture (box, twice, wrapping): what's below it is
    // a crack or a gap, and light reaches it less.
    let r = (n / 96).max(2) as i64;
    let heights: Vec<f32> = t.iter().map(|t| t.height).collect();
    let blur = |src: &[f32], horizontal: bool| -> Vec<f32> {
        let mut out = vec![0.0; src.len()];
        let w = (2 * r + 1) as f32;
        for y in 0..n as i64 {
            for x in 0..n as i64 {
                let mut sum = 0.0;
                for k in -r..=r {
                    let (sx, sy) = if horizontal { ((x + k).rem_euclid(n as i64), y) } else { (x, (y + k).rem_euclid(n as i64)) };
                    sum += src[(sy * n as i64 + sx) as usize];
                }
                out[(y * n as i64 + x) as usize] = sum / w;
            }
        }
        out
    };
    let soft = blur(&blur(&blur(&blur(&heights, true), false), true), false);
    for y in 0..n {
        for x in 0..n {
            let i = (y * n + x) as usize;
            let p = at(x, y);
            let texel = &mut t[i];
            let metal = texel.metal > 0.5;
            // Broad drift: a few blotches across the picture.
            let drift = noise(p, 3, 3, seed) - 0.5;
            let drift_rough = noise(p, 4, 3, seed + 3) - 0.5;
            let tone = 1.0 + drift * if metal { 0.08 } else { 0.14 };
            // Fine grain in roughness only, apart from the colour.
            let grain = noise(p, 96, 2, seed + 5) - 0.5;
            texel.rough = (texel.rough + drift_rough * 0.1 + grain * 0.06).clamp(0.02, 1.0);
            // Micro-occlusion: a tint, not a stain.
            let cavity = ((soft[i] - texel.height) * 12.0).clamp(0.0, 1.0);
            let occlusion = 1.0 - cavity * if metal { 0.18 } else { 0.32 };
            texel.colour = texel.colour.map(|c| c * tone * occlusion);
            if !metal {
                // Real dielectrics don't go darker than about 30 sRGB or lighter than 240.
                texel.colour = texel.colour.map(|c| c.clamp(0.12, 0.94));
            }
        }
    }
}

static DRAWN: std::sync::Mutex<Vec<(Material, Pixels)>> = std::sync::Mutex::new(Vec::new());

fn drawn(m: Material) -> Option<Pixels> {
    DRAWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == m).map(|(_, px)| px.clone())
}

/// The material's maps if they're drawn; otherwise they're queued to be drawn on a worker, and
/// `None` until they are. For the shelf, which mustn't wait for forty materials at once.
pub fn pixels_ready(m: Material) -> Option<Pixels> {
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex};
    static QUEUE: Mutex<(VecDeque<Material>, Vec<Material>, bool)> = Mutex::new((VecDeque::new(), Vec::new(), false));
    static WAKE: Condvar = Condvar::new();
    if let Some(px) = drawn(m) {
        return Some(px);
    }
    let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if !q.1.contains(&m) {
        q.1.push(m);
        q.0.push_back(m);
        WAKE.notify_one();
    }
    if !q.2 {
        q.2 = true;
        std::thread::spawn(|| loop {
            let next = {
                let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if let Some(m) = q.0.pop_front() {
                        break m;
                    }
                    q = WAKE.wait(q).unwrap_or_else(|e| e.into_inner());
                }
            };
            pixels(next);
        });
    }
    None
}

/// A material's maps. Each is drawn once and kept.
pub fn pixels(m: Material) -> Pixels {
    if let Some(px) = drawn(m) {
        return px;
    }
    let n = SIZE;
    // Drawn a band of rows per core.
    let mut texels: Vec<Texel> = Vec::with_capacity((n * n) as usize);
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()) as u32;
    let band = n.div_ceil(threads);
    let bands: Vec<Vec<Texel>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|b| {
                scope.spawn(move || {
                    let (y0, y1) = (b * band, ((b + 1) * band).min(n));
                    (y0..y1)
                        .flat_map(|y| (0..n).map(move |x| texel(m, Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32))))
                        .collect()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("drawing a material panicked")).collect()
    });
    for b in bands {
        texels.extend(b);
    }
    finish(m, &mut texels, n);
    let mut colour = Vec::with_capacity((n * n * 4) as usize);
    let mut surface = Vec::with_capacity((n * n * 4) as usize);
    for t in &texels {
        colour.extend_from_slice(&[to8(t.colour[0]), to8(t.colour[1]), to8(t.colour[2]), 255]);
        surface.extend_from_slice(&[to8(t.height), to8(t.rough), to8(t.metal), 255]);
    }
    let px = Pixels {
        colour: Image { width: n, height: n, rgba: colour },
        height: Image { width: n, height: n, rgba: surface },
        rough_map: true,
        metal_map: true,
        found: vec!["colour", "height", "roughness", "metal"],
    };
    let mut all = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if !all.iter().any(|(k, _)| *k == m) {
        all.push((m, px.clone()));
    }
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
