//! A material from one photo: the photo is made to tile (cut along the seam where its edges
//! agree best, so bricks and planks don't ghost), its lighting is taken out, and a height map,
//! a normal map, a roughness map and an ambient occlusion map are worked out from what's left,
//! with a metalness map when the material is metal. Each step has a slider, the preview follows them as you drag, and
//! Add keeps the four maps as one of your materials, the same as any other texture set.
//!
//! All of it is plain per-pixel work on the CPU, spread over every core: blurs are running
//! sums (the same cost at any radius), so a slider drag at the 512 preview takes a few
//! milliseconds and the full 2048 maps take a fraction of a second.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Align, Layout, Margin, Order, Rect, Vec2};

use crate::library;
use crate::theme::{self, pal};
use crate::widgets;

/// What the preview is worked out at. The sliders mean the same thing at any size (every
/// radius is a share of the width), so what you see is what the full-size maps get.
const PREVIEW: usize = 512;
/// The biggest side of a photo kept in memory; more than any map made from it.
const KEEP: u32 = 2048;

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    /// Which part of a photo that isn't square the square is cut from, 0 to 1 along its long side.
    pub slide: f32,
    /// How deep the overlap is where the photo is cut and joined to itself so it repeats, 0 for
    /// not at all.
    pub blend: f32,
    /// How much of the lighting (the bright side, shadows, vignette) is taken out.
    pub lighting: f32,
    /// Lighter is higher; off when it's the dark that's raised (light mortar between dark bricks).
    pub light_is_high: bool,
    /// Which sizes of feature make the height: 0 fine grain and pits, 1 whole bricks and big cracks.
    pub detail: f32,
    /// How much the height is blurred, to quieten the photo's own grain.
    pub smooth: f32,
    /// How far the height reaches from level.
    pub contrast: f32,
    /// How steep the normal map makes the height.
    pub normal: f32,
    /// The roughness a flat patch gets.
    pub rough: f32,
    /// How much busy patches are rougher than calm ones.
    pub variation: f32,
    /// How dark the pits and cracks are in the ambient occlusion map, 0 for none.
    pub ao: f32,
    /// How metal the material is, all over: 0 is no metalness map at all.
    pub metal: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { slide: 0.5, blend: 0.5, lighting: 0.8, light_is_high: true, detail: 0.5, smooth: 0.3, contrast: 1.0, normal: 1.5, rough: 0.7, variation: 0.5, ao: 0.5, metal: 0.0 }
    }
}

// ---------------------------------------------------------------- the photo

/// A photo as it was read, kept at most [`KEEP`] pixels on its short side.
pub struct Photo {
    pub name: String,
    image: image::RgbImage,
}

impl Photo {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let img = image::open(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))?.to_rgb8();
        let (w, h) = img.dimensions();
        anyhow::ensure!(w >= 16 && h >= 16, "the picture is too small");
        let short = w.min(h);
        let image = if short > KEEP {
            let k = KEEP as f32 / short as f32;
            image::imageops::resize(&img, ((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1), image::imageops::FilterType::Triangle)
        } else {
            img
        };
        Ok(Self { name: crate::material_maker::tidy_name(path), image })
    }

    pub fn is_square(&self) -> bool {
        self.image.width() == self.image.height()
    }

    /// The square cut from it, `n` pixels across, as linear colour.
    fn square(&self, n: usize, slide: f32) -> Vec<[f32; 3]> {
        let (w, h) = self.image.dimensions();
        let side = w.min(h);
        let (x, y) = if w > h { (((w - side) as f32 * slide.clamp(0.0, 1.0)).round() as u32, 0) } else { (0, ((h - side) as f32 * slide.clamp(0.0, 1.0)).round() as u32) };
        let cut = image::imageops::crop_imm(&self.image, x, y, side, side).to_image();
        let cut = if side as usize == n { cut } else { image::imageops::resize(&cut, n as u32, n as u32, image::imageops::FilterType::Triangle) };
        let lut = lut();
        cut.pixels().map(|p| [lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]]).collect()
    }
}

fn lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| crate::texset::srgb8_to_linear(i as u8)))
}

// ---------------------------------------------------------------- spreading work

fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16)
}

/// Run `f(row, its pixels)` over every row of `data`, a block of rows to a thread.
fn par_rows<T: Send>(data: &mut [T], row: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = data.len() / row;
    let t = if data.len() < 64 * 1024 { 1 } else { threads().min(rows) };
    let per = rows.div_ceil(t).max(1);
    if t == 1 {
        for (y, r) in data.chunks_mut(row).enumerate() {
            f(y, r);
        }
        return;
    }
    let f = &f;
    std::thread::scope(|scope| {
        for (i, block) in data.chunks_mut(per * row).enumerate() {
            scope.spawn(move || {
                for (j, r) in block.chunks_mut(row).enumerate() {
                    f(i * per + j, r);
                }
            });
        }
    });
}

// ---------------------------------------------------------------- blurring

/// One line averaged over `2r + 1` neighbours, the ends wrapping round (for a texture that
/// repeats) or repeating their last pixel.
fn box_line(line: &[f32], pad: &mut Vec<f32>, out: &mut [f32], r: usize, wrap: bool) {
    let n = line.len();
    let r = r.min(n / 2);
    pad.clear();
    if wrap {
        pad.extend_from_slice(&line[n - r..]);
        pad.extend_from_slice(line);
        pad.extend_from_slice(&line[..r]);
    } else {
        pad.extend(std::iter::repeat_n(line[0], r));
        pad.extend_from_slice(line);
        pad.extend(std::iter::repeat_n(line[n - 1], r));
    }
    let w = 2 * r + 1;
    let inv = 1.0 / w as f64;
    let mut sum: f64 = pad[..w].iter().map(|v| *v as f64).sum();
    out[0] = (sum * inv) as f32;
    for i in 1..n {
        sum += (pad[i + w - 1] - pad[i - 1]) as f64;
        out[i] = (sum * inv) as f32;
    }
}

fn transpose(src: &[f32], n: usize) -> Vec<f32> {
    let mut out = vec![0.0; n * n];
    par_rows(&mut out, n, |y, row| {
        for (x, v) in row.iter_mut().enumerate() {
            *v = src[x * n + y];
        }
    });
    out
}

