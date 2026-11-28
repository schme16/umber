//! Textures the brush can paint with instead of one flat colour: a few built-in patterns, the
//! textures the model came with, and image files.
//!
//! A brush texture is two GPU textures with full mip chains: colour with alpha (where alpha is
//! clear the brush lays nothing down, so a PNG with holes paints like a stencil) and the surface:
//! height, roughness, metalness. Built-in patterns draw their own height. An image that is part
//! of a texture set (see [`crate::texture_set`]) brings its set's height (or normal map, turned
//! into height), roughness and metal maps; a lone image's height is its brightness.

use std::path::{Path, PathBuf};

use eframe::egui_wgpu::wgpu;

use crate::mesh::Image;

/// Built-in patterns are drawn at this size, and tile.
const PATTERN: u32 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Pattern {
    Bricks,
    Planks,
    Tiles,
    Grunge,
}

impl Pattern {
    pub const ALL: [Pattern; 4] = [Pattern::Bricks, Pattern::Planks, Pattern::Tiles, Pattern::Grunge];

    pub fn name(self) -> &'static str {
        match self {
            Pattern::Bricks => "Bricks",
            Pattern::Planks => "Planks",
            Pattern::Tiles => "Tiles",
            Pattern::Grunge => "Grunge",
        }
    }
}

/// Where a brush texture comes from. Saved with the brush settings.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Source {
    Pattern(Pattern),
    /// A starter material: colour, height, roughness and metal together, aged and worn.
    Material(crate::materials::Starter),
    /// A pattern drawn from settings (see [`crate::generators`]).
    Generated(crate::generators::Generator),
    /// A material built in the node graph (see [`crate::graph`]).
    Graph(crate::graph::Graph),
    /// The base colour texture of one of the model's materials.
    Model(usize),
    File(PathBuf),
}

impl Source {
    pub fn name(&self, materials: &[crate::mesh::Material]) -> String {
        match self {
            Source::Pattern(p) => p.name().to_owned(),
            Source::Material(m) => m.name().to_owned(),
            Source::Generated(g) => g.name(),
            Source::Graph(_) => "Material from the graph".to_owned(),
            Source::Model(i) => materials.get(*i).map_or_else(|| "Model texture".to_owned(), |m| format!("{} (from the model)", m.name)),
            Source::File(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
        }
    }
}

/// How the texture is laid onto the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Projection {
    /// Projected from the three axes and blended by the surface's facing, so it keeps one size
    /// across seams and stretched UVs.
    #[default]
    Surface,
    /// Tiled across the UV square.
    Uv,
    /// Fixed to the screen, like painting through a stencil.
    View,
}

impl Projection {
    pub const ALL: [Projection; 3] = [Projection::Surface, Projection::Uv, Projection::View];

    pub fn name(self) -> &'static str {
        match self {
            Projection::Surface => "Surface",
            Projection::Uv => "UV",
            Projection::View => "View",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Projection::Surface => "Wraps the model from all sides, so it keeps one size across seams and stretched UVs",
            Projection::Uv => "Follows the model's UV layout, the way a texture tiles in a game engine",
            Projection::View => "Stays fixed to the screen, like painting through a stencil",
        }
    }

    /// What the shader calls this projection (0 is no texture).
    pub fn code(self) -> u32 {
        match self {
            Projection::Surface => 1,
            Projection::Uv => 2,
            Projection::View => 3,
        }
    }

    /// The size of one repeat at scale 1: a quarter of the model, a quarter of the UV square,
    /// or 512 screen pixels.
    pub fn tile(self, model_size: f32, ppp: f32) -> f32 {
        match self {
            Projection::Surface => model_size.max(1e-4) * 0.25,
            Projection::Uv => 0.25,
            Projection::View => 512.0 * ppp,
        }
    }
}

