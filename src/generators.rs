//! Pattern generators: bricks, planks, tiles, hexagons, stones, noise, stripes, checks and
//! dots, each with a few settings (how many across, the gap between, how much each piece
//! varies, how raised it is, two colours and a seed). They draw tiling texture sets, so the
//! brush paints with one and a layer can be filled with one.

use glam::Vec2;

use crate::brush_texture::{Pixels, fbm, hash, smoothstep, to8};
use crate::mesh::Image;

/// Drawn at this size, and tile.
const SIZE: u32 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Bricks,
    Planks,
    Tiles,
    Hexagons,
    Stones,
    Noise,
    Stripes,
    Checker,
    Dots,
}

impl Kind {
    pub const ALL: [Kind; 9] = [Kind::Bricks, Kind::Planks, Kind::Tiles, Kind::Hexagons, Kind::Stones, Kind::Noise, Kind::Stripes, Kind::Checker, Kind::Dots];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Bricks => "Bricks",
            Kind::Planks => "Planks",
            Kind::Tiles => "Tiles",
            Kind::Hexagons => "Hexagons",
            Kind::Stones => "Stones",
            Kind::Noise => "Noise",
            Kind::Stripes => "Stripes",
            Kind::Checker => "Checker",
            Kind::Dots => "Dots",
        }
    }

    /// A good starting point for each.
    pub fn starter(self) -> Generator {
        let g = Generator { kind: self, count: 8, gap: 0.06, variation: 0.4, bevel: 0.5, rough: 0.7, seed: 1, colour: [150, 70, 45], joint: [160, 152, 140] };
        match self {
            Kind::Bricks => g,
            Kind::Planks => Generator { colour: [150, 100, 60], joint: [40, 26, 16], gap: 0.03, ..g },
            Kind::Tiles => Generator { count: 4, colour: [222, 216, 202], joint: [110, 104, 96], gap: 0.03, variation: 0.15, rough: 0.25, ..g },
            Kind::Hexagons => Generator { colour: [70, 110, 140], joint: [30, 32, 36], gap: 0.05, ..g },
            Kind::Stones => Generator { count: 6, colour: [140, 136, 128], joint: [70, 64, 56], gap: 0.06, variation: 0.6, rough: 0.85, ..g },
            Kind::Noise => Generator { count: 4, colour: [90, 80, 60], joint: [190, 180, 160], gap: 0.0, bevel: 0.3, ..g },
            Kind::Stripes => Generator { count: 8, colour: [230, 180, 30], joint: [25, 25, 25], gap: 0.5, variation: 0.1, bevel: 0.1, rough: 0.6, ..g },
            Kind::Checker => Generator { count: 8, colour: [230, 230, 225], joint: [30, 30, 32], gap: 0.0, variation: 0.05, bevel: 0.1, rough: 0.4, ..g },
            Kind::Dots => Generator { count: 10, colour: [200, 60, 40], joint: [235, 225, 210], gap: 0.4, variation: 0.1, rough: 0.5, ..g },
        }
    }
}

/// A pattern and its settings. Saved with the brush, so the same settings draw the same picture.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Generator {
    pub kind: Kind,
    /// How many pieces (rows, tiles, stripes) across.
    pub count: u32,
    /// The joint between pieces, as a share of one (for stripes and dots, how much is gap).
    pub gap: f32,
    /// How much each piece's colour and height wander, 0..1.
    pub variation: f32,
    /// How raised the pieces are above the joints, 0..1.
    pub bevel: f32,
    pub rough: f32,
    pub seed: u32,
    /// The pieces' colour and the joints' (sRGB).
    pub colour: [u8; 3],
    pub joint: [u8; 3],
}

impl Generator {
    pub fn name(&self) -> String {
        format!("{} pattern", self.kind.name())
    }
}

/// What a texel is: inside a piece (how far from its edge, in pieces) or in a joint, and which
/// piece.
struct Cell {
    /// Distance to the nearest edge, as a share of a piece; 0 on the edge.
    edge: f32,
    id: f32,
}

/// A tiling hash for a cell, wrapping every `n`.
fn cell_hash(x: i32, y: i32, n: i32, seed: u32) -> f32 {
    hash(x.rem_euclid(n), y.rem_euclid(n), seed)
}

