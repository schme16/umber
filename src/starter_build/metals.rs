//! The metals, written as graphs: each follows `materials::texel` line by line.

use super::dsl::{G, Tex};
use crate::materials::Material;

const I: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
/// The picture turned on its side: what `Vec2::new(p.y, p.x)` does.
const SWAP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// A metal: `base` colour, its roughness wandering by `wander` over smudges and fine scratches.
pub fn metal(g: &mut G, base: [f32; 3], rough: f32, wander: f32, seed: u32) -> Tex {
    // Broad smudges: the tone and roughness drift over the sheet.
    let smudge = g.noise(4, 4, seed);
    // Fingerprints and wipes: patches a little rougher, with a fine whorl in them.
    let n7 = g.noise(7, 3, seed + 3);
    let patch = g.ss(n7, 0.6, 0.85);
    let n90 = g.noise(90, 2, seed + 4);
    let whorl = g.sum(0.5, &[(n90, 0.5)]);
    let prints = g.mulv(patch, whorl);
    // Fine scratches lying four ways at odd angles, sparse, in short runs.
    let mut lines = Vec::new();
    for (turn, n, s) in [([1.0, 0.0, 1.0, 2.0], 13, seed + 7), ([0.0, 1.0, 2.0, -1.0], 11, seed + 11), ([1.0, 0.0, 3.0, 1.0], 9, seed + 15), ([0.0, 1.0, 1.0, -3.0], 7, seed + 17)] {
        let l = g.lines(n, 0.04, s, turn, None);
        let d = g.diff_k(l, 0.5);
        let line = g.ss(d, 0.01, 0.0);
        let nz = g.noise(16, 2, s + 1);
        let gate = g.ss(nz, 0.62, 0.8);
        let scratch = g.mulv(line, gate);
        lines.push((scratch, 1.0));
    }
    let total = g.sum(0.0, &lines);
    let scratches = g.min_k(total, 1.0);
    // The odd small dent.
    let (f1, _, id) = g.cells(12, seed + 19, None);
    let near = g.ss(f1, 0.12, 0.0);
    let big = g.gt(id, 0.9);
    let dent = g.mulv(near, big);
    let tone = g.sum(0.9, &[(smudge, 0.12), (prints, -0.04)]);
    let base = g.col(base);
    let c = g.tint(base, tone);
    let h = g.sum(0.5, &[(scratches, -0.008), (dent, -0.03)]);
    let r = g.sum(rough - wander, &[(smudge, wander * 2.0), (prints, 0.12), (scratches, 0.12)]);
    let m = g.k(1.0);
    Tex { c, h, r, m }
}

