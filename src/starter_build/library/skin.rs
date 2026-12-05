//! Skin, from very light to very dark. One recipe, run with a colour for the lit surface and a
//! warmer, deeper undertone that shows in the pores, creases and shadows, and subsurface so
//! light gets in and comes back warm (a little less in the creases). The view tints what comes
//! back by the skin's own colour, so each tone glows its own way.
//! The finish pass never lets a surface go below about 0.12 in any colour channel, so the darkest
//! tones keep their warmth by sitting just above that floor in red.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::materials::{AGES, Weathering, look};

const I: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// A dark line: 1 along the middle of a stripe, going to 0 `width` either side.
fn stripe(g: &mut G, lines: V, width: f32) -> V {
    let d = g.diff_k(lines, 0.5);
    g.ss(d, width, 0.0)
}

/// How one skin tone differs from the next.
pub(super) struct Tone {
    /// The lit surface, and what the hollows go to: deeper, redder, more saturated.
    pub lit: [f32; 3],
    pub under: [f32; 3],
    /// The flush of cheeks and knuckles.
    pub flush: [f32; 3],
    /// How much freckling and how much vein shows through (0..1).
    pub freckles: f32,
    pub veins: f32,
    /// How rough the surface is.
    pub rough: f32,
}

pub(super) fn skin(g: &mut G, t: Tone) -> Made {
    // Pores: small pits scattered evenly, one to a cell, not in lumps like plain noise.
    let (near, _, id) = g.cells(72, 321, None);
    let pit = g.ss(near, 0.16, 0.05);
    let sized = g.sum(0.55, &[(id, 0.45)]);
    let pores = g.mulv(pit, sized);
    // The fine diamond crosshatch of creases, two sets of shallow lines crossing, broken up so
    // they come and go the way they do.
    let l1 = g.lines(54, 0.05, 322, [1.0, 0.0, 0.6, 1.0], None);
    let l2 = g.lines(54, 0.05, 323, [1.0, 0.0, -0.6, 1.0], None);
    let a = stripe(g, l1, 0.06);
    let b = stripe(g, l2, 0.06);
    let both = g.max_v(a, b);
    let come = g.noise(7, 2, 324);
    let gate = g.ss(come, 0.3, 0.7);
    let hatch = g.mulv(both, gate);
    // A few deeper folds across joints.
    let fold = g.lines(8, 0.25, 325, I, None);
    let fold = stripe(g, fold, 0.012);
    let n4 = g.noise(4, 2, 326);
    let fold = g.mulv(fold, n4);
    let relief = g.sum(0.0, &[(pores, 0.7), (hatch, 0.16), (fold, 0.08)]);
    let hollow = g.min_k(relief, 1.0);
    // Colour: blotchy, with the undertone coming up in the hollows.
    let blotch = g.noise(5, 4, 327);
    let n3 = g.noise(3, 3, 328);
    let rosy = g.ss(n3, 0.45, 0.8);
    let n64 = g.noise(64, 2, 329);
    let spots = g.ss(n64, 0.86, 0.92);
    let n2 = g.noise(2, 2, 330);
    let sun = g.ss(n2, 0.35, 0.75);
    let freckle = g.mulv(spots, sun);
    let v = g.lines(3, 0.3, 331, I, None);
    let vein = stripe(g, v, 0.04);
    let n5 = g.noise(5, 2, 332);
    let vein = g.mulv(vein, n5);
    let uneven = g.sum(0.78, &[(blotch, 0.3), (hollow, -0.75)]);
    let surface = g.ramp(uneven, t.under, t.lit);
    let flush = g.col(t.flush);
    let k = g.mul(rosy, 0.35);
    let c = g.mixc(surface, flush, k);
    let dots = g.col(t.under.map(|v| v * 0.75));
    let k = g.mul(freckle, t.freckles);
    let c = g.mixc(c, dots, k);
    let blue = g.col([t.lit[0] * 0.78, t.lit[1] * 0.86, t.lit[2] * 0.9]);
    let k = g.mul(vein, 0.5 * t.veins);
    let c = g.mixc(c, blue, k);
    let n24 = g.noise(24, 3, 333);
    let h = g.sum(0.5 - 0.006, &[(pores, -0.022), (hatch, -0.012), (fold, -0.02), (n24, 0.014)]);
    // Oil shine on the rises between pores, matt in the pits and creases.
    let r = g.sum(t.rough, &[(pores, 0.14), (hatch, 0.08), (fold, 0.08), (n24, -0.06)]);
    let m = g.k(0.0);
    let ages = Weathering {
        tone: [0.95, 0.9, 0.85],
        dull: 0.15,
        film: Some(look(t.under.map(|v| v * 0.8), 0.6, 0.0)),
        reach: 0.25,
        patches: 30,
        grime: 0.25,
        scuff: Some(look([t.under[0] * 1.05, t.under[1] * 0.8, t.under[2] * 0.8], 0.4, 0.0)),
        polish: 0.0,
        ..AGES
    };
    Made { fx: super::Fx { subsurface: Some(g.sum(0.6, &[(fold, -0.15)])), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["skin", "organic"];
    vec![
        Entry { slug: "skin-very-light", name: "Skin, very light", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.93, 0.78, 0.71], under: [0.8, 0.42, 0.4], flush: [0.9, 0.58, 0.55], freckles: 0.5, veins: 0.9, rough: 0.5 }) },
        Entry { slug: "skin-light", name: "Skin, light", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.86, 0.67, 0.57], under: [0.74, 0.37, 0.32], flush: [0.84, 0.48, 0.43], freckles: 0.4, veins: 0.7, rough: 0.5 }) },
        Entry { slug: "skin-light-medium", name: "Skin, light medium", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.77, 0.57, 0.42], under: [0.64, 0.31, 0.22], flush: [0.76, 0.42, 0.33], freckles: 0.3, veins: 0.45, rough: 0.5 }) },
        Entry { slug: "skin-medium", name: "Skin, medium", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.65, 0.46, 0.31], under: [0.52, 0.25, 0.16], flush: [0.62, 0.34, 0.24], freckles: 0.25, veins: 0.25, rough: 0.5 }) },
        Entry { slug: "skin-tan", name: "Skin, tan", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.52, 0.35, 0.23], under: [0.42, 0.19, 0.12], flush: [0.5, 0.26, 0.18], freckles: 0.2, veins: 0.1, rough: 0.5 }) },
        Entry { slug: "skin-brown", name: "Skin, brown", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.41, 0.26, 0.17], under: [0.33, 0.14, 0.115], flush: [0.41, 0.2, 0.13], freckles: 0.15, veins: 0.0, rough: 0.48 }) },
        Entry { slug: "skin-dark", name: "Skin, dark", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.33, 0.19, 0.13], under: [0.26, 0.12, 0.12], flush: [0.36, 0.17, 0.12], freckles: 0.1, veins: 0.0, rough: 0.46 }) },
        Entry { slug: "skin-very-dark", name: "Skin, very dark", group: "Skin", tags: T, build: |g| skin(g, Tone { lit: [0.27, 0.155, 0.125], under: [0.22, 0.12, 0.12], flush: [0.3, 0.14, 0.12], freckles: 0.05, veins: 0.0, rough: 0.44 }) },
    ]
}