fn layout(g: &Generator, p: Vec2) -> Cell {
    let n = g.count.max(1) as f32;
    let ni = g.count.max(1) as i32;
    match g.kind {
        Kind::Bricks => {
            // Rows of bricks twice as wide as tall, every other row shifted half a brick.
            let row = (p.y * n).floor();
            let per = (n / 2.0).max(1.0);
            let x = p.x * per + if row as i32 % 2 == 0 { 0.0 } else { 0.5 };
            let (fx, fy) = (x.fract(), (p.y * n).fract());
            let col = (x.floor() as i32).rem_euclid(per as i32);
            Cell { edge: (fx.min(1.0 - fx) * n / per).min(fy.min(1.0 - fy)), id: hash(col, (row as i32).rem_euclid(ni), g.seed) }
        }
        Kind::Planks => {
            // Long boards, each row's joint somewhere of its own.
            let row = (p.y * n).floor();
            let joint = cell_hash(row as i32, 0, ni, g.seed + 3);
            let x = (p.x + joint).fract();
            let fy = (p.y * n).fract();
            Cell { edge: fy.min(1.0 - fy).min(x.min(1.0 - x) * n), id: cell_hash(row as i32, 1, ni, g.seed) }
        }
        Kind::Tiles | Kind::Checker => {
            let (x, y) = (p.x * n, p.y * n);
            let (fx, fy) = (x.fract(), y.fract());
            let id = if g.kind == Kind::Checker { ((x.floor() + y.floor()) as i32).rem_euclid(2) as f32 } else { cell_hash(x as i32, y as i32, ni, g.seed) };
            Cell { edge: fx.min(1.0 - fx).min(fy).min(1.0 - fy), id }
        }
        Kind::Hexagons => {
            // The cells round a hex lattice, a whole even number of rows tall so it tiles;
            // each texel belongs to the nearest centre, and the joint is where two are as near.
            let rows = ((n * 1.1547 / 2.0).round() * 2.0).max(2.0);
            let ri = rows as i32;
            let q = Vec2::new(p.x * n, p.y * rows);
            let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
            let (mut f1, mut f2, mut id) = (9.0f32, 9.0f32, 0.0);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (ix + dx, iy + dy);
                    let shift = if cy.rem_euclid(2) == 0 { 0.5 } else { 0.0 };
                    let c = Vec2::new(cx as f32 + shift, cy as f32 + 0.5);
                    let d = (q - c) * Vec2::new(1.0, 0.866);
                    let d = d.length();
                    if d < f1 {
                        (f2, f1, id) = (f1, d, hash(cx.rem_euclid(ni), cy.rem_euclid(ri), g.seed));
                    } else if d < f2 {
                        f2 = d;
                    }
                }
            }
            Cell { edge: (f2 - f1) * 0.5, id }
        }
        Kind::Stones => {
            // Cells around scattered points; the joint is where two are equally near.
            let q = p * n;
            let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
            let (mut f1, mut f2, mut id) = (9.0f32, 9.0f32, 0.0);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (ix + dx, iy + dy);
                    let c = Vec2::new(cx as f32 + 0.2 + 0.6 * cell_hash(cx, cy, ni, g.seed), cy as f32 + 0.2 + 0.6 * cell_hash(cx, cy, ni, g.seed + 1));
                    let d = (q - c).length();
                    if d < f1 {
                        (f2, f1, id) = (f1, d, cell_hash(cx, cy, ni, g.seed + 2));
                    } else if d < f2 {
                        f2 = d;
                    }
                }
            }
            Cell { edge: (f2 - f1) * 0.5, id }
        }
        Kind::Stripes => {
            let f = (p.x * n).fract();
            let on = f < 1.0 - g.gap.clamp(0.05, 0.95);
            Cell { edge: if on { 0.5 } else { 0.0 }, id: ((p.x * n).floor() as i32).rem_euclid(ni) as f32 / n }
        }
        Kind::Dots => {
            let q = p * n;
            let d = (q - q.floor() - Vec2::splat(0.5)).length();
            let radius = 0.5 * (1.0 - g.gap.clamp(0.0, 0.95));
            Cell { edge: (radius - d).max(0.0), id: cell_hash(q.x as i32, q.y as i32, ni, g.seed) }
        }
        Kind::Noise => {
            let v = fbm(p.x, p.y, ni, 5, g.seed);
            Cell { edge: v, id: v }
        }
    }
}