/// A colour image and its surface, both straight RGBA8: height in red, then roughness and
/// metalness where the set has maps for them.
#[derive(Clone)]
pub struct Pixels {
    pub colour: Image,
    pub height: Image,
    /// Glow in red, sheen in green, subsurface in blue, when a graph's output feeds any of
    /// them; `None` for everything else, which leaves those to the brush's sliders.
    pub effects: Option<Image>,
    /// Roughness and metalness come from the texture, not the brush's sliders.
    pub rough_map: bool,
    pub metal_map: bool,
    /// The maps a texture set brought, in words ("height from the normal map"); empty for a
    /// lone image or a pattern.
    pub found: Vec<&'static str>,
}

impl Pixels {
    /// Whether some of the surface is see-through. Its alpha is how solid it is (255 where it
    /// isn't see-through), so a graph's Transmission output rides in it without a map of its
    /// own, and everything made before it reads as opaque.
    pub fn has_transmission(&self) -> bool {
        self.height.rgba.chunks_exact(4).any(|p| p[3] < 250)
    }

    /// Which of glow, sheen and subsurface the effects map carries, and whether the colour's
    /// alpha is a cut-out (how solid, painted as the layer's alpha) rather than how much of
    /// the texture lands.
    pub fn maps_of_effects(&self) -> [bool; 4] {
        let has = |w| self.effects.is_some() && self.found.contains(&w);
        [has("glow"), has("sheen"), has("subsurface"), self.found.contains(&"cut-out")]
    }

    /// Height from brightness, for images that don't come with one.
    pub fn from_image(colour: Image) -> Self {
        let rgba = colour
            .rgba
            .chunks_exact(4)
            .flat_map(|p| {
                let l = crate::texset::linear_to_srgb8(
                    0.2126 * crate::texset::srgb8_to_linear(p[0]) + 0.7152 * crate::texset::srgb8_to_linear(p[1]) + 0.0722 * crate::texset::srgb8_to_linear(p[2]),
                );
                [l, l, l, 255]
            })
            .collect();
        let height = Image { width: colour.width, height: colour.height, rgba };
        Self { colour, height, effects: None, rough_map: false, metal_map: false, found: Vec::new() }
    }
}

/// Read an image file for the brush, with the rest of its texture set if it has one.
pub fn load_file(path: &Path) -> anyhow::Result<Pixels> {
    load_file_within(path, None)
}

/// [`load_file`], shrunk to fit `max` pixels on its longer side if it's bigger. Every map is
/// shrunk before anything is worked out from it, so a 4K or 8K set costs what a 2K one does.
pub fn load_file_within(path: &Path, max: Option<u32>) -> anyhow::Result<Pixels> {
    load_file_part(path, max, None)
}

