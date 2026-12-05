//! Brick and tile: red brick, London stock, painted brick, glazed wall tiles, terracotta floor
//! tiles and hexagon tiles. Pieces laid in a pattern with mortar or grout in the joints,
//! lower and rougher than the faces. The layouts are worked out in the graph, so edges stay
//! sharp at any size and the pieces repeat when tiled.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::materials::{AGES, LICHEN, SOIL, Weathering, look};

/// Pieces in courses (rows) `rows` high with `cols` to a row, every other row shifted half a
/// piece when `stagger`: how far in from a joint a point is (0 on it, in rows' heights, at most
/// half), and a number 0..1 for each piece. `wobble` makes the joints wander, as hand-laid
/// ones do.
fn courses(g: &mut G, rows: f32, cols: f32, stagger: bool, wobble: f32, seed: u32) -> (V, V) {
    let y = g.waves(true, 0.0, 1.0, None);
    let fy = g.waves(true, 0.0, rows, None);
    let row = g.sum(0.0, &[(y, rows), (fy, -1.0)]);
    let x = g.waves(true, 1.0, 0.0, None);
    let u = if stagger {
        let half = g.mul(row, 0.5);
        let f = g.frac(half);
        let odd = g.gt(f, 0.25);
        g.sum(0.0, &[(x, cols), (odd, 0.5)])
    } else {
        g.mul(x, cols)
    };
    let fx = g.frac(u);
    let col = g.sum(0.0, &[(u, 1.0), (fx, -1.0)]);
    let dx = g.diff_k(fx, 0.5);
    let dy = g.diff_k(fy, 0.5);
    let k = rows / cols;
    let ex = g.sum(0.5 * k, &[(dx, -k)]);
    let ey = g.sum(0.5, &[(dy, -1.0)]);
    let edge = g.min_v(ex, ey);
    let edge = wobbled(g, edge, wobble, seed);
    let key = g.sum(0.0, &[(col, 1.0), (row, 37.0)]);
    let id = g.rand(key, seed + 1);
    (edge, id)
}

/// Hexagons `n` across a row: the same two numbers. The centres sit on a lattice in two
/// interleaved sets, one for even rows and one for odd; each point takes the nearer centre, and
/// its distance to the hexagon's edge comes from the three directions the neighbours lie in.
fn hexes(g: &mut G, n: f32, wobble: f32, seed: u32) -> (V, V) {
    let rows = ((n * 1.1547 / 2.0).round() * 2.0).max(2.0);
    let rs = n / rows;
    let half = rows / 2.0;
    let x = g.waves(true, 1.0, 0.0, None);
    let y = g.waves(true, 0.0, 1.0, None);
    let u = g.mul(x, n);
    let v = g.mul(y, rows);
    // Even rows: centres half a hexagon in.
    let fu = g.frac(u);
    let dx_a = g.sum(-0.5, &[(fu, 1.0)]);
    let ta = g.sum(0.25, &[(v, 0.5)]);
    let fa = g.frac(ta);
    let dy_a = g.sum(-1.0, &[(fa, 2.0)]);
    let ka = g.sum(0.0, &[(ta, 1.0), (fa, -1.0)]);
    let ia = g.sum(0.0, &[(u, 1.0), (fu, -1.0)]);
    let wrap = g.gt(ka, half - 0.5);
    let ka = g.sum(0.0, &[(ka, 1.0), (wrap, -half)]);
    // Odd rows: centres on the whole numbers.
    let ub = g.sum(0.5, &[(u, 1.0)]);
    let fb = g.frac(ub);
    let dx_b = g.sum(-0.5, &[(fb, 1.0)]);
    let tb = g.sum(-0.25, &[(v, 0.5)]);
    let fbb = g.frac(tb);
    let dy_b = g.sum(-1.0, &[(fbb, 2.0)]);
    let kb = g.sum(0.0, &[(tb, 1.0), (fbb, -1.0)]);
    let ib = g.sum(0.0, &[(ub, 1.0), (fb, -1.0)]);
    let over = g.gt(ib, n - 0.5);
    let ib = g.sum(0.0, &[(ib, 1.0), (over, -n)]);
    let before = g.gt(kb, -0.5);
    let before = g.inv(before);
    let kb = g.sum(0.0, &[(kb, 1.0), (before, half)]);
    // Which is nearer.
    let (ax, bx) = (g.mulv(dx_a, dx_a), g.mulv(dx_b, dx_b));
    let (ay, by) = (g.mul(dy_a, rs), g.mul(dy_b, rs));
    let (ay, by) = (g.mulv(ay, ay), g.mulv(by, by));
    let da = g.sum(0.0, &[(ax, 1.0), (ay, 1.0)]);
    let db = g.sum(0.0, &[(bx, 1.0), (by, 1.0)]);
    let sel = g.gt_v(da, db);
    let dx = g.lerp(dx_a, dx_b, sel);
    let dy = g.lerp(dy_a, dy_b, sel);
    let key_a = g.sum(0.0, &[(ia, 1.0), (ka, 57.0)]);
    let key_b = g.sum(29.0, &[(ib, 1.0), (kb, 57.0)]);
    let id_a = g.rand(key_a, seed + 1);
    let id_b = g.rand(key_b, seed + 1);
    let id = g.lerp(id_a, id_b, sel);
    // Distance to the edge along each of the three directions the neighbours lie in.
    let lw = (0.25 + rs * rs).sqrt();
    let adx = g.diff_k(dx, 0.0);
    let e1 = g.sum(0.5, &[(adx, -1.0)]);
    let p1 = g.sum(0.0, &[(dx, 0.5), (dy, rs * rs)]);
    let p2 = g.sum(0.0, &[(dx, -0.5), (dy, rs * rs)]);
    let q1 = g.diff_k(p1, 0.0);
    let q2 = g.diff_k(p2, 0.0);
    let e2 = g.sum(lw / 2.0, &[(q1, -1.0 / lw)]);
    let e3 = g.sum(lw / 2.0, &[(q2, -1.0 / lw)]);
    let e12 = g.min_v(e1, e2);
    let edge = g.min_v(e12, e3);
    let edge = wobbled(g, edge, wobble, seed);
    (edge, id)
}

