//! Fabric: knits, weaves and pile, from rough wool and canvas to slick silk. Cloth is told apart
//! by how its threads cross (plain, twill, knit, none at all in felt), how coarse they are, how
//! much fuzz they carry, and how much light they throw back.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

/// Lines running up and down.
const UP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// Round dots scattered evenly, `n` across, a share of the cells (`share`, 0..1) holding one.
fn dots(g: &mut G, n: i32, seed: u32, size: f32, share: f32) -> V {
    let (near, _, id) = g.cells(n, seed, None);
    let dot = g.ss(near, size, size * 0.55);
    let on = g.gt(id, 1.0 - share);
    g.mulv(dot, on)
}

/// Noise stretched along `angle` degrees.
fn streaks(g: &mut G, scale: u32, stretch: f32, angle: f32, seed: u32) -> V {
    g.one(Node::Streaks { scale, stretch, angle, seed }, &[])
}

/// A plain weave of two colours of thread, with thread thickness that wanders (`slub`) and
/// a fuzz of loose fibres.
struct Plain {
    count: u32,
    seed: u32,
    warp: [[f32; 3]; 2],
    weft: [[f32; 3]; 2],
    /// How much the threads' thickness and shade wander along them, 0..1.
    slub: f32,
    fuzz: f32,
    rough: f32,
    /// How deep the weave stands off the surface.
    depth: f32,
}

fn plain(g: &mut G, p: &Plain) -> Tex {
    let wv = g.put(Node::Weave { count: p.count, seed: p.seed }, &[]);
    let (over, which) = ((wv, 0), (wv, 1));
    // Which thread shows, and how thick it is along its length.
    let n = (p.count / 3).max(4);
    let up = streaks(g, n, 8.0, 90.0, p.seed + 1);
    let across = streaks(g, n, 8.0, 0.0, p.seed + 2);
    let fibre = g.noise(p.count as i32 * 3, 2, p.seed + 3);
    let fuzz = g.noise(p.count as i32 * 4, 2, p.seed + 4);
    let warp = g.ramp(up, p.warp[0], p.warp[1]);
    let weft = g.ramp(across, p.weft[0], p.weft[1]);
    let pick = g.ss(which, 0.45, 0.55);
    let thread = g.mixc(warp, weft, pick);
    // The dark between threads, the lift of each one's crown, and the wander in each.
    let crown = g.sum(0.58, &[(over, 0.5), (fibre, 0.1)]);
    let sl = g.sum(1.0, &[(up, 0.4 * p.slub), (across, 0.4 * p.slub), (fibre, 0.1)]);
    let f = g.mulv(crown, sl);
    let c = g.tint(thread, f);
    let loose = g.ss(fuzz, 0.62, 0.9);
    let pale = g.col([0.9, 0.9, 0.88]);
    let k = g.mul(loose, p.fuzz);
    let c = g.mixc(c, pale, k);
    let h = g.sum(0.5 - p.depth * 0.5, &[(over, p.depth), (fibre, 0.006), (up, 0.01 * p.slub), (across, 0.01 * p.slub)]);
    let r = g.sum(p.rough, &[(over, -0.05), (loose, 0.05), (fibre, 0.04)]);
    let m = g.k(0.0);
    Tex { c, h, r, m }
}

/// Stockinette: rows of V-shaped stitches stacked, `cols` across, `rows` down; `lean` is how
/// steeply the arms of each V run.
fn knit_ridge(g: &mut G, cols: f32, rows: f32, lean: f32) -> V {
    let x = g.waves(true, cols, 0.0, None);
    let d = g.diff_k(x, 0.5);
    let y = g.waves(true, 0.0, rows, None);
    let phase = g.sum(0.0, &[(y, 1.0), (d, lean)]);
    let saw = g.frac(phase);
    let off = g.diff_k(saw, 0.5);
    // 1 along the top of each arm, falling away to the gap between rows.
    let tent = g.one_minus(off, 2.0);
    let leg = g.ss(tent, 0.0, 0.3);
    // A groove between one column of stitches and the next.
    let inside = g.ss(d, 0.5, 0.38);
    g.mulv(leg, inside)
}

