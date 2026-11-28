//! Smudges, blurs, erasing and recolouring done to a text's own picture, kept as a list of
//! strokes (see [`Op`]) rather than baked into it.
//!
//! A text on the model is a picture projected onto the surface. When you smudge, blur or erase
//! it, the stroke is worked out in that picture's own space (0 to 1 across and down it, the
//! brush's width as a share of the picture's width) and drawn onto the picture on the CPU. The
//! text keeps the list. Retype it, change its font or colour, and the new picture is drawn and
//! the same strokes are run again over it, so the smudge is still there, now smearing the new
//! letters. Move, turn or scale the text and the strokes go with it, because they're part of
//! the picture. Nothing is flattened until you choose Flatten text.

use crate::mesh::Image;

/// What a stroke does to the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    /// Drag the colour along with the brush.
    Smudge,
    /// Soften what's under the brush.
    Blur,
    /// Rub the picture out.
    Erase,
    /// Paint over the picture without going past its edge (the brush with Alpha lock on).
    Recolour,
}

/// One stroke: where the brush went, and how it worked.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Op {
    pub kind: Kind,
    /// Where the brush went, 0 to 1 across the picture's width and (as a share of its width)
    /// down it.
    pub points: Vec<[f32; 2]>,
    /// The brush's radius, as a share of the picture's width.
    pub radius: f32,
    /// How strongly it works (the brush's opacity), 0 to 1.
    pub strength: f32,
    /// How much of the radius works at full strength before the edge fades, 0 to 1.
    pub hardness: f32,
    /// Recolour's colour.
    pub colour: [u8; 3],
}

impl Op {
    pub fn new(kind: Kind, radius: f32, strength: f32, hardness: f32, colour: [u8; 3]) -> Self {
        Self { kind, points: Vec::new(), radius, strength, hardness, colour }
    }
}

/// Run `ops`, in order, over `img`.
pub fn apply_all(img: &mut Image, ops: &[Op]) {
    for op in ops {
        apply(img, op);
    }
}

/// A pixel as premultiplied floats.
type Px = [f32; 4];

fn get(img: &Image, x: usize, y: usize) -> Px {
    let i = (y * img.width as usize + x) * 4;
    let a = img.rgba[i + 3] as f32 / 255.0;
    [img.rgba[i] as f32 / 255.0 * a, img.rgba[i + 1] as f32 / 255.0 * a, img.rgba[i + 2] as f32 / 255.0 * a, a]
}

