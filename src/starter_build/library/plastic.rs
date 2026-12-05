//! Plastics and rubbers: shiny, matte, clear, translucent and opaque plastic, and rubber in
//! black, natural, silicone and foam. What tells them apart is gloss, how much light gets
//! through, and the grain the mould left.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

/// Fine scratches over a surface, as 0 or a little more.
fn scratches(g: &mut G, count: u32, length: f32, seed: u32) -> V {
    g.one(Node::Scratches { count, length, seed }, &[])
}

/// A moulded part's soft flow marks: broad, faint bands in the surface, 0..1.
fn flow(g: &mut G, seed: u32) -> V {
    let n = g.noise(3, 3, seed);
    let l = g.lines(5, 0.4, seed + 1, [1.0, 1.0, 0.0, 1.0], None);
    g.sum(0.0, &[(n, 0.5), (l, 0.5)])
}

fn shiny(g: &mut G) -> Made {
    // Hard glossy plastic: smooth as glass, a faint flow mark, and fine hairline scratches that
    // catch the light.
    let fl = flow(g, 801);
    let sc = scratches(g, 90, 0.2, 803);
    let tone = g.sum(0.92, &[(fl, 0.12)]);
    let blue = g.scol(tone, [0.1, 0.3, 0.78]);
    let white = g.col([0.85, 0.9, 1.0]);
    let k = g.mul(sc, 0.3);
    let c = g.mixc(blue, white, k);
    let h = g.sum(0.5, &[(fl, 0.006), (sc, -0.004)]);
    let r = g.sum(0.07, &[(sc, 0.2), (fl, 0.03)]);
    let m = g.k(0.0);
    let ages = Weathering { fade: 0.45, dull: 0.35, grime: 0.35, scuff: Some(look([0.7, 0.75, 0.85], 0.4, 0.0)), polish: 0.1, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn matte(g: &mut G) -> Made {
    // Textured plastic with a dull, even finish: a fine stipple from the mould and soft patches
    // where it has been handled.
    let stipple = g.noise(240, 1, 811);
    let n = g.noise(6, 4, 812);
    let hand = g.ss(n, 0.55, 0.8);
    let tone = g.sum(0.9, &[(stipple, 0.1), (hand, 0.06)]);
    let c = g.scol(tone, [0.42, 0.48, 0.47]);
    let h = g.sum(0.5 - 0.002, &[(stipple, 0.006)]);
    let r = g.sum(0.68, &[(stipple, 0.1), (hand, -0.18)]);
    let m = g.k(0.0);
    let ages = Weathering { fade: 0.4, dull: 0.1, grime: 0.5, scuff: Some(look([0.6, 0.64, 0.63], 0.5, 0.0)), polish: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn clear(g: &mut G) -> Made {
    // Acrylic-clear: nearly all the light through it, scuffed with fine scratches, and a little
    // sink and flow in the moulding.
    let fl = flow(g, 821);
    let sc = scratches(g, 160, 0.25, 823);
    let sc2 = scratches(g, 40, 0.5, 824);
    let scr = g.sum(0.0, &[(sc, 0.7), (sc2, 1.0)]);
    let tone = g.sum(0.0, &[(fl, 0.2)]);
    let c = g.ramp(tone, [0.8, 0.88, 0.92], [0.9, 0.95, 0.97]);
    let h = g.sum(0.5, &[(fl, 0.008), (scr, -0.008)]);
    let r = g.sum(0.04, &[(scr, 0.4)]);
    let m = g.k(0.0);
    let t = g.sum(0.93, &[(scr, -0.4), (fl, -0.04)]);
    let ages = Weathering { fade: 0.3, dull: 0.4, grime: 0.4, film: Some(look([0.8, 0.78, 0.6], 0.5, 0.0)), reach: 0.4, scuff: Some(look([0.85, 0.88, 0.9], 0.45, 0.0)), polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

fn translucent(g: &mut G) -> Made {
    // Milky plastic with the light glowing through it: cloudy where it's thicker, a satin face.
    let cloud = g.noise(3, 4, 831);
    let fine = g.noise(120, 2, 832);
    let c = g.ramp(cloud, [0.55, 0.74, 0.84], [0.88, 0.94, 0.96]);
    let h = g.sum(0.5, &[(fine, 0.006), (cloud, 0.01)]);
    let r = g.sum(0.28, &[(fine, 0.1)]);
    let m = g.k(0.0);
    let t = g.sum(0.75, &[(cloud, -0.4), (fine, -0.05)]);
    let ages = Weathering { fade: 0.4, dull: 0.2, grime: 0.4, film: Some(look([0.78, 0.74, 0.55], 0.5, 0.0)), reach: 0.4, polish: 0.1, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

fn opaque(g: &mut G) -> Made {
    // Appliance plastic: an off-white ABS, satin, a fine skin, and a faint mould seam.
    let skin = g.noise(180, 1, 841);
    let n = g.noise(5, 4, 842);
    let seam = g.lines(2, 0.03, 843, [1.0, 0.0, 0.0, 1.0], None);
    let seam = {
        let d = g.diff_k(seam, 0.5);
        g.ss(d, 0.02, 0.0)
    };
    let tone = g.sum(0.9, &[(skin, 0.06), (n, 0.08), (seam, -0.04)]);
    let c = g.scol(tone, [0.92, 0.9, 0.82]);
    let h = g.sum(0.5, &[(skin, 0.004), (seam, -0.006)]);
    let r = g.sum(0.38, &[(skin, 0.1), (n, 0.08)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [1.0, 0.96, 0.82], fade: 0.2, dull: 0.2, grime: 0.55, film: Some(look([0.62, 0.52, 0.28], 0.6, 0.0)), reach: 0.55, patches: 5, scuff: Some(look([0.75, 0.74, 0.7], 0.5, 0.0)), polish: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn black_rubber(g: &mut G) -> Made {
    // Moulded black rubber: dull and a little dusty, a fine stipple, a seam of flash where the
    // mould closed, and small worn spots.
    let stipple = g.noise(200, 1, 851);
    let n = g.noise(5, 4, 852);
    let n2 = g.noise(14, 3, 853);
    let dust = g.ss(n2, 0.55, 0.8);
    let flash = g.lines(1, 0.02, 854, [0.0, 1.0, 1.0, 0.0], None);
    let flash = {
        let d = g.diff_k(flash, 0.5);
        g.ss(d, 0.02, 0.0)
    };
    let tone = g.sum(0.07, &[(stipple, 0.02), (dust, 0.07), (n, 0.02)]);
    let c = g.scol(tone, [1.0, 1.0, 1.04]);
    let h = g.sum(0.5, &[(stipple, 0.01), (flash, 0.012)]);
    let r = g.sum(0.7, &[(dust, 0.15), (stipple, 0.1), (n, -0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.95, 0.95], dull: 0.15, fade: 0.55, film: Some(look([0.36, 0.36, 0.35], 0.92, 0.0)), reach: 0.5, patches: 6, grime: 0.3, scuff: Some(look([0.3, 0.3, 0.3], 0.55, 0.0)), polish: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn natural_rubber(g: &mut G) -> Made {
    // Gum rubber: warm tan, slightly sticky-looking, with swirls of denser and paler rubber
    // and a fine skin.
    let skin = g.noise(150, 1, 861);
    let swirl = g.noise(4, 5, 862);
    let vein = g.lines(8, 0.5, 863, [1.0, 1.0, 1.0, 2.0], None);
    let cloud = g.sum(0.0, &[(swirl, 0.7), (vein, 0.3)]);
    let c = g.ramp(cloud, [0.42, 0.26, 0.12], [0.66, 0.45, 0.24]);
    let f = g.sum(0.95, &[(skin, 0.07)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(skin, 0.008), (swirl, 0.02)]);
    let r = g.sum(0.45, &[(skin, 0.12), (cloud, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.85, 0.75], dull: 0.3, fade: 0.1, film: Some(look([0.3, 0.2, 0.1], 0.85, 0.0)), reach: 0.7, patches: 4, grime: 0.4, scuff: Some(look([0.5, 0.36, 0.2], 0.6, 0.0)), polish: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn silicone(g: &mut G) -> Made {
    // Soft silicone: a satin, slightly tacky skin in a colour that glows a little where it's
    // thin, with a faint powdery bloom.
    let skin = g.noise(200, 1, 871);
    let cloud = g.noise(4, 4, 872);
    let patch = g.noise(9, 3, 873);
    let bloom = g.ss(patch, 0.6, 0.85);
    let c = g.ramp(cloud, [0.12, 0.5, 0.5], [0.3, 0.72, 0.68]);
    let pale = g.col([0.78, 0.85, 0.84]);
    let k = g.mul(bloom, 0.25);
    let c = g.mixc(c, pale, k);
    let h = g.sum(0.5, &[(skin, 0.004), (cloud, 0.012)]);
    let r = g.sum(0.3, &[(skin, 0.1), (bloom, 0.18)]);
    let m = g.k(0.0);
    let t = g.sum(0.36, &[(cloud, -0.2), (bloom, -0.1)]);
    let ages = Weathering { dull: 0.25, fade: 0.2, grime: 0.45, film: Some(look([0.7, 0.72, 0.68], 0.7, 0.0)), reach: 0.5, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

fn foam_rubber(g: &mut G) -> Made {
    // Closed-cell foam rubber: a skin pitted with round pores of two sizes, each with a dark
    // floor and a soft raised lip.
    let (near, _, id) = g.cells(24, 881, None);
    let (near2, _, id2) = g.cells(60, 882, None);
    let big = g.gt(id, 0.15);
    let hole = g.ss(near, 0.75, 0.4);
    let pore = g.mulv(hole, big);
    let small = g.gt(id2, 0.4);
    let hole2 = g.ss(near2, 0.75, 0.4);
    let pore2 = g.mulv(hole2, small);
    let dent = g.max_v(pore, pore2);
    let outer = g.ss(near, 0.95, 0.6);
    let lip = g.sum(0.0, &[(outer, 1.0), (hole, -1.0)]);
    let n = g.noise(6, 4, 883);
    let tone = g.sum(0.5, &[(n, 0.3)]);
    let c = g.ramp(tone, [0.2, 0.2, 0.22], [0.36, 0.36, 0.38]);
    let f = g.one_minus(dent, 0.7);
    let c = g.tint(c, f);
    let skin = g.noise(160, 1, 884);
    let h = g.sum(0.5, &[(dent, -0.1), (lip, 0.03), (skin, 0.008), (n, 0.02)]);
    let r = g.sum(0.82, &[(dent, 0.1), (skin, 0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.95, 0.95], dull: 0.1, fade: 0.5, film: Some(look([0.4, 0.38, 0.34], 0.95, 0.0)), reach: 0.5, patches: 6, grime: 0.6, polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const P: &[&str] = &["plastic"];
    const R: &[&str] = &["plastic", "rubber"];
    vec![
        Entry { slug: "plastic-shiny", name: "Shiny plastic", group: "Plastic", tags: P, build: shiny },
        Entry { slug: "plastic-matte", name: "Matte plastic", group: "Plastic", tags: P, build: matte },
        Entry { slug: "plastic-clear", name: "Clear plastic", group: "Plastic", tags: &["plastic", "see-through"], build: clear },
        Entry { slug: "plastic-translucent", name: "Translucent plastic", group: "Plastic", tags: &["plastic", "see-through"], build: translucent },
        Entry { slug: "plastic-opaque", name: "Opaque plastic", group: "Plastic", tags: P, build: opaque },
        Entry { slug: "rubber-black", name: "Black rubber", group: "Plastic", tags: R, build: black_rubber },
        Entry { slug: "rubber-natural", name: "Natural rubber", group: "Plastic", tags: R, build: natural_rubber },
        Entry { slug: "rubber-silicone", name: "Silicone", group: "Plastic", tags: R, build: silicone },
        Entry { slug: "rubber-foam", name: "Foam rubber", group: "Plastic", tags: R, build: foam_rubber },
    ]
}
