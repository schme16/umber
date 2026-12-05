//! Wood: nine species as raw flat-sawn boards, other cuts (quarter-sawn, end grain, plywood,
//! MDF), oiled and varnished finishes, and painted boards. One builder makes all the real
//! wood: a species is only a list of colours and habits (how open its pores are, how strongly
//! its late wood shows, how its rings arch), and a cut or a finish changes how they're drawn.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::graph::{BlendMode, Node};
use crate::materials::{AGES, Weathering, look};

/// Grain runs down the picture, so lines of noise change across it.
const SWAP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// What makes one wood look like itself.
#[derive(Clone, Copy)]
struct Species {
    /// The two shades of early wood that fine streaks run between, and the colour of late wood.
    early: [[f32; 3]; 2],
    late: [f32; 3],
    /// Growth rings across a board, and how strongly the late wood shows (0..1).
    rings: f32,
    contrast: f32,
    /// Where in a ring the late wood begins (0..1).
    late_from: f32,
    /// How far the rings arch into cathedrals, and how much they wander, in rings.
    arch: f32,
    /// How many arches side by side across the board.
    cols: f32,
    wander: f32,
    /// Pores: dashes of this many along the board, this many times as many across, covering
    /// more as `cover` falls, dark by `dark` and sunk by `depth`. Ring-porous woods open their
    /// pores in the early wood only.
    pore_along: i32,
    pore_across: f32,
    cover: f32,
    dark: f32,
    depth: f32,
    ring_porous: bool,
    /// Figure: lines along the grain that shift the colour towards `figure_col` by this much,
    /// this many across, wandering by `swirl`.
    figure: f32,
    figure_cells: i32,
    figure_col: [f32; 3],
    swirl: f32,
    /// Knots (pine): 0 for none.
    knots: f32,
    rough: f32,
    seed: u32,
}

