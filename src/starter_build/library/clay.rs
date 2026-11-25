//! Clay and pottery: modelling clay with fingerprints and tool marks, fired pots (earthenware,
//! terracotta, stoneware, porcelain) with the faint rings a potter's wheel leaves, and the glazed
//! versions, glossy, the glaze pooling darker in the dips and crazed.

use super::super::dsl::{G, Tex};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

/// The fired clay under any glaze.
#[derive(Clone, Copy)]
struct Body {
    /// Colour between these two across the pot.
    lo: [f32; 3],
    hi: [f32; 3],
    /// How many dark specks of iron and grog, 0..1.
    speckle: f32,
    speck: [f32; 3],
    /// How strongly the wheel's rings show, 0..1.
    wheel: f32,
    rough: f32,
    seed: u32,
}

/// A glaze over a body.
#[derive(Clone, Copy)]
struct Glaze {
    /// Colour in thin spots and where it pools thick.
    thin: [f32; 3],
    thick: [f32; 3],
    /// A web of fine cracks, 0..1.
    craze: f32,
    /// How much of the body's specks show through.
    show: f32,
    rough: f32,
}

const EARTHENWARE: Body = Body { lo: [0.8, 0.6, 0.42], hi: [0.72, 0.5, 0.33], speckle: 0.25, speck: [0.36, 0.22, 0.14], wheel: 0.4, rough: 0.82, seed: 4100 };
const TERRACOTTA: Body = Body { lo: [0.78, 0.4, 0.24], hi: [0.66, 0.31, 0.17], speckle: 0.3, speck: [0.4, 0.17, 0.1], wheel: 0.5, rough: 0.88, seed: 4200 };
const STONEWARE: Body = Body { lo: [0.66, 0.6, 0.52], hi: [0.58, 0.52, 0.45], speckle: 1.0, speck: [0.2, 0.13, 0.09], wheel: 0.35, rough: 0.6, seed: 4300 };
const PORCELAIN: Body = Body { lo: [0.93, 0.92, 0.89], hi: [0.88, 0.88, 0.86], speckle: 0.0, speck: [0.5, 0.45, 0.4], wheel: 0.1, rough: 0.6, seed: 4400 };

const GLAZE_EARTHENWARE: Glaze = Glaze { thin: [0.32, 0.5, 0.3], thick: [0.08, 0.26, 0.2], craze: 0.7, show: 0.3, rough: 0.07 };
const GLAZE_STONEWARE: Glaze = Glaze { thin: [0.62, 0.72, 0.62], thick: [0.28, 0.46, 0.4], craze: 0.0, show: 1.0, rough: 0.12 };
const GLAZE_PORCELAIN: Glaze = Glaze { thin: [0.95, 0.96, 0.97], thick: [0.8, 0.86, 0.9], craze: 0.35, show: 0.0, rough: 0.05 };

