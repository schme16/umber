//! Liquids: waters of every sort, oil, slime, milk, tea and coffee. A liquid is smooth, so what
//! tells one from another is its colour, how much light it lets through, and the size and
//! busyness of its ripples.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Look, Weathering, look};

/// Ripples as a height about 0 (roughly -0.4..0.4): three sets of waves crossing at different
/// angles, each bent by noise so they wander and interfere like a real water surface. `cells`
/// is about how many ripples fit across.
fn ripples(g: &mut G, cells: i32, seed: u32) -> V {
    let s = (cells as f32 / 3.0).round().max(1.0);
    let dirs: [(f32, f32, f32); 3] = [(4.0, 1.0, 0.55), (3.0, 3.0, 0.35), (1.0, 4.0, 0.25)];
    let mut terms = Vec::new();
    for (k, (a, b, weight)) in dirs.iter().enumerate() {
        let bend = g.noise(4 + k as i32, 3, seed + k as u32);
        let shift = g.mul(bend, 2.6);
        let w = g.waves(false, a * s, b * s, Some(shift));
        terms.push((w, *weight));
    }
    g.sum(-0.6, &terms)
}

/// A dark line: 1 along the middle of a band of `v` at `centre`, going to 0 `width` either side.
fn band(g: &mut G, v: V, centre: f32, width: f32) -> V {
    let d = g.diff_k(v, centre);
    g.ss(d, width, 0.0)
}

/// Round bubbles `n` across, kept in cells above `keep` (0 keeps all, nearer 1 keeps few): a
/// dome that is 1 at their middle, and a ring round their edge.
fn bubbles(g: &mut G, n: i32, seed: u32, keep: f32) -> (V, V) {
    let (near, _, id) = g.cells(n, seed, None);
    let some = g.gt(id, keep);
    let d = g.ss(near, 0.8, 0.4);
    let inner = g.ss(near, 0.5, 0.2);
    let ring = g.sum(0.0, &[(d, 1.0), (inner, -1.0)]);
    let (dome, ring) = (g.mulv(d, some), g.mulv(ring, some));
    (dome, ring)
}

/// How a liquid ages: a film of scum creeping over it, a little grime, nothing to scratch.
fn ages(film: Look) -> Weathering {
    Weathering { dull: 0.1, grime: 0.2, film: Some(film), reach: 0.5, patches: 5, polish: 0.0, scuff: Some(film), ..AGES }
}

/// Water of a colour, deeper where the noise is and lighter on the ripples' crests: `pass` of
/// the light through it, with ripples `amp` high at `cells` across.
fn water(g: &mut G, shallow: [f32; 3], deep: [f32; 3], pass: f32, amp: f32, cells: i32, seed: u32) -> Made {
    let rip = ripples(g, cells, seed);
    let depth = g.noise(3, 3, seed + 3);
    let tone = g.sum(0.4, &[(depth, 0.6), (rip, 0.2)]);
    let c = g.ramp(tone, deep, shallow);
    let h = g.sum(0.5, &[(rip, amp)]);
    let r = g.sum(0.03, &[(rip, 0.03)]);
    let m = g.k(0.0);
    let t = g.sum(pass, &[(depth, -0.15), (rip, -0.08)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.4, 0.5, 0.35], 0.5, 0.0)) }
}

fn clear_water(g: &mut G) -> Made {
    water(g, [0.84, 0.94, 0.96], [0.62, 0.82, 0.9], 0.93, 0.14, 8, 601)
}

fn murky_water(g: &mut G) -> Made {
    let mut w = water(g, [0.46, 0.53, 0.4], [0.26, 0.34, 0.26], 0.5, 0.14, 8, 611);
    // Silt hanging in it.
    let n = g.noise(70, 2, 615);
    let silt = g.ss(n, 0.55, 0.85);
    let tan = g.col([0.52, 0.46, 0.33]);
    let k = g.mul(silt, 0.4);
    w.tex.c = g.mixc(w.tex.c, tan, k);
    w.trans = Some(g.sum(0.0, &[(w.trans.unwrap(), 1.0), (silt, -0.15)]));
    w
}