fn texel(g: &Generator, p: Vec2) -> ([f32; 3], f32, f32) {
    let c = layout(g, p);
    let a = g.colour.map(|v| v as f32 / 255.0);
    let b = g.joint.map(|v| v as f32 / 255.0);
    let grit = fbm(p.x, p.y, 32, 3, g.seed + 9);
    if g.kind == Kind::Noise {
        let t = smoothstep(0.25, 0.75, c.edge);
        let colour = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
        return (colour, 0.5 + g.bevel * 0.3 * (c.edge - 0.5) * 2.0, g.rough);
    }
    // Pieces rise from the joint over a bevel; joints are flat and low.
    let gap = if matches!(g.kind, Kind::Stripes | Kind::Dots) { 0.0 } else { g.gap.max(0.0) * 0.5 };
    let soft = 0.01 + 0.05 * g.bevel;
    let inside = smoothstep(gap, gap + 0.004, c.edge);
    let rise = smoothstep(gap, gap + soft, c.edge);
    let tone = 1.0 + g.variation * (c.id - 0.5) * 0.6 + 0.12 * g.variation * (grit - 0.5);
    // A checker's squares take the two colours in turn.
    let base = if g.kind == Kind::Checker && c.id > 0.5 { b } else { a };
    let piece = base.map(|v| (v * tone).clamp(0.0, 1.0));
    let colour = [0, 1, 2].map(|k| b[k] + (piece[k] - b[k]) * inside);
    let height = 0.5 + g.bevel * 0.3 * (rise - 0.5) * 2.0 + 0.04 * g.variation * (grit - 0.5) * inside;
    let rough = (g.rough + 0.1 * (grit - 0.5)).clamp(0.02, 1.0) * inside + 0.95 * (1.0 - inside);
    (colour, height, rough)
}

/// The generator's maps.
pub fn pixels(g: &Generator) -> Pixels {
    let n = SIZE;
    let mut colour = Vec::with_capacity((n * n * 4) as usize);
    let mut surface = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (c, h, r) = texel(g, Vec2::new((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32));
            colour.extend_from_slice(&[to8(c[0]), to8(c[1]), to8(c[2]), 255]);
            surface.extend_from_slice(&[to8(h), to8(r), 0, 255]);
        }
    }
    Pixels {
        colour: Image { width: n, height: n, rgba: colour },
        height: Image { width: n, height: n, rgba: surface },
        rough_map: true,
        metal_map: false,
        found: vec!["colour", "height", "roughness"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pattern tiles: a point and the same point a whole tile along look the same.
    #[test]
    fn patterns_tile() {
        for k in Kind::ALL {
            let g = k.starter();
            for i in 0..200 {
                let p = Vec2::new(hash(i, 0, 5), hash(i, 1, 5));
                for step in [Vec2::X, Vec2::Y] {
                    let (a, b) = (texel(&g, p), texel(&g, p + step));
                    let d = (0..3).map(|c| (a.0[c] - b.0[c]).abs()).fold(0.0, f32::max).max((a.1 - b.1).abs());
                    assert!(d < 0.02, "{} doesn't repeat at {p} + {step}: off by {d}", k.name());
                }
            }
        }
    }
}

/// `UMBER_PATTERN_SHEET=out.png cargo test pattern_sheet -- --ignored` draws every pattern's
/// starting settings lit from the top left by their height, to look them over.
#[cfg(test)]
#[test]
#[ignore]
fn pattern_sheet() {
    let Ok(out) = std::env::var("UMBER_PATTERN_SHEET") else { return };
    let (cell, cols) = (SIZE / 2 + 12, 5u32);
    let rows = (Kind::ALL.len() as u32).div_ceil(cols);
    let mut sheet = image::RgbImage::from_pixel(cell * cols, cell * rows, image::Rgb([40, 38, 36]));
    let l = glam::Vec3::new(-0.5, -0.5, 0.7).normalize();
    for (i, k) in Kind::ALL.iter().enumerate() {
        let px = pixels(&k.starter());
        let n = SIZE as usize;
        let at = |x: usize, y: usize, c: usize, img: &Image| img.rgba[((y % n) * n + (x % n)) * 4 + c] as f32 / 255.0;
        let (ox, oy) = ((i as u32 % cols) * cell + 6, (i as u32 / cols) * cell + 6);
        for y in 0..n / 2 {
            for x in 0..n / 2 {
                let (sx, sy) = (x * 2, y * 2);
                let h = |x: usize, y: usize| at(x, y, 0, &px.height);
                let nrm = glam::Vec3::new(-(h(sx + 1, sy) - h(sx + n - 1, sy)) * 30.0, -(h(sx, sy + 1) - h(sx, sy + n - 1)) * 30.0, 1.0).normalize();
                let lit = 0.35 + 0.75 * nrm.dot(l).max(0.0);
                let c = |k: usize| (at(sx, sy, k, &px.colour) * lit * 255.0).clamp(0.0, 255.0) as u8;
                sheet.put_pixel(ox + x as u32, oy + y as u32, image::Rgb([c(0), c(1), c(2)]));
            }
        }
    }
    sheet.save(out).unwrap();
}