fn wobbled(g: &mut G, edge: V, wobble: f32, seed: u32) -> V {
    if wobble <= 0.0 {
        return edge;
    }
    let w = g.noise(36, 2, seed + 2);
    g.sum(-wobble * 0.5, &[(edge, 1.0), (w, wobble)])
}

/// What the pieces and the joints are made of.
#[derive(Clone, Copy)]
struct Pieces {
    /// Face colour between these, by piece, and how much the piece's number moves it.
    lo: [f32; 3],
    hi: [f32; 3],
    spread: f32,
    /// Blotchy tone across a piece, sand grain, dark pits, chipped edges, the odd burnt dark
    /// piece, and sooty patches, each 0..1.
    mottle: f32,
    grain: f32,
    pits: f32,
    chips: f32,
    burnt: f32,
    soot: f32,
    /// The mortar or grout, between two colours.
    joint_lo: [f32; 3],
    joint_hi: [f32; 3],
    /// Half the joint's width, how wide the rounded edge is, and how far the joint sits below.
    gap: f32,
    bevel: f32,
    recess: f32,
    rough: f32,
    joint_rough: f32,
    /// A web of fine cracks in a glaze, 0..1.
    craze: f32,
    seed: u32,
}

fn pieces(g: &mut G, layout: (V, V), p: &Pieces) -> Tex {
    let (edge, id) = layout;
    let sd = p.seed;
    let inside = g.ss(edge, p.gap, p.gap + 0.012);
    let rise = g.ss(edge, p.gap, p.gap + p.bevel);
    // The face.
    let blot = g.noise(7, 3, sd + 3);
    let sand = g.noise(160, 2, sd + 4);
    let pit_n = g.noise(110, 1, sd + 5);
    let pit = g.ss(pit_n, 0.84, 0.9);
    let pit = g.mul(pit, p.pits);
    let t = g.sum(0.0, &[(id, p.spread), (blot, p.mottle * 0.6)]);
    let t = g.sum(0.0, &[(t, 1.0 / (p.spread + p.mottle * 0.6).max(0.01))]);
    let face = g.ramp(t, p.lo, p.hi);
    let mut c = face;
    if p.burnt > 0.0 {
        let b = g.ss(id, 1.0 - p.burnt, 1.0 - p.burnt * 0.3);
        let dark = g.col([p.lo[0] * 0.55, p.lo[1] * 0.6, p.lo[2] * 0.7]);
        let k = g.mul(b, 0.8);
        c = g.mixc(c, dark, k);
    }
    // Chips: nicks out of the edges.
    let chip_n = g.noise(46, 3, sd + 6);
    let nick = g.ss(chip_n, 0.7, 0.8);
    let near = g.ss(edge, p.gap + 0.1, p.gap + 0.01);
    let chip = g.mulv(nick, near);
    let chip = g.mul(chip, p.chips);
    if p.soot > 0.0 {
        let s = g.noise(6, 4, sd + 7);
        let s = g.ss(s, 0.5, 0.8);
        let s2 = g.noise(26, 2, sd + 8);
        let s = g.mulv(s, s2);
        let grey = g.col([0.3, 0.28, 0.24]);
        let k = g.mul(s, p.soot);
        c = g.mixc(c, grey, k);
    }
    let arris = g.inv(rise);
    let f = g.sum(0.88, &[(sand, 0.2 * p.grain), (pit, -0.3), (chip, -0.25), (arris, -0.1)]);
    let c = g.tint(c, f);
    // The joints.
    let jn = g.noise(120, 2, sd + 9);
    let joint = g.ramp(jn, p.joint_lo, p.joint_hi);
    let c = g.mixc(joint, c, inside);
    let mut c = c;
    // Crazing.
    let mut craze = None;
    if p.craze > 0.0 {
        let (_, gap, _) = g.cells(30, sd + 10, None);
        let net = g.ss(gap, 0.03, 0.0);
        let net = g.mul(net, p.craze);
        let f = g.one_minus(net, 0.2);
        let f = g.sum(1.0, &[(f, 1.0), (inside, -1.0)]);
        let f = g.min_k(f, 1.0);
        c = g.tint(c, f);
        craze = Some(net);
    }
    // Height: faces up, joints down, edges rounded, grain and nicks small.
    let mut hterms = vec![(rise, p.recess), (sand, 0.012 * p.grain), (pit, -0.02), (chip, -0.03), (id, 0.008 * p.spread)];
    if let Some(net) = craze {
        hterms.push((net, -0.006));
    }
    let h = g.sum(0.5 - p.recess, &hterms);
    let mut rterms = vec![(inside, p.rough - p.joint_rough), (sand, 0.06 * p.grain), (pit, 0.1), (chip, 0.15)];
    if let Some(net) = craze {
        rterms.push((net, 0.25));
    }
    let r = g.sum(p.joint_rough, &rterms);
    let m = g.k(0.0);
    Tex { c, h, r, m }
}