fn puddle(g: &mut G) -> Made {
    // Wet ground with water lying in its low places: the water is clear and flat with small
    // rings of ripple, the ground round it dark, damp and stony.
    let low = g.noise(3, 4, 621);
    let n9 = g.noise(9, 3, 622);
    let lake = g.sum(0.0, &[(low, 0.8), (n9, 0.2)]);
    let pool = g.ss(lake, 0.55, 0.6);
    let shore = g.ss(lake, 0.48, 0.55);
    let dry_side = g.inv(pool);
    let shore = g.mulv(shore, dry_side);
    let (_, gap, id) = g.cells(46, 623, None);
    let wide = g.mul(gap, 2.2);
    let inside = g.min_k(wide, 1.0);
    let big = g.gt(id, 0.8);
    let grit = g.noise(150, 2, 624);
    let stone = g.mulv(inside, big);
    let damp = g.ramp(grit, [0.2, 0.14, 0.09], [0.34, 0.26, 0.18]);
    let pebble = g.col([0.38, 0.35, 0.31]);
    let k = g.mul(stone, 0.7);
    let ground = g.mixc(damp, pebble, k);
    let soaked = g.col([0.12, 0.09, 0.07]);
    let k = g.mul(shore, 0.8);
    let ground = g.mixc(ground, soaked, k);
    let rip = ripples(g, 12, 625);
    let sheet = g.col([0.55, 0.64, 0.68]);
    let k = g.mul(pool, 0.7);
    let c = g.mixc(ground, sheet, k);
    let rise = g.sum(0.5, &[(stone, 0.05), (grit, 0.025)]);
    let flat = g.sum(0.46, &[(rip, 0.07)]);
    let h = g.lerp(rise, flat, pool);
    let dry = g.sum(0.55, &[(grit, 0.2)]);
    let wet = g.k(0.03);
    let r = g.lerp(dry, wet, pool);
    let m = g.k(0.0);
    let t = g.mul(pool, 0.7);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: Weathering { tone: [0.95, 0.93, 0.9], film: Some(look([0.3, 0.27, 0.22], 0.7, 0.0)), reach: 0.4, patches: 5, polish: 0.0, ..AGES } }
}

fn ocean(g: &mut G) -> Made {
    // Big swells with chop on them, deep blue-green, lighter on the crests, with foam torn off
    // the tops of the highest.
    let swell = ripples(g, 6, 631);
    let chop = ripples(g, 18, 634);
    let high = g.sum(0.0, &[(swell, 1.0), (chop, 0.5)]);
    let depth = g.noise(2, 3, 637);
    let tone = g.sum(0.3, &[(depth, 0.35), (high, 0.8)]);
    let c = g.ramp(tone, [0.01, 0.1, 0.22], [0.08, 0.42, 0.5]);
    let n = g.noise(50, 3, 638);
    let lifted = g.sum(-0.1, &[(high, 1.0), (n, 0.25)]);
    let streak = g.ss(n, 0.4, 0.62);
    let crest = g.ss(lifted, 0.36, 0.46);
    let foam = g.mulv(crest, streak);
    let white = g.col([0.93, 0.96, 0.96]);
    let k = g.mul(foam, 0.9);
    let c = g.mixc(c, white, k);
    let h = g.sum(0.5, &[(high, 0.3), (foam, 0.02)]);
    let r = g.sum(0.05, &[(foam, 0.5)]);
    let m = g.k(0.0);
    let t = g.sum(0.35, &[(depth, -0.1), (foam, -0.35)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.8, 0.85, 0.85], 0.7, 0.0)) }
}

fn lake(g: &mut G) -> Made {
    // Still, steel-grey blue: long low swells and a fine chop, bright with the sky.
    let swell = ripples(g, 6, 641);
    let fine = ripples(g, 24, 644);
    let depth = g.noise(2, 3, 647);
    let tone = g.sum(0.4, &[(depth, 0.3), (swell, 0.5), (fine, 0.1)]);
    let c = g.ramp(tone, [0.12, 0.27, 0.34], [0.42, 0.58, 0.64]);
    let h = g.sum(0.5, &[(swell, 0.1), (fine, 0.04)]);
    let r = g.k(0.02);
    let m = g.k(0.0);
    let t = g.sum(0.58, &[(depth, -0.2)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.35, 0.5, 0.3], 0.5, 0.0)) }
}