const OAK: Species = Species { early: [[0.76, 0.6, 0.38], [0.68, 0.5, 0.31]], late: [0.48, 0.33, 0.18], rings: 18.0, contrast: 0.8, late_from: 0.45, arch: 5.0, cols: 2.0, wander: 0.7, pore_along: 24, pore_across: 5.0, cover: 0.56, dark: 0.4, depth: 0.04, ring_porous: true, figure: 0.0, figure_cells: 9, figure_col: [0.0; 3], swirl: 0.0, knots: 0.0, rough: 0.62, seed: 1100 };
const PINE: Species = Species { early: [[0.9, 0.74, 0.47], [0.84, 0.66, 0.4]], late: [0.7, 0.4, 0.17], rings: 22.0, contrast: 0.9, late_from: 0.4, arch: 4.0, cols: 2.0, wander: 0.5, pore_along: 10, pore_across: 12.0, cover: 0.74, dark: 0.12, depth: 0.01, ring_porous: false, figure: 0.0, figure_cells: 9, figure_col: [0.0; 3], swirl: 0.0, knots: 1.0, rough: 0.6, seed: 1200 };
const WALNUT: Species = Species { early: [[0.45, 0.3, 0.19], [0.36, 0.23, 0.14]], late: [0.22, 0.13, 0.08], rings: 14.0, contrast: 0.7, late_from: 0.5, arch: 4.0, cols: 2.0, wander: 0.9, pore_along: 20, pore_across: 8.0, cover: 0.6, dark: 0.3, depth: 0.02, ring_porous: false, figure: 0.4, figure_cells: 36, figure_col: [0.13, 0.08, 0.06], swirl: 0.25, knots: 0.0, rough: 0.52, seed: 1300 };
const MAPLE: Species = Species { early: [[0.92, 0.81, 0.62], [0.87, 0.75, 0.55]], late: [0.78, 0.63, 0.43], rings: 16.0, contrast: 0.45, late_from: 0.6, arch: 4.0, cols: 2.0, wander: 0.3, pore_along: 14, pore_across: 16.0, cover: 0.7, dark: 0.1, depth: 0.012, ring_porous: false, figure: 0.25, figure_cells: 60, figure_col: [0.97, 0.88, 0.7], swirl: 0.2, knots: 0.0, rough: 0.5, seed: 1400 };
const ASH: Species = Species { early: [[0.86, 0.74, 0.52], [0.8, 0.67, 0.46]], late: [0.62, 0.48, 0.3], rings: 12.0, contrast: 0.8, late_from: 0.5, arch: 4.0, cols: 2.0, wander: 0.5, pore_along: 28, pore_across: 6.0, cover: 0.6, dark: 0.25, depth: 0.03, ring_porous: true, figure: 0.0, figure_cells: 9, figure_col: [0.0; 3], swirl: 0.0, knots: 0.0, rough: 0.62, seed: 1500 };
const CHERRY: Species = Species { early: [[0.8, 0.5, 0.32], [0.7, 0.4, 0.25]], late: [0.54, 0.27, 0.15], rings: 18.0, contrast: 0.5, late_from: 0.6, arch: 4.0, cols: 2.0, wander: 0.5, pore_along: 18, pore_across: 14.0, cover: 0.72, dark: 0.12, depth: 0.01, ring_porous: false, figure: 0.35, figure_cells: 30, figure_col: [0.42, 0.2, 0.11], swirl: 0.3, knots: 0.0, rough: 0.46, seed: 1600 };
const BIRCH: Species = Species { early: [[0.91, 0.78, 0.57], [0.85, 0.7, 0.5]], late: [0.74, 0.55, 0.34], rings: 12.0, contrast: 0.32, late_from: 0.65, arch: 3.0, cols: 2.0, wander: 0.2, pore_along: 16, pore_across: 18.0, cover: 0.72, dark: 0.1, depth: 0.008, ring_porous: false, figure: 0.4, figure_cells: 55, figure_col: [0.52, 0.38, 0.22], swirl: 0.1, knots: 0.0, rough: 0.5, seed: 1700 };
const MAHOGANY: Species = Species { early: [[0.46, 0.22, 0.14], [0.36, 0.17, 0.11]], late: [0.34, 0.15, 0.09], rings: 12.0, contrast: 0.3, late_from: 0.5, arch: 3.0, cols: 1.0, wander: 0.6, pore_along: 12, pore_across: 9.0, cover: 0.62, dark: 0.25, depth: 0.025, ring_porous: false, figure: 0.85, figure_cells: 8, figure_col: [0.66, 0.36, 0.24], swirl: 0.15, knots: 0.0, rough: 0.5, seed: 1800 };
const EBONY: Species = Species { early: [[0.17, 0.14, 0.12], [0.12, 0.1, 0.09]], late: [0.12, 0.1, 0.09], rings: 20.0, contrast: 0.2, late_from: 0.6, arch: 4.0, cols: 2.0, wander: 0.5, pore_along: 18, pore_across: 12.0, cover: 0.74, dark: 0.1, depth: 0.008, ring_porous: false, figure: 0.8, figure_cells: 45, figure_col: [0.3, 0.2, 0.14], swirl: 0.12, knots: 0.0, rough: 0.4, seed: 1900 };

#[derive(Clone, Copy, PartialEq)]
enum Cut {
    /// Rings arch into cathedrals.
    Flat,
    /// Rings straight and close, with flecks where the rays cross.
    Quarter,
    /// The end of the log: rings round a centre.
    End,
    /// Peeled off the log in a sheet: a few broad wild arches, sheets of veneer joined.
    Rotary,
}

#[derive(Clone, Copy, PartialEq)]
enum Finish {
    Raw,
    Oiled,
    Varnished,
}

/// What a board is drawn from before a finish: its surface and the masks the finish and paint
/// read through.
struct Parts {
    tex: Tex,
    late: V,
    pore: V,
}

/// `c` times a colour.
fn times(g: &mut G, c: V, k: [f32; 3]) -> V {
    let k = g.col(k);
    g.one(Node::Blend(BlendMode::Multiply), &[c, k])
}

