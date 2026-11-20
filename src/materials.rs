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
}

impl Material {
    pub const ALL: [Material; 14] = [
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