/// Wool knit: thick yarn in V stitches, fuzzy, with each strand twisted and lumpy.
fn wool(g: &mut G) -> Made {
    let ridge = knit_ridge(g, 11.0, 14.0, 2.3);
    let lump = g.noise(42, 3, 901);
    let ply = g.lines(150, 0.1, 902, [0.8, 0.6, 0.0, 1.0], None);
    let tone = g.noise(4, 3, 903);
    let t = g.sum(0.0, &[(ridge, 0.5), (lump, 0.2), (ply, 0.15), (tone, 0.15)]);
    let c = g.ramp(t, [0.36, 0.3, 0.2], [0.9, 0.82, 0.66]);
    let hairs = g.one(Node::Fibres { count: 160, length: 0.1, seed: 904 }, &[]);
    let fuzz = g.noise(180, 2, 905);
    let halo = g.sum(0.0, &[(hairs, 0.8), (fuzz, 0.2)]);
    let pale = g.col([0.92, 0.86, 0.72]);
    let k = g.ss(halo, 0.35, 0.8);
    let k = g.mul(k, 0.4);
    let c = g.mixc(c, pale, k);
    let h = g.sum(0.5 - 0.04, &[(ridge, 0.13), (lump, 0.025), (ply, 0.012), (hairs, 0.01)]);
    let r = g.sum(0.93, &[(ridge, -0.03), (fuzz, 0.04)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.92, 0.88, 0.8], dull: 0.02, fade: 0.4, film: Some(look([0.65, 0.6, 0.5], 0.98, 0.0)), reach: 0.4, patches: 9, grime: 0.5, polish: 0.0, flatten: 0.7, ..AGES };
    Made { fx: super::Fx { sheen: Some(g.k(0.18)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Cotton: a fine, even plain weave, soft and matt, a little fuzzy.
fn cotton(g: &mut G) -> Made {
    let t = plain(g, &Plain { count: 90, seed: 911, warp: [[0.84, 0.84, 0.82], [0.95, 0.95, 0.93]], weft: [[0.82, 0.83, 0.83], [0.93, 0.93, 0.92]], slub: 0.4, fuzz: 0.25, rough: 0.88, depth: 0.08 });
    let ages = Weathering { tone: [0.95, 0.93, 0.86], dull: 0.05, fade: 0.5, film: Some(look([0.72, 0.65, 0.5], 0.9, 0.0)), reach: 0.35, patches: 8, grime: 0.55, polish: 0.1, flatten: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: t, trans: None, ages }
}

/// Linen: a slightly coarser weave of uneven flax threads, thick and thin, flecked and
/// slubbed, in a natural oatmeal.
fn linen(g: &mut G) -> Made {
    let t = plain(g, &Plain { count: 72, seed: 921, warp: [[0.55, 0.48, 0.36], [0.74, 0.67, 0.52]], weft: [[0.58, 0.5, 0.37], [0.78, 0.71, 0.55]], slub: 0.7, fuzz: 0.2, rough: 0.82, depth: 0.07 });
    let ages = Weathering { tone: [0.95, 0.92, 0.84], dull: 0.05, fade: 0.55, film: Some(look([0.5, 0.42, 0.3], 0.9, 0.0)), reach: 0.4, patches: 8, grime: 0.5, polish: 0.1, flatten: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: t, trans: None, ages }
}

/// Canvas: a heavy, tight plain weave of thick khaki thread, stiff and flat.
fn canvas(g: &mut G) -> Made {
    let t = plain(g, &Plain { count: 38, seed: 931, warp: [[0.4, 0.36, 0.24], [0.62, 0.56, 0.38]], weft: [[0.44, 0.4, 0.27], [0.66, 0.6, 0.42]], slub: 0.5, fuzz: 0.12, rough: 0.85, depth: 0.1 });
    let ages = Weathering { tone: [0.92, 0.9, 0.82], dull: 0.05, fade: 0.6, film: Some(look([0.4, 0.36, 0.26], 0.92, 0.0)), reach: 0.45, patches: 7, grime: 0.6, scuff: Some(look([0.65, 0.6, 0.45], 0.85, 0.0)), polish: 0.2, flatten: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: t, trans: None, ages }
}

/// Denim: washed blue twill, the diagonal rib standing out, pale weft showing through where
/// it's worn and the dye faded in patches.
fn denim(g: &mut G) -> Made {
    let tw = g.put(Node::Twill { count: 72, over: 3, under: 1, flip: false, seed: 941 }, &[]);
    let (up, round, thread) = ((tw, 0), (tw, 1), (tw, 2));
    let fibre = g.noise(220, 1, 942);
    let n3 = g.noise(3, 4, 943);
    let n9 = g.noise(9, 3, 944);
    let fade = g.sum(0.0, &[(n3, 0.6), (n9, 0.4)]);
    let fade = g.ss(fade, 0.35, 0.8);
    let t = g.sum(0.0, &[(thread, 0.6), (fibre, 0.4)]);
    let blue = g.ramp(t, [0.17, 0.26, 0.44], [0.27, 0.37, 0.56]);
    let washed = g.col([0.5, 0.62, 0.76]);
    let k = g.mul(fade, 0.65);
    let indigo = g.mixc(blue, washed, k);
    let weft = g.ramp(thread, [0.72, 0.72, 0.68], [0.86, 0.86, 0.82]);
    let weft_amount = g.sum(0.0, &[(up, -0.8), (fade, 0.2)]);
    let weft_amount = g.sum(0.8, &[(weft_amount, 1.0)]);
    let c = g.mixc(indigo, weft, weft_amount);
    let f = g.sum(0.75, &[(round, 0.25)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5 - 0.05, &[(round, 0.07), (up, 0.03), (fibre, 0.012)]);
    let r = g.sum(0.86, &[(fibre, 0.06), (fade, -0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.96, 0.98], dull: 0.05, fade: 0.8, film: Some(look([0.7, 0.74, 0.8], 0.9, 0.0)), reach: 0.5, patches: 6, grime: 0.45, scuff: Some(look([0.82, 0.84, 0.84], 0.85, 0.0)), polish: 0.5, flatten: 0.3, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Silk: satin in peacock teal, threads too fine to see, soft folds draping across, and a
/// sheen that streaks along the cloth where the folds catch the light.
fn silk(g: &mut G) -> Made {
    let fold_a = g.lines(3, 0.5, 951, [1.0, 0.0, 0.3, 1.0], None);
    let fold_b = g.lines(5, 0.6, 952, [0.7, 0.3, 0.1, 1.0], None);
    let drape = g.sum(0.0, &[(fold_a, 0.65), (fold_b, 0.35)]);
    let thread = g.lines(420, 0.04, 953, UP, None);
    let sheen = streaks(g, 6, 8.0, 90.0, 954);
    let t = g.sum(0.0, &[(drape, 0.75), (thread, 0.1), (sheen, 0.15)]);
    let t = g.ss(t, 0.2, 0.85);
    let c = g.ramp(t, [0.03, 0.2, 0.22], [0.2, 0.64, 0.62]);
    let h = g.sum(0.5 - 0.02, &[(drape, 0.07), (thread, 0.004)]);
    let r = g.sum(0.4, &[(t, -0.22), (thread, 0.1), (sheen, -0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.92, 0.9, 0.82], dull: 0.15, fade: 0.55, film: Some(look([0.5, 0.45, 0.36], 0.7, 0.0)), reach: 0.3, patches: 8, grime: 0.35, polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx { sheen: Some(g.k(0.3)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Nylon ripstop: a very fine, tight orange weave with a heavier thread every few threads in a
/// square grid, and a faint plastic gloss.
fn nylon(g: &mut G) -> Made {
    let mut t = plain(g, &Plain { count: 110, seed: 961, warp: [[0.72, 0.28, 0.06], [0.9, 0.42, 0.1]], weft: [[0.7, 0.26, 0.05], [0.88, 0.4, 0.09]], slub: 0.1, fuzz: 0.0, rough: 0.42, depth: 0.04 });
    let gx = g.waves(true, 10.0, 0.0, None);
    let gy = g.waves(true, 0.0, 10.0, None);
    let lx = g.ss(gx, 0.12, 0.04);
    let ly = g.ss(gy, 0.12, 0.04);
    let grid = g.max_v(lx, ly);
    let pale = g.col([0.96, 0.52, 0.18]);
    let k = g.mul(grid, 0.18);
    t.c = g.mixc(t.c, pale, k);
    t.h = g.sum(0.0, &[(t.h, 1.0), (grid, 0.025)]);
    t.r = g.sum(0.0, &[(t.r, 1.0), (grid, -0.1)]);
    let ages = Weathering { tone: [0.95, 0.92, 0.88], dull: 0.2, fade: 0.55, film: Some(look([0.55, 0.38, 0.2], 0.7, 0.0)), reach: 0.3, patches: 8, grime: 0.4, scuff: Some(look([0.92, 0.6, 0.3], 0.55, 0.0)), polish: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: t, trans: None, ages }
}

/// Polyester: a fine jersey knit in a heathered grey, the tiny V stitches lying flat and a
/// little sheen on them, with a few pills.
fn polyester(g: &mut G) -> Made {
    let ridge = knit_ridge(g, 56.0, 64.0, 2.2);
    let heather = g.noise(240, 2, 971);
    let blotch = g.noise(6, 3, 972);
    let t = g.sum(0.0, &[(ridge, 0.55), (heather, 0.3), (blotch, 0.15)]);
    let c = g.ramp(t, [0.26, 0.27, 0.3], [0.64, 0.65, 0.68]);
    let pill = dots(g, 40, 973, 0.22, 0.12);
    let lint = g.col([0.76, 0.76, 0.78]);
    let k = g.mul(pill, 0.7);
    let c = g.mixc(c, lint, k);
    let h = g.sum(0.5 - 0.02, &[(ridge, 0.04), (pill, 0.01), (heather, 0.006)]);
    let r = g.sum(0.58, &[(ridge, -0.14), (heather, 0.08), (pill, 0.15)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.95, 0.95, 0.95], dull: 0.15, fade: 0.5, film: Some(look([0.62, 0.62, 0.62], 0.9, 0.0)), reach: 0.3, patches: 9, grime: 0.45, polish: 0.0, flatten: 0.5, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Felt: wool pressed into a mat, no threads at all, only a haze of fibres lying every way,
/// flat, dense and dull, in forest green.
fn felt(g: &mut G) -> Made {
    let a = streaks(g, 120, 4.0, 0.0, 981);
    let b = streaks(g, 120, 4.0, 90.0, 982);
    let c1 = streaks(g, 120, 4.0, 45.0, 983);
    let d = streaks(g, 120, 4.0, 135.0, 984);
    let mat = g.sum(0.0, &[(a, 0.25), (b, 0.25), (c1, 0.25), (d, 0.25)]);
    let mat = g.ss(mat, 0.3, 0.7);
    let strays = g.one(Node::Fibres { count: 120, length: 0.07, seed: 985 }, &[]);
    let tone = g.noise(5, 3, 986);
    let t = g.sum(0.0, &[(mat, 0.6), (tone, 0.25), (strays, 0.15)]);
    let c = g.ramp(t, [0.07, 0.2, 0.11], [0.2, 0.42, 0.24]);
    let h = g.sum(0.5 - 0.01, &[(mat, 0.025), (strays, 0.01), (tone, 0.008)]);
    let r = g.sum(0.95, &[(mat, -0.03)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.9, 0.85], dull: 0.02, fade: 0.55, film: Some(look([0.5, 0.52, 0.4], 0.98, 0.0)), reach: 0.35, patches: 10, grime: 0.55, polish: 0.0, flatten: 0.6, ..AGES };
    Made { fx: super::Fx { sheen: Some(g.k(0.15)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Velvet: a short dense pile in deep burgundy, brushed patches where it's been crushed one
/// way or the other catching light differently, and a matt, soft look.
fn velvet(g: &mut G) -> Made {
    let pile = g.noise(260, 2, 991);
    let nap = streaks(g, 90, 3.0, 80.0, 992);
    let crush = g.noise(3, 4, 993);
    let crush = g.ss(crush, 0.25, 0.75);
    let n3 = g.noise(7, 3, 994);
    let t = g.sum(0.0, &[(crush, 0.6), (n3, 0.15), (nap, 0.15), (pile, 0.1)]);
    let c = g.ramp(t, [0.2, 0.02, 0.06], [0.5, 0.07, 0.16]);
    let h = g.sum(0.5 - 0.01, &[(nap, 0.015), (pile, 0.01), (crush, 0.012)]);
    let r = g.sum(0.9, &[(crush, -0.2), (pile, 0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.92, 0.88, 0.86], dull: 0.05, fade: 0.5, film: Some(look([0.35, 0.18, 0.18], 0.9, 0.0)), reach: 0.35, patches: 8, grime: 0.5, polish: 0.0, flatten: 0.8, ..AGES };
    Made { fx: super::Fx { sheen: Some(g.k(0.4)), ..super::Fx::NONE }, tex: Tex { c, h, r, m }, trans: None, ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["fabric", "cloth"];
    vec![
        Entry { slug: "fabric-wool-knit", name: "Wool knit", group: "Fabric", tags: T, build: wool },
        Entry { slug: "fabric-cotton", name: "Cotton", group: "Fabric", tags: T, build: cotton },
        Entry { slug: "fabric-linen", name: "Linen", group: "Fabric", tags: T, build: linen },
        Entry { slug: "fabric-denim", name: "Denim", group: "Fabric", tags: T, build: denim },
        Entry { slug: "fabric-silk", name: "Silk", group: "Fabric", tags: T, build: silk },
        Entry { slug: "fabric-nylon", name: "Nylon", group: "Fabric", tags: T, build: nylon },
        Entry { slug: "fabric-polyester", name: "Polyester", group: "Fabric", tags: T, build: polyester },
        Entry { slug: "fabric-felt", name: "Felt", group: "Fabric", tags: T, build: felt },
        Entry { slug: "fabric-canvas", name: "Canvas", group: "Fabric", tags: T, build: canvas },
        Entry { slug: "fabric-velvet", name: "Velvet", group: "Fabric", tags: T, build: velvet },
    ]
}
