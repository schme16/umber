//! Texture sets: the colour, height, normal, roughness and metal maps a texture comes with,
//! found beside whichever one was picked by their names (ambientCG's `Bricks076C_1K-PNG_Color`,
//! `..._Displacement`, `..._NormalGL`; Poly Haven's `brick_wall_diff_1k`, `..._nor_gl_1k`,
//! `..._arm_1k`), and a normal map turned into height when a set has no height map.

use std::path::{Path, PathBuf};

use crate::mesh::Image;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Colour,
    Height,
    /// `true` for DirectX's convention (green points down the image).
    Normal(bool),
    Rough,
    /// Glossiness or smoothness: roughness upside down.
    Gloss,
    Metal,
    /// Ambient occlusion, roughness, metal in red, green, blue.
    Arm,
    Opacity,
    /// Recognised so it doesn't spoil the set's name, but not painted.
    Occlusion,
}

/// The kind a name token stands for, and whether it takes the token after it as a convention
/// (`nor_gl`, `normal_dx`).
fn kind_of(token: &str) -> Option<Kind> {
    Some(match token {
        "color" | "colour" | "albedo" | "basecolor" | "basecolour" | "diffuse" | "diff" | "col" => Kind::Colour,
        "height" | "displacement" | "disp" | "displace" | "bump" | "heightmap" => Kind::Height,
        "normal" | "normalgl" | "nor" | "nrm" | "norm" | "normalmap" | "normals" => Kind::Normal(false),
        "normaldx" => Kind::Normal(true),
        "roughness" | "rough" | "rgh" => Kind::Rough,
        "gloss" | "glossiness" | "smoothness" => Kind::Gloss,
        "metallic" | "metalness" | "metal" => Kind::Metal,
        "arm" | "orm" => Kind::Arm,
        "opacity" | "alpha" | "transparency" => Kind::Opacity,
        "ao" | "ambientocclusion" | "occlusion" => Kind::Occlusion,
        _ => return None,
    })
}

const IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "tga"];

/// A file's map kind and the name its set shares: the name with the kind's words taken out.
/// The last kind word wins, so `metal_plate_diff` is a colour map of the set `metal_plate`.
pub fn classify(path: &Path) -> Option<(Kind, String)> {
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    let tokens: Vec<&str> = stem.split(['_', '-', ' ', '.']).filter(|t| !t.is_empty()).collect();
    let (i, mut kind) = tokens.iter().enumerate().rev().find_map(|(i, t)| kind_of(t).map(|k| (i, k)))?;
    let mut drop = vec![i];
    if let Some(next) = tokens.get(i + 1) {
        if matches!(kind, Kind::Normal(_)) && matches!(*next, "gl" | "opengl" | "dx" | "directx") {
            kind = Kind::Normal(matches!(*next, "dx" | "directx"));
            drop.push(i + 1);
        }
    }
    if kind == Kind::Colour && i > 0 && tokens[i - 1] == "base" {
        drop.push(i - 1);
    }
    let key: Vec<&str> = tokens.iter().enumerate().filter(|(j, _)| !drop.contains(j)).map(|(_, t)| *t).collect();
    Some((kind, key.join("_")))
}

/// The maps of one texture set, by file.
#[derive(Default, Debug, PartialEq)]
pub struct SetFiles {
    pub colour: Option<PathBuf>,
    pub height: Option<PathBuf>,
    pub normal: Option<(PathBuf, bool)>,
    pub rough: Option<PathBuf>,
    pub gloss: Option<PathBuf>,
    pub metal: Option<PathBuf>,
    pub arm: Option<PathBuf>,
    pub opacity: Option<PathBuf>,
}