fn mix(a: Px, b: Px, t: f32) -> Px {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

/// How much of the brush reaches a texel `d` (0 at the middle, 1 at the edge): full inside
/// `hardness`, then fading smoothly to nothing.
fn falloff(d: f32, hardness: f32) -> f32 {
    if d >= 1.0 {
        return 0.0;
    }
    let h = hardness.clamp(0.0, 0.98);
    if d <= h {
        return 1.0;
    }
    let t = (d - h) / (1.0 - h);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// One dab of a stroke: what is needed to work out any rows of it.
struct Dab<'a> {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    at: [f32; 2],
    radius: f32,
    op: &'a Op,
    strength: f32,
    carried: Option<Px>,
    colour: [f32; 3],
    /// The reach of a blur's average, in texels.
    k: i32,
    /// A blur's picture as it was before this dab, over x0..=x1 and y0..=y1.
    before: Option<&'a [Px]>,
    bw: usize,
}

impl Dab<'_> {
    /// The rows `rows` of the dab, which `rgba` holds from row `first` on (`w` texels wide). What
    /// a smudge's brush went over, added up, and how much of it.
    fn rows(&self, rgba: &mut [u8], first: usize, w: usize, rows: std::ops::RangeInclusive<usize>) -> ([f32; 4], f32) {
        let get = |rgba: &[u8], x: usize, y: usize| {
            let i = ((y - first) * w + x) * 4;
            let a = rgba[i + 3] as f32 / 255.0;
            [rgba[i] as f32 / 255.0 * a, rgba[i + 1] as f32 / 255.0 * a, rgba[i + 2] as f32 / 255.0 * a, a]
        };
        let put = |rgba: &mut [u8], x: usize, y: usize, p: Px| {
            let i = ((y - first) * w + x) * 4;
            let mut a = p[3].clamp(0.0, 1.0);
            // Next to nothing is nothing, so a rubbed-out letter leaves no faint ghost of itself.
            if a < 0.01 {
                a = 0.0;
            }
            // Straight colour again; see-through texels keep what colour they had.
            if a > 1e-4 {
                for k in 0..3 {
                    rgba[i + k] = (p[k] / a * 255.0).clamp(0.0, 255.0).round() as u8;
                }
            }
            rgba[i + 3] = (a * 255.0).round() as u8;
        };
        let (x0, x1, y0, y1, k, bw) = (self.x0, self.x1, self.y0, self.y1, self.k, self.bw);
        let (op, dab, radius, strength, colour, carried) = (self.op, self.at, self.radius, self.strength, self.colour, self.carried);
        let mut under = [0.0f32; 4];
        let mut weight = 0.0;
        for y in rows {
            for x in x0..=x1 {
                let d = (((x as f32 + 0.5 - dab[0]).powi(2) + (y as f32 + 0.5 - dab[1]).powi(2)).sqrt()) / radius;
                let f = falloff(d, op.hardness) * strength;
                if f <= 0.0 {
                    continue;
                }
                let now = get(rgba, x, y);
                match op.kind {
                    Kind::Smudge => {
                        let c = carried.unwrap_or(now);
                        // What the brush drags along changes as it goes over new ground.
                        for (u, v) in under.iter_mut().zip(now) {
                            *u += v * f;
                        }
                        weight += f;
                        // Not all the way: a smudge drags the paint along, it doesn't wipe it.
                        put(rgba, x, y, mix(now, c, f * 0.7));
                    }
                    Kind::Blur => {
                        let region = self.before.expect("a blur reads the picture first");
                        let mut sum = [0.0f32; 4];
                        let mut n = 0.0;
                        for dy in -k..=k {
                            for dx in -k..=k {
                                let (sx, sy) = ((x as i32 + dx).clamp(x0 as i32, x1 as i32) as usize, (y as i32 + dy).clamp(y0 as i32, y1 as i32) as usize);
                                let p = region[(sy - y0) * bw + (sx - x0)];
                                for (s, v) in sum.iter_mut().zip(p) {
                                    *s += v;
                                }
                                n += 1.0;
                            }
                        }
                        put(rgba, x, y, mix(now, [sum[0] / n, sum[1] / n, sum[2] / n, sum[3] / n], f));
                    }
                    Kind::Erase => put(rgba, x, y, [now[0] * (1.0 - f), now[1] * (1.0 - f), now[2] * (1.0 - f), now[3] * (1.0 - f)]),
                    Kind::Recolour => {
                        // Only where there's picture: it keeps its own edge.
                        let painted = [colour[0] * now[3], colour[1] * now[3], colour[2] * now[3], now[3]];
                        put(rgba, x, y, mix(now, painted, f));
                    }
                }
            }
        }
        (under, weight)
    }
}

/// Run one stroke over `img`.
pub fn apply(img: &mut Image, op: &Op) {
    apply_with(img, op, true);
}