const RED: Pieces = Pieces { lo: [0.46, 0.17, 0.12], hi: [0.68, 0.3, 0.2], spread: 0.8, mottle: 0.5, grain: 1.0, pits: 0.6, chips: 0.5, burnt: 0.07, soot: 0.0, joint_lo: [0.5, 0.48, 0.43], joint_hi: [0.66, 0.64, 0.58], gap: 0.045, bevel: 0.08, recess: 0.06, rough: 0.86, joint_rough: 0.97, craze: 0.0, seed: 6100 };
const STOCK: Pieces = Pieces { lo: [0.6, 0.5, 0.3], hi: [0.8, 0.7, 0.46], spread: 0.8, mottle: 0.8, grain: 1.0, pits: 0.9, chips: 0.7, burnt: 0.06, soot: 0.7, joint_lo: [0.66, 0.64, 0.58], joint_hi: [0.8, 0.78, 0.72], gap: 0.05, bevel: 0.09, recess: 0.06, rough: 0.88, joint_rough: 0.97, craze: 0.0, seed: 6200 };
const PAINTED: Pieces = Pieces { lo: [0.84, 0.83, 0.79], hi: [0.9, 0.88, 0.84], spread: 0.25, mottle: 0.5, grain: 0.7, pits: 0.0, chips: 0.0, burnt: 0.0, soot: 0.0, joint_lo: [0.66, 0.65, 0.61], joint_hi: [0.76, 0.74, 0.7], gap: 0.045, bevel: 0.08, recess: 0.05, rough: 0.74, joint_rough: 0.82, craze: 0.0, seed: 6300 };
const WALL: Pieces = Pieces { lo: [0.46, 0.68, 0.68], hi: [0.58, 0.76, 0.74], spread: 0.3, mottle: 0.3, grain: 0.0, pits: 0.0, chips: 0.0, burnt: 0.0, soot: 0.0, joint_lo: [0.62, 0.62, 0.6], joint_hi: [0.76, 0.76, 0.73], gap: 0.025, bevel: 0.07, recess: 0.03, rough: 0.07, joint_rough: 0.92, craze: 0.35, seed: 6400 };
const FLOOR: Pieces = Pieces { lo: [0.68, 0.36, 0.2], hi: [0.86, 0.5, 0.28], spread: 0.85, mottle: 0.7, grain: 0.8, pits: 0.6, chips: 0.8, burnt: 0.0, soot: 0.0, joint_lo: [0.5, 0.45, 0.38], joint_hi: [0.62, 0.57, 0.48], gap: 0.045, bevel: 0.1, recess: 0.06, rough: 0.74, joint_rough: 0.95, craze: 0.0, seed: 6500 };
const HEX: Pieces = Pieces { lo: [0.86, 0.86, 0.84], hi: [0.93, 0.93, 0.91], spread: 0.2, mottle: 0.2, grain: 0.0, pits: 0.0, chips: 0.0, burnt: 0.0, soot: 0.0, joint_lo: [0.24, 0.24, 0.23], joint_hi: [0.34, 0.34, 0.32], gap: 0.025, bevel: 0.06, recess: 0.03, rough: 0.09, joint_rough: 0.93, craze: 0.15, seed: 6600 };