/// [`load_file_within`], of just the part `region` covers (left, top, right, bottom, 0 to 1
/// of the picture), cut from every map at its own full size before shrinking.
pub fn load_file_part(path: &Path, max: Option<u32>, region: Option<[f32; 4]>) -> anyhow::Result<Pixels> {
    use crate::texture_set::{find_set, height_from_normals, read};
    // Cut out the region, then size to `to` (the colour map's final size), or to fit `max`.
    let shape = |img: Image, to: Option<(u32, u32)>| -> Image {
        let mut src = image::RgbaImage::from_raw(img.width, img.height, img.rgba).expect("sized to match");
        if let Some([l, t, r, b]) = region {
            let (w, h) = (src.width() as f32, src.height() as f32);
            let (x0, y0) = ((l * w).floor().max(0.0) as u32, (t * h).floor().max(0.0) as u32);
            let (x1, y1) = ((r * w).ceil().min(w) as u32, (b * h).ceil().min(h) as u32);
            if x1 > x0 && y1 > y0 {
                src = image::imageops::crop_imm(&src, x0, y0, x1 - x0, y1 - y0).to_image();
            }
        }
        let (w, h) = src.dimensions();
        let (nw, nh) = match (to, max) {
            (Some(size), _) => size,
            (None, Some(m)) if w.max(h) > m => {
                let k = m as f32 / w.max(h) as f32;
                (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))
            }
            _ => (w, h),
        };
        if (nw, nh) != (w, h) {
            src = image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Triangle);
        }
        Image { width: nw, height: nh, rgba: src.into_raw() }
    };
    let Some(set) = find_set(path) else {
        return Ok(Pixels::from_image(shape(read(path, None)?, None)));
    };
    let mut colour = shape(read(set.colour.as_deref().unwrap_or(path), None)?, None);
    let size = Some((colour.width, colour.height));
    let read = |p: &Path, _: Option<(u32, u32)>| -> anyhow::Result<Image> { Ok(shape(read(p, None)?, size)) };
    let mut px = Pixels::from_image(colour.clone());
    if set.colour.is_some() {
        px.found.push("colour");
    }
    if let Some(p) = &set.opacity {
        let a = read(p, size)?;
        for (c, o) in colour.rgba.chunks_exact_mut(4).zip(a.rgba.chunks_exact(4)) {
            c[3] = ((c[3] as u16 * o[0] as u16) / 255) as u8;
        }
        px.colour = colour;
        px.found.push("opacity");
    }
    let mut surface = px.height.rgba;
    if let Some(p) = &set.height {
        let h = read(p, size)?;
        for (s, v) in surface.chunks_exact_mut(4).zip(h.rgba.chunks_exact(4)) {
            s[0] = v[0];
        }
        px.found.push("height");
    } else if let Some((p, dx)) = &set.normal {
        let h = height_from_normals(&read(p, size)?, *dx);
        for (s, v) in surface.chunks_exact_mut(4).zip(h) {
            s[0] = (v * 255.0).round() as u8;
        }
        px.found.push("height from the normal map");
    }
    // Roughness and metal: their own maps first, then the packed AO/rough/metal map.
    let arm = set.arm.as_deref().map(|p| read(p, size)).transpose()?;
    let channel = |path: &Option<PathBuf>, arm_channel: usize, invert: bool| -> anyhow::Result<Option<Vec<u8>>> {
        Ok(match (path, &arm) {
            (Some(p), _) => Some(read(p, size)?.rgba.chunks_exact(4).map(|v| if invert { 255 - v[0] } else { v[0] }).collect()),
            (None, Some(a)) => Some(a.rgba.chunks_exact(4).map(|v| v[arm_channel]).collect()),
            (None, None) => None,
        })
    };
    let rough = match channel(&set.rough, 1, false)? {
        Some(r) => Some(r),
        None => channel(&set.gloss, 1, true)?,
    };
    if let Some(r) = rough {
        for (s, v) in surface.chunks_exact_mut(4).zip(r) {
            s[1] = v;
        }
        px.rough_map = true;
        px.found.push("roughness");
    }
    if let Some(m) = channel(&set.metal, 2, false)? {
        for (s, v) in surface.chunks_exact_mut(4).zip(m) {
            s[2] = v;
        }
        px.metal_map = true;
        px.found.push("metal");
    }
    px.height.rgba = surface;
    Ok(px)
}

/// A brush texture on the GPU.
#[derive(Clone)]
pub struct GpuTexture {
    pub colour: wgpu::TextureView,
    /// Height, roughness, metalness.
    pub height: wgpu::TextureView,
    /// Roughness and metalness come from the texture, not the brush's sliders.
    pub maps: [bool; 2],
    /// The surface's alpha says how much light passes through (see [`Pixels::has_transmission`]).
    pub trans: bool,
    /// Glow, sheen and subsurface, for the ones `fx` says it has.
    pub effects: wgpu::TextureView,
    /// See [`Pixels::maps_of_effects`].
    pub fx: [bool; 4],
    /// Every texel of the colour is solid, so a fill with it lays the same amount everywhere.
    pub opaque: bool,
    /// Which way the texture's grain runs (wood, brushed metal, streaks): see [`Grain`].
    pub grain: Grain,
}