/// A gaussian blur of an `n` by `n` plane, as three box blurs each way (close enough that
/// nobody can tell, and the cost doesn't grow with the radius).
fn gauss(src: &[f32], n: usize, sigma: f32, wrap: bool) -> Vec<f32> {
    gauss_xy(src, n, sigma, sigma, wrap)
}

/// [`gauss`] with its own sigma along the rows and down the columns.
fn gauss_xy(src: &[f32], n: usize, sx: f32, sy: f32, wrap: bool) -> Vec<f32> {
    if sx < 0.4 && sy < 0.4 {
        return src.to_vec();
    }
    let pass = |data: &mut [f32], sigma: f32| {
        if sigma < 0.4 {
            return;
        }
        let radii = box_radii(sigma);
        par_rows(data, n, |_, row| {
            let mut pad = Vec::new();
            let mut tmp = vec![0.0; n];
            for r in radii {
                box_line(row, &mut pad, &mut tmp, r, wrap);
                row.copy_from_slice(&tmp);
            }
        });
    };
    let mut a = src.to_vec();
    pass(&mut a, sx);
    let mut t = transpose(&a, n);
    pass(&mut t, sy);
    transpose(&t, n)
}

/// Radii of three boxes whose blur adds up to a gaussian of `sigma`.
fn box_radii(sigma: f32) -> [usize; 3] {
    let s2 = sigma * sigma;
    let ideal = (12.0 * s2 / 3.0 + 1.0).sqrt();
    let mut lo = ideal.floor() as i32;
    if lo % 2 == 0 {
        lo -= 1;
    }
    let lo = lo.max(1);
    let m = ((12.0 * s2 - 3.0 * (lo * lo) as f32 - 12.0 * lo as f32 - 9.0) / (-4.0 * lo as f32 - 4.0)).round() as i32;
    std::array::from_fn(|i| {
        let size = if (i as i32) < m { lo } else { lo + 2 };
        ((size - 1) / 2) as usize
    })
}

// ---------------------------------------------------------------- the work

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Look-at brightness, the grey a person sees a linear colour as.
fn seen(c: [f32; 3]) -> f32 {
    luma(c).max(0.0).powf(1.0 / 2.2)
}

/// Take the lighting out and make it tile: the first half of the work, which only the
/// photo, the crop, Join edges and Lighting change.
pub fn flatten(square: &[[f32; 3]], n: usize, s: &Settings) -> Vec<[f32; 3]> {
    let mut rgb = square.to_vec();
    if s.lighting > 0.001 {
        // What a big blur of the brightness says the light is doing, divided out.
        let y: Vec<f32> = rgb.iter().map(|c| luma(*c)).collect();
        let low = gauss(&y, n, n as f32 * 0.12, false);
        let mean = y.iter().sum::<f32>() / y.len() as f32;
        let floor = (mean * 0.05).max(1e-4);
        let amount = s.lighting;
        par_rows(&mut rgb, n, |yy, row| {
            for (x, c) in row.iter_mut().enumerate() {
                let g = (mean / low[yy * n + x].max(floor)).powf(amount).clamp(0.25, 4.0);
                *c = [c[0] * g, c[1] * g, c[2] * g];
            }
        });
    }
    if s.blend > 0.01 {
        tile(&mut rgb, n, s.blend);
    }
    rgb
}

/// Make the picture tile by cutting it along its cheapest seam, the way image quilting joins
/// patches: the picture continues past its right edge with its own left edge, and where the
/// two overlap a path is cut through the overlap that wanders wherever the two pictures
/// already agree best (down a mortar line between bricks, along the joint between planks).
/// Left of the cut comes the continuation, right of it the picture as it was, so nothing is
/// mixed: there are no ghosted double lines, only a join where the picture can't tell. Done
/// across and then down, it leaves a smaller square that repeats, which is stretched back to
/// the size it was. `blend` is how deep the overlap is, up to a fifth of the picture.
fn tile(rgb: &mut Vec<[f32; 3]>, n: usize, blend: f32) {
    let ov = ((blend.clamp(0.05, 1.0) * 0.2 * n as f32).round() as usize).clamp(4, n / 4);
    if n < 16 {
        return;
    }
    // Across: n rows of m = n - ov columns that wrap. Then the same down, on the turned picture.
    let m = n - ov;
    let across = cut_wrap(rgb, n, n, ov);
    let turned = transpose_rgb(&across, m, n);
    let down = cut_wrap(&turned, n, m, ov);
    // `down` is the turned square, m by m.
    let square = transpose_rgb(&down, m, m);
    *rgb = resize_wrap(&square, m, n);
}

