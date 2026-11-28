//! Smart masks that stay live: a layer's mask kept as a recipe (which bake it reads, how much
//! of it shows, how hard the edge is, how far it spreads, how much noise breaks it up, a final
//! levels and blur) that is worked out again whenever a slider moves or the model is baked
//! again. Hand painting on the mask rides on top: what you painted is the difference between
//! the mask as it is now and as the recipe last made it, and that difference is laid onto each
//! new result.

use crate::bake::MaskFrom;

/// What the masks are made from: a texture set's bakes, as bytes.
pub struct Inputs<'a> {
    pub size: u32,
    pub ao: &'a [u8],
    pub curvature: &'a [u8],
    pub thickness: &'a [u8],
    pub normal: &'a [u8],
    pub up: &'a [u8],
}

/// How a smart mask is made. The defaults give what the one-shot masks always gave.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MaskRecipe {
    pub from: MaskFrom,
    /// -1 to 1: more (above 0) or less of the layer shows, as if the bake were a little stronger.
    pub amount: f32,
    /// How hard the edge between shown and hidden is: 1 as it always was, higher is harder.
    pub contrast: f32,
    /// Texels the mask grows and softens outwards, at a 2048 set.
    pub spread: f32,
    /// 0 to 1: how much noise breaks the edge up, so wear is ragged rather than a clean line.
    pub breakup: f32,
    /// Blobs of the noise across the texture, and which noise.
    pub breakup_scale: f32,
    pub seed: u32,
    /// Levels on the result: black point, white point, and gamma (above 1 lifts the middle).
    pub levels: [f32; 3],
    /// Texels of blur on the result, at a 2048 set.
    pub blur: f32,
}

impl Default for MaskRecipe {
    fn default() -> Self {
        MaskRecipe { from: MaskFrom::Edges, amount: 0.0, contrast: 1.0, spread: 0.0, breakup: 0.0, breakup_scale: 24.0, seed: 1, levels: [0.0, 1.0, 1.0], blur: 0.0 }
    }
}

impl MaskRecipe {
    pub fn new(from: MaskFrom) -> Self {
        MaskRecipe { from, ..Default::default() }
    }

    /// The generator's own ramp from a bake's value (0 to 1) to the mask: where it starts to
    /// show and where it's fully shown, and whether it's the low values that show.
    fn ramp(&self) -> (f32, f32, bool) {
        match self.from {
            MaskFrom::Edges => (0.53, 0.7, false),
            MaskFrom::Crevices => (0.15, 0.6, true),
            MaskFrom::Thin => (0.3, 0.9, false),
            MaskFrom::FacingUp => (0.72, 0.9, false),
            MaskFrom::LowDown => (0.6, 0.92, true),
        }
    }

    /// The mask's grey from `b`, white showing the layer.
    pub fn evaluate(&self, b: &Inputs) -> Vec<u8> {
        let size = b.size as usize;
        let (lo, hi, flip) = self.ramp();
        let shift = self.amount.clamp(-1.0, 1.0) * 0.25;
        // Where it starts to show and where it's all shown; the generator's own when unchanged.
        let (from, to) = if self.contrast == 1.0 {
            (lo - shift, hi - shift)
        } else {
            let half = ((hi - lo) * 0.5 / self.contrast.max(0.05)).max(0.002);
            ((lo + hi) * 0.5 - shift - half, (lo + hi) * 0.5 - shift + half)
        };
        let breakup = self.breakup.clamp(0.0, 1.0) * 0.7;
        let noise = (breakup > 0.0).then(|| Noise::new(self.seed, self.breakup_scale.max(1.0)));
        let value = |i: usize| -> f32 {
            let v = match self.from {
                MaskFrom::Edges => b.curvature[i],
                MaskFrom::Crevices => b.ao[i],
                MaskFrom::Thin => b.thickness[i],
                MaskFrom::FacingUp => b.normal[i * 3 + 1],
                MaskFrom::LowDown => b.up[i],
            };
            (if flip { 255 - v } else { v }) as f32 / 255.0
        };
        let mut out = vec![0u8; size * size];
        par_rows(&mut out, size, |y, row| {
            for (x, o) in row.iter_mut().enumerate() {
                let mut v = value(y * size + x);
                if let Some(n) = &noise {
                    v += (n.fbm(x as f32 / size as f32, y as f32 / size as f32) - 0.5) * breakup;
                }
                *o = (crate::brush_texture::smoothstep(from, to, v) * 255.0).round() as u8;
            }
        });
        // Texels of a 2048 set; a bigger set spreads over more of them.
        let scale = size as f32 / 2048.0;
        if self.spread > 0.0 {
            // Grown, not just blurred: a blur fades the edge in, the gain pulls the middle of
            // it outwards.
            let r = self.spread * scale;
            crate::selection::feather(&mut out, size, r);
            let gain = 1.0 + self.spread / 6.0;
            for o in &mut out {
                *o = (*o as f32 * gain).min(255.0) as u8;
            }
        }
        let [black, white, gamma] = self.levels;
        if self.levels != [0.0, 1.0, 1.0] {
            let table: [u8; 256] = std::array::from_fn(|v| {
                let t = ((v as f32 / 255.0 - black) / (white - black).max(0.001)).clamp(0.0, 1.0);
                (t.powf(1.0 / gamma.max(0.05)) * 255.0).round() as u8
            });
            for o in &mut out {
                *o = table[*o as usize];
            }
        }
        if self.blur > 0.0 {
            crate::selection::feather(&mut out, size, self.blur * scale);
        }
        out
    }
}