fn board(g: &mut G, s: &Species, cut: Cut) -> Parts {
    let sd = s.seed;
    // The rings: a sawtooth that climbs from early wood to late and drops back. A flat-sawn
    // board has them warped into arches; the end of a log has them round a centre.
    let ring = if cut == Cut::End {
        let (f1, _, _) = g.cells(1, sd + 40, None);
        let a = g.noise(3, 3, sd + 41);
        let b = g.noise(9, 2, sd + 42);
        let phase = g.sum(0.0, &[(f1, s.rings * 1.1), (a, 1.6), (b, 0.4)]);
        g.frac(phase)
    } else {
        let a = g.noise(2, 4, sd + 1);
        let b = g.noise(6, 3, sd + 2);
        let c = g.noise(14, 2, sd + 3);
        let wander = s.wander;
        // Rings are contours of `bow * (distance from the middle)^2 + up * height`: nested
        // arches, the cathedrals of a flat-sawn face. Quarter-sawn has them straight instead.
        let cols = if cut == Cut::Rotary { 1.0 } else { s.cols };
        let x = g.waves(true, cols, 0.0, None);
        let away = g.diff_k(x, 0.5);
        let bow = g.pow(away, 2.0);
        let (bowed, up, across, wander) = match cut {
            Cut::Quarter => (0.0, 0.0, (s.rings * 0.9).round(), wander * 0.3),
            Cut::Rotary => (s.rings * 0.5, 2.0, 0.0, wander * 2.0),
            _ => (s.rings, s.arch.round(), 0.0, wander),
        };
        let mut terms = vec![(a, wander), (b, wander * 0.25), (c, wander * 0.18), (bow, bowed)];
        if cut == Cut::Rotary {
            // Sheets of veneer side by side, each cut from somewhere else in the log.
            let x3 = g.mul(x, 3.0);
            let sheet = g.rand(x3, sd + 5);
            terms.push((sheet, 9.0));
        }
        if s.knots > 0.0 {
            // A knot bends the rings round it.
            let (f1, _, id) = g.cells(3, sd + 6, None);
            let there = g.gt(id, 0.5);
            let near = g.ss(f1, 0.42, 0.04);
            let bulge = g.mulv(near, there);
            terms.push((bulge, -2.2 * s.knots));
        }
        let shift = g.sum(0.0, &terms);
        g.waves(true, across, up, Some(shift))
    };
    let late = g.ss(ring, s.late_from, 1.0);
    let tight = g.ss(ring, 0.86, 0.98);
    let late = g.sum(0.0, &[(late, 0.6), (tight, 0.4)]);
    let early_only = g.ss(ring, 0.2, 0.5);
    let early_only = g.inv(early_only);

    // Pores, fine fibre and the colour of each line of grain.
    let pore = if cut == Cut::End {
        let n = g.noise(48, 1, sd + 7);
        g.ss(n, s.cover, s.cover + 0.1)
    } else {
        let st = g.one(Node::Streaks { scale: s.pore_along as u32, stretch: s.pore_across, angle: 90.0, seed: sd + 8 }, &[]);
        g.ss(st, s.cover, s.cover + 0.1)
    };
    let pore = if s.ring_porous { g.mulv(pore, early_only) } else { pore };
    let fibre = g.one(Node::Streaks { scale: 6, stretch: 30.0, angle: 90.0, seed: sd + 9 }, &[]);
    let line = g.lines(70, 0.12, sd + 10, SWAP, None);

    let early = g.ramp(line, s.early[0], s.early[1]);
    let late_col = g.col(s.late);
    let k = g.mul(late, s.contrast);
    let mut c = g.mixc(early, late_col, k);

    // Figure: ribbons of colour along the grain.
    let mut fig = None;
    if s.figure > 0.0 {
        let wob = g.noise(4, 3, sd + 11);
        let swirl = g.mul(wob, s.swirl * 0.1);
        let wobble = 0.05 + s.swirl * 0.5;
        let f = g.lines(s.figure_cells, wobble, sd + 12, SWAP, Some(swirl));
        let f = g.ss(f, 0.25, 0.75);
        let fc = g.col(s.figure_col);
        let k = g.mul(f, s.figure);
        c = g.mixc(c, fc, k);
        fig = Some(f);
    }

    // Knots: dark, ringed cores with a darker halo.
    let mut knot = None;
    if s.knots > 0.0 {
        let (f1, _, id) = g.cells(3, sd + 6, None);
        let there = g.gt(id, 0.5);
        let core = g.ss(f1, 0.15, 0.1);
        let core = g.mulv(core, there);
        let halo = g.ss(f1, 0.36, 0.1);
        let halo = g.mulv(halo, there);
        let r = g.sum(0.0, &[(f1, 34.0)]);
        let r = g.frac(r);
        let rr = g.ss(r, 0.0, 0.5);
        let dark = g.col([0.56, 0.31, 0.12]);
        let kk = g.mul(halo, 0.5);
        c = g.mixc(c, dark, kk);
        let deep = g.col([0.42, 0.21, 0.07]);
        let mixed = g.mixc(dark, deep, rr);
        c = g.mixc(c, mixed, core);
        knot = Some(core);
    }

    let f = g.sum(0.875, &[(fibre, 0.25), (pore, -s.dark)]);
    c = g.tint(c, f);

    let mut hterms = vec![(late, -0.012), (pore, -s.depth), (fibre, 0.012)];
    let mut rterms = vec![(late, 0.1), (pore, 0.15), (fibre, -0.06)];
    if let Some(fg) = fig {
        rterms.push((fg, -0.1));
    }
    if let Some(core) = knot {
        hterms.push((core, 0.012));
        rterms.push((core, 0.1));
    }
    let mut base_h = 0.495;
    if cut == Cut::End {
        // Cut across the fibres: rough, torn, the pores open.
        let tear = g.noise(60, 3, sd + 13);
        hterms.push((tear, 0.04));
        rterms.push((tear, 0.2));
        base_h = 0.47;
        // Drying cracks.
        let (_, gap, _) = g.cells(3, sd + 20, None);
        let net = g.ss(gap, 0.03, 0.0);
        let nz = g.noise(3, 2, sd + 21);
        let there = g.ss(nz, 0.5, 0.62);
        let crack = g.mulv(net, there);
        let f = g.one_minus(crack, 0.7);
        c = g.tint(c, f);
        hterms.push((crack, -0.08));
    }
    let mut r = g.sum(s.rough + if cut == Cut::End { 0.2 } else { 0.0 }, &rterms);
    let mut h = g.sum(base_h, &hterms);

    // Quarter-sawn: the rays show as short bright flecks across the rings.
    if cut == Cut::Quarter {
        let ray_a = g.one(Node::Streaks { scale: 9, stretch: 7.0, angle: 0.0, seed: sd + 14 }, &[]);
        let ray_b = g.one(Node::Streaks { scale: 12, stretch: 5.0, angle: 0.0, seed: sd + 15 }, &[]);
        let a = g.ss(ray_a, 0.66, 0.76);
        let b = g.ss(ray_b, 0.68, 0.78);
        let rays = g.max_v(a, b);
        let bright = g.col([0.86, 0.72, 0.5]);
        let k = g.mul(rays, 0.5);
        c = g.mixc(c, bright, k);
        h = g.sum(0.0, &[(h, 1.0), (rays, 0.012)]);
        r = g.sum(0.0, &[(r, 1.0), (rays, -0.2)]);
    }

    // Rotary-cut veneer: the joins between sheets, and a repair patch or two.
    if cut == Cut::Rotary {
        let x = g.waves(true, 1.0, 0.0, None);
        let x3 = g.mul(x, 3.0);
        let fr = g.frac(x3);
        let lo = g.ss(fr, 0.025, 0.0);
        let hi = g.ss(fr, 0.975, 1.0);
        let seam = g.max_v(lo, hi);
        let sheet = g.rand(x3, sd + 5);
        let seam_dark = g.one_minus(seam, 0.45);
        let tone = g.sum(0.9, &[(sheet, 0.2)]);
        let f = g.mulv(seam_dark, tone);
        c = g.tint(c, f);
        // Repair patches: long boat shapes with a dark edge.
        let blob = g.one(Node::Streaks { scale: 2, stretch: 3.0, angle: 90.0, seed: sd + 16 }, &[]);
        let body = g.ss(blob, 0.66, 0.67);
        let rim = g.diff_k(blob, 0.665);
        let rim = g.ss(rim, 0.012, 0.0);
        let pale = g.col([0.72, 0.56, 0.38]);
        let k = g.mul(body, 0.6);
        c = g.mixc(c, pale, k);
        let edge = g.col([0.25, 0.14, 0.08]);
        let k = g.mul(rim, 0.8);
        c = g.mixc(c, edge, k);
        h = g.sum(0.0, &[(h, 1.0), (seam, -0.03), (rim, -0.02)]);
    }
    let m = g.k(0.0);
    Parts { tex: Tex { c, h, r, m }, late, pore }
}