/// The set `picked` belongs to, if the folder holds at least one other map of it. A lone image
/// (even one called `rusty_metal.png`) isn't a set.
pub fn find_set(picked: &Path) -> Option<SetFiles> {
    let (_, key) = classify(picked)?;
    let dir = picked.parent()?;
    let mut members: Vec<(Kind, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| IMAGE_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str())))
        .filter_map(|p| classify(&p).filter(|(_, k)| *k == key).map(|(kind, _)| (kind, p)))
        .collect();
    if members.len() < 2 {
        return None;
    }
    // PNG before JPEG or TGA when a set comes in more than one; the same order every time.
    members.sort_by_key(|(_, p)| (!p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")), p.clone()));
    let mut set = SetFiles::default();
    for (kind, p) in members {
        match kind {
            Kind::Colour => set.colour = set.colour.take().or(Some(p)),
            Kind::Height => set.height = set.height.take().or(Some(p)),
            // OpenGL's convention is Godot's: prefer it when both are there.
            Kind::Normal(dx) => {
                if set.normal.as_ref().is_none_or(|(_, had_dx)| *had_dx && !dx) {
                    set.normal = Some((p, dx));
                }
            }
            Kind::Rough => set.rough = set.rough.take().or(Some(p)),
            Kind::Gloss => set.gloss = set.gloss.take().or(Some(p)),
            Kind::Metal => set.metal = set.metal.take().or(Some(p)),
            Kind::Arm => set.arm = set.arm.take().or(Some(p)),
            Kind::Opacity => set.opacity = set.opacity.take().or(Some(p)),
            Kind::Occlusion => {}
        }
    }
    Some(set)
}

/// Read an image as straight RGBA8, resized to `size` if it's another size.
pub fn read(path: &Path, size: Option<(u32, u32)>) -> anyhow::Result<Image> {
    let mut img = image::open(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))?.to_rgba8();
    if let Some((w, h)) = size
        && img.dimensions() != (w, h)
    {
        img = image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle);
    }
    let (width, height) = img.dimensions();
    anyhow::ensure!(width > 0 && height > 0, "the image is empty");
    Ok(Image { width, height, rgba: img.into_raw() })
}