/// Which way a texture's streaks run, found from how its picture changes: little along the
/// grain, a lot across it. A texture without a direction (stone, concrete, bricks) has none.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Grain {
    #[default]
    None,
    /// Streaks run along the texture's U (across the picture).
    AlongU,
    /// Streaks run along V (down the picture).
    AlongV,
}

impl Grain {
    /// The code the shaders read: 0 none, 1 along U, 2 along V. UMBER_GRAIN_OFF lays every texture
    /// as if it had none, to compare.
    pub fn code(self) -> u32 {
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *OFF.get_or_init(|| std::env::var_os("UMBER_GRAIN_OFF").is_some()) { 0 } else { self as u32 }
    }

    /// The grain of a picture (RGBA8, `w` by `h`): its luminance, shrunk to about 128 across,
    /// changes at least a third as much again across the streaks as along them.
    pub fn of_rgba(rgba: &[u8], w: u32, h: u32) -> Grain {
        let (mut level, mut w, mut h) = (std::borrow::Cow::Borrowed(rgba), w as usize, h as usize);
        while w > 128 && h > 128 {
            level = std::borrow::Cow::Owned(halve(&level, w as u32, h as u32));
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        if w < 8 || h < 8 || level.len() < w * h * 4 {
            return Grain::None;
        }
        let lum = |x: usize, y: usize| {
            let p = &level[(y * w + x) * 4..];
            0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
        };
        // How much it changes from texel to texel along U, and along V (wrapping, as it tiles).
        let (mut along_u, mut along_v) = (0.0f32, 0.0f32);
        for y in 0..h {
            for x in 0..w {
                let here = lum(x, y);
                along_u += (lum((x + 1) % w, y) - here).abs();
                along_v += (lum(x, (y + 1) % h) - here).abs();
            }
        }
        // Flat, or too faint to say.
        if along_u + along_v < (w * h) as f32 * 0.5 {
            return Grain::None;
        }
        if along_v > along_u * 1.35 {
            Grain::AlongU
        } else if along_u > along_v * 1.35 {
            Grain::AlongV
        } else {
            Grain::None
        }
    }
}

impl GpuTexture {
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, px: &Pixels) -> Self {
        Self {
            colour: upload(device, queue, "brush texture", &px.colour),
            height: upload(device, queue, "brush texture surface", &px.height),
            maps: [px.rough_map, px.metal_map],
            trans: px.has_transmission(),
            effects: upload(device, queue, "brush texture effects", px.effects.as_ref().unwrap_or(&Image { width: 1, height: 1, rgba: vec![0, 0, 0, 255] })),
            fx: px.maps_of_effects(),
            opaque: px.colour.rgba.chunks_exact(4).all(|p| p[3] == 255),
            grain: Grain::of_rgba(&px.colour.rgba, px.colour.width, px.colour.height),
        }
    }
}

/// A texture on the GPU to paint with, and what picking it needs to know: the maps it brought
/// (see [`Pixels::found`]) and its colour, small, for the thumbnail and the layer's swatch.
pub struct Chosen {
    pub gpu: GpuTexture,
    pub found: Vec<&'static str>,
    pub small: Image,
}

impl Chosen {
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, px: &Pixels) -> Self {
        let (mut w, mut h, mut rgba) = (px.colour.width, px.colour.height, std::borrow::Cow::Borrowed(px.colour.rgba.as_slice()));
        while w >= 256 && h >= 256 {
            rgba = std::borrow::Cow::Owned(halve(&rgba, w, h));
            (w, h) = (w / 2, h / 2);
        }
        Self { gpu: GpuTexture::upload(device, queue, px), found: px.found.clone(), small: Image { width: w, height: h, rgba: rgba.into_owned() } }
    }

    /// The average colour, for the layer's picture in the list.
    pub fn mean(&self) -> egui::Color32 {
        let n = (self.small.rgba.len() / 4).max(1) as u64;
        let sum = self.small.rgba.chunks_exact(4).fold([0u64; 3], |a, c| [a[0] + c[0] as u64, a[1] + c[1] as u64, a[2] + c[2] as u64]);
        egui::Color32::from_rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8)
    }
}

