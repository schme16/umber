//! Food: ice cream, melons, avocado, bread and cheese. Soft or juicy things get a low, broken
//! roughness; anything cut open gets a warm colour that deepens in the gaps, since the graph has
//! no subsurface for the glow of flesh and fruit.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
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

/// Round dots scattered evenly, `n` across, a share of the cells (`share`, 0..1) holding one.
fn dots(g: &mut G, n: i32, seed: u32, size: f32, share: f32) -> V {
    let (near, _, id) = g.cells(n, seed, None);
    let dot = g.ss(near, size, size * 0.55);
    let on = g.gt(id, 1.0 - share);
    g.mulv(dot, on)
}

/// A pair of low-frequency noises as a shift for cells, so their edges wander: `by` is how far.
fn wander(g: &mut G, scale: i32, seed: u32, by: f32) -> (V, V) {
    let wx = g.noise(scale, 3, seed);
    let wy = g.noise(scale, 3, seed + 1);
    (g.mul(wx, by), g.mul(wy, by))
}

/// Scooped ice cream: soft lumpy ridges dragged round by the scoop, tiny air pits, and specks
/// of what's in it. It melts to a glossy, darker film in the low places.
fn ice_cream(g: &mut G, dark: [f32; 3], light: [f32; 3], speck: [f32; 3], specks: f32, melt: [f32; 3]) -> Made {
    // The scoop's drag marks: two sets of wandering ridges swirled together over lumps of cream.
    let lump = g.noise(5, 4, 701);
    let drag = g.lines(9, 0.3, 702, [0.8, 0.6, -0.6, 0.8], None);
    let drag2 = g.lines(15, 0.4, 703, [0.6, -0.8, 0.8, 0.6], None);
    let n2 = g.noise(2, 2, 704);
    let mix = g.ss(n2, 0.35, 0.65);
    let ridge = g.lerp(drag, drag2, mix);
    let body = g.sum(0.0, &[(ridge, 0.6), (lump, 0.4)]);
    let body = g.ss(body, 0.25, 0.75);
    // Where the scoop's edge dragged, a shallow groove here and there.
    let gr = g.lines(8, 0.2, 710, [0.7, 0.7, -0.7, 0.7], None);
    let groove = stripe(g, gr, 0.03);
    let n3 = g.noise(3, 3, 711);
    let gate = g.ss(n3, 0.45, 0.7);
    let groove = g.mulv(groove, gate);
    let body = g.sum(0.0, &[(body, 1.0), (groove, -0.35)]);
    let air = dots(g, 56, 705, 0.3, 0.45);
    let n150 = g.noise(150, 1, 706);
    let grain = g.ss(n150, 0.4, 0.8);
    let sp = dots(g, 40, 707, 0.14, 0.25);
    let t = g.sum(0.15, &[(body, 0.85), (air, -0.3)]);
    let base = g.ramp(t, dark, light);
    let sc = g.col(speck);
    let k = g.mul(sp, specks);
    let c = g.mixc(base, sc, k);
    let h = g.sum(0.4, &[(body, 0.24), (air, -0.025), (grain, 0.006)]);
    let r = g.sum(0.52, &[(air, 0.1), (grain, 0.1), (body, -0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [1.0, 0.98, 0.94], dull: 0.0, film: Some(look(melt, 0.18, 0.0)), reach: 0.8, patches: 5, grime: 0.0, polish: 0.0, flatten: 0.7, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.5)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Watermelon rind: dark green stripes with ragged edges over a light green, fine veining,
/// and a waxy smoothness.
fn watermelon_skin(g: &mut G) -> Made {
    let band = g.lines(14, 0.035, 711, UP, None);
    let jag = g.noise(30, 3, 712);
    let edge = g.sum(0.0, &[(band, 1.0), (jag, 0.35)]);
    let stripe_ = g.ss(edge, 0.55, 0.62);
    let n4 = g.noise(4, 3, 713);
    let mottle = g.noise(24, 3, 717);
    let tone = g.sum(0.0, &[(n4, 0.5), (mottle, 0.5)]);
    let light = g.ramp(tone, [0.4, 0.58, 0.28], [0.58, 0.74, 0.4]);
    let dark = g.ramp(tone, [0.05, 0.17, 0.08], [0.14, 0.3, 0.15]);
    let c = g.mixc(dark, light, stripe_);
    // Fine dark veins running across the light stripes, and pale speckles.
    let v = g.lines(40, 0.04, 714, [0.7, 0.7, -0.7, 0.7], None);
    let v = stripe(g, v, 0.07);
    let veins = g.mulv(v, stripe_);
    let vc = g.col([0.18, 0.36, 0.16]);
    let k = g.mul(veins, 0.45);
    let c = g.mixc(c, vc, k);
    let fleck = dots(g, 40, 715, 0.18, 0.4);
    let pale = g.col([0.74, 0.84, 0.54]);
    let k = g.mul(fleck, 0.5);
    let c = g.mixc(c, pale, k);
    let h = g.sum(0.5, &[(stripe_, 0.01), (veins, -0.006), (mottle, 0.012)]);
    let wax = g.noise(12, 3, 716);
    let r = g.sum(0.32, &[(wax, 0.14), (stripe_, 0.04), (fleck, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.95, 0.85], dull: 0.3, fade: 0.2, film: Some(look([0.5, 0.48, 0.33], 0.7, 0.0)), reach: 0.5, patches: 6, grime: 0.4, scuff: Some(look([0.6, 0.72, 0.45], 0.45, 0.0)), polish: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Watermelon flesh: red and granular, wet and glinting, with black seeds dotted through it
/// and paler strands.
fn watermelon_flesh(g: &mut G) -> Made {
    let n100 = g.noise(100, 2, 721);
    let n30 = g.noise(30, 3, 722);
    let tone = g.noise(4, 3, 723);
    let t = g.sum(0.0, &[(n100, 0.35), (n30, 0.3), (tone, 0.35)]);
    let red = g.ramp(t, [0.82, 0.12, 0.2], [0.97, 0.38, 0.4]);
    // Paler strands running through, thin and few.
    let s = g.lines(18, 0.3, 724, UP, None);
    let s = stripe(g, s, 0.03);
    let n5 = g.noise(5, 3, 725);
    let where_ = g.ss(n5, 0.5, 0.75);
    let strand = g.mulv(s, where_);
    let pink = g.col([0.98, 0.72, 0.7]);
    let k = g.mul(strand, 0.4);
    let c = g.mixc(red, pink, k);
    // Seeds: dark ovals in some cells, tilted by warping the cell field.
    let (sx, sy) = wander(g, 5, 726, 0.04);
    let (near, _, id) = g.cells(7, 728, Some((sx, sy)));
    let here = g.gt(id, 0.55);
    let dot = g.ss(near, 0.14, 0.1);
    let seed = g.mulv(dot, here);
    let black = g.col([0.07, 0.05, 0.05]);
    let c = g.mixc(c, black, seed);
    let h = g.sum(0.5, &[(n100, 0.014), (n30, 0.01), (seed, -0.015), (strand, 0.008)]);
    let shine = glints(g, 729);
    let r = g.sum(0.3, &[(shine, -0.2), (n100, 0.1), (seed, -0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.7, 0.62], dull: 0.4, fade: 0.2, film: Some(look([0.45, 0.22, 0.16], 0.8, 0.0)), reach: 0.7, patches: 6, grime: 0.1, polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.6)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Rockmelon rind: a web of raised, corky cream netting over a dull green-tan skin.
fn rockmelon_skin(g: &mut G) -> Made {
    let (sx, sy) = wander(g, 6, 731, 0.05);
    let (_, gap1, _) = g.cells(9, 733, Some((sx, sy)));
    let (_, gap2, _) = g.cells(15, 734, Some((sy, sx)));
    let (_, gap3, _) = g.cells(24, 739, Some((sx, sx)));
    let w1 = g.ss(gap1, 0.1, 0.0);
    let w2 = g.ss(gap2, 0.08, 0.0);
    let w3 = g.ss(gap3, 0.07, 0.0);
    let web = g.sum(0.0, &[(w1, 1.0), (w2, 0.8), (w3, 0.5)]);
    let web = g.min_k(web, 1.0);
    // The net is thicker in places and each strand a little ragged.
    let n6 = g.noise(5, 3, 735);
    let heavy = g.ss(n6, 0.1, 0.45);
    let rag = g.noise(48, 2, 736);
    let net_ = g.mulv(web, heavy);
    let ragged = g.sum(0.55, &[(rag, 0.9)]);
    let net_ = g.mulv(net_, ragged);
    let net = g.ss(net_, 0.1, 0.35);
    let tone = g.noise(4, 4, 737);
    let skin = g.ramp(tone, [0.5, 0.54, 0.3], [0.72, 0.72, 0.46]);
    let cork = g.ramp(rag, [0.74, 0.62, 0.42], [0.9, 0.8, 0.56]);
    let c = g.mixc(skin, cork, net);
    let grain = g.noise(160, 1, 738);
    let h = g.sum(0.4, &[(net, 0.1), (grain, 0.01), (tone, 0.02)]);
    let r = g.sum(0.58, &[(net, 0.2), (grain, 0.08)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.92, 0.8], dull: 0.2, fade: 0.2, film: Some(look([0.4, 0.34, 0.22], 0.8, 0.0)), reach: 0.5, patches: 7, grime: 0.4, polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Rockmelon flesh: orange, juicy and fibrous, the fibres running lengthways in lighter
/// strands.
fn rockmelon_flesh(g: &mut G) -> Made {
    let fibre = g.lines(220, 0.12, 741, UP, None);
    let coarse = g.lines(36, 0.25, 742, UP, None);
    let tone = g.noise(4, 3, 743);
    let n90 = g.noise(90, 2, 744);
    let t = g.sum(0.0, &[(fibre, 0.3), (coarse, 0.2), (tone, 0.3), (n90, 0.2)]);
    let orange = g.ramp(t, [0.93, 0.47, 0.15], [0.99, 0.68, 0.34]);
    let strand = g.lines(40, 0.3, 745, UP, None);
    let strand = stripe(g, strand, 0.03);
    let n5 = g.noise(5, 3, 746);
    let where_ = g.ss(n5, 0.5, 0.75);
    let strand = g.mulv(strand, where_);
    let pale = g.col([1.0, 0.84, 0.6]);
    let k = g.mul(strand, 0.5);
    let c = g.mixc(orange, pale, k);
    let h = g.sum(0.5, &[(fibre, 0.02), (coarse, 0.012), (strand, 0.008), (n90, 0.01)]);
    let shine = glints(g, 747);
    let r = g.sum(0.34, &[(shine, -0.2), (fibre, 0.08), (n90, 0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.82, 0.62], dull: 0.35, fade: 0.2, film: Some(look([0.5, 0.3, 0.12], 0.8, 0.0)), reach: 0.7, patches: 6, grime: 0.1, polish: 0.0, flatten: 0.3, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.55)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Avocado skin: dark green going to black-purple, covered in a pebbly bump of rounded warts,
/// with pale pinpricks.
fn avocado_skin(g: &mut G) -> Made {
    let (sx, sy) = wander(g, 10, 751, 0.03);
    let (near, gap, id) = g.cells(24, 753, Some((sx, sy)));
    let wart = g.ss(near, 0.7, 0.1);
    let seam = g.ss(gap, 0.0, 0.3);
    let size = g.sum(0.55, &[(id, 0.45)]);
    let bump = g.mulv(wart, size);
    let tone = g.noise(4, 4, 754);
    let n3 = g.noise(3, 3, 755);
    let purple = g.ss(n3, 0.45, 0.75);
    let pin = dots(g, 60, 756, 0.2, 0.35);
    let green = g.ramp(tone, [0.13, 0.18, 0.07], [0.3, 0.38, 0.14]);
    let bruise = g.col([0.17, 0.1, 0.14]);
    let k = g.mul(purple, 0.7);
    let c = g.mixc(green, bruise, k);
    let f = g.sum(0.5, &[(bump, 0.55)]);
    let c = g.tint(c, f);
    let tan = g.col([0.56, 0.54, 0.3]);
    let k = g.mul(pin, 0.6);
    let c = g.mixc(c, tan, k);
    let h = g.sum(0.4, &[(bump, 0.09), (tone, 0.03), (pin, -0.01)]);
    let r = g.sum(0.5, &[(bump, -0.14), (pin, 0.15), (seam, 0.1)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.85, 0.82, 0.78], dull: 0.15, fade: 0.1, film: Some(look([0.18, 0.13, 0.08], 0.7, 0.0)), reach: 0.6, patches: 8, grime: 0.3, scuff: Some(look([0.3, 0.32, 0.12], 0.5, 0.0)), polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Bread crust: a golden-brown skin mottled darker where it baked hardest, risen blisters, a
/// couple of splits where the loaf opened pale inside, and a dusting of flour.
fn bread_crust(g: &mut G) -> Made {
    // Two slashes cut across before baking: wavy, jagged-edged, pale crumb showing inside and
    // the lips raised.
    let bend = g.noise(3, 3, 761);
    let shift = g.mul(bend, 0.4);
    let slash = g.waves(true, 0.0, 2.0, Some(shift));
    let jag = g.noise(40, 2, 762);
    let sj = g.sum(0.0, &[(slash, 1.0), (jag, 0.03)]);
    let d = g.diff_k(sj, 0.5);
    let split = g.ss(d, 0.045, 0.02);
    let lip = g.ss(d, 0.16, 0.04);
    // Blisters: soft round rises, and big slow undulations.
    let (sx, sy) = wander(g, 6, 764, 0.06);
    let (near, _, id) = g.cells(9, 765, Some((sx, sy)));
    let blister = g.ss(near, 0.5, 0.05);
    let size = g.sum(0.4, &[(id, 0.6)]);
    let blister = g.mulv(blister, size);
    let roll = g.noise(3, 4, 766);
    let bake = g.noise(5, 4, 767);
    let n40 = g.noise(40, 3, 768);
    let t = g.sum(0.0, &[(bake, 0.6), (blister, 0.12), (roll, 0.18), (n40, 0.1)]);
    let t = g.ss(t, 0.15, 0.85);
    let crust = g.ramp(t, [0.5, 0.26, 0.09], [0.86, 0.58, 0.26]);
    let crumb = g.col([0.94, 0.82, 0.58]);
    let k = g.mul(split, 0.9);
    let c = g.mixc(crust, crumb, k);
    // Blistered high spots bake darker.
    let burnt = g.ss(blister, 0.5, 0.8);
    let char = g.col([0.3, 0.13, 0.05]);
    let k = g.mul(burnt, 0.2);
    let c = g.mixc(c, char, k);
    let n10 = g.noise(10, 4, 769);
    let patch = g.ss(n10, 0.6, 0.8);
    let speck = dots(g, 36, 770, 0.2, 0.3);
    let speck = g.mulv(speck, patch);
    let soft = g.mul(patch, 0.5);
    let flour = g.max_v(soft, speck);
    let white = g.col([0.96, 0.93, 0.86]);
    let k = g.mul(flour, 0.8);
    let c = g.mixc(c, white, k);
    let h = g.sum(0.5, &[(roll, 0.05), (blister, 0.06), (split, -0.05), (lip, 0.02), (n40, 0.012)]);
    let r = g.sum(0.86, &[(split, 0.05), (flour, 0.15), (burnt, -0.1), (n40, 0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.82, 0.7], dull: 0.15, fade: 0.2, film: Some(look([0.55, 0.62, 0.5], 0.85, 0.0)), reach: 0.35, patches: 8, grime: 0.25, scuff: Some(look([0.88, 0.74, 0.5], 0.8, 0.0)), polish: 0.0, chips: 14, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Cheese with holes: smooth yellow, a little waxy and sweating, with round holes of two sizes
/// dotted through it, sunk in and deeper yellow inside.
fn cheese(g: &mut G) -> Made {
    let tone = g.noise(3, 3, 771);
    let n60 = g.noise(60, 2, 772);
    let t = g.sum(0.0, &[(tone, 0.7), (n60, 0.3)]);
    let body = g.ramp(t, [0.93, 0.74, 0.28], [0.98, 0.84, 0.42]);
    let (near1, _, id1) = g.cells(4, 773, None);
    let big_on = g.gt(id1, 0.35);
    let big = g.ss(near1, 0.24, 0.21);
    let big = g.mulv(big, big_on);
    let (near2, _, id2) = g.cells(11, 774, None);
    let small_on = g.gt(id2, 0.55);
    let small = g.ss(near2, 0.16, 0.13);
    let small = g.mulv(small, small_on);
    let holes = g.max_v(big, small);
    let depth = g.ss(near1, 0.22, 0.0);
    let depth = g.mulv(depth, big_on);
    let inside_c = g.ramp(depth, [0.78, 0.55, 0.12], [0.62, 0.4, 0.06]);
    let c = g.mixc(body, inside_c, holes);
    // Rims of the holes catch light a touch paler.
    let rim = g.ss(near1, 0.3, 0.24);
    let rim = g.mulv(rim, big_on);
    let open = g.inv(big);
    let rim = g.mulv(rim, open);
    let h = g.sum(0.5, &[(holes, -0.14), (depth, -0.04), (rim, 0.015), (n60, 0.01)]);
    let sweat = glints(g, 775);
    let r = g.sum(0.36, &[(sweat, -0.14), (holes, 0.2), (n60, 0.06)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [1.0, 0.9, 0.7], dull: 0.3, fade: 0.1, film: Some(look([0.65, 0.4, 0.12], 0.7, 0.0)), reach: 0.55, patches: 6, grime: 0.2, scuff: Some(look([0.88, 0.68, 0.28], 0.5, 0.0)), polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx { subsurface: Some(g.k(0.35)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["food"];
    vec![
        Entry { slug: "food-ice-cream-vanilla", name: "Vanilla ice cream", group: "Food", tags: T, build: |g| ice_cream(g, [0.86, 0.78, 0.55], [0.99, 0.95, 0.8], [0.18, 0.1, 0.06], 0.7, [0.9, 0.82, 0.62]) },
        Entry { slug: "food-ice-cream-chocolate", name: "Chocolate ice cream", group: "Food", tags: T, build: |g| ice_cream(g, [0.2, 0.1, 0.05], [0.44, 0.25, 0.15], [0.1, 0.05, 0.03], 0.3, [0.22, 0.11, 0.06]) },
        Entry { slug: "food-ice-cream-strawberry", name: "Strawberry ice cream", group: "Food", tags: T, build: |g| ice_cream(g, [0.88, 0.46, 0.52], [0.99, 0.76, 0.78], [0.78, 0.2, 0.28], 0.55, [0.92, 0.55, 0.6]) },
        Entry { slug: "food-watermelon-skin", name: "Watermelon skin", group: "Food", tags: T, build: watermelon_skin },
        Entry { slug: "food-watermelon-flesh", name: "Watermelon flesh", group: "Food", tags: T, build: watermelon_flesh },
        Entry { slug: "food-rockmelon-skin", name: "Rockmelon skin", group: "Food", tags: T, build: rockmelon_skin },
        Entry { slug: "food-rockmelon-flesh", name: "Rockmelon flesh", group: "Food", tags: T, build: rockmelon_flesh },
        Entry { slug: "food-avocado-skin", name: "Avocado skin", group: "Food", tags: T, build: avocado_skin },
        Entry { slug: "food-bread-crust", name: "Bread crust", group: "Food", tags: T, build: bread_crust },
        Entry { slug: "food-cheese", name: "Cheese", group: "Food", tags: T, build: cheese },
    ]
}