pub fn texel(g: &mut G, m: Material) -> Option<Tex> {
    Some(match m {
        Material::Steel => {
            // Rolled steel: faint mill streaks along the roll under the wear.
            let t = metal(g, [0.62, 0.63, 0.65], 0.35, 0.12, 11);
            let mill = g.lines(24, 0.02, 12, SWAP, None);
            let f = g.sum(0.96, &[(mill, 0.06)]);
            let c = g.tint(t.c, f);
            let r = g.sum(-0.03, &[(t.r, 1.0), (mill, 0.06)]);
            Tex { c, r, ..t }
        }
        Material::Gold => {
            // Polished gold: smoother than the rest, warm in the low spots.
            let t = metal(g, [1.0, 0.78, 0.34], 0.2, 0.06, 13);
            let n = g.noise(5, 3, 14);
            let low = g.ss(n, 0.6, 0.8);
            let warm = g.col([0.85, 0.55, 0.22]);
            let k = g.mul(low, 0.35);
            let c = g.mixc(t.c, warm, k);
            Tex { c, ..t }
        }
        Material::Brass => {
            let t = metal(g, [0.85, 0.68, 0.36], 0.32, 0.1, 17);
            // A little tarnish gathering in patches.
            let n = g.noise(3, 4, 19);
            let tarnish = g.ss(n, 0.55, 0.75);
            let dark = g.col([0.42, 0.36, 0.22]);
            let k = g.mul(tarnish, 0.6);
            let c = g.mixc(t.c, dark, k);
            let r = g.sum(0.0, &[(t.r, 1.0), (tarnish, 0.25)]);
            Tex { c, r, ..t }
        }
        Material::Copper => {
            let t = metal(g, [0.78, 0.42, 0.26], 0.3, 0.1, 23);
            // Green verdigris in the low spots.
            let n = g.noise(4, 5, 29);
            let v = g.ss(n, 0.62, 0.78);
            let green = g.col([0.36, 0.62, 0.5]);
            let c = g.mixc(t.c, green, v);
            let m = g.inv(v);
            let r = g.lerp_k(t.r, 0.85, v);
            let h = g.sum(0.0, &[(t.h, 1.0), (v, 0.03)]);
            Tex { c, h, r, m }
        }
        Material::BrushedSteel => {
            // Fine lines running one way at several widths, the odd deeper scratch across
            // them, and the brushing a little uneven over the sheet.
            let fine = g.lines(384, 0.006, 31, I, None);
            let mid = g.lines(96, 0.008, 33, I, None);
            let broad = g.noise(3, 3, 35);
            let l = g.sum(0.0, &[(fine, 0.55), (mid, 0.3), (broad, 0.15)]);
            let cross = g.lines(23, 0.05, 36, [1.0, 0.0, 1.0, 3.0], None);
            let d = g.diff_k(cross, 0.5);
            let line = g.ss(d, 0.01, 0.0);
            let n = g.noise(5, 3, 37);
            let gate = g.ss(n, 0.6, 0.75);
            let deep = g.mulv(line, gate);
            // shade, shade * 1.01, shade * 1.04
            let shade = g.sum(0.54, &[(l, 0.14), (deep, -0.06)]);
            let lit = g.mul(shade, 1.04);
            let c = g.ramp(lit, [0.0; 3], [1.0 / 1.04, 1.01 / 1.04, 1.0]);
            let h = g.sum(0.5 - 0.006, &[(l, 0.012), (deep, -0.02)]);
            let r = g.sum(0.26 - 0.05, &[(l, 0.16), (broad, 0.1), (deep, 0.15)]);
            let m = g.k(1.0);
            Tex { c, h, r, m }
        }
        Material::PaintedMetal => {
            // Industrial paint over steel: an orange-peel skin, small chips with a raised lip
            // of paint round them, and scratches through to the metal.
            let peel = g.noise(160, 1, 36);
            let a = g.noise(14, 5, 37);
            let b = g.noise(48, 2, 38);
            let field = g.sum(0.0, &[(a, 0.75), (b, 0.25)]);
            let chips = g.ss(field, 0.7, 0.74);
            let rim = g.ss(field, 0.66, 0.7);
            let not_chip = g.inv(chips);
            let lip = g.mulv(rim, not_chip);
            let cross = g.lines(31, 0.05, 39, [0.5, 0.5, -0.5, 1.0], None);
            let d = g.diff_k(cross, 0.5);
            let line = g.ss(d, 0.012, 0.0);
            let n = g.noise(6, 3, 40);
            let gate = g.ss(n, 0.55, 0.7);
            let scratch = g.mulv(line, gate);
            let both = g.sum(0.0, &[(chips, 1.0), (scratch, 1.0)]);
            let bare = g.min_k(both, 1.0);
            let n8 = g.noise(8, 3, 43);
            let tone = g.sum(0.93, &[(n8, 0.1)]);
            let paint = g.scol(tone, [0.16, 0.3, 0.44]);
            let steel = metal(g, [0.55, 0.56, 0.58], 0.4, 0.1, 41);
            let c = g.mixc(paint, steel.c, bare);
            let h = g.sum(0.52 - 0.004, &[(peel, 0.008), (lip, 0.015), (bare, -0.04)]);
            let coat = g.sum(0.38, &[(peel, 0.08)]);
            let r = g.lerp(coat, steel.r, bare);
            Tex { c, h, r, m: bare }
        }
        Material::Rust => {
            // Steel gone to rust: a dark crust, powdery orange blooms, flakes lifting at their
            // edges, and pits eaten into it.
            let crust = g.noise(4, 5, 47);
            let n10 = g.noise(10, 4, 48);
            let soft = g.ss(n10, 0.5, 0.8);
            let n64 = g.noise(64, 2, 49);
            let bloom = g.mulv(soft, n64);
            let (f1, gap, id) = g.cells(18, 50, None);
            let edge = g.ss(gap, 0.08, 0.0);
            let lifted_cell = g.gt(id, 0.6);
            let inside = g.ss(f1, 0.0, 0.35);
            let lifted = g.mulv(lifted_cell, inside);
            let n90 = g.noise(90, 2, 53);
            let pits = g.ss(n90, 0.8, 0.88);
            let dark = g.ramp(crust, [0.3, 0.13, 0.06], [0.16, 0.07, 0.04]);
            let orange = g.col([0.66, 0.34, 0.13]);
            let k = g.mul(bloom, 0.8);
            let mixed = g.mixc(dark, orange, k);
            let f = g.one_minus(pits, 0.35);
            let c = g.tint(mixed, f);
            let f = g.one_minus(edge, 0.25);
            let c = g.tint(c, f);
            let h = g.sum(0.5 - 0.025, &[(crust, 0.05), (lifted, 0.03), (bloom, 0.02), (edge, -0.04), (pits, -0.05)]);
            let r = g.sum(0.82, &[(bloom, 0.12)]);
            let m = g.k(0.0);
            Tex { c, h, r, m }
        }
        Material::Iron => {
            // Dark, sand-cast: a fine pitted skin, rougher than steel.
            let t = metal(g, [0.3, 0.3, 0.31], 0.62, 0.1, 211);
            let n = g.noise(64, 2, 213);
            let pits = g.ss(n, 0.7, 0.8);
            let f = g.one_minus(pits, 0.35);
            let c = g.tint(t.c, f);
            let h = g.sum(0.0, &[(t.h, 1.0), (pits, -0.04)]);
            let r = g.sum(0.0, &[(t.r, 1.0), (pits, 0.15)]);
            Tex { c, h, r, ..t }
        }
        Material::Aluminium => {
            // Satin aluminium: a soft sheen with a faint brushed grain and a pale oxide bloom.
            let t = metal(g, [0.8, 0.81, 0.83], 0.42, 0.08, 217);
            let grain = g.lines(220, 0.01, 218, I, None);
            let n = g.noise(4, 4, 216);
            let bloom = g.ss(n, 0.6, 0.85);
            let f = g.sum(0.97, &[(grain, 0.05)]);
            let brushed = g.tint(t.c, f);
            let oxide = g.col([0.76, 0.77, 0.78]);
            let k = g.mul(bloom, 0.5);
            let c = g.mixc(brushed, oxide, k);
            let r = g.sum(-0.025, &[(t.r, 1.0), (grain, 0.05), (bloom, 0.15)]);
            Tex { c, r, ..t }
        }
        Material::Chrome => {
            // Near-mirror, only smudges and the faintest wipe marks show.
            let t = metal(g, [0.88, 0.89, 0.9], 0.06, 0.03, 219);
            let wipe = g.lines(30, 0.2, 220, [1.0, 1.0, 0.0, 1.0], None);
            let n = g.noise(6, 3, 221);
            let smudge = g.ss(n, 0.5, 0.9);
            let r = g.sum(0.05, &[(smudge, 0.04), (wipe, 0.02)]);
            let h = g.k(0.5);
            Tex { h, r, ..t }
        }
        Material::Silver => {
            let t = metal(g, [0.95, 0.93, 0.88], 0.2, 0.06, 223);
            // Tarnish darkening in patches.
            let n = g.noise(3, 4, 227);
            let tarnish = g.ss(n, 0.55, 0.8);
            let dark = g.col([0.42, 0.38, 0.34]);
            let k = g.mul(tarnish, 0.55);
            let c = g.mixc(t.c, dark, k);
            let r = g.sum(0.0, &[(t.r, 1.0), (tarnish, 0.2)]);
            Tex { c, r, ..t }
        }
        Material::Galvanised => {
            // Zinc spangle: flat crystals with feathered edges, each catching the light a
            // little differently, dulled in patches by white rust.
            let (_, gap, id) = g.cells(18, 229, None);
            let edge = g.ss(gap, 0.03, 0.0);
            let feather = g.lines(120, 0.05, 230, I, None);
            let n = g.noise(5, 4, 234);
            let dull = g.ss(n, 0.6, 0.85);
            let shade = g.sum(0.64, &[(id, 0.09), (feather, 0.03), (edge, -0.015)]);
            let tinted = g.scol(shade, [0.97, 0.98, 1.0]);
            let zinc = g.col([0.72, 0.73, 0.72]);
            let k = g.mul(dull, 0.6);
            let c = g.mixc(tinted, zinc, k);
            let h = g.sum(0.5, &[(edge, -0.006)]);
            let r = g.sum(0.26 + 0.16, &[(id, -0.16), (feather, 0.04), (dull, 0.35)]);
            let m = g.one_minus(dull, 0.6);
            Tex { c, h, r, m }
        }
        Material::Corrugated => {
            // Ridges running down the sheet, painted, with rust bleeding down in streaks from
            // the top and gathering in the troughs.
            let ridge = g.waves(false, 16.0, 0.0, None);
            let run = g.lines(48, 0.01, 233, SWAP, None);
            let n3 = g.noise(3, 3, 235);
            let streak = g.mulv(run, n3);
            let n6 = g.noise(6, 4, 237);
            let field = g.sum(0.15, &[(streak, 0.6), (n6, 0.5), (ridge, -0.15)]);
            let rust = g.ss(field, 0.5, 0.8);
            let n30 = g.noise(30, 3, 238);
            let flake = g.ss(n30, 0.75, 0.8);
            let chips = g.mulv(flake, ridge);
            let tone = g.sum(0.85, &[(ridge, 0.2)]);
            let paint = g.scol(tone, [0.55, 0.57, 0.58]);
            let brown = g.col([0.42, 0.2, 0.08]);
            let rusty = g.mixc(paint, brown, rust);
            let bare = g.col([0.5, 0.5, 0.52]);
            let c = g.mixc(rusty, bare, chips);
            let h = g.sum(0.35, &[(ridge, 0.3), (chips, -0.01)]);
            let r = g.sum(0.5, &[(rust, 0.4), (chips, -0.15)]);
            Tex { c, h, r, m: chips }
        }
        _ => return None,
    })
}
