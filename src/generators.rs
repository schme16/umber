//! Pattern generators: bricks, planks, tiles, hexagons, stones, noise, stripes, checks, dots,
//! herringbone, basket weave, tread plate, chevrons, panels, grating, perforated plate, scales,
//! ashlar, diamonds, waves and triangles, each with a few settings (how many across, the gap between, how much each piece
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
    Herringbone,
    Basketweave,
    TreadPlate,
    Chevron,
    Panels,
    Grating,
    Perforated,
    Scales,
    Ashlar,
    Diamonds,
    Waves,
    Triangles,
}

impl Kind {
    pub const ALL: [Kind; 21] = [
        Kind::Bricks,
        Kind::Planks,
        Kind::Tiles,
        Kind::Hexagons,
        Kind::Stones,
        Kind::Noise,
        Kind::Stripes,
        Kind::Checker,
        Kind::Dots,
        Kind::Herringbone,
        Kind::Basketweave,
        Kind::TreadPlate,
        Kind::Chevron,
        Kind::Panels,
        Kind::Grating,
        Kind::Perforated,
        Kind::Scales,
        Kind::Ashlar,
        Kind::Diamonds,
        Kind::Waves,
        Kind::Triangles,
    ];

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
            Kind::Herringbone => "Herringbone",
            Kind::Basketweave => "Basket weave",
            Kind::TreadPlate => "Tread plate",
            Kind::Chevron => "Chevron",
            Kind::Panels => "Panels",
            Kind::Grating => "Grating",
            Kind::Perforated => "Perforated",
            Kind::Scales => "Scales",
            Kind::Ashlar => "Ashlar",
            Kind::Diamonds => "Diamonds",
            Kind::Waves => "Waves",
            Kind::Triangles => "Triangles",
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
            Kind::Herringbone => Generator { count: 12, colour: [160, 108, 64], joint: [50, 34, 22], gap: 0.04, variation: 0.5, rough: 0.6, ..g },
            Kind::Basketweave => Generator { count: 8, colour: [150, 72, 50], joint: [150, 142, 130], gap: 0.06, ..g },
            Kind::TreadPlate => Generator { count: 8, colour: [150, 152, 156], joint: [120, 122, 126], gap: 0.0, variation: 0.05, bevel: 0.7, rough: 0.45, ..g },
            Kind::Chevron => Generator { count: 6, colour: [40, 44, 52], joint: [230, 225, 215], gap: 0.5, variation: 0.05, bevel: 0.1, rough: 0.5, ..g },
            Kind::Panels => Generator { count: 3, colour: [110, 116, 122], joint: [30, 32, 36], gap: 0.015, variation: 0.25, bevel: 0.4, rough: 0.5, ..g },
            Kind::Grating => Generator { count: 12, colour: [120, 122, 124], joint: [12, 12, 14], gap: 0.25, variation: 0.05, bevel: 0.6, rough: 0.55, ..g },
            Kind::Perforated => Generator { count: 16, colour: [170, 172, 176], joint: [10, 10, 12], gap: 0.45, variation: 0.03, bevel: 0.5, rough: 0.4, ..g },
            Kind::Scales => Generator { count: 8, colour: [96, 88, 82], joint: [40, 36, 34], gap: 0.04, variation: 0.35, bevel: 0.6, rough: 0.7, ..g },
            Kind::Ashlar => Generator { count: 6, colour: [176, 166, 148], joint: [96, 90, 80], gap: 0.05, variation: 0.35, rough: 0.85, ..g },
            Kind::Diamonds => Generator { count: 6, colour: [220, 214, 200], joint: [60, 58, 54], gap: 0.03, variation: 0.1, rough: 0.3, ..g },
            Kind::Waves => Generator { count: 8, colour: [40, 90, 140], joint: [220, 230, 235], gap: 0.5, variation: 0.05, bevel: 0.15, rough: 0.5, ..g },
            Kind::Triangles => Generator { count: 6, colour: [200, 150, 60], joint: [40, 36, 30], gap: 0.03, variation: 0.4, rough: 0.5, ..g },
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
        Kind::Herringbone => {
            // Boards two units long, laid in a staircase: by (x - y) mod 4 a unit is the left or
            // right of a flat board, or the top or bottom of an upright one. Tiles in fours.
            let n = (n / 4.0).round().max(1.0) * 4.0;
            let ni = n as i32;
            let (x, y) = (p.x * n, p.y * n);
            let (i, j) = (x.floor() as i32, y.floor() as i32);
            let ((x0, y0), (w, h)) = match (i - j).rem_euclid(4) {
                0 => ((i, j), (2, 1)),
                1 => ((i - 1, j), (2, 1)),
                2 => ((i, j - 1), (1, 2)),
                _ => ((i, j), (1, 2)),
            };
            let (lx, ly) = (x - x0 as f32, y - y0 as f32);
            let edge = lx.min(w as f32 - lx).min(ly).min(h as f32 - ly);
            Cell { edge, id: cell_hash(x0, y0, ni, g.seed) }
        }
        Kind::Basketweave => {
            // Squares of two bricks side by side, turned a quarter each square along.
            let n = (n / 2.0).round().max(1.0) * 2.0;
            let ni = n as i32;
            let (x, y) = (p.x * n, p.y * n);
            let (bx, by) = ((x / 2.0).floor(), (y / 2.0).floor());
            let (lx, ly) = (x - bx * 2.0, y - by * 2.0);
            let across = (bx as i32 + by as i32).rem_euclid(2) == 0;
            let (along, side, sub) = if across { (lx, ly.fract(), ly.floor()) } else { (ly, lx.fract(), lx.floor()) };
            let edge = (along.min(2.0 - along) * 0.5).min(side.min(1.0 - side));
            Cell { edge, id: hash((bx as i32 * 2 + sub as i32).rem_euclid(ni), (by as i32).rem_euclid(ni / 2), g.seed) }
        }
        Kind::TreadPlate => {
            // Raised lozenges on steel, each square's turned the other way to the next.
            let n = (n / 2.0).round().max(1.0) * 2.0;
            let (x, y) = (p.x * n, p.y * n);
            let (fx, fy) = (x.fract() - 0.5, y.fract() - 0.5);
            let turn = if (x.floor() as i32 + y.floor() as i32).rem_euclid(2) == 0 { 1.0 } else { -1.0 };
            let (u, v) = ((fx + turn * fy) * 0.7071, (fx - turn * fy) * 0.7071);
            let d = ((u / 0.44).powi(2) + (v / 0.13).powi(2)).sqrt();
            Cell { edge: ((1.0 - d) * 0.13).max(0.0), id: 0.5 }
        }
        Kind::Chevron => {
            // Stripes bent into a zigzag.
            let zig = ((p.x * n).fract() - 0.5).abs();
            let s = p.y * n + zig * 1.2;
            let on = s.rem_euclid(1.0) < 1.0 - g.gap.clamp(0.05, 0.95);
            Cell { edge: if on { 0.5 } else { 0.0 }, id: (s.floor() as i32).rem_euclid(ni) as f32 / n }
        }
        Kind::Panels => {
            // Hull panels: squares split in two or four, some of the halves split again.
            let (x, y) = (p.x * n, p.y * n);
            let (i, j) = (x.floor() as i32, y.floor() as i32);
            let (mut lo, mut hi) = (Vec2::new(i as f32, j as f32), Vec2::new(i as f32 + 1.0, j as f32 + 1.0));
            let q = Vec2::new(x, y);
            let (wi, wj) = (i.rem_euclid(ni), j.rem_euclid(ni));
            let mut key = (wi * 7 + wj * 13) as u32;
            for depth in 0..3 {
                let h = cell_hash(i, j, ni, g.seed + key % 97 + depth * 31);
                if depth > 0 && h < 0.35 {
                    break;
                }
                let size = hi - lo;
                let cut = 0.35 + 0.3 * cell_hash(i, j, ni, g.seed + 5 + key % 89);
                if size.x >= size.y {
                    let at = lo.x + size.x * cut;
                    if q.x < at { hi.x = at } else { lo.x = at; key += 1 }
                } else {
                    let at = lo.y + size.y * cut;
                    if q.y < at { hi.y = at } else { lo.y = at; key += 2 }
                }
                key = key.wrapping_mul(3).wrapping_add(depth);
            }
            let edge = (q.x - lo.x).min(hi.x - q.x).min(q.y - lo.y).min(hi.y - q.y);
            // Numbered by where it sits in its square, so the same panel a tile along matches.
            let at = lo - Vec2::new(i as f32, j as f32);
            Cell { edge, id: hash(wi * 64 + (at.x * 16.0) as i32, wj * 64 + (at.y * 16.0) as i32, g.seed) }
        }
        Kind::Grating => {
            // Bars round square holes; the gap is how thick the bars are.
            let (fx, fy) = ((p.x * n).fract() - 0.5, (p.y * n).fract() - 0.5);
            let hole = 0.5 * (1.0 - g.gap.clamp(0.05, 0.9));
            let out = (fx.abs() - hole).max(fy.abs() - hole);
            Cell { edge: out.max(0.0), id: 0.5 }
        }
        Kind::Perforated => {
            // A plate with round holes in a staggered grid; the gap is how big the holes are.
            let n = (n / 2.0).round().max(1.0) * 2.0;
            let row = (p.y * n).floor();
            let x = p.x * n + if row as i32 % 2 == 0 { 0.0 } else { 0.5 };
            let d = (Vec2::new(x.fract(), (p.y * n).fract()) - Vec2::splat(0.5)).length();
            let radius = 0.5 * g.gap.clamp(0.05, 0.95);
            Cell { edge: (d - radius).max(0.0), id: 0.5 }
        }
        Kind::Scales => {
            // Overlapping rounded scales, each row lying over the one above it (an even count
            // of rows, so the staggering comes round right).
            let n = (n / 2.0).round().max(1.0) * 2.0;
            let ni = n as i32;
            let (x, y) = (p.x * n, p.y * n);
            let row = y.floor() as i32;
            let mut best = None;
            // The row above lies on top, so each scale shows its rounded bottom.
            for r in [row, row + 1] {
                let shift = if r.rem_euclid(2) == 0 { 0.0 } else { 0.5 };
                let cx = (x - shift).round() + shift;
                let d = (Vec2::new(x, y) - Vec2::new(cx, r as f32)).length();
                if d < 0.62 && best.is_none() {
                    best = Some((0.62 - d, cell_hash(((cx - shift) as i32).rem_euclid(ni), r, ni, g.seed)));
                }
            }
            let (edge, id) = best.unwrap_or((0.0, 0.0));
            Cell { edge, id }
        }
        Kind::Ashlar => {
            // Rows of dressed stone blocks of uneven lengths.
            let row = (p.y * n).floor() as i32;
            let fy = (p.y * n).fract();
            let blocks = ((n / 2.0).round() as i32).max(2);
            let mut cuts: Vec<f32> = (0..blocks).map(|k| (k as f32 + 0.25 + 0.5 * cell_hash(row, k, ni, g.seed + 7)) / blocks as f32).collect();
            cuts.sort_by(f32::total_cmp);
            let x = p.x.rem_euclid(1.0);
            let mut d = f32::MAX;
            let mut k_at = 0;
            for (k, c) in cuts.iter().enumerate() {
                for wrap in [-1.0, 0.0, 1.0] {
                    let dd = (x - (c + wrap)).abs();
                    if dd < d {
                        d = dd;
                    }
                }
                if x >= *c {
                    k_at = k + 1;
                }
            }
            Cell { edge: (d * n).min(fy).min(1.0 - fy), id: cell_hash(row, k_at as i32 % blocks, ni, g.seed) }
        }
        Kind::Diamonds => {
            // Tiles turned a quarter of a turn on end.
            let half = (n * 0.5).round().max(1.0);
            let (u, v) = ((p.x + p.y) * half, (p.x - p.y) * half);
            let (fu, fv) = (u.rem_euclid(1.0), v.rem_euclid(1.0));
            let edge = fu.min(1.0 - fu).min(fv).min(1.0 - fv) * 1.4142;
            let hi = half as i32;
            Cell { edge, id: hash((u.floor() as i32).rem_euclid(hi), (v.floor() as i32).rem_euclid(hi), g.seed) }
        }
        Kind::Waves => {
            let bends = (n / 2.0).round().max(1.0);
            let s = p.y * n + 0.35 * (p.x * bends * std::f32::consts::TAU).sin();
            let on = s.rem_euclid(1.0) < 1.0 - g.gap.clamp(0.05, 0.95);
            Cell { edge: if on { 0.5 } else { 0.0 }, id: (s.floor() as i32).rem_euclid(ni) as f32 / n }
        }
        Kind::Triangles => {
            // Squares cut corner to corner, the cut turning each square along (an even count,
            // so the turns come round right at the edge).
            let n = (n / 2.0).round().max(1.0) * 2.0;
            let ni = n as i32;
            let (x, y) = (p.x * n, p.y * n);
            let (fx, fy) = (x.fract(), y.fract());
            let flip = (x.floor() as i32 + y.floor() as i32).rem_euclid(2) == 0;
            let (a, b) = if flip { (fx, fy) } else { (1.0 - fx, fy) };
            let upper = a > b;
            let diag = (a - b).abs() * 0.7071;
            let edge = fx.min(1.0 - fx).min(fy).min(1.0 - fy).min(diag);
            Cell { edge, id: hash((x.floor() as i32 * 2 + upper as i32).rem_euclid(ni * 2), (y.floor() as i32).rem_euclid(ni), g.seed) }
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
    let gap = if matches!(g.kind, Kind::Stripes | Kind::Dots | Kind::Chevron | Kind::Waves | Kind::Grating | Kind::Perforated | Kind::TreadPlate) { 0.0 } else { g.gap.max(0.0) * 0.5 };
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
        effects: None,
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
