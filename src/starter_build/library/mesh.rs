//! Meshes and perforated sheets: chain-link fence, perforated metal, woven wire, expanded metal,
//! fabric mesh and plastic mesh. There is no cut-out in a texture, so the gaps are see-through
//! (transmission 1) and the wire or metal is opaque.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::graph::{MathOp, Node};
use crate::materials::{AGES, RUST, Weathering, look};

/// What the holes are: white, as transmission is tinted by the colour, so a dark hole would block
/// the light it should let through.
const HOLE: [f32; 3] = [1.0, 1.0, 1.0];

/// |a - b|, of two values.
fn apart(g: &mut G, a: V, b: V) -> V {
    g.one(Node::Maths { op: MathOp::Difference, b: 0.0 }, &[a, b])
}

/// `a * a`
fn square(g: &mut G, a: V) -> V {
    g.mulv(a, a)
}

/// The surface of a metal mesh: bright metal where `mask` is, the rest dark and see-through.
fn metal_mesh(g: &mut G, mask: V, h: V, tone: V, shade: [f32; 3], rough: f32, rough_var: V, ages: Weathering) -> Made {
    let dark = g.col(HOLE);
    let metal_c = g.scol(tone, shade);
    let c = g.mixc(dark, metal_c, mask);
    let r0 = g.sum(rough, &[(rough_var, 0.25)]);
    // Smooth in the holes, so what's behind is seen sharp through them, not blurred.
    let r = g.mulv(r0, mask);
    let hole = g.inv(mask);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m: mask }, trans: Some(hole), ages }
}

fn chain_link(g: &mut G) -> Made {
    // Wires zig-zagging up the fence, every other one going the other way, so that they hook
    // at their bends and make a diamond mesh.
    let saw = g.waves(true, 0.0, 6.0, None);
    let d = g.diff_k(saw, 0.5);
    let tri = g.mul(d, 2.0);
    let s = 0.275;
    let shift_a = g.sum(-0.25 - s, &[(tri, 2.0 * s)]);
    let shift_b = g.sum(0.25 + s, &[(tri, -2.0 * s)]);
    let wa = g.waves(false, 7.0, 0.0, Some(shift_a));
    let wb = g.waves(false, 7.0, 0.0, Some(shift_b));
    let ma = g.ss(wa, 0.955, 0.985);
    let mb = g.ss(wb, 0.955, 0.985);
    let mask = g.max_v(ma, mb);
    // Each wire passes over its neighbour at one bend and under it at the next.
    let ra = g.ss(wa, 0.9, 1.0);
    let rb = g.ss(wb, 0.9, 1.0);
    let lift_a = g.sum(0.8, &[(tri, 0.2)]);
    let lift_b = g.sum(1.0, &[(tri, -0.2)]);
    let ha = g.mulv(ra, lift_a);
    let hb = g.mulv(rb, lift_b);
    let top = g.max_v(ha, hb);
    let h = g.sum(0.46, &[(top, 0.1)]);
    let grain = g.noise(90, 2, 1001);
    let wear = g.noise(5, 4, 1002);
    let tone = g.sum(0.82, &[(grain, 0.12), (wear, 0.12)]);
    let ages = Weathering { tone: [0.95, 0.93, 0.9], dull: 0.25, film: Some(RUST), reach: 0.5, patches: 6, grime: 0.3, polish: 0.4, ..AGES };
    metal_mesh(g, mask, h, tone, [0.74, 0.76, 0.78], 0.38, wear, ages)
}

fn perforated(g: &mut G) -> Made {
    // Sheet steel punched with round holes in staggered rows, brushed across, with a burr
    // round each hole.
    let rows = g.waves(true, 0.0, 4.0, None);
    let odd = g.gt(rows, 0.5);
    let step = g.mul(odd, 0.5);
    let rx = g.waves(true, 7.0, 0.0, Some(step));
    let ry = g.waves(true, 0.0, 8.0, None);
    let dx = g.diff_k(rx, 0.5);
    let dy = g.diff_k(ry, 0.5);
    let dy = g.mul(dy, 0.875);
    let (dx2, dy2) = (square(g, dx), square(g, dy));
    let d2 = g.sum(0.0, &[(dx2, 1.0), (dy2, 1.0)]);
    let sheet = g.ss(d2, 0.1, 0.13);
    let burr = g.ss(d2, 0.22, 0.13);
    let burr = g.mulv(burr, sheet);
    let brush = g.one(Node::Streaks { scale: 120, stretch: 30.0, angle: 0.0, seed: 1011 }, &[]);
    let wear = g.noise(4, 4, 1012);
    let tone = g.sum(0.8, &[(brush, 0.18), (wear, 0.1), (burr, 0.1)]);
    let h = g.sum(0.44, &[(sheet, 0.08), (burr, 0.03), (brush, 0.004)]);
    let ages = Weathering { tone: [0.95, 0.94, 0.92], dull: 0.15, film: Some(look([0.5, 0.36, 0.22], 0.6, 0.2)), reach: 0.5, patches: 6, grime: 0.35, polish: 0.5, ..AGES };
    metal_mesh(g, sheet, h, tone, [0.78, 0.79, 0.81], 0.35, brush, ages)
}