fn brick(g: &mut G, p: &Pieces, ages: Weathering) -> Made {
    let layout = courses(g, 8.0, 4.0, true, 0.02, p.seed);
    Made { fx: super::Fx::NONE, tex: pieces(g, layout, p), trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const B: &[&str] = &["brick", "masonry"];
    const T: &[&str] = &["tile", "masonry"];
    vec![
        Entry { slug: "brick-red", name: "Red brick", group: "Brick and tile", tags: B, build: |g| brick(g, &RED, Weathering { tone: [0.95, 0.93, 0.9], dull: 0.05, fade: 0.15, film: Some(LICHEN), reach: 0.45, patches: 8, grime: 0.6, under: Some(look([0.72, 0.45, 0.33], 0.9, 0.0)), chips: 10, polish: 0.0, ..AGES }) },
        Entry { slug: "brick-london-stock", name: "London stock brick", group: "Brick and tile", tags: B, build: |g| brick(g, &STOCK, Weathering { tone: [0.92, 0.9, 0.86], dull: 0.05, fade: 0.1, film: Some(look([0.09, 0.09, 0.09], 0.9, 0.0)), reach: 0.38, patches: 10, grime: 0.8, under: Some(look([0.82, 0.72, 0.5], 0.9, 0.0)), chips: 10, polish: 0.0, ..AGES }) },
        Entry { slug: "brick-painted", name: "Painted brick", group: "Brick and tile", tags: B, build: |g| brick(g, &PAINTED, Weathering { tone: [0.94, 0.93, 0.9], dull: 0.2, fade: 0.4, film: Some(look([0.34, 0.38, 0.24], 0.92, 0.0)), reach: 0.35, patches: 7, grime: 0.55, under: Some(look([0.58, 0.27, 0.18], 0.88, 0.0)), chips: 18, polish: 0.0, ..AGES }) },
        Entry { slug: "tile-glazed-wall", name: "Glazed wall tiles", group: "Brick and tile", tags: T, build: |g| {
            let layout = courses(g, 6.0, 6.0, false, 0.0, WALL.seed);
            Made { fx: super::Fx::NONE, tex: pieces(g, layout, &WALL), trans: None, ages: Weathering { tone: [0.97, 0.96, 0.92], dull: 0.06, grime: 0.7, under: Some(look([0.84, 0.76, 0.64], 0.9, 0.0)), chips: 14, polish: 0.0, ..AGES } }
        } },
        Entry { slug: "tile-terracotta-floor", name: "Terracotta tiles", group: "Brick and tile", tags: T, build: |g| {
            let layout = courses(g, 4.0, 4.0, false, 0.03, FLOOR.seed);
            Made { fx: super::Fx::NONE, tex: pieces(g, layout, &FLOOR), trans: None, ages: Weathering { tone: [0.93, 0.9, 0.86], dull: 0.05, fade: 0.2, film: Some(SOIL), reach: 0.5, patches: 8, grime: 0.6, under: Some(look([0.72, 0.5, 0.36], 0.85, 0.0)), chips: 8, polish: 0.7, flatten: 0.4, ..AGES } }
        } },
        Entry { slug: "tile-hexagon", name: "Hexagon tiles", group: "Brick and tile", tags: T, build: |g| {
            let layout = hexes(g, 8.0, 0.0, HEX.seed);
            Made { fx: super::Fx::NONE, tex: pieces(g, layout, &HEX), trans: None, ages: Weathering { tone: [0.97, 0.96, 0.92], dull: 0.06, grime: 0.8, under: Some(look([0.84, 0.76, 0.64], 0.9, 0.0)), chips: 14, polish: 0.0, ..AGES } }
        } },
    ]
}