/// A thrown pot, bare or glazed.
fn pot(g: &mut G, b: &Body, glaze: Option<&Glaze>) -> Made {
    let sd = b.seed;
    // The wheel: faint rings round the pot, wandering a little.
    let sway = g.noise(3, 2, sd + 1);
    let shift = g.mul(sway, 0.6);
    let ring = g.waves(false, 0.0, 28.0, Some(shift));
    let blot = g.noise(4, 3, sd + 2);
    let fine = g.noise(200, 2, sd + 3);
    let grit = g.noise(110, 1, sd + 4);
    let big = g.noise(56, 1, sd + 5);
    let small = g.ss(grit, 0.84, 0.9);
    let large = g.ss(big, 0.9, 0.94);
    let specks = g.max_v(small, large);
    let specks = g.mul(specks, b.speckle);

    let clay = g.ramp(blot, b.lo, b.hi);
    let wheel_f = g.sum(1.0 - b.wheel * 0.05, &[(ring, b.wheel * 0.1), (fine, 0.1)]);

    let Some(gl) = glaze else {
        let sc = g.col(b.speck);
        let c = g.mixc(clay, sc, specks);
        let c = g.tint(c, wheel_f);
        let h = g.sum(0.5 - 0.004, &[(ring, 0.012 * b.wheel), (fine, 0.012), (specks, 0.006)]);
        let r = g.sum(b.rough - 0.05, &[(fine, 0.1), (specks, 0.08)]);
        let m = g.k(0.0);
        // Fired clay dries and dusts; soil settles in it; wear shows paler clay.
        let ages = Weathering { tone: [0.95, 0.92, 0.88], dull: 0.08, fade: 0.25, film: Some(look([0.8, 0.78, 0.72], 0.9, 0.0)), reach: 0.4, patches: 6, grime: 0.55, scuff: Some(look([b.lo[0] * 0.95, b.lo[1] * 0.95, b.lo[2] * 0.95], b.rough, 0.0)), polish: 0.0, chips: 12, ..AGES };
        return Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages };
    };

    // Glaze: runs thicker, and darker, in the dips between wheel rings and in broad pools.
    let pool = g.noise(5, 4, sd + 6);
    let dip = g.inv(ring);
    let thick = g.sum(0.0, &[(pool, 0.88), (dip, 0.12)]);
    let thick = g.ss(thick, 0.35, 0.85);
    let glass = g.ramp(thick, gl.thin, gl.thick);
    let sc = g.col(b.speck);
    let showing = g.mul(specks, gl.show * 0.8);
    let c = g.mixc(glass, sc, showing);
    let (_, gap, _) = g.cells(22, sd + 7, None);
    let net = g.ss(gap, 0.03, 0.0);
    let craze = g.mul(net, gl.craze);
    let f = g.one_minus(craze, 0.2);
    let c = g.tint(c, f);
    let h = g.sum(0.5 - 0.004, &[(thick, 0.012), (ring, 0.004 * b.wheel), (craze, -0.008), (specks, 0.004)]);
    let r = g.sum(gl.rough, &[(craze, 0.25), (specks, 0.1), (thick, -0.03)]);
    let m = g.k(0.0);
    // Glaze is hard: it dulls little, gathers grime in crazing, and chips at the edges to the
    // clay under it.
    let under = look([b.lo[0] * 0.92, b.lo[1] * 0.92, b.lo[2] * 0.92], 0.9, 0.0);
    let ages = Weathering { tone: [0.97, 0.95, 0.9], dull: 0.08, grime: 0.6, under: Some(under), chips: 14, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Modelling clay: soft and a little damp, a thumb pressed in here and there, fingerprints
/// of fine whorls round them, tool marks and a slight sheen from handling.
/// Porcelain is thin and glassy enough inside to let a little light in and glow with it.
fn porcelain(g: &mut G, glaze: Option<&Glaze>) -> Made {
    let mut made = pot(g, &PORCELAIN, glaze);
    made.fx.subsurface = Some(g.k(0.35));
    made
}

fn modelling(g: &mut G) -> Made {
    let sd = 4000;
    let (f1, _, id) = g.cells(4, sd + 1, None);
    let there = g.gt(id, 0.4);
    // Fingerprints: rings round a point, wandering.
    let wob = g.noise(24, 2, sd + 2);
    let phase = g.sum(0.0, &[(f1, 30.0), (wob, 1.0)]);
    let ridges = g.waves(false, 0.0, 0.0, Some(phase));
    let on = g.ss(f1, 0.42, 0.3);
    let on = g.mulv(on, there);
    let print = g.mulv(ridges, on);
    // Thumb dents: soft round hollows.
    let dent_field = g.ss(f1, 0.32, 0.0);
    let dent = g.mulv(dent_field, there);
    // Tool marks: scratches and smears with the same slant.
    let marks = g.one(Node::Scratches { count: 70, length: 0.22, seed: sd + 3 }, &[]);
    let smear = g.one(Node::Streaks { scale: 5, stretch: 10.0, angle: 20.0, seed: sd + 4 }, &[]);
    let blot = g.noise(4, 3, sd + 5);
    let fine = g.noise(150, 2, sd + 6);
    let base = g.ramp(blot, [0.5, 0.43, 0.35], [0.6, 0.52, 0.42]);
    let f = g.sum(0.94, &[(fine, 0.1), (print, -0.1), (marks, -0.14), (dent, -0.14), (smear, 0.08)]);
    let c = g.tint(base, f);
    let h = g.sum(0.52, &[(print, 0.05), (dent, -0.14), (marks, -0.04), (smear, 0.02), (fine, 0.006)]);
    let r = g.sum(0.58, &[(fine, 0.08), (print, -0.04), (marks, 0.08), (smear, -0.1)]);
    let m = g.k(0.0);
    // It dries and cracks, collects dust and fluff, and is dented by handling.
    let ages = Weathering { tone: [0.9, 0.88, 0.84], dull: 0.3, fade: 0.4, film: Some(look([0.72, 0.68, 0.6], 0.95, 0.0)), reach: 0.5, patches: 7, grime: 0.5, scuff: Some(look([0.7, 0.62, 0.52], 0.8, 0.0)), polish: 0.4, flatten: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const C: &[&str] = &["clay", "ceramic"];
    const G: &[&str] = &["clay", "glazed"];
    vec![
        Entry { slug: "clay-modelling", name: "Modelling clay", group: "Clay and pottery", tags: C, build: modelling },
        Entry { slug: "clay-earthenware", name: "Earthenware", group: "Clay and pottery", tags: C, build: |g| pot(g, &EARTHENWARE, None) },
        Entry { slug: "clay-terracotta", name: "Terracotta", group: "Clay and pottery", tags: C, build: |g| pot(g, &TERRACOTTA, None) },
        Entry { slug: "clay-stoneware", name: "Stoneware", group: "Clay and pottery", tags: C, build: |g| pot(g, &STONEWARE, None) },
        Entry { slug: "clay-porcelain", name: "Porcelain", group: "Clay and pottery", tags: C, build: |g| porcelain(g, None) },
        Entry { slug: "clay-earthenware-glazed", name: "Glazed earthenware", group: "Clay and pottery", tags: G, build: |g| pot(g, &EARTHENWARE, Some(&GLAZE_EARTHENWARE)) },
        Entry { slug: "clay-stoneware-glazed", name: "Glazed stoneware", group: "Clay and pottery", tags: G, build: |g| pot(g, &STONEWARE, Some(&GLAZE_STONEWARE)) },
        Entry { slug: "clay-porcelain-glazed", name: "Glazed porcelain", group: "Clay and pottery", tags: G, build: |g| porcelain(g, Some(&GLAZE_PORCELAIN)) },
    ]
}