/// How a finish changes a board's surface.
fn finished(g: &mut G, t: Tex, finish: Finish) -> Tex {
    match finish {
        Finish::Raw => t,
        Finish::Oiled => {
            // Darker and richer where the oil soaks in, the pores half filled, a soft sheen.
            let c = times(g, t.c, [0.82, 0.72, 0.6]);
            let r = g.sum(0.17, &[(t.r, 0.55)]);
            let h = g.sum(0.15, &[(t.h, 0.7)]);
            Tex { c, h, r, m: t.m }
        }
        Finish::Varnished => {
            // A deep amber glaze under a hard gloss that fills the pores and flattens the grain.
            let c = times(g, t.c, [0.98, 0.74, 0.42]);
            let r = g.sum(0.04, &[(t.r, 0.2)]);
            let h = g.sum(0.325, &[(t.h, 0.35)]);
            Tex { c, h, r, m: t.m }
        }
    }
}

/// How wood weathers: sun pales it and greys it, dirt settles in the grain, wear shows pale
/// wood under. Finishes change how fast (and a varnish yellows and scuffs white).
fn wood_ages(finish: Finish) -> Weathering {
    match finish {
        Finish::Raw => Weathering { tone: [0.85, 0.85, 0.88], dull: 0.15, fade: 0.55, film: Some(look([0.3, 0.29, 0.25], 0.85, 0.0)), reach: 0.35, patches: 6, grime: 0.45, scuff: Some(look([0.74, 0.58, 0.4], 0.6, 0.0)), ..AGES },
        Finish::Oiled => Weathering { tone: [0.9, 0.88, 0.85], dull: 0.3, fade: 0.3, film: Some(look([0.27, 0.24, 0.2], 0.8, 0.0)), reach: 0.3, patches: 6, grime: 0.5, scuff: Some(look([0.6, 0.45, 0.3], 0.55, 0.0)), ..AGES },
        Finish::Varnished => Weathering { tone: [0.95, 0.88, 0.75], dull: 0.35, fade: 0.1, film: Some(look([0.3, 0.19, 0.08], 0.45, 0.0)), reach: 0.4, patches: 5, grime: 0.4, scuff: Some(look([0.8, 0.68, 0.5], 0.5, 0.0)), polish: 0.2, ..AGES },
    }
}