/// A picture `w` wide and `h` tall (as rows of `w`) made to wrap across, `ov` columns narrower:
/// see [`tile`].
fn cut_wrap(img: &[[f32; 3]], w: usize, h: usize, ov: usize) -> Vec<[f32; 3]> {
    let m = w - ov;
    // How badly the continuation (columns m.. ) and the picture's own first columns disagree.
    let cost = |y: usize, x: usize| -> f32 {
        let (a, b) = (img[y * w + m + x], img[y * w + x]);
        (0..3).map(|c| (a[c] - b[c]) * (a[c] - b[c])).sum::<f32>()
    };
    // The cheapest way down through the overlap, one column either side per row. The cut sits
    // inside the overlap, so the continuation always starts the picture and the picture always
    // ends the overlap.
    // Not in the first half of the overlap, so there's always room to even out the light.
    let (lo, hi) = ((ov / 2).max(1), ov - 1);
    let mut total = vec![f32::MAX; h * ov];
    let mut from = vec![0u8; h * ov];
    for x in lo..=hi {
        total[x] = cost(0, x);
    }
    for y in 1..h {
        for x in lo..=hi {
            let mut best = (f32::MAX, 1u8);
            for (k, dx) in [(0u8, -1i32), (1, 0), (2, 1)] {
                let px = x as i32 + dx;
                if px < lo as i32 || px > hi as i32 {
                    continue;
                }
                let t = total[(y - 1) * ov + px as usize];
                if t < best.0 {
                    best = (t, k);
                }
            }
            total[y * ov + x] = best.0 + cost(y, x);
            from[y * ov + x] = best.1;
        }
    }
    let mut at = (lo..=hi).min_by(|&a, &b| total[(h - 1) * ov + a].total_cmp(&total[(h - 1) * ov + b])).unwrap_or(lo);
    let mut cut = vec![0usize; h];
    for y in (0..h).rev() {
        cut[y] = at;
        at = (at as i32 + from[y * ov + at] as i32 - 1) as usize;
    }
    // Where the two pictures are lit differently the cut would show as a step, so the
    // continuation is brightened or darkened to meet the picture at the cut, by nothing at the
    // edge it joins and the whole step at the cut. A gain, not a blend: nothing is mixed.
    let at = |y: usize, x: usize, k: usize| luma_of(img[y * w + if k == 0 { m + x } else { x }]);
    let step: Vec<f32> = (0..h)
        .map(|y| {
            let c = cut[y];
            // How the light differs a little way either side of the cut, over a wide enough patch
            // that a brick against a joint doesn't pass for a change in the light.
            let reach = (ov / 2).max(3);
            let (mut a, mut b) = (0.0, 0.0);
            for k in 0..reach {
                a += at(y, c.saturating_sub(1 + k), 0);
                b += at(y, (c + k).min(m - 1), 1);
            }
            ((b + 0.01) / (a + 0.01)).clamp(0.5, 2.0).ln()
        })
        .collect();
    let gain: Vec<f32> = (0..h)
        .map(|y| {
            let (lo, hi) = (y.saturating_sub(16), (y + 16).min(h - 1));
            (step[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32).exp()
        })
        .collect();
    let mut out = Vec::with_capacity(m * h);
    for y in 0..h {
        for x in 0..m {
            let c = if x < ov && x < cut[y] {
                let g = gain[y].powf((x + 1) as f32 / cut[y] as f32);
                img[y * w + m + x].map(|v| v * g)
            } else {
                img[y * w + x]
            };
            out.push(c);
        }
    }
    out
}

fn luma_of(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `src` (`w` wide, `h` tall) turned over its diagonal.
fn transpose_rgb(src: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + y] = src[y * w + x];
        }
    }
    out
}

/// A square picture of side `m` that wraps, drawn `n` by `n` (cubic, so it stays sharp, and
/// wrapping, so it still tiles).
fn resize_wrap(src: &[[f32; 3]], m: usize, n: usize) -> Vec<[f32; 3]> {
    if m == n {
        return src.to_vec();
    }
    let k = m as f32 / n as f32;
    let weight = |t: f32| -> f32 {
        // Catmull-Rom.
        let t = t.abs();
        if t < 1.0 { 1.5 * t * t * t - 2.5 * t * t + 1.0 } else if t < 2.0 { -0.5 * t * t * t + 2.5 * t * t - 4.0 * t + 2.0 } else { 0.0 }
    };
    let mut out = vec![[0.0f32; 3]; n * n];
    par_rows(&mut out, n, |y, row| {
        let fy = (y as f32 + 0.5) * k - 0.5;
        let y0 = fy.floor() as i32;
        let wy: [f32; 4] = std::array::from_fn(|i| weight(fy - (y0 - 1 + i as i32) as f32));
        for (x, px) in row.iter_mut().enumerate() {
            let fx = (x as f32 + 0.5) * k - 0.5;
            let x0 = fx.floor() as i32;
            let wx: [f32; 4] = std::array::from_fn(|i| weight(fx - (x0 - 1 + i as i32) as f32));
            let mut acc = [0.0f32; 3];
            for (j, wyj) in wy.iter().enumerate() {
                let sy = (y0 - 1 + j as i32).rem_euclid(m as i32) as usize;
                for (i, wxi) in wx.iter().enumerate() {
                    let sx = (x0 - 1 + i as i32).rem_euclid(m as i32) as usize;
                    let c = src[sy * m + sx];
                    let wgt = wxi * wyj;
                    for q in 0..3 {
                        acc[q] += c[q] * wgt;
                    }
                }
            }
            *px = acc.map(|v| v.max(0.0));
        }
    });
    out
}

/// Whether lighter should be higher. Mortar between bricks, grout between tiles and the
/// seams of planks are long, thin lines, and a line is a groove: if the long thin lines in the
/// photo are mostly pale, the dark parts are the raised ones. Anything unclear is left to
/// light is raised (shadow makes most grooves dark), and the panel lets you flip it.
pub fn guess_light_is_high(flat: &[[f32; 3]], n: usize) -> bool {
    let (pale, dark) = line_strength(flat, n);
    pale <= dark * 1.25
}

/// How much long, thin pale lines and long, thin dark lines there are in the picture.
pub fn line_strength(flat: &[[f32; 3]], n: usize) -> (f32, f32) {
    let nf = n as f32;
    let y: Vec<f32> = flat.iter().map(|c| seen(*c)).collect();
    let (long, thin, wide) = (nf * 0.03, nf * 0.004, nf * 0.02);
    let (mut pale, mut dark) = (0.0f64, 0.0f64);
    for (sx, sy, tx, ty) in [(long, thin, long, wide), (thin, long, wide, long)] {
        let a = gauss_xy(&y, n, sx, sy, true);
        let b = gauss_xy(&y, n, tx, ty, true);
        for (a, b) in a.iter().zip(&b) {
            let r = (a - b) as f64;
            if r > 0.0 {
                pale += r * r;
            } else {
                dark += r * r;
            }
        }
    }
    (pale as f32, dark as f32)
}

/// The four maps, `n` by `n`: colour and normal as RGB, height and roughness as grey.
pub struct Maps {
    pub n: usize,
    pub colour: Vec<u8>,
    pub height: Vec<u8>,
    pub normal: Vec<u8>,
    pub rough: Vec<u8>,
    /// Ambient occlusion: white is open, dark is a pit or a crack that holds shadow.
    pub ao: Vec<u8>,
    /// Metalness: one value all over, from the Metalness slider.
    pub metal: Vec<u8>,
}

