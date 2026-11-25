//! Paper and board: writing paper, kraft paper, corrugated cardboard, newsprint with its
//! faint print, and parchment. All thin, dry and fibrous, so what sets them apart is colour,
//! how the fibres show, and the creases and wrinkles.

use super::super::dsl::{G, Tex, V};
use super::{Entry, Made};
use crate::graph::Node;
use crate::materials::{AGES, Weathering, look};

/// A sheet of paper.
#[derive(Clone, Copy)]
struct Sheet {
    lo: [f32; 3],
    hi: [f32; 3],
    /// How strongly the fibres show, 0..1, and the angles the fibres lie at (degrees).
    fibre: f32,
    angles: [f32; 2],
    /// Soft creases, 0..1.
    crease: f32,
    /// Dark specks of bark and dirt in the pulp, 0..1.
    specks: f32,
    rough: f32,
    seed: u32,
}

const PAPER: Sheet = Sheet { lo: [0.9, 0.89, 0.85], hi: [0.95, 0.94, 0.9], fibre: 0.8, angles: [8.0, 76.0], crease: 0.8, specks: 0.0, rough: 0.82, seed: 5100 };
const KRAFT: Sheet = Sheet { lo: [0.58, 0.42, 0.27], hi: [0.68, 0.52, 0.34], fibre: 1.0, angles: [4.0, -9.0], crease: 0.6, specks: 1.0, rough: 0.88, seed: 5200 };
const NEWS: Sheet = Sheet { lo: [0.7, 0.69, 0.65], hi: [0.79, 0.78, 0.74], fibre: 0.9, angles: [90.0, 80.0], crease: 0.3, specks: 0.6, rough: 0.9, seed: 5300 };

/// What every sheet shares: fibres lying across each other, creases, and a mottled tone.
/// Returns the surface and the fibre value (for the ones that add more on top).
fn sheet(g: &mut G, s: &Sheet) -> (Tex, V) {
    let sd = s.seed;
    let fa = g.one(Node::Streaks { scale: 14, stretch: 12.0, angle: s.angles[0], seed: sd + 1 }, &[]);
    let fb = g.one(Node::Streaks { scale: 14, stretch: 12.0, angle: s.angles[1], seed: sd + 2 }, &[]);
    let fibre = g.sum(0.0, &[(fa, 0.5), (fb, 0.5)]);
    let fine = g.noise(240, 2, sd + 3);
    let blot = g.noise(4, 3, sd + 4);
    // Creases: thin soft lines in a few places.
    let l = g.lines(5, 0.3, sd + 5, [1.0, 0.0, 1.0, 1.0], None);
    let d = g.diff_k(l, 0.5);
    let line = g.ss(d, 0.035, 0.0);
    let gate = g.noise(3, 2, sd + 6);
    let where_ = g.ss(gate, 0.45, 0.65);
    let crease = g.mulv(line, where_);
    let base = g.ramp(blot, s.lo, s.hi);
    let n = g.noise(70, 1, sd + 7);
    let speck = g.ss(n, 0.88, 0.94);
    let speck = g.mul(speck, s.specks);
    let f = g.sum(0.94 - 0.02 * s.fibre, &[(fibre, 0.12 * s.fibre), (fine, 0.06), (crease, -0.07 * s.crease), (speck, -0.25)]);
    let c = g.tint(base, f);
    let h = g.sum(0.5, &[(fibre, 0.01 * s.fibre), (fine, 0.004), (crease, -0.025 * s.crease), (speck, 0.004)]);
    let r = g.sum(s.rough - 0.04, &[(fibre, 0.08), (fine, 0.04)]);
    let m = g.k(0.0);
    (Tex { c, h, r, m }, fibre)
}

/// How paper ages: it yellows, foxes with brown spots, gathers grime, and wear leaves pale
/// fibre where it's rubbed.
fn paper_ages(tone: [f32; 3], fox: [f32; 3]) -> Weathering {
    Weathering { tone, dull: 0.1, fade: 0.0, film: Some(look(fox, 0.9, 0.0)), reach: 0.28, patches: 22, grime: 0.35, scuff: Some(look([0.88, 0.85, 0.78], 0.9, 0.0)), polish: 0.0, ..AGES }
}

fn plain(g: &mut G, s: &Sheet, tone: [f32; 3]) -> Made {
    let (tex, _) = sheet(g, s);
    Made { fx: super::Fx::NONE, tex, trans: None, ages: paper_ages(tone, [0.5, 0.36, 0.2]) }
}

/// Newsprint: grey paper with the ghost of columns of print.
fn newsprint(g: &mut G) -> Made {
    let (t, _) = sheet(g, &NEWS);
    let sd = 5350;
    // Lines of type: rows, broken into words, in a few columns with gaps between.
    let rows = g.waves(false, 0.0, 44.0, None);
    let row = g.ss(rows, 0.72, 0.92);
    let words = g.one(Node::Streaks { scale: 34, stretch: 1.5, angle: 0.0, seed: sd + 1 }, &[]);
    let word = g.ss(words, 0.42, 0.5);
    let cols = g.waves(false, 5.0, 0.0, None);
    let column = g.ss(cols, 0.15, 0.3);
    let para = g.noise(3, 2, sd + 2);
    let para = g.ss(para, 0.25, 0.4);
    let text = g.mulv(row, word);
    let text = g.mulv(text, column);
    let text = g.mulv(text, para);
    let f = g.one_minus(text, 0.3);
    let c = g.tint(t.c, f);
    let h = g.sum(0.0, &[(t.h, 1.0), (text, -0.004)]);
    let r = g.sum(0.0, &[(t.r, 1.0), (text, -0.05)]);
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m: t.m }, trans: None, ages: paper_ages([1.0, 0.86, 0.6], [0.55, 0.42, 0.24]) }
}