fn wood(g: &mut G, s: &Species, cut: Cut, finish: Finish) -> Made {
    let parts = board(g, s, cut);
    let tex = finished(g, parts.tex, finish);
    let mut ages = wood_ages(finish);
    if cut == Cut::End {
        ages.grime = 0.8;
        ages.scuff = None;
    }
    Made { fx: super::Fx::NONE, tex, trans: None, ages }
}

/// Paint over pine: the grain shows through as texture and a little tone, brush marks run with
/// it, and wear takes the paint to bare wood at edges and chips.
fn painted(g: &mut G, paint: [f32; 3], gloss: f32) -> Made {
    let parts = board(g, &Species { knots: 0.0, ..PINE }, Cut::Flat);
    let sd = 2300;
    let brush = g.one(Node::Streaks { scale: 5, stretch: 40.0, angle: 90.0, seed: sd }, &[]);
    let blot = g.noise(4, 3, sd + 1);
    let pale = paint.map(|v| (v * 1.07).min(1.0));
    let base = g.ramp(blot, paint, pale);
    let shade = g.sum(0.95, &[(parts.late, -0.12), (parts.pore, -0.1), (brush, 0.12)]);
    let c = g.tint(base, shade);
    // Paint fills the pores but the board's grain still raises and lowers it.
    let grain = g.sum(0.0, &[(parts.tex.h, 0.9), (brush, 0.02)]);
    let h = g.sum(0.05, &[(grain, 1.0)]);
    let r = g.sum(gloss, &[(parts.pore, 0.12), (brush, -0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.93, 0.93, 0.9], dull: 0.25, fade: 0.5, film: Some(look([0.3, 0.32, 0.22], 0.9, 0.0)), reach: 0.35, patches: 6, grime: 0.5, under: Some(look([0.6, 0.45, 0.28], 0.75, 0.0)), chips: 16, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Medium-density fibreboard: pressed fibre with no grain at all, even and a little dusty.
fn mdf(g: &mut G) -> Made {
    let fine = g.noise(220, 2, 2400);
    let mid = g.noise(70, 3, 2401);
    let blot = g.noise(4, 3, 2402);
    let flecks = g.ss(mid, 0.7, 0.85);
    let base = g.ramp(blot, [0.52, 0.38, 0.25], [0.58, 0.43, 0.29]);
    let f = g.sum(0.9, &[(fine, 0.16), (flecks, -0.06)]);
    let c = g.tint(base, f);
    let h = g.sum(0.495, &[(fine, 0.008), (flecks, -0.005)]);
    let r = g.sum(0.8, &[(fine, 0.08), (flecks, 0.04)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.9, 0.9], dull: 0.1, fade: 0.3, film: Some(look([0.3, 0.26, 0.2], 0.9, 0.0)), reach: 0.3, patches: 6, grime: 0.5, scuff: Some(look([0.72, 0.58, 0.4], 0.85, 0.0)), polish: 0.1, flatten: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["wood", "timber"];
    const F: &[&str] = &["wood", "finished"];
    const P: &[&str] = &["wood", "painted"];
    vec![
        Entry { slug: "wood-oak", name: "Oak", group: "Wood", tags: T, build: |g| wood(g, &OAK, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-pine", name: "Pine", group: "Wood", tags: T, build: |g| wood(g, &PINE, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-walnut", name: "Walnut", group: "Wood", tags: T, build: |g| wood(g, &WALNUT, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-maple", name: "Maple", group: "Wood", tags: T, build: |g| wood(g, &MAPLE, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-ash", name: "Ash", group: "Wood", tags: T, build: |g| wood(g, &ASH, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-cherry", name: "Cherry", group: "Wood", tags: T, build: |g| wood(g, &CHERRY, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-birch", name: "Birch", group: "Wood", tags: T, build: |g| wood(g, &BIRCH, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-mahogany", name: "Mahogany", group: "Wood", tags: T, build: |g| wood(g, &MAHOGANY, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-ebony", name: "Ebony", group: "Wood", tags: T, build: |g| wood(g, &EBONY, Cut::Flat, Finish::Raw) },
        Entry { slug: "wood-oak-quarter-sawn", name: "Quarter-sawn oak", group: "Wood", tags: T, build: |g| wood(g, &OAK, Cut::Quarter, Finish::Raw) },
        Entry { slug: "wood-end-grain", name: "End grain", group: "Wood", tags: T, build: |g| wood(g, &OAK, Cut::End, Finish::Raw) },
        Entry { slug: "wood-plywood", name: "Plywood", group: "Wood", tags: T, build: |g| wood(g, &BIRCH, Cut::Rotary, Finish::Raw) },
        Entry { slug: "wood-mdf", name: "MDF", group: "Wood", tags: T, build: mdf },
        Entry { slug: "wood-oak-oiled", name: "Oak, oiled", group: "Wood", tags: F, build: |g| wood(g, &OAK, Cut::Flat, Finish::Oiled) },
        Entry { slug: "wood-pine-oiled", name: "Pine, oiled", group: "Wood", tags: F, build: |g| wood(g, &PINE, Cut::Flat, Finish::Oiled) },
        Entry { slug: "wood-walnut-oiled", name: "Walnut, oiled", group: "Wood", tags: F, build: |g| wood(g, &WALNUT, Cut::Flat, Finish::Oiled) },
        Entry { slug: "wood-oak-varnished", name: "Oak, varnished", group: "Wood", tags: F, build: |g| wood(g, &OAK, Cut::Flat, Finish::Varnished) },
        Entry { slug: "wood-pine-varnished", name: "Pine, varnished", group: "Wood", tags: F, build: |g| wood(g, &PINE, Cut::Flat, Finish::Varnished) },
        Entry { slug: "wood-walnut-varnished", name: "Walnut, varnished", group: "Wood", tags: F, build: |g| wood(g, &WALNUT, Cut::Flat, Finish::Varnished) },
        Entry { slug: "wood-painted-white", name: "White painted wood", group: "Wood", tags: P, build: |g| painted(g, [0.88, 0.87, 0.82], 0.4) },
        Entry { slug: "wood-painted-green", name: "Green painted wood", group: "Wood", tags: P, build: |g| painted(g, [0.2, 0.38, 0.27], 0.35) },
        Entry { slug: "wood-painted-red", name: "Red painted wood", group: "Wood", tags: P, build: |g| painted(g, [0.5, 0.15, 0.11], 0.6) },
    ]
}