/// The mask as the recipe makes it now, with the hand painting kept: `current` is the mask as
/// it stands (generated and painted), `last` what the recipe made before. Differences that small
/// are the bake's own rounding, not paint.
pub fn with_paint(generated: &[u8], last: &[u8], current: &[u8]) -> Vec<u8> {
    if last.len() != generated.len() || current.len() != generated.len() {
        return generated.to_vec();
    }
    generated
        .iter()
        .zip(last.iter().zip(current))
        .map(|(&g, (&l, &c))| {
            let d = c as i32 - l as i32;
            if d.abs() < 6 { g } else { (g as i32 + d).clamp(0, 255) as u8 }
        })
        .collect()
}

/// A layer's smart mask: the recipe, and what it last made, to tell paint from it.
#[derive(Clone)]
pub struct SmartMask {
    pub recipe: MaskRecipe,
    /// What the recipe made last time (none just after opening a project, until it is worked
    /// out again).
    pub last: Option<std::rc::Rc<Vec<u8>>>,
}

/// Run `f` over each row of a `size` wide grey map, on as many threads as there are cores.
fn par_rows(out: &mut [u8], size: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let rows_per = size.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (k, chunk) in out.chunks_mut(rows_per * size).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (j, row) in chunk.chunks_mut(size).enumerate() {
                    f(k * rows_per + j, row);
                }
            });
        }
    });
}

/// Value noise in four octaves: the grunge that breaks an edge up.
struct Noise {
    seed: u32,
    scale: f32,
}

impl Noise {
    fn new(seed: u32, scale: f32) -> Self {
        Noise { seed, scale }
    }

    fn hash(&self, x: i32, y: i32, octave: u32) -> f32 {
        let mut h = (x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263) ^ self.seed.wrapping_mul(2246822519) ^ octave.wrapping_mul(3266489917);
        h = (h ^ (h >> 13)).wrapping_mul(1274126177);
        h ^= h >> 16;
        (h & 0xffff) as f32 / 65535.0
    }

    /// 0 to 1, from the position in the texture (0 to 1 each way).
    fn fbm(&self, u: f32, v: f32) -> f32 {
        let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
        let mut freq = self.scale;
        for octave in 0..4 {
            let (x, y) = (u * freq, v * freq);
            let (xi, yi) = (x.floor(), y.floor());
            let (fx, fy) = (x - xi, y - yi);
            let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
            let (xi, yi) = (xi as i32, yi as i32);
            let a = self.hash(xi, yi, octave);
            let b = self.hash(xi + 1, yi, octave);
            let c = self.hash(xi, yi + 1, octave);
            let d = self.hash(xi + 1, yi + 1, octave);
            let top = a + (b - a) * sx;
            let bottom = c + (d - c) * sx;
            sum += (top + (bottom - top) * sy) * amp;
            norm += amp;
            amp *= 0.5;
            freq *= 2.0;
        }
        sum / norm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bakes where only the curvature (and the occlusion, the same) is given; the rest is flat.
    struct Fake {
        curvature: Vec<u8>,
        normal: Vec<u8>,
        size: u32,
    }

    fn bakes(size: u32, curvature: impl Fn(usize) -> u8) -> Fake {
        let n = (size * size) as usize;
        Fake { curvature: (0..n).map(curvature).collect(), normal: vec![128; n * 3], size }
    }

    impl Fake {
        fn inputs(&self) -> Inputs<'_> {
            Inputs { size: self.size, ao: &self.curvature, curvature: &self.curvature, thickness: &self.curvature, normal: &self.normal, up: &self.curvature }
        }
        fn eval(&self, r: MaskRecipe) -> Vec<u8> {
            r.evaluate(&self.inputs())
        }
    }

