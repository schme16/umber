//! Waxes, enamel, gemstones and pearl: smooth, glossy or glowing things that don't belong with
//! the metals, woods or plastics.

use super::super::dsl::{G, Tex};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

/// A stone cut in facets `n` across: each facet a flat colour somewhere between `dark` and
/// `light`, edges between them catching the light, and sparks where a facet faces you. `pass`
/// of the light goes through it.
fn faceted(g: &mut G, n: i32, seed: u32, dark: [f32; 3], light: [f32; 3], pass: f32) -> Made {
    let (_, gap, id) = g.cells(n, seed, None);
    let (_, gap2, id2) = g.cells(n * 2, seed + 1, None);
    let zone = g.lines(3, 0.5, seed + 2, [1.0, 1.0, 1.0, 2.0], None);
    // Each facet is lit differently; smaller facets crossing the big ones add depth.
    let facet = g.sum(0.0, &[(id, 0.65), (id2, 0.2), (zone, 0.25)]);
    let c = g.ramp(facet, dark, light);
    let edge = g.ss(gap, 0.06, 0.0);
    let edge2 = g.ss(gap2, 0.04, 0.0);
    let pale = g.col(light.map(|v| (v * 0.5 + 0.5).min(1.0)));
    let fine_edge = g.mul(edge2, 0.5);
    let lines = g.max_v(edge, fine_edge);
    let k = g.mul(lines, 0.55);
    let c = g.mixc(c, pale, k);
    let spark = g.gt(id, 0.9);
    let white = g.col([1.0, 1.0, 1.0]);
    let k = g.mul(spark, 0.35);
    let c = g.mixc(c, white, k);
    let h = g.sum(0.5, &[(id, 0.03), (id2, 0.015), (edge, -0.04), (edge2, -0.015)]);
    let r = g.sum(0.015, &[(lines, 0.04)]);
    let m = g.k(0.0);
    let t = g.sum(pass, &[(facet, -0.25), (lines, 0.1), (spark, 0.1)]);
    let ages = Weathering { dull: 0.3, grime: 0.4, film: Some(look([0.7, 0.7, 0.68], 0.6, 0.0)), reach: 0.4, patches: 6, scuff: Some(look([0.8, 0.8, 0.8], 0.4, 0.0)), polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

fn ruby(g: &mut G) -> Made {
    faceted(g, 5, 1101, [0.32, 0.0, 0.04], [0.88, 0.06, 0.16], 0.55)
}

fn sapphire(g: &mut G) -> Made {
    faceted(g, 11, 1111, [0.03, 0.06, 0.4], [0.25, 0.45, 1.0], 0.6)
}

fn emerald(g: &mut G) -> Made {
    // Step cut: rectangular steps, each its own shade, down to the middle, with the soft
    // clouds of inclusions emeralds have.
    let rx = g.waves(true, 2.0, 0.0, None);
    let ry = g.waves(true, 0.0, 2.0, None);
    let (dx, dy) = (g.diff_k(rx, 0.5), g.diff_k(ry, 0.5));
    let d = g.max_v(dx, dy);
    let s = g.mul(d, 9.0);
    let part = g.frac(s);
    let step = g.sum(0.0, &[(s, 1.0), (part, -1.0)]);
    let across = g.sum(0.0, &[(dx, 1.0), (dy, -1.0)]);
    let side = g.gt(across, 0.0);
    let cloud = g.noise(5, 4, 1121);
    let moss = g.noise(60, 2, 1122);
    let shade = g.sum(0.3, &[(step, -0.07), (side, 0.2), (cloud, 0.3), (part, 0.1)]);
    let c = g.ramp(shade, [0.0, 0.2, 0.08], [0.22, 0.85, 0.42]);
    let edge = g.ss(part, 0.1, 0.0);
    let pale = g.col([0.7, 0.95, 0.8]);
    let k = g.mul(edge, 0.5);
    let c = g.mixc(c, pale, k);
    let inc = g.ss(moss, 0.7, 0.9);
    let haze = g.col([0.35, 0.7, 0.5]);
    let thick = g.ss(cloud, 0.5, 0.8);
    let k = g.mulv(inc, thick);
    let k = g.mul(k, 0.5);
    let c = g.mixc(c, haze, k);
    let h = g.sum(0.5, &[(step, -0.012), (part, 0.01), (edge, -0.02)]);
    let r = g.sum(0.02, &[(edge, 0.05), (inc, 0.05)]);
    let m = g.k(0.0);
    let t = g.sum(0.6, &[(shade, -0.2), (inc, -0.2)]);
    let ages = Weathering { dull: 0.3, grime: 0.4, film: Some(look([0.6, 0.65, 0.6], 0.6, 0.0)), reach: 0.4, patches: 6, scuff: Some(look([0.75, 0.8, 0.75], 0.4, 0.0)), polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

fn amethyst(g: &mut G) -> Made {
    // Crystal in zones: bands of deep violet and pale lilac running through big facets.
    let mut made = faceted(g, 4, 1131, [0.28, 0.1, 0.45], [0.78, 0.5, 0.95], 0.5);
    let zone = g.lines(6, 0.2, 1135, [1.0, 1.0, 0.0, 1.0], None);
    let pale = g.ss(zone, 0.6, 0.85);
    let lilac = g.col([0.86, 0.75, 0.95]);
    let k = g.mul(pale, 0.45);
    made.tex.c = g.mixc(made.tex.c, lilac, k);
    made
}

fn pearl(g: &mut G) -> Made {
    // A lustrous cream with pink, green and gold drifting through it, smooth, with the finest
    // growth lines.
    let drift = g.noise(3, 4, 1141);
    let drift2 = g.noise(4, 3, 1142);
    let drift3 = g.noise(3, 3, 1144);
    let rings = g.lines(12, 0.5, 1143, [1.0, 1.0, 1.0, 2.0], None);
    let base = g.ramp(drift, [0.82, 0.77, 0.68], [0.96, 0.92, 0.84]);
    let pink = g.col([0.96, 0.74, 0.8]);
    let green = g.col([0.72, 0.9, 0.82]);
    let gold = g.col([0.95, 0.85, 0.6]);
    let a = g.ss(drift2, 0.5, 0.75);
    let a = g.mul(a, 0.8);
    let c = g.mixc(base, pink, a);
    let b = g.ss(drift3, 0.55, 0.8);
    let b = g.mul(b, 0.7);
    let c = g.mixc(c, green, b);
    let line = g.ss(rings, 0.6, 0.9);
    let line = g.mul(line, 0.3);
    let c = g.mixc(c, gold, line);
    let h = g.sum(0.5, &[(rings, 0.006), (drift, 0.006)]);
    let r = g.sum(0.12, &[(rings, 0.08)]);
    let m = g.k(0.25);
    let ages = Weathering { dull: 0.4, fade: 0.1, grime: 0.5, film: Some(look([0.78, 0.7, 0.55], 0.6, 0.0)), reach: 0.5, patches: 5, polish: 0.0, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.2)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn mother_of_pearl(g: &mut G) -> Made {
    // Shell nacre: layers swirled over each other, each shading from cream through pink to
    // blue and green as the light slides over it.
    let swirl = g.lines(5, 0.9, 1151, [1.0, 1.0, 1.0, 2.0], None);
    let n = g.noise(4, 4, 1152);
    let t = g.sum(0.0, &[(swirl, 0.7), (n, 0.5)]);
    let layers = g.lines(30, 0.6, 1153, [1.0, 1.0, 1.0, 2.0], None);
    let (_, gap, id) = g.cells(26, 1154, None);
    let tab = g.ss(gap, 0.0, 0.08);
    let base = g.col([0.86, 0.84, 0.82]);
    let hues: [(f32, [f32; 3]); 5] = [(0.25, [0.95, 0.78, 0.85]), (0.45, [0.75, 0.9, 0.95]), (0.65, [0.78, 0.95, 0.85]), (0.85, [0.95, 0.9, 0.7]), (1.05, [0.88, 0.78, 0.95])];
    let mut c = base;
    for (at, colour) in hues {
        let d = g.diff_k(t, at);
        let k = g.ss(d, 0.14, 0.0);
        let col = g.col(colour);
        let k = g.mul(k, 1.0);
        c = g.mixc(c, col, k);
    }
    let f = g.sum(0.92, &[(id, 0.08), (layers, 0.06), (tab, -0.04)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(layers, 0.012), (tab, 0.006), (swirl, 0.008)]);
    let r = g.sum(0.2, &[(layers, 0.08), (tab, 0.05)]);
    let m = g.k(0.15);
    let ages = Weathering { dull: 0.4, grime: 0.5, film: Some(look([0.75, 0.7, 0.6], 0.6, 0.0)), reach: 0.5, patches: 5, scuff: Some(look([0.88, 0.86, 0.82], 0.4, 0.0)), polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Wax of a colour: soft lumps and the run of melting, `pass` of the light through it.
fn wax(g: &mut G, dark: [f32; 3], light: [f32; 3], pass: f32, rough: f32, seed: u32) -> Made {
    let lump = g.noise(4, 4, seed);
    let fine = g.noise(90, 2, seed + 1);
    let run = g.one(Node::Streaks { scale: 6, stretch: 10.0, angle: 90.0, seed: seed + 2 }, &[]);
    let body = g.sum(0.0, &[(lump, 0.6), (run, 0.6)]);
    let tone = g.sum(0.0, &[(lump, 1.0), (run, 0.05)]);
    let c = g.ramp(tone, dark, light);
    let f = g.sum(0.96, &[(fine, 0.06)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(lump, 0.09), (run, 0.025), (fine, 0.004)]);
    let r = g.sum(rough, &[(fine, 0.06), (run, -0.04)]);
    let m = g.k(0.0);
    let t = g.sum(pass, &[(body, -0.2), (fine, -0.05)]);
    let ages = Weathering { tone: [1.0, 0.97, 0.88], dull: 0.3, fade: 0.1, grime: 0.6, film: Some(look([0.75, 0.68, 0.45], 0.6, 0.0)), reach: 0.5, patches: 5, scuff: Some(look([0.95, 0.93, 0.85], 0.5, 0.0)), polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.75)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

fn candle_wax(g: &mut G) -> Made {
    wax(g, [0.86, 0.8, 0.6], [0.97, 0.93, 0.78], 0.12, 0.4, 1161)
}

fn translucent_wax(g: &mut G) -> Made {
    // Paraffin: glassy and honey-coloured, light going deep into it, with trapped bubbles.
    let mut made = wax(g, [0.78, 0.6, 0.3], [0.96, 0.84, 0.55], 0.55, 0.2, 1171);
    let (near, _, id) = g.cells(22, 1175, None);
    let some = g.gt(id, 0.8);
    let dome = g.ss(near, 0.45, 0.2);
    let bubble = g.mulv(dome, some);
    let white = g.col([0.99, 0.96, 0.86]);
    let k = g.mul(bubble, 0.5);
    made.tex.c = g.mixc(made.tex.c, white, k);
    let t = made.trans.unwrap();
    made.trans = Some(g.sum(0.0, &[(t, 1.0), (bubble, -0.25)]));
    made
}

fn enamel(g: &mut G) -> Made {
    // Glossy cobalt enamel fired onto steel: smooth, pooling a little deeper in colour, with
    // a few white flecks. Wear chips it through to dark iron, which rusts.
    let pool = g.noise(4, 4, 1181);
    let fine = g.noise(110, 2, 1182);
    let speck = g.noise(150, 1, 1183);
    let fleck = g.ss(speck, 0.93, 0.97);
    let c = g.ramp(pool, [0.04, 0.14, 0.42], [0.1, 0.3, 0.68]);
    let white = g.col([0.9, 0.92, 0.95]);
    let k = g.mul(fleck, 0.8);
    let c = g.mixc(c, white, k);
    let h = g.sum(0.5, &[(pool, 0.02), (fine, 0.004), (fleck, -0.004)]);
    let r = g.sum(0.08, &[(fine, 0.04), (fleck, 0.05)]);
    let m = g.k(0.0);
    let iron = look([0.17, 0.16, 0.16], 0.55, 0.9);
    let ages = Weathering { tone: [0.97, 0.97, 0.97], dull: 0.2, fade: 0.1, film: Some(look([0.5, 0.45, 0.4], 0.8, 0.0)), reach: 0.3, patches: 5, grime: 0.45, under: Some(iron), under_rusts: true, scuff: None, polish: 0.1, chips: 16, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const GEM: &[&str] = &["gem", "see-through"];
    const W: &[&str] = &["wax"];
    const SHELL: &[&str] = &["shell"];
    vec![
        Entry { slug: "wax-candle", name: "Candle wax", group: "Other", tags: W, build: candle_wax },
        Entry { slug: "wax-translucent", name: "Translucent wax", group: "Other", tags: &["wax", "see-through"], build: translucent_wax },
        Entry { slug: "enamel", name: "Enamel", group: "Other", tags: &["enamel", "glossy"], build: enamel },
        Entry { slug: "gem-ruby", name: "Ruby", group: "Other", tags: GEM, build: ruby },
        Entry { slug: "gem-sapphire", name: "Sapphire", group: "Other", tags: GEM, build: sapphire },
        Entry { slug: "gem-emerald", name: "Emerald", group: "Other", tags: GEM, build: emerald },
        Entry { slug: "gem-amethyst", name: "Amethyst", group: "Other", tags: GEM, build: amethyst },
        Entry { slug: "pearl", name: "Pearl", group: "Other", tags: SHELL, build: pearl },
        Entry { slug: "mother-of-pearl", name: "Mother-of-pearl", group: "Other", tags: SHELL, build: mother_of_pearl },
    ]
}
