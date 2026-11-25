//! Flesh: muscle, fat, the white of an eye, veins under skin, raw meat and a glossy organ. All
//! of it is wet, so roughness is low and broken up. The glow of blood in tissue is in the
//! colour, as deep reds that go darker and more saturated in the gaps, and light gets in
//! through subsurface on top.

use super::super::dsl::{G, Tex, V};
use super::skin::{Tone, skin};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

/// Lines running up and down.
const UP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// A thin line: 1 along the middle of a stripe, going to 0 `width` either side.
fn stripe(g: &mut G, lines: V, width: f32) -> V {
    let d = g.diff_k(lines, 0.5);
    g.ss(d, width, 0.0)
}

/// Wet glints: small bright spots where light would catch the moisture, as 0..1.
fn glints(g: &mut G, seed: u32) -> V {
    let n = g.noise(18, 3, seed);
    g.ss(n, 0.62, 0.8)
}

/// A web of thin lines that branch and join, `n` cells across and wandering by `bend`: the
/// edges of cells pushed about by noise. 1 on a line, 0 off it.
fn web(g: &mut G, n: i32, seed: u32, bend: f32, width: f32) -> V {
    let wx = g.noise(4, 3, seed + 50);
    let wy = g.noise(4, 3, seed + 51);
    let sx = g.mul(wx, bend);
    let sy = g.mul(wy, bend);
    let (_, gap, _) = g.cells(n, seed, Some((sx, sy)));
    g.ss(gap, width, 0.0)
}

