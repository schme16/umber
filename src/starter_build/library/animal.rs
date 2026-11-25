//! Animal: leathers beyond the starter, reptile and fish scales, feathers, fur, horn and
//! tortoiseshell. Most of these are a layout of repeating pieces (scales, scutes, feathers) with
//! a colour that wanders across them and a gloss that tells them apart.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::generators::{Generator, Kind};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

const I: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
/// Lines running up and down.
const UP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// A thin line: 1 along the middle of a stripe, going to 0 `width` either side.
fn stripe(g: &mut G, lines: V, width: f32) -> V {
    let d = g.diff_k(lines, 0.5);
    g.ss(d, width, 0.0)
}

/// Noise stretched along `angle` degrees, for nap, grain and hair.
fn streaks(g: &mut G, scale: u32, stretch: f32, angle: f32, seed: u32) -> V {
    g.one(Node::Streaks { scale, stretch, angle, seed }, &[])
}

/// Suede: leather's rough side, a short nap that's brushed one way, lighter where it's been
/// stroked against the lie and darker where it lies flat. Matt and soft.
fn suede(g: &mut G) -> Made {
    let fine = g.noise(300, 1, 801);
    let nap = streaks(g, 110, 3.0, 80.0, 802);
    let brush = streaks(g, 5, 6.0, 80.0, 803);
    let patch = g.noise(4, 4, 804);
    let t = g.sum(0.0, &[(brush, 0.45), (patch, 0.25), (nap, 0.2), (fine, 0.1)]);
    let t = g.ss(t, 0.2, 0.8);
    let c = g.ramp(t, [0.34, 0.21, 0.12], [0.6, 0.41, 0.25]);
    let h = g.sum(0.5, &[(nap, 0.02), (fine, 0.012)]);
    let r = g.sum(0.9, &[(t, -0.06), (fine, 0.04)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.85, 0.8, 0.74], dull: 0.05, fade: 0.4, film: Some(look([0.3, 0.2, 0.12], 0.95, 0.0)), reach: 0.5, patches: 7, grime: 0.55, scuff: Some(look([0.68, 0.5, 0.34], 0.9, 0.0)), polish: 0.3, flatten: 0.5, ..AGES };
    Made { fx: super::Fx { sheen: Some(g.k(0.3)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Patent leather: black, hard-coated and mirror-glossy, the grain of the hide only faintly
/// there beneath and soft creases where it bends.
fn patent(g: &mut G) -> Made {
    let (_, gap, id) = g.cells(60, 811, None);
    let pebble = g.ss(gap, 0.0, 0.4);
    let w = g.lines(6, 0.4, 812, [1.0, 0.0, 0.6, 1.0], None);
    let crease = stripe(g, w, 0.05);
    let n4 = g.noise(4, 3, 813);
    let crease = g.mulv(crease, n4);
    let tone = g.noise(3, 3, 814);
    let t = g.sum(0.0, &[(tone, 0.6), (id, 0.1), (crease, 0.3)]);
    let c = g.ramp(t, [0.12, 0.12, 0.15], [0.2, 0.2, 0.24]);
    let h = g.sum(0.5, &[(pebble, 0.006), (crease, -0.03)]);
    let r = g.sum(0.05, &[(crease, 0.15), (pebble, 0.015)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.95, 0.95], dull: 0.55, fade: 0.0, film: Some(look([0.2, 0.2, 0.22], 0.7, 0.0)), reach: 0.4, patches: 10, grime: 0.3, under: Some(look([0.28, 0.2, 0.15], 0.55, 0.0)), chips: 14, scuff: Some(look([0.35, 0.33, 0.33], 0.4, 0.0)), polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Saddle leather: vegetable-tanned, a warm tan that has darkened and burnished with handling,
/// fine grain, a few healed scars, and a soft waxy shine.
fn saddle(g: &mut G) -> Made {
    let (_, gap, id) = g.cells(64, 821, None);
    let grain = g.ss(gap, 0.0, 0.4);
    let tone = g.noise(3, 4, 822);
    let n6 = g.noise(6, 3, 823);
    let burnish = g.ss(n6, 0.45, 0.8);
    let t = g.sum(0.0, &[(tone, 0.6), (id, 0.1), (grain, 0.3), (burnish, 0.2)]);
    let c = g.ramp(t, [0.48, 0.27, 0.12], [0.74, 0.5, 0.26]);
    // Scars and creases: thin lines, pale where the grain broke and dark where it folded.
    let s = g.lines(9, 0.08, 824, [0.9, 0.4, -0.4, 0.9], None);
    let s = stripe(g, s, 0.012);
    let n5 = g.noise(5, 3, 825);
    let where_ = g.ss(n5, 0.55, 0.75);
    let scar = g.mulv(s, where_);
    let paler = g.col([0.78, 0.58, 0.36]);
    let k = g.mul(scar, 0.6);
    let c = g.mixc(c, paler, k);
    let h = g.sum(0.5, &[(grain, 0.045), (scar, -0.025), (tone, 0.01)]);
    let r = g.sum(0.5, &[(grain, -0.08), (burnish, -0.15), (scar, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.82, 0.74, 0.66], dull: 0.15, fade: 0.2, film: Some(look([0.28, 0.17, 0.09], 0.7, 0.0)), reach: 0.45, patches: 6, grime: 0.4, scuff: Some(look([0.78, 0.6, 0.4], 0.6, 0.0)), polish: 0.7, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Crocodile skin: big squarish scutes with deep grooves round each, a pit off-centre in each
/// where a sense organ sits, no two quite the same shade.
fn crocodile(g: &mut G) -> Made {
    let wx = g.noise(5, 3, 831);
    let wy = g.noise(5, 3, 832);
    let sx = g.mul(wx, 0.035);
    let sy = g.mul(wy, 0.035);
    let (_, gap, id) = g.cells(8, 833, Some((sx, sy)));
    let groove = g.ss(gap, 0.1, 0.0);
    let dome = g.ss(gap, 0.0, 0.3);
    // The same cells again, nudged, so each one's nearest-centre spot lands off to a side.
    let ox = g.sum(0.03, &[(sx, 1.0)]);
    let oy = g.sum(0.02, &[(sy, 1.0)]);
    let (near2, _, _) = g.cells(8, 833, Some((ox, oy)));
    let pit = g.ss(near2, 0.1, 0.04);
    let n2 = g.noise(3, 3, 834);
    let n60 = g.noise(60, 2, 835);
    let t = g.sum(0.0, &[(id, 0.45), (n2, 0.3), (dome, 0.2), (n60, 0.05)]);
    let hide = g.ramp(t, [0.1, 0.12, 0.06], [0.33, 0.32, 0.17]);
    let seam = g.col([0.46, 0.38, 0.2]);
    let k = g.mul(groove, 0.75);
    let c = g.mixc(hide, seam, k);
    let dark = g.col([0.05, 0.05, 0.03]);
    let k = g.mul(pit, 0.7);
    let c = g.mixc(c, dark, k);
    let h = g.sum(0.5, &[(dome, 0.07), (groove, -0.06), (pit, -0.03), (n60, 0.01)]);
    let r = g.sum(0.42, &[(groove, 0.4), (dome, -0.1), (pit, 0.15), (n60, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.88, 0.85, 0.78], dull: 0.2, fade: 0.1, film: Some(look([0.3, 0.26, 0.15], 0.85, 0.0)), reach: 0.45, patches: 8, grime: 0.5, scuff: Some(look([0.5, 0.45, 0.3], 0.7, 0.0)), polish: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Snake scales: small overlapping scales in rows, with a pattern of dark-edged diamonds
/// running over them and a clean satin gloss.
fn snake(g: &mut G) -> Made {
    let pat = g.put(Node::Pattern(Generator { count: 32, gap: 0.04, variation: 0.35, bevel: 0.7, rough: 0.4, seed: 841, colour: [150, 130, 90], joint: [50, 40, 28], ..Kind::Scales.starter() }), &[]);
    let (shade, rise) = ((pat, 0), (pat, 1));
    // Diamonds: where two sets of sawtooth ramps both sit near the middle.
    let w1 = g.waves(true, 6.0, 0.0, None);
    let w2 = g.waves(true, 0.0, 6.0, None);
    let d1 = g.diff_k(w1, 0.5);
    let d2 = g.diff_k(w2, 0.5);
    let dist = g.sum(0.0, &[(d1, 1.0), (d2, 1.0)]);
    let inner = g.ss(dist, 0.45, 0.32);
    let rim = g.ss(dist, 0.58, 0.45);
    let ring = g.sum(0.0, &[(rim, 1.0), (inner, -1.0)]);
    let n3 = g.noise(3, 3, 842);
    let ground = g.ramp(n3, [0.5, 0.42, 0.22], [0.68, 0.6, 0.38]);
    let dark = g.col([0.2, 0.13, 0.07]);
    let cream = g.col([0.8, 0.72, 0.5]);
    let c = g.mixc(ground, dark, inner);
    let c = g.mixc(c, cream, ring);
    let f = g.sum(0.55, &[(shade, 0.5)]);
    let c = g.tint(c, f);
    let h = g.sum(0.0, &[(rise, 0.5)]);
    let r = g.sum(0.5, &[(rise, -0.25)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.88, 0.82], dull: 0.35, fade: 0.3, film: Some(look([0.45, 0.4, 0.3], 0.8, 0.0)), reach: 0.4, patches: 9, grime: 0.35, polish: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Fish scales: wide rounded scales lying in overlapping rows, silvery with a pearly sheen of
/// pink and green drifting across, wet and bright.
fn fish(g: &mut G) -> Made {
    let pat = g.put(Node::Pattern(Generator { count: 14, gap: 0.03, variation: 0.3, bevel: 0.8, rough: 0.2, seed: 851, colour: [180, 190, 195], joint: [90, 100, 108], ..Kind::Scales.starter() }), &[]);
    let (shade, rise) = ((pat, 0), (pat, 1));
    let drift = g.noise(3, 4, 852);
    // A steel blue-green back shading to a silver belly as the drift rises.
    let back = g.ramp(shade, [0.08, 0.15, 0.19], [0.34, 0.46, 0.52]);
    let belly = g.ramp(shade, [0.36, 0.41, 0.44], [0.8, 0.84, 0.86]);
    let lift = g.ss(drift, 0.3, 0.7);
    let silver = g.mixc(back, belly, lift);
    let pink = g.col([0.86, 0.74, 0.8]);
    let green = g.col([0.66, 0.84, 0.76]);
    let k = g.ss(drift, 0.3, 0.7);
    let pearl = g.mixc(pink, green, k);
    let n6 = g.noise(6, 3, 853);
    let amount = g.ss(n6, 0.35, 0.8);
    let amount = g.mul(amount, 0.35);
    let c = g.mixc(silver, pearl, amount);
    // Each scale's growth rings, fine arcs near its rim.
    let rings = g.noise(120, 1, 854);
    let h = g.sum(0.0, &[(rise, 0.5), (rings, 0.005)]);
    let r = g.sum(0.3, &[(rise, -0.15), (rings, 0.05)]);
    let m = g.k(0.25);
    let ages = Weathering { tone: [0.9, 0.9, 0.88], dull: 0.3, fade: 0.2, film: Some(look([0.5, 0.48, 0.42], 0.7, 0.0)), reach: 0.5, patches: 7, grime: 0.4, scuff: Some(look([0.8, 0.82, 0.84], 0.4, 0.2)), polish: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Feathers: rows of rounded feathers lying over each other like breast plumage, each with a
/// pale shaft down the middle, fine barbs raking out from it, a band of cream across the brown,
/// and its own shade, like a hawk's or an owl's.
fn feathers(g: &mut G) -> Made {
    let n = 10.0;
    let pat = g.put(Node::Pattern(Generator { count: 10, gap: 0.03, variation: 0.5, bevel: 0.8, rough: 0.7, seed: 861, colour: [170, 130, 84], joint: [40, 28, 18], ..Kind::Scales.starter() }), &[]);
    let (shade, rise) = ((pat, 0), (pat, 1));
    // Where in its feather each point is: across from the shaft (0 on it) and down from the
    // line of the feather's base. Odd rows sit half a feather along.
    let row = g.waves(true, 0.0, n / 2.0, None);
    let odd = g.gt(row, 0.5);
    let shift = g.sum(0.5, &[(odd, -0.5)]);
    let across = g.waves(true, n, 0.0, Some(shift));
    let off = g.diff_k(across, 0.5);
    let down = g.waves(true, 0.0, n, None);
    // Barbs raking away from the shaft and down.
    let phase = g.sum(4.0, &[(off, 26.0), (down, -16.0)]);
    let saw = g.frac(phase);
    let barb = stripe(g, saw, 0.3);
    let fine = g.noise(120, 1, 862);
    let shaft = g.ss(off, 0.045, 0.012);
    let tipward = g.ss(down, 0.75, 0.5);
    let shaft = g.mulv(shaft, tipward);
    // The brown of each feather, darker at its tip, and a cream band across it.
    let tone = g.noise(4, 3, 863);
    let t = g.sum(-0.9, &[(shade, 2.6), (tone, 0.3)]);
    let base = g.ramp(t, [0.17, 0.1, 0.06], [0.7, 0.52, 0.3]);
    let o2 = g.mulv(off, off);
    let d2 = g.mulv(down, down);
    let sq = g.sum(0.0, &[(o2, 1.0), (d2, 1.0)]);
    let radial = g.pow(sq, 0.5);
    let dd = g.diff_k(radial, 0.4);
    let band = g.ss(dd, 0.1, 0.05);
    let cream = g.col([0.9, 0.82, 0.64]);
    let k = g.mul(band, 0.65);
    let c = g.mixc(base, cream, k);
    let f = g.sum(0.7, &[(barb, 0.25), (fine, 0.1)]);
    let c = g.tint(c, f);
    let pale = g.col([0.94, 0.88, 0.72]);
    let c = g.mixc(c, pale, shaft);
    let h = g.sum(0.0, &[(rise, 1.0), (barb, 0.012), (shaft, 0.012)]);
    let r = g.sum(0.8, &[(rise, -0.15), (barb, 0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.85, 0.82, 0.76], dull: 0.15, fade: 0.5, film: Some(look([0.35, 0.3, 0.22], 0.9, 0.0)), reach: 0.4, patches: 8, grime: 0.5, polish: 0.0, flatten: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Short dense fur: fine hairs all brushed one way, a darker undercoat, paler tips, clumping
/// into soft tufts.
fn fur(g: &mut G) -> Made {
    let a = streaks(g, 150, 5.0, 85.0, 871);
    let b = streaks(g, 190, 5.0, 95.0, 872);
    let hair = g.sum(0.0, &[(a, 0.5), (b, 0.5)]);
    let hair = g.ss(hair, 0.3, 0.7);
    let clump = streaks(g, 24, 3.0, 90.0, 873);
    let tone = g.noise(4, 4, 874);
    let t = g.sum(0.0, &[(hair, 0.5), (clump, 0.3), (tone, 0.2)]);
    let c = g.ramp(t, [0.16, 0.09, 0.05], [0.58, 0.38, 0.2]);
    let tip = g.ss(hair, 0.65, 0.9);
    let light = g.col([0.72, 0.55, 0.34]);
    let k = g.mul(tip, 0.35);
    let c = g.mixc(c, light, k);
    let h = g.sum(0.4, &[(hair, 0.06), (clump, 0.06)]);
    let r = g.sum(0.8, &[(hair, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.85, 0.8, 0.75], dull: 0.1, fade: 0.5, film: Some(look([0.4, 0.34, 0.26], 0.9, 0.0)), reach: 0.4, patches: 8, grime: 0.5, polish: 0.0, flatten: 0.6, ..AGES };
    Made { fx: super::Fx { sheen: Some(g.k(0.22)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Horn: layers of keratin in long amber and brown bands with fine ridges and hairline
/// splits running down its length, polished smooth.
fn horn(g: &mut G) -> Made {
    let band = g.lines(8, 0.04, 881, UP, None);
    let fine = g.lines(90, 0.06, 882, UP, None);
    let drift = streaks(g, 9, 14.0, 90.0, 883);
    let t = g.sum(0.0, &[(band, 0.35), (drift, 0.5), (fine, 0.15)]);
    let t = g.ss(t, 0.2, 0.8);
    let c = g.ramp(t, [0.3, 0.18, 0.09], [0.68, 0.48, 0.22]);
    let sp = g.lines(16, 0.1, 884, UP, None);
    let split = stripe(g, sp, 0.008);
    let n4 = g.noise(4, 3, 885);
    let where_ = g.ss(n4, 0.55, 0.8);
    let split = g.mulv(split, where_);
    let dark = g.col([0.07, 0.04, 0.03]);
    let k = g.mul(split, 0.8);
    let c = g.mixc(c, dark, k);
    let h = g.sum(0.5, &[(fine, 0.02), (band, 0.015), (split, -0.03)]);
    let r = g.sum(0.26, &[(fine, 0.12), (split, 0.25), (drift, -0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.92, 0.88, 0.8], dull: 0.3, fade: 0.2, film: Some(look([0.5, 0.42, 0.28], 0.65, 0.0)), reach: 0.4, patches: 6, grime: 0.4, polish: 0.7, chips: 8, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Tortoiseshell: glossy blotches of amber, brown and near-black melting into each other with
/// sharp-ish edges, like a lacquered sheet of horn.
fn tortoiseshell(g: &mut G) -> Made {
    let n = g.noise(5, 4, 891);
    let by = g.noise(5, 3, 892);
    let bent = g.one(Node::Warp { amount: 1.6 }, &[n, by]);
    let blotch = g.noise(6, 4, 893);
    let layer = g.sum(0.0, &[(blotch, 0.8), (bent, 0.2)]);
    let amber = g.ss(layer, 0.34, 0.42);
    let brown = g.ss(layer, 0.47, 0.54);
    let dark = g.ss(layer, 0.62, 0.68);
    let a = g.col([0.72, 0.44, 0.1]);
    let b = g.col([0.42, 0.2, 0.07]);
    let d = g.col([0.09, 0.04, 0.03]);
    let honey = g.col([0.86, 0.62, 0.26]);
    let c = g.mixc(honey, a, amber);
    let c = g.mixc(c, b, brown);
    let c = g.mixc(c, d, dark);
    let fine = g.lines(80, 0.3, 894, UP, None);
    let f = g.sum(0.93, &[(fine, 0.07)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(layer, 0.03), (fine, 0.006)]);
    let r = g.sum(0.12, &[(fine, 0.06), (dark, -0.04)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.88, 0.75], dull: 0.35, fade: 0.2, film: Some(look([0.5, 0.38, 0.2], 0.55, 0.0)), reach: 0.4, patches: 7, grime: 0.3, scuff: Some(look([0.75, 0.6, 0.35], 0.45, 0.0)), polish: 0.5, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["animal", "organic"];
    vec![
        Entry { slug: "animal-suede", name: "Suede", group: "Animal", tags: T, build: suede },
        Entry { slug: "animal-patent-leather", name: "Patent leather", group: "Animal", tags: T, build: patent },
        Entry { slug: "animal-saddle-leather", name: "Saddle leather", group: "Animal", tags: T, build: saddle },
        Entry { slug: "animal-crocodile", name: "Crocodile skin", group: "Animal", tags: T, build: crocodile },
        Entry { slug: "animal-snake", name: "Snake scales", group: "Animal", tags: T, build: snake },
        Entry { slug: "animal-fish", name: "Fish scales", group: "Animal", tags: T, build: fish },
        Entry { slug: "animal-feathers", name: "Feathers", group: "Animal", tags: T, build: feathers },
        Entry { slug: "animal-fur", name: "Fur", group: "Animal", tags: T, build: fur },
        Entry { slug: "animal-horn", name: "Horn", group: "Animal", tags: T, build: horn },
        Entry { slug: "animal-tortoiseshell", name: "Tortoiseshell", group: "Animal", tags: T, build: tortoiseshell },
    ]
}