/// Height, normal and roughness from the flattened, tiling colour: the second half of the work.
pub fn surfaces(flat: &[[f32; 3]], n: usize, s: &Settings) -> Maps {
    let nf = n as f32;
    let seen_all: Vec<f32> = flat.iter().map(|c| seen(*c)).collect();

    // Height: the picture's brightness split into fine, medium and broad parts, each kept as
    // much as Detail says; what's broader than that is the lighting and is dropped.
    let g1 = gauss(&seen_all, n, nf * 0.003, true);
    let g2 = gauss(&seen_all, n, nf * 0.025, true);
    let g3 = gauss(&seen_all, n, nf * 0.18, true);
    let (wf, wm, wc) = (1.0 - 0.75 * s.detail, 1.0, 0.25 + 0.75 * s.detail);
    let sign = if s.light_is_high { 1.0 } else { -1.0 };
    let mut h = vec![0.0f32; n * n];
    par_rows(&mut h, n, |y, row| {
        for (x, v) in row.iter_mut().enumerate() {
            let i = y * n + x;
            *v = sign * (wf * (seen_all[i] - g1[i]) + wm * (g1[i] - g2[i]) + wc * (g2[i] - g3[i]));
        }
    });
    let mut h = gauss(&h, n, s.smooth * nf * 0.008, true);
    let rms = (h.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / h.len() as f64).sqrt() as f32;
    let scale = if rms > 1e-6 { 0.18 * s.contrast / rms } else { 0.0 };
    par_rows(&mut h, n, |_, row| {
        for v in row {
            *v = (0.5 + *v * scale).clamp(0.0, 1.0);
        }
    });

    // Normal: the slope of that height, with Y up the picture as Godot and OpenGL read it.
    let k = s.normal * nf / 100.0;
    let mut normal = vec![0u8; n * n * 3];
    par_rows(&mut normal, n * 3, |y, row| {
        let (up, down) = (((y + n - 1) % n) * n, ((y + 1) % n) * n);
        for x in 0..n {
            let (l, r) = ((x + n - 1) % n, (x + 1) % n);
            let dx = (h[y * n + r] - h[y * n + l]) * 0.5 * k;
            let dy = (h[down + x] - h[up + x]) * 0.5 * k;
            let inv = 1.0 / (dx * dx + dy * dy + 1.0).sqrt();
            let v = [-dx * inv, dy * inv, inv];
            for c in 0..3 {
                row[x * 3 + c] = ((v[c] * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    });

    // Roughness: busy patches (a lot of local contrast) are rougher than calm ones.
    let near = gauss(&seen_all, n, nf * 0.004, true);
    let mut busy: Vec<f32> = seen_all.iter().zip(&near).map(|(a, b)| (a - b) * (a - b)).collect();
    busy = gauss(&busy, n, nf * 0.008, true);
    for v in &mut busy {
        *v = v.max(0.0).sqrt();
    }
    let mean = busy.iter().sum::<f32>() / busy.len() as f32;
    let mut rough = vec![0u8; n * n];
    par_rows(&mut rough, n, |y, row| {
        for (x, v) in row.iter_mut().enumerate() {
            let c = if mean > 1e-6 { (busy[y * n + x] / (2.0 * mean)).clamp(0.0, 1.0) } else { 0.5 };
            *v = ((s.rough + (c - 0.5) * s.variation).clamp(0.04, 1.0) * 255.0).round() as u8;
        }
    });

    // Occlusion: where the height is lower than what's round it, light is shut out. Looked at
    // at two sizes, a pit and a wide groove, and stretched so the deepest cavities are the
    // darkest whatever the photo's contrast.
    let small = gauss(&h, n, nf * 0.01, true);
    let wide = gauss(&h, n, nf * 0.04, true);
    let mut cavity: Vec<f32> = (0..n * n).map(|i| ((small[i] - h[i]) * 0.6 + (wide[i] - h[i]) * 0.4).max(0.0)).collect();
    let deep = {
        let mut sorted: Vec<f32> = cavity.iter().step_by(7).copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        sorted.get(sorted.len() * 98 / 100).copied().unwrap_or(0.0).max(1e-5)
    };
    for v in &mut cavity {
        *v = (*v / deep).min(1.0);
    }
    let ao: Vec<u8> = cavity.iter().map(|c| ((1.0 - s.ao.clamp(0.0, 1.0) * c * c.sqrt()) * 255.0).round() as u8).collect();
    let metal = vec![(s.metal.clamp(0.0, 1.0) * 255.0).round() as u8; n * n];

    let mut colour = vec![0u8; n * n * 3];
    par_rows(&mut colour, n * 3, |y, row| {
        for x in 0..n {
            for c in 0..3 {
                row[x * 3 + c] = crate::texset::linear_to_srgb8(flat[y * n + x][c]);
            }
        }
    });
    let height: Vec<u8> = h.iter().map(|v| (v * 255.0).round() as u8).collect();
    Maps { n, colour, height, normal, rough, ao, metal }
}

/// A look at the material lit from the top left, for the preview: the colour under the normal
/// map with a soft highlight that gets tighter where it's smoother.
pub fn lit(m: &Maps) -> Vec<u8> {
    let n = m.n;
    let light = glam::Vec3::new(-0.45, 0.55, 0.7).normalize();
    let half = (light + glam::Vec3::Z).normalize();
    let mut out = vec![0u8; n * n * 3];
    par_rows(&mut out, n * 3, |y, row| {
        for x in 0..n {
            let i = y * n + x;
            let nv = glam::Vec3::new(m.normal[i * 3] as f32, m.normal[i * 3 + 1] as f32, m.normal[i * 3 + 2] as f32) / 255.0 * 2.0 - 1.0;
            let nv = nv.normalize_or_zero();
            let r = (m.rough[i] as f32 / 255.0).max(0.05);
            let diffuse = nv.dot(light).max(0.0);
            let power = 2.0 / (r * r * r * r) - 2.0;
            let spec = nv.dot(half).max(0.0).powf(power.clamp(2.0, 400.0)) * (1.0 - r) * 0.12;
            for c in 0..3 {
                let base = crate::texset::srgb8_to_linear(m.colour[i * 3 + c]);
                let v = base * (0.25 + 0.95 * diffuse) + spec;
                row[x * 3 + c] = crate::texset::linear_to_srgb8(v);
            }
        }
    });
    out
}

// ---------------------------------------------------------------- keeping it

fn write_png(path: &Path, data: &[u8], n: usize, colour: bool) -> anyhow::Result<()> {
    let kind = if colour { image::ExtendedColorType::Rgb8 } else { image::ExtendedColorType::L8 };
    image::save_buffer(path, data, n as u32, n as u32, kind)?;
    Ok(())
}

/// Work out the maps at full size, write them, and keep them as one of your materials.
/// Named the way texture sets are (`photo_color.png`, `photo_height.png`...), so the rest of
/// Umber finds each map beside the colour.
fn keep(photo: &Photo, s: &Settings, size: usize, name: &str, mine: &[library::Saved]) -> anyhow::Result<library::Saved> {
    let square = photo.square(size, s.slide);
    let flat = flatten(&square, size, s);
    let maps = surfaces(&flat, size, s);
    let dir = std::env::temp_dir().join(format!("umber-photo-{}-{size}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let files = [
        (dir.join("photo_color.png"), &maps.colour, true),
        (dir.join("photo_height.png"), &maps.height, false),
        (dir.join("photo_normal.png"), &maps.normal, true),
        (dir.join("photo_roughness.png"), &maps.rough, false),
        (dir.join("photo_ao.png"), &maps.ao, false),
        (dir.join("photo_metalness.png"), &maps.metal, false),
    ];
    // Occlusion and metalness only when there's something in them.
    let wanted = [true, true, true, true, s.ao > 0.01, s.metal > 0.01];
    let files: Vec<_> = files.into_iter().zip(wanted).filter(|(_, w)| *w).map(|(f, _)| f).collect();
    let result = (|| {
        for (path, data, colour) in &files {
            write_png(path, data, size, *colour)?;
        }
        let paths: Vec<PathBuf> = files.iter().map(|f| f.0.clone()).collect();
        library::add_maps_with(name, &paths, &files[0].0, mine, vec!["photo".to_owned()], None)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Write the maps of a photo beside each other, for looking at (tests and captures).
#[cfg(test)]
pub fn write_maps(photo: &Photo, s: &Settings, size: usize, dir: &Path) -> anyhow::Result<()> {
    let square = photo.square(size, s.slide);
    let flat = flatten(&square, size, s);
    let maps = surfaces(&flat, size, s);
    std::fs::create_dir_all(dir)?;
    write_png(&dir.join("photo_color.png"), &maps.colour, size, true)?;
    write_png(&dir.join("photo_height.png"), &maps.height, size, false)?;
    write_png(&dir.join("photo_normal.png"), &maps.normal, size, true)?;
    write_png(&dir.join("photo_roughness.png"), &maps.rough, size, false)?;
    write_png(&dir.join("photo_ao.png"), &maps.ao, size, false)?;
    write_png(&dir.join("photo_metalness.png"), &maps.metal, size, false)?;
    write_png(&dir.join("photo_lit.png"), &lit(&maps), size, true)?;
    Ok(())
}

// ---------------------------------------------------------------- the panel

#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Lit,
    Colour,
    Height,
    Normal,
    Rough,
    Occlusion,
}

struct Panel {
    photo: Arc<Photo>,
    name: String,
    set: Settings,
    size: u32,
    show: Show,
    tiled: bool,
    square: Option<(f32, Vec<[f32; 3]>)>,
    flat: Option<((f32, f32, f32), Vec<[f32; 3]>)>,
    maps: Option<(Settings, Maps)>,
    /// Which maps and settings the picture on screen was made from.
    shown: Option<(Show, u64)>,
    version: u64,
    texture: Option<egui::TextureHandle>,
}

/// What a finished Add has to say.
pub struct Finished {
    pub result: anyhow::Result<library::Saved>,
    /// Fill a new layer with it when it's in.
    pub fill: bool,
}

struct Job {
    handle: std::thread::JoinHandle<anyhow::Result<library::Saved>>,
    fill: bool,
}

#[derive(Default)]
pub struct State {
    panel: Option<Panel>,
    job: Option<Job>,
}

impl State {
    pub fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    pub fn close(&mut self) {
        self.panel = None;
    }

    /// Open a photo in the panel, with Light is raised guessed from what's in it.
    pub fn open(&mut self, path: &Path) -> anyhow::Result<()> {
        let photo = Photo::load(path)?;
        let mut set = Settings::default();
        let square = photo.square(PREVIEW, set.slide);
        set.light_is_high = guess_light_is_high(&flatten(&square, PREVIEW, &Settings { blend: 0.0, ..set.clone() }), PREVIEW);
        self.panel = Some(Panel {
            name: photo.name.clone(),
            photo: Arc::new(photo),
            set,
            size: 1024,
            show: Show::Lit,
            tiled: true,
            square: Some((0.5, square)),
            flat: None,
            maps: None,
            shown: None,
            version: 0,
            texture: None,
        });
        Ok(())
    }

    /// Draw the panel when it's open, and say when an Add has finished. `has_model` says
    /// whether a model is open to fill a layer of.
    pub fn show(&mut self, ctx: &egui::Context, vp: Rect, mine: &[library::Saved], has_model: bool) -> Option<Finished> {
        let mut finished = None;
        if self.job.as_ref().is_some_and(|j| j.handle.is_finished()) {
            let job = self.job.take()?;
            let result = job.handle.join().unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped part of the way")));
            finished = Some(Finished { result, fill: job.fill });
            self.panel = None;
        }
        let busy = self.job.is_some();
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        let Some(panel) = self.panel.as_mut() else { return finished };
        let (mut close, mut add, mut fill) = (false, false, false);
        panel.refresh(ctx);
        let max_h = (vp.height() - 24.0).max(320.0);
        egui::Area::new(egui::Id::unique("photo material")).order(Order::Foreground).fixed_pos(vp.min + egui::vec2(92.0, 12.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                let w = 340.0;
                ui.set_width(w);
                ui.set_max_height(max_h);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Material from a photo");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::icon_button(ui, crate::icons::X, false, 28.0, "Close").clicked();
                        let start = Settings { light_is_high: panel.set.light_is_high, slide: panel.set.slide, ..Settings::default() };
                        if widgets::reset_all(ui, panel.set != start, "this material") {
                            panel.set = start;
                        }
                    });
                });
                ui.add_space(4.0);
                let side = (max_h - 700.0).clamp(160.0, 240.0);
                panel.picture(ui, side);
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height((max_h - side - 240.0).max(120.0)).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_width(w - 4.0);
                    panel.sliders(ui, w - 4.0);
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Size").color(pal().text_2));
                    widgets::segmented(ui, &mut panel.size, &[(512, "512"), (1024, "1024"), (2048, "2048")], 26.0);
                    ui.label(egui::RichText::new("pixels").color(pal().text_3));
                });
                ui.add_space(4.0);
                ui.add(egui::TextEdit::singleline(&mut panel.name).hint_text("Name").desired_width(w).min_size(egui::vec2(0.0, 28.0)));
                ui.add_space(6.0);
                if busy {
                    ui.label(egui::RichText::new(format!("Working out the {} pixel maps…", panel.size)).color(pal().text_2));
                } else {
                    ui.horizontal(|ui| {
                        add = widgets::button(ui, "Add to my materials", true, 32.0).on_hover_text("Keep the four maps under Yours on the Materials shelf, for every project").clicked();
                        ui.add_enabled_ui(has_model, |ui| {
                            fill = widgets::button(ui, "Add and fill a layer", false, 32.0)
                                .on_hover_text("Add it, then fill a new layer with it")
                                .on_disabled_hover_text("Open a model first, so there is a layer to fill")
                                .clicked();
                        });
                    });
                }
            });
        });
        if (add || fill) && !busy {
            let (photo, set, size) = (panel.photo.clone(), panel.set.clone(), panel.size as usize);
            let name = if panel.name.trim().is_empty() { panel.photo.name.clone() } else { panel.name.trim().to_owned() };
            let mine = mine.to_vec();
            let handle = std::thread::spawn(move || keep(&photo, &set, size, &name, &mine));
            self.job = Some(Job { handle, fill });
        }
        if close {
            self.panel = None;
        }
        finished
    }
}