fn river(g: &mut G) -> Made {
    // Flowing along: long streaks in the current, white water where it runs over stones.
    let flow = g.one(Node::Streaks { scale: 10, stretch: 14.0, angle: 90.0, seed: 651 }, &[]);
    let flow2 = g.one(Node::Streaks { scale: 22, stretch: 20.0, angle: 90.0, seed: 652 }, &[]);
    let rip = g.sum(-0.9, &[(flow, 1.0), (flow2, 0.8)]);
    let n = g.noise(5, 4, 653);
    let stir = g.sum(0.0, &[(n, 1.0), (flow2, 0.35)]);
    let rapids = g.ss(stir, 0.8, 0.98);
    let depth = g.noise(3, 3, 654);
    let c = g.ramp(depth, [0.2, 0.3, 0.26], [0.34, 0.5, 0.46]);
    let silt = g.ss(flow, 0.55, 0.9);
    let pale = g.col([0.62, 0.7, 0.66]);
    let k = g.mul(silt, 0.4);
    let c = g.mixc(c, pale, k);
    let white = g.col([0.93, 0.96, 0.96]);
    let k = g.mul(rapids, 0.85);
    let c = g.mixc(c, white, k);
    let h = g.sum(0.5, &[(rip, 0.13), (rapids, 0.02)]);
    let r = g.sum(0.05, &[(rapids, 0.4)]);
    let m = g.k(0.0);
    let t = g.sum(0.55, &[(depth, -0.15), (rapids, -0.4)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.45, 0.55, 0.35], 0.5, 0.0)) }
}

fn pond(g: &mut G) -> Made {
    // Green, still water with scum and duckweed floating in patches.
    let mut w = water(g, [0.3, 0.42, 0.22], [0.1, 0.22, 0.12], 0.5, 0.05, 7, 661);
    let big = g.noise(4, 4, 664);
    let patch = g.ss(big, 0.5, 0.65);
    let (_, gap, id) = g.cells(40, 665, None);
    let wide = g.mul(gap, 2.5);
    let leaf = g.min_k(wide, 1.0);
    let leaf = g.ss(leaf, 0.1, 0.5);
    let some = g.gt(id, 0.3);
    let near = g.ss(big, 0.4, 0.55);
    let weed = g.mulv(leaf, some);
    let weed = g.mulv(weed, near);
    let grain = g.noise(30, 2, 666);
    let scum = g.ramp(grain, [0.45, 0.5, 0.2], [0.6, 0.66, 0.28]);
    let k = g.mul(patch, 0.75);
    let k2 = g.mul(weed, 0.95);
    let k = g.max_v(k, k2);
    w.tex.c = g.mixc(w.tex.c, scum, k);
    let cover = g.max_v(patch, weed);
    w.tex.h = g.sum(0.0, &[(w.tex.h, 1.0), (weed, 0.02), (patch, 0.008)]);
    w.tex.r = g.sum(0.03, &[(cover, 0.5)]);
    w.trans = Some(g.sum(0.0, &[(w.trans.unwrap(), 1.0), (cover, -0.45)]));
    w
}

fn muddy_water(g: &mut G) -> Made {
    // Thick brown: nearly opaque, a swirl of silt, a flat sheen.
    let rip = ripples(g, 6, 671);
    let swirl = g.noise(4, 5, 674);
    let tone = g.sum(0.2, &[(swirl, 0.7), (rip, 0.3)]);
    let c = g.ramp(tone, [0.34, 0.23, 0.13], [0.55, 0.4, 0.23]);
    let h = g.sum(0.5, &[(rip, 0.1)]);
    let r = g.sum(0.1, &[(swirl, 0.1)]);
    let m = g.k(0.0);
    let t = g.sum(0.12, &[(swirl, -0.1)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.4, 0.32, 0.2], 0.9, 0.0)) }
}

