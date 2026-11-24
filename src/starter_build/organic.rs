//! Wood, leather, cloth and the other things grown, woven or moulded, written as graphs: each
//! follows `materials::texel` line by line.

use super::dsl::{G, Tex, V};
use crate::graph::Node;
use crate::materials::Material;

const I: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const SWAP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// `a` where it's below `k`, as 1 or 0.
fn below(g: &mut G, a: V, k: f32) -> V {
    let over = g.gt(a, k);
    g.inv(over)
}

/// A dark line: 1 along the middle of a stripe, going to 0 `width` either side.
fn stripe(g: &mut G, lines: V, width: f32) -> V {
    let d = g.diff_k(lines, 0.5);
    g.ss(d, width, 0.0)
}

pub fn texel(g: &mut G, m: Material) -> Option<Tex> {
    Some(match m {
        Material::Wood => {
            // Flat-sawn: growth rings warped into long arcs, pores running with the grain, the
            // dark latewood a little lower and rougher, and colour drifting board to board.
            let a = g.noise(2, 4, 59);
            let b = g.noise(6, 3, 60);
            let warp = g.sum(0.0, &[(a, 0.7), (b, 0.12)]);
            let shift = g.mul(warp, 6.0);
            let ring = g.waves(true, 20.0, 0.0, Some(shift));
            let rise = g.ss(ring, 0.6, 0.82);
            let fall = g.ss(ring, 0.9, 1.0);
            let notfall = g.inv(fall);
            let late = g.mulv(rise, notfall);
            let pores = g.lines(180, 0.15, 61, SWAP, None);
            let pore = g.ss(pores, 0.7, 0.85);
            let streak = g.noise(12, 2, 63);
            let early = g.ramp(streak, [0.66, 0.46, 0.27], [0.58, 0.38, 0.21]);
            let dark = g.col([0.43, 0.27, 0.14]);
            let k = g.mul(late, 0.6);
            let mixed = g.mixc(early, dark, k);
            let f = g.one_minus(pore, 0.2);
            let c = g.tint(mixed, f);
            let h = g.sum(0.5 - 0.005, &[(late, -0.025), (pore, -0.03), (streak, 0.01)]);
            let r = g.sum(0.5, &[(late, 0.12), (pore, 0.15)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Leather => {
            // Full-grain leather: a pebbled grain of small domes with creases between, larger
            // wrinkles where it flexes, pores, and smoother, lighter patches worn by hands.
            let (_, gap, id) = g.cells(56, 73, None);
            let pebble = g.ss(gap, 0.0, 0.45);
            let w = g.lines(9, 0.3, 74, [1.0, 0.0, 1.0, 1.0], None);
            let crease = stripe(g, w, 0.02);
            let n5 = g.noise(5, 3, 75);
            let wrinkle = g.mulv(crease, n5);
            let n160 = g.noise(160, 1, 76);
            let pores = g.ss(n160, 0.82, 0.9);
            let n4 = g.noise(4, 4, 77);
            let wear = g.ss(n4, 0.55, 0.8);
            let tone = g.noise(4, 3, 79);
            let base = g.ramp(tone, [0.42, 0.24, 0.14], [0.3, 0.16, 0.09]);
            let f = g.sum(0.86, &[(pebble, 0.14), (id, 0.04), (wrinkle, -0.25), (pores, -0.1)]);
            let c1 = g.tint(base, f);
            let pale = g.col([0.52, 0.33, 0.2]);
            let k = g.mul(wear, 0.4);
            let c = g.mixc(c1, pale, k);
            let keep = g.one_minus(wear, 0.6);
            let dome = g.mulv(pebble, keep);
            let h = g.sum(0.5, &[(dome, 0.035), (wrinkle, -0.04), (pores, -0.01)]);
            let r = g.sum(0.58 + 0.12, &[(pebble, -0.12), (wrinkle, 0.1), (wear, -0.2)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Fabric => {
            // Denim: a 2/1 twill of indigo warp over pale weft, each thread its own shade,
            // fibres along the threads and a little fuzz.
            let tw = g.put(Node::Twill { count: 128, over: 2, under: 1, flip: false, seed: 107 }, &[]);
            let (up, round, thread) = ((tw, 0), (tw, 1), (tw, 2));
            let fibre = g.noise(256, 1, 109);
            let fuzz = g.noise(128, 2, 111);
            let n4 = g.noise(4, 4, 113);
            // Faded where it's worn, as denim goes.
            let fade = g.ss(n4, 0.45, 0.85);
            let t = g.sum(0.0, &[(thread, 0.6), (fibre, 0.4)]);
            let deep = g.ramp(t, [0.13, 0.19, 0.34], [0.2, 0.27, 0.43]);
            let washed = g.col([0.42, 0.5, 0.62]);
            let k = g.mul(fade, 0.6);
            let indigo = g.mixc(deep, washed, k);
            let weft = g.ramp(thread, [0.66, 0.66, 0.62], [0.56, 0.56, 0.54]);
            let quarter = g.k(0.25);
            let weft = g.mixc(weft, indigo, quarter);
            let thread_colour = g.mixc(weft, indigo, up);
            let f1 = g.sum(0.8, &[(round, 0.2)]);
            let f2 = g.sum(0.93, &[(fuzz, 0.07)]);
            let c = g.tint(thread_colour, f1);
            let c = g.tint(c, f2);
            let h = g.sum(0.5 - 0.035 - 0.0075, &[(round, 0.07), (fibre, 0.015)]);
            let r = g.sum(0.85, &[(fuzz, 0.1)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Rubber => {
            // Moulded rubber: a fine stipple, dusty where it's rough and rubbed smooth where it
            // wears.
            let stipple = g.noise(160, 1, 103);
            let wear = g.noise(5, 4, 104);
            let n12 = g.noise(12, 3, 105);
            let patch = g.ss(n12, 0.55, 0.8);
            let clean = g.inv(wear);
            let dust = g.mulv(patch, clean);
            let rubbed = g.ss(wear, 0.6, 0.8);
            let tone = g.sum(0.075, &[(stipple, 0.02), (dust, 0.08)]);
            let c = g.scol(tone, [1.0, 1.0, 1.02]);
            let keep = g.inv(rubbed);
            let lift = g.sum(-0.5, &[(stipple, 1.0)]);
            let bump = g.mulv(lift, keep);
            let h = g.sum(0.5, &[(bump, 0.02)]);
            let r = g.sum(0.72, &[(dust, 0.15), (rubbed, -0.25)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Moss => {
            // Cushion moss: domed clumps of fine fronds, dark in the gaps, the tips catching the
            // light yellow-green, and a few brown dried patches.
            let nx = g.noise(8, 3, 95);
            let ny = g.noise(8, 3, 96);
            let sx = g.mul(nx, 0.06);
            let sy = g.mul(ny, 0.06);
            let (f1, _, id) = g.cells(10, 97, Some((sx, sy)));
            let lump = g.noise(24, 3, 98);
            let round = g.ss(f1, 0.75, 0.15);
            let size = g.sum(0.7, &[(id, 0.3)]);
            let clump = g.mulv(round, size);
            let sum = g.sum(0.0, &[(clump, 0.7 * 0.7 / 0.7), (lump, 0.3)]);
            let dome = g.min_k(sum, 1.0);
            let f96 = g.noise(96, 2, 101);
            let f200 = g.noise(200, 1, 102);
            let fronds = g.sum(0.0, &[(f96, 0.6), (f200, 0.4)]);
            let top = g.ss(fronds, 0.6, 0.85);
            let tips = g.mulv(top, dome);
            let n5 = g.noise(5, 3, 103);
            let dry = g.ss(n5, 0.62, 0.8);
            let t = g.sum(0.0, &[(dome, 0.7), (fronds, 0.3)]);
            let green = g.ramp(t, [0.06, 0.12, 0.03], [0.28, 0.42, 0.08]);
            let bright = g.col([0.55, 0.62, 0.2]);
            let k = g.mul(tips, 0.6);
            let c = g.mixc(green, bright, k);
            let brown = g.col([0.4, 0.3, 0.14]);
            let k = g.mul(dry, 0.6);
            let c = g.mixc(c, brown, k);
            let h = g.sum(0.3, &[(dome, 0.45), (fronds, 0.06)]);
            let r = g.sum(0.9 + 0.05, &[(tips, -0.05)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Bark => {
            // Oak-like bark: deep furrows wandering up the trunk between ridged plates cracked
            // across, with pale lichen and moss in the hollows.
            let furrow = g.lines(9, 0.25, 299, SWAP, None);
            let ridge = g.ss(furrow, 0.25, 0.8);
            let (_, gap, _) = g.cells(14, 301, None);
            let seam = g.ss(gap, 0.02, 0.0);
            let seam = g.mulv(seam, ridge);
            let crack = g.mul(seam, 0.25);
            let grain = g.lines(90, 0.15, 302, SWAP, None);
            let n9 = g.noise(9, 4, 304);
            let patch = g.ss(n9, 0.66, 0.74);
            let n48 = g.noise(48, 2, 305);
            let lichen = g.mulv(patch, ridge);
            let lichen = g.mulv(lichen, n48);
            let n5 = g.noise(5, 3, 306);
            let wet = g.ss(n5, 0.5, 0.7);
            let hollow = g.inv(ridge);
            let moss = g.mulv(wet, hollow);
            let t = g.sum(0.0, &[(ridge, 0.8), (grain, 0.2)]);
            let wood = g.ramp(t, [0.1, 0.07, 0.05], [0.4, 0.31, 0.23]);
            let f = g.one_minus(crack, 0.5);
            let wood = g.tint(wood, f);
            let pale = g.col([0.6, 0.62, 0.5]);
            let k = g.mul(lichen, 0.7);
            let c = g.mixc(wood, pale, k);
            let green = g.col([0.2, 0.28, 0.08]);
            let k = g.mul(moss, 0.7);
            let c = g.mixc(c, green, k);
            let h = g.sum(0.2, &[(ridge, 0.55), (grain, 0.04), (crack, -0.15), (lichen, 0.03)]);
            let r = g.k(0.92);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Grass => {
            // Lawn seen from above: dense blades of varied greens, yellow tips, clumps, and
            // soil showing between. Blades lying three ways, wandering, each way in its own
            // patches, so it reads as turf rather than a weave.
            let up = g.lines(300, 0.08, 303, SWAP, None);
            let lean = g.lines(220, 0.08, 311, [0.0, 1.0, 1.0, 1.0], None);
            let other = g.lines(220, 0.08, 308, [0.0, 1.0, 1.0, -1.0], None);
            let length = g.noise(40, 2, 304);
            let clump = g.noise(10, 4, 305);
            let n3 = g.noise(3, 4, 307);
            let dry = g.ss(n3, 0.55, 0.85);
            let n24a = g.noise(24, 3, 309);
            let a = g.ss(n24a, 0.35, 0.65);
            let n24b = g.noise(24, 3, 312);
            let b = g.ss(n24b, 0.35, 0.65);
            let blades = g.lerp(up, lean, a);
            let b7 = g.mul(b, 0.7);
            let blades = g.lerp(blades, other, b7);
            let n110 = g.noise(110, 2, 310);
            let s = g.ss(n110, 0.2, 0.6);
            let short = g.sum(0.45, &[(s, 0.55)]);
            let size = g.sum(0.55, &[(length, 0.3), (clump, 0.35)]);
            let blade = g.mulv(blades, short);
            let blade = g.mulv(blade, size);
            let tip = g.ss(blade, 0.75, 0.95);
            let green = g.ramp(blade, [0.12, 0.24, 0.05], [0.34, 0.5, 0.12]);
            let straw = g.col([0.62, 0.62, 0.3]);
            let k = g.sum(0.0, &[(tip, 0.5), (dry, 0.4)]);
            let green = g.mixc(green, straw, k);
            let soil = g.col([0.17, 0.13, 0.08]);
            let cover = g.ss(blade, 0.12, 0.32);
            let c = g.mixc(soil, green, cover);
            let h = g.sum(0.35, &[(blade, 0.35)]);
            let r = g.sum(0.82 + 0.1, &[(blade, -0.1)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Skin => {
            // Skin: pores, fine creases, faint freckles and redness, veins showing blue-green
            // through in places. Pair it with Subsurface.
            let n140 = g.noise(140, 1, 309);
            let pores = g.ss(n140, 0.8, 0.92);
            let l = g.lines(40, 0.2, 310, [0.7, 0.3, 0.0, 1.0], None);
            let line = stripe(g, l, 0.03);
            let n6 = g.noise(6, 2, 312);
            let crease = g.mulv(line, n6);
            let blotch = g.noise(5, 4, 311);
            let n60 = g.noise(60, 2, 314);
            let spots = g.ss(n60, 0.86, 0.92);
            let n3 = g.noise(3, 2, 315);
            let where_ = g.ss(n3, 0.4, 0.7);
            let freckle = g.mulv(spots, where_);
            let l = g.lines(3, 0.3, 316, I, None);
            let line = stripe(g, l, 0.03);
            let vein = g.mul(line, 0.12);
            let base = g.ramp(blotch, [0.82, 0.63, 0.53], [0.8, 0.55, 0.48]);
            let brown = g.col([0.62, 0.42, 0.32]);
            let k = g.mul(freckle, 0.6);
            let c = g.mixc(base, brown, k);
            let blue = g.col([0.6, 0.6, 0.62]);
            let c = g.mixc(c, blue, vein);
            let f = g.sum(1.0, &[(pores, -0.07), (crease, -0.08)]);
            let c = g.tint(c, f);
            let n24 = g.noise(24, 3, 313);
            let h = g.sum(0.5 - 0.0075, &[(pores, -0.02), (crease, -0.015), (n24, 0.015)]);
            let r = g.sum(0.48, &[(pores, 0.12), (crease, 0.08)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Bone => {
            // Old bone: ivory with a fine grain, porous in patches, hairline cracks and brown
            // staining that settles in them.
            let grain = g.lines(60, 0.15, 315, I, None);
            let age = g.noise(4, 4, 317);
            let n5 = g.noise(5, 3, 318);
            let patch = g.ss(n5, 0.55, 0.8);
            let n120 = g.noise(120, 1, 319);
            let pit = g.ss(n120, 0.6, 0.85);
            let porous = g.mulv(patch, pit);
            let (_, gap, _) = g.cells(5, 320, None);
            let n40 = g.noise(40, 2, 321);
            let edge = g.sum(0.0, &[(gap, 1.0), (n40, 0.02)]);
            let crack = g.ss(edge, 0.012, 0.0);
            let n6 = g.noise(6, 4, 322);
            let stain = g.ss(n6, 0.5, 0.85);
            let t = g.sum(0.0, &[(age, 0.6), (grain, 0.15)]);
            let ivory = g.ramp(t, [0.9, 0.86, 0.76], [0.78, 0.7, 0.54]);
            let brown = g.col([0.45, 0.34, 0.22]);
            let k = g.sum(0.0, &[(stain, 0.45), (crack, 0.6)]);
            let c = g.mixc(ivory, brown, k);
            let f = g.one_minus(porous, 0.25);
            let c = g.tint(c, f);
            let h = g.sum(0.5 - 0.0075, &[(grain, 0.015), (porous, -0.03), (crack, -0.04)]);
            let r = g.sum(0.42, &[(age, 0.12), (porous, 0.2)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Plastic => {
            // Moulded plastic: a fine stippled finish from the mould, scuffs that dull it in
            // patches, small scratches, and the colour very slightly uneven.
            let stipple = g.noise(220, 1, 290);
            let n12 = g.noise(12, 4, 291);
            let scuff = g.ss(n12, 0.65, 0.9);
            let l = g.lines(11, 0.05, 292, [0.0, 1.0, 1.0, 2.0], None);
            let line = stripe(g, l, 0.01);
            let n12b = g.noise(12, 2, 294);
            let gate = g.ss(n12b, 0.6, 0.8);
            let scratch = g.mulv(line, gate);
            let n4 = g.noise(4, 2, 293);
            let even = g.sum(0.96, &[(n4, 0.04)]);
            let lift = g.sum(1.0, &[(scratch, 0.12), (scuff, 0.05)]);
            let f = g.mulv(even, lift);
            let red = g.col([0.8, 0.2, 0.15]);
            let c = g.tint(red, f);
            let h = g.sum(0.5 - 0.002, &[(stipple, 0.004), (scratch, -0.004)]);
            let r = g.sum(0.3, &[(stipple, 0.06), (scuff, 0.25), (scratch, 0.2)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::CarbonFibre => {
            // 2x2 twill carbon: tows passing over two and under two, each tow rounded across and
            // streaked with filaments along it, under a clear glossy resin.
            let tw = g.put(Node::Twill { count: 24, over: 2, under: 2, flip: true, seed: 296 }, &[]);
            let (step, along) = ((tw, 0), (tw, 3));
            // Filaments run along each tow.
            let f_up = g.lines(600, 0.0, 296, SWAP, None);
            let f_over = g.lines(600, 0.0, 297, I, None);
            let filaments = g.lerp(f_over, f_up, step);
            let weft = g.sum(0.05, &[(along, 0.045)]);
            let warp = g.sum(0.09, &[(along, 0.07)]);
            let tow = g.lerp(weft, warp, step);
            let shade = g.sum(-0.01, &[(tow, 1.0), (filaments, 0.02)]);
            let c = g.scol(shade, [1.0, 1.0, 1.06]);
            let h = g.sum(0.5 - 0.01, &[(along, 0.02)]);
            let n6 = g.noise(6, 3, 298);
            let r = g.sum(0.1, &[(n6, 0.05)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Ceramic => {
            // Glazed stoneware: a glossy glaze pooling darker where it's thick, flecks of iron
            // in the clay showing through, and a fine craze.
            let pool = g.noise(5, 4, 296);
            let (_, gap, _) = g.cells(20, 295, None);
            let net = g.ss(gap, 0.02, 0.0);
            let craze = g.mul(net, 0.45);
            let n90 = g.noise(90, 2, 298);
            let fleck = g.ss(n90, 0.88, 0.94);
            let thick = g.ss(pool, 0.5, 0.85);
            let glaze = g.ramp(thick, [0.9, 0.9, 0.86], [0.7, 0.76, 0.76]);
            let iron = g.col([0.35, 0.25, 0.18]);
            let k = g.mul(fleck, 0.7);
            let c = g.mixc(glaze, iron, k);
            let f = g.one_minus(craze, 0.15);
            let c = g.tint(c, f);
            let h = g.sum(0.5 - 0.005, &[(pool, 0.01), (craze, -0.01)]);
            let r = g.sum(0.07, &[(craze, 0.2), (fleck, 0.05)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        _ => return None,
    })
}

/// Used by the stone file too: `a` where it's below `k`.
pub fn lt(g: &mut G, a: V, k: f32) -> V {
    below(g, a, k)
}
