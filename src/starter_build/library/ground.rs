//! Ground: dry and wet dirt, mud, clay soil, cooled lava and ash. They're told apart by colour,
//! how wet they are (wet ground is darker and shinier), and how lumpy, cracked or powdery.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::materials::{AGES, SOIL, Weathering, look};

/// Round stones or crumbs `n` across, kept in the cells above `keep` (0 keeps all, nearer 1
/// keeps few): 1 at the middle of each, 0 outside.
fn stones(g: &mut G, n: i32, seed: u32, keep: f32) -> V {
    let (near, _, id) = g.cells(n, seed, None);
    let some = g.gt(id, keep);
    let round = g.ss(near, 0.75, 0.35);
    g.mulv(round, some)
}

/// A network of cracks, 1 along a crack and 0 away from it, `n` cells across.
fn cracks(g: &mut G, n: i32, seed: u32, width: f32) -> V {
    let (_, gap, _) = g.cells(n, seed, None);
    let wob = g.noise(40, 2, seed + 1);
    let edge = g.sum(0.0, &[(gap, 1.0), (wob, 0.02)]);
    g.ss(edge, width, 0.0)
}

fn dry_dirt(g: &mut G) -> Made {
    // Dry earth: crumbly clods in dusty browns, a fine grit, a few small stones, and cracks
    // where it has shrunk.
    let clod = g.noise(9, 5, 901);
    let crumb = g.noise(140, 2, 902);
    let patch = g.noise(5, 3, 903);
    let dust = g.ss(patch, 0.5, 0.8);
    let pebble = stones(g, 38, 904, 0.85);
    let crack = cracks(g, 7, 905, 0.04);
    let soil = g.ramp(clod, [0.4, 0.31, 0.21], [0.62, 0.5, 0.36]);
    let pale = g.col([0.7, 0.62, 0.5]);
    let k = g.mul(dust, 0.4);
    let soil = g.mixc(soil, pale, k);
    let stone = g.col([0.5, 0.46, 0.4]);
    let k = g.mul(pebble, 0.6);
    let soil = g.mixc(soil, stone, k);
    let f = g.sum(0.92, &[(crumb, 0.16), (crack, -0.55)]);
    let c = g.tint(soil, f);
    let h = g.sum(0.5, &[(clod, 0.09), (crumb, 0.02), (pebble, 0.03), (crack, -0.07)]);
    let r = g.sum(0.86, &[(crumb, 0.08), (dust, 0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.97, 0.95, 0.92], dull: 0.05, fade: 0.2, film: Some(SOIL), reach: 0.4, patches: 5, grime: 0.3, polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn wet_dirt(g: &mut G) -> Made {
    // The same earth soaked: dark, clods slumped and shining in places, small stones wet and
    // glossy.
    let clod = g.noise(7, 5, 911);
    let crumb = g.noise(120, 2, 912);
    let pebble = stones(g, 38, 913, 0.85);
    let sheen = g.noise(7, 4, 914);
    let shine = g.ss(sheen, 0.5, 0.75);
    let soil = g.ramp(clod, [0.15, 0.11, 0.075], [0.3, 0.23, 0.16]);
    let stone = g.col([0.3, 0.27, 0.24]);
    let k = g.mul(pebble, 0.6);
    let soil = g.mixc(soil, stone, k);
    let f = g.sum(0.92, &[(crumb, 0.14)]);
    let c = g.tint(soil, f);
    let h = g.sum(0.5, &[(clod, 0.1), (crumb, 0.012), (pebble, 0.03)]);
    let r = g.sum(0.6, &[(crumb, 0.1), (shine, -0.42), (pebble, -0.15)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.93, 0.9], dull: 0.15, fade: 0.1, film: Some(look([0.26, 0.2, 0.14], 0.85, 0.0)), reach: 0.4, patches: 5, grime: 0.3, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn mud(g: &mut G) -> Made {
    // Thick mud: smooth and slick, a warm brown, slumped in wide ridges and lumps, with wet
    // hollows shining like glass.
    let slump = g.noise(3, 4, 921);
    let ridge = g.lines(5, 0.7, 922, [1.0, 1.0, 1.0, 2.0], None);
    let lump = g.noise(14, 4, 923);
    let body = g.sum(0.0, &[(slump, 0.6), (ridge, 0.4), (lump, 0.15)]);
    let hollow = g.sum(0.0, &[(slump, 1.0), (lump, -0.3)]);
    let wet = g.ss(hollow, 0.5, 0.35);
    let grit = stones(g, 60, 924, 0.93);
    let soil = g.ramp(body, [0.17, 0.1, 0.06], [0.37, 0.25, 0.15]);
    let sky = g.col([0.55, 0.5, 0.45]);
    let k = g.mul(wet, 0.3);
    let c = g.mixc(soil, sky, k);
    let stone = g.col([0.38, 0.34, 0.3]);
    let k = g.mul(grit, 0.6);
    let c = g.mixc(c, stone, k);
    let h = g.sum(0.5, &[(body, 0.12), (wet, -0.02), (grit, 0.012)]);
    let r = g.sum(0.4, &[(wet, -0.34), (lump, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.97, 0.93, 0.88], dull: 0.3, fade: 0.2, film: Some(look([0.4, 0.3, 0.2], 0.9, 0.0)), reach: 0.7, patches: 4, grime: 0.2, polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn clay_soil(g: &mut G) -> Made {
    // Red-orange clay: firm and fine-grained, compacted into smooth lumps with a shrinkage
    // crack network and a thin dry dust on the high places.
    let lump = g.noise(7, 5, 931);
    let grain = g.noise(200, 1, 932);
    let patch = g.noise(6, 4, 933);
    let dust = g.ss(patch, 0.55, 0.85);
    let crack = cracks(g, 9, 934, 0.03);
    let clay = g.ramp(lump, [0.5, 0.26, 0.14], [0.7, 0.4, 0.22]);
    let pale = g.col([0.78, 0.55, 0.4]);
    let k = g.mul(dust, 0.4);
    let clay = g.mixc(clay, pale, k);
    let f = g.sum(0.94, &[(grain, 0.08), (crack, -0.5)]);
    let c = g.tint(clay, f);
    let h = g.sum(0.5, &[(lump, 0.06), (grain, 0.006), (crack, -0.06)]);
    let r = g.sum(0.7, &[(grain, 0.06), (dust, 0.15), (lump, -0.12)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.97, 0.94, 0.9], dull: 0.1, fade: 0.2, film: Some(look([0.62, 0.45, 0.32], 0.92, 0.0)), reach: 0.5, patches: 5, grime: 0.3, polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn lava(g: &mut G) -> Made {
    // Cooled crust in black plates, rough and ropey, split by cracks that still glow: orange
    // in the cracks, going yellow-white where they're widest, and glowing there: brightest in
    // the wide hot cracks, fainter in the fine ones.
    let (_, gap, id) = g.cells(6, 941, None);
    let wob = g.noise(30, 3, 942);
    let wide = g.sum(0.0, &[(gap, 1.0), (wob, 0.03)]);
    let glow = g.ss(wide, 0.09, 0.0);
    let hot = g.ss(wide, 0.035, 0.0);
    let (_, gap2, _) = g.cells(14, 943, None);
    let fine = g.sum(0.0, &[(gap2, 1.0), (wob, 0.04)]);
    let thin = g.ss(fine, 0.05, 0.0);
    let away = g.ss(wide, 0.14, 0.05);
    let small = g.mulv(thin, away);
    let rope = g.lines(14, 0.6, 944, [1.0, 1.0, 1.0, 2.0], None);
    let crust = g.noise(10, 5, 945);
    let plate = g.noise(120, 2, 946);
    let body = g.sum(0.0, &[(crust, 0.6), (rope, 0.25), (plate, 0.2)]);
    let char = g.ramp(body, [0.045, 0.04, 0.04], [0.2, 0.18, 0.17]);
    let heat = g.noise(8, 3, 947);
    let ember = g.ramp(heat, [0.75, 0.12, 0.02], [1.0, 0.5, 0.08]);
    let yellow = g.col([1.0, 0.85, 0.35]);
    let ember = g.mixc(ember, yellow, hot);
    let small_glow = g.mul(small, 0.8);
    let lit = g.max_v(glow, small_glow);
    let c = g.mixc(char, ember, lit);
    let plateh = g.sum(0.0, &[(id, 0.03), (body, 0.07)]);
    let h = g.sum(0.5, &[(plateh, 1.0), (glow, -0.06), (small, -0.03)]);
    let r = g.sum(0.9, &[(glow, -0.5), (plate, 0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.93, 0.92], dull: 0.05, fade: 0.0, film: Some(look([0.38, 0.37, 0.36], 0.95, 0.0)), reach: 0.5, patches: 5, grime: 0.2, polish: 0.0, chips: 20, ..AGES };
    let shine = g.sum(0.0, &[(lit, 0.85), (hot, 0.15)]);
    Made { fx: super::Fx { glow: Some(shine), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

fn ash(g: &mut G) -> Made {
    // Soft grey ash: fine powder drifted into low dunes, paler flakes, and a scatter of
    // charred black bits.
    let drift = g.noise(4, 4, 951);
    let ripple = g.lines(10, 0.5, 952, [1.0, 1.0, 1.0, 2.0], None);
    let powder = g.noise(220, 2, 953);
    let coal = stones(g, 40, 954, 0.94);
    let flake = g.noise(60, 2, 955);
    let pale = g.ss(flake, 0.65, 0.85);
    let base = g.ramp(drift, [0.27, 0.265, 0.26], [0.5, 0.49, 0.47]);
    let white = g.col([0.7, 0.7, 0.68]);
    let k = g.mul(pale, 0.5);
    let c = g.mixc(base, white, k);
    let black = g.col([0.07, 0.065, 0.06]);
    let k = g.mul(coal, 0.8);
    let c = g.mixc(c, black, k);
    let f = g.sum(0.94, &[(powder, 0.1)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(drift, 0.05), (ripple, 0.025), (powder, 0.008), (coal, 0.008)]);
    let r = g.sum(0.93, &[(powder, 0.05), (coal, -0.2)]);
    let m = g.k(0.0);
    let ages = Weathering { dull: 0.0, fade: 0.2, film: Some(look([0.5, 0.5, 0.48], 0.95, 0.0)), reach: 0.5, patches: 5, grime: 0.3, polish: 0.0, flatten: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const D: &[&str] = &["ground", "earth"];
    vec![
        Entry { slug: "ground-dry-dirt", name: "Dry dirt", group: "Ground", tags: D, build: dry_dirt },
        Entry { slug: "ground-wet-dirt", name: "Wet dirt", group: "Ground", tags: D, build: wet_dirt },
        Entry { slug: "ground-mud", name: "Mud", group: "Ground", tags: D, build: mud },
        Entry { slug: "ground-clay-soil", name: "Clay soil", group: "Ground", tags: D, build: clay_soil },
        Entry { slug: "ground-lava", name: "Lava", group: "Ground", tags: &["ground", "volcanic"], build: lava },
        Entry { slug: "ground-ash", name: "Volcanic ash", group: "Ground", tags: &["ground", "volcanic"], build: ash },
    ]
}