fn oil(g: &mut G) -> Made {
    // Dark, thick and glossy, barely rippling, with a brown warmth where it's thin.
    let rip = ripples(g, 4, 681);
    let thin = g.noise(3, 4, 684);
    let tone = g.sum(0.0, &[(thin, 1.0), (rip, 0.2)]);
    let c = g.ramp(tone, [0.1, 0.1, 0.09], [0.22, 0.16, 0.08]);
    let h = g.sum(0.5, &[(rip, 0.05)]);
    let r = g.k(0.04);
    let m = g.k(0.0);
    let t = g.sum(0.1, &[(thin, 0.12)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.15, 0.1, 0.06], 0.5, 0.0)) }
}

fn oil_slick(g: &mut G) -> Made {
    // A thin film on dark wet water: the pale rainbow of thin-film interference, in soft
    // swirled bands that come and go in patches.
    let rip = ripples(g, 6, 691);
    let a = g.noise(3, 3, 692);
    let b = g.noise(7, 2, 693);
    let t = g.sum(0.0, &[(a, 0.85), (b, 0.2)]);
    let patch = g.noise(2, 3, 694);
    let film = g.ss(patch, 0.4, 0.6);
    let depth = g.noise(3, 3, 695);
    let base = g.ramp(depth, [0.025, 0.035, 0.05], [0.07, 0.085, 0.1]);
    // The spectrum, one band after the other along the film's thickness, washed out a little.
    let hues: [(f32, [f32; 3]); 7] = [(0.2, [0.45, 0.25, 0.6]), (0.3, [0.25, 0.35, 0.7]), (0.4, [0.2, 0.6, 0.65]), (0.5, [0.3, 0.65, 0.35]), (0.6, [0.75, 0.7, 0.3]), (0.7, [0.8, 0.45, 0.25]), (0.8, [0.7, 0.25, 0.5])];
    let mut c = base;
    for (at, colour) in hues {
        let bd = band(g, t, at, 0.1);
        let k = g.mulv(bd, film);
        let k = g.mul(k, 0.5);
        let col = g.col(colour);
        c = g.mixc(c, col, k);
    }
    let h = g.sum(0.5, &[(rip, 0.08)]);
    let r = g.k(0.04);
    let m = g.k(0.0);
    let tr = g.sum(0.08, &[(film, -0.05)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(tr), ages: ages(look([0.1, 0.1, 0.1], 0.5, 0.0)) }
}

fn slime(g: &mut G) -> Made {
    // Glossy green ooze: thick blobby surface, slick highlights, and round bubbles trapped
    // in it, each with a bright rim.
    let blob = g.noise(4, 4, 701);
    let n12 = g.noise(12, 3, 702);
    let body = g.sum(0.0, &[(blob, 0.75), (n12, 0.25)]);
    let c = g.ramp(body, [0.22, 0.5, 0.08], [0.5, 0.82, 0.2]);
    let (dome, rim) = bubbles(g, 9, 703, 0.4);
    let bright = g.col([0.88, 0.98, 0.65]);
    let k = g.mul(rim, 0.8);
    let c = g.mixc(c, bright, k);
    let h = g.sum(0.5, &[(body, 0.1), (dome, 0.06)]);
    let r = g.sum(0.07, &[(dome, -0.03), (n12, 0.05)]);
    let m = g.k(0.0);
    let t = g.sum(0.4, &[(body, -0.2), (rim, 0.1)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: Weathering { tone: [0.9, 1.0, 0.8], dull: 0.3, film: Some(look([0.3, 0.4, 0.15], 0.8, 0.0)), reach: 0.6, patches: 5, polish: 0.0, ..AGES } }
}

fn milk(g: &mut G) -> Made {
    // Opaque white, soft ripples, a faint cream tone drifting through it.
    let rip = ripples(g, 6, 711);
    let cream = g.noise(3, 3, 714);
    let tone = g.sum(0.35, &[(cream, 0.6), (rip, 0.25)]);
    let c = g.ramp(tone, [0.88, 0.88, 0.84], [0.97, 0.96, 0.91]);
    let h = g.sum(0.5, &[(rip, 0.04)]);
    let r = g.sum(0.1, &[(cream, 0.05)]);
    let m = g.k(0.0);
    let t = g.k(0.0);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.95, 0.9, 0.78], 0.6, 0.0)) }
}