/// Square wires `n` across, every other pair crossing over and under, `wire` wide as a part of
/// their spacing. Gives (where there's wire, how high it stands).
fn wires(g: &mut G, n: f32, wire: f32) -> (V, V) {
    let rx = g.waves(true, n, 0.0, None);
    let ry = g.waves(true, 0.0, n, None);
    let half_x = g.waves(true, n / 2.0, 0.0, None);
    let half_y = g.waves(true, 0.0, n / 2.0, None);
    let (px, py) = (g.gt(half_x, 0.5), g.gt(half_y, 0.5));
    let top_x = apart(g, px, py);
    let sgn = g.sum(-1.0, &[(top_x, 2.0)]);
    let dx = g.diff_k(rx, 0.5);
    let dy = g.diff_k(ry, 0.5);
    let (dx2, dy2) = (square(g, dx), square(g, dy));
    // How far along its cell each wire is: 1 at the middle, 0 at the ends.
    let bow_x = g.sum(1.0, &[(dy2, -4.0)]);
    let bow_y = g.sum(1.0, &[(dx2, -4.0)]);
    let (prof_x, prof_y) = (g.ss(dx, wire, wire * 0.3), g.ss(dy, wire, wire * 0.3));
    let (round_x, round_y) = (g.ss(dx, wire, 0.0), g.ss(dy, wire, 0.0));
    let lift_x = g.mulv(bow_x, sgn);
    let lift_y = g.mulv(bow_y, sgn);
    let lift_x = g.sum(0.6, &[(lift_x, 0.4)]);
    let lift_y = g.sum(0.6, &[(lift_y, -0.4)]);
    let hx = g.mulv(round_x, lift_x);
    let hy = g.mulv(round_y, lift_y);
    let h = g.max_v(hx, hy);
    let mask = g.max_v(prof_x, prof_y);
    (mask, h)
}

fn woven_wire(g: &mut G) -> Made {
    // Square mesh of round wire, each passing over one and under the next.
    let (mask, top) = wires(g, 10.0, 0.19);
    let h = g.sum(0.46, &[(top, 0.09)]);
    let grain = g.noise(100, 2, 1021);
    let wear = g.noise(6, 4, 1022);
    let tone = g.sum(0.7, &[(grain, 0.1), (wear, 0.14), (top, 0.2)]);
    let ages = Weathering { tone: [0.93, 0.9, 0.87], dull: 0.25, film: Some(RUST), reach: 0.55, patches: 6, grime: 0.35, polish: 0.3, ..AGES };
    metal_mesh(g, mask, h, tone, [0.62, 0.64, 0.66], 0.42, wear, ages)
}

fn expanded(g: &mut G) -> Made {
    // Sheet slit and stretched into a diamond lattice: flat strands tilted alternately, joined
    // by solid knots where they meet.
    let a = g.waves(false, 5.0, 11.0, None);
    let b = g.waves(false, 5.0, -11.0, None);
    let sa = g.ss(a, 0.66, 0.78);
    let sb = g.ss(b, 0.66, 0.78);
    let mask = g.max_v(sa, sb);
    let knot = g.mulv(sa, sb);
    let tilt = g.sum(0.0, &[(sa, 1.0), (sb, -1.0)]);
    let h = g.sum(0.45, &[(mask, 0.07), (knot, 0.03), (a, 0.02), (b, 0.02)]);
    let grain = g.noise(80, 2, 1031);
    let wear = g.noise(5, 4, 1032);
    let tone = g.sum(0.85, &[(tilt, 0.1), (grain, 0.1), (wear, 0.14), (knot, 0.1)]);
    let ages = Weathering { tone: [0.92, 0.88, 0.84], dull: 0.3, film: Some(RUST), reach: 0.7, patches: 5, grime: 0.4, polish: 0.4, ..AGES };
    metal_mesh(g, mask, h, tone, [0.58, 0.58, 0.6], 0.5, wear, ages)
}