/// Raw muscle: bundles of fibres running up the picture, each fibre a little different, pale
/// sinew between the bundles, and a wet sheen.
fn muscle(g: &mut G) -> Made {
    let bundle = g.lines(20, 0.3, 601, UP, None);
    let fibre = g.lines(240, 0.1, 602, UP, None);
    let fine = g.lines(500, 0.05, 607, UP, None);
    let tone = g.noise(4, 3, 603);
    let t = g.sum(0.0, &[(bundle, 0.35), (fibre, 0.35), (fine, 0.15), (tone, 0.15)]);
    let t = g.ss(t, 0.2, 0.8);
    let seam = stripe(g, bundle, 0.03);
    // Pale sinew: thin strands in some places, thicker sheets between bundles.
    let sin_lines = g.lines(14, 0.3, 604, UP, None);
    let sinew = stripe(g, sin_lines, 0.025);
    let n5 = g.noise(4, 3, 605);
    let where_ = g.ss(n5, 0.5, 0.72);
    let sinew = g.mulv(sinew, where_);
    let red = g.ramp(t, [0.22, 0.02, 0.04], [0.8, 0.2, 0.18]);
    let pale = g.col([0.92, 0.72, 0.66]);
    let k = g.mul(sinew, 0.8);
    let c = g.mixc(red, pale, k);
    let f = g.one_minus(seam, 0.35);
    let c = g.tint(c, f);
    let shine = glints(g, 606);
    let h = g.sum(0.5, &[(bundle, 0.03), (fibre, 0.025), (fine, 0.01), (seam, -0.025), (sinew, 0.012)]);
    let r = g.sum(0.4, &[(t, -0.1), (shine, -0.22), (sinew, 0.1), (seam, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.8, 0.62, 0.58], dull: 0.45, fade: 0.2, film: Some(look([0.3, 0.12, 0.08], 0.75, 0.0)), reach: 0.7, patches: 6, grime: 0.2, polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.5)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Fat: pale cream lobes packed together, thin membranes between them, soft and slick.
fn fat(g: &mut G) -> Made {
    let wx = g.noise(5, 3, 616);
    let wy = g.noise(5, 3, 617);
    let sx = g.mul(wx, 0.12);
    let sy = g.mul(wy, 0.12);
    let (near, gap, id) = g.cells(11, 611, Some((sx, sy)));
    // Each lobe a soft dome, with smaller blobs in the spaces between.
    let dome = g.ss(near, 0.75, 0.0);
    let edge = g.ss(gap, 0.12, 0.0);
    let (near2, _, _) = g.cells(40, 612, Some((sy, sx)));
    let small = g.ss(near2, 0.65, 0.0);
    let tone = g.noise(3, 3, 613);
    let t = g.sum(0.0, &[(dome, 0.3), (id, 0.2), (tone, 0.5)]);
    let cream = g.ramp(t, [0.88, 0.78, 0.52], [0.98, 0.93, 0.74]);
    let membrane = g.col([0.9, 0.66, 0.56]);
    let k = g.mul(edge, 0.0);
    let c = g.mixc(cream, membrane, k);
    let n6 = g.noise(6, 3, 614);
    let blush = g.ss(n6, 0.55, 0.85);
    let pink = g.col([0.96, 0.76, 0.66]);
    let k = g.mul(blush, 0.3);
    let c = g.mixc(c, pink, k);
    let h = g.sum(0.5 - 0.02, &[(dome, 0.06), (small, 0.018), (edge, -0.008)]);
    let shine = glints(g, 615);
    let r = g.sum(0.3, &[(edge, 0.1), (shine, -0.14), (small, 0.04)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [1.0, 0.95, 0.78], dull: 0.3, fade: 0.1, film: Some(look([0.72, 0.58, 0.3], 0.7, 0.0)), reach: 0.6, patches: 5, grime: 0.15, polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.7)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// The white of an eye: smooth, wet, a little yellow towards the edges, with fine red veins
/// branching across it. A flat tiling surface, not a ball.
fn eye(g: &mut G) -> Made {
    let tone = g.noise(3, 3, 621);
    let white = g.ramp(tone, [0.86, 0.84, 0.81], [0.97, 0.96, 0.94]);
    let n4 = g.noise(4, 3, 622);
    let yellow = g.ss(n4, 0.55, 0.85);
    let tinge = g.col([0.92, 0.85, 0.66]);
    let k = g.mul(yellow, 0.35);
    let c = g.mixc(white, tinge, k);
    // Larger vessels, thick and gently bending, thinning into finer ones that keep
    // branching; the finest are everywhere, faint.
    // Long curving lines, each set clustered where its own patch of noise is high, and a
    // faint net of the finest.
    let sh1 = g.noise(3, 3, 632);
    let sh1 = g.mul(sh1, 3.0);
    let a = g.waves(true, 7.0, 3.0, Some(sh1));
    let a = g.diff_k(a, 0.5);
    let a = g.ss(a, 0.04, 0.0);
    let n3 = g.noise(3, 3, 625);
    let ga = g.ss(n3, 0.4, 0.62);
    let big = g.mulv(a, ga);
    let sh2 = g.noise(4, 3, 633);
    let sh2 = g.mul(sh2, 3.0);
    let b = g.waves(true, 5.0, -6.0, Some(sh2));
    let b = g.diff_k(b, 0.5);
    let b = g.ss(b, 0.03, 0.0);
    let n3b = g.noise(3, 3, 626);
    let gb = g.ss(n3b, 0.45, 0.68);
    let mid = g.mulv(b, gb);
    let fine = web(g, 20, 627, 0.06, 0.05);
    let n7 = g.noise(6, 3, 629);
    let sparse = g.ss(n7, 0.55, 0.8);
    let fine = g.mulv(fine, sparse);
    let veins = g.sum(0.0, &[(big, 0.95), (mid, 0.8), (fine, 0.4)]);
    let veins = g.min_k(veins, 1.0);
    let red = g.col([0.76, 0.16, 0.15]);
    let k = g.mul(veins, 0.85);
    let c = g.mixc(c, red, k);
    let n32 = g.noise(32, 2, 630);
    let h = g.sum(0.5, &[(big, 0.01), (mid, 0.006), (n32, 0.006)]);
    let shine = glints(g, 631);
    let r = g.sum(0.14, &[(shine, -0.07), (n32, 0.05), (veins, 0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [1.0, 0.95, 0.82], dull: 0.35, fade: 0.0, film: Some(look([0.72, 0.58, 0.34], 0.6, 0.0)), reach: 0.5, patches: 5, grime: 0.15, polish: 0.0, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.4)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Pale skin with the veins showing through it, blue-grey and soft-edged, branching where they
/// meet.
fn veins(g: &mut G) -> Made {
    let mut made = skin(g, Tone { lit: [0.9, 0.75, 0.68], under: [0.78, 0.44, 0.42], flush: [0.86, 0.58, 0.56], freckles: 0.1, veins: 0.0, rough: 0.5 });
    // Each vein a soft tube branching across, one set thicker, one thinner, thinning out in
    // places so they seem to dive under.
    let a = web(g, 3, 641, 0.12, 0.06);
    let n3 = g.noise(3, 3, 643);
    let ga = g.ss(n3, 0.25, 0.5);
    let a = g.mulv(a, ga);
    let b = web(g, 5, 642, 0.1, 0.05);
    let n3b = g.noise(3, 3, 644);
    let gb = g.ss(n3b, 0.5, 0.75);
    let b = g.mulv(b, gb);
    let b = g.mul(b, 0.7);
    let both = g.max_v(a, b);
    // Soft, as if seen through the skin.
    let soft = g.one(Node::Blur { radius: 0.007 }, &[both]);
    let blue = g.col([0.42, 0.5, 0.66]);
    let k = g.mul(soft, 1.4);
    made.tex.c = g.mixc(made.tex.c, blue, k);
    made.tex.h = g.sum(0.0, &[(made.tex.h, 1.0), (soft, 0.012)]);
    made
}

/// Raw meat: red-pink muscle with white fat marbled through it in a branching web, grain
/// running one way, and a wet, uneven gloss.
fn raw_meat(g: &mut G) -> Made {
    let grain = g.lines(200, 0.15, 651, [1.0, 0.0, 0.2, 1.0], None);
    let coarse = g.lines(30, 0.3, 658, [1.0, 0.0, 0.2, 1.0], None);
    let tone = g.noise(5, 4, 652);
    let n24 = g.noise(30, 2, 653);
    let t = g.sum(0.0, &[(tone, 0.4), (grain, 0.3), (coarse, 0.2), (n24, 0.1)]);
    let t = g.ss(t, 0.15, 0.85);
    let red = g.ramp(t, [0.4, 0.05, 0.08], [0.82, 0.26, 0.26]);
    // Marbling: a web of fat across the lean, thicker in places, with flecks beside it.
    let rib = web(g, 7, 654, 0.09, 0.035);
    let n4 = g.noise(4, 3, 655);
    let where_ = g.ss(n4, 0.5, 0.7);
    let rib = g.mulv(rib, where_);
    let fine = web(g, 18, 656, 0.07, 0.05);
    let n7 = g.noise(7, 3, 657);
    let near = g.ss(n7, 0.5, 0.75);
    let fine = g.mulv(fine, near);
    let marble = g.sum(0.0, &[(rib, 1.0), (fine, 0.5)]);
    let marble = g.min_k(marble, 1.0);
    let marble = g.one(Node::Blur { radius: 0.003 }, &[marble]);
    let fat = g.col([0.9, 0.7, 0.62]);
    let k = g.mul(marble, 0.7);
    let c = g.mixc(red, fat, k);
    let shine = glints(g, 659);
    let h = g.sum(0.5, &[(grain, 0.02), (coarse, 0.015), (marble, 0.02), (n24, 0.01)]);
    let r = g.sum(0.4, &[(shine, -0.2), (marble, -0.05), (t, -0.08)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.75, 0.6, 0.55], dull: 0.5, fade: 0.2, film: Some(look([0.35, 0.18, 0.12], 0.8, 0.0)), reach: 0.75, patches: 7, grime: 0.15, polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.45)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// An organ, liver-like: deep maroon, smooth, slippery wet, in broad soft lobes with fine
/// vessels wandering over them.
fn organ(g: &mut G) -> Made {
    // Broad soft swells, a few deep clefts between lobes, and a slow mottle in the colour.
    let swell = g.noise(3, 4, 666);
    let lobe = g.ss(swell, 0.25, 0.75);
    let cl = g.lines(4, 0.06, 661, [1.0, 0.0, 0.7, 1.0], None);
    let cleft = stripe(g, cl, 0.016);
    let n3 = g.noise(2, 3, 667);
    let gate = g.ss(n3, 0.35, 0.6);
    let crease = g.mulv(cleft, gate);
    let id = g.noise(7, 3, 668);
    let mottle = g.noise(9, 4, 662);
    let t = g.sum(0.0, &[(lobe, 0.35), (id, 0.2), (mottle, 0.45)]);
    let maroon = g.ramp(t, [0.17, 0.02, 0.04], [0.6, 0.14, 0.13]);
    // Vessels: pale-red hairlines branching over the surface.
    let vessel = web(g, 12, 663, 0.08, 0.035);
    let n5 = g.noise(5, 3, 664);
    let where_ = g.ss(n5, 0.5, 0.75);
    let vessel = g.mulv(vessel, where_);
    let pinker = g.col([0.66, 0.26, 0.26]);
    let k = g.mul(vessel, 0.7);
    let c = g.mixc(maroon, pinker, k);
    let dark = g.col([0.1, 0.015, 0.03]);
    let k = g.mul(crease, 0.35);
    let c = g.mixc(c, dark, k);
    let shine = glints(g, 665);
    let h = g.sum(0.5, &[(lobe, 0.05), (crease, -0.05), (vessel, 0.012), (mottle, 0.012)]);
    let r = g.sum(0.15, &[(shine, -0.08), (mottle, 0.07), (crease, 0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.7, 0.55, 0.5], dull: 0.5, fade: 0.1, film: Some(look([0.25, 0.14, 0.1], 0.8, 0.0)), reach: 0.75, patches: 6, grime: 0.2, polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.5)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["flesh", "organic"];
    vec![
        Entry { slug: "flesh-muscle", name: "Muscle", group: "Flesh", tags: T, build: muscle },
        Entry { slug: "flesh-fat", name: "Fat", group: "Flesh", tags: T, build: fat },
        Entry { slug: "flesh-eye", name: "Eye white", group: "Flesh", tags: T, build: eye },
        Entry { slug: "flesh-veins", name: "Veins under skin", group: "Flesh", tags: T, build: veins },
        Entry { slug: "flesh-raw-meat", name: "Raw meat", group: "Flesh", tags: T, build: raw_meat },
        Entry { slug: "flesh-organ", name: "Organ", group: "Flesh", tags: T, build: organ },
    ]
}