/// Upload with a full mip chain, so a big texture painted small doesn't sparkle.
pub(crate) fn upload(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, img: &Image) -> wgpu::TextureView {
    let levels = 32 - img.width.max(img.height).leading_zeros();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: img.width, height: img.height, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (mut w, mut h) = (img.width, img.height);
    let mut level = std::borrow::Cow::Borrowed(img.rgba.as_slice());
    for mip in 0..levels {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: mip, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &level,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        if mip + 1 < levels {
            let half = halve(&level, w, h);
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
            level = std::borrow::Cow::Owned(half);
        }
    }
    texture.create_view(&Default::default())
}

/// RGBA texels `w` by `h`, half the size each way (at least 1): each texel the average of the
/// two by two it covers. As good as a triangle filter for halving, and ten times quicker.
pub(crate) fn halve(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    for y in 0..nh as usize {
        let (y0, y1) = ((y * 2).min(h - 1), (y * 2 + 1).min(h - 1));
        for x in 0..nw as usize {
            let (x0, x1) = ((x * 2).min(w - 1), (x * 2 + 1).min(w - 1));
            for c in 0..4 {
                let sum = rgba[(y0 * w + x0) * 4 + c] as u32 + rgba[(y0 * w + x1) * 4 + c] as u32 + rgba[(y1 * w + x0) * 4 + c] as u32 + rgba[(y1 * w + x1) * 4 + c] as u32;
                out[(y * nw as usize + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// RGBA texels `w` by `h` shrunk to `nw` by `nh` with a triangle filter: what
/// `image::imageops::resize` with `FilterType::Triangle` gives (to within one in 255), with the
/// weights worked out once a row and column rather than for every texel, so shrinking 1024 to
/// 256 takes about a millisecond, not four.
pub(crate) fn shrink(rgba: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    // For each texel out along one way: the first texel in and the weights from there.
    let taps = |from: u32, to: u32| -> Vec<(usize, Vec<f32>)> {
        let ratio = from as f32 / to as f32;
        let sratio = ratio.max(1.0);
        (0..to)
            .map(|o| {
                let centre = (o as f32 + 0.5) * ratio;
                let left = ((centre - sratio).floor() as i64).clamp(0, from as i64 - 1) as u32;
                let right = ((centre + sratio).ceil() as i64).clamp(left as i64 + 1, from as i64) as u32;
                let mut ws: Vec<f32> = (left..right).map(|i| (1.0 - ((i as f32 - (centre - 0.5)) / sratio).abs()).max(0.0)).collect();
                let sum: f32 = ws.iter().sum();
                ws.iter_mut().for_each(|w| *w /= sum);
                (left as usize, ws)
            })
            .collect()
    };
    let (w, nw_, nh_) = (w as usize, nw as usize, nh as usize);
    // Down the columns first, as `image` does, into floats; then along the rows.
    let mut tall = vec![0f32; w * nh_ * 4];
    for (y, (top, ws)) in taps(h, nh).iter().enumerate() {
        let row = &mut tall[y * w * 4..(y + 1) * w * 4];
        for (k, wt) in ws.iter().enumerate() {
            let src = &rgba[(top + k) * w * 4..(top + k + 1) * w * 4];
            for (d, s) in row.iter_mut().zip(src) {
                *d += *s as f32 * wt;
            }
        }
    }
    let across = taps(w as u32, nw);
    let mut out = vec![0u8; nw_ * nh_ * 4];
    for y in 0..nh_ {
        let row = &tall[y * w * 4..(y + 1) * w * 4];
        for (x, (left, ws)) in across.iter().enumerate() {
            let mut t = [0f32; 4];
            for (k, wt) in ws.iter().enumerate() {
                let p = &row[(left + k) * 4..(left + k) * 4 + 4];
                for c in 0..4 {
                    t[c] += p[c] * wt;
                }
            }
            for c in 0..4 {
                out[(y * nw_ + x) * 4 + c] = t[c].clamp(0.0, 255.0).round() as u8;
            }
        }
    }
    out
}

/// A small picture of the texture for the picker, `size` texels square.
pub fn thumbnail(img: &Image, size: u32) -> egui::ColorImage {
    // Halved first while it's well over the size (quick, and as good for shrinking).
    let (mut w, mut h, mut rgba) = (img.width, img.height, std::borrow::Cow::Borrowed(img.rgba.as_slice()));
    while w >= size * 4 && h >= size * 4 {
        rgba = std::borrow::Cow::Owned(halve(&rgba, w, h));
        (w, h) = (w / 2, h / 2);
    }
    let img = &Image { width: w, height: h, rgba: rgba.into_owned() };
    let src = image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone()).expect("sized to match");
    // Crop to a square from the middle, so a wide photo isn't squashed.
    let side = img.width.min(img.height);
    let crop = image::imageops::crop_imm(&src, (img.width - side) / 2, (img.height - side) / 2, side, side).to_image();
    let small = image::imageops::resize(&crop, size, size, image::imageops::FilterType::Triangle);
    // Over the panel colour, so see-through patterns read as what they'd lay down.
    let bg = crate::theme::pal().raised;
    let mut rgb = Vec::with_capacity((size * size * 3) as usize);
    for p in small.pixels() {
        let a = p[3] as f32 / 255.0;
        for (c, b) in [(p[0], bg.r()), (p[1], bg.g()), (p[2], bg.b())] {
            rgb.push((c as f32 * a + b as f32 * (1.0 - a)).round() as u8);
        }
    }
    egui::ColorImage::from_rgb([size as usize, size as usize], &rgb)
}

// ---------------------------------------------------------------- built-in patterns

/// A built-in pattern. Each is drawn once (about 50 ms) and kept, so the picker and the brush
/// share it. Every pattern tiles.
pub fn pattern(p: Pattern) -> Pixels {
    static DRAWN: std::sync::Mutex<Vec<(Pattern, Pixels)>> = std::sync::Mutex::new(Vec::new());
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, px)) = drawn.iter().find(|(q, _)| *q == p) {
        return px.clone();
    }
    let px = draw_pattern(p);
    drawn.push((p, px.clone()));
    px
}

fn draw_pattern(p: Pattern) -> Pixels {
    let n = PATTERN;
    let mut colour = Vec::with_capacity((n * n * 4) as usize);
    let mut height = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (c, a, h) = match p {
                Pattern::Bricks => bricks(x, y),
                Pattern::Planks => planks(x, y),
                Pattern::Tiles => tiles(x, y),
                Pattern::Grunge => grunge(x, y),
            };
            colour.extend_from_slice(&[to8(c[0]), to8(c[1]), to8(c[2]), to8(a)]);
            let h = to8(h);
            height.extend_from_slice(&[h, h, h, 255]);
        }
    }
    Pixels {
        colour: Image { width: n, height: n, rgba: colour },
        height: Image { width: n, height: n, rgba: height },
        effects: None,
        rough_map: false,
        metal_map: false,
        found: Vec::new(),
    }
}

pub(crate) fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn scale3(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

pub(crate) fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1) ^ seed.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h & 0xff_ffff) as f32 / 16_777_215.0
}