    #[test]
    fn the_plain_recipe_gives_what_the_one_shot_mask_gave() {
        let b = bakes(32, |i| (i * 7 % 256) as u8);
        assert_eq!(b.eval(MaskRecipe::new(MaskFrom::Edges)), MaskFrom::Edges.mask_of(&b.inputs()));
        assert_eq!(b.eval(MaskRecipe::new(MaskFrom::Crevices)), MaskFrom::Crevices.mask_of(&b.inputs()));
        assert_eq!(b.eval(MaskRecipe::new(MaskFrom::LowDown)), MaskFrom::LowDown.mask_of(&b.inputs()));
    }

    #[test]
    fn amount_shows_more_and_contrast_hardens() {
        let b = bakes(32, |i| (i % 32 * 8) as u8);
        let plain = b.eval(MaskRecipe::new(MaskFrom::Edges));
        let more = b.eval(MaskRecipe { amount: 0.5, ..MaskRecipe::new(MaskFrom::Edges) });
        let less = b.eval(MaskRecipe { amount: -0.5, ..MaskRecipe::new(MaskFrom::Edges) });
        let sum = |m: &[u8]| m.iter().map(|&v| v as u32).sum::<u32>();
        assert!(sum(&more) > sum(&plain) && sum(&plain) > sum(&less), "{} {} {}", sum(&more), sum(&plain), sum(&less));
        let hard = b.eval(MaskRecipe { contrast: 5.0, ..MaskRecipe::new(MaskFrom::Edges) });
        let in_between = |m: &[u8]| m.iter().filter(|&&v| v > 20 && v < 235).count();
        assert!(in_between(&hard) < in_between(&plain), "a harder edge has fewer greys");
    }

    #[test]
    fn spread_grows_and_breakup_roughens() {
        // One bright texel in the middle of a dark map.
        let b = bakes(64, |i| if (28..36).contains(&(i % 64)) && (28..36).contains(&(i / 64)) { 255 } else { 0 });
        let one = |m: &[u8]| m.iter().filter(|&&v| v > 128).count();
        let plain = b.eval(MaskRecipe::new(MaskFrom::Edges));
        let spread = b.eval(MaskRecipe { spread: 200.0, ..MaskRecipe::new(MaskFrom::Edges) });
        assert_eq!(one(&plain), 64);
        assert!(one(&spread) > 64, "grown past its block");
        // A flat grey at the ramp's middle: noise makes it uneven, and the same seed makes the same.
        let flat = bakes(64, |_| 158);
        let a = MaskRecipe { breakup: 1.0, ..MaskRecipe::new(MaskFrom::Edges) };
        let (m1, m2) = (flat.eval(a), flat.eval(a));
        assert_eq!(m1, m2);
        assert!(m1.iter().max() > m1.iter().min(), "not flat any more");
        assert_ne!(m1, flat.eval(MaskRecipe { seed: 9, ..a }), "another seed, another grunge");
    }

    #[test]
    fn levels_and_blur_act_on_the_result() {
        let b = bakes(32, |i| (i % 32 * 8) as u8);
        let plain = b.eval(MaskRecipe::new(MaskFrom::Edges));
        let lifted = b.eval(MaskRecipe { levels: [0.0, 0.5, 1.0], ..MaskRecipe::new(MaskFrom::Edges) });
        assert!(lifted.iter().zip(&plain).all(|(l, p)| l >= p), "a lower white point only brightens");
        let blurred = b.eval(MaskRecipe { blur: 300.0, ..MaskRecipe::new(MaskFrom::Edges) });
        assert_ne!(blurred, plain);
    }

    /// How long a full recipe takes at 2048 and 4096 (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn timing() {
        for size in [2048u32, 4096] {
            let b = bakes(size, |i| (i * 7 % 256) as u8);
            let r = MaskRecipe { amount: 0.2, contrast: 2.0, spread: 12.0, breakup: 0.6, levels: [0.1, 0.9, 1.2], blur: 4.0, ..MaskRecipe::new(MaskFrom::Edges) };
            let t = std::time::Instant::now();
            let _ = b.eval(r);
            eprintln!("{size}: full recipe in {:?}", t.elapsed());
            let t = std::time::Instant::now();
            let _ = b.eval(MaskRecipe { amount: 0.2, ..MaskRecipe::new(MaskFrom::Edges) });
            eprintln!("{size}: amount only in {:?}", t.elapsed());
        }
    }

    #[test]
    fn paint_survives_a_new_result() {
        let last = vec![10u8, 10, 10, 200];
        // Painted: texel 1 brought up to 100, texel 3 knocked down to 20; texel 0 is rounding.
        let current = vec![12u8, 100, 10, 20];
        let generated = vec![50u8, 50, 50, 255];
        assert_eq!(with_paint(&generated, &last, &current), vec![50, 140, 50, 75]);
        // Nothing known of the last result: the new one as it is.
        assert_eq!(with_paint(&generated, &[], &current), generated);
    }
}