impl Panel {
    /// Work out whatever the settings have changed, and make the picture of it.
    fn refresh(&mut self, ctx: &egui::Context) {
        let n = PREVIEW;
        let s = self.set.clone();
        if self.square.as_ref().is_none_or(|(slide, _)| *slide != s.slide) {
            self.square = Some((s.slide, self.photo.square(n, s.slide)));
            self.flat = None;
        }
        let key = (s.slide, s.blend, s.lighting);
        if self.flat.as_ref().is_none_or(|(k, _)| *k != key) {
            if let Some((_, sq)) = &self.square {
                self.flat = Some((key, flatten(sq, n, &s)));
            }
            self.maps = None;
        }
        if self.maps.as_ref().is_none_or(|(m, _)| (m.light_is_high, m.detail, m.smooth, m.contrast, m.normal, m.rough, m.variation, m.ao, m.metal) != (s.light_is_high, s.detail, s.smooth, s.contrast, s.normal, s.rough, s.variation, s.ao, s.metal)) {
            if let Some((_, flat)) = &self.flat {
                self.maps = Some((s.clone(), surfaces(flat, n, &s)));
                self.version += 1;
            }
        }
        if self.shown != Some((self.show, self.version)) || self.texture.is_none() {
            let Some((_, m)) = &self.maps else { return };
            let size = [m.n, m.n];
            let image = match self.show {
                Show::Lit => egui::ColorImage::from_rgb(size, &lit(m)),
                Show::Colour => egui::ColorImage::from_rgb(size, &m.colour),
                Show::Normal => egui::ColorImage::from_rgb(size, &m.normal),
                Show::Height => egui::ColorImage::from_gray(size, &m.height),
                Show::Rough => egui::ColorImage::from_gray(size, &m.rough),
                Show::Occlusion => egui::ColorImage::from_gray(size, &m.ao),
            };
            let options = egui::TextureOptions { wrap_mode: egui::TextureWrapMode::Repeat, ..egui::TextureOptions::LINEAR };
            match &mut self.texture {
                Some(tex) => tex.set(image, options),
                None => self.texture = Some(ctx.load_texture("photo material", image, options)),
            }
            self.shown = Some((self.show, self.version));
        }
    }

