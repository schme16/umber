//! Glass: clear, frosted, tinted and bottle green. Glass is smooth and see-through, so most of
//! what tells one from another is its tint, how rough its face is, and how much light it lets
//! through.

use super::super::dsl::{G, Tex};
use super::{Entry, Made};
use crate::materials::{AGES, Weathering, look};

/// Glass of a colour, letting `pass` of the light through, rough by `rough`, with a frosting
/// of fine grain where `frost` is above 0.
fn glass(g: &mut G, tint: [f32; 3], pass: f32, rough: f32, frost: f32) -> Made {
    // A slow wave in the pane (old glass is never quite flat), faint seeds of air, and the
    // grain of a frosted face.
    let wave = g.lines(3, 0.3, 501, [1.0, 0.0, 0.0, 1.0], None);
    let n96 = g.noise(96, 1, 502);
    let seeds = g.ss(n96, 0.9, 0.95);
    let grain = g.noise(220, 2, 503);
    let lit = tint.map(|v| (v * 1.15).min(1.0));
    let tone = g.noise(3, 3, 504);
    let base = g.ramp(tone, tint, lit);
    let pale = g.col([0.9, 0.92, 0.93]);
    let fk = g.k(frost * 0.2);
    let c = g.mixc(base, pale, fk);
    let h = g.sum(0.5, &[(wave, 0.01), (seeds, -0.01), (grain, 0.04 * frost)]);
    let r = g.sum(rough, &[(grain, 0.25 * frost), (seeds, 0.05)]);
    let m = g.k(0.0);
    let t = g.sum(pass, &[(grain, -0.1 * frost), (seeds, -0.1)]);
    let ages = Weathering { dull: 0.2, grime: 0.5, film: Some(look([0.8, 0.8, 0.78], 0.6, 0.0)), reach: 0.4, patches: 6, scuff: Some(look([0.85, 0.87, 0.88], 0.5, 0.0)), polish: 0.0, ..AGES };
    Made { fx: super::Fx::NONE, tex: Tex { c, h, r, m }, trans: Some(t), ages }
}

pub fn entries() -> Vec<Entry> {
    const T: &[&str] = &["glass", "see-through"];
    vec![
        Entry { slug: "glass-clear", name: "Clear glass", group: "Glass", tags: T, build: |g| glass(g, [0.85, 0.9, 0.9], 0.92, 0.03, 0.0) },
        Entry { slug: "glass-frosted", name: "Frosted glass", group: "Glass", tags: T, build: |g| glass(g, [0.86, 0.9, 0.9], 0.85, 0.35, 1.0) },
        Entry { slug: "glass-tinted", name: "Tinted glass", group: "Glass", tags: T, build: |g| glass(g, [0.45, 0.5, 0.52], 0.75, 0.04, 0.0) },
        Entry { slug: "glass-bottle-green", name: "Bottle green glass", group: "Glass", tags: T, build: |g| glass(g, [0.22, 0.58, 0.28], 0.8, 0.05, 0.0) },
    ]
}