fn fabric_mesh(g: &mut G) -> Made {
    // Knitted sports mesh: fine yarn making a honeycomb of round holes.
    let on = g.k(0.25);
    let w1 = g.waves(false, 12.0, 0.0, Some(on));
    let w2 = g.waves(false, 6.0, 10.0, Some(on));
    let w3 = g.waves(false, -6.0, 10.0, Some(on));
    let f = g.sum(0.0, &[(w1, 1.0), (w2, 1.0), (w3, 1.0)]);
    let hole = g.ss(f, 1.8, 2.15);
    let yarn = g.inv(hole);
    let fibre = g.one(Node::Fibres { count: 400, length: 0.1, seed: 1041 }, &[]);
    let fine = g.noise(160, 1, 1042);
    let tone = g.sum(0.8, &[(fibre, 0.3), (fine, 0.15), (f, -0.05)]);
    let dark = g.col(HOLE);
    let cloth = g.scol(tone, [0.55, 0.62, 0.72]);
    let c = g.mixc(dark, cloth, yarn);
    let h = g.sum(0.45, &[(yarn, 0.05), (fibre, 0.01), (f, 0.02)]);
    let r0 = g.sum(0.8, &[(fine, 0.1)]);
    let r = g.mulv(r0, yarn);
    let m = g.k(0.0);
    let ages = Weathering { fade: 0.5, dull: 0.1, grime: 0.55, film: Some(look([0.35, 0.34, 0.32], 0.9, 0.0)), reach: 0.4, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(hole), ages }
}

fn plastic_mesh(g: &mut G) -> Made {
    // Extruded plastic netting: flat ribbons crossing at fused knots, in a safety orange.
    let rx = g.waves(true, 8.0, 0.0, None);
    let ry = g.waves(true, 0.0, 8.0, None);
    let dx = g.diff_k(rx, 0.5);
    let dy = g.diff_k(ry, 0.5);
    let px = g.ss(dx, 0.16, 0.1);
    let py = g.ss(dy, 0.16, 0.1);
    let mask = g.max_v(px, py);
    let knot = g.mulv(px, py);
    let (rx2, ry2) = (g.ss(dx, 0.16, 0.0), g.ss(dy, 0.16, 0.0));
    let top = g.max_v(rx2, ry2);
    let n = g.noise(5, 4, 1051);
    let skin = g.noise(140, 1, 1052);
    let tone = g.sum(0.9, &[(n, 0.1), (skin, 0.06), (knot, 0.06)]);
    let dark = g.col(HOLE);
    let orange = g.scol(tone, [0.95, 0.42, 0.1]);
    let c = g.mixc(dark, orange, mask);
    let h = g.sum(0.45, &[(mask, 0.04), (top, 0.03), (knot, 0.04), (skin, 0.004)]);
    let r0 = g.sum(0.42, &[(skin, 0.1), (n, 0.1)]);
    let r = g.mulv(r0, mask);
    let m = g.k(0.0);
    let hole = g.inv(mask);
    let ages = Weathering { fade: 0.6, dull: 0.2, grime: 0.55, film: Some(look([0.45, 0.4, 0.3], 0.9, 0.0)), reach: 0.45, patches: 5, scuff: Some(look([0.85, 0.6, 0.4], 0.5, 0.0)), polish: 0.1, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(hole), ages }
}

pub fn entries() -> Vec<Entry> {
    const M: &[&str] = &["mesh", "see-through"];
    vec![
        Entry { slug: "mesh-chain-link", name: "Chain-link fence", group: "Mesh", tags: M, build: chain_link },
        Entry { slug: "mesh-perforated", name: "Perforated metal", group: "Mesh", tags: M, build: perforated },
        Entry { slug: "mesh-woven-wire", name: "Woven wire", group: "Mesh", tags: M, build: woven_wire },
        Entry { slug: "mesh-expanded", name: "Expanded metal", group: "Mesh", tags: M, build: expanded },
        Entry { slug: "mesh-fabric", name: "Fabric mesh", group: "Mesh", tags: M, build: fabric_mesh },
        Entry { slug: "mesh-plastic", name: "Plastic mesh", group: "Mesh", tags: M, build: plastic_mesh },
    ]
}