/// Corrugated cardboard seen on its flutes: rounded arches side by side with sharp valleys,
/// each its own shade, the liner's fibres across them, a little crushed.
fn corrugated(g: &mut G) -> Made {
    let sd = 5400;
    let x = g.waves(true, 1.0, 0.0, None);
    let u = g.mul(x, 14.0);
    let fr = g.frac(u);
    let flute = g.sum(0.0, &[(u, 1.0), (fr, -1.0)]);
    let id = g.rand(flute, sd + 1);
    let s = g.sum(-1.0, &[(fr, 2.0)]);
    let s2 = g.mulv(s, s);
    let open = g.sum(1.0, &[(s2, -1.0)]);
    let arch = g.pow(open, 0.5);
    let fibre = g.one(Node::Streaks { scale: 10, stretch: 24.0, angle: 0.0, seed: sd + 2 }, &[]);
    let fine = g.noise(200, 2, sd + 3);
    let blot = g.noise(3, 3, sd + 4);
    let crush = g.noise(5, 3, sd + 5);
    let crush = g.ss(crush, 0.55, 0.8);
    let base = g.ramp(blot, [0.58, 0.42, 0.26], [0.68, 0.52, 0.34]);
    let lean = g.sum(0.0, &[(s, 0.05)]);
    let f = g.sum(0.7, &[(arch, 0.3), (id, 0.08), (fibre, 0.12), (fine, 0.05), (lean, 1.0), (crush, -0.1)]);
    let c = g.tint(base, f);
    let h = g.sum(0.4, &[(arch, 0.18), (fibre, 0.01), (crush, -0.05), (fine, 0.005)]);
    let r = g.sum(0.82, &[(fibre, 0.08), (fine, 0.05)]);
    let m = g.k(0.0);
    let ages = Weathering { tone: [0.9, 0.88, 0.82], dull: 0.08, fade: 0.2, film: Some(look([0.3, 0.24, 0.17], 0.9, 0.0)), reach: 0.4, patches: 7, grime: 0.55, scuff: Some(look([0.72, 0.58, 0.4], 0.85, 0.0)), polish: 0.0, flatten: 0.4, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: None, ages }
}

/// Parchment: scraped skin, cream to honey, stained darker in patches, with the faint
/// network of veins and follicle dots, cockled in broad soft wrinkles. It lets a little light
/// through.
fn parchment(g: &mut G) -> Made {
    let sd = 5500;
    let blot = g.noise(3, 4, sd + 1);
    let stain = g.ss(blot, 0.5, 0.85);
    let fine = g.noise(180, 2, sd + 2);
    let wrinkle = g.noise(5, 4, sd + 3);
    let (_, gap, _) = g.cells(8, sd + 4, None);
    let net = g.ss(gap, 0.04, 0.0);
    let dots = g.noise(100, 1, sd + 5);
    let dots = g.ss(dots, 0.9, 0.95);
    let tone = g.noise(2, 3, sd + 6);
    let base = g.ramp(tone, [0.8, 0.68, 0.46], [0.88, 0.78, 0.56]);
    let dark = g.col([0.52, 0.38, 0.2]);
    let k = g.mul(stain, 0.45);
    let c = g.mixc(base, dark, k);
    let f = g.sum(0.94, &[(fine, 0.1), (net, -0.025), (dots, -0.1)]);
    let c = g.tint(c, f);
    let h = g.sum(0.5, &[(wrinkle, 0.05), (fine, 0.006), (net, -0.004)]);
    let r = g.sum(0.62, &[(fine, 0.08), (stain, 0.1), (wrinkle, 0.06)]);
    let m = g.k(0.0);
    let t = g.sum(0.14, &[(stain, -0.08), (tone, 0.04)]);
    let ages = Weathering { tone: [0.95, 0.85, 0.65], dull: 0.15, fade: 0.0, film: Some(look([0.42, 0.28, 0.14], 0.8, 0.0)), reach: 0.3, patches: 14, grime: 0.4, scuff: Some(look([0.86, 0.78, 0.6], 0.7, 0.0)), polish: 0.0, flatten: 0.2, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["paper", "board"];
    vec![
        Entry { slug: "paper-plain", name: "Paper", group: "Paper", tags: T, build: |g| plain(g, &PAPER, [1.0, 0.9, 0.7]) },
        Entry { slug: "paper-kraft", name: "Kraft paper", group: "Paper", tags: T, build: |g| plain(g, &KRAFT, [0.92, 0.88, 0.8]) },
        Entry { slug: "paper-corrugated-cardboard", name: "Corrugated cardboard", group: "Paper", tags: T, build: corrugated },
        Entry { slug: "paper-newsprint", name: "Newsprint", group: "Paper", tags: T, build: newsprint },
        Entry { slug: "paper-parchment", name: "Parchment", group: "Paper", tags: T, build: parchment },
    ]
}
