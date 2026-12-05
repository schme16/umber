//! Plants and fungi: a leaf with its veins, a bracket fungus, and a mushroom's cap and gills.
//! (Grass is already a starter.) Leaves let a little light through and glow with it from
//! inside; the rest are opaque. The leaf comes tiling, and as one whole leaf with its outline
//! cut out, for cards of foliage.

use super::super::dsl::{G, Tex};
use super::{Entry, Made};
use crate::materials::{AGES, Weathering, look};

const SWAP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// A leaf seen from above: a midrib down the middle, side veins sweeping up and out from it,
/// a fine net of small veins, and the blade puffed up between them. Thin, so a little light
/// comes through, less along the veins.
fn leaf(g: &mut G) -> Made {
    leaf_with(g, false)
}

fn leaf_card(g: &mut G) -> Made {
    leaf_with(g, true)
}

/// The leaf, tiling or (`outline`) one whole leaf down the middle of the square, pointed at
/// the top, with a short stalk below, everything outside it cut out.
fn leaf_with(g: &mut G, outline: bool) -> Made {
    let sd = 3000;
    let x = g.waves(true, 1.0, 0.0, None);
    let away = g.diff_k(x, 0.5);
    let curve = g.pow(away, 0.85);
    let bend = g.noise(3, 3, sd + 1);
    let shift = g.sum(0.0, &[(curve, 7.0), (bend, 0.7)]);
    let wave = g.waves(false, 0.0, 7.0, Some(shift));
    let side = g.ss(wave, 0.9, 1.0);
    let puff = g.inv(wave);
    let mid = g.ss(away, 0.024, 0.008);
    let (_, gap, _) = g.cells(18, sd + 2, None);
    let net = g.ss(gap, 0.09, 0.0);
    let tone = g.noise(3, 3, sd + 3);
    let fine = g.noise(140, 2, sd + 4);
    let blade = g.ramp(tone, [0.09, 0.26, 0.06], [0.2, 0.4, 0.09]);
    let vein_col = g.col([0.5, 0.62, 0.24]);
    let side_k = g.mul(side, 0.7);
    let net_k = g.mul(net, 0.3);
    let veins = g.max_v(side_k, net_k);
    let veins = g.max_v(veins, mid);
    let c = g.mixc(blade, vein_col, veins);
    let f = g.sum(0.92, &[(fine, 0.14)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(puff, 0.022), (side, -0.03), (mid, -0.03), (net, -0.008), (fine, 0.004)]);
    let r = g.sum(0.38, &[(fine, 0.1), (veins, 0.1), (tone, 0.05)]);
    let m = g.k(0.0);
    let t = g.sum(0.22, &[(tone, 0.1), (veins, -0.1), (mid, -0.1)]);
    let ages = Weathering { tone: [1.45, 1.1, 0.55], dull: 0.3, fade: 0.2, film: Some(look([0.45, 0.3, 0.1], 0.8, 0.0)), reach: 0.7, patches: 9, grime: 0.25, under: Some(look([0.38, 0.26, 0.1], 0.9, 0.0)), chips: 9, polish: 0.0, ..AGES };
    // Light that gets in comes out softened and green: less through the veins.
    let sss = g.sum(0.55, &[(veins, -0.2)]);
    let cut = outline.then(|| {
        // Half as wide as the square at most, swelling from the tip to below the middle and
        // rounding off above the stalk.
        let y = g.waves(true, 0.0, 1.0, None);
        let shift = g.k(-0.2744);
        let bell = g.waves(false, 0.0, 0.5 / 0.82, Some(shift));
        let bell = g.pow(bell, 0.6);
        let reach = g.mul(bell, 0.46);
        let out = g.sum(0.0, &[(away, 1.0), (reach, -1.0)]);
        let blade = g.ss(out, 0.004, -0.004);
        let top = g.ss(y, 0.03, 0.05);
        let bottom = g.ss(y, 0.87, 0.85);
        let blade = g.mulv(blade, top);
        let blade = g.mulv(blade, bottom);
        let stalk = g.ss(away, 0.009, 0.005);
        let low = g.ss(y, 0.8, 0.82);
        let end = g.ss(y, 0.97, 0.95);
        let stalk = g.mulv(stalk, low);
        let stalk = g.mulv(stalk, end);
        g.max_v(blade, stalk)
    });
    Made { fx: super::Fx { subsurface: Some(sss), cut, ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

/// A bracket fungus: a shelf of growth zones, each a ring of its own shade (orange, tan,
/// brown), a velvety nap, and the edge of each zone stepping up a little.
fn bracket(g: &mut G) -> Made {
    let sd = 3100;
    let (f1, _, _) = g.cells(1, sd + 1, None);
    let a = g.noise(3, 3, sd + 2);
    let b = g.noise(8, 2, sd + 3);
    let phase = g.sum(0.0, &[(f1, 16.0), (a, 4.5), (b, 1.0)]);
    let band = g.frac(phase);
    let zone = g.sum(0.0, &[(phase, 1.0), (band, -1.0)]);
    let tone = g.rand(zone, sd + 4);
    let warm = g.rand(zone, sd + 5);
    let nap = g.noise(190, 2, sd + 6);
    let blot = g.noise(5, 3, sd + 7);
    let t = g.sum(0.0, &[(tone, 0.7), (band, 0.25), (blot, 0.2)]);
    let brown = g.ramp(t, [0.26, 0.17, 0.1], [0.74, 0.58, 0.38]);
    let orange = g.col([0.7, 0.34, 0.12]);
    let k = g.ss(warm, 0.55, 0.9);
    let k = g.mul(k, 0.6);
    let c = g.mixc(brown, orange, k);
    let rim = g.ss(band, 0.82, 1.0);
    let pale = g.col([0.86, 0.8, 0.66]);
    let rk = g.mul(rim, 0.55);
    let c = g.mixc(c, pale, rk);
    let f = g.sum(0.88, &[(nap, 0.22)]);
    let c = g.tint(c, f);
    let h = g.sum(0.46, &[(band, 0.06), (nap, 0.018), (blot, 0.03)]);
    let r = g.sum(0.8, &[(nap, 0.12), (rim, -0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.88, 0.8], dull: 0.1, fade: 0.3, film: Some(look([0.32, 0.42, 0.2], 0.9, 0.0)), reach: 0.5, patches: 8, grime: 0.4, under: Some(look([0.78, 0.7, 0.54], 0.9, 0.0)), chips: 8, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// A mushroom's cap: smooth and brown, fibres running out from the middle, a few cracks that
/// show the pale flesh, and the white flecks of the veil left on it.
fn cap(g: &mut G) -> Made {
    let sd = 3200;
    let blot = g.noise(4, 3, sd + 1);
    let fibre = g.one(crate::graph::Node::Streaks { scale: 4, stretch: 22.0, angle: 90.0, seed: sd + 2 }, &[]);
    // Scales: the skin split into small plates, each its own shade, pale flesh in the splits.
    let (_, gap, id) = g.cells(14, sd + 3, None);
    let net = g.ss(gap, 0.07, 0.0);
    let gate = g.noise(3, 2, sd + 4);
    let where_ = g.ss(gate, 0.55, 0.7);
    let crack = g.mulv(net, where_);
    let n = g.noise(30, 2, sd + 5);
    let fleck = g.ss(n, 0.7, 0.78);
    let t = g.sum(0.0, &[(blot, 0.8), (id, 0.18)]);
    let base = g.ramp(t, [0.3, 0.19, 0.12], [0.62, 0.44, 0.3]);
    let flesh = g.col([0.86, 0.78, 0.66]);
    let k = g.sum(0.0, &[(fleck, 0.55), (crack, 0.5)]);
    let c = g.mixc(base, flesh, k);
    let f = g.sum(0.84, &[(fibre, 0.3)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(fibre, 0.01), (crack, -0.03), (id, 0.006), (fleck, 0.01)]);
    let r = g.sum(0.36, &[(fibre, 0.12), (fleck, 0.2), (crack, 0.2)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.85, 0.8, 0.7], dull: 0.15, fade: 0.2, film: Some(look([0.22, 0.14, 0.08], 0.5, 0.0)), reach: 0.5, patches: 7, grime: 0.3, under: Some(look([0.8, 0.72, 0.58], 0.8, 0.0)), chips: 10, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// A mushroom's gills: thin pale blades side by side, each edge catching the light, dark in the
/// gaps, a dusting of spores.
fn gills(g: &mut G) -> Made {
    let sd = 3300;
    let sway = g.noise(2, 2, sd + 1);
    let sway2 = g.noise(7, 2, sd + 5);
    let shift = g.sum(0.0, &[(sway, 4.0), (sway2, 1.2)]);
    let wave = g.waves(false, 40.0, 0.0, Some(shift));
    let blade = g.ss(wave, 0.35, 0.8);
    let own = g.lines(40, 0.1, sd + 2, SWAP, None);
    let dust = g.noise(150, 1, sd + 3);
    let tone = g.noise(4, 3, sd + 4);
    let lit = g.ramp(tone, [0.6, 0.47, 0.4], [0.72, 0.6, 0.5]);
    let gap = g.col([0.3, 0.2, 0.16]);
    let k = g.inv(blade);
    let k = g.mul(k, 0.85);
    let c = g.mixc(lit, gap, k);
    let f = g.sum(0.8, &[(own, 0.2), (dust, 0.1)]);
    let c = g.tint(c, f);
    let h = g.sum(0.4, &[(blade, 0.16), (dust, 0.01)]);
    let r = g.sum(0.82, &[(dust, 0.1), (blade, -0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.85, 0.75], dull: 0.1, fade: 0.2, film: Some(look([0.3, 0.22, 0.14], 0.9, 0.0)), reach: 0.5, patches: 7, grime: 0.4, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const P: &[&str] = &["plant", "nature"];
    const F: &[&str] = &["fungus", "nature"];
    vec![
        Entry { slug: "plants-leaf", name: "Leaf", group: "Plants", tags: P, build: leaf },
        Entry { slug: "plants-leaf-card", name: "Leaf card", group: "Plants", tags: P, build: leaf_card },
        Entry { slug: "plants-bracket-fungus", name: "Bracket fungus", group: "Plants", tags: F, build: bracket },
        Entry { slug: "plants-mushroom-cap", name: "Mushroom cap", group: "Plants", tags: F, build: cap },
        Entry { slug: "plants-mushroom-gills", name: "Mushroom gills", group: "Plants", tags: F, build: gills },
    ]
}
