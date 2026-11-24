//! Stone, ground, snow and ice, written as graphs: each follows `materials::texel` line by
//! line.

use super::dsl::{G, Tex, V};
use super::organic::lt;
use crate::materials::Material;

const I: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const SWAP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// A dark line: 1 along the middle of a stripe, going to 0 `width` either side.
fn stripe(g: &mut G, lines: V, width: f32) -> V {
    let d = g.diff_k(lines, 0.5);
    g.ss(d, width, 0.0)
}

/// Stones packed in a bed: how far into a stone (0 at its edge, about 1 at its middle), and
/// which stone.
fn stones(g: &mut G, n: i32, seed: u32, shift: Option<(V, V)>) -> (V, V) {
    let (_, gap, id) = g.cells(n, seed, shift);
    let wide = g.mul(gap, 2.2);
    (g.min_k(wide, 1.0), id)
}

pub fn texel(g: &mut G, m: Material) -> Option<Tex> {
    Some(match m {
        Material::Concrete => {
            // Cast concrete: broad stains and run-off, fine aggregate, sand grain and air pores.
            let stain = g.noise(3, 4, 67);
            let run = g.lines(24, 0.05, 68, SWAP, None);
            let n2 = g.noise(2, 2, 69);
            let runoff = g.mulv(run, n2);
            let (inside, id) = stones(g, 40, 70, None);
            let lump = g.ss(inside, 0.2, 0.5);
            let big = g.gt(id, 0.55);
            let aggregate = g.mulv(lump, big);
            let sand = g.noise(192, 2, 72);
            let n64 = g.noise(64, 2, 71);
            let pores = g.ss(n64, 0.82, 0.88);
            let streak = g.ss(runoff, 0.5, 0.8);
            let tone = g.sum(0.52 - 0.05 - 0.03, &[(stain, 0.1), (streak, -0.06), (sand, 0.06)]);
            let k = g.mul(aggregate, 0.6);
            let c = g.mix_scaled([1.0, 0.98, 0.94], [1.08, 1.04, 0.98], k, tone);
            let f = g.one_minus(pores, 0.45);
            let c = g.tint(c, f);
            let h = g.sum(0.5 - 0.015 - 0.005, &[(stain, 0.03), (aggregate, 0.015), (sand, 0.01), (pores, -0.07)]);
            let r = g.sum(0.86, &[(sand, 0.08), (aggregate, -0.1)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Slate => {
            // Cleft slate: stepped terraces where it split, dark blue-grey with ochre staining
            // along the steps.
            let l = g.lines(10, 0.15, 83, I, None);
            let n5 = g.noise(5, 3, 85);
            let layer = g.sum(0.0, &[(l, 0.65), (n5, 0.35)]);
            let scaled = g.mul(layer, 7.0);
            let part = g.frac(scaled);
            let whole = g.sum(0.0, &[(scaled, 1.0), (part, -1.0)]);
            let edge = g.ss(part, 0.85, 1.0);
            let grain = g.noise(96, 2, 89);
            let n6 = g.noise(6, 3, 87);
            let patch = g.ss(n6, 0.55, 0.8);
            let stain = g.mulv(patch, edge);
            // Each terrace its own shade; the broken edges lighter where fresh stone shows.
            let shade = g.rand(scaled, 88);
            let tone = g.sum(0.22 - 0.025, &[(shade, 0.1), (grain, 0.05), (edge, 0.08)]);
            let base = g.scol(tone, [0.9, 0.95, 1.05]);
            let ochre = g.col([0.45, 0.33, 0.18]);
            let k = g.mul(stain, 0.6);
            let c = g.mixc(base, ochre, k);
            let h = g.sum(0.5 - 0.15 - 0.01, &[(whole, 0.3 / 7.0), (grain, 0.02)]);
            let r = g.sum(0.62, &[(grain, 0.1), (edge, -0.15)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Marble => {
            // Carrara: a network of warped grey veins with finer branches, faint warm clouds,
            // polished.
            let tau = std::f32::consts::TAU;
            let a = g.noise(3, 5, 241);
            let b = g.noise(8, 3, 242);
            let warp = g.sum(0.0, &[(a, 2.5), (b, 0.6)]);
            let shift = g.mul(warp, 3.0 / tau);
            let wave = g.waves(false, 2.0, 1.0, Some(shift));
            let d = g.diff_k(wave, 0.5);
            let main = g.mul(d, 2.0);
            let n5 = g.noise(5, 4, 243);
            let shift = g.mul(n5, 6.0 / tau);
            let wave = g.waves(false, 2.0, -4.0, Some(shift));
            let d = g.diff_k(wave, 0.5);
            let branch = g.mul(d, 2.0);
            let n12 = g.noise(12, 3, 244);
            let shift = g.mul(n12, 9.0 / tau);
            let wave = g.waves(false, 3.0, 2.0, Some(shift));
            let d = g.diff_k(wave, 0.5);
            let hair = g.mul(d, 2.0);
            let mut terms = Vec::new();
            for (v, power, weight) in [(main, 14.0, 0.75), (branch, 22.0, 0.45), (hair, 40.0, 0.3)] {
                let gap = g.one_minus(v, 1.0);
                let p = g.pow(gap, power);
                terms.push((p, weight));
            }
            let vein = g.sum(0.0, &terms);
            let cloud = g.noise(4, 4, 245);
            let white = g.ramp(cloud, [0.93, 0.92, 0.9], [0.88, 0.87, 0.85]);
            let warm = g.col([0.9, 0.86, 0.8]);
            let k = g.mul(cloud, 0.3);
            let c = g.mixc(white, warm, k);
            let grey = g.col([0.42, 0.43, 0.47]);
            let k = g.min_k(vein, 1.0);
            let c = g.mixc(c, grey, k);
            let h = g.sum(0.5, &[(vein, -0.004)]);
            let r = g.sum(0.1, &[(cloud, 0.05), (vein, 0.06)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Granite => {
            // Polished granite: interlocking grains at two sizes, black mica, pink feldspar,
            // glassy grey quartz and white, with the odd pit in the polish.
            let (_, gap_a, id_a) = g.cells(48, 247, None);
            let (f1_b, _, id_b) = g.cells(110, 248, None);
            let big = g.ss(gap_a, 0.02, 0.06);
            let seam = g.inv(big);
            let bits = g.mul(id_a, 5.3);
            let part = g.frac(bits);
            let cond = lt(g, part, 0.45);
            let seam_b = g.ss(f1_b, 0.3, 0.1);
            let id = g.lerp(id_b, id_a, cond);
            let edge = g.lerp(seam_b, seam, cond);
            // The mineral each grain is, by its number.
            let quartz = g.col([0.5, 0.5, 0.52]);
            let white = g.col([0.86, 0.86, 0.84]);
            let pink = g.col([0.7, 0.58, 0.54]);
            let mica = g.col([0.07, 0.07, 0.08]);
            let (l68, l48, l22) = (lt(g, id, 0.68), lt(g, id, 0.48), lt(g, id, 0.22));
            let c = g.mixc(quartz, white, l68);
            let c = g.mixc(c, pink, l48);
            let c = g.mixc(c, mica, l22);
            let n8 = g.noise(8, 3, 249);
            let f = g.sum(0.9, &[(n8, 0.12)]);
            let c = g.tint(c, f);
            let f = g.one_minus(edge, 0.15);
            let c = g.tint(c, f);
            let n120 = g.noise(120, 1, 250);
            let pits = g.ss(n120, 0.88, 0.94);
            let h = g.sum(0.5, &[(pits, -0.02)]);
            let r = g.sum(0.08, &[(l68, 0.10), (l48, 0.02), (l22, -0.10), (edge, 0.04), (pits, 0.5)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Sandstone => {
            // Sandstone: wavy bedding layers with cross-bedding between, iron staining in bands,
            // grit, and pits where softer grains weathered out.
            let n3 = g.noise(3, 4, 250);
            let warp = g.mul(n3, 0.15);
            let bed = g.lines(18, 0.03, 251, I, Some(warp));
            let cl = g.lines(40, 0.05, 252, [1.0, 0.0, 1.0, 1.0], None);
            let n4 = g.noise(4, 3, 253);
            let gate = g.ss(n4, 0.4, 0.7);
            let cross = g.mulv(cl, gate);
            let sl = g.lines(5, 0.1, 254, I, Some(warp));
            let stain = g.ss(sl, 0.45, 0.8);
            let g160 = g.noise(160, 1, 255);
            let g64 = g.noise(64, 2, 256);
            let grit = g.sum(0.0, &[(g160, 0.6), (g64, 0.4)]);
            let n70 = g.noise(70, 2, 257);
            let pits = g.ss(n70, 0.82, 0.9);
            let band = g.sum(0.0, &[(bed, 0.7), (cross, 0.3)]);
            let strata = g.ramp(band, [0.8, 0.65, 0.45], [0.64, 0.47, 0.3]);
            let iron = g.col([0.6, 0.32, 0.16]);
            let k = g.mul(stain, 0.45);
            let c = g.mixc(strata, iron, k);
            let f = g.sum(0.88, &[(grit, 0.16)]);
            let c = g.tint(c, f);
            let f = g.one_minus(pits, 0.3);
            let c = g.tint(c, f);
            let h = g.sum(0.5 - 0.03, &[(band, 0.06), (grit, 0.02), (pits, -0.05)]);
            let r = g.sum(0.9, &[(grit, 0.05)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Asphalt => {
            // Road asphalt: stones at two sizes in a dark binder worn grey where tyres run,
            // fine grit, a network of cracks and a dark oil stain or two.
            let (inside, id) = stones(g, 40, 257, None);
            let (inside2, id2) = stones(g, 110, 258, None);
            let a = g.ss(inside, 0.2, 0.45);
            let big_cell = g.gt(id, 0.55);
            let big = g.mulv(a, big_cell);
            let a = g.ss(inside2, 0.25, 0.5);
            let small_cell = g.gt(id2, 0.5);
            let small = g.mulv(a, small_cell);
            let free = g.inv(big);
            let small = g.mulv(small, free);
            let wear = g.noise(4, 4, 259);
            let (_, gap, _) = g.cells(4, 260, None);
            let n40 = g.noise(40, 2, 261);
            let edge = g.sum(0.0, &[(gap, 1.0), (n40, 0.01)]);
            let net = g.ss(edge, 0.012, 0.0);
            let n3 = g.noise(3, 2, 262);
            let where_ = g.ss(n3, 0.4, 0.6);
            let crack = g.mulv(net, where_);
            let n3b = g.noise(3, 3, 263);
            let oil = g.ss(n3b, 0.7, 0.85);
            let grit = g.noise(200, 1, 264);
            let lift = g.sum(0.0, &[(wear, 0.12), (grit, 0.03)]);
            let lift = g.mul(lift, 1.0 / 0.925);
            let binder = g.ramp(lift, [0.07, 0.07, 0.075], [1.0, 1.0, 1.0]);
            let rock_a = g.ramp(id, [0.38, 0.37, 0.35], [0.63, 0.62, 0.6]);
            let rock_b = g.ramp(id2, [0.38, 0.37, 0.35], [0.63, 0.62, 0.6]);
            let k = g.sum(0.0, &[(wear, 0.65 * 1.0)]);
            let k = g.sum(0.35, &[(k, 1.0)]);
            let k = g.mulv(big, k);
            let c = g.mixc(binder, rock_a, k);
            let k = g.sum(0.4 * 0.6, &[(wear, 0.6 * 0.6)]);
            let k = g.mulv(small, k);
            let c = g.mixc(c, rock_b, k);
            let f = g.one_minus(crack, 0.6);
            let c = g.tint(c, f);
            let f = g.one_minus(oil, 0.35);
            let c = g.tint(c, f);
            let h = g.sum(0.47, &[(big, 0.06), (small, 0.03), (crack, -0.08)]);
            let r = g.sum(0.88, &[(oil, -0.25)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Plaster => {
            // Hand-trowelled: arcs of ridges from the trowel, a few hairline cracks, and grime
            // settled low.
            let tau = std::f32::consts::TAU;
            let n3 = g.noise(3, 4, 261);
            let swirl = g.mul(n3, 2.0 / tau);
            let s = g.waves(false, 2.0, 0.0, Some(swirl));
            let shift = g.sum(-0.5, &[(s, 1.0)]);
            let trowel = g.waves(false, 0.0, 7.0, Some(shift));
            let a = g.ss(trowel, 0.8, 1.0);
            let n8 = g.noise(8, 3, 262);
            let ridge = g.mulv(a, n8);
            let (_, gap, _) = g.cells(4, 264, None);
            let n32 = g.noise(32, 2, 266);
            let edge = g.sum(0.0, &[(gap, 1.0), (n32, 0.02)]);
            let net = g.ss(edge, 0.015, 0.0);
            let n3b = g.noise(3, 2, 267);
            let where_ = g.ss(n3b, 0.6, 0.7);
            let crack = g.mulv(net, where_);
            let fine = g.noise(96, 2, 263);
            let n4 = g.noise(4, 4, 268);
            let dirt = g.ss(n4, 0.5, 0.9);
            let grime = g.mul(dirt, 0.5);
            let tone = g.sum(0.86 - 0.015, &[(grime, -0.06), (fine, 0.03)]);
            let base = g.scol(tone, [1.0, 0.98, 0.94]);
            let f = g.one_minus(crack, 0.45);
            let c = g.tint(base, f);
            let h = g.sum(0.5 - 0.005, &[(ridge, 0.06), (fine, 0.01), (crack, -0.05)]);
            let r = g.sum(0.82, &[(ridge, -0.12), (fine, 0.05)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Cobblestone => {
            // Old cobbles: rounded stones of varied tone, chipped at the edges, a fine stone
            // grain, and dirt and moss packed into the joints, damp and dark there.
            let nx = g.noise(6, 2, 264);
            let ny = g.noise(6, 2, 266);
            let sx = g.mul(nx, 0.02);
            let sy = g.mul(ny, 0.02);
            let (inside, id) = stones(g, 7, 265, Some((sx, sy)));
            let dome = g.ss(inside, 0.0, 0.6);
            let n40 = g.noise(40, 3, 268);
            let nick = g.ss(n40, 0.7, 0.8);
            let rim = g.ss(inside, 0.1, 0.3);
            let away = g.inv(rim);
            let chips = g.mulv(nick, away);
            let grain = g.noise(90, 2, 267);
            let bits = g.mul(id, 6.1);
            let hue = g.frac(bits);
            let tone = g.sum(0.36, &[(id, 0.2), (grain, 0.06)]);
            let grey = g.scol(tone, [1.0, 0.97, 0.92]);
            let warm = g.scol(tone, [1.05, 0.92, 0.8]);
            let cool = lt(g, hue, 0.6);
            let stone = g.mixc(warm, grey, cool);
            let f = g.sum(0.78, &[(dome, 0.22)]);
            let stone = g.tint(stone, f);
            let f = g.one_minus(chips, 0.2);
            let stone = g.tint(stone, f);
            let wide = g.ss(inside, 0.03, 0.14);
            let joint = g.inv(wide);
            let n9 = g.noise(9, 3, 269);
            let mossy = g.ss(n9, 0.45, 0.65);
            let moss = g.mulv(joint, mossy);
            let dirt = g.ramp(moss, [0.14, 0.12, 0.1], [0.16, 0.24, 0.07]);
            let c = g.mixc(stone, dirt, joint);
            let h = g.sum(0.3, &[(dome, 0.45), (chips, -0.05), (grain, 0.02), (moss, 0.04)]);
            let r = g.sum(0.82, &[(dome, -0.17), (chips, 0.1), (joint, 0.1)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Dirt => {
            // Earth: damp clods and dry crumbs, small stones in earth tones, and roots.
            let clod = g.noise(10, 5, 269);
            let n3 = g.noise(3, 4, 270);
            let damp = g.ss(n3, 0.45, 0.75);
            let crumb = g.noise(128, 2, 272);
            let (inside, id) = stones(g, 34, 271, None);
            let a = g.ss(inside, 0.1, 0.6);
            let big = g.gt(id, 0.88);
            let pebble = g.mulv(a, big);
            let rl = g.lines(9, 0.35, 274, I, None);
            let line = stripe(g, rl, 0.035);
            let n4 = g.noise(4, 2, 276);
            let gate = g.ss(n4, 0.55, 0.7);
            let root = g.mulv(line, gate);
            let dry = g.ramp(clod, [0.4, 0.31, 0.21], [0.3, 0.22, 0.14]);
            let wet = g.col([0.2, 0.14, 0.09]);
            let k = g.mul(damp, 0.7);
            let soil = g.mixc(dry, wet, k);
            let f = g.sum(0.9, &[(crumb, 0.12)]);
            let soil = g.tint(soil, f);
            // Stones dusted with the same earth, so they sit in it rather than on it.
            let t = g.sum(-0.88 * 8.0, &[(id, 8.0)]);
            let rock = g.ramp(t, [0.3, 0.26, 0.21], [0.24, 0.22, 0.19]);
            let third = g.k(0.3);
            let rock = g.mixc(rock, dry, third);
            let c = g.mixc(soil, rock, pebble);
            let roots = g.col([0.3, 0.22, 0.14]);
            let k = g.mul(root, 0.8);
            let c = g.mixc(c, roots, k);
            let h = g.sum(0.5 - 0.1 - 0.02, &[(clod, 0.2), (pebble, 0.08), (root, 0.03), (crumb, 0.04)]);
            let r = g.sum(0.95, &[(damp, -0.25)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Sand => {
            // Beach sand: wind ripples with darker mineral grains settled in the troughs, fine
            // grain, and a scatter of pale shell fragments.
            let n4 = g.noise(4, 3, 273);
            let shift = g.mul(n4, 3.0);
            let ripple = g.waves(false, 0.0, 22.0, Some(shift));
            let g200 = g.noise(200, 1, 275);
            let g90 = g.noise(90, 2, 276);
            let grain = g.sum(0.0, &[(g200, 0.6), (g90, 0.4)]);
            let trough = g.ss(ripple, 0.2, 0.0);
            let n160 = g.noise(160, 1, 277);
            let speck = g.ss(n160, 0.55, 0.75);
            let n5 = g.noise(5, 3, 279);
            let dark = g.mulv(trough, speck);
            let dark = g.mulv(dark, n5);
            let n70 = g.noise(70, 1, 278);
            let shell = g.ss(n70, 0.9, 0.95);
            let f = g.sum(0.9, &[(ripple, 0.08), (grain, 0.1)]);
            let c = g.scol(f, [0.8, 0.69, 0.5]);
            let mineral = g.col([0.4, 0.34, 0.28]);
            let k = g.mul(dark, 0.5);
            let c = g.mixc(c, mineral, k);
            let pale = g.col([0.94, 0.9, 0.84]);
            let c = g.mixc(c, pale, shell);
            let h = g.sum(0.5 - 0.03, &[(ripple, 0.06), (grain, 0.02), (shell, 0.01)]);
            let r = g.sum(0.93, &[(shell, -0.2)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Gravel => {
            // Round pebbles of two sizes and mixed colours, dark grit between.
            let pebble = |g: &mut G, n: i32, seed: u32, shift: Option<f32>| {
                let shift = shift.map(|s| (g.k(s), g.k(s)));
                let (f1, _, id) = g.cells(n, seed, shift);
                let r = g.sum(0.4, &[(id, 0.14)]);
                let wob = g.noise(32, 2, seed + 3);
                let wobble = g.sum(1.0 - 0.06, &[(wob, 0.12)]);
                let reach = g.mulv(r, wobble);
                let inv = g.pow(reach, -1.0);
                let d = g.mulv(f1, inv);
                let d2 = g.mulv(d, d);
                let left = g.sum(1.0, &[(d2, -1.0)]);
                let left = g.max_k(left, 0.0);
                (g.pow(left, 0.5), id)
            };
            let (a, ia) = pebble(g, 12, 277, None);
            let (b, ib) = pebble(g, 26, 278, Some(0.37));
            let first = g.gt(a, 0.0);
            let round = g.lerp(b, a, first);
            let id = g.lerp(ib, ia, first);
            // Flat-topped, as river gravel is, in greys, beiges and browns.
            let flat = g.pow(round, 0.4);
            let bits = g.mul(id, 7.3);
            let hue = g.frac(bits);
            let brown = g.col([0.45, 0.36, 0.28]);
            let beige = g.col([0.62, 0.55, 0.45]);
            let grey = g.col([0.52, 0.51, 0.5]);
            let (l75, l45) = (lt(g, hue, 0.75), lt(g, hue, 0.45));
            let base = g.mixc(brown, beige, l75);
            let base = g.mixc(base, grey, l45);
            let n64 = g.noise(64, 2, 279);
            let f = g.sum(0.65, &[(id, 0.5)]);
            let f2 = g.sum(0.92, &[(n64, 0.12)]);
            let stone = g.tint(base, f);
            let stone = g.tint(stone, f2);
            let lit = g.sum(0.85, &[(flat, 0.15)]);
            let stone = g.tint(stone, lit);
            let n96 = g.noise(96, 2, 280);
            let f = g.sum(0.8, &[(n96, 0.5)]);
            let dark = g.col([0.1, 0.09, 0.08]);
            let grit = g.tint(dark, f);
            let cover = g.ss(round, 0.0, 0.2);
            let c = g.mixc(grit, stone, cover);
            let h = g.sum(0.38, &[(flat, 0.18)]);
            let r = g.sum(0.8, &[(flat, -0.1)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Snow => {
            // Wind-packed snow: soft drifts with a crust, ripples where the wind ran over it,
            // blue in the hollows, and a sparkle of crystals.
            let drift = g.noise(4, 5, 279);
            let n3 = g.noise(3, 3, 280);
            let shift = g.mul(n3, 2.0);
            let wind = g.waves(false, 0.0, 14.0, Some(shift));
            let high = g.ss(drift, 0.4, 0.7);
            let ripple = g.mulv(wind, high);
            let crust = g.noise(48, 3, 282);
            let n200 = g.noise(200, 1, 281);
            let sparkle = g.ss(n200, 0.93, 0.97);
            let t = g.sum(0.0, &[(drift, 0.7), (crust, 0.3)]);
            let c = g.ramp(t, [0.74, 0.8, 0.9], [0.95, 0.96, 0.98]);
            let white = g.col([1.0, 1.0, 1.0]);
            let c = g.mixc(c, white, sparkle);
            let h = g.sum(0.5 - 0.07 - 0.0075, &[(drift, 0.14), (ripple, 0.03), (crust, 0.015)]);
            let r = g.sum(0.62 - 0.05, &[(sparkle, -0.45), (crust, 0.1)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Ice => {
            // Lake ice: clear and blue in depth, deep cracks with white fractures, streams of
            // trapped bubbles, frost settling in patches, and fine skate scratches.
            let (_, gap, _) = g.cells(5, 283, None);
            let n32 = g.noise(32, 2, 285);
            let edge = g.sum(0.0, &[(gap, 1.0), (n32, 0.02)]);
            let crack = g.ss(edge, 0.04, 0.0);
            let n48 = g.noise(48, 1, 287);
            let seeds = g.ss(n48, 0.85, 0.9);
            let bl = g.lines(6, 0.2, 288, [1.0, 0.0, 1.0, 1.0], None);
            let stream = g.ss(bl, 0.4, 0.7);
            let bubbles = g.mulv(seeds, stream);
            let depth = g.noise(4, 4, 289);
            let n6 = g.noise(6, 4, 290);
            let patch = g.ss(n6, 0.6, 0.8);
            let n120 = g.noise(120, 1, 291);
            let fine = g.sum(0.6, &[(n120, 0.4)]);
            let frost = g.mulv(patch, fine);
            let sl = g.lines(15, 0.1, 292, [1.0, 0.0, 2.0, 1.0], None);
            let line = stripe(g, sl, 0.01);
            let n10 = g.noise(10, 2, 293);
            let gate = g.ss(n10, 0.55, 0.75);
            let scratch = g.mulv(line, gate);
            let water = g.ramp(depth, [0.4, 0.58, 0.7], [0.75, 0.86, 0.92]);
            let pale = g.col([0.93, 0.96, 0.98]);
            let (a, b, c, d) = (g.mul(crack, 0.8), g.mul(bubbles, 0.6), g.mul(frost, 0.8), g.mul(scratch, 0.4));
            let k = g.max_v(a, b);
            let k = g.max_v(k, c);
            let k = g.max_v(k, d);
            let col = g.mixc(water, pale, k);
            let h = g.sum(0.5, &[(crack, -0.02), (frost, 0.01), (scratch, -0.004)]);
            let r = g.sum(0.04, &[(crack, 0.3), (frost, 0.55), (scratch, 0.15)]);
            let m = g.k(0.0);
            Tex { c: col, h, r, m }
        }
        _ => return None,
    })
}