    fn picture(&mut self, ui: &mut egui::Ui, side: f32) {
        ui.vertical_centered(|ui| {
            if let Some(tex) = &self.texture {
                let k = if self.tiled { 2.0 } else { 1.0 };
                ui.add(egui::Image::new((tex.id(), Vec2::splat(side))).uv(Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(k, k))).corner_radius(8));
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            for (what, label, tip) in [
                (Show::Lit, "Lit", "The material lit from the top left, as it will look on a model"),
                (Show::Colour, "Colour", "The colour map: the photo with its lighting taken out"),
                (Show::Height, "Height", "Height: light is high, dark is low"),
                (Show::Normal, "Normal", "The normal map worked out from the height"),
                (Show::Rough, "Rough", "Roughness: light is rough, dark is shiny"),
                (Show::Occlusion, "AO", "Ambient occlusion: dark where pits and cracks hold shadow. Kept with the other maps as photo_ao"),
            ] {
                let mut on = self.show == what;
                if widgets::chip(ui, label, &mut on).on_hover_text(tip).clicked() {
                    self.show = what;
                }
            }
            let mut tiled = self.tiled;
            if widgets::chip(ui, "2 x 2", &mut tiled).on_hover_text("Show it four times side by side, so any seam shows").clicked() {
                self.tiled = !self.tiled;
            }
        });
    }