/// Height (0..1 per texel, row by row) from a tangent-space normal map, by finding the surface
/// whose slopes best match the normals (Frankot-Chellappa: a least-squares solve done in the
/// frequency domain, which suits textures since they tile). The result is stretched to fill
/// 0..1, ignoring the most extreme 0.5% at each end.
pub fn height_from_normals(normal: &Image, directx: bool) -> Vec<f32> {
    use rustfft::{FftPlanner, num_complex::Complex32};
    let (w, h) = (normal.width as usize, normal.height as usize);
    // Slopes along x (columns) and down the rows, as the composite pass reads them back.
    let mut p = vec![Complex32::default(); w * h];
    let mut q = vec![Complex32::default(); w * h];
    for (i, px) in normal.rgba.chunks_exact(4).enumerate() {
        let n = [px[0] as f32 / 127.5 - 1.0, px[1] as f32 / 127.5 - 1.0, px[2] as f32 / 127.5 - 1.0];
        let nz = n[2].max(0.15);
        let ny = if directx { -n[1] } else { n[1] };
        p[i] = Complex32::new(-n[0] / nz, 0.0);
        q[i] = Complex32::new(ny / nz, 0.0);
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft2 = |data: &mut Vec<Complex32>, planner: &mut FftPlanner<f32>, inverse: bool| {
        let (row, col) = if inverse { (planner.plan_fft_inverse(w), planner.plan_fft_inverse(h)) } else { (planner.plan_fft_forward(w), planner.plan_fft_forward(h)) };
        row.process(data);
        let mut t = vec![Complex32::default(); w * h];
        transpose(data, &mut t, w, h);
        col.process(&mut t);
        transpose(&t, data, h, w);
    };
    fft2(&mut p, &mut planner, false);
    fft2(&mut q, &mut planner, false);
    let freq = |k: usize, n: usize| {
        let k = if k <= n / 2 { k as f32 } else { k as f32 - n as f32 };
        std::f32::consts::TAU * k / n as f32
    };
    let mut hgt = vec![Complex32::default(); w * h];
    for y in 0..h {
        let wv = freq(y, h);
        for x in 0..w {
            let wu = freq(x, w);
            let d = wu * wu + wv * wv;
            if d > 0.0 {
                let i = y * w + x;
                // H = -j(wu P + wv Q) / (wu² + wv²)
                let s = p[i] * wu + q[i] * wv;
                hgt[i] = Complex32::new(s.im, -s.re) / d;
            }
        }
    }
    fft2(&mut hgt, &mut planner, true);
    let mut out: Vec<f32> = hgt.iter().map(|c| c.re).collect();
    let mut sorted = out.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let lo = sorted[sorted.len() / 200];
    let hi = sorted[sorted.len() - 1 - sorted.len() / 200];
    let span = (hi - lo).max(1e-6);
    for v in &mut out {
        *v = ((*v - lo) / span).clamp(0.0, 1.0);
    }
    out
}

fn transpose<T: Copy>(src: &[T], dst: &mut [T], w: usize, h: usize) {
    for y in 0..h {
        for x in 0..w {
            dst[x * h + y] = src[y * w + x];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_group_into_sets() {
        let c = |s: &str| classify(Path::new(s));
        assert_eq!(c("Bricks076C_1K-PNG_Color.png"), Some((Kind::Colour, "bricks076c_1k_png".into())));
        assert_eq!(c("Bricks076C_1K-PNG_NormalDX.png"), Some((Kind::Normal(true), "bricks076c_1k_png".into())));
        assert_eq!(c("Bricks076C_1K-PNG_Displacement.png"), Some((Kind::Height, "bricks076c_1k_png".into())));
        assert_eq!(c("metal_plate_001_diff_1k.jpg"), Some((Kind::Colour, "metal_plate_001_1k".into())));
        assert_eq!(c("metal_plate_001_nor_gl_1k.jpg"), Some((Kind::Normal(false), "metal_plate_001_1k".into())));
        assert_eq!(c("metal_plate_001_arm_1k.jpg"), Some((Kind::Arm, "metal_plate_001_1k".into())));
        assert_eq!(c("crate_base_color.png"), Some((Kind::Colour, "crate".into())));
        assert_eq!(c("crate_roughness.png"), Some((Kind::Rough, "crate".into())));
        assert_eq!(c("photo.png"), None);
    }

    #[test]
    fn a_lone_image_is_not_a_set() {
        let dir = std::env::temp_dir().join(format!("umber-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let px = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        px.save(dir.join("rusty_metal.png")).unwrap();
        assert_eq!(find_set(&dir.join("rusty_metal.png")), None);
        px.save(dir.join("wall_color.png")).unwrap();
        px.save(dir.join("wall_normal_dx.png")).unwrap();
        px.save(dir.join("wall_normal_gl.png")).unwrap();
        px.save(dir.join("wall_rough.png")).unwrap();
        let set = find_set(&dir.join("wall_rough.png")).unwrap();
        assert_eq!(set.colour, Some(dir.join("wall_color.png")));
        assert_eq!(set.normal, Some((dir.join("wall_normal_gl.png"), false)));
        assert_eq!(set.rough, Some(dir.join("wall_rough.png")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn normals_turn_back_into_their_height() {
        // A bump, its normals worked out the way the composite pass does, then integrated back.
        let n = 64usize;
        let bump = |x: usize, y: usize| {
            let (dx, dy) = (x as f32 - 32.0, y as f32 - 20.0);
            (-(dx * dx + dy * dy) / 60.0).exp()
        };
        let hgt = |x: i32, y: i32| bump(x.rem_euclid(n as i32) as usize, y.rem_euclid(n as i32) as usize);
        let mut rgba = Vec::new();
        for y in 0..n as i32 {
            for x in 0..n as i32 {
                let sx = (hgt(x + 1, y) - hgt(x - 1, y)) * 0.5 * 8.0;
                let sy = (hgt(x, y + 1) - hgt(x, y - 1)) * 0.5 * 8.0;
                let v = glam::Vec3::new(-sx, sy, 1.0).normalize();
                rgba.extend([v.x, v.y, v.z].map(|c| ((c * 0.5 + 0.5) * 255.0).round() as u8));
                rgba.push(255);
            }
        }
        let out = height_from_normals(&Image { width: n as u32, height: n as u32, rgba }, false);
        let at = |x: usize, y: usize| out[y * n + x];
        assert!(at(32, 20) > 0.9, "the top of the bump is high: {}", at(32, 20));
        assert!(at(5, 50) < at(32, 20) - 0.5, "far from it is low: {}", at(5, 50));
        assert!(at(40, 20) > at(48, 20), "it falls away from the top");
    }
}