/// `apply`, with big dabs shared out over the cores or not.
fn apply_with(img: &mut Image, op: &Op, parallel: bool) {
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || op.points.is_empty() {
        return;
    }
    let radius = (op.radius * w as f32).max(1.0);
    let spacing = (radius * 0.2).max(1.0);
    let at = |p: [f32; 2]| [p[0] * w as f32, p[1] * w as f32];
    // Dabs every `spacing` along the way the brush went.
    let mut dabs = vec![at(op.points[0])];
    let mut carry = 0.0;
    for pair in op.points.windows(2) {
        let (a, b) = (at(pair[0]), at(pair[1]));
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let mut d = spacing - carry;
        while d <= len {
            let t = d / len;
            dabs.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            d += spacing;
        }
        carry = len - (d - spacing);
    }
    let colour = {
        let c = op.colour;
        [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]
    };
    let strength = op.strength.clamp(0.0, 1.0);
    // What a smudge carries: the picture under the brush where it began.
    let mut carried: Option<Px> = None;
    for dab in dabs {
        let x0 = ((dab[0] - radius).floor().max(0.0)) as usize;
        let x1 = ((dab[0] + radius).ceil().min(w as f32 - 1.0)) as usize;
        let y0 = ((dab[1] - radius).floor().max(0.0)) as usize;
        let y1 = ((dab[1] + radius).ceil().min(h as f32 - 1.0)) as usize;
        if dab[0] + radius < 0.0 || dab[1] + radius < 0.0 || x0 > x1 || y0 > y1 || dab[0] - radius > w as f32 || dab[1] - radius > h as f32 {
            continue;
        }
        // A blur reads the picture as it was before this dab.
        let before: Option<Vec<Px>> = (op.kind == Kind::Blur).then(|| (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).map(|(x, y)| get(img, x, y)).collect());
        let bw = x1 - x0 + 1;
        // The reach of a blur's average, in texels.
        let k = ((radius / 6.0).round() as i32).clamp(1, 4);
        if op.kind == Kind::Smudge && carried.is_none() {
            // The average of the picture under the middle of the brush.
            let (cx, cy) = (dab[0].round().clamp(0.0, w as f32 - 1.0) as usize, dab[1].round().clamp(0.0, h as f32 - 1.0) as usize);
            carried = Some(get(img, cx, cy));
        }
        let one = Dab { x0, x1, y0, y1, at: dab, radius, op, strength, carried, colour, k, before: before.as_deref(), bw };
        // A big dab is shared out by rows over the cores (each pixel is its own; only the smudge's
        // sums are joined, band by band); a small one isn't worth the threads.
        let rows = y1 - y0 + 1;
        let threads = if parallel { std::thread::available_parallelism().map_or(1, |n| n.get()).min(16).min(rows / 16) } else { 1 };
        let (under, weight) = if (x1 - x0 + 1) * rows < 40_000 || threads < 2 {
            one.rows(&mut img.rgba[y0 * w * 4..(y1 + 1) * w * 4], y0, w, y0..=y1)
        } else {
            let per = rows.div_ceil(threads);
            let region = &mut img.rgba[y0 * w * 4..(y1 + 1) * w * 4];
            let sums: Vec<([f32; 4], f32)> = std::thread::scope(|scope| {
                let handles: Vec<_> = region
                    .chunks_mut(per * w * 4)
                    .enumerate()
                    .map(|(n, chunk)| {
                        let one = &one;
                        let first = y0 + n * per;
                        let last = (first + per - 1).min(y1);
                        scope.spawn(move || one.rows(chunk, first, w, first..=last))
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().expect("a band of a dab")).collect()
            });
            sums.into_iter().fold(([0.0f32; 4], 0.0f32), |(mut u, mut wt), (band_under, band_weight)| {
                for (a, b) in u.iter_mut().zip(band_under) {
                    *a += b;
                }
                wt += band_weight;
                (u, wt)
            })
        };
        // The smudge picks up a little of what it went over, so it trails off.
        if let Some(c) = carried
            && weight > 0.0
        {
            let avg = [under[0] / weight, under[1] / weight, under[2] / weight, under[3] / weight];
            carried = Some(mix(c, avg, 0.5));
        }
    }
}

/// A text's picture with `ops` run over it, and its bumps drawn again from the new shape.
pub fn apply_to_text(px: &mut crate::brush_texture::Pixels, ops: &[Op]) {
    if ops.is_empty() {
        return;
    }
    apply_all(&mut px.colour, ops);
    // Lettering is a thin coat of paint, a little proud: as proud as it's solid.
    if px.height.rgba.len() == px.colour.rgba.len() {
        for (h, c) in px.height.rgba.chunks_exact_mut(4).zip(px.colour.rgba.chunks_exact(4)) {
            h[0] = 128 + c[3] / 24;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 40 by 20 picture with a solid red bar across the middle.
    fn bar() -> Image {
        let (w, h) = (40usize, 20usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 8..12 {
            for x in 4..36 {
                rgba[(y * w + x) * 4..][..4].copy_from_slice(&[220, 20, 20, 255]);
            }
        }
        Image { width: w as u32, height: h as u32, rgba }
    }

    fn alpha(img: &Image, x: usize, y: usize) -> u8 {
        img.rgba[(y * img.width as usize + x) * 4 + 3]
    }

    fn stroke(kind: Kind, from: [f32; 2], to: [f32; 2]) -> Op {
        let mut op = Op::new(kind, 0.1, 1.0, 0.8, [0, 255, 0]);
        op.points = vec![from, to];
        op
    }

    #[test]
    fn a_smudge_drags_the_colour_past_where_it_was() {
        let mut img = bar();
        assert_eq!(alpha(&img, 20, 3), 0);
        // From inside the bar up past its edge: the bar's colour comes with the brush.
        apply(&mut img, &stroke(Kind::Smudge, [0.5, 0.25], [0.5, 0.05]));
        assert!(alpha(&img, 20, 5) > 40, "the smear reaches above the bar: {}", alpha(&img, 20, 5));
        assert_eq!(&img.rgba[(5 * 40 + 20) * 4..][..3], &[220, 20, 20], "and keeps its colour");
    }

    #[test]
    fn a_smudge_keeps_the_colour_of_what_it_drags_and_never_whitens() {
        let mut img = bar();
        // From well off the picture, along the bar and past it.
        apply(&mut img, &stroke(Kind::Smudge, [-0.2, 0.25], [1.2, 0.25]));
        for px in img.rgba.chunks_exact(4).filter(|p| p[3] > 3) {
            assert!(px[0] > 200 && px[1] < 40 && px[2] < 40, "a smeared texel kept its colour: {px:?}");
        }
        assert!(img.rgba.chunks_exact(4).any(|p| p[3] > 100), "and some of the bar is left");
    }

    #[test]
    fn erasing_takes_the_picture_away_and_blurring_softens_it() {
        let mut gone = bar();
        apply(&mut gone, &stroke(Kind::Erase, [0.2, 0.25], [0.8, 0.25]));
        assert_eq!(alpha(&gone, 20, 10), 0);
        let mut soft = bar();
        apply(&mut soft, &stroke(Kind::Blur, [0.5, 0.25], [0.5, 0.25]));
        assert!(alpha(&soft, 20, 8) < 255 && alpha(&soft, 20, 7) > 0, "the edge spreads");
    }

    #[test]
    fn recolouring_keeps_to_the_picture() {
        let mut img = bar();
        apply(&mut img, &stroke(Kind::Recolour, [0.1, 0.25], [0.9, 0.25]));
        assert_eq!(&img.rgba[(10 * 40 + 20) * 4..][..4], &[0, 255, 0, 255]);
        assert_eq!(alpha(&img, 20, 3), 0, "nothing past its edge");
    }

    #[test]
    fn the_same_strokes_run_over_a_new_picture_smudge_it_the_same_way() {
        let ops = [stroke(Kind::Smudge, [0.5, 0.25], [0.5, 0.05])];
        // Retyped: a longer bar. The smudge is the same stroke, over the new picture.
        let mut longer = bar();
        for y in 8..12 {
            for x in 2..38 {
                longer.rgba[(y * 40 + x) * 4..][..4].copy_from_slice(&[220, 20, 20, 255]);
            }
        }
        let mut a = longer.clone();
        apply_all(&mut a, &ops);
        assert!(alpha(&a, 20, 5) > 40, "still smeared up from the bar");
        assert!(alpha(&a, 3, 10) > 0, "over the new letters, which reach further");
        // And it's the same every time it's run.
        let mut b = longer;
        apply_all(&mut b, &ops);
        assert_eq!(a.rgba, b.rgba);
    }

    #[test]
    fn strokes_survive_saving() {
        let ops = vec![stroke(Kind::Blur, [0.1, 0.2], [0.3, 0.4]), stroke(Kind::Erase, [0.5, 0.5], [0.6, 0.5])];
        let back: Vec<Op> = serde_json::from_str(&serde_json::to_string(&ops).unwrap()).unwrap();
        assert_eq!(back, ops);
    }

    /// Lettering drawn for real: smudge it, retype it, and the same smudge is on the new letters;
    /// the plain new letters have none of it.
    #[test]
    fn retyped_lettering_keeps_its_smudge() {
        let lettering = |text: &str| crate::decal::Source::Text { text: text.into(), style: crate::decal::TextStyle::Plain, colour: [60, 40, 30], font: crate::fonts::Font::Default };
        let mut stroke = Op::new(Kind::Smudge, 0.05, 0.8, 0.6, [0; 3]);
        stroke.points = vec![[0.1, 0.12], [0.8, 0.12]];
        let ops = [stroke];
        let smudged = |text: &str| {
            let mut px = crate::decal::pixels(&lettering(text)).unwrap();
            let plain = px.colour.rgba.clone();
            apply_to_text(&mut px, &ops);
            (plain, px)
        };
        let (before, first) = smudged("DANGER");
        assert_ne!(before, first.colour.rgba, "the smudge changed the picture");
        let (before2, second) = smudged("HAZARD");
        assert_ne!(before2, second.colour.rgba, "and it changes the new letters too");
        assert_ne!(first.colour.rgba, second.colour.rgba, "which are different letters");
        // The bumps follow the new shape.
        let raised = |p: &crate::brush_texture::Pixels| p.height.rgba.chunks_exact(4).map(|h| h[0] as u32).sum::<u32>();
        assert!(raised(&second) > 128 * (second.height.rgba.len() as u32 / 4), "the lettering still stands a little proud");
    }

    /// A wide picture, with lettering-like bars, for strokes big enough to be shared over cores.
    fn wide() -> Image {
        let (w, h) = (1200usize, 400usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                if (x / 40 + y / 60) % 3 != 0 {
                    rgba[(y * w + x) * 4..][..4].copy_from_slice(&[(x % 256) as u8, (y % 256) as u8, 90, 255]);
                }
            }
        }
        Image { width: w as u32, height: h as u32, rgba }
    }

    #[test]
    fn big_strokes_come_out_the_same_over_many_cores_as_over_one() {
        for kind in [Kind::Smudge, Kind::Blur, Kind::Erase, Kind::Recolour] {
            let mut op = Op::new(kind, 0.08, 0.8, 0.5, [200, 30, 30]);
            op.points = (0..30).map(|k| [0.1 + k as f32 / 40.0, 0.4 + 0.1 * (k as f32 * 0.5).sin()]).collect();
            let (mut many, mut one) = (wide(), wide());
            apply_with(&mut many, &op, true);
            apply_with(&mut one, &op, false);
            let worst = many.rgba.iter().zip(&one.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            // A smudge's carried colour is an average added up band by band, so a sum differs in its last bit.
            assert!(worst <= 1, "{kind:?}: the cores' picture differs by {worst}");
            assert_ne!(many.rgba, wide().rgba, "{kind:?} did something");
        }
    }
}