    fn sliders(&mut self, ui: &mut egui::Ui, w: f32) {
        let d = Settings::default();
        let s = &mut self.set;
        let pct = |v: f32| format!("{:.0}%", v * 100.0);
        if !self.photo.is_square() {
            widgets::caps_label(ui, "Photo");
            row_slider(ui, "Which part", &mut s.slide, d.slide, 0.0..=1.0, w, |v| format!("{:.0}%", v * 100.0)).on_hover_text("The material is a square, so a wide or tall photo is cut down to one. This slides the square along it");
        }
        widgets::caps_label(ui, "Tiling and light");
        row_slider(ui, "Join edges", &mut s.blend, d.blend, 0.0..=1.0, w, pct).on_hover_text("Joins the photo to itself along the seam where its edges agree best (down a mortar line, between two planks), so it repeats with nothing mixed and no ghosted double lines. More gives the seam more room to find a good path, and cuts a little more off the picture. Turn it off for a photo that already tiles");
        row_slider(ui, "Lighting", &mut s.lighting, d.lighting, 0.0..=1.0, w, pct).on_hover_text("Takes out the bright side, the shadows and the dark corners, so the colour is evenly lit and the model's own lighting does the rest");
        ui.add_space(4.0);
        widgets::caps_label(ui, "Height");
        ui.horizontal(|ui| {
            let mut dark = !s.light_is_high;
            let mut light = s.light_is_high;
            ui.spacing_mut().item_spacing.x = 4.0;
            if widgets::chip(ui, "Light is raised", &mut light).on_hover_text("Bright parts stand out, dark parts are pits and cracks. Right for most photos").clicked() {
                s.light_is_high = true;
            }
            if widgets::chip(ui, "Dark is raised", &mut dark).on_hover_text("Dark parts stand out. Right for pale mortar between dark bricks").clicked() {
                s.light_is_high = false;
            }
        });
        row_slider(ui, "Detail", &mut s.detail, d.detail, 0.0..=1.0, w, |v| if v < 0.34 { "fine".into() } else if v > 0.66 { "broad".into() } else { "mixed".into() })
            .on_hover_text("Which sizes make the height: fine picks out grain and pits, broad picks out whole bricks and big cracks");
        row_slider(ui, "Smoothing", &mut s.smooth, d.smooth, 0.0..=1.0, w, pct).on_hover_text("Blurs the height to quieten the photo's own grain and noise");
        row_slider(ui, "Contrast", &mut s.contrast, d.contrast, 0.2..=2.0, w, |v| format!("{v:.2}")).on_hover_text("How far the height reaches from level");
        ui.add_space(4.0);
        widgets::caps_label(ui, "Normal");
        row_slider(ui, "Strength", &mut s.normal, d.normal, 0.0..=3.0, w, |v| format!("{v:.2}")).on_hover_text("How steep the surface looks in the light");
        ui.add_space(4.0);
        widgets::caps_label(ui, "Roughness");
        row_slider(ui, "Level", &mut s.rough, d.rough, 0.0..=1.0, w, pct).on_hover_text("How rough a calm patch is: low is shiny, high is matt");
        row_slider(ui, "Variation", &mut s.variation, d.variation, 0.0..=1.0, w, pct).on_hover_text("How much busier patches (a lot of contrast close together) are rougher than calm ones");
        ui.add_space(4.0);
        widgets::caps_label(ui, "Occlusion and metal");
        row_slider(ui, "Occlusion", &mut s.ao, d.ao, 0.0..=1.0, w, pct).on_hover_text("How dark the pits and cracks are in the ambient occlusion map, which is kept with the others. 0 leaves it out");
        row_slider(ui, "Metalness", &mut s.metal, d.metal, 0.0..=1.0, w, pct).on_hover_text("How metal the material is all over. 0 leaves the metalness map out, which is right for brick, wood and stone"); 
    }
}