/// Smooth noise in 0..1 over a lattice of `period` cells that wraps, so it tiles.
pub(crate) fn noise(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |i: i32, j: i32| hash(i.rem_euclid(period), j.rem_euclid(period), seed);
    let a = at(xi, yi) + (at(xi + 1, yi) - at(xi, yi)) * sx;
    let b = at(xi, yi + 1) + (at(xi + 1, yi + 1) - at(xi, yi + 1)) * sx;
    a + (b - a) * sy
}

/// Layered noise in roughly 0..1. `u`, `v` run 0..1 across the pattern.
pub(crate) fn fbm(u: f32, v: f32, cells: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut total, mut period) = (0.0, 0.5, 0.0, cells);
    for o in 0..octaves {
        sum += noise(u * period as f32, v * period as f32, period, seed + o) * amp;
        total += amp;
        amp *= 0.5;
        period *= 2;
    }
    sum / total
}

fn uv(x: u32, y: u32) -> (f32, f32) {
    ((x as f32 + 0.5) / PATTERN as f32, (y as f32 + 0.5) / PATTERN as f32)
}

/// Red-brown bricks in running bond with pale mortar.
fn bricks(x: u32, y: u32) -> ([f32; 3], f32, f32) {
    let (rows, per_row, mortar) = (8, 4, 3.5);
    let bh = PATTERN / rows;
    let bw = PATTERN / per_row;
    let row = y / bh;
    let shifted = (x + (row % 2) * bw / 2) % PATTERN;
    let col = shifted / bw;
    let (lx, ly) = ((shifted % bw) as f32 + 0.5, (y % bh) as f32 + 0.5);
    let edge = lx.min(bw as f32 - lx).min(ly).min(bh as f32 - ly);
    let (u, v) = uv(x, y);
    let grit = fbm(u, v, 32, 3, 7);
    let tone = hash(col as i32, row as i32, 3);
    let in_brick = smoothstep(mortar - 0.5, mortar + 0.5, edge);
    let brick = scale3(mix3([0.55, 0.25, 0.17], [0.42, 0.19, 0.13], tone), 0.8 + 0.4 * grit);
    let brick = mix3(brick, [0.30, 0.16, 0.11], (1.0 - smoothstep(mortar, mortar + 5.0, edge)) * 0.35);
    let mortar_c = scale3([0.62, 0.59, 0.54], 0.85 + 0.3 * fbm(u, v, 64, 2, 11));
    let colour = mix3(mortar_c, brick, in_brick);
    let bevel = smoothstep(mortar, mortar + 6.0, edge);
    let h = 0.25 + 0.5 * bevel + 0.12 * (grit - 0.5) * in_brick;
    (colour, 1.0, h)
}