fn tea(g: &mut G) -> Made {
    // Amber and clear, darker with depth.
    let rip = ripples(g, 5, 721);
    let depth = g.noise(2, 3, 724);
    let tone = g.sum(0.3, &[(depth, 0.6), (rip, 0.3)]);
    let c = g.ramp(tone, [0.3, 0.11, 0.02], [0.58, 0.3, 0.08]);
    let h = g.sum(0.5, &[(rip, 0.05)]);
    let r = g.k(0.03);
    let m = g.k(0.0);
    let t = g.sum(0.5, &[(depth, -0.15)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.4, 0.28, 0.14], 0.7, 0.0)) }
}

fn coffee(g: &mut G) -> Made {
    // Black coffee with a thin tan crema broken into soft patches, and tiny bubbles
    // gathered along them.
    let rip = ripples(g, 5, 731);
    let n = g.noise(3, 2, 732);
    let crema = g.ss(n, 0.4, 0.8);
    let depth = g.noise(3, 3, 733);
    let tone = g.sum(0.0, &[(depth, 1.0), (rip, 0.2)]);
    let c = g.ramp(tone, [0.09, 0.045, 0.02], [0.2, 0.1, 0.05]);
    let tan = g.col([0.42, 0.25, 0.12]);
    let k = g.mul(crema, 0.55);
    let c = g.mixc(c, tan, k);
    let (dome, _) = bubbles(g, 36, 734, 0.4);
    let edge = g.ss(n, 0.3, 0.55);
    let dome = g.mulv(dome, edge);
    let light = g.col([0.5, 0.33, 0.18]);
    let k = g.mul(dome, 0.4);
    let c = g.mixc(c, light, k);
    let h = g.sum(0.5, &[(rip, 0.05), (dome, 0.03)]);
    let r = g.sum(0.05, &[(crema, 0.15)]);
    let m = g.k(0.0);
    let t = g.k(0.0);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages: ages(look([0.35, 0.2, 0.1], 0.8, 0.0)) }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["liquid", "water"];
    const O: &[&str] = &["liquid", "drink"];
    const S: &[&str] = &["liquid", "oil"];
    vec![
        Entry { slug: "water-clear", name: "Clear water", group: "Liquids", tags: T, build: clear_water },
        Entry { slug: "water-murky", name: "Murky water", group: "Liquids", tags: T, build: murky_water },
        Entry { slug: "water-puddle", name: "Puddle", group: "Liquids", tags: T, build: puddle },
        Entry { slug: "water-ocean", name: "Ocean", group: "Liquids", tags: T, build: ocean },
        Entry { slug: "water-lake", name: "Lake", group: "Liquids", tags: T, build: lake },
        Entry { slug: "water-river", name: "River", group: "Liquids", tags: T, build: river },
        Entry { slug: "water-pond", name: "Pond", group: "Liquids", tags: T, build: pond },
        Entry { slug: "water-muddy", name: "Muddy water", group: "Liquids", tags: T, build: muddy_water },
        Entry { slug: "liquid-oil", name: "Oil", group: "Liquids", tags: S, build: oil },
        Entry { slug: "liquid-oil-slick", name: "Oil slick", group: "Liquids", tags: S, build: oil_slick },
        Entry { slug: "liquid-slime", name: "Slime", group: "Liquids", tags: &["liquid", "slime"], build: slime },
        Entry { slug: "drink-milk", name: "Milk", group: "Liquids", tags: O, build: milk },
        Entry { slug: "drink-tea", name: "Tea", group: "Liquids", tags: O, build: tea },
        Entry { slug: "drink-coffee", name: "Coffee", group: "Liquids", tags: O, build: coffee },
    ]
}