fn row_slider(ui: &mut egui::Ui, label: &str, value: &mut f32, default: f32, range: std::ops::RangeInclusive<f32>, width: f32, fmt: impl Fn(f32) -> String) -> egui::Response {
    crate::app::row_slider(ui, label, value, default, range, width, fmt)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A photo-like picture: bricks as lighter lumps between dark joints, a lit side and noise.
    fn test_photo(w: u32, h: u32) -> Photo {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            let (bw, bh) = (60, 24);
            let row = y / bh;
            let off = if row % 2 == 0 { 0 } else { bw / 2 };
            let (bx, by) = ((x + off) % bw, y % bh);
            let joint = bx < 4 || by < 4;
            let noise = ((x * 7919 + y * 104729) % 97) as f32 / 97.0;
            let base = if joint { 60.0 } else { 150.0 + 40.0 * (((x + off) / bw + row * 3) % 5) as f32 / 5.0 };
            let lit = 1.3 - 0.9 * x as f32 / w as f32;
            let v = ((base + noise * 12.0) * lit).clamp(0.0, 255.0) as u8;
            image::Rgb([v, (v as f32 * 0.7) as u8, (v as f32 * 0.55) as u8])
        });
        Photo { name: "Test".into(), image: img }
    }

    #[test]
    fn blurs_keep_the_average_and_wrap() {
        let n = 64;
        let mut a = vec![0.0f32; n * n];
        a[0] = 1.0;
        let b = gauss(&a, n, 3.0, true);
        let sum: f32 = b.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3, "{sum}");
        // The spike at the corner spreads round to the far edges.
        assert!(b[n - 1] > 0.0 && b[(n - 1) * n] > 0.0);
        let c = gauss(&a, n, 3.0, false);
        assert!(c[n - 1] == 0.0 || c[n - 1] < b[n - 1]);
    }

    #[test]
    fn tiling_closes_the_seam() {
        let n = 128;
        let photo = test_photo(n as u32, n as u32);
        let square = photo.square(n, 0.5);
        let seam = |p: &[[f32; 3]]| {
            let mut e = 0.0;
            for k in 0..n {
                for c in 0..3 {
                    e += (p[k * n][c] - p[k * n + n - 1][c]).abs() + (p[k][c] - p[(n - 1) * n + k][c]).abs();
                }
            }
            e / (n * 6) as f32
        };
        let before = seam(&square);
        let tiled = flatten(&square, n, &Settings { lighting: 0.0, blend: 0.5, ..Settings::default() });
        let after = seam(&tiled);
        assert!(after < before * 0.4, "seam before {before}, after {after}");
    }

    /// Cutting along the seam mixes nothing: a picture of pure red and pure green squares comes
    /// out with no texel that's a bit of both, so a brick wall can't ghost, and the join across
    /// the edge is quieter than it was.
    #[test]
    fn the_seam_cut_mixes_nothing_and_closes_the_join() {
        let n = 100;
        let square: Vec<[f32; 3]> = (0..n * n).map(|i| { let (x, y) = (i % n, i / n); if (x / 9 + y / 7) % 2 == 0 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] } }).collect();
        let ov = 14;
        let cut = cut_wrap(&square, n, n, ov);
        let m = n - ov;
        assert_eq!(cut.len(), m * n);
        assert!(cut.iter().all(|c| c[0] * c[1] < 1e-6), "every texel is pure red or pure green");
        let join = |p: &[[f32; 3]], w: usize| -> f32 { (0..n).map(|y| (0..3).map(|c| (p[y * w + w - 1][c] - p[y * w][c]).abs()).sum::<f32>()).sum::<f32>() / n as f32 };
        assert!(join(&cut, m) < join(&square, n) * 0.6, "the wrap-round join: {} then {}", join(&square, n), join(&cut, m));
    }

    /// A picture lit differently at its two edges is brought level at the cut: the brightness
    /// along a row never jumps where the continuation meets the picture.
    #[test]
    fn the_cut_does_not_leave_a_step_in_the_light() {
        let n = 96;
        // Dark on the left, bright on the right, with a little texture so there's a path to find.
        let square: Vec<[f32; 3]> = (0..n * n).map(|i| { let (x, y) = (i % n, i / n); let v = 0.4 + 0.4 * x as f32 / n as f32 + 0.02 * (((x * 7 + y * 13) % 5) as f32); [v, v, v] }).collect();
        let ov = 16;
        let cut = cut_wrap(&square, n, n, ov);
        let m = n - ov;
        let col = |x: usize| (0..n).map(|y| cut[y * m + x][0]).sum::<f32>() / n as f32;
        let biggest = (1..m).map(|x| (col(x) - col(x - 1)).abs()).fold(0.0, f32::max);
        // The step it would be left with is 0.4 * 80 / 96, a third of the brightness.
        assert!(biggest < 0.1, "a jump of {biggest} in brightness");
    }

    #[test]
    fn tiling_keeps_the_size_and_the_colours() {
        let n = 128;
        let photo = test_photo(n as u32, n as u32);
        let square = photo.square(n, 0.5);
        let mut tiled = square.clone();
        tile(&mut tiled, n, 0.5);
        assert_eq!(tiled.len(), n * n);
        // Colours stay in the picture's own range: nothing washed out, nothing blown.
        let max = |p: &[[f32; 3]]| p.iter().map(|c| c[0]).fold(0.0f32, f32::max);
        assert!(max(&tiled) <= max(&square) * 1.5, "{} then {}", max(&square), max(&tiled));
    }

    #[test]
    fn occlusion_is_dark_in_pits_and_metalness_is_off_until_asked_for() {
        let n = 128;
        let photo = test_photo(n as u32, n as u32);
        let flat = flatten(&photo.square(n, 0.5), n, &Settings::default());
        let maps = surfaces(&flat, n, &Settings::default());
        assert!(maps.ao.iter().any(|&a| a < 200) && maps.ao.iter().any(|&a| a > 250), "some of it is shut in, most is open");
        assert!(maps.metal.iter().all(|&m| m == 0));
        let shiny = surfaces(&flat, n, &Settings { metal: 0.8, ao: 0.0, ..Settings::default() });
        assert!(shiny.metal.iter().all(|&m| m == 204));
        assert!(shiny.ao.iter().all(|&a| a == 255), "no occlusion asked for, so a fully open map");
    }

    #[test]
    fn lighting_comes_out() {
        let n = 128;
        let photo = test_photo(n as u32, n as u32);
        let square = photo.square(n, 0.5);
        let side = |p: &[[f32; 3]]| {
            let mean = |x0: usize| (0..n).flat_map(|y| (x0..x0 + 16).map(move |x| (y, x))).map(|(y, x)| luma(p[y * n + x])).sum::<f32>() / (n * 16) as f32;
            mean(0) / mean(n - 16)
        };
        let before = side(&square);
        let after = side(&flatten(&square, n, &Settings { blend: 0.0, lighting: 1.0, ..Settings::default() }));
        assert!(before > 2.0 && after < before * 0.6, "left to right {before} -> {after}");
    }

    #[test]
    fn maps_are_sound() {
        let n = 128;
        let photo = test_photo(n as u32, n as u32);
        // Not tiled, so the bricks are where this test looks for them.
        let flat = flatten(&photo.square(n, 0.5), n, &Settings { blend: 0.0, ..Settings::default() });
        let m = surfaces(&flat, n, &Settings::default());
        assert_eq!(m.colour.len(), n * n * 3);
        assert_eq!(m.height.len(), n * n);
        // Flat parts of a normal map are (0.5, 0.5, 1), and the blue never points down.
        assert!(m.normal.chunks(3).all(|p| p[2] >= 128));
        // Joints are the low parts: mean height there is under the bricks'.
        let (mut joint, mut brick, mut nj, mut nb) = (0.0, 0.0, 0.0, 0.0);
        for y in 0..n {
            for x in 0..n {
                let (bx, by) = ((x + if (y / 24) % 2 == 0 { 0 } else { 30 }) % 60, y % 24);
                if (1..3).contains(&bx) && by > 6 {
                    joint += m.height[y * n + x] as f32;
                    nj += 1.0;
                } else if (10..50).contains(&bx) && (8..20).contains(&by) {
                    brick += m.height[y * n + x] as f32;
                    nb += 1.0;
                }
            }
        }
        assert!(joint / nj < brick / nb, "joints {} bricks {}", joint / nj, brick / nb);
        // Dark joints between pale bricks: light is raised.
        println!("synthetic lines {:?}", line_strength(&flat, n));
        assert!(guess_light_is_high(&flat, n), "{:?}", line_strength(&flat, n));
    }

    #[test]
    fn a_wide_photo_is_cut_to_a_square() {
        let photo = test_photo(200, 100);
        assert!(!photo.is_square());
        assert_eq!(photo.square(64, 0.0).len(), 64 * 64);
        assert_eq!(photo.square(64, 1.0).len(), 64 * 64);
    }

    /// Time the work and write the maps of a photo for looking at:
    /// `UMBER_PHOTO_TEST_FILE=photo.jpg UMBER_PHOTO_TEST_OUT=dir cargo test --release looks_at_a_photo -- --nocapture`
    #[test]
    fn looks_at_a_photo() {
        let (Some(file), Some(out)) = (std::env::var_os("UMBER_PHOTO_TEST_FILE"), std::env::var_os("UMBER_PHOTO_TEST_OUT")) else { return };
        let photo = Photo::load(Path::new(&file)).unwrap();
        let mut s = Settings::default();
        for size in [512usize, 1024, 2048] {
            let t = std::time::Instant::now();
            let sq = photo.square(size, s.slide);
            let a = t.elapsed();
            let flat = flatten(&sq, size, &s);
            let b = t.elapsed();
            if size == 512 {
                s.light_is_high = guess_light_is_high(&flat, size);
                println!("lines {:?}", line_strength(&flat, size));
            }
            let _ = surfaces(&flat, size, &s);
            println!("{size}: cut {a:?}, flatten {:?}, surfaces {:?}, light is high {}", b - a, t.elapsed() - b, s.light_is_high);
        }
        write_maps(&photo, &s, 1024, Path::new(&out)).unwrap();
    }
}