/// Warm wooden floorboards with grain and staggered ends.
fn planks(x: u32, y: u32) -> ([f32; 3], f32, f32) {
    let rows = 8;
    let ph = PATTERN / rows;
    let row = y / ph;
    let joint = (hash(row as i32, 0, 21) * PATTERN as f32) as u32;
    let lx = (x + PATTERN - joint) % PATTERN;
    let ly = (y % ph) as f32 + 0.5;
    let gap = 1.6;
    let edge = ly.min(ph as f32 - ly).min(lx as f32 + 0.5).min(PATTERN as f32 - lx as f32 - 0.5);
    let (u, v) = uv(x, y);
    // Grain runs along the board: noise stretched across it, then bent into rings.
    let warp = fbm(u, v * 0.25, 8, 3, 31 + row);
    let rings = (((v * rows as f32 * 6.0) + warp * 6.0 + hash(row as i32, 1, 5) * 3.0) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
    let fibre = fbm(u * 0.125, v, 64, 2, 41);
    let grain = smoothstep(0.2, 0.9, rings) * 0.7 + fibre * 0.3;
    let tone = hash(row as i32, 2, 9);
    let wood = mix3([0.69, 0.48, 0.30], [0.47, 0.30, 0.18], grain);
    let wood = scale3(wood, 0.85 + 0.25 * tone);
    let in_board = smoothstep(gap - 0.5, gap + 0.8, edge);
    let colour = mix3([0.16, 0.10, 0.06], wood, in_board);
    let h = 0.2 + 0.55 * in_board - 0.06 * grain * in_board;
    (colour, 1.0, h)
}

/// Off-white square tiles with grey grout.
fn tiles(x: u32, y: u32) -> ([f32; 3], f32, f32) {
    let per = 4;
    let s = PATTERN / per;
    let (tx, ty) = (x / s, y / s);
    let (lx, ly) = ((x % s) as f32 + 0.5, (y % s) as f32 + 0.5);
    let edge = lx.min(s as f32 - lx).min(ly).min(s as f32 - ly);
    let (u, v) = uv(x, y);
    let grout = 3.0;
    let in_tile = smoothstep(grout - 0.5, grout + 0.5, edge);
    let tone = hash(tx as i32, ty as i32, 13);
    let glaze = mix3([0.86, 0.84, 0.79], [0.78, 0.76, 0.70], tone) ;
    let glaze = scale3(glaze, 0.96 + 0.06 * fbm(u, v, 16, 3, 17));
    let grout_c = scale3([0.42, 0.40, 0.37], 0.85 + 0.3 * fbm(u, v, 64, 2, 19));
    let colour = mix3(grout_c, glaze, in_tile);
    let h = 0.25 + 0.5 * smoothstep(grout, grout + 4.0, edge);
    (colour, 1.0, h)
}

/// Dark blotches of dirt; see-through between them.
fn grunge(x: u32, y: u32) -> ([f32; 3], f32, f32) {
    let (u, v) = uv(x, y);
    let n = fbm(u, v, 4, 5, 51);
    let speck = fbm(u, v, 64, 2, 53);
    let a = (smoothstep(0.48, 0.72, n) * 0.85 + smoothstep(0.72, 0.9, speck) * 0.5).min(1.0);
    let colour = scale3([0.24, 0.18, 0.12], 0.7 + 0.5 * speck);
    (colour, a, 0.5 - 0.1 * a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_matches_a_triangle_resize() {
        // Something with edges and gradients in every channel, not square, shrunk by whole and
        // odd amounts.
        let (w, h) = (300u32, 212u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 7 % 256) as u8, (y * 3 % 256) as u8, if (x / 9 + y / 13) % 2 == 0 { 255 } else { 0 }, ((x * y) % 251) as u8]
        }).collect();
        let src = image::RgbaImage::from_raw(w, h, rgba.clone()).unwrap();
        for (nw, nh) in [(150, 106), (75, 53), (64, 64), (37, 200), (300, 212)] {
            let want = image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Triangle).into_raw();
            let got = super::shrink(&rgba, w, h, nw, nh);
            let worst = want.iter().zip(&got).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            assert!(worst <= 1, "{nw}x{nh}: off by {worst}");
        }
    }

    #[test]
    fn halving_averages_each_two_by_two() {
        let px = |v: u8| [v, v, v, 255];
        let img: Vec<u8> = [px(0), px(100), px(50), px(10), px(20), px(30), px(200), px(255), px(1)].concat();
        // 3 by 3 to 1 by 1: the top left two by two; the odd last column and row are left out.
        assert_eq!(halve(&img, 3, 3), [33, 33, 33, 255]);
        assert_eq!(halve(&[px(10), px(30)].concat(), 2, 1), [20, 20, 20, 255]);
    }

    #[test]
    fn patterns_tile() {
        for p in Pattern::ALL {
            let px = pattern(p);
            let n = PATTERN as usize;
            let at = |x: usize, y: usize| &px.colour.rgba[(y * n + x) * 4..(y * n + x) * 4 + 4];
            // Across the wrap, neighbours differ no more than neighbours inside do.
            let jump = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
            let mut worst_wrap = 0;
            let mut worst_inside = 0;
            for i in 0..n {
                worst_wrap = worst_wrap.max(jump(at(n - 1, i), at(0, i))).max(jump(at(i, n - 1), at(i, 0)));
                worst_inside = worst_inside.max(jump(at(n / 2 - 1, i), at(n / 2, i))).max(jump(at(i, n / 2 - 1), at(i, n / 2)));
            }
            assert!(worst_wrap <= worst_inside.max(48), "{p:?} has a seam: {worst_wrap} across the wrap, {worst_inside} inside");
        }
    }

    #[test]
    fn height_from_brightness() {
        let img = Image { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 255, 255, 255, 128] };
        let px = Pixels::from_image(img);
        assert_eq!(px.height.rgba, vec![0, 0, 0, 255, 255, 255, 255, 255]);
    }
}
