//! Texture sets and the GPU layer stack.
//!
//! Each material gets a texture set: a stack of layers that compute shaders flatten into
//! three maps the viewport samples (and export will write out):
//!
//! - colour: RGBA8, sRGB-encoded
//! - material: RGBA16F, roughness / metalness / height (0.5 = flat) / AO
//! - normal: RGBA8, tangent space, OpenGL convention, derived from height
//!
//! A paint layer owns three textures the brush will draw into: colour with its coverage in
//! alpha, material values, and coverage for each material channel. So a stroke that paints
//! colour and roughness leaves metalness alone. A fill layer is a constant value per channel.
//! Layers hold their textures behind `Rc`, so an undo step can keep a deleted layer alive for
//! free, and the stack itself is cheap to snapshot.

use std::rc::Rc;
use std::sync::Arc;

use eframe::egui_wgpu::wgpu;
use egui::Color32;

use crate::mesh;

/// Texels along each side of a new texture set's maps, layers and masks: 512 to 8192, set for
/// the whole work (see [`set_size`]). Each set keeps its own size after that
/// ([`TextureSet::size`]), so a crate can paint at 512 beside a hero at 4K.
static TEXTURE_SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2048);

/// Whether a fill kept as settings becomes pixels the first time it's blended. On an integrated
/// GPU laying fills from their settings at every blend made a whole blend about 4x slower (a 2K
/// smart material 54 -> 229 ms on a Raphael), and its video memory is the computer's own, so
/// there the pixels are worth more than the memory they save. Set once the adapter is known.
static FILLS_AS_PIXELS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_fills_as_pixels(on: bool) {
    FILLS_AS_PIXELS.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn fills_as_pixels() -> bool {
    FILLS_AS_PIXELS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The texture size now.
pub fn size() -> u32 {
    TEXTURE_SIZE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Change the texture size for everything made from now on. Existing textures keep theirs:
/// see [`Compositor::resample_set`].
pub fn set_size(n: u32) {
    TEXTURE_SIZE.store(n.clamp(512, 8192).next_power_of_two(), std::sync::atomic::Ordering::Relaxed);
}

/// The sizes on offer.
pub const SIZES: [u32; 5] = [512, 1024, 2048, 4096, 8192];
/// Undo snapshots copy whole tiles of this many texels square.
pub const TILE: u32 = 256;

const ACCUM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Alpha, effects and anisotropy build up in 8 bits: the layers and maps they come from and
/// go to are 8 bits too.
const ACCUM_EXTRAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const MAT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const COV_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// A paint layer's colour, material and coverage textures, in that order.
/// A paint layer's further channels: alpha (how see-through) and its coverage; two spare.
const EXTRA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// More of them: sheen (red) and its coverage (green), subsurface (blue) and its coverage.
const EFFECTS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Anisotropy: how much, the grain's direction in UV space as a doubled angle (cosine and sine,
/// 0.5 for zero) so strokes either way blend without a wrap, and the coverage.
const ANISO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Transmission: how much light passes through (red) and its coverage (green); two spare.
const TRANS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const PAINT_FORMATS: [wgpu::TextureFormat; 7] = [COLOR_FORMAT, MAT_FORMAT, COV_FORMAT, EXTRA_FORMAT, EFFECTS_FORMAT, ANISO_FORMAT, TRANS_FORMAT];

/// The brush writes all of a paint layer's textures at once, which counts 44 bytes a pixel
/// against WebGPU's default limit of 32, compositing writes six storage textures a pass
/// against its default of four, and a layer blend under a warp reads 18 textures against its
/// default of 16. Desktop GPUs allow far more; ask for what the adapter has.
pub fn raise_limits(adapter: &wgpu::Adapter, limits: &mut wgpu::Limits) {
    let has = adapter.limits();
    if has.max_color_attachment_bytes_per_sample < 44 || has.max_storage_textures_per_shader_stage < 6 || has.max_sampled_textures_per_shader_stage < 18 {
        log::warn!(
            "this GPU allows {} bytes of colour targets a pixel, {} storage textures and {} textures read a pass; painting needs 44, 6 and 18",
            has.max_color_attachment_bytes_per_sample,
            has.max_storage_textures_per_shader_stage,
            has.max_sampled_textures_per_shader_stage
        );
    }
    limits.max_sampled_textures_per_shader_stage = limits.max_sampled_textures_per_shader_stage.max(has.max_sampled_textures_per_shader_stage);
    limits.max_color_attachment_bytes_per_sample = limits.max_color_attachment_bytes_per_sample.max(has.max_color_attachment_bytes_per_sample);
    limits.max_storage_textures_per_shader_stage = limits.max_storage_textures_per_shader_stage.max(has.max_storage_textures_per_shader_stage);
    // Reading a whole 8K material map back takes a 512 MB buffer; WebGPU's default allows 256.
    limits.max_buffer_size = limits.max_buffer_size.max(has.max_buffer_size);
}
/// Layer masks and selections: one channel, grey.
pub const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// Which UV island covers a texel (0: none), read by filters so they keep to it.
const ISLAND_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Uint;
/// "No island texel near here" in the padding map.
const NO_SEED: u32 = u32::MAX;
/// A full 0 to 1 height step across one texel, scaled so a ramp over ~1 % of a 2048 map
/// reads as about 45 degrees.
/// How steep the normal map makes height: the same bumps whatever the texture size.
pub fn normal_strength(size: u32) -> f32 {
    20.0 * size as f32 / 2048.0
}

// ---------------------------------------------------------------- layer model

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
    Subtract,
    Darken,
    Lighten,
    SoftLight,
}

impl BlendMode {
    pub const ALL: [BlendMode; 9] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Add,
        BlendMode::Subtract,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::SoftLight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Add => "Add",
            BlendMode::Subtract => "Subtract",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
            BlendMode::SoftLight => "Soft light",
        }
    }
}

/// Which channels a fill layer sets, or a filter changes.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Channels {
    pub colour: bool,
    pub rough: bool,
    pub metal: bool,
    pub height: bool,
}

impl Channels {
    pub const ALL: Channels = Channels { colour: true, rough: true, metal: true, height: true };
    fn as_vec4(self) -> [f32; 4] {
        let f = |b: bool| if b { 1.0 } else { 0.0 };
        [f(self.colour), f(self.rough), f(self.metal), f(self.height)]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Fill {
    /// sRGB colour.
    pub colour: Color32,
    pub rough: f32,
    pub metal: f32,
    /// 0.5 is flat.
    pub height: f32,
    pub channels: Channels,
}

#[derive(Clone, PartialEq, Debug)]
pub enum LayerKind {
    Paint,
    Fill(Fill),
    /// A folder's heading. Its layers are the ones directly below it marked `in_folder`; its
    /// visibility, opacity and mask apply to all of them, and they blend with what's under
    /// the folder as they would loose (a pass-through folder).
    Folder,
    /// Changes what's under it (in its folder, or the whole stack below): blurs, sharpens,
    /// levels, shifts hue, warps. It has no paint of its own; its settings stay editable.
    Filter(Filter),
}

/// What a filter layer does to what's under it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum FilterKind {
    #[default]
    Blur,
    Sharpen,
    Levels,
    HueSaturation,
    Warp,
}

impl FilterKind {
    pub const ALL: [FilterKind; 5] = [FilterKind::Blur, FilterKind::Sharpen, FilterKind::Levels, FilterKind::HueSaturation, FilterKind::Warp];

    pub fn name(self) -> &'static str {
        match self {
            FilterKind::Blur => "Blur",
            FilterKind::Sharpen => "Sharpen",
            FilterKind::Levels => "Levels",
            FilterKind::HueSaturation => "Hue and saturation",
            FilterKind::Warp => "Warp",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            FilterKind::Blur => "Soften what's under it: colour, roughness, metal and height",
            FilterKind::Sharpen => "Crisp up the detail under it",
            FilterKind::Levels => "Set black, white and the tones between, for colour, roughness, metal or height",
            FilterKind::HueSaturation => "Turn the hue, and change how vivid and bright the colour under it is",
            FilterKind::Warp => "Push what's under it about, by a noise or along the painted height",
        }
    }

    /// Whether it needs the stack blurred first (into the compositor's scratch textures).
    pub fn blurs(self) -> bool {
        matches!(self, FilterKind::Blur | FilterKind::Sharpen)
    }
}

/// A filter layer's settings. Distances are in texels of a 2048 set, so a filter looks the
/// same at any size.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Filter {
    pub kind: FilterKind,
    /// Which channels it changes (hue and saturation only ever changes colour).
    pub channels: Channels,
    /// Blur and sharpen: how far it reaches.
    pub radius: f32,
    /// Sharpen: how strongly. Warp: how far it pushes.
    pub amount: f32,
    /// Warp: how many noise blobs across the texture.
    pub scale: f32,
    /// Warp: which noise.
    pub seed: u32,
    /// Warp along the slopes of the height under it, rather than by a noise.
    pub by_height: bool,
    /// Warp: push the masks about with the paint. Off, each layer's paint moves and its mask
    /// stays, so a worn edge stays where the edge is and only what's painted wobbles.
    pub masks_too: bool,
    /// Levels: shadows, highlights, midtones (as 1/gamma: above 1 lifts them).
    pub levels: [f32; 3],
    /// Hue (turns, -0.5..0.5), saturation (0 grey, 1 as it was, 2 twice), brightness (added).
    pub hsv: [f32; 3],
}

impl Default for Filter {
    fn default() -> Self {
        Filter { kind: FilterKind::Blur, channels: Channels::ALL, radius: 8.0, amount: 1.0, scale: 8.0, seed: 1, by_height: false, masks_too: false, levels: [0.0, 1.0, 1.0], hsv: [0.0, 1.0, 0.0] }
    }
}

impl Filter {
    /// A filter of this kind with its usual settings.
    pub fn new(kind: FilterKind) -> Self {
        match kind {
            FilterKind::Sharpen => Filter { kind, radius: 2.0, amount: 1.0, ..Default::default() },
            FilterKind::Warp => Filter { kind, amount: 16.0, ..Default::default() },
            FilterKind::HueSaturation => Filter { kind, channels: Channels { colour: true, rough: false, metal: false, height: false }, ..Default::default() },
            _ => Filter { kind, ..Default::default() },
        }
    }

    /// A warp that moves each layer's paint under it and leaves the masks where they are.
    pub fn moves_paint(&self) -> bool {
        self.kind == FilterKind::Warp && !self.masks_too
    }

    /// How far from a texel it reads the stack under it, in texels of a set `texel_scale` times
    /// 2048 wide. A sample off the island goes to the island's nearest texel, which can be as far
    /// again, and a blur's second pass reads the first's results, which read further still.
    pub fn reach(&self, texel_scale: f32) -> f32 {
        match self.kind {
            FilterKind::Blur | FilterKind::Sharpen => 4.0 * self.radius.max(1.0) * texel_scale + 4.0,
            // The push (up to its amount each way), the four texels round where it lands, and
            // the height either side when it goes downhill.
            FilterKind::Warp => 2.0 * (1.5 * self.amount.abs() * texel_scale + 2.0) + 4.0 * texel_scale,
            FilterKind::Levels | FilterKind::HueSaturation => 0.0,
        }
    }
}

/// The textures a paint layer owns, all at its set's size.
pub struct PaintPixels {
    pub color: wgpu::Texture,
    pub mat: wgpu::Texture,
    pub cov: wgpu::Texture,
    color_view: wgpu::TextureView,
    mat_view: wgpu::TextureView,
    cov_view: wgpu::TextureView,
    /// Alpha, clear coat, sheen, subsurface and anisotropy: made the first time a stroke
    /// paints one of them, since most layers never do (and they'd take 192 MB a layer at 4K).
    /// Shared with the stroke painting the layer, which may be the one to make them.
    extras: Rc<std::cell::OnceCell<Extras>>,
    /// Which live material each texel shows (see [`crate::live::LayerIds`]): made with the
    /// first stroke to lay one.
    live: std::cell::OnceCell<crate::live::LayerIds>,
}

/// A paint layer's further channels (see [`PaintPixels::extras`]).
pub struct Extras {
    /// Alpha in red (0 see-through, 1 solid), its coverage in green; clear coat and its
    /// coverage in blue and alpha.
    pub extra: wgpu::Texture,
    /// Sheen and its coverage, subsurface and its coverage.
    pub effects: wgpu::Texture,
    /// Anisotropy, its grain's direction (doubled angle, cosine and sine), its coverage.
    pub aniso: wgpu::Texture,
    /// Transmission (how much light passes through) and its coverage.
    pub trans: wgpu::Texture,
    extra_view: wgpu::TextureView,
    effects_view: wgpu::TextureView,
    aniso_view: wgpu::TextureView,
    trans_view: wgpu::TextureView,
    /// Whether transmission has been painted in this layer (or came with it): the view only
    /// draws what's behind see-through surfaces while some layer has.
    pub trans_used: std::cell::Cell<bool>,
}

impl Extras {
    /// Empty: nothing painted, so nothing covered.
    pub fn new(device: &wgpu::Device, size: u32) -> Self {
        let extra = layer_texture(device, "layer alpha", EXTRA_FORMAT, size);
        let effects = layer_texture(device, "layer effects", EFFECTS_FORMAT, size);
        let aniso = layer_texture(device, "layer anisotropy", ANISO_FORMAT, size);
        let trans = layer_texture(device, "layer transmission", TRANS_FORMAT, size);
        Self {
            extra_view: extra.create_view(&Default::default()),
            effects_view: effects.create_view(&Default::default()),
            aniso_view: aniso.create_view(&Default::default()),
            trans_view: trans.create_view(&Default::default()),
            trans_used: Default::default(),
            extra,
            effects,
            aniso,
            trans,
        }
    }

    /// The textures with their bytes per texel.
    pub fn textures(&self) -> [(&wgpu::Texture, u32); 4] {
        [(&self.extra, 4), (&self.effects, 4), (&self.aniso, 4), (&self.trans, 4)]
    }
}

/// A paint layer's further channels, made when first painted (see [`PaintPixels::extras`]).
pub type ExtrasCell = Rc<std::cell::OnceCell<Extras>>;

impl PaintPixels {
    /// GPU memory the layer's textures take.
    pub fn bytes(&self) -> u64 {
        self.textures().into_iter().map(|(t, _)| crate::stats::texture_bytes(t)).sum::<u64>() + self.live().map_or(0, |l| crate::stats::texture_bytes(&l.texture))
    }

    /// Which live material each texel shows, if a stroke has laid one.
    pub fn live(&self) -> Option<&crate::live::LayerIds> {
        self.live.get()
    }

    /// The same, made (no material anywhere) if it wasn't yet.
    pub fn ensure_live(&self, device: &wgpu::Device) -> &crate::live::LayerIds {
        self.live.get_or_init(|| crate::live::LayerIds::new(device, self.size()))
    }

    /// A fully transparent layer.
    pub fn new(device: &wgpu::Device, size: u32) -> Self {
        Self::from_textures(Self::textures_for(device, size))
    }

    /// A paint layer's colour, material and coverage textures, empty: to make on a worker and
    /// pass to [`PaintPixels::from_textures`].
    pub fn textures_for(device: &wgpu::Device, size: u32) -> [wgpu::Texture; 3] {
        [layer_texture(device, "layer colour", COLOR_FORMAT, size), layer_texture(device, "layer material", MAT_FORMAT, size), layer_texture(device, "layer coverage", COV_FORMAT, size)]
    }

    pub fn from_textures([color, mat, cov]: [wgpu::Texture; 3]) -> Self {
        Self {
            color_view: color.create_view(&Default::default()),
            mat_view: mat.create_view(&Default::default()),
            cov_view: cov.create_view(&Default::default()),
            color,
            mat,
            cov,
            extras: Default::default(),
            live: Default::default(),
        }
    }

    /// An empty layer at `size` with the same textures as this one (so its pixels can be
    /// copied or resampled across, texture for texture).
    pub fn like(&self, device: &wgpu::Device, size: u32) -> Self {
        let out = Self::new(device, size);
        if let Some(x) = self.extras() {
            out.ensure_extras(device).trans_used.set(x.trans_used.get());
        }
        out
    }

    /// The further channels, made (empty) if they weren't yet, as `from` has them: a copy of
    /// the layer keeps what it knows about its transmission.
    pub fn ensure_extras_like(&self, device: &wgpu::Device, from: &PaintPixels) -> &Extras {
        let x = self.ensure_extras(device);
        if let Some(f) = from.extras() {
            x.trans_used.set(f.trans_used.get());
        }
        x
    }

    /// Texels along each side.
    pub fn size(&self) -> u32 {
        self.color.width()
    }

    /// The further channels, if anything has painted them.
    pub fn extras(&self) -> Option<&Extras> {
        self.extras.get()
    }

    /// The further channels, made (empty) if they weren't yet.
    pub fn ensure_extras(&self, device: &wgpu::Device) -> &Extras {
        self.extras.get_or_init(|| Extras::new(device, self.size()))
    }

    /// The cell holding the further channels, for a stroke that may make them.
    pub fn extras_cell(&self) -> ExtrasCell {
        self.extras.clone()
    }

    /// A layer with these pixels: colour, material, coverage, alpha, effects and anisotropy,
    /// tightly packed at `size`. The last three are only made when something's painted there.
    /// A layer from its maps' bytes, all at once.
    #[cfg(test)]
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, data: [&[u8]; 7]) -> Self {
        let pixels = Self::new(device, size);
        if data[3..].iter().any(|d| d.iter().any(|&b| b != 0)) {
            pixels.ensure_extras(device);
        }
        for (i, bytes) in data.into_iter().enumerate().take(pixels.textures().len()) {
            pixels.write_map(queue, i, bytes);
        }
        pixels
    }

    /// Write map `i` (in [`Self::textures`] order) from its bytes.
    #[cfg(test)]
    pub fn write_map(&self, queue: &wgpu::Queue, i: usize, bytes: &[u8]) {
        if let Some((tex, bpp)) = self.textures().get(i) {
            write_full(queue, tex, bytes, *bpp);
        }
    }

    /// Rows `rows` of map `i` (see [`Self::textures`]), from `bytes`, all of the map's rows.
    pub fn write_map_rows(&self, queue: &wgpu::Queue, i: usize, bytes: &[u8], rows: std::ops::Range<u32>) {
        let Some((tex, bpp)) = self.textures().get(i).copied() else { return };
        let width = tex.width();
        let row = (width * bpp) as usize;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: rows.start, z: 0 }, aspect: wgpu::TextureAspect::All },
            &bytes[rows.start as usize * row..rows.end as usize * row],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * bpp), rows_per_image: Some(rows.len() as u32) },
            wgpu::Extent3d { width, height: rows.len() as u32, depth_or_array_layers: 1 },
        );
    }

    /// Bytes per texel of map `i`.
    pub fn map_bpp(&self, i: usize) -> Option<u32> {
        self.textures().get(i).map(|t| t.1)
    }

    /// The textures with their bytes per texel, in a fixed order: colour, material and
    /// coverage, then alpha, effects and anisotropy if the layer has them.
    pub fn textures(&self) -> Vec<(&wgpu::Texture, u32)> {
        let mut out = vec![(&self.color, 4), (&self.mat, 8), (&self.cov, 4)];
        if let Some(x) = self.extras() {
            out.extend(x.textures());
        }
        out
    }

    /// The same, as owned handles (for undo snapshots and strokes).
    pub fn targets(&self) -> Vec<(wgpu::Texture, u32)> {
        self.textures().into_iter().map(|(t, bpp)| (t.clone(), bpp)).collect()
    }
}

/// Greyscale layer mask in the red channel; white shows the layer.
pub struct Mask {
    pub texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Mask {
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn white(device: &wgpu::Device, queue: &wgpu::Queue, size: u32) -> Self {
        let texture = layer_texture(device, "layer mask", MASK_FORMAT, size);
        write_full(queue, &texture, &vec![255u8; (size * size) as usize], 1);
        Self { view: texture.create_view(&Default::default()), texture }
    }

    /// Not filled in: for drawing a whole mask into straight away.
    pub fn blank(device: &wgpu::Device, size: u32) -> Self {
        let texture = layer_texture(device, "layer mask", MASK_FORMAT, size);
        Self { view: texture.create_view(&Default::default()), texture }
    }

    /// All black: for a selection being drawn, which starts with nothing.
    pub fn black(device: &wgpu::Device, queue: &wgpu::Queue, size: u32) -> Self {
        let texture = layer_texture(device, "selection shape", MASK_FORMAT, size);
        write_full(queue, &texture, &vec![0u8; (size * size) as usize], 1);
        Self { view: texture.create_view(&Default::default()), texture }
    }

    /// Texels along each side.
    pub fn size(&self) -> u32 {
        self.texture.width()
    }

    /// A mask from RGBA8 texels, `size` square (only red counts).
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, rgba: &[u8]) -> Self {
        let texture = layer_texture(device, "layer mask", MASK_FORMAT, size);
        let red: Vec<u8> = rgba.chunks_exact(4).map(|p| p[0]).collect();
        write_full(queue, &texture, &red, 1);
        Self { view: texture.create_view(&Default::default()), texture }
    }

    /// A map in colours, from RGBA8 texels, `size` square: for the viewport to show a bake as
    /// it is, so it isn't a mask to paint through.
    pub fn upload_colour(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, rgba: &[u8]) -> Self {
        let texture = layer_texture(device, "baked colours", wgpu::TextureFormat::Rgba8Unorm, size);
        write_full(queue, &texture, rgba, 4);
        Self { view: texture.create_view(&Default::default()), texture }
    }

    /// A mask from grey bytes, one a texel, `size` square.
    pub fn upload_grey(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, grey: &[u8]) -> Self {
        let texture = layer_texture(device, "layer mask", MASK_FORMAT, size);
        write_full(queue, &texture, grey, 1);
        Self { view: texture.create_view(&Default::default()), texture }
    }

    /// The grey read back, as RGBA8 texels (grey, grey, grey, opaque). Returns the width.
    pub fn read_rgba(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> (u32, Vec<u8>) {
        let (size, red) = read_level(device, queue, &self.texture, 0, 1);
        (size, red.into_iter().flat_map(|r| [r, r, r, 255]).collect())
    }
}

/// A number no other layer has had this run.
pub fn fresh_uid() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone)]
pub struct Layer {
    /// Names the layer across the UDIM tiles of a material: its twins in the other tiles' stacks
    /// have the same one (see [`crate::tiles`]). Copies get a new one.
    pub uid: u64,
    /// The layer this one was copied from, so its twins in the other tiles can be copies too.
    pub from: Option<u64>,
    pub name: String,
    pub kind: LayerKind,
    pub blend: BlendMode,
    pub opacity: f32,
    pub visible: bool,
    /// Thumbnail colour for paint layers; `None` shows an empty (checker) thumbnail.
    pub swatch: Option<Color32>,
    /// The paint layer's pixels, or the settings that lay them while nothing has needed them
    /// (see [`LayerPixels`]); read through [`Layer::pixels`], [`Layer::raster`] and
    /// [`Layer::is_paint`].
    pub px: LayerPixels,
    pub mask: Option<Rc<Mask>>,
    pub mask_invert: bool,
    /// A mask that follows what's painted under the layer, worked out live as it's blended.
    pub follows: Option<Follows>,
    /// The mask is made from a bake by this recipe, and worked out again when it changes (see
    /// [`crate::smart_mask`]); what's painted on the mask stays on top.
    pub smart: Option<crate::smart_mask::SmartMask>,
    /// Colour adjustments laid over what the layer paints.
    pub adjust: Adjust,
    /// How a texture filled this layer, so it can be moved, sized and turned again. Gone once
    /// the layer is painted on, since laying it again would wipe that paint.
    pub placed: Option<Placement>,
    /// One of the layers of the folder heading above it.
    pub in_folder: bool,
    /// A folder shown closed in the list. Not part of the work, so not an undo step.
    pub collapsed: bool,
    /// A folder whose layers are put together on their own first, then laid on what's under
    /// it with the folder's blend mode, as one layer. Otherwise (pass through) they blend
    /// with what's under the folder one by one.
    pub blends_alone: bool,
    /// Paint lands only where the layer already has paint, and leaves how solid it is alone, so
    /// a shape can be shaded or recoloured without spilling over its edge.
    pub alpha_lock: bool,
    /// A decal or lettering kept on this layer to change later (see [`crate::decal::Object`]),
    /// until it's flattened. Painting on the layer flattens it.
    pub decal: Option<crate::decal::Object>,
    /// A path drawn with the Path tool, kept on this layer to edit and lay again (see
    /// [`crate::path_tool::PathObject`]), until it's flattened. Painting on the layer flattens it.
    pub path: Option<crate::path_tool::PathObject>,
    /// Paint kept over the text on the layer below it: strokes made on a text land here, so the
    /// text stays live under them.
    pub over_text: bool,
}

/// A mask worked out from what's painted under a layer (in its folder, if the folder blends as
/// one), as the layer is blended, so it moves the moment that paint does: wear round a painted
/// dent, grime in a painted scratch. It joins the layer's own mask, if it has one, before
/// that's inverted.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Follows {
    pub read: FollowRead,
    pub shape: FollowShape,
    /// How far round each texel it looks for edges and hollows, in texels at 2048.
    pub width: f32,
    /// 0 shows none of it, 1 all.
    pub amount: f32,
    /// How gently it fades in, 0 a hard edge.
    pub softness: f32,
    /// With a mask of its own: shown where either shows, or only where both do.
    pub within: bool,
}

impl Default for Follows {
    fn default() -> Self {
        Follows { read: FollowRead::Height, shape: FollowShape::Edges, width: 10.0, amount: 0.6, softness: 0.3, within: false }
    }
}

impl Follows {
    /// Texels it reads round each one, at `texel_scale` texels for each at 2048.
    pub fn reach(&self, texel_scale: f32) -> f32 {
        match self.shape {
            FollowShape::Edges | FollowShape::Hollows => self.width * texel_scale,
            FollowShape::High | FollowShape::Low => 0.0,
        }
    }
}

/// What a following mask reads from the paint under the layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum FollowRead {
    #[default]
    Height,
    /// How light the colour is.
    Brightness,
}

impl FollowRead {
    pub const ALL: [FollowRead; 2] = [FollowRead::Height, FollowRead::Brightness];
    pub fn name(self) -> &'static str {
        match self {
            FollowRead::Height => "Height",
            FollowRead::Brightness => "Brightness",
        }
    }
}

/// Where a following mask shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum FollowShape {
    /// Round the rims of what stands up: worn paint on a dent's lip, chipped raised lettering.
    #[default]
    Edges,
    /// In what's sunk below its surroundings: grime in a scratch, dirt in a dent.
    Hollows,
    /// Wherever it's high (or light).
    High,
    /// Wherever it's low (or dark).
    Low,
}

impl FollowShape {
    pub const ALL: [FollowShape; 4] = [FollowShape::Edges, FollowShape::Hollows, FollowShape::High, FollowShape::Low];
    pub fn name(self, read: FollowRead) -> &'static str {
        match (self, read) {
            (FollowShape::Edges, _) => "Edges",
            (FollowShape::Hollows, _) => "Hollows",
            (FollowShape::High, FollowRead::Height) => "High",
            (FollowShape::Low, FollowRead::Height) => "Low",
            (FollowShape::High, FollowRead::Brightness) => "Light",
            (FollowShape::Low, FollowRead::Brightness) => "Dark",
        }
    }
    pub fn about(self, read: FollowRead) -> &'static str {
        match (self, read) {
            (FollowShape::Edges, FollowRead::Height) => "Round the rims of what's painted raised or dented: worn paint on a dent's lip, chipped lettering",
            (FollowShape::Hollows, FollowRead::Height) => "In what's painted sunk: grime in scratches, dirt in dents",
            (FollowShape::High, FollowRead::Height) => "Wherever the paint under it is raised",
            (FollowShape::Low, FollowRead::Height) => "Wherever the paint under it is sunk",
            (FollowShape::Edges, FollowRead::Brightness) => "Round light shapes, on their light side",
            (FollowShape::Hollows, FollowRead::Brightness) => "Round dark shapes, on their dark side",
            (FollowShape::High, FollowRead::Brightness) => "Wherever the colour under it is light",
            (FollowShape::Low, FollowRead::Brightness) => "Wherever the colour under it is dark",
        }
    }
}

/// A picture or material laid over a whole paint layer, and how.
#[derive(Clone)]
pub struct Placement {
    /// What it was filled with: a pattern's settings, a graph or a material can be changed and
    /// laid again.
    pub source: crate::brush_texture::Source,
    pub texture: crate::brush_texture::GpuTexture,
    /// What the fill laid down: colour, channels, opacity, the texture's projection.
    pub paint: crate::brush::Paint,
    /// Where it was seen from, for a texture fixed to the view.
    pub view: crate::brush::View,
    /// The projection's own repeat, before `scale`.
    pub base_tile: f32,
    /// Times the base repeat.
    pub scale: f32,
    /// Degrees.
    pub turn: f32,
    /// Shift across and up, in repeats.
    pub offset: [f32; 2],
    /// Where the UDIM tile it is laid in starts in the UVs the pattern runs over (right, and
    /// down in Umber's v), so the pattern carries on across the tiles instead of starting again
    /// in each. Nothing for a material of one tile.
    pub origin: [f32; 2],
}

/// A layer's colour, adjusted: hue turned, saturation and contrast scaled, brightness added.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Adjust {
    /// Turns of the colour wheel, -0.5..0.5.
    pub hue: f32,
    /// 0 grey, 1 as painted, 2 twice as vivid.
    pub saturation: f32,
    /// Added, -1..1.
    pub brightness: f32,
    /// About mid grey: 0 flat, 1 as painted, 2 doubled.
    pub contrast: f32,
    /// Levels: this and darker becomes black, 0..1.
    pub shadows: f32,
    /// This and lighter becomes white, 0..1.
    pub highlights: f32,
    /// The power the tones between are raised to, as 1/gamma: above 1 lifts them.
    pub midtones: f32,
}

impl Default for Adjust {
    fn default() -> Self {
        Adjust { hue: 0.0, saturation: 1.0, brightness: 0.0, contrast: 1.0, shadows: 0.0, highlights: 1.0, midtones: 1.0 }
    }
}

impl Adjust {
    pub fn is_identity(&self) -> bool {
        *self == Adjust::default()
    }
}

/// What a paint layer's pixels are: textures of its own, or, for a fill nothing has painted on
/// since, only the settings that lay it (`Layer::placed`), which the compositor works out each
/// frame and which take no video memory. The first time anything needs the pixels
/// ([`Layer::pixels`]: a stroke, a filter, copy, merge, export, saving the pixels) they are
/// made, once, and stay.
///
/// Copies of a layer (the undo history's, the stack as last committed) share the one slot, as
/// they share the textures of a layer that has them: pixels made for the layer are made for its
/// copies, which is what undo needs, since a stroke that is undone puts the layer back to what
/// the copies hold. A fill laid again with other settings is given a slot of its own.
///
/// Reach for the pixels through [`Layer::pixels`] (makes them), [`Layer::raster`] (only what's
/// already there, for sites that are right to pass over a fill nobody has needed the pixels of)
/// and [`Layer::is_paint`] (whether the layer is a paint layer at all), never the fields.
#[derive(Clone, Default)]
pub struct LayerPixels {
    slot: Option<Rc<PixelSlot>>,
}

struct PixelSlot {
    made: std::cell::OnceCell<Rc<PaintPixels>>,
    lazy: Option<LazyFill>,
}

impl LayerPixels {
    /// A layer with these pixels.
    pub fn made(pixels: Rc<PaintPixels>) -> Self {
        Self { slot: Some(Rc::new(PixelSlot { made: std::cell::OnceCell::from(pixels), lazy: None })) }
    }

    /// A fill that is laid from its settings until something needs its pixels.
    pub fn lazy(fill: LazyFill) -> Self {
        Self { slot: Some(Rc::new(PixelSlot { made: Default::default(), lazy: Some(fill) })) }
    }

    fn made_pixels(&self) -> Option<&Rc<PaintPixels>> {
        self.slot.as_ref()?.made.get()
    }

    /// The same pixels, or the same fill with the same slot.
    fn same(&self, o: &Self) -> bool {
        match (&self.slot, &o.slot) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || matches!((a.made.get(), b.made.get()), (Some(x), Some(y)) if Rc::ptr_eq(x, y)),
            _ => false,
        }
    }
}

/// What it takes to make a lazy fill's pixels when they're needed: the GPU's own, so no site
/// that needs them has to carry any, the size of the set it lies in, and the set's model.
#[derive(Clone)]
pub struct LazyFill {
    gpu: Rc<LayGpu>,
    size: u32,
    /// The model of the set the fill lies in, for one laid from the model's own points. Taken
    /// from the set each time it is composited, so a fill copied into another set (a tile
    /// of a UDIM material) lays on that set's model.
    surface: std::cell::RefCell<Rc<SurfaceSlot>>,
    /// A fill laid inside a selection keeps it: the selection's own mask (a selection that is
    /// changed is made again, never edited, so this stays what it was), and the settings, which
    /// the layer's `placed` doesn't hold since a fill like this can't be moved or sized again.
    within: Option<Rc<(Placement, Rc<Mask>)>>,
}

impl LazyFill {
    /// The same fill for a set of another size.
    pub fn resized(&self, size: u32) -> Self {
        Self { gpu: self.gpu.clone(), size, surface: self.surface.clone(), within: None }
    }

    /// The same fill, laid inside `mask` with `placed`'s settings.
    pub fn within(mut self, placed: Placement, mask: Rc<Mask>) -> Self {
        self.within = Some(Rc::new((placed, mask)));
        self
    }

    /// The fill's own pixels, laid as the compositor lays it.
    fn lay(&self, placed: Option<&Placement>) -> PaintPixels {
        let pixels = PaintPixels::new(&self.gpu.device, self.size);
        let (placed, mask) = match (&self.within, placed) {
            (Some(w), None) => (Some(&w.0), Some(w.1.view())),
            _ => (placed, None),
        };
        if let Some(p) = placed
            && let Some(consts) = p.lay_consts()
        {
            self.gpu.lay_into(&pixels, &p.texture, &consts, &self.surface.borrow(), mask);
        }
        pixels
    }
}

/// A set's model as the lay pass needs it to lay a texture wrapped round the model or fixed to
/// the view: the mesh's own buffers, and a map of which triangle the brush's pass draws at
/// each texel, made when a fill needs it and dropped when none does.
#[derive(Default)]
pub struct SurfaceSlot {
    inner: std::cell::RefCell<SurfaceInner>,
}

#[derive(Default)]
struct SurfaceInner {
    mesh: Option<SetMesh>,
    map: Option<SurfaceMap>,
}

#[derive(Clone)]
struct SetMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    ranges: Vec<std::ops::Range<u32>>,
    long_z: bool,
}

struct SurfaceMap {
    size: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// A set's model, ready for the lay pass.
#[derive(Clone)]
struct Surface {
    triangles: wgpu::TextureView,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    long_z: bool,
}

impl SurfaceSlot {
    /// The set's model has changed (or been loaded): what was worked out from the old one goes.
    pub fn set_mesh(&self, vertices: &wgpu::Buffer, indices: &wgpu::Buffer, ranges: &[std::ops::Range<u32>], long_z: bool) {
        let mut inner = self.inner.borrow_mut();
        inner.mesh = Some(SetMesh { vertices: vertices.clone(), indices: indices.clone(), ranges: ranges.to_vec(), long_z });
        inner.map = None;
    }

    /// Drop the map of triangles, to be made again if a fill needs it.
    fn release(&self) {
        self.inner.borrow_mut().map = None;
    }

    /// Video memory the map takes.
    pub fn bytes(&self) -> u64 {
        self.inner.borrow().map.as_ref().map_or(0, |m| crate::stats::texture_bytes(&m.texture))
    }
}

/// The pipeline that writes a lazy fill into a layer, and the brush's way of looking a texture up.
pub struct LayGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    module: wgpu::ShaderModule,
    pipeline: wgpu::ComputePipeline,
    /// The same, for a fill that lays alpha, coat, sheen, subsurface, anisotropy or transmission;
    /// seven storage textures a pass, so only made when one does.
    extras_pipeline: std::cell::OnceCell<wgpu::ComputePipeline>,
    /// Draws the number of the model's triangle at each texel (see [`SurfaceMap`]).
    triangles_pipeline: std::cell::OnceCell<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    /// Stand-ins for what a fill doesn't use: one white texel, one empty texel, a buffer.
    white: wgpu::TextureView,
    none: wgpu::TextureView,
    buffer: wgpu::Buffer,
}

/// A fill's settings as the shaders read them (see `LayConsts` in `lay.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LayConsts {
    /// Repeats per UV unit, the cosine and sine of its turn, 1 to break up repeats.
    tex: [f32; 4],
    /// The shift across and up, then whether the texture's roughness and metalness stand in for the sliders.
    shift: [f32; 4],
    /// The roughness, metalness and height sliders, then the glow.
    mat: [f32; 4],
    channels: [f32; 4],
    /// The coverage it lays, then the alpha it paints.
    opacity: [f32; 4],
    /// The projection (1 surface, 2 UV, 3 view), whether the model is longer front to back than across, the texture's grain.
    look: [f32; 4],
    /// The view's width and height in pixels.
    view: [f32; 4],
    /// Whether it lays glow, alpha and clear coat, then the coat's amount.
    fx: [f32; 4],
    /// The sheen, subsurface, anisotropy and transmission it lays (-1 for none).
    fx2: [f32; 4],
    /// Whether the texture's surface alpha is its transmission, the effects it brings, whether a selection limits it, whether it lays anything for the further textures.
    tex2: [f32; 4],
    view_proj: [[f32; 4]; 4],
}

impl LayConsts {
    /// Whether it lays something the layer keeps in its further textures (alpha, coat, sheen,
    /// subsurface, anisotropy, transmission).
    pub fn has_extras(&self) -> bool {
        self.fx[1] > 0.5 || self.fx[2] > 0.5 || self.fx2.iter().any(|&v| v >= 0.0)
    }

    /// Whether it lays transmission, which the view draws what's behind see-through surfaces for.
    pub fn has_transmission(&self) -> bool {
        self.fx2[3] >= 0.0
    }

    /// Whether it needs the model's own points, not just the UVs.
    pub fn needs_surface(&self) -> bool {
        self.look[0] != 2.0
    }

    /// The same for a model longer front to back than across (what the shader's surface projection turns by).
    fn with_model(mut self, long_z: bool) -> Self {
        self.look[1] = long_z as u32 as f32;
        self
    }

    /// The same, with a selection limiting it.
    fn with_selection(mut self) -> Self {
        self.tex2[2] = 1.0;
        self
    }
}

impl LayGpu {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, sampler: wgpu::Sampler) -> Self {
        use wgpu::util::DeviceExt as _;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lay fill"),
            source: wgpu::ShaderSource::Wgsl(concat!(include_str!("shaders/lay.wgsl"), include_str!("shaders/lay_fill.wgsl")).into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("lay fill"),
            layout: None,
            module: &module,
            entry_point: Some("lay_fill"),
            compilation_options: Default::default(),
            cache: None,
        });
        let texel = |label, format, bytes: &[u8]| {
            device
                .create_texture_with_data(
                    queue,
                    &wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    bytes,
                )
                .create_view(&Default::default())
        };
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("lay stand-in"), size: 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        Self {
            device: device.clone(),
            queue: queue.clone(),
            module,
            pipeline,
            extras_pipeline: Default::default(),
            triangles_pipeline: Default::default(),
            sampler,
            white: texel("lay selection stand-in", MASK_FORMAT, &[255]),
            none: texel("lay triangles stand-in", COLOR_FORMAT, &[0; 4]),
            buffer,
        }
    }

    /// The model's triangles for the lay pass: the buffers, and the map of which triangle shows
    /// at each texel of a set `size` texels across, made now if it isn't there. `None` while
    /// the slot has no model.
    fn surface(&self, slot: &SurfaceSlot, size: u32) -> Option<Surface> {
        let mut inner = slot.inner.borrow_mut();
        let mesh = inner.mesh.clone()?;
        if inner.map.as_ref().is_none_or(|m| m.size != size) {
            inner.map = Some(self.draw_triangles(&mesh, size));
        }
        let map = inner.map.as_ref()?;
        Some(Surface { triangles: map.view.clone(), vertices: mesh.vertices, indices: mesh.indices, long_z: mesh.long_z })
    }

    /// Draw the model into the UV square the way the brush's fill pass does (same corners, same
    /// triangles, the earlier one where two overlap), each texel holding its triangle's number
    /// plus one in four bytes.
    fn draw_triangles(&self, mesh: &SetMesh, size: u32) -> SurfaceMap {
        let pipeline = self.triangles_pipeline.get_or_init(|| {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("lay triangles"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/lay_triangles.wgsl").into()) });
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lay triangles"),
                layout: None,
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        let make = |label, format, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let texture = make("model triangles", COLOR_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        let view = texture.create_view(&Default::default());
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lay triangles"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: mesh.vertices.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: mesh.indices.as_entire_binding() }],
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lay triangles") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lay triangles"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            // Last to draw wins a texel, so the triangles go in the other order to the brush's: the
            // shader turns each range round, by the sum of its first and last triangle (the instance).
            for r in mesh.ranges.iter().rev() {
                let turn = r.start / 3 + r.end / 3 - 1;
                pass.draw(r.clone(), turn..turn + 1);
            }
        }
        self.queue.submit([enc.finish()]);
        SurfaceMap { size, texture, view }
    }

    /// Write the fill into `pixels` (empty, at the size of the set), with the selection's mask
    /// if one limits it.
    fn lay_into(&self, pixels: &PaintPixels, texture: &crate::brush_texture::GpuTexture, consts: &LayConsts, surface: &SurfaceSlot, mask: Option<&wgpu::TextureView>) {
        use wgpu::util::DeviceExt as _;
        let found = if consts.needs_surface() { self.surface(surface, pixels.size()) } else { None };
        if consts.needs_surface() && found.is_none() {
            log::warn!("a fill laid from the model's own points has no model to lay it from");
            return;
        }
        let mut consts = found.as_ref().map_or(*consts, |s| consts.with_model(s.long_z));
        if mask.is_some() {
            consts = consts.with_selection();
        }
        let extras = consts.has_extras().then(|| pixels.extras.get_or_init(|| Extras::new(&self.device, pixels.size())));
        if let Some(x) = extras
            && consts.has_transmission()
        {
            x.trans_used.set(true);
        }
        let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("lay fill"), contents: bytemuck::bytes_of(&consts), usage: wgpu::BufferUsages::UNIFORM });
        let pipeline = match extras {
            Some(_) => self.extras_pipeline.get_or_init(|| {
                self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("lay fill with extras"),
                    layout: None,
                    module: &self.module,
                    entry_point: Some("lay_fill_extras"),
                    compilation_options: Default::default(),
                    cache: None,
                })
            }),
            None => &self.pipeline,
        };
        let view = wgpu::BindingResource::TextureView;
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: view(&texture.colour) },
            wgpu::BindGroupEntry { binding: 2, resource: view(&texture.height) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 4, resource: view(&pixels.color_view) },
            wgpu::BindGroupEntry { binding: 5, resource: view(&pixels.mat_view) },
            wgpu::BindGroupEntry { binding: 6, resource: view(&pixels.cov_view) },
            wgpu::BindGroupEntry { binding: 7, resource: view(found.as_ref().map_or(&self.none, |s| &s.triangles)) },
            wgpu::BindGroupEntry { binding: 8, resource: view(&texture.effects) },
            wgpu::BindGroupEntry { binding: 9, resource: view(mask.unwrap_or(&self.white)) },
            wgpu::BindGroupEntry { binding: 47, resource: found.as_ref().map_or(&self.buffer, |s| &s.vertices).as_entire_binding() },
            wgpu::BindGroupEntry { binding: 48, resource: found.as_ref().map_or(&self.buffer, |s| &s.indices).as_entire_binding() },
        ];
        if let Some(x) = extras {
            entries.extend([
                wgpu::BindGroupEntry { binding: 10, resource: view(&x.extra_view) },
                wgpu::BindGroupEntry { binding: 11, resource: view(&x.effects_view) },
                wgpu::BindGroupEntry { binding: 12, resource: view(&x.aniso_view) },
                wgpu::BindGroupEntry { binding: 13, resource: view(&x.trans_view) },
            ]);
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("lay fill"), layout: &pipeline.get_bind_group_layout(0), entries: &entries });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lay fill") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("lay fill"), timestamp_writes: None });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            let n = pixels.size().div_ceil(8);
            pass.dispatch_workgroups(n, n, 1);
        }
        self.queue.submit([enc.finish()]);
    }
}

impl Placement {
    /// The texture as it lies now: how it was first laid, at the size, turn and shift it has
    /// been given since.
    pub fn laid(&self) -> Option<crate::brush::TexturePaint> {
        let (tile, rotation) = (self.base_tile * self.scale, self.turn.to_radians());
        let (cs, sn) = (rotation.cos(), rotation.sin());
        // Reading the pattern further along, as the tile is: the same as shifting it back.
        let o = [self.origin[0] / tile.max(1e-6), self.origin[1] / tile.max(1e-6)];
        let offset = [self.offset[0] - (o[0] * cs - o[1] * sn), self.offset[1] - (o[0] * sn + o[1] * cs)];
        self.paint.texture.map(|t| crate::brush::TexturePaint { tile, rotation, offset, ..t })
    }

    /// Whether a fill laid like this can be left as settings and laid by the compositor: a
    /// texture laid over the model (across the UVs, wrapped round it or fixed to the view), solid
    /// all over, with nothing else on the brush that would change a texel.
    pub fn lays_from_settings(&self) -> bool {
        let (p, t) = (&self.paint, &self.texture);
        // Laid on the texture flat, the view places UVs and not the model's points: not something
        // a fill is laid from here.
        matches!(p.texture, Some(x) if x.projection == crate::brush_texture::Projection::Uv || !self.view.flat)
            && p.mode == crate::brush::Mode::Fill
            && p.grain.is_none()
            && !p.decal
            && !p.square
            && p.source.is_none()
            && p.blur.is_none()
            && p.gradient.is_none()
            && t.opaque
    }

    /// The settings as the shaders read them, for a fill that [`Placement::lays_from_settings`].
    pub fn lay_consts(&self) -> Option<LayConsts> {
        let t = self.laid()?;
        let p = &self.paint;
        let fx: f32 = self.texture.fx.iter().enumerate().map(|(k, &on)| ((on as u32) << k) as f32).sum();
        Some(LayConsts {
            tex: [1.0 / t.tile.max(1e-6), t.rotation.cos(), t.rotation.sin(), t.break_up as u32 as f32],
            shift: [t.offset[0], t.offset[1], self.texture.maps[0] as u32 as f32, self.texture.maps[1] as u32 as f32],
            mat: [p.material[0], p.material[1], p.material[2], p.glow.unwrap_or(0.0)],
            channels: p.channels.map(|c| c as u32 as f32),
            opacity: [p.fill_opacity, p.alpha.unwrap_or(1.0), 0.0, 0.0],
            look: [t.projection.code() as f32, 0.0, self.texture.grain.code() as f32, 0.0],
            view: [self.view.size[0].max(1) as f32, self.view.size[1].max(1) as f32, 0.0, 0.0],
            fx: [p.glow.is_some() as u32 as f32, p.alpha.is_some() as u32 as f32, p.coat.is_some() as u32 as f32, p.coat.unwrap_or(0.0)],
            fx2: [p.sheen.unwrap_or(-1.0), p.subsurface.unwrap_or(-1.0), p.aniso.unwrap_or(-1.0), p.transmission.unwrap_or(-1.0)],
            tex2: [self.texture.trans as u32 as f32, fx, 0.0, 0.0],
            view_proj: self.view.view_proj.to_cols_array_2d(),
        })
        .map(|mut c| {
            c.tex2[3] = c.has_extras() as u32 as f32;
            c
        })
    }
}

impl Layer {
    pub fn paint(device: &wgpu::Device, name: impl Into<String>, size: u32) -> Self {
        Self::paint_from(name, PaintPixels::new(device, size))
    }

    /// A paint layer holding `pixels`.
    pub fn paint_from(name: impl Into<String>, pixels: PaintPixels) -> Self {
        Self {
            uid: fresh_uid(),
            from: None,
            name: name.into(),
            kind: LayerKind::Paint,
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
            swatch: None,
            px: LayerPixels::made(Rc::new(pixels)),
            mask: None,
            mask_invert: false,
            follows: None,
            smart: None,
            adjust: Adjust::default(),
            placed: None,
            in_folder: false,
            collapsed: false,
            blends_alone: false,
            alpha_lock: false,
            decal: None,
            path: None,
            over_text: false,
        }
    }

    /// An empty folder.
    pub fn folder(name: impl Into<String>) -> Self {
        Self { kind: LayerKind::Folder, ..Self::fill(name, Fill { colour: Color32::WHITE, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL }) }
    }

    pub fn is_folder(&self) -> bool {
        self.kind == LayerKind::Folder
    }

    /// The layer's pixels, made first if it's a fill laid from its settings. Every site that
    /// reads or paints pixels takes them from here.
    pub fn pixels(&self) -> Option<&Rc<PaintPixels>> {
        let slot = self.px.slot.as_ref()?;
        if let Some(p) = slot.made.get() {
            return Some(p);
        }
        let lazy = slot.lazy.as_ref()?;
        Some(slot.made.get_or_init(|| Rc::new(lazy.lay(self.placed.as_ref()))))
    }

    /// Tell a fill laid from the model's points which model it lies on (the set's own).
    pub fn bind_surface(&self, surface: &Rc<SurfaceSlot>) {
        if let Some(lazy) = self.px.slot.as_ref().and_then(|s| s.lazy.as_ref())
            && !Rc::ptr_eq(&lazy.surface.borrow(), surface)
        {
            *lazy.surface.borrow_mut() = surface.clone();
        }
    }

    /// The pixels only if they're already there: not for a fill nothing has needed the pixels of
    /// yet, which has none. For sites that count or look at what exists (memory, a table of live
    /// materials) and would only be made to wait by making them.
    pub fn raster(&self) -> Option<&Rc<PaintPixels>> {
        self.px.made_pixels()
    }

    /// Whether it's a paint layer: it has pixels, or is a fill that will once they're needed.
    pub fn is_paint(&self) -> bool {
        self.px.slot.is_some()
    }

    /// Whether it's a fill that has no pixels yet, whether or not its settings can be laid
    /// without them.
    pub fn awaits_pixels(&self) -> bool {
        self.px.slot.as_ref().is_some_and(|s| s.made.get().is_none() && s.lazy.is_some())
    }

    /// The placement a lazy fill is laid from, while it is one.
    pub fn lazy_placement(&self) -> Option<&Placement> {
        let slot = self.px.slot.as_ref()?;
        let lazy = slot.lazy.as_ref().filter(|_| slot.made.get().is_none())?;
        self.placed.as_ref().or(lazy.within.as_ref().map(|w| &w.0)).filter(|p| p.lays_from_settings())
    }

    /// The selection a lazy fill was laid inside, while it is one.
    pub fn lazy_mask(&self) -> Option<&Rc<Mask>> {
        let slot = self.px.slot.as_ref()?;
        let lazy = slot.lazy.as_ref().filter(|_| slot.made.get().is_none())?;
        lazy.within.as_ref().map(|w| &w.1)
    }

    /// A fill laid from its settings with the settings still to come (a project being opened
    /// draws its texture, then gives the layer its `placed`).
    pub fn paint_lazy(name: impl Into<String>, lazy: LazyFill) -> Self {
        let blank = Self::fill(name, Fill { colour: Color32::WHITE, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL });
        Self { kind: LayerKind::Paint, px: LayerPixels::lazy(lazy), ..blank }
    }

    /// A fill laid from its settings, for a set of another size: laid again there, not resampled.
    pub fn lazy_resized(&self, size: u32) -> Option<LayerPixels> {
        let slot = self.px.slot.as_ref()?;
        // Inside a selection of the old size, it would have to be laid again with the selection resampled: it gets pixels.
        slot.lazy.as_ref().filter(|l| slot.made.get().is_none() && l.within.is_none()).map(|l| LayerPixels::lazy(l.resized(size)))
    }

    /// The fill's settings (`placed`) have changed and nothing has needed its pixels: it is a
    /// different fill now, so the undo history's copies of the layer keep the old one.
    pub fn laid_again(&mut self) {
        if let Some(lazy) = self.px.slot.as_ref().filter(|s| s.made.get().is_none()).and_then(|s| s.lazy.clone()) {
            self.px = LayerPixels::lazy(lazy);
        }
    }

    /// Give it these pixels (or none), in place of whatever it had.
    pub fn set_pixels(&mut self, pixels: Option<Rc<PaintPixels>>) {
        self.px = pixels.map(LayerPixels::made).unwrap_or_default();
    }

    /// A paint layer that is a fill laid from `placed`'s settings, with no pixels until
    /// something needs them.
    pub fn fill_lazy(name: impl Into<String>, lazy: LazyFill, placed: Placement) -> Self {
        let blank = Self::fill(name, Fill { colour: Color32::WHITE, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL });
        Self { kind: LayerKind::Paint, px: LayerPixels::lazy(lazy), placed: Some(placed), ..blank }
    }

    /// A filter layer, named after what it does.
    pub fn filter(filter: Filter) -> Self {
        Self { kind: LayerKind::Filter(filter), ..Self::fill(filter.kind.name(), Fill { colour: Color32::WHITE, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL }) }
    }

    pub fn filter_settings(&self) -> Option<&Filter> {
        match &self.kind {
            LayerKind::Filter(f) => Some(f),
            _ => None,
        }
    }

    pub fn fill(name: impl Into<String>, fill: Fill) -> Self {
        Self {
            uid: fresh_uid(),
            from: None,
            name: name.into(),
            kind: LayerKind::Fill(fill),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
            swatch: None,
            px: LayerPixels::default(),
            mask: None,
            mask_invert: false,
            follows: None,
            smart: None,
            adjust: Adjust::default(),
            placed: None,
            in_folder: false,
            collapsed: false,
            blends_alone: false,
            alpha_lock: false,
            decal: None,
            path: None,
            over_text: false,
        }
    }

    /// The same settings and the same textures (not a copy of them).
    pub fn same(&self, o: &Layer) -> bool {
        fn same_rc<T>(a: &Option<Rc<T>>, b: &Option<Rc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        let same_pixels = self.px.same(&o.px);
        self.name == o.name
            && self.kind == o.kind
            && self.blend == o.blend
            && self.opacity == o.opacity
            && self.visible == o.visible
            && self.mask_invert == o.mask_invert
            && self.follows == o.follows
            && self.smart.as_ref().map(|s| s.recipe) == o.smart.as_ref().map(|s| s.recipe)
            && self.adjust == o.adjust
            && self.in_folder == o.in_folder
            && self.blends_alone == o.blends_alone
            && self.alpha_lock == o.alpha_lock
            && self.decal == o.decal
            && self.path == o.path
            && self.over_text == o.over_text
            && same_pixels
            && same_rc(&self.mask, &o.mask)
    }

    /// "Paint · Multiply", shown under the layer name.
    pub fn kind_label(&self) -> String {
        let kind = match self.kind {
            LayerKind::Paint if self.decal.as_ref().is_some_and(|d| d.is_text()) => "Text",
            LayerKind::Paint if self.decal.is_some() => "Decal",
            LayerKind::Paint if self.path.is_some() => "Path",
            LayerKind::Paint => "Paint",
            LayerKind::Fill(_) => "Fill",
            LayerKind::Folder => return "Folder".into(),
            LayerKind::Filter(f) => return format!("Filter · {}", f.kind.name()),
        };
        format!("{kind} · {}", self.blend.name())
    }

    pub fn thumb_colour(&self) -> Option<Color32> {
        match &self.kind {
            LayerKind::Fill(f) if f.channels.colour => Some(f.colour),
            LayerKind::Fill(_) => Some(Color32::from_gray(0x80)),
            LayerKind::Paint => self.swatch,
            LayerKind::Folder | LayerKind::Filter(_) => None,
        }
    }

    /// Forget how a texture filled the layer, now it's painted on. A material it laid stays
    /// live in the view wherever it still shows, as if a stroke had laid it.
    pub fn unplace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if let (Some(st), Some(px)) = (crate::live::stroked_of(self), self.pixels()) {
            let ids = px.ensure_live(device);
            let id = ids.id_of(st);
            write_full(queue, &ids.texture, &vec![id as u8; (px.size() * px.size()) as usize], 1);
        }
        self.placed = None;
    }

    /// A copy with its own textures (pixels copied on the GPU).
    pub fn duplicate(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mut copy = self.clone();
        copy.uid = fresh_uid();
        copy.from = Some(self.uid);
        copy.name = format!("{} copy", self.name);
        // A fill laid from its settings is copied as settings: the copy has no pixels either.
        if let Some(src) = self.raster() {
            let dst = src.like(device, src.size());
            let mut enc = device.create_command_encoder(&Default::default());
            for ((s, _), (d, _)) in src.textures().into_iter().zip(dst.textures()) {
                enc.copy_texture_to_texture(s.as_image_copy(), d.as_image_copy(), s.size());
            }
            if let Some(from) = src.live() {
                let to = dst.ensure_live(device);
                enc.copy_texture_to_texture(from.texture.as_image_copy(), to.texture.as_image_copy(), from.texture.size());
                *to.table.borrow_mut() = from.table.borrow().clone();
            }
            queue.submit([enc.finish()]);
            copy.set_pixels(Some(Rc::new(dst)));
        } else {
            // Its own fill to lay, not the original's pixels when they're made.
            copy.laid_again();
        }
        copy
    }
}

/// The folder heading `i` belongs to, if it's in one.
pub fn folder_of(layers: &[Layer], i: usize) -> Option<usize> {
    if !layers.get(i)?.in_folder || layers[i].is_folder() {
        return None;
    }
    let mut j = i + 1;
    while j < layers.len() && layers[j].in_folder && !layers[j].is_folder() {
        j += 1;
    }
    layers.get(j).filter(|l| l.is_folder()).map(|_| j)
}

/// The layers of the folder heading at `h`: the run marked `in_folder` directly below it.
pub fn folder_members(layers: &[Layer], h: usize) -> std::ops::Range<usize> {
    let mut lo = h;
    while lo > 0 && layers[lo - 1].in_folder && !layers[lo - 1].is_folder() {
        lo -= 1;
    }
    lo..h
}

/// The stack in units, bottom first: a folder with its layers, or one loose layer.
pub fn stack_units(layers: &[Layer]) -> Vec<std::ops::Range<usize>> {
    let mut units = Vec::new();
    let mut i = 0;
    while i < layers.len() {
        // A run of folder members ends at its heading.
        let mut j = i;
        while j < layers.len() && layers[j].in_folder && !layers[j].is_folder() {
            j += 1;
        }
        if j < layers.len() && layers[j].is_folder() {
            units.push(i..j + 1);
            i = j + 1;
        } else {
            // Members with no heading above them count as loose.
            units.push(i..i + 1);
            i += 1;
        }
    }
    units
}

/// Move the layer or folder at `i` one place up (towards the top) or down, and say where it
/// ended up. A layer at a folder's edge goes in or out of it rather than past it; a folder
/// moves with its layers, past the whole of the next folder or layer.
pub fn move_in_stack(layers: &mut [Layer], i: usize, up: bool) -> Option<usize> {
    let n = layers.len();
    if i >= n {
        return None;
    }
    if layers[i].is_folder() {
        let units = stack_units(layers);
        let k = units.iter().position(|u| u.contains(&i))?;
        let block = units[k].clone();
        return if up {
            let above = units.get(k + 1)?.clone();
            layers[block.start..above.end].rotate_left(block.len());
            Some(block.start + above.len() + block.len() - 1)
        } else {
            let below = units.get(k.checked_sub(1)?)?.clone();
            layers[below.start..block.end].rotate_right(block.len());
            Some(below.start + block.len() - 1)
        };
    }
    let member = |l: &Layer| l.in_folder && !l.is_folder();
    if up {
        let above = layers.get(i + 1)?;
        if layers[i].in_folder {
            if above.is_folder() {
                // Out of the top of its folder.
                layers.swap(i, i + 1);
                layers[i + 1].in_folder = false;
                return Some(i + 1);
            }
        } else if member(above) || above.is_folder() {
            // Into the folder above, at its bottom.
            layers[i].in_folder = true;
            return Some(i);
        }
        layers.swap(i, i + 1);
        Some(i + 1)
    } else if layers[i].in_folder {
        if i == 0 || !member(&layers[i - 1]) {
            // Out of the bottom of its folder.
            layers[i].in_folder = false;
            return Some(i);
        }
        layers.swap(i, i - 1);
        Some(i - 1)
    } else {
        let below_is_folder = layers.get(i.checked_sub(1)?)?.is_folder();
        layers.swap(i, i - 1);
        // Into the folder below, at its top.
        layers[i - 1].in_folder = below_is_folder;
        Some(i - 1)
    }
}

/// Drop the layer at `i` (a folder with its layers, if it's a folder) into the gap numbered
/// `gap`: 0 is under the bottom layer, `len` above the top, and 3 is between layers 2 and 3.
/// A layer dropped between two of a folder's layers, or just under its heading, joins it; one
/// dropped anywhere else is outside every folder. A folder can't go inside another. Gives the
/// moved layer's new place (the heading, for a folder), or `None` where it can't go.
pub fn move_to_gap(layers: &mut Vec<Layer>, i: usize, gap: usize) -> Option<usize> {
    let n = layers.len();
    if i >= n || gap > n {
        return None;
    }
    let is_folder = layers[i].is_folder();
    let block = if is_folder { folder_members(layers, i).start..i + 1 } else { i..i + 1 };
    if gap > block.start && gap < block.end {
        return None;
    }
    // Where the gap is, as if the block were still there and had not moved.
    let g = if gap == block.end { block.start } else { gap };
    let member = |l: &Layer| l.in_folder && !l.is_folder();
    let inside = g.checked_sub(1).and_then(|k| layers.get(k)).is_some_and(member);
    if is_folder && inside {
        return None;
    }
    let mut moved: Vec<Layer> = layers.drain(block.clone()).collect();
    let at = if g > block.start { g - moved.len() } else { g };
    if !is_folder {
        moved[0].in_folder = inside;
    }
    let last = at + moved.len() - 1;
    layers.splice(at..at, moved);
    Some(last)
}

pub fn same_stack(a: &[Layer], b: &[Layer]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y))
}

// ---------------------------------------------------------------- texture set

/// How a material's see-through parts bend light and how far it travels inside them: one
/// answer for the whole material, as glTF's IOR and volume have it. How much light gets through
/// is painted; the colour it picks up is the colour painted.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Glass {
    /// Index of refraction: 1 bends nothing, water 1.33, glass 1.5, diamond 2.4.
    pub ior: f32,
    /// How thick it is, as a fraction of the model's size: 0 for a thin pane or a bubble's
    /// skin, which bends nothing, up to a solid block.
    pub depth: f32,
}

impl Default for Glass {
    fn default() -> Self {
        Self { ior: 1.5, depth: 0.05 }
    }
}

impl Glass {
    pub const IOR_RANGE: std::ops::RangeInclusive<f32> = 1.0..=2.5;
    pub const DEPTH_RANGE: std::ops::RangeInclusive<f32> = 0.0..=0.5;
}

/// The normal and occlusion maps a model came with, at its set's size: on the CPU, to save and
/// resample, and on the GPU for the compositor.
pub struct Imported {
    pub size: u32,
    /// One byte a texel.
    pub ao: Option<Arc<Vec<u8>>>,
    /// RGBA8, tangent space.
    pub normal: Option<Arc<Vec<u8>>>,
    ao_view: Option<wgpu::TextureView>,
    normal_view: Option<wgpu::TextureView>,
}

/// [`Imported`]'s bytes, which can go to another thread.
pub struct ImportedBytes {
    pub size: u32,
    pub ao: Option<Arc<Vec<u8>>>,
    pub normal: Option<Arc<Vec<u8>>>,
}

impl Imported {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, ao: Option<Vec<u8>>, normal: Option<Vec<u8>>) -> Self {
        use wgpu::util::DeviceExt;
        let upload = |label, format, data: &[u8]| {
            device
                .create_texture_with_data(
                    queue,
                    &wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    data,
                )
                .create_view(&Default::default())
        };
        Self {
            size,
            ao_view: ao.as_ref().map(|d| upload("imported occlusion", MASK_FORMAT, d)),
            normal_view: normal.as_ref().map(|d| upload("imported normal map", COLOR_FORMAT, d)),
            ao: ao.map(Arc::new),
            normal: normal.map(Arc::new),
        }
    }

    /// The maps' bytes alone, to save from another thread.
    pub fn snapshot(&self) -> ImportedBytes {
        ImportedBytes { size: self.size, ao: self.ao.clone(), normal: self.normal.clone() }
    }

    /// The same maps at `n` texels a side.
    pub fn resampled(&self, device: &wgpu::Device, queue: &wgpu::Queue, n: u32) -> Self {
        let size = self.size;
        let grow = |data: &[u8], channels: usize| {
            let rgba: Vec<u8> = match channels {
                1 => data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
                _ => data.to_vec(),
            };
            let src = image::RgbaImage::from_raw(size, size, rgba).expect("map size matches its pixels");
            image::imageops::resize(&src, n, n, image::imageops::FilterType::Triangle).into_raw()
        };
        let ao = self.ao.as_ref().map(|d| grow(d, 1).chunks_exact(4).map(|p| p[0]).collect());
        let normal = self.normal.as_ref().map(|d| grow(d, 4));
        Self::new(device, queue, n, ao, normal)
    }
}

pub struct TextureSet {
    pub name: String,
    /// One of the UDIM tiles of a material that share a layer stack (see [`crate::tiles`]):
    /// a layer made, changed or painted on in one is the same layer in all of them.
    pub joined: bool,
    /// How the material's see-through parts bend and hold light.
    pub glass: Glass,
    /// Whether any layer shown has transmission painted: set when the set is composited.
    pub transmissive: bool,
    /// Texels along each side of every map, layer and mask in the set.
    pub size: u32,
    /// Bottom layer first.
    pub layers: Vec<Layer>,
    pub selected: usize,
    /// Pixels changed under an unchanged stack (an undo of a stroke, say). Set with
    /// [`TextureSet::touch`] or [`TextureSet::paint_touch`].
    dirty: bool,
    /// While `dirty`: the lowest layer whose pixels or mask may have changed in place since the last
    /// composite (0 after a plain [`TextureSet::touch`]), so the stack under it is known to be as it
    /// was. `usize::MAX` when nothing may have.
    touched_from: usize,
    /// The one layer whose pixels (or mask) are all that changed since the last composite, while
    /// a stroke paints it: the compositor can then blend just that layer over what it kept.
    painted: Option<usize>,
    /// The stack as the undo history last saw it.
    pub committed: Vec<Layer>,
    /// What painting can reach; everywhere when `None`.
    pub selection: Option<crate::selection::Selection>,
    /// Occlusion, curvature, thickness and normals baked from the mesh, and whether the
    /// occlusion darkens the material.
    pub bakes: Option<std::rc::Rc<crate::bake::Bakes>>,
    pub baked_ao: bool,
    /// The normal and occlusion maps the model file came with, which stand in for bakes until
    /// there are some (and, for the normal, until a high-poly model gives a better one).
    pub imported: Option<Rc<Imported>>,
    composited: Option<Vec<Layer>>,
    outputs: Outputs,
    /// Changes whenever the maps are made again (see [`TextureSet::outputs_id`]).
    outputs_id: u64,
    /// For every texel, the nearest texel the mesh's UVs cover (packed x | y << 16), so the
    /// maps can be padded past island edges. `None` until [`Compositor::set_islands`] runs.
    padding: Option<wgpu::TextureView>,
    padding_texture: Option<wgpu::Texture>,
    /// The padding map read back, for padding selections the same way.
    padding_cpu: std::cell::OnceCell<Option<std::rc::Rc<Vec<u32>>>>,
    /// Which UV island covers each texel (0 where none does), made with the padding map.
    islands: Option<wgpu::TextureView>,
    /// The model, for the fills laid from it (see [`SurfaceSlot`]). Shared with those fills.
    pub surface: Rc<SurfaceSlot>,
    /// The live materials the view draws sharp (see [`crate::live`]); `None` while no layer
    /// shown has one.
    pub live: Option<crate::live::Live>,
}

struct Outputs {
    color: wgpu::Texture,
    mat: wgpu::Texture,
    normal: wgpu::Texture,
    /// Alpha in red (1 solid), clear coat in green.
    extra: wgpu::Texture,
    /// Sheen in red, subsurface in green.
    effects: wgpu::Texture,
    /// Anisotropy in red, its grain's direction as a doubled angle in green and blue.
    aniso: wgpu::Texture,
    color_srgb_view: wgpu::TextureView,
    mat_view: wgpu::TextureView,
    normal_view: wgpu::TextureView,
    extra_view: wgpu::TextureView,
    effects_view: wgpu::TextureView,
    aniso_view: wgpu::TextureView,
    /// Single-level views (base level storage views for resolve).
    color_level0: wgpu::TextureView,
    mat_level0: wgpu::TextureView,
    normal_level0: wgpu::TextureView,
    extra_level0: wgpu::TextureView,
    effects_level0: wgpu::TextureView,
    aniso_level0: wgpu::TextureView,
    /// Downsample passes: pipeline index, bind groups for every tile and for the dirty ones,
    /// destination level.
    mip_passes: Vec<(usize, [wgpu::BindGroup; 2], u32)>,
    /// Alpha, effects and anisotropy are maps of their own, not the 1x1 stand-ins.
    extras: bool,
}

/// Which tiles a composite works on, for one set size: every tile, or those a stroke marked (and
/// their neighbours, whose normals and mips they reach), listed on the GPU each frame. Each
/// list comes with the indirect dispatch sizes for blending and resolving (a tile's 256 texels
/// square) and for each mip level after.
struct TileLists {
    tiles_a_side: u32,
    all: wgpu::Buffer,
    all_args: wgpu::Buffer,
    dirty: wgpu::Buffer,
    dirty_args: wgpu::Buffer,
    /// What the dirty list's dispatch sizes are reset to before listing: none of each.
    dirty_reset: Vec<u32>,
    /// Tiles a side and levels, for the listing pass.
    info: wgpu::Buffer,
    /// Each mip level's tile size in texels (level 1 up), as uniforms.
    extents: Vec<wgpu::Buffer>,
    /// Wider rings of tiles round a stroke's (see `Compositor::update`), by how many tiles.
    grown: std::cell::RefCell<std::collections::HashMap<u32, Rc<GrownList>>>,
    levels: u32,
}

/// Tiles listed further round a stroke's than the dirty list, for the steps under a filter.
struct GrownList {
    list: wgpu::Buffer,
    args: wgpu::Buffer,
    /// As the dirty list's, with how many tiles round.
    info: wgpu::Buffer,
}

impl TileLists {
    fn new(device: &wgpu::Device, size: u32) -> Self {
        use wgpu::util::DeviceExt;
        let n = (size / TILE).max(1);
        let levels = 32 - size.leading_zeros();
        let args = |count: u32| -> Vec<u32> {
            (0..levels)
                .flat_map(|l| {
                    let ext = (TILE >> l).max(1);
                    [ext.div_ceil(8), ext.div_ceil(8), count]
                })
                .collect()
        };
        let all: Vec<u32> = (0..n * n).map(|i| (i % n) | ((i / n) << 16)).collect();
        let init = |label, contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage });
        let list_usage = wgpu::BufferUsages::STORAGE;
        let args_usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST;
        Self {
            tiles_a_side: n,
            all: init("all tiles", bytemuck::cast_slice(&all), list_usage),
            all_args: init("all tiles dispatch", bytemuck::cast_slice(&args(n * n)), args_usage),
            dirty: init("dirty tiles", bytemuck::cast_slice(&vec![0u32; (n * n) as usize]), list_usage),
            dirty_args: init("dirty tiles dispatch", bytemuck::cast_slice(&args(0)), args_usage),
            dirty_reset: args(0),
            info: init("tile list info", bytemuck::cast_slice(&[n, levels, 1, 0]), wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST),
            extents: (1..levels).map(|l| init("mip tile size", bytemuck::cast_slice(&[(TILE >> l).max(1), l, 0, 0]), wgpu::BufferUsages::UNIFORM)).collect(),
            grown: Default::default(),
            levels,
        }
    }

    fn grown(&self, device: &wgpu::Device, ring: u32) -> Rc<GrownList> {
        use wgpu::util::DeviceExt;
        let (n, levels) = (self.tiles_a_side, self.levels);
        let init = |label, contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage });
        self.grown
            .borrow_mut()
            .entry(ring)
            .or_insert_with(|| {
                Rc::new(GrownList {
                    list: init("grown tiles", bytemuck::cast_slice(&vec![0u32; (n * n) as usize]), wgpu::BufferUsages::STORAGE),
                    args: init("grown tiles dispatch", bytemuck::cast_slice(&self.dirty_reset), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST),
                    info: init("grown tile list info", bytemuck::cast_slice(&[n, levels, ring, 0]), wgpu::BufferUsages::UNIFORM),
                })
            })
            .clone()
    }
}

/// How many texels round a stroke's tiles the maps can change, and how many tiles round them
/// the maps are made again and each step works on, given how many texels each step's filter
/// reads round a texel and which step was painted. The maps change as far as the filters over
/// the stroke spread it. Each filter reads the step under it further out, so the steps under it
/// work that much further out.
fn step_rings(reach: &[u32], painted: Option<usize>) -> (u32, u32, Vec<u32>) {
    let tiles = |d: u32| d.div_ceil(TILE).max(1);
    // Texels whose maps can change: as far as the filters over the stroke spread it, and one
    // more for the normals.
    let near = reach[painted.map_or(0, |i| i + 1)..].iter().sum::<u32>() + 1;
    // The top step has to be right a texel further, for those normals to read.
    let mut d = vec![near + 1; reach.len()];
    for i in (0..reach.len().saturating_sub(1)).rev() {
        d[i] = d[i + 1] + reach[i + 1];
    }
    (near, tiles(near), d.into_iter().map(tiles).collect())
}

/// Lists the tiles a stroke marked, with their neighbours, and counts them into each dispatch.
const COMPACT_SHADER: &str = r#"
@group(0) @binding(0) var<storage, read> marks: array<u32>;
@group(0) @binding(1) var<storage, read_write> list: array<u32>;
@group(0) @binding(2) var<storage, read_write> args: array<atomic<u32>>;
@group(0) @binding(3) var<uniform> info: vec4<u32>;

@compute @workgroup_size(64)
fn compact(@builtin(global_invocation_id) g: vec3<u32>) {
    let n = info.x;
    if (g.x >= n * n) {
        return;
    }
    let x = i32(g.x % n);
    let y = i32(g.x / n);
    // How many tiles round a marked one: one, or more under a filter that reads round it.
    let r = max(i32(info.z), 1);
    var hit = false;
    for (var dy = -r; dy <= r; dy++) {
        for (var dx = -r; dx <= r; dx++) {
            let xx = x + dx;
            let yy = y + dy;
            if (xx >= 0 && yy >= 0 && xx < i32(n) && yy < i32(n) && marks[u32(yy) * n + u32(xx)] != 0u) {
                hit = true;
            }
        }
    }
    if (!hit) {
        return;
    }
    let k = atomicAdd(&args[2], 1u);
    list[k] = u32(x) | (u32(y) << 16u);
    for (var l = 1u; l < info.y; l++) {
        atomicAdd(&args[l * 3u + 2u], 1u);
    }
}
"#;

/// A set's maps, to read back away from the set (on a worker).
pub struct SetTextures {
    pub size: u32,
    /// Colour, material, normal.
    pub outputs: [wgpu::Texture; 3],
    extras: [wgpu::Texture; 3],
    has_extras: bool,
    /// How the material bends light, for exports.
    pub glass: Glass,
}

impl SetTextures {
    /// These maps at `size` in place of the set's (a bake for export, one level each), with
    /// `extras` when the set has any.
    pub fn baked(&self, size: u32, outputs: [wgpu::Texture; 3], extras: Option<[wgpu::Texture; 3]>) -> SetTextures {
        let has_extras = extras.is_some();
        SetTextures { size, outputs, extras: extras.unwrap_or_else(|| self.extras.clone()), has_extras, glass: self.glass }
    }

    pub fn has_extras(&self) -> bool {
        self.has_extras
    }

    /// As [`TextureSet::read_extras`].
    pub fn read_extras(&self, device: &wgpu::Device, queue: &wgpu::Queue, level: u32) -> [Vec<u8>; 3] {
        self.extras.clone().map(|t| {
            if self.has_extras {
                read_level(device, queue, &t, level, 4).1
            } else {
                let n = (self.size >> level).max(1) as usize;
                read_level(device, queue, &t, 0, 4).1.repeat(n * n)
            }
        })
    }
}

/// Names each set of maps made, so what binds them knows when they've been made again.
fn next_outputs_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl TextureSet {
    /// GPU memory the composited maps take, with their mips.
    pub fn map_bytes(&self) -> u64 {
        let o = &self.outputs;
        let extras = if o.extras { [&o.extra, &o.effects, &o.aniso].into_iter().map(crate::stats::texture_bytes).sum() } else { 0 };
        // The map of the model's triangles, while a fill laid from the model's points needs it.
        [&o.color, &o.mat, &o.normal].into_iter().map(crate::stats::texture_bytes).sum::<u64>() + extras + self.surface.bytes()
    }

    /// Changes whenever the set's maps are made again (when alpha, effects or anisotropy are
    /// first painted, or the last layer with them goes), so bind groups know to follow.
    pub fn outputs_id(&self) -> u64 {
        self.outputs_id
    }

    /// The alpha, effects and anisotropy maps' texels at mip `level`, RGBA8: read back, or
    /// filled with "solid, none, none" when nothing paints them.
    /// Handles to the set's maps, to read back on a worker.
    /// Whether a live material shows anywhere: then the set exports sharper at more texels
    /// than it has (see [`crate::renderer::ViewportRenderer::bake_live`]).
    pub fn is_live(&self) -> bool {
        self.live.as_ref().is_some_and(|l| !l.sources.is_empty())
    }

    pub fn maps(&self) -> SetTextures {
        let o = &self.outputs;
        SetTextures { size: self.size, outputs: [&o.color, &o.mat, &o.normal].map(Clone::clone), extras: [&o.extra, &o.effects, &o.aniso].map(Clone::clone), has_extras: o.extras, glass: self.glass }
    }

    pub fn selected_layer(&self) -> Option<&Layer> {
        self.layers.get(self.selected)
    }

    /// sRGB view of the colour map, all mips. Sampling gives linear colour.
    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.outputs.color_srgb_view
    }

    pub fn mat_view(&self) -> &wgpu::TextureView {
        &self.outputs.mat_view
    }

    pub fn normal_view(&self) -> &wgpu::TextureView {
        &self.outputs.normal_view
    }

    /// Alpha (how solid), all mips.
    pub fn extra_view(&self) -> &wgpu::TextureView {
        &self.outputs.extra_view
    }

    /// Sheen (red) and subsurface (green), all mips.
    pub fn effects_view(&self) -> &wgpu::TextureView {
        &self.outputs.effects_view
    }

    /// Anisotropy (red) and its grain's direction as a doubled angle (green, blue), all mips.
    pub fn aniso_view(&self) -> &wgpu::TextureView {
        &self.outputs.aniso_view
    }

    /// Colour (sRGB bytes), material (rough, metal, height, AO as half floats) and normal.
    /// For every texel, the nearest one the UVs cover (packed x | y << 16, or `u32::MAX` with
    /// none near), read back once and kept.
    pub fn padding_map(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<std::rc::Rc<Vec<u32>>> {
        self.padding_cpu
            .get_or_init(|| {
                let tex = self.padding_texture.as_ref()?;
                let (_, bytes) = read_level(device, queue, tex, 0, 4);
                Some(std::rc::Rc::new(bytemuck::cast_slice(&bytes).to_vec()))
            })
            .clone()
    }

    /// For every texel, the nearest texel the UVs cover (R32Uint, packed x | y << 16), once
    /// [`Compositor::set_islands`] has run.
    pub fn padding_texture(&self) -> Option<&wgpu::Texture> {
        self.padding_texture.as_ref()
    }

    /// The alpha and coat, sheen and subsurface, and anisotropy maps, when some layer has any of them.
    #[cfg(test)]
    pub fn extra_textures(&self) -> Option<[&wgpu::Texture; 3]> {
        self.outputs.extras.then_some([&self.outputs.extra, &self.outputs.effects, &self.outputs.aniso])
    }

    pub fn output_textures(&self) -> [&wgpu::Texture; 3] {
        [&self.outputs.color, &self.outputs.mat, &self.outputs.normal]
    }

    /// Something changed that the maps must be composited again for.
    pub fn touch(&mut self) {
        self.dirty = true;
        self.touched_from = 0;
        self.painted = None;
    }

    /// Something changed in layer `layer` or above it, and nothing under it did (a fill's settings
    /// laid again, a layer put on top): the compositor keeps what it made of the stack under it, if
    /// it can, and blends from there.
    pub fn touch_from(&mut self, layer: usize) {
        self.dirty = true;
        self.touched_from = self.touched_from.min(layer);
        self.painted = None;
    }

    /// Layer `layer`'s pixels or mask changed, and only that (a brush stroke).
    pub fn paint_touch(&mut self, layer: usize) {
        self.touched_from = self.touched_from.min(layer);
        if !self.dirty {
            self.painted = Some(layer);
        } else if self.painted != Some(layer) {
            self.painted = None;
        }
        self.dirty = true;
    }

    fn needs_composite(&self) -> bool {
        self.dirty || !self.composited.as_ref().is_some_and(|c| same_stack(c, &self.layers))
    }
}

// ---------------------------------------------------------------- compositor

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LayerParams {
    fill_color: [f32; 4],
    fill_mat: [f32; 4],
    channels: [f32; 4],
    mode: u32,
    kind: u32,
    opacity: f32,
    mask_invert: u32,
    /// Hue (turns), saturation, brightness, contrast.
    adjust: [f32; 4],
    /// Shadows, highlights, midtones (gamma), unused.
    levels: [f32; 4],
    /// The folder's mask is inverted.
    folder_mask_invert: u32,
    /// Building a folder that blends as one.
    group: u32,
    /// 1: the layer has alpha, effects and anisotropy textures; 2: the stack keeps them.
    extras: u32,
    /// A warp over it that moves paint, not masks: 0 none, 1 by noise, 2 along the height.
    warp: u32,
    /// Its amount (texels), noise blobs across, opacity, unused.
    warp_push: [f32; 4],
    /// Which channels it moves.
    warp_channels: [f32; 4],
    warp_seed: u32,
    warp_mask_invert: u32,
    warp_folder_mask_invert: u32,
    _pad3: u32,
    /// A mask following what's painted under it: 0 none, else 1 + read * 4 + shape; then 16
    /// added if the layer has a mask of its own, 32 if it shows only within that.
    follows: u32,
    _pad4: [u32; 3],
    /// Width (texels), amount, softness, unused.
    follow: [f32; 4],
    /// A fill laid from its settings (kind 3): see [`LayConsts`].
    lay: LayConsts,
}

/// A filter step's settings (see `shaders/filter.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct FilterParams {
    channels: [f32; 4],
    levels: [f32; 4],
    hsv: [f32; 4],
    kind: u32,
    group: u32,
    extras: u32,
    mask_invert: u32,
    folder_mask_invert: u32,
    opacity: f32,
    radius: f32,
    amount: f32,
    scale: f32,
    seed: u32,
    by_height: u32,
    _pad: u32,
}

const PARAM_STRIDE: u64 = 512;

/// Shared GPU state for flattening layer stacks. One per app; works on any texture set.
/// Whose stack a size's accumulators hold: the set (by address), how many steps it took, and
/// the layer the top step blended. The one before the top step is in the other accumulator.
struct Kept {
    set: usize,
    steps: usize,
    layer: Option<usize>,
    /// Whether the stack kept alpha, effects and anisotropy.
    extras: bool,
    /// And transmission, which is only blended while some layer has it painted.
    trans: bool,
    /// Whether both accumulators hold their steps everywhere. Not after steps worked on
    /// different rings of tiles (see `update`), until a whole composite.
    whole: bool,
    /// What each step was and laid, and how many of them went onto the stack on its own (not into a
    /// folder being built): the stack up to a step that is the same again needs no blending again.
    sigs: Vec<StepSig>,
    main: usize,
    /// The step the stack kept in the compositor's `snaps` ends before, and how many steps before
    /// it went onto the stack on their own.
    snap: Option<(usize, usize)>,
}

/// What a step of a composite was: its settings as the shader had them, and the layer and folder
/// it took them from (where they lay in the set).
#[derive(PartialEq)]
struct StepSig {
    params: Vec<u8>,
    layer: Option<usize>,
    folder: Option<usize>,
}

type View = wgpu::TextureView;

/// One step of a composite: a layer blended on, or a filter (blurred along rows first, if it
/// blurs, over the tiles of the step under it) laid over what's there.
enum Pass<'a> {
    /// A layer's pixels or fill blended on, or (true) a fill laid from its settings.
    Blend(wgpu::BindGroup, bool),
    Filter(Option<(wgpu::BindGroup, &'a wgpu::Buffer)>, wgpu::BindGroup),
}

pub struct Compositor {
    /// Writes a fill laid from its settings into pixels, and hands the same to its layers.
    lay: Rc<LayGpu>,
    blend: wgpu::ComputePipeline,
    blend_lazy: wgpu::ComputePipeline,
    /// Which live material shows at each texel (see [`crate::live`]).
    live_step: wgpu::ComputePipeline,
    live_params: wgpu::Buffer,
    live_capacity: u64,
    resolve: wgpu::ComputePipeline,
    /// sRGB colour, linear float, normal.
    mips: [wgpu::ComputePipeline; 4],
    /// Ping-pong targets for flattening, one pair for each set size in use: colour and material.
    accum: std::collections::HashMap<u32, [(View, View); 2]>,
    /// And alpha, effects and anisotropy, only while a stack at that size has a layer with them.
    accum_extras: std::collections::HashMap<u32, [(View, View, View, View); 2]>,
    /// Stand-ins written instead when no layer has them.
    no_extras_write: [View; 4],
    /// Alpha, effects and anisotropy maps for a set with none painted: 1x1, solid and none.
    neutral: [wgpu::Texture; 3],
    /// For each size, what the accumulators hold from the last composite (see `only_top`).
    kept: std::collections::HashMap<u32, Kept>,
    /// The stack under the selected layer, for each size, while it has fills laid from their
    /// settings in it and layers above it (see `Kept::snap`): colour and material, and the stack's
    /// alpha, effects, anisotropy and transmission when it keeps them. A third of the accumulators'
    /// memory: 16 bytes a texel, 32 with the rest (268 and 537 MB at 4K).
    snaps: std::collections::HashMap<u32, Vec<wgpu::Texture>>,
    /// Whether the last composite blended only the top layer.
    pub only_top: bool,
    /// Whether the last composite began from the stack it kept (see `update`): only the steps from
    /// the first one that changed were blended.
    pub resumed: bool,
    /// Whether it worked only on the tiles a stroke reached.
    pub only_tiles: bool,
    /// How many tiles round each one a stroke marked the last composite worked on.
    pub tile_ring: u32,
    /// While a stroke paints: the size of the set it paints and the tiles it marked since the
    /// last composite (see [`crate::brush::BrushEngine::frame_marks`]), so only those (and
    /// their neighbours) are composited again.
    pub painting: Option<(u32, wgpu::Buffer)>,
    /// Lists of tiles to work on, for each set size.
    tile_lists: std::cell::RefCell<std::collections::HashMap<u32, Rc<TileLists>>>,
    compact: wgpu::ComputePipeline,
    /// For folders that blend as one: colour, material and coverage, a pair per set size.
    group_accum: std::collections::HashMap<u32, [(View, View, View, View, View, View, View); 2]>,
    /// Filter layers: blur along rows, then blur down and lay on (or lay on alone).
    filter_across: wgpu::ComputePipeline,
    filter_apply: wgpu::ComputePipeline,
    /// The stack blurred along its rows, for a blur or sharpen filter: colour and material,
    /// for each size, only while such a filter shows.
    scratch: std::collections::HashMap<u32, [View; 2]>,
    /// And coverage, while one is in a folder that blends as one.
    scratch_cov: std::collections::HashMap<u32, View>,
    /// Stand-ins for the coverage a folder being built reads and writes.
    no_cov_read: wgpu::TextureView,
    no_cov_write: wgpu::TextureView,
    params: wgpu::Buffer,
    params_capacity: u64,
    resolve_params: wgpu::Buffer,
    /// Bound for the stroke's marks when there are none.
    no_marks: wgpu::Buffer,
    white: wgpu::TextureView,
    empty_color: wgpu::TextureView,
    /// Stands in for a paint layer's live materials while it has none.
    no_ids: wgpu::TextureView,
    empty_mat: wgpu::TextureView,
    no_padding: wgpu::TextureView,
    no_islands: wgpu::TextureView,
    no_ao: wgpu::TextureView,
    no_normal: wgpu::TextureView,
    no_height: wgpu::TextureView,
    islands: wgpu::RenderPipeline,
    jump: wgpu::ComputePipeline,
    /// Paint transfer to new UVs: 8-bit targets, float, then masks.
    transfer: [wgpu::RenderPipeline; 3],
    /// The same, texel by texel through a lookup, for a new version of the model.
    transfer_lookup: [wgpu::RenderPipeline; 3],
}

impl Compositor {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("composite"),
            source: wgpu::ShaderSource::Wgsl(concat!(include_str!("shaders/warp.wgsl"), include_str!("shaders/lay.wgsl"), include_str!("shaders/composite.wgsl")).into()),
        });
        let pipeline = |module: &wgpu::ShaderModule, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let blend = pipeline(&module, "blend_layer");
        // The same for steps that lay a fill from its settings, with what only a layer's pixels need compiled out.
        let blend_lazy = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("blend_layer, laid fills"),
            layout: None,
            module: &module,
            entry_point: Some("blend_layer"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &[("LAZY_ONLY", 1.0)], ..Default::default() },
            cache: None,
        });
        let filter_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("filter"),
            source: wgpu::ShaderSource::Wgsl(concat!(include_str!("shaders/warp.wgsl"), include_str!("shaders/filter.wgsl")).into()),
        });
        let filter_across = pipeline(&filter_module, "blur_across");
        let filter_apply = pipeline(&filter_module, "apply");
        let resolve = pipeline(&module, "resolve");
        let mips = [("rgba8unorm", "srgb"), ("rgba16float", "linear"), ("rgba8unorm", "normal"), ("rgba8unorm", "linear")].map(|(fmt, mode)| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("mips"),
                source: wgpu::ShaderSource::Wgsl(mip_shader(fmt, mode).into()),
            });
            pipeline(&module, "main")
        });


        let tiny = |label, format, bytes: &[u8]| {
            let t = layer_texture(device, label, format, 1);
            write_full(queue, &t, bytes, bytes.len() as u32);
            t.create_view(&Default::default())
        };
        let white = tiny("white mask", MASK_FORMAT, &[255]);
        let empty_color = tiny("empty colour", COLOR_FORMAT, &[0; 4]);
        let empty_mat = tiny("empty mat", MAT_FORMAT, &[0; 8]);
        let no_padding = tiny("no padding", wgpu::TextureFormat::R32Uint, &NO_SEED.to_le_bytes());
        let no_islands = tiny("no islands", ISLAND_FORMAT, &[0, 0]);
        let no_ao = tiny("no baked occlusion", MASK_FORMAT, &[255]);
        let no_normal = tiny("no baked normal", wgpu::TextureFormat::Rgba8Unorm, &[128, 128, 255, 255]);
        let no_height = tiny("no baked height", MASK_FORMAT, &[128]);
        let no_extras_write = ["no alpha", "no effects", "no anisotropy", "no transmission"].map(|l| layer_texture(device, l, ACCUM_EXTRAS_FORMAT, 1).create_view(&Default::default()));
        let neutral = [("set alpha", [255, 0, 0, 255]), ("set effects", [0, 0, 0, 255]), ("set anisotropy", [0, 128, 128, 255])].map(|(l, texel)| {
            let t = layer_texture(device, l, EXTRA_FORMAT, 1);
            write_full(queue, &t, &texel, 4);
            t
        });

        let padding = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("padding"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/padding.wgsl").into()),
        });
        let islands = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("uv islands"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &padding,
                entry_point: Some("vs_islands"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<mesh::Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: std::mem::offset_of!(mesh::Vertex, uv) as u64,
                            shader_location: 0,
                        }],
                    }),
                    // Each vertex's island number (see [`mesh::Mesh::uv_island_of_vertices`]).
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 4,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 0, shader_location: 1 }],
                    }),
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &padding,
                entry_point: Some("fs_islands"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL }),
                    Some(wgpu::ColorTargetState { format: ISLAND_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL }),
                ],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let jump = pipeline(&padding, "jump");

        let transfer_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("transfer"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/transfer.wgsl").into()),
        });
        let transfer = [COLOR_FORMAT, MAT_FORMAT, MASK_FORMAT].map(|format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("paint transfer"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &transfer_module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 16,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &transfer_module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });

        let transfer_lookup = [COLOR_FORMAT, MAT_FORMAT, MASK_FORMAT].map(|format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("paint transfer by lookup"),
                layout: None,
                vertex: wgpu::VertexState { module: &transfer_module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &transfer_module,
                    entry_point: Some("fs_lookup"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });

        let resolve_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("resolve params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let params_capacity = 16;
        // The brush's own way of looking a texture up, so a fill laid from its settings looks the same.
        let lay_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fill texture"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        Self {
            lay: Rc::new(LayGpu::new(device, queue, lay_sampler)),
            params: Self::params_buffer(device, params_capacity),
            params_capacity,
            blend,
            blend_lazy,
            resolve,
            mips,
            live_step: {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("live materials"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/live.wgsl").into()) });
                pipeline(&module, "live_step")
            },
            live_params: Self::params_buffer(device, 16),
            live_capacity: 16,
            accum: Default::default(),
            accum_extras: Default::default(),
            no_extras_write,
            neutral,
            kept: Default::default(),
            snaps: Default::default(),
            only_top: false,
            resumed: false,
            only_tiles: false,
            tile_ring: 1,
            painting: None,
            tile_lists: Default::default(),
            compact: {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("tile list"), source: wgpu::ShaderSource::Wgsl(COMPACT_SHADER.into()) });
                pipeline(&module, "compact")
            },
            group_accum: Default::default(),
            filter_across,
            filter_apply,
            scratch: Default::default(),
            scratch_cov: Default::default(),
            no_cov_read: layer_texture(device, "no folder coverage", ACCUM_FORMAT, 1).create_view(&Default::default()),
            no_cov_write: layer_texture(device, "no folder coverage out", ACCUM_FORMAT, 1).create_view(&Default::default()),
            resolve_params,
            no_marks: device.create_buffer(&wgpu::BufferDescriptor { label: Some("no marks"), size: 4, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false }),
            white,
            empty_color,
            no_ids: crate::live::LayerIds::new(device, 1).view,
            empty_mat,
            no_padding,
            no_islands,
            no_ao,
            no_normal,
            no_height,
            islands,
            jump,
            transfer,
            transfer_lookup,
        }
    }

    /// What a fill laid from its settings needs to make its pixels once something does, for a
    /// set `size` texels across.
    pub fn lazy_fill(&self, size: u32, surface: &Rc<SurfaceSlot>) -> LazyFill {
        LazyFill { gpu: self.lay.clone(), size, surface: std::cell::RefCell::new(surface.clone()), within: None }
    }

    fn params_buffer(device: &wgpu::Device, layers: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layer params"),
            size: layers * PARAM_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// A texture set seeded from what the model file said: a fill layer with the material's
    /// colour, roughness and metalness, and the file's maps as a paint layer above it (base
    /// colour, roughness, metalness, height, glow and opacity), with its normal and occlusion
    /// maps laid under the paint ([`Imported`]).
    pub fn new_set(&self, device: &wgpu::Device, queue: &wgpu::Queue, material: &mesh::Material, size: u32) -> TextureSet {
        let c = material.base_color;
        let base = Fill {
            colour: Color32::from_rgb(linear_to_srgb8(c[0]), linear_to_srgb8(c[1]), linear_to_srgb8(c[2])),
            rough: material.roughness.clamp(0.0, 1.0),
            metal: material.metallic.clamp(0.0, 1.0),
            height: 0.5,
            channels: Channels::ALL,
        };
        let mut layers = vec![Layer::fill("Base material", base)];
        let mut imported = None;
        if let Some(seed) = crate::import_maps::seed(material, size) {
            let mut layer = Layer::paint(device, if seed.has_colour { "Imported texture" } else { "Imported maps" }, size);
            let pixels = layer.pixels().expect("paint layer has pixels");
            write_full(queue, &pixels.color, &seed.color, 4);
            write_full(queue, &pixels.mat, &seed.mat, 8);
            write_full(queue, &pixels.cov, &seed.cov, 4);
            if let Some(opacity) = &seed.opacity {
                write_full(queue, &pixels.ensure_extras(device).extra, opacity, 4);
            }
            layer.swatch = seed.swatch.map(|[r, g, b]| Color32::from_rgb(r, g, b));
            layers.push(layer);
            if seed.ao.is_some() || seed.normal.is_some() {
                imported = Some(Rc::new(Imported::new(device, queue, size, seed.ao, seed.normal)));
            }
        }
        let selected = layers.len() - 1;
        let mut set = self.set_with(device, material.name.clone(), layers, selected, size);
        set.imported = imported;
        set
    }

    /// A texture set with these layers (bottom first), as a project file reopens it.
    pub fn set_with(&self, device: &wgpu::Device, name: String, layers: Vec<Layer>, selected: usize, size: u32) -> TextureSet {
        let selected = selected.min(layers.len().saturating_sub(1));
        TextureSet {
            name,
            joined: false,
            glass: Glass::default(),
            transmissive: false,
            size,
            committed: layers.clone(),
            layers,
            selected,
            dirty: true,
            touched_from: 0,
            painted: None,
            selection: None,
            bakes: None,
            baked_ao: true,
            imported: None,
            composited: None,
            outputs: self.outputs(device, size, false),
            outputs_id: next_outputs_id(),
            padding: None,
            padding_texture: None,
            padding_cpu: Default::default(),
            islands: None,
            surface: Default::default(),
            live: None,
        }
    }

    /// A set's maps. Without `extras` (no layer paints alpha, effects or anisotropy) those
    /// three are the shared 1x1 stand-ins.
    fn outputs(&self, device: &wgpu::Device, size: u32, extras: bool) -> Outputs {
        let levels = 32 - size.leading_zeros();
        let make = |label, format, view_formats: &'static [wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats,
            })
        };
        let color = make("set colour", COLOR_FORMAT, &[wgpu::TextureFormat::Rgba8UnormSrgb]);
        let mat = make("set material", MAT_FORMAT, &[]);
        let normal = make("set normal", COLOR_FORMAT, &[]);
        let [extra, effects, aniso] = if extras {
            [make("set alpha", EXTRA_FORMAT, &[]), make("set effects", EFFECTS_FORMAT, &[]), make("set anisotropy", ANISO_FORMAT, &[])]
        } else {
            self.neutral.clone()
        };
        let level = |t: &wgpu::Texture, l: u32| {
            t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l, mip_level_count: Some(1), ..Default::default() })
        };

        let tl = self.tile_lists(device, size);
        let mut mip_passes = Vec::new();
        for (kind, tex) in [(0usize, &color), (1, &mat), (2, &normal), (3, &extra), (3, &effects), (3, &aniso)] {
            for l in 1..tex.mip_level_count() {
                let (from, to) = (level(tex, l - 1), level(tex, l));
                let bg = |list: &wgpu::Buffer| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("mip"),
                        layout: &self.mips[kind].get_bind_group_layout(0),
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&from) },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&to) },
                            wgpu::BindGroupEntry { binding: 2, resource: list.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 3, resource: tl.extents[l as usize - 1].as_entire_binding() },
                        ],
                    })
                };
                mip_passes.push((kind, [bg(&tl.all), bg(&tl.dirty)], l));
            }
        }

        Outputs {
            color_srgb_view: color.create_view(&wgpu::TextureViewDescriptor {
                format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
                // sRGB formats can't be storage; this view is only ever sampled.
                usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
                ..Default::default()
            }),
            mat_view: mat.create_view(&Default::default()),
            normal_view: normal.create_view(&Default::default()),
            extra_view: extra.create_view(&Default::default()),
            effects_view: effects.create_view(&Default::default()),
            aniso_view: aniso.create_view(&Default::default()),
            color_level0: level(&color, 0),
            mat_level0: level(&mat, 0),
            normal_level0: level(&normal, 0),
            extra_level0: level(&extra, 0),
            effects_level0: level(&effects, 0),
            aniso_level0: level(&aniso, 0),
            mip_passes,
            extras,
            color,
            mat,
            normal,
            extra,
            effects,
            aniso,
        }
    }

    /// Work out where the set's UV islands are, so the maps get padded past their edges and
    /// filtering never pulls in colour from outside an island (the seam lines you'd otherwise
    /// see). Draws the set's triangles in UV space, then a jump flood finds, for every texel,
    /// the nearest texel inside an island. `island_ids` holds each vertex's island number
    /// ([`mesh::Mesh::uv_island_of_vertices`]), drawn into the map filters keep to.
    #[allow(clippy::too_many_arguments)]
    pub fn set_islands(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        set: &mut TextureSet,
        vertices: &wgpu::Buffer,
        island_ids: &wgpu::Buffer,
        indices: &wgpu::Buffer,
        ranges: &[std::ops::Range<u32>],
        long_z: bool,
    ) {
        set.surface.set_mesh(vertices, indices, ranges, long_z);
        let size = set.size;
        let make = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Uint,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let textures = [make("padding a"), make("padding b")];
        let ping = [textures[0].create_view(&Default::default()), textures[1].create_view(&Default::default())];
        let island_map = layer_texture(device, "uv island numbers", ISLAND_FORMAT, size).create_view(&Default::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("uv islands") });
        {
            let clear = |view, r: f64| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r, g: 0.0, b: 0.0, a: 0.0 }), store: wgpu::StoreOp::Store },
                })
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("uv islands"),
                color_attachments: &[clear(&ping[0], NO_SEED as f64), clear(&island_map, 0.0)],
                ..Default::default()
            });
            pass.set_pipeline(&self.islands);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_vertex_buffer(1, island_ids.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            for r in ranges {
                pass.draw_indexed(r.clone(), 0, 0..1);
            }
        }
        // Steps size/2, size/4 .. 1, then 1 again to mop up the flood's rare misses.
        let mut steps = Vec::new();
        let mut k = size / 2;
        while k >= 1 {
            steps.push(k);
            k /= 2;
        }
        steps.push(1);
        let layout = self.jump.get_bind_group_layout(0);
        let mut cur = 0;
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("jump flood"), timestamp_writes: None });
            pass.set_pipeline(&self.jump);
            for step in steps {
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("jump step"),
                    size: 16,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&buf, 0, bytemuck::cast_slice(&[step, 0, 0, 0]));
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("jump flood"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: view(&ping[cur]) },
                        wgpu::BindGroupEntry { binding: 2, resource: view(&ping[1 - cur]) },
                    ],
                });
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), 1);
                cur = 1 - cur;
            }
        }
        queue.submit([enc.finish()]);
        let [a, b] = ping;
        let [ta, tb] = textures;
        set.padding = Some(if cur == 0 { a } else { b });
        set.padding_texture = Some(if cur == 0 { ta } else { tb });
        set.padding_cpu = Default::default();
        set.islands = Some(island_map);
        set.touch();
    }

    /// The set's stack with every paint layer's pixels and every mask moved to a new UV
    /// layout. `uvs` holds, per vertex, the new UV then the old one; `indices` and `ranges`
    /// pick the set's triangles. Call it before the set's islands are worked out for the new
    /// layout: it reads the old ones. Fill layers carry over as they are, and the old
    /// textures are untouched, so the old stack still works for undo.
    pub fn transfer(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        set: &TextureSet,
        uvs: &wgpu::Buffer,
        indices: &wgpu::Buffer,
        ranges: &[std::ops::Range<u32>],
    ) -> Vec<Layer> {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("paint transfer") });
        let copy = |src: &wgpu::Texture, dst: &wgpu::Texture| {
            let pipeline = &self.transfer[match src.format() {
                MAT_FORMAT => 1,
                MASK_FORMAT => 2,
                _ => 0,
            }];
            let src_view = src.create_view(&Default::default());
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("transfer source"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: view(&src_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: view(set.padding.as_ref().unwrap_or(&self.no_padding)) },
                ],
            });
            let dst_view = dst.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("paint transfer"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.set_vertex_buffer(0, uvs.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            for r in ranges {
                pass.draw_indexed(r.clone(), 0, 0..1);
            }
        };
        let moved = Self::move_layers(device, set, set.size, copy);
        queue.submit([enc.finish()]);
        moved
    }

    /// The set's stack with every paint layer's pixels and every mask copied by `copy`
    /// (source, target) into new textures of `size`. Fill layers carry over as they are.
    fn move_layers(device: &wgpu::Device, set: &TextureSet, size: u32, mut copy: impl FnMut(&wgpu::Texture, &wgpu::Texture)) -> Vec<Layer> {
        set.layers
            .iter()
            .map(|layer| {
                let mut out = layer.clone();
                // A fill laid from its settings gets its pixels first: the paint moves with the surface, not with the UVs.
                if let Some(src) = layer.pixels() {
                    let dst = src.like(device, size);
                    for ((s, _), (d, _)) in src.textures().into_iter().zip(dst.textures()) {
                        copy(s, d);
                    }
                    out.set_pixels(Some(Rc::new(dst)));
                }
                if let Some(src) = &layer.mask {
                    let texture = layer_texture(device, "layer mask", MASK_FORMAT, size);
                    copy(&src.texture, &texture);
                    out.mask = Some(Rc::new(Mask { view: texture.create_view(&Default::default()), texture }));
                }
                out
            })
            .collect()
    }

    /// The set's stack moved onto a new version of the model: every texel of every paint layer
    /// and mask fetches its paint from the old UV `lookup` gives it ([`crate::remodel`]), at
    /// the lookup's size, which is the set's own. Texels with nowhere to fetch from are left
    /// clear. The old textures are untouched, for undo.
    pub fn transfer_by_lookup(&self, device: &wgpu::Device, queue: &wgpu::Queue, set: &TextureSet, lookup: &crate::remodel::Lookup) -> Vec<Layer> {
        let size = lookup.size;
        let table = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("paint lookup"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            table.as_image_copy(),
            bytemuck::cast_slice(&lookup.texels),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 4), rows_per_image: Some(size) },
            wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        );
        let table_view = table.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("paint transfer by lookup") });
        let copy = |src: &wgpu::Texture, dst: &wgpu::Texture| {
            let pipeline = &self.transfer_lookup[match src.format() {
                MAT_FORMAT => 1,
                MASK_FORMAT => 2,
                _ => 0,
            }];
            let src_view = src.create_view(&Default::default());
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("transfer by lookup"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: view(&src_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: view(set.padding.as_ref().unwrap_or(&self.no_padding)) },
                    wgpu::BindGroupEntry { binding: 2, resource: view(&table_view) },
                ],
            });
            let dst_view = dst.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("paint transfer by lookup"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        };
        let moved = Self::move_layers(device, set, size, copy);
        queue.submit([enc.finish()]);
        moved
    }

    /// Whether the accumulators hold this set's stack only round the last stroke (see `update`).
    pub fn patchy(&self, set: &TextureSet) -> bool {
        self.kept.get(&set.size).is_some_and(|k| k.set == set as *const TextureSet as usize && !k.whole)
    }

    fn tile_lists(&self, device: &wgpu::Device, size: u32) -> Rc<TileLists> {
        self.tile_lists.borrow_mut().entry(size).or_insert_with(|| Rc::new(TileLists::new(device, size))).clone()
    }

    /// Let go of the accumulators for set sizes no longer in use (after changing the texture
    /// size, the old size's are 640 MB at 4K).
    pub fn keep_sizes(&mut self, sizes: impl Iterator<Item = u32>) {
        let sizes: Vec<u32> = sizes.collect();
        if self.accum.keys().chain(self.group_accum.keys()).all(|k| sizes.contains(k)) {
            return;
        }
        self.accum.retain(|k, _| sizes.contains(k));
        self.accum_extras.retain(|k, _| sizes.contains(k));
        self.group_accum.retain(|k, _| sizes.contains(k));
        self.kept.retain(|k, _| sizes.contains(k));
        self.snaps.retain(|k, _| sizes.contains(k));
    }

    /// Flatten the set's stack into its maps if anything changed since last time.
    /// Returns whether it did any work.
    pub fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, set: &mut TextureSet) -> bool {
        // Painting under a filter leaves the accumulators patchy past the stroke (see below):
        // once the stroke is over, composite all of it to put them right.
        if !set.needs_composite() && !(self.patchy(set) && self.painting.is_none()) {
            return false;
        }
        for l in &set.layers {
            l.bind_surface(&set.surface);
        }
        // What to draw, bottom first. A pass-through folder's layers go straight onto the stack,
        // with the folder's visibility, opacity and mask on each. A folder that blends as one
        // builds its layers up on their own first, then goes onto the stack like one layer.
        enum Step<'a> {
            /// Start the stack, or (true) start building a folder.
            Clear(bool),
            /// A layer, the pass-through folder it's in, and whether it goes into a folder
            /// being built.
            Layer(&'a Layer, Option<&'a Layer>, bool),
            /// The folder built, onto the stack.
            Folder(&'a Layer),
        }
        let shows = |l: &Layer| l.visible && l.opacity > 0.0;
        let mut steps = vec![Step::Clear(false)];
        for unit in stack_units(&set.layers) {
            let top = &set.layers[unit.end - 1];
            if !top.is_folder() {
                if shows(top) {
                    steps.push(Step::Layer(top, None, false));
                }
                continue;
            }
            let members: Vec<&Layer> = set.layers[unit.start..unit.end - 1].iter().filter(|l| shows(l)).collect();
            if !shows(top) || members.is_empty() {
                continue;
            }
            if top.blends_alone {
                steps.push(Step::Clear(true));
                steps.extend(members.into_iter().map(|l| Step::Layer(l, None, true)));
                steps.push(Step::Folder(top));
            } else {
                steps.extend(members.into_iter().map(|l| Step::Layer(l, Some(top), false)));
            }
        }

        // A warp that moves paint, not masks, works through the layers under it in its folder
        // (or the stack): each reads its own paint from where the warp pushes, and its mask
        // where it is. The lowest such warp in each does; any others over it warp all of it.
        let mut region = vec![0usize; steps.len()];
        let mut regions = 1;
        for (i, st) in steps.iter().enumerate() {
            region[i] = match st {
                Step::Clear(true) => {
                    regions += 1;
                    regions - 1
                }
                Step::Layer(_, _, true) => region[i - 1],
                _ => 0,
            };
        }
        let mut lowest_warp: Vec<Option<usize>> = vec![None; regions];
        for (i, st) in steps.iter().enumerate() {
            if let Step::Layer(l, ..) = st
                && l.filter_settings().is_some_and(|f| f.moves_paint())
                && lowest_warp[region[i]].is_none()
            {
                lowest_warp[region[i]] = Some(i);
            }
        }
        let warp_over: Vec<Option<usize>> = steps
            .iter()
            .enumerate()
            .map(|(i, st)| {
                let w = lowest_warp[region[i]].filter(|&w| i < w)?;
                let paint = match st {
                    Step::Layer(l, ..) => l.filter_settings().is_none() && !matches!(l.kind, LayerKind::Fill(_)),
                    Step::Folder(_) => true,
                    Step::Clear(_) => false,
                };
                paint.then_some(w)
            })
            .collect();
        let warp_of = |w: usize| match steps[w] {
            Step::Layer(l, f, _) => (l, f, l.filter_settings().expect("a warp")),
            _ => unreachable!("warps are layers"),
        };

        // A fill laid from its settings is laid by the blend itself, except under a warp, which
        // reads paint from where it pushes: that reads pixels, so it has them made. On a GPU
        // that keeps fills as pixels (`fills_as_pixels`) it has them made the first time too.
        let as_pixels = fills_as_pixels();
        let lazy: Vec<Option<&Placement>> = steps
            .iter()
            .enumerate()
            .map(|(i, st)| match st {
                Step::Layer(l, ..) if warp_over[i].is_none() && !(as_pixels && l.lazy_placement().is_some()) => l.lazy_placement(),
                Step::Layer(l, ..) => {
                    l.pixels();
                    None
                }
                _ => None,
            })
            .collect();
        // What each lays, and the model it needs to lay it (a texture wrapped round the model or
        // fixed to the view). A set with no model yet lays nothing of them.
        let mut lazy = lazy;
        let mut surfaces: Vec<Option<Surface>> = vec![None; steps.len()];
        let mut lay_consts: Vec<Option<LayConsts>> = vec![None; steps.len()];
        for i in 0..steps.len() {
            let Some(mut c) = lazy[i].and_then(Placement::lay_consts) else { continue };
            if matches!(steps[i], Step::Layer(l, ..) if l.lazy_mask().is_some()) {
                c = c.with_selection();
            }
            if c.needs_surface() {
                match self.lay.surface(&set.surface, set.size) {
                    Some(s) => {
                        lay_consts[i] = Some(c.with_model(s.long_z));
                        surfaces[i] = Some(s);
                    }
                    None => lazy[i] = None,
                }
            } else {
                lay_consts[i] = Some(c);
            }
        }
        if !surfaces.iter().any(Option::is_some) {
            set.surface.release();
        }

        // Which layer the top step blends, when it goes straight onto the stack (on its own or
        // through a pass-through folder, whose opacity and mask are part of the stack).
        let top_layer = match steps.last() {
            Some(Step::Layer(l, _, false)) => set.layers.iter().position(|x| std::ptr::eq(x, *l)),
            _ => None,
        };
        // Whether any layer shown has alpha, effects or anisotropy: if not, the stack doesn't
        // keep them, and the set's maps for them are 1x1 stand-ins.
        let stack_extras = steps.iter().any(|st| matches!(st, Step::Layer(l, ..) if l.raster().is_some_and(|p| p.extras().is_some()))) || lay_consts.iter().flatten().any(LayConsts::has_extras);
        set.transmissive = steps.iter().any(|st| matches!(st, Step::Layer(l, ..) if l.raster().and_then(|p| p.extras()).is_some_and(|x| x.trans_used.get()))) || lay_consts.iter().flatten().any(LayConsts::has_transmission);
        if set.outputs.extras != stack_extras {
            set.outputs = self.outputs(device, set.size, stack_extras);
            set.outputs_id = next_outputs_id();
        }
        // While a stroke paints that layer and nothing else changed, the stack under it is
        // still whole in the other accumulator from last time, so only the top is blended again.
        // A stroke's pixels are all that changed, and the accumulators hold this stack from the
        // last composite.
        let painting_kept = set.dirty
            && set.painted.is_some()
            && set.composited.as_ref().is_some_and(|c| same_stack(c, &set.layers))
            && self.kept.get(&set.size).is_some_and(|k| k.set == set as *const TextureSet as usize && k.steps == steps.len() && k.extras == stack_extras && k.trans == set.transmissive);
        let only_top = painting_kept && set.painted == top_layer && self.kept.get(&set.size).is_some_and(|k| k.layer == top_layer && k.whole);
        self.only_top = only_top;
        // And only where the stroke reached since the last composite.
        let filters = || {
            steps.iter().filter_map(|st| match st {
                Step::Layer(l, _, group) => l.filter_settings().map(|f| (f.kind, *group)),
                _ => None,
            })
        };
        let marks = self.painting.as_ref().filter(|(n, _)| painting_kept && *n == set.size).map(|(_, b)| b.clone());
        self.only_tiles = marks.is_some();
        let texel_scale = set.size as f32 / 2048.0;
        // A filter that reads round each texel (a blur, say) spreads the stroke's change over
        // the tiles round it, so the maps are made again that much further out. And it reads the
        // stack under it beyond where it writes, which the accumulators only hold for the tiles
        // last worked on, so the steps under it work that much further out again: each step its
        // own ring of tiles round the stroke, widest at the bottom. Blending only the top keeps
        // the stack under it whole, so the tiles round the stroke are enough.
        // A folder under a warp that moves paint reads what it built from where the warp pushes,
        // so the folder's layers work that much further out too.
        let reach: Vec<u32> = steps
            .iter()
            .enumerate()
            .map(|(i, st)| match st {
                Step::Layer(l, ..) if !only_top => match l.filter_settings() {
                    Some(f) => f.reach(texel_scale).ceil() as u32,
                    // A mask following the paint under it reads round each texel too.
                    None => l.follows.map_or(0, |f| f.reach(texel_scale).ceil() as u32),
                },
                Step::Folder(_) if !only_top => warp_over[i].map_or(0, |w| warp_of(w).2.reach(texel_scale).ceil() as u32),
                _ => 0,
            })
            .collect();
        let painted = set.painted.and_then(|p| set.layers.get(p)).and_then(|p| {
            steps.iter().position(|st| match st {
                Step::Layer(l, f, _) => std::ptr::eq(*l, p) || f.is_some_and(|f| std::ptr::eq(f, p)),
                Step::Folder(f) => std::ptr::eq(*f, p),
                Step::Clear(_) => false,
            })
        });
        let (near, ring, rings) = step_rings(&reach, painted);
        // A filter at the edge of the tiles it works on reads past what's right under it, so
        // the accumulators are left wrong past the stroke, and the maps are only made again as
        // far as they can change.
        let patchy = reach.iter().any(|&r| r > 0);
        self.tile_ring = ring;
        let tl = self.tile_lists(device, set.size);
        // Each ring's tile list, listed below from the stroke's marks. Rings reaching every tile
        // take the list of all of them.
        let mut grown: Vec<(u32, Rc<GrownList>)> = Vec::new();
        if marks.is_some() {
            for &r in &rings {
                if r != ring && r < tl.tiles_a_side && !grown.iter().any(|(k, _)| *k == r) {
                    grown.push((r, tl.grown(device, r)));
                }
            }
        }
        let list_for = |r: u32| -> (&wgpu::Buffer, &wgpu::Buffer) {
            if marks.is_none() || r >= tl.tiles_a_side {
                (&tl.all, &tl.all_args)
            } else if r == ring {
                (&tl.dirty, &tl.dirty_args)
            } else {
                let g = &grown.iter().find(|(k, _)| *k == r).expect("listed above").1;
                (&g.list, &g.args)
            }
        };
        let (list, args) = list_for(ring);
        // Bit 2: the stack keeps alpha and the like; bit 4: and transmission, which is left alone
        // (nothing read or written) while no layer has any.
        let stack_bit = if stack_extras { 2 } else { 0 } | if set.transmissive { 4 } else { 0 };
        let layer_params = |layer: &Layer, folder: Option<&Layer>, group: bool, warp: Option<usize>, lay: Option<LayConsts>| {
            let has = layer.raster().is_some_and(|p| p.extras().is_some());
            let mut p = LayerParams {
                extras: stack_bit | has as u32,
                mode: layer.blend as u32,
                kind: 1,
                opacity: (layer.opacity * folder.map_or(1.0, |f| f.opacity)).clamp(0.0, 1.0),
                mask_invert: layer.mask_invert as u32,
                folder_mask_invert: folder.is_some_and(|f| f.mask_invert) as u32,
                group: group as u32,
                adjust: [layer.adjust.hue, layer.adjust.saturation, layer.adjust.brightness, layer.adjust.contrast],
                levels: [layer.adjust.shadows, layer.adjust.highlights.max(layer.adjust.shadows + 0.01), layer.adjust.midtones, 0.0],
                ..Default::default()
            };
            if let Some(fo) = layer.follows.filter(|_| !layer.is_folder()) {
                p.follows = 1 + fo.read as u32 * 4 + fo.shape as u32 + if layer.mask.is_some() { 16 + if fo.within { 32 } else { 0 } } else { 0 };
                p.follow = [fo.width * texel_scale, fo.amount, fo.softness, 0.0];
            }
            if let Some(w) = warp {
                let (wl, wf, f) = warp_of(w);
                p.warp = if f.by_height { 2 } else { 1 };
                p.warp_push = [f.amount * texel_scale, f.scale, (wl.opacity * wf.map_or(1.0, |x| x.opacity)).clamp(0.0, 1.0), 0.0];
                p.warp_channels = f.channels.as_vec4();
                p.warp_seed = f.seed;
                p.warp_mask_invert = wl.mask_invert as u32;
                p.warp_folder_mask_invert = wf.is_some_and(|x| x.mask_invert) as u32;
            }
            if let Some(c) = lay {
                p.kind = 3;
                p.lay = c;
            }
            if let LayerKind::Fill(f) = &layer.kind {
                p.kind = 2;
                // Alpha is how much glow the fill lays down: none, so glow under it shows.
                p.fill_color = [f.colour.r() as f32 / 255.0, f.colour.g() as f32 / 255.0, f.colour.b() as f32 / 255.0, 0.0];
                p.fill_mat = [f.rough, f.metal, f.height, 0.0];
                p.channels = f.channels.as_vec4();
            }
            p
        };
        let filter_params = |layer: &Layer, f: &Filter, folder: Option<&Layer>, group: bool| FilterParams {
            channels: if f.kind == FilterKind::HueSaturation { [1.0, 0.0, 0.0, 0.0] } else { f.channels.as_vec4() },
            levels: [f.levels[0], f.levels[1], f.levels[2], 0.0],
            hsv: [f.hsv[0], f.hsv[1], f.hsv[2], 0.0],
            kind: f.kind as u32,
            group: group as u32,
            extras: stack_extras as u32,
            mask_invert: layer.mask_invert as u32,
            folder_mask_invert: folder.is_some_and(|f| f.mask_invert) as u32,
            opacity: (layer.opacity * folder.map_or(1.0, |f| f.opacity)).clamp(0.0, 1.0),
            radius: f.radius * texel_scale,
            amount: if f.kind == FilterKind::Warp { f.amount * texel_scale } else { f.amount },
            scale: f.scale,
            seed: f.seed,
            by_height: f.by_height as u32,
            _pad: 0,
        };
        // Each step's settings: a layer's blend, or a filter's.
        let params: Vec<Vec<u8>> = steps
            .iter()
            .enumerate()
            .map(|(i, st)| match st {
                Step::Clear(group) => bytemuck::bytes_of(&LayerParams { group: *group as u32, extras: stack_bit, ..Default::default() }).to_vec(),
                Step::Layer(l, f, group) => match l.filter_settings() {
                    // A warp that moves the paint under it has done its work there: it passes
                    // the stack on as it is.
                    Some(filter) if lowest_warp.contains(&Some(i)) => bytemuck::bytes_of(&FilterParams { opacity: 0.0, ..filter_params(l, filter, *f, *group) }).to_vec(),
                    Some(filter) => bytemuck::bytes_of(&filter_params(l, filter, *f, *group)).to_vec(),
                    None => bytemuck::bytes_of(&layer_params(l, *f, *group, warp_over[i], lay_consts[i])).to_vec(),
                },
                // The folder built, laid on like one layer, with the folder's own colour
                // adjustments over all of it (and its alpha, effects and anisotropy, if kept).
                Step::Folder(f) => bytemuck::bytes_of(&LayerParams { extras: if stack_extras { 3 } else { 0 } | if set.transmissive { 4 } else { 0 }, ..layer_params(f, None, false, warp_over[i], None) }).to_vec(),
            })
            .collect();
        if params.len() as u64 > self.params_capacity {
            self.params_capacity = (params.len() as u64).next_power_of_two();
            self.params = Self::params_buffer(device, self.params_capacity);
        }
        let mut bytes = vec![0u8; params.len() * PARAM_STRIDE as usize];
        for (i, p) in params.iter().enumerate() {
            let at = i * PARAM_STRIDE as usize;
            bytes[at..at + p.len()].copy_from_slice(p);
        }
        queue.write_buffer(&self.params, 0, &bytes);
        // Where this stack first differs from the last one composited, if the stack under that is
        // still whole in the accumulators: the last step or the one before it can be built on, so a
        // change to the top of the stack (a slider on its layer, a layer put on) blends from there.
        // A warp reads the layers under it from where it pushes, which these steps don't tell of.
        let sigs: Vec<StepSig> = steps
            .iter()
            .zip(params)
            .map(|(st, params)| {
                let at = |l: &Layer| set.layers.iter().position(|x| std::ptr::eq(x, l));
                let (layer, folder) = match st {
                    Step::Clear(_) => (None, None),
                    Step::Layer(l, f, _) => (at(l), f.and_then(|f| at(f))),
                    Step::Folder(f) => (at(f), None),
                };
                StepSig { params, layer, folder }
            })
            .collect();
        // How many steps before each went onto the stack on their own (not into a folder being built).
        let mut main_before: Vec<usize> = steps
            .iter()
            .scan(0, |n, st| {
                let before = *n;
                *n += !matches!(st, Step::Clear(true) | Step::Layer(_, _, true)) as usize;
                Some(before)
            })
            .collect();
        let main = main_before.last().map_or(0, |&n| n) + steps.last().is_some_and(|st| !matches!(st, Step::Clear(true) | Step::Layer(_, _, true))) as usize;
        main_before.push(main);
        // Back to where a layer, or a folder's layers, begin.
        let begins = |i: usize| i == steps.len() || matches!(steps[i], Step::Clear(_) | Step::Layer(_, _, false));
        let whole_kept = |k: &Kept| k.set == set as *const TextureSet as usize && k.extras == stack_extras && k.trans == set.transmissive && lowest_warp.iter().all(Option::is_none);
        // UMBER_RESUME_OFF blends every step each time, to compare.
        static RESUME_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let resume_off = *RESUME_OFF.get_or_init(|| std::env::var_os("UMBER_RESUME_OFF").is_some());
        let old = self.kept.get(&set.size).filter(|k| !resume_off && !only_top && marks.is_none() && k.whole && whole_kept(k) && set.composited.is_some());
        // How many steps from the bottom are as they were: the same settings, from the same layers,
        // which are the same and whose pixels couldn't have changed in place.
        let unchanged_steps = old.and_then(|k| {
            let was = set.composited.as_ref()?;
            let unchanged = |l: Option<usize>| l.is_none_or(|l| l < set.touched_from && was.get(l).is_some_and(|w| set.layers[l].same(w)));
            Some(sigs.iter().zip(&k.sigs).take_while(|(a, b)| a == b && unchanged(a.layer) && unchanged(a.folder)).count())
        });
        // The stack kept under the selected layer, if what's under it is as it was.
        let snap_was = old.and_then(|k| k.snap).filter(|&(i, m)| unchanged_steps.is_some_and(|n| i <= n) && i < steps.len() && begins(i) && main_before[i] == m);
        let resume: Option<(usize, bool)> = old.zip(unchanged_steps).and_then(|(k, n)| {
            (1..=n).rev().find_map(|i| {
                let onto = main_before[i];
                // Only the results of the last two steps are in the accumulators.
                if !begins(i) {
                    None
                } else if onto >= 1 && onto <= k.main && onto + 1 >= k.main {
                    Some((i, false))
                } else {
                    snap_was.filter(|&(s, _)| s == i).map(|_| (i, true))
                }
            })
        });
        self.resumed = resume.is_some();
        let start = resume.map_or(0, |(i, _)| i);
        // The stack under the selected layer is worth keeping when fills laid from their settings
        // are in it (its steps cost most to blend again) and there is more than one step above.
        let snap_wanted = (!resume_off && marks.is_none() && !only_top && lowest_warp.iter().all(Option::is_none))
            .then(|| {
                let sel = set.layers.get(set.selected)?;
                let mut i = steps.iter().position(|st| match st {
                    Step::Layer(l, f, _) => std::ptr::eq(*l, sel) || f.is_some_and(|f| std::ptr::eq(f, sel)),
                    Step::Folder(f) => std::ptr::eq(*f, sel),
                    Step::Clear(_) => false,
                })?;
                while i > 0 && !begins(i) {
                    i -= 1;
                }
                (i >= 1 && steps.len() - i >= 2 && lay_consts[..i].iter().any(Option::is_some)).then_some(i)
            })
            .flatten();
        // Where it is kept after this composite, and whether this composite is the one to copy it.
        let (snap_now, snap_take) = if marks.is_none() && !only_top {
            match (snap_wanted, snap_was) {
                (Some(w), Some((s, m))) if s == w => (Some((s, m)), None),
                (Some(w), _) if w >= start => (Some((w, main_before[w])), Some(w)),
                (Some(_), was) => (was, None),
                (None, _) => (None, None),
            }
        } else {
            // A stroke on a layer above it leaves it as it was.
            let carried = self.kept.get(&set.size).filter(|k| k.whole && whole_kept(k)).and_then(|k| k.snap);
            (carried.filter(|&(i, _)| painted.is_some_and(|p| p >= i) && lowest_warp.iter().all(Option::is_none)), None)
        };
        if snap_now.is_none() {
            self.snaps.remove(&set.size);
        }
        let near = if marks.is_some() && patchy { near as f32 } else { 0.0 };
        queue.write_buffer(&self.resolve_params, 0, bytemuck::cast_slice(&[normal_strength(set.size), (stack_extras as u32 + 2 * set.transmissive as u32) as f32, near, tl.tiles_a_side as f32]));
        let size = set.size;
        let accum = self.accum.entry(size).or_insert_with(|| {
            let make = |label| layer_texture(device, label, ACCUM_FORMAT, size).create_view(&Default::default());
            [(make("accum colour a"), make("accum mat a")), (make("accum colour b"), make("accum mat b"))]
        });
        let accum = &*accum;
        if stack_extras {
            self.accum_extras.entry(size).or_insert_with(|| {
                let make = |label| layer_texture(device, label, ACCUM_EXTRAS_FORMAT, size).create_view(&Default::default());
                [
                    (make("accum alpha a"), make("accum effects a"), make("accum aniso a"), make("accum transmission a")),
                    (make("accum alpha b"), make("accum effects b"), make("accum aniso b"), make("accum transmission b")),
                ]
            });
        } else {
            self.accum_extras.remove(&size);
        }
        let accum_extras = self.accum_extras.get(&size);
        // A folder's own accumulators, only made once a folder blends as one.
        let needs_group = steps.iter().any(|s| matches!(s, Step::Folder(_)));
        if needs_group {
            self.group_accum.entry(size).or_insert_with(|| {
                let make = |label| layer_texture(device, label, ACCUM_FORMAT, size).create_view(&Default::default());
                let make8 = |label| layer_texture(device, label, ACCUM_EXTRAS_FORMAT, size).create_view(&Default::default());
                [
                    (make("folder colour a"), make("folder mat a"), make("folder cov a"), make8("folder alpha a"), make8("folder effects a"), make8("folder aniso a"), make8("folder transmission a")),
                    (make("folder colour b"), make("folder mat b"), make("folder cov b"), make8("folder alpha b"), make8("folder effects b"), make8("folder aniso b"), make8("folder transmission b")),
                ]
            });
        }
        let group_accum = self.group_accum.get(&size);
        // Blur and sharpen filters' scratch, made while one shows.
        if filters().any(|(k, _)| k.blurs()) {
            self.scratch.entry(size).or_insert_with(|| ["filter colour", "filter material"].map(|l| layer_texture(device, l, ACCUM_FORMAT, size).create_view(&Default::default())));
        } else {
            self.scratch.remove(&size);
        }
        if filters().any(|(k, group)| k.blurs() && group) {
            self.scratch_cov.entry(size).or_insert_with(|| layer_texture(device, "filter coverage", ACCUM_FORMAT, size).create_view(&Default::default()));
        } else {
            self.scratch_cov.remove(&size);
        }
        let scratch = self.scratch.get(&size);
        let scratch_cov = self.scratch_cov.get(&size).unwrap_or(&self.no_cov_read);
        let scratch_cov_out = self.scratch_cov.get(&size).unwrap_or(&self.no_cov_write);
        let padding = set.padding.as_ref().unwrap_or(&self.no_padding);
        let islands = set.islands.as_ref().unwrap_or(&self.no_islands);
        let filter_across = self.filter_across.get_bind_group_layout(0);
        let filter_apply = self.filter_apply.get_bind_group_layout(0);

        let layout = self.blend.get_bind_group_layout(0);
        // A pipeline made with no layout of its own has one of its own, which no other's bind groups fit.
        let layout_laid = self.blend_lazy.get_bind_group_layout(0);
        let (mut main_i, mut group_i) = (0usize, 0usize);
        let mut groups = Vec::with_capacity(steps.len());
        for (i, st) in steps.iter().enumerate() {
            let into_group = matches!(st, Step::Clear(true) | Step::Layer(_, _, true));
            if matches!(st, Step::Clear(true)) {
                group_i = 0;
            }
            // Where this step reads what's there and writes the result.
            let (src, dst, src_cov, dst_cov) = if into_group {
                let g = group_accum.expect("made above");
                let (src, dst) = (&g[(group_i + 1) % 2], &g[group_i % 2]);
                group_i += 1;
                ((&src.0, &src.1, &src.3, &src.4, &src.5, &src.6), (&dst.0, &dst.1, &dst.3, &dst.4, &dst.5, &dst.6), &src.2, &dst.2)
            } else {
                let (src, dst) = (&accum[(main_i + 1) % 2], &accum[main_i % 2]);
                let (sx, dx) = match accum_extras {
                    Some(x) => {
                        let (s, d) = (&x[(main_i + 1) % 2], &x[main_i % 2]);
                        ((&s.0, &s.1, &s.2, &s.3), (&d.0, &d.1, &d.2, &d.3))
                    }
                    None => (
                        (&self.empty_color, &self.empty_color, &self.empty_color, &self.empty_color),
                        (&self.no_extras_write[0], &self.no_extras_write[1], &self.no_extras_write[2], &self.no_extras_write[3]),
                    ),
                };
                main_i += 1;
                ((&src.0, &src.1, sx.0, sx.1, sx.2, sx.3), (&dst.0, &dst.1, dx.0, dx.1, dx.2, dx.3), &self.no_cov_read, &self.no_cov_write)
            };
            // Under where it began again: as it was.
            if i < start {
                continue;
            }
            // What's laid on: a layer's own textures, or the folder just built.
            let (colour, mat, cov, extra, effects, aniso, trans, mask, folder_mask) = match st {
                Step::Clear(_) => (&self.empty_color, &self.empty_mat, &self.empty_color, &self.empty_color, &self.empty_color, &self.empty_color, &self.empty_color, &self.white, &self.white),
                Step::Layer(l, f, _) => {
                    let px = l.raster().map(|p| &**p);
                    // A fill laid from its settings brings its texture where the layer's colour and material go.
                    let laid = lazy[i].map(|p| &p.texture);
                    // Its other bindings are free for what it needs: the model's triangles where the
                    // coverage goes, the texture's own effects where the layer's go.
                    (
                        laid.map(|t| &t.colour).or(px.map(|p| &p.color_view)).unwrap_or(&self.empty_color),
                        laid.map(|t| &t.height).or(px.map(|p| &p.mat_view)).unwrap_or(&self.empty_mat),
                        surfaces[i].as_ref().map(|s| &s.triangles).or(px.map(|p| &p.cov_view)).unwrap_or(&self.empty_color),
                        l.lazy_mask().filter(|_| lazy[i].is_some()).map(|m| m.view()).or(px.and_then(|p| p.extras()).map(|x| &x.extra_view)).unwrap_or(&self.empty_color),
                        laid.map(|t| &t.effects).or(px.and_then(|p| p.extras()).map(|x| &x.effects_view)).unwrap_or(&self.empty_color),
                        px.and_then(|p| p.extras()).map(|x| &x.aniso_view).unwrap_or(&self.empty_color),
                        px.and_then(|p| p.extras()).map(|x| &x.trans_view).unwrap_or(&self.empty_color),
                        l.mask.as_deref().map(|m| &m.view).unwrap_or(&self.white),
                        f.and_then(|f| f.mask.as_deref()).map(|m| &m.view).unwrap_or(&self.white),
                    )
                }
                Step::Folder(f) => {
                    let g = group_accum.expect("made above");
                    let built = &g[(group_i + 1) % 2];
                    (&built.0, &built.1, &built.2, &built.3, &built.4, &built.5, &built.6, f.mask.as_deref().map(|m| &m.view).unwrap_or(&self.white), &self.white)
                }
            };
            // The tiles this step works on, and (for a blur's first pass) the step under it.
            let (list, args) = list_for(rings[i]);
            let (below, below_args) = list_for(rings[i.saturating_sub(1)]);
            if let Step::Layer(l, f, _) = st
                && let Some(filter) = l.filter_settings()
            {
                let param = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.params,
                    offset: i as u64 * PARAM_STRIDE,
                    size: wgpu::BufferSize::new(size_of::<FilterParams>() as u64),
                });
                let blurring = filter.kind.blurs().then(|| scratch.expect("made above"));
                let across = blurring.map(|half| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("filter across"),
                        layout: &filter_across,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: param.clone() },
                            wgpu::BindGroupEntry { binding: 1, resource: view(src.0) },
                            wgpu::BindGroupEntry { binding: 2, resource: view(src.1) },
                            wgpu::BindGroupEntry { binding: 3, resource: view(src_cov) },
                            wgpu::BindGroupEntry { binding: 15, resource: view(padding) },
                            wgpu::BindGroupEntry { binding: 22, resource: view(islands) },
                            wgpu::BindGroupEntry { binding: 19, resource: view(&half[0]) },
                            wgpu::BindGroupEntry { binding: 20, resource: view(&half[1]) },
                            wgpu::BindGroupEntry { binding: 21, resource: view(scratch_cov_out) },
                            wgpu::BindGroupEntry { binding: 40, resource: below.as_entire_binding() },
                        ],
                    })
                });
                let (half_c, half_m) = blurring.map_or((&self.no_cov_read, &self.no_cov_read), |h| (&h[0], &h[1]));
                let mask = l.mask.as_deref().map(|m| &m.view).unwrap_or(&self.white);
                let folder_mask = f.and_then(|f| f.mask.as_deref()).map(|m| &m.view).unwrap_or(&self.white);
                let apply = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("filter apply"),
                    layout: &filter_apply,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: param },
                        wgpu::BindGroupEntry { binding: 1, resource: view(src.0) },
                        wgpu::BindGroupEntry { binding: 2, resource: view(src.1) },
                        wgpu::BindGroupEntry { binding: 3, resource: view(src_cov) },
                        wgpu::BindGroupEntry { binding: 4, resource: view(src.2) },
                        wgpu::BindGroupEntry { binding: 5, resource: view(src.3) },
                        wgpu::BindGroupEntry { binding: 6, resource: view(src.4) },
                        wgpu::BindGroupEntry { binding: 7, resource: view(dst.0) },
                        wgpu::BindGroupEntry { binding: 8, resource: view(dst.1) },
                        wgpu::BindGroupEntry { binding: 9, resource: view(dst_cov) },
                        wgpu::BindGroupEntry { binding: 10, resource: view(dst.2) },
                        wgpu::BindGroupEntry { binding: 11, resource: view(dst.3) },
                        wgpu::BindGroupEntry { binding: 12, resource: view(dst.4) },
                        wgpu::BindGroupEntry { binding: 13, resource: view(mask) },
                        wgpu::BindGroupEntry { binding: 14, resource: view(folder_mask) },
                        wgpu::BindGroupEntry { binding: 15, resource: view(padding) },
                        wgpu::BindGroupEntry { binding: 16, resource: view(half_c) },
                        wgpu::BindGroupEntry { binding: 17, resource: view(half_m) },
                        wgpu::BindGroupEntry { binding: 18, resource: view(scratch_cov) },
                        wgpu::BindGroupEntry { binding: 22, resource: view(islands) },
                        wgpu::BindGroupEntry { binding: 40, resource: list.as_entire_binding() },
                    ],
                });
                groups.push((Pass::Filter(across.map(|a| (a, below_args)), apply), args));
                continue;
            }
            // The masks of a warp over it that moves paint, which scale its push.
            let (warp_mask, warp_folder_mask) = warp_over[i].map_or((&self.white, &self.white), |w| {
                let (wl, wf, _) = warp_of(w);
                (wl.mask.as_deref().map(|m| &m.view).unwrap_or(&self.white), wf.and_then(|f| f.mask.as_deref()).map(|m| &m.view).unwrap_or(&self.white))
            });
            let laid = lay_consts[i].is_some();
            groups.push((Pass::Blend(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blend layer"),
                layout: if laid { &layout_laid } else { &layout },
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.params,
                            offset: i as u64 * PARAM_STRIDE,
                            size: wgpu::BufferSize::new(size_of::<LayerParams>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: view(src.0) },
                    wgpu::BindGroupEntry { binding: 2, resource: view(src.1) },
                    wgpu::BindGroupEntry { binding: 3, resource: view(dst.0) },
                    wgpu::BindGroupEntry { binding: 4, resource: view(dst.1) },
                    wgpu::BindGroupEntry { binding: 5, resource: view(colour) },
                    wgpu::BindGroupEntry { binding: 6, resource: view(mat) },
                    wgpu::BindGroupEntry { binding: 7, resource: view(cov) },
                    wgpu::BindGroupEntry { binding: 8, resource: view(mask) },
                    wgpu::BindGroupEntry { binding: 16, resource: view(folder_mask) },
                    wgpu::BindGroupEntry { binding: 17, resource: view(src_cov) },
                    wgpu::BindGroupEntry { binding: 18, resource: view(dst_cov) },
                    wgpu::BindGroupEntry { binding: 20, resource: view(extra) },
                    wgpu::BindGroupEntry { binding: 21, resource: view(src.2) },
                    wgpu::BindGroupEntry { binding: 22, resource: view(dst.2) },
                    wgpu::BindGroupEntry { binding: 25, resource: view(effects) },
                    wgpu::BindGroupEntry { binding: 26, resource: view(src.3) },
                    wgpu::BindGroupEntry { binding: 27, resource: view(dst.3) },
                    wgpu::BindGroupEntry { binding: 30, resource: view(aniso) },
                    wgpu::BindGroupEntry { binding: 31, resource: view(src.4) },
                    wgpu::BindGroupEntry { binding: 32, resource: view(dst.4) },
                    wgpu::BindGroupEntry { binding: 42, resource: view(trans) },
                    wgpu::BindGroupEntry { binding: 43, resource: view(src.5) },
                    wgpu::BindGroupEntry { binding: 44, resource: view(dst.5) },
                    wgpu::BindGroupEntry { binding: 13, resource: view(padding) },
                    wgpu::BindGroupEntry { binding: 35, resource: view(warp_mask) },
                    wgpu::BindGroupEntry { binding: 36, resource: view(warp_folder_mask) },
                    wgpu::BindGroupEntry { binding: 37, resource: view(islands) },
                    wgpu::BindGroupEntry { binding: 40, resource: list.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 46, resource: wgpu::BindingResource::Sampler(&self.lay.sampler) },
                    wgpu::BindGroupEntry { binding: 47, resource: surfaces[i].as_ref().map_or(&self.lay.buffer, |s| &s.vertices).as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 48, resource: surfaces[i].as_ref().map_or(&self.lay.buffer, |s| &s.indices).as_entire_binding() },
                ],
            }), laid), args));
        }

        let last = &accum[(main_i - 1) % 2];
        let last_extras = match accum_extras {
            Some(x) => {
                let l = &x[(main_i - 1) % 2];
                (&l.0, &l.1, &l.2, &l.3)
            }
            None => (&self.empty_color, &self.empty_color, &self.empty_color, &self.empty_color),
        };
        let out = &set.outputs;
        let resolve_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("resolve"),
            layout: &self.resolve.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 1, resource: view(&last.0) },
                wgpu::BindGroupEntry { binding: 2, resource: view(&last.1) },
                wgpu::BindGroupEntry { binding: 23, resource: view(last_extras.0) },
                wgpu::BindGroupEntry { binding: 24, resource: view(&out.extra_level0) },
                wgpu::BindGroupEntry { binding: 28, resource: view(last_extras.1) },
                wgpu::BindGroupEntry { binding: 29, resource: view(&out.effects_level0) },
                wgpu::BindGroupEntry { binding: 33, resource: view(last_extras.2) },
                wgpu::BindGroupEntry { binding: 34, resource: view(&out.aniso_level0) },
                wgpu::BindGroupEntry { binding: 45, resource: view(last_extras.3) },
                wgpu::BindGroupEntry { binding: 9, resource: self.resolve_params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 41, resource: marks.as_ref().unwrap_or(&self.no_marks).as_entire_binding() },
                wgpu::BindGroupEntry { binding: 40, resource: list.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 10, resource: view(&out.color_level0) },
                wgpu::BindGroupEntry { binding: 11, resource: view(&out.mat_level0) },
                wgpu::BindGroupEntry { binding: 12, resource: view(&out.normal_level0) },
                wgpu::BindGroupEntry { binding: 13, resource: view(set.padding.as_ref().unwrap_or(&self.no_padding)) },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: view(set.bakes.as_ref().filter(|_| set.baked_ao).map(|b| &b.ao_view).or(set.imported.as_ref().filter(|_| set.baked_ao).and_then(|i| i.ao_view.as_ref())).unwrap_or(&self.no_ao)),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: view(set.bakes.as_ref().and_then(|b| b.high.as_ref()).map(|h| &h.normal_view).or(set.imported.as_ref().and_then(|i| i.normal_view.as_ref())).unwrap_or(&self.no_normal)),
                },
                wgpu::BindGroupEntry {
                    binding: 19,
                    resource: view(set.bakes.as_ref().and_then(|b| b.high.as_ref()).map(|h| &h.height_view).unwrap_or(&self.no_height)),
                },
            ],
        });

        // Live materials: number them from the top of the stack, then lay every layer from the
        // lowest live one up over which shows where (see crate::live).
        // A paint layer's own materials (see crate::live::LayerIds) take what room is left,
        // its latest first, and share a live material with any layer laying the same.
        let live_ids: Vec<(u32, [u32; crate::live::SLOTS])> = {
            let mut ids = vec![(0u32, [0u32; crate::live::SLOTS]); steps.len()];
            let mut list: Vec<(crate::live::SourceGpu, crate::brush_texture::GpuTexture)> = Vec::new();
            let slot_for = |list: &mut Vec<(crate::live::SourceGpu, crate::brush_texture::GpuTexture)>, src: (crate::live::SourceGpu, crate::brush_texture::GpuTexture)| {
                if let Some(k) = list.iter().position(|(g, t)| *g == src.0 && t.colour == src.1.colour && t.height == src.1.height) {
                    return Some(k as u32 + 1);
                }
                (list.len() < crate::live::limit(device)).then(|| {
                    list.push(src);
                    list.len() as u32
                })
            };
            for (i, st) in steps.iter().enumerate().rev() {
                let Step::Layer(l, ..) = st else { continue };
                if let Some(src) = crate::live::source_of(l) {
                    ids[i].0 = slot_for(&mut list, src).unwrap_or(0);
                } else if l.visible
                    && l.placed.is_none()
                    && let Some(own) = l.raster().and_then(|p| p.live())
                {
                    // Marked as having its own even when none of them gets a slot, so its
                    // texels of them don't show another layer's material.
                    ids[i].0 = u32::MAX;
                    for (local, s) in own.table.borrow().iter().enumerate().rev() {
                        let Some(g) = s.gpu() else { continue };
                        if let Some(k) = slot_for(&mut list, (g, s.texture.clone())) {
                            ids[i].1[k as usize - 1] = local as u32 + 1;
                        }
                    }
                }
            }
            // UMBER_LIVE_OFF draws every material as its texels, to compare.
            if list.is_empty() || std::env::var_os("UMBER_LIVE_OFF").is_some() {
                ids.fill((0, [0; crate::live::SLOTS]));
                set.live = None;
            } else {
                set.live.get_or_insert_with(|| crate::live::Live::new(device, size)).set_sources(queue, size, list);
            }
            ids
        };
        let live_groups: Vec<wgpu::BindGroup> = match (&set.live, live_ids.iter().position(|&(id, _)| id != 0)) {
            (Some(live), Some(lowest)) => {
                let mut params = vec![crate::live::StepParams::default()];
                let mut views = vec![(&self.empty_color, &self.white, &self.white, &self.no_ids)];
                for (i, st) in steps.iter().enumerate().skip(lowest) {
                    let Step::Layer(l, f, _) = st else { continue };
                    if l.filter_settings().is_some() {
                        continue;
                    }
                    // A flat fill covers all of a texel or none; so does a fill laid from its
                    // settings, by what its 8-bit coverage would hold.
                    let fill = match &l.kind {
                        LayerKind::Fill(fl) => Some(fl.channels.colour as u32 as f32),
                        _ => l.lazy_placement().and_then(Placement::lay_consts).map(|c| (c.opacity[0].clamp(0.0, 1.0) * 255.0).round() / 255.0 * c.channels[0]),
                    };
                    let (id, locals) = live_ids[i];
                    let own = id == u32::MAX;
                    params.push(crate::live::StepParams {
                        kind: if fill.is_some() {
                            2
                        } else if own {
                            3
                        } else {
                            1
                        },
                        id: if own { 0 } else { id },
                        locals,
                        opacity: (l.opacity * f.map_or(1.0, |f| f.opacity)).clamp(0.0, 1.0),
                        mask_invert: l.mask_invert as u32,
                        folder_mask_invert: f.is_some_and(|f| f.mask_invert) as u32,
                        fill_cov: fill.unwrap_or(0.0),
                        _pad: [0; 2],
                    });
                    views.push((
                        l.raster().map(|p| &p.color_view).unwrap_or(&self.empty_color),
                        l.mask.as_deref().map(|m| &m.view).unwrap_or(&self.white),
                        f.and_then(|f| f.mask.as_deref()).map(|m| &m.view).unwrap_or(&self.white),
                        l.raster().and_then(|p| p.live()).filter(|_| own).map_or(&self.no_ids, |x| &x.view),
                    ));
                }
                if params.len() as u64 > self.live_capacity {
                    self.live_capacity = (params.len() as u64).next_power_of_two();
                    self.live_params = Self::params_buffer(device, self.live_capacity);
                }
                let mut bytes = vec![0u8; params.len() * PARAM_STRIDE as usize];
                for (k, p) in params.iter().enumerate() {
                    let at = k * PARAM_STRIDE as usize;
                    bytes[at..at + size_of::<crate::live::StepParams>()].copy_from_slice(bytemuck::bytes_of(p));
                }
                queue.write_buffer(&self.live_params, 0, &bytes);
                let layout = self.live_step.get_bind_group_layout(0);
                let storage = live.texture.create_view(&Default::default());
                views
                    .iter()
                    .enumerate()
                    .map(|(k, (colour, mask, folder_mask, ids))| {
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("live step"),
                            layout: &layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                        buffer: &self.live_params,
                                        offset: k as u64 * PARAM_STRIDE,
                                        size: wgpu::BufferSize::new(size_of::<crate::live::StepParams>() as u64),
                                    }),
                                },
                                wgpu::BindGroupEntry { binding: 1, resource: view(colour) },
                                wgpu::BindGroupEntry { binding: 2, resource: view(mask) },
                                wgpu::BindGroupEntry { binding: 3, resource: view(folder_mask) },
                                wgpu::BindGroupEntry { binding: 4, resource: view(&storage) },
                                wgpu::BindGroupEntry { binding: 5, resource: list.as_entire_binding() },
                                wgpu::BindGroupEntry { binding: 6, resource: view(ids) },
                                wgpu::BindGroupEntry { binding: 7, resource: view(set.padding.as_ref().unwrap_or(&self.no_padding)) },
                            ],
                        })
                    })
                    .collect()
            }
            _ => Vec::new(),
        };

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("composite") });
        if let Some(marks) = &marks {
            // List the marked tiles and the rings round them.
            queue.write_buffer(&tl.info, 8, bytemuck::bytes_of(&ring));
            let lists = std::iter::once((&tl.dirty, &tl.dirty_args, &tl.info)).chain(grown.iter().map(|(_, g)| (&g.list, &g.args, &g.info)));
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tile list"), timestamp_writes: None });
            pass.set_pipeline(&self.compact);
            for (list, args, info) in lists {
                queue.write_buffer(args, 0, bytemuck::cast_slice(&tl.dirty_reset));
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tile list"),
                    layout: &self.compact.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: marks.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: list.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: args.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: info.as_entire_binding() },
                    ],
                });
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups((tl.tiles_a_side * tl.tiles_a_side).div_ceil(64), 1, 1);
            }
        }
        let timer = crate::stats::timestamps("Compositing layers");
        // What the accumulators hold after the step before the one that is `onto` steps in: the stack so far.
        let accum_textures = |onto: usize| -> Vec<&wgpu::Texture> {
            let p = (onto + 1) % 2;
            let mut t = vec![accum[p].0.texture(), accum[p].1.texture()];
            if let Some(x) = accum_extras {
                t.extend([x[p].0.texture(), x[p].1.texture(), x[p].2.texture(), x[p].3.texture()]);
            }
            t
        };
        let copy_stack = |enc: &mut wgpu::CommandEncoder, from: &[&wgpu::Texture], to: &[&wgpu::Texture]| {
            let extent = wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 };
            for (from, to) in from.iter().zip(to) {
                enc.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), extent);
            }
        };
        if snap_take.is_some() || resume.is_some_and(|(_, from_snap)| from_snap) {
            self.snaps.entry(size).or_insert_with(|| {
                let mut t = vec![layer_texture(device, "stack kept colour", ACCUM_FORMAT, size), layer_texture(device, "stack kept material", ACCUM_FORMAT, size)];
                if accum_extras.is_some() {
                    t.extend(["alpha", "effects", "anisotropy", "transmission"].map(|l| layer_texture(device, &format!("stack kept {l}"), ACCUM_EXTRAS_FORMAT, size)));
                }
                t
            });
        }
        let snap = self.snaps.get(&size).map(|t| t.iter().collect::<Vec<_>>());
        // The kept stack goes back under the steps blended again, or this composite's own is kept.
        if let (Some((at, true)), Some(snap)) = (resume, &snap) {
            copy_stack(&mut enc, snap, &accum_textures(main_before[at]));
        }
        if let (Some(at), Some(snap)) = (snap_take.filter(|&at| at == start), &snap) {
            copy_stack(&mut enc, &accum_textures(main_before[at]), snap);
        }
        // The pass is cut in two where the stack is copied.
        let cut = snap_take.filter(|&at| at > start).map(|at| at - start);
        // Painting the top of the stack: everything under it is as it was.
        let from = if only_top { groups.len() - 1 } else { 0 };
        let blend_steps = |pass: &mut wgpu::ComputePass, range: std::ops::Range<usize>| {
            for (g, args) in &groups[range] {
                match g {
                    Pass::Blend(bg, laid) => {
                        pass.set_pipeline(if *laid { &self.blend_lazy } else { &self.blend });
                        pass.set_bind_group(0, bg, &[]);
                    }
                    Pass::Filter(across, apply) => {
                        if let Some((across, below)) = across {
                            pass.set_pipeline(&self.filter_across);
                            pass.set_bind_group(0, across, &[]);
                            pass.dispatch_workgroups_indirect(below, 0);
                        }
                        pass.set_pipeline(&self.filter_apply);
                        pass.set_bind_group(0, apply, &[]);
                    }
                }
                pass.dispatch_workgroups_indirect(args, 0);
            }
        };
        let maps_from_stack = |pass: &mut wgpu::ComputePass| {
            pass.set_pipeline(&self.resolve);
            pass.set_bind_group(0, &resolve_group, &[]);
            pass.dispatch_workgroups_indirect(args, 0);
            pass.set_pipeline(&self.live_step);
            for bg in &live_groups {
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups_indirect(args, 0);
            }
            for (kind, bgs, level) in &out.mip_passes {
                pass.set_pipeline(&self.mips[*kind]);
                pass.set_bind_group(0, &bgs[marks.is_some() as usize], &[]);
                pass.dispatch_workgroups_indirect(args, *level as u64 * 12);
            }
        };
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("composite"),
                timestamp_writes: timer.as_ref().map(|t| t.compute_part(true, cut.is_none())),
            });
            blend_steps(&mut pass, from..cut.unwrap_or(groups.len()));
            if cut.is_none() {
                maps_from_stack(&mut pass);
            }
        }
        if let (Some(cut), Some(at), Some(snap)) = (cut, snap_take, &snap) {
            copy_stack(&mut enc, &accum_textures(main_before[at]), snap);
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("composite, the rest"),
                timestamp_writes: timer.as_ref().map(|t| t.compute_part(false, true)),
            });
            blend_steps(&mut pass, cut..groups.len());
            maps_from_stack(&mut pass);
        }
        // The marks are read until the maps are made: clear them for next time.
        if let Some(marks) = &marks {
            enc.clear_buffer(marks, 0, None);
        }
        queue.submit([enc.finish()]);

        // The stack under the top step is still whole in the other accumulator: note whose.
        let kept = Kept { set: set as *const TextureSet as usize, steps: steps.len(), layer: top_layer, extras: stack_extras, trans: set.transmissive, whole: marks.is_none() || !patchy, sigs, main, snap: snap_now };
        drop(steps);
        self.kept.insert(size, kept);
        set.composited = Some(set.layers.clone());
        set.dirty = false;
        set.touched_from = usize::MAX;
        set.painted = None;
        true
    }
}

/// 2x2 box downsample into the next mip level. sRGB colour averages in linear light and
/// normals are renormalised.
fn mip_shader(format: &str, mode: &str) -> String {
    let (decode, encode) = match mode {
        "srgb" => (
            "vec4<f32>(select(pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4)), c.rgb / 12.92, c.rgb <= vec3<f32>(0.04045)), c.a)",
            "vec4<f32>(select(1.055 * pow(s.rgb, vec3<f32>(1.0 / 2.4)) - 0.055, s.rgb * 12.92, s.rgb <= vec3<f32>(0.0031308)), s.a)",
        ),
        // Alpha is island coverage (see the resolve pass), averaged like the rest.
        "normal" => ("c", "vec4<f32>(normalize(s.xyz * 2.0 - vec3<f32>(1.0)) * 0.5 + vec3<f32>(0.5), s.a)"),
        _ => ("c", "s"),
    };
    format!(
        r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<{format}, write>;
// The tiles to work on (as the composite's); how many texels a tile is at this level (at least
// one: past level 8 several tiles share a texel), and the level.
@group(0) @binding(2) var<storage, read> work_tiles: array<u32>;
@group(0) @binding(3) var<uniform> extent: vec4<u32>;

fn load(p: vec2<u32>, sd: vec2<u32>) -> vec4<f32> {{
    let c = textureLoad(src, vec2<i32>(min(p, sd - vec2<u32>(1u))), 0);
    return {decode};
}}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {{
    let e = extent.x;
    if (g.x >= e || g.y >= e) {{
        return;
    }}
    let t = work_tiles[g.z];
    let at = ((vec2<u32>(t & 0xffffu, t >> 16u) * 256u) >> vec2<u32>(extent.y)) + g.xy;
    let d = textureDimensions(dst);
    if (at.x >= d.x || at.y >= d.y) {{
        return;
    }}
    let sd = textureDimensions(src);
    let b = at * 2u;
    let s = (load(b, sd) + load(b + vec2<u32>(1u, 0u), sd) + load(b + vec2<u32>(0u, 1u), sd) + load(b + vec2<u32>(1u, 1u), sd)) * 0.25;
    textureStore(dst, vec2<i32>(at), {encode});
}}
"#
    )
}

// ---------------------------------------------------------------- tiled undo snapshots

/// Copies of some tiles of a paint layer, taken before a change so it can be undone.
pub struct TileSnapshot {
    /// The textures the tiles belong to, with bytes per texel.
    targets: Vec<(wgpu::Texture, u32)>,
    tiles: Vec<[u32; 2]>,
    /// Where the saved texels are: in video memory for a frame or two, on their way out, then
    /// in main memory.
    saved: Saved,
    /// Where each target's tiles start in the saved bytes, and how long they run. Each starts
    /// on a multiple of the biggest tile, so no tile crosses the edge of a buffer.
    sections: Vec<(u64, u64)>,
    /// Bytes of texels saved, with the gaps between sections, before packing.
    raw: u64,
}

/// The biggest tile there is (256 square, 8 bytes a texel), which every section starts on a
/// multiple of; the buffers saved tiles go through are multiples of it.
const TILE_ALIGN: u64 = (TILE * TILE * 8) as u64;
/// Video memory for saved tiles comes in buffers this big, under any GPU's biggest buffer.
const GPU_CHUNK: u64 = 64 << 20;

/// Undo keeps its tiles in main memory, packed, so a long session's history takes no video
/// memory. A stroke's tiles are first copied into video memory (quick to make room for), then,
/// once there's a buffer the CPU can read (slow to make, about 0.1 ms a megabyte, so made on a
/// worker and kept for the next stroke), into that, and read and packed on a worker. Until
/// they're packed the step can still be undone, straight from whichever buffer they're in.
enum Saved {
    /// In video memory, waiting for buffers the CPU can read (coming from a worker).
    Gpu { chunks: Vec<wgpu::Buffer>, host: Option<std::sync::mpsc::Receiver<Vec<wgpu::Buffer>>> },
    /// Copied into `chunks` (one after another), waiting for the GPU to finish: how many have.
    Reading { pool: Pool, chunks: Vec<wgpu::Buffer>, ready: std::sync::Arc<std::sync::atomic::AtomicUsize> },
    /// Being packed on a worker.
    Packing(std::sync::mpsc::Receiver<Vec<Vec<u8>>>),
    /// Each target's tiles, packed.
    Packed(Vec<Vec<u8>>),
}

/// A buffer `chunk` bytes a piece holding byte `at`, and where in it.
fn in_chunk(at: u64, chunk: u64) -> (usize, u64) {
    ((at / chunk) as usize, at % chunk)
}

impl TileSnapshot {
    /// Save `tiles` (tile coordinates, not texels) of `targets`.
    #[cfg(test)]
    pub fn capture(device: &wgpu::Device, queue: &wgpu::Queue, targets: Vec<(wgpu::Texture, u32)>, tiles: Vec<[u32; 2]>) -> Self {
        let sources: Vec<wgpu::Texture> = targets.iter().map(|(t, _)| t.clone()).collect();
        let from = tiles.clone();
        Self::capture_from(device, queue, &sources.iter().collect::<Vec<_>>(), targets, tiles, &from)
    }

    /// Save `tiles` of `sources` as the earlier state of `targets` (same formats, one each).
    /// Strokes use this to save the copy they took before painting.
    /// `from` says where in `sources` each tile is (tile coordinates), one for each of `tiles`:
    /// a stroke keeps its copy packed.
    pub fn capture_from(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sources: &[&wgpu::Texture],
        targets: Vec<(wgpu::Texture, u32)>,
        tiles: Vec<[u32; 2]>,
        from: &[[u32; 2]],
    ) -> Self {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tile capture") });
        let snap = Self::encode_capture(device, &mut enc, sources, targets, tiles, Some(from));
        queue.submit([enc.finish()]);
        snap
    }

    fn encode_capture(
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        sources: &[&wgpu::Texture],
        targets: Vec<(wgpu::Texture, u32)>,
        tiles: Vec<[u32; 2]>,
        from: Option<&[[u32; 2]]>,
    ) -> Self {
        let from = from.unwrap_or(&tiles);
        debug_assert_eq!(from.len(), tiles.len());
        let mut sections = Vec::with_capacity(targets.len());
        let mut raw = 0;
        for (_, bpp) in &targets {
            let len = (TILE * TILE * bpp) as u64 * tiles.len() as u64;
            sections.push((raw, len));
            raw = (raw + len).div_ceil(TILE_ALIGN) * TILE_ALIGN;
        }
        let raw = raw.max(4);
        let chunks: Vec<wgpu::Buffer> = (0..raw.div_ceil(GPU_CHUNK))
            .map(|k| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("undo tiles"),
                    size: (raw - k * GPU_CHUNK).min(GPU_CHUNK),
                    usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        for ((tex, (_, bpp)), (start, _)) in sources.iter().zip(&targets).zip(&sections) {
            let tile_bytes = (TILE * TILE * bpp) as u64;
            for (k, t) in from.iter().enumerate() {
                let (c, at) = in_chunk(start + k as u64 * tile_bytes, GPU_CHUNK);
                enc.copy_texture_to_buffer(tile_copy(tex, *t), tile_buffer(&chunks[c], at, *bpp), tile_extent());
            }
        }
        Self { targets, tiles, saved: Saved::Gpu { chunks, host: None }, sections, raw }
    }

    /// Move along: get buffers the CPU can read (kept, or made on a worker), copy the tiles
    /// into them, hand them to a worker to pack once the GPU's done, and take them packed.
    /// Cheap; call it every frame.
    pub fn settle(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let raw = self.raw;
        match &mut self.saved {
            Saved::Gpu { chunks: gpu, host } => {
                let n = raw.div_ceil(READBACK_CHUNK) as usize;
                let pool = READBACK_POOL.with(Pool::clone);
                let chunks = match host {
                    Some(rx) => match rx.try_recv() {
                        Ok(chunks) => chunks,
                        Err(std::sync::mpsc::TryRecvError::Empty) => return,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            *host = None;
                            return;
                        }
                    },
                    None => {
                        // Kept ones, and a worker makes the rest a chunk at a time (making one
                        // holds up the GPU's queue for the moment it takes).
                        let mut chunks = pool
                            .lock()
                            .map(|mut kept| {
                                let k = kept.len().saturating_sub(n);
                                kept.split_off(k)
                            })
                            .unwrap_or_default();
                        if chunks.len() < n {
                            let (tx, rx) = std::sync::mpsc::channel();
                            let device = device.clone();
                            std::thread::spawn(move || {
                                while chunks.len() < n {
                                    chunks.push(new_readback_chunk(&device));
                                }
                                let _ = tx.send(chunks);
                            });
                            *host = Some(rx);
                            return;
                        }
                        chunks
                    }
                };
                let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("undo tiles out") });
                for (i, chunk) in chunks.iter().enumerate() {
                    let at = i as u64 * READBACK_CHUNK;
                    let (c, from) = in_chunk(at, GPU_CHUNK);
                    enc.copy_buffer_to_buffer(&gpu[c], from, chunk, 0, (raw - at).min(READBACK_CHUNK));
                }
                queue.submit([enc.finish()]);
                let ready = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
                for (i, chunk) in chunks.iter().enumerate() {
                    let at = i as u64 * READBACK_CHUNK;
                    let ready = ready.clone();
                    chunk.slice(..(raw - at).min(READBACK_CHUNK)).map_async(wgpu::MapMode::Read, move |r| match r {
                        Ok(()) => {
                            ready.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        }
                        Err(e) => log::error!("reading undo tiles back failed: {e}"),
                    });
                }
                self.saved = Saved::Reading { pool, chunks, ready };
            }
            Saved::Reading { pool, chunks, ready } if ready.load(std::sync::atomic::Ordering::Acquire) == chunks.len() => {
                let (pool, chunks) = (pool.clone(), chunks.clone());
                let sections = self.sections.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let data = read_chunks(&pool, chunks, raw);
                    let packed = sections.iter().map(|&(at, len)| lz4_flex::compress_prepend_size(&data[at as usize..(at + len) as usize])).collect();
                    let _ = tx.send(packed);
                });
                self.saved = Saved::Packing(rx);
            }
            Saved::Packing(rx) => {
                if let Ok(packed) = rx.try_recv() {
                    self.saved = Saved::Packed(packed);
                }
            }
            _ => {}
        }
    }

    /// Where the tiles are now, to copy back from: buffers on the GPU (`Ok`), or the saved
    /// bytes, gaps and all (waiting for the GPU or the worker if they're on their way).
    fn take(self, device: &wgpu::Device) -> Result<Vec<wgpu::Buffer>, Vec<u8>> {
        let raw = self.raw;
        let packed = match self.saved {
            Saved::Gpu { chunks, .. } => return Ok(chunks),
            Saved::Reading { pool, chunks, ready } => {
                while ready.load(std::sync::atomic::Ordering::Acquire) < chunks.len() {
                    if let Err(e) = device.poll(wgpu::PollType::wait_indefinitely()) {
                        log::error!("waiting for undo tiles failed: {e}");
                        return Err(vec![0; raw as usize]);
                    }
                }
                return Err(read_chunks(&pool, chunks, raw));
            }
            Saved::Packing(rx) => rx.recv().unwrap_or_default(),
            Saved::Packed(p) => p,
        };
        let mut out = vec![0u8; raw as usize];
        for (i, &(at, len)) in self.sections.iter().enumerate() {
            match packed.get(i).map(|p| lz4_flex::decompress_size_prepended(p)) {
                Some(Ok(d)) if d.len() as u64 == len => out[at as usize..(at + len) as usize].copy_from_slice(&d),
                _ => log::error!("unpacking undo tiles failed"),
            }
        }
        Err(out)
    }

    /// Put the saved tiles back, and return a snapshot of what they replaced (for redo).
    pub fn restore(self, device: &wgpu::Device, queue: &wgpu::Queue) -> TileSnapshot {
        before_write(device, queue, &self.targets.iter().map(|(t, _)| t).collect::<Vec<_>>());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tile restore") });
        let targets = self.targets.clone();
        let tiles = self.tiles.clone();
        let sections = self.sections.clone();
        let sources: Vec<wgpu::Texture> = targets.iter().map(|(t, _)| t.clone()).collect();
        let current = Self::encode_capture(device, &mut enc, &sources.iter().collect::<Vec<_>>(), targets.clone(), tiles.clone(), None);
        // Copied in after the capture above, in the same submit.
        let from = match self.take(device) {
            Ok(chunks) => chunks,
            Err(bytes) => bytes
                .chunks(GPU_CHUNK as usize)
                .map(|part| {
                    let staging = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("undo tiles back"),
                        size: part.len() as u64,
                        usage: wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: true,
                    });
                    if let Ok(mut view) = staging.slice(..).get_mapped_range_mut() {
                        view.slice(..part.len()).copy_from_slice(part);
                    }
                    staging.unmap();
                    staging
                })
                .collect(),
        };
        for ((tex, bpp), (start, _)) in targets.iter().zip(&sections) {
            let tile_bytes = (TILE * TILE * bpp) as u64;
            for (k, t) in tiles.iter().enumerate() {
                let (c, at) = in_chunk(start + k as u64 * tile_bytes, GPU_CHUNK);
                enc.copy_buffer_to_texture(tile_buffer(&from[c], at, *bpp), tile_copy(tex, *t), tile_extent());
            }
        }
        queue.submit([enc.finish()]);
        current
    }

    /// Main memory the step keeps (or will, once packed: until then, its full size).
    pub fn bytes(&self) -> u64 {
        match &self.saved {
            Saved::Packed(p) => p.iter().map(|b| b.len() as u64).sum(),
            _ => self.raw,
        }
    }
}

/// A copy a save has yet to make of one of the work's textures (see [`before_write`]).
pub struct DeferredCopy {
    pub texture: wgpu::Texture,
    pub bytes: u64,
    pub encode: Box<dyn FnOnce(&mut wgpu::CommandEncoder)>,
}

thread_local! {
    /// Copies a save makes a few at a time over several frames, rather than holding the GPU up
    /// for one long one (2 GB, about 90 ms, for a 4K project with 8 layers).
    static DEFERRED_COPIES: std::cell::RefCell<Vec<DeferredCopy>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Queue copies to make later, with [`copy_deferred`] (or at once, before anything changes
/// their textures: [`before_write`]).
pub fn defer_copies(copies: Vec<DeferredCopy>) {
    DEFERRED_COPIES.with(|d| d.borrow_mut().extend(copies));
}

/// Make deferred copies, up to about `budget` bytes of them. Returns how many are left.
pub fn copy_deferred(device: &wgpu::Device, queue: &wgpu::Queue, budget: u64) -> usize {
    let now: Vec<DeferredCopy> = DEFERRED_COPIES.with(|d| {
        let mut d = d.borrow_mut();
        let mut spent = 0;
        let mut n = 0;
        while n < d.len() && (n == 0 || spent + d[n].bytes <= budget) {
            spent += d[n].bytes;
            n += 1;
        }
        d.drain(..n).collect()
    });
    if !now.is_empty() {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("deferred copies") });
        for c in now {
            (c.encode)(&mut enc);
        }
        queue.submit([enc.finish()]);
    }
    DEFERRED_COPIES.with(|d| d.borrow().len())
}

/// About to change `textures`: make any copy still waiting for them first, so a save gets the
/// work as it was when it started.
pub fn before_write(device: &wgpu::Device, queue: &wgpu::Queue, textures: &[&wgpu::Texture]) {
    let now: Vec<DeferredCopy> = DEFERRED_COPIES.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_empty() {
            return Vec::new();
        }
        let (now, later) = std::mem::take(&mut *d).into_iter().partition(|c| textures.contains(&&c.texture));
        *d = later;
        now
    });
    if !now.is_empty() {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("copies before a change") });
        for c in now {
            (c.encode)(&mut enc);
        }
        queue.submit([enc.finish()]);
    }
}

/// Buffers the CPU can read undo tiles back through, kept for the next stroke: making one
/// costs about 0.1 ms a megabyte (15 ms for a big stroke at 4K), reusing one nothing. They
/// live in main memory. One pool for the thread that paints (and so for its device); the
/// workers that pack the tiles hand the buffers back to it.
type Pool = std::sync::Arc<std::sync::Mutex<Vec<wgpu::Buffer>>>;

thread_local! {
    static READBACK_POOL: Pool = Pool::default();
}

/// The most the pool keeps.
const READBACK_POOL_BYTES: u64 = 128 << 20;

/// Readback buffers come in chunks this big, so making one never holds the GPU's queue up for
/// long, and any kept one does for any stroke.
const READBACK_CHUNK: u64 = 8 << 20;

/// A new readback chunk. Slow: made on a worker.
fn new_readback_chunk(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("undo tiles"),
        size: READBACK_CHUNK,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The first `raw` bytes of mapped `chunks`, which then go back to the pool.
fn read_chunks(pool: &Pool, chunks: Vec<wgpu::Buffer>, raw: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw as usize);
    for (i, chunk) in chunks.into_iter().enumerate() {
        let n = (raw - i as u64 * READBACK_CHUNK).min(READBACK_CHUNK);
        match chunk.slice(..n).get_mapped_range() {
            Ok(data) => out.extend_from_slice(&data),
            Err(e) => {
                log::error!("reading undo tiles back failed: {e}");
                out.resize(out.len() + n as usize, 0);
            }
        }
        chunk.unmap();
        give_back(pool, chunk);
    }
    out
}

/// Keep an unmapped readback chunk for another stroke, unless the pool is full.
fn give_back(pool: &Pool, chunk: wgpu::Buffer) {
    if let Ok(mut kept) = pool.lock()
        && (kept.len() as u64) * READBACK_CHUNK < READBACK_POOL_BYTES
    {
        kept.push(chunk);
    }
}

/// Every tile touched by the texel rectangle `min..max` (exclusive), clamped to the set.
#[cfg(test)]
pub fn tiles_in_rect(min: [u32; 2], max: [u32; 2]) -> Vec<[u32; 2]> {
    let n = size() / TILE;
    let (x0, y0) = ((min[0] / TILE).min(n), (min[1] / TILE).min(n));
    let (x1, y1) = (max[0].div_ceil(TILE).min(n), max[1].div_ceil(TILE).min(n));
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| [x, y])).collect()
}

fn tile_copy(tex: &wgpu::Texture, t: [u32; 2]) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo {
        texture: tex,
        mip_level: 0,
        origin: wgpu::Origin3d { x: t[0] * TILE, y: t[1] * TILE, z: 0 },
        aspect: wgpu::TextureAspect::All,
    }
}

fn tile_buffer(buffer: &wgpu::Buffer, offset: u64, bpp: u32) -> wgpu::TexelCopyBufferInfo<'_> {
    wgpu::TexelCopyBufferInfo {
        buffer,
        layout: wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(TILE * bpp), rows_per_image: Some(TILE) },
    }
}

fn tile_extent() -> wgpu::Extent3d {
    wgpu::Extent3d { width: TILE, height: TILE, depth_or_array_layers: 1 }
}

// ---------------------------------------------------------------- helpers

fn view(v: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(v)
}

fn layer_texture(device: &wgpu::Device, label: &str, format: wgpu::TextureFormat, size: u32) -> wgpu::Texture {
    // One-channel masks are only drawn into and read, never stored to from a compute pass
    // (which 8-bit red can't be).
    let storage = if format == MASK_FORMAT || format == ISLAND_FORMAT { wgpu::TextureUsages::empty() } else { wgpu::TextureUsages::STORAGE_BINDING };
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | storage | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

pub(crate) fn write_full(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &[u8], bpp: u32) {
    let size = texture.size();
    queue.write_texture(
        texture.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * bpp), rows_per_image: Some(size.height) },
        size,
    );
}

/// Read one texel of mip 0 back as bytes.
pub fn read_texel(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, x: u32, y: u32, bpp: u32) -> Vec<u8> {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) } },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    buffer.slice(..).get_mapped_range().expect("mapped")[..bpp as usize].to_vec()
}

/// Read a whole mip level back as tightly packed rows. Returns its width (the maps are square).
pub fn read_level(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, level: u32, bpp: u32) -> (u32, Vec<u8>) {
    let size = (tex.width() >> level).max(1);
    (size, read_levels(device, queue, &[tex], level, bpp).pop().expect("one asked"))
}

/// [`read_level`] of several square textures the same `bpp`, copied together and waited for
/// once.
pub fn read_levels(device: &wgpu::Device, queue: &wgpu::Queue, textures: &[&wgpu::Texture], level: u32, bpp: u32) -> Vec<Vec<u8>> {
    let mut enc = device.create_command_encoder(&Default::default());
    let reads: Vec<(u32, u32, wgpu::Buffer)> = textures
        .iter()
        .map(|tex| {
            let size = (tex.width() >> level).max(1);
            let padded = (size * bpp).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("read level"),
                size: padded as u64 * size as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(size) },
                },
                wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            );
            (size, padded, buffer)
        })
        .collect();
    queue.submit([enc.finish()]);
    for (_, _, buffer) in &reads {
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    }
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    reads
        .iter()
        .map(|(size, padded, buffer)| {
            let (row, padded) = ((size * bpp) as usize, *padded as usize);
            let mapped = buffer.slice(..).get_mapped_range().expect("mapped");
            let mut out = Vec::with_capacity(row * *size as usize);
            for y in 0..*size as usize {
                out.extend_from_slice(&mapped[y * padded..y * padded + row]);
            }
            out
        })
        .collect()
}

/// A half float's bits as f32.
pub fn f16_to_f32(lo: u8, hi: u8) -> f32 {
    half::f16::from_le_bytes([lo, hi]).to_f32()
}

pub fn srgb8_to_linear(v: u8) -> f32 {
    let v = v as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

pub fn linear_to_srgb8(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) use super::read_texel;

    pub(crate) fn read_buffer(device: &wgpu::Device, queue: &wgpu::Queue, b: &wgpu::Buffer) -> Vec<u8> {
        let out = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: b.size(), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(b, 0, &out, 0, b.size());
        queue.submit([enc.finish()]);
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        out.slice(..).get_mapped_range().expect("mapped").to_vec()
    }

    pub(crate) fn gpu() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("a GPU adapter");
        let mut desc = wgpu::DeviceDescriptor::default();
        raise_limits(&adapter, &mut desc.required_limits);
        desc.required_features |= crate::live::wanted_features(&adapter);
        crate::live::raise_limits(&adapter, &mut desc.required_limits);
        pollster::block_on(adapter.request_device(&desc)).expect("a GPU device")
    }

    fn fill(colour: Color32) -> Fill {
        Fill { colour, rough: 0.25, metal: 1.0, height: 0.5, channels: Channels::ALL }
    }

    #[test]
    fn transfer_moves_paint_to_new_uvs() {
        use wgpu::util::DeviceExt;
        let (device, queue) = gpu();
        let comp = Compositor::new(&device, &queue);
        // Red on the left half, nothing on the right.
        let layer = Layer::paint(&device, "p", size());
        let half: Vec<u8> = (0..size() * size()).flat_map(|i| if i % size() < size() / 2 { [255, 0, 0, 255] } else { [0; 4] }).collect();
        write_full(&queue, &layer.pixels().unwrap().color, &half, 4);
        // A quad that used to sit on the left half and now sits on the right half.
        let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let pairs: Vec<[f32; 4]> = corners.iter().map(|c| [0.5 + c[0] * 0.5, c[1], c[0] * 0.5, c[1]]).collect();
        let uvs = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&pairs),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[0u32, 1, 2, 0, 2, 3]),
            usage: wgpu::BufferUsages::INDEX,
        });
        let fill = Layer::fill("f", fill(Color32::WHITE));
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), size());
        set.layers = vec![fill.clone(), layer.clone()];
        let moved = comp.transfer(&device, &queue, &set, &uvs, &indices, &[0..6]);
        assert!(moved[0].same(&fill), "fill layers carry over as they are");
        let color = &moved[1].pixels().unwrap().color;
        assert_eq!(read_texel(&device, &queue, color, size() * 3 / 4, size() / 2, 4), vec![255, 0, 0, 255]);
        assert_eq!(read_texel(&device, &queue, color, size() / 4, size() / 2, 4), vec![0; 4]);
        // The old layer still holds the old layout, for undo.
        let old = &layer.pixels().unwrap().color;
        assert_eq!(read_texel(&device, &queue, old, size() / 4, size() / 2, 4), vec![255, 0, 0, 255]);
    }

    #[test]
    fn transfer_by_lookup_fetches_each_texel_from_its_old_uv() {
        let (device, queue) = gpu();
        let comp = Compositor::new(&device, &queue);
        let n = size();
        // Red on the left half, nothing on the right.
        let layer = Layer::paint(&device, "p", n);
        let half: Vec<u8> = (0..n * n).flat_map(|i| if i % n < n / 2 { [255, 0, 0, 255] } else { [0; 4] }).collect();
        write_full(&queue, &layer.pixels().unwrap().color, &half, 4);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
        set.layers = vec![layer.clone()];
        // The right half's texels fetch from the left half; the left half fetches nothing.
        let texels: Vec<u32> = (0..n * n)
            .map(|i| {
                let (x, y) = (i % n, i / n);
                if x < n / 2 { crate::remodel::NONE } else { crate::remodel::encode(glam::Vec2::new((x - n / 2) as f32 + 0.5, y as f32 + 0.5) / n as f32) }
            })
            .collect();
        let lookup = crate::remodel::Lookup { source: 0, size: n, texels, covered: 0, found: 0 };
        let moved = comp.transfer_by_lookup(&device, &queue, &set, &lookup);
        let color = &moved[0].pixels().unwrap().color;
        assert_eq!(read_texel(&device, &queue, color, n * 3 / 4, n / 2, 4), vec![255, 0, 0, 255]);
        assert_eq!(read_texel(&device, &queue, color, n / 4, n / 2, 4), vec![0; 4], "nothing to fetch stays clear");
        let old = &layer.pixels().unwrap().color;
        assert_eq!(read_texel(&device, &queue, old, n / 4, n / 2, 4), vec![255, 0, 0, 255], "the old layer is untouched, for undo");
    }

    /// A set (2048) with black under red paint on its left half.
    fn edge_set(device: &wgpu::Device, queue: &wgpu::Queue, comp: &Compositor) -> TextureSet {
        let n = 2048;
        let mut set = comp.new_set(device, queue, &mesh::Material::named("t"), n);
        let paint = Layer::paint(device, "red", n);
        let half: Vec<u8> = (0..n * n).flat_map(|i| if i % n < n / 2 { [255, 0, 0, 255] } else { [0; 4] }).collect();
        write_full(queue, &paint.pixels().unwrap().color, &half, 4);
        set.layers = vec![Layer::fill("black", fill(Color32::BLACK)), paint];
        set
    }

    fn red_at(device: &wgpu::Device, queue: &wgpu::Queue, set: &TextureSet, x: u32) -> u8 {
        read_texel(device, queue, set.output_textures()[0], x, 1000, 4)[0]
    }

    #[test]
    fn blur_filter_softens_what_is_under_it_and_hides() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = edge_set(&device, &queue, &comp);
        comp.update(&device, &queue, &mut set);
        assert_eq!((red_at(&device, &queue, &set, 1023), red_at(&device, &queue, &set, 1024)), (255, 0), "a hard edge to start with");

        set.layers.push(Layer::filter(Filter::new(FilterKind::Blur)));
        assert!(comp.update(&device, &queue, &mut set));
        let (a, b) = (red_at(&device, &queue, &set, 1023), red_at(&device, &queue, &set, 1024));
        assert!((100..=160).contains(&a) && (95..=155).contains(&b), "the edge blurs: {a} {b}");
        assert_eq!(red_at(&device, &queue, &set, 900), 255, "far from the edge it's as it was");
        assert_eq!(red_at(&device, &queue, &set, 1200), 0);
        // Wider reaches further.
        let near = red_at(&device, &queue, &set, 1034);
        if let LayerKind::Filter(f) = &mut set.layers[2].kind {
            f.radius = 32.0;
        }
        comp.update(&device, &queue, &mut set);
        assert!(red_at(&device, &queue, &set, 1034) > near + 20, "a wider blur reaches further");
        // Only colour: roughness keeps its edge (both layers' roughness is the same here, so
        // check colour is untouched when switched off instead).
        if let LayerKind::Filter(f) = &mut set.layers[2].kind {
            f.channels.colour = false;
        }
        comp.update(&device, &queue, &mut set);
        assert_eq!(red_at(&device, &queue, &set, 1024), 0, "colour switched off leaves colour alone");
        // Hidden, it drops out.
        set.layers[2].visible = false;
        comp.update(&device, &queue, &mut set);
        assert_eq!(red_at(&device, &queue, &set, 1023), 255);
    }

    #[test]
    fn blur_filter_in_a_folder_spreads_paint_out() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = edge_set(&device, &queue, &comp);
        // The red paint and a blur in a folder that blends as one: the paint spreads out over
        // the black, rather than darkening towards nothing at its edge.
        let mut folder = Layer::folder("f");
        folder.blends_alone = true;
        let mut red = set.layers.pop().unwrap();
        red.in_folder = true;
        let mut blur = Layer::filter(Filter::new(FilterKind::Blur));
        blur.in_folder = true;
        set.layers.extend([red, blur, folder]);
        comp.update(&device, &queue, &mut set);
        let px = read_texel(&device, &queue, set.output_textures()[0], 1026, 1000, 4);
        assert!(px[0] > 40 && px[0] < 200, "paint spreads past its edge: {px:?}");
        assert_eq!(px[1], 0, "and stays red, not muddied: {px:?}");
        assert_eq!(red_at(&device, &queue, &set, 900), 255);
    }

    #[test]
    fn sharpen_levels_and_hue_filters() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), 2048);
        let grey = Layer::fill("grey", Fill { colour: Color32::from_gray(128), rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL });
        set.layers = vec![grey];
        // Levels: black at 0.5 takes mid grey down to black; roughness 0.5 too.
        let mut levels = Filter::new(FilterKind::Levels);
        levels.levels = [0.51, 1.0, 1.0];
        set.layers.push(Layer::filter(levels));
        comp.update(&device, &queue, &mut set);
        assert_eq!(read_texel(&device, &queue, set.output_textures()[0], 5, 5, 4)[0], 0);
        let mat = read_texel(&device, &queue, set.output_textures()[1], 5, 5, 8);
        assert!(f16_to_f32(mat[0], mat[1]) < 0.01, "roughness levelled too");
        // At half opacity, half way.
        set.layers[1].opacity = 0.5;
        comp.update(&device, &queue, &mut set);
        let v = read_texel(&device, &queue, set.output_textures()[0], 5, 5, 4)[0];
        assert!((60..=68).contains(&v), "{v}");

        // Hue: red turned a third of the way round is green.
        set.layers = vec![Layer::fill("red", fill(Color32::from_rgb(255, 0, 0)))];
        let mut hue = Filter::new(FilterKind::HueSaturation);
        hue.hsv = [1.0 / 3.0, 1.0, 0.0];
        set.layers.push(Layer::filter(hue));
        comp.update(&device, &queue, &mut set);
        let px = read_texel(&device, &queue, set.output_textures()[0], 5, 5, 4);
        assert!(px[1] > 200 && px[0] < 40 && px[2] < 40, "{px:?}");

        // Sharpen: the edge overshoots on both sides.
        let mut set = edge_set(&device, &queue, &comp);
        set.layers[0] = Layer::fill("grey", fill(Color32::from_gray(64)));
        let mut sharpen = Filter::new(FilterKind::Sharpen);
        sharpen.channels.colour = true;
        set.layers.push(Layer::filter(sharpen));
        comp.update(&device, &queue, &mut set);
        let px = read_texel(&device, &queue, set.output_textures()[0], 1024, 1000, 4);
        assert!(px[0] < 40, "beside the red, the grey side loses red: {px:?}");
        assert_eq!(red_at(&device, &queue, &set, 900), 255);
    }

    #[test]
    fn warp_filter_moves_what_is_under_it() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = edge_set(&device, &queue, &comp);
        let mut warp = Filter::new(FilterKind::Warp);
        warp.amount = 0.0;
        set.layers.push(Layer::filter(warp));
        comp.update(&device, &queue, &mut set);
        let row = |set: &TextureSet| -> Vec<u8> { (0..2048).step_by(1).map(|y| read_texel(&device, &queue, set.output_textures()[0], 1024 - 8, y, 4)[0]).collect() };
        let still = row(&set);
        assert!(still.iter().all(|&r| r == 255), "no push, no change");
        if let LayerKind::Filter(f) = &mut set.layers[2].kind {
            f.amount = 32.0;
        }
        comp.update(&device, &queue, &mut set);
        let moved = row(&set);
        let changed = moved.iter().filter(|&&r| r < 128).count();
        assert!(changed > 50 && changed < 1900, "the edge wobbles: {changed} of 2048 texels along it went black");
    }

    /// Two UV islands meeting down the middle of the set, the left half and the right.
    fn two_islands(device: &wgpu::Device, queue: &wgpu::Queue, comp: &Compositor, set: &mut TextureSet) {
        use wgpu::util::DeviceExt;
        let v = |u: f32, w: f32| mesh::Vertex { pos: [u, w, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(0.0, 0.0), v(0.5, 0.0), v(0.5, 1.0), v(0.0, 1.0), v(0.5, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.5, 1.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let init = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        let vb = init(bytemuck::cast_slice(&verts), wgpu::BufferUsages::VERTEX);
        let ids = init(bytemuck::cast_slice(&[1u32, 1, 1, 1, 2, 2, 2, 2]), wgpu::BufferUsages::VERTEX);
        let ib = init(bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX);
        comp.set_islands(device, queue, set, &vb, &ids, &ib, &[0..12], false);
    }

    #[test]
    fn filters_keep_to_their_own_island() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = edge_set(&device, &queue, &comp);
        two_islands(&device, &queue, &comp, &mut set);
        set.layers.push(Layer::filter(Filter::new(FilterKind::Blur)));
        comp.update(&device, &queue, &mut set);
        assert_eq!((red_at(&device, &queue, &set, 1023), red_at(&device, &queue, &set, 1024)), (255, 0), "a blur doesn't cross the seam");

        set.layers.pop();
        let mut warp = Filter::new(FilterKind::Warp);
        warp.amount = 32.0;
        set.layers.push(Layer::filter(warp));
        comp.update(&device, &queue, &mut set);
        let column = |x| (0..2048).map(|y| read_texel(&device, &queue, set.output_textures()[0], x, y, 4)[0]).collect::<Vec<u8>>();
        assert!(column(1023 - 8).iter().all(|&r| r == 255), "the red island keeps its red");
        assert!(column(1024 + 8).iter().all(|&r| r == 0), "the black island keeps its black");
    }

    #[test]
    fn warp_moves_paint_and_leaves_masks_be() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let n = 2048;
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
        // Blue and green stripes across the texture, shown only on the left half by a mask,
        // over white.
        let mut paint = Layer::paint(&device, "stripes", n);
        let px: Vec<u8> = (0..n * n).flat_map(|i| if (i / n) % 64 < 32 { [0, 0, 255, 255] } else { [0, 255, 0, 255] }).collect();
        write_full(&queue, &paint.pixels().unwrap().color, &px, 4);
        let half: Vec<u8> = (0..n * n).map(|i| if i % n < n / 2 { 255 } else { 0 }).collect();
        paint.mask = Some(Rc::new(Mask::upload_grey(&device, &queue, n, &half)));
        let mut warp = Filter::new(FilterKind::Warp);
        warp.amount = 32.0;
        set.layers = vec![Layer::fill("white", fill(Color32::WHITE)), paint, Layer::filter(warp)];
        comp.update(&device, &queue, &mut set);
        let column = |set: &TextureSet, x| (0..n).map(|y| read_texel(&device, &queue, set.output_textures()[0], x, y, 4)).collect::<Vec<_>>();
        let white = |t: &Vec<u8>| t[0] > 200 && t[1] > 200 && t[2] > 200;
        assert!(column(&set, n / 2 + 4).iter().all(white), "right of the mask's edge stays white");
        assert!(!column(&set, n / 2 - 4).iter().any(white), "left of it stays painted");
        let stripes = column(&set, 600);
        let moved = (0..n as usize).filter(|&y| (stripes[y][2] > 128) != ((y as u32 / 32) % 2 == 0)).count();
        assert!(moved > 100, "the stripes wobble: {moved} texels moved");

        if let LayerKind::Filter(f) = &mut set.layers[2].kind {
            f.masks_too = true;
        }
        comp.update(&device, &queue, &mut set);
        let right = column(&set, n / 2 + 4);
        assert!(right.iter().any(|t| !white(t)), "with the masks too, the edge wobbles");
    }

    /// A dent painted under a layer whose mask follows the paint: the layer shows round the
    /// dent's rim (or in it, for hollows), and nowhere on the flat.
    #[test]
    fn mask_follows_a_painted_dent() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let n = 2048;
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
        // A square dent from 800 to 1200, its walls a ramp `soft` texels wide.
        let dent = |soft: f32| {
            let mut l = Layer::fill("dent", Fill { height: 0.25, channels: Channels { colour: false, rough: false, metal: false, height: true }, ..fill(Color32::WHITE) });
            let inside = |v: u32| ((v as f32 - 800.0).min(1200.0 - v as f32) / soft.max(1.0) + 0.5).clamp(0.0, 1.0);
            let grey: Vec<u8> = (0..n * n).map(|i| (inside(i % n).min(inside(i / n)) * 255.0).round() as u8).collect();
            l.mask = Some(Rc::new(Mask::upload_grey(&device, &queue, n, &grey)));
            l
        };
        let mut wear = Layer::fill("wear", fill(Color32::BLACK));
        wear.follows = Some(Follows::default());
        let row = |set: &TextureSet| (760..860).map(|x| read_texel(&device, &queue, set.output_textures()[0], x, 1000, 4)[0]).collect::<Vec<_>>();
        for soft in [1.0, 24.0] {
            for shape in [FollowShape::Edges, FollowShape::Hollows] {
                wear.follows = Some(Follows { shape, ..Follows::default() });
                set.layers = vec![Layer::fill("white", fill(Color32::WHITE)), dent(soft), wear.clone()];
                comp.update(&device, &queue, &mut set);
                let r = row(&set);
                let shown: Vec<usize> = (0..r.len()).filter(|&i| r[i] < 128).map(|i| i + 760).collect();
                eprintln!("soft {soft} {shape:?}: {shown:?}");
                assert!(r[0] > 200 && r[99] > 200, "nothing on the flat or the dent's floor: {r:?}");
                let (lo, hi) = if shape == FollowShape::Edges { (785, 800) } else { (800, 815) };
                assert!(shown.iter().any(|&x| x >= lo && x <= hi + soft as usize), "{shape:?} round x = 200 with walls {soft} wide: {shown:?}");
            }
        }
    }

    /// What a mask following the paint costs a whole composite at 4K. Run with --ignored.
    #[test]
    #[ignore]
    fn mask_follows_cost() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let n = 4096;
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
        let mut time = |set: &mut TextureSet| {
            let mut best = f64::MAX;
            for _ in 0..8 {
                set.touch();
                let t = std::time::Instant::now();
                comp.update(&device, &queue, set);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            }
            best
        };
        set.layers = vec![Layer::fill("base", fill(Color32::WHITE)), Layer::fill("wear", fill(Color32::BLACK))];
        let plain = time(&mut set);
        set.layers[1].follows = Some(Follows::default());
        let follows = time(&mut set);
        eprintln!("4K composite: {plain:.2} ms plain, {follows:.2} ms with a mask following the paint");
    }

    /// The practice barrel's rims are thin islands of their own: a strong warp over a blue body
    /// mustn't put any blue on them.
    #[test]
    fn warp_keeps_the_barrel_body_off_its_rims() {
        use wgpu::util::DeviceExt;
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let m = mesh::load(std::path::Path::new("assets/practice/barrel.glb")).unwrap();
        let n = 2048u32;
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
        let init = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        let vb = init(bytemuck::cast_slice(&m.vertices), wgpu::BufferUsages::VERTEX);
        let ids = init(bytemuck::cast_slice(&m.uv_island_of_vertices()), wgpu::BufferUsages::VERTEX);
        let ib = init(bytemuck::cast_slice(&m.indices), wgpu::BufferUsages::INDEX);
        comp.set_islands(&device, &queue, &mut set, &vb, &ids, &ib, &[0..m.indices.len() as u32], false);
        // Blue on the body's three strips, white on everything else.
        let paint = Layer::paint(&device, "blue body", n);
        let px: Vec<u8> = (0..n * n).flat_map(|i| if (i % n) < n * 430 / 1000 { [0, 0, 255, 255] } else { [255, 255, 255, 255] }).collect();
        write_full(&queue, &paint.pixels().unwrap().color, &px, 4);
        let mut warp = Filter::new(FilterKind::Warp);
        (warp.amount, warp.scale) = (84.0, 13.0);
        set.layers = vec![paint, Layer::filter(warp)];
        comp.update(&device, &queue, &mut set);
        let (w, out) = read_level(&device, &queue, set.output_textures()[0], 0, 4);
        let mut bad = 0;
        for y in 0..w {
            for x in w * 440 / 1000..w * 620 / 1000 {
                let t = &out[((y * w + x) * 4) as usize..][..4];
                if t[2] > 200 && t[0] < 100 { bad += 1; }
            }
        }
        assert_eq!(bad, 0, "blue texels on the rims");
    }

    /// How long a composite takes with each filter on top of a few layers, at 2K and 4K.
    #[test]
    #[ignore = "timing; run by hand"]
    fn filter_timing() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        for n in [2048, 4096] {
            let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
            set.layers = vec![Layer::fill("a", fill(Color32::GRAY)), Layer::paint(&device, "b", n), Layer::paint(&device, "c", n)];
            if std::env::var_os("UMBER_NO_ISLANDS").is_none() {
                two_islands(&device, &queue, &comp, &mut set);
            }
            let mut time = |set: &mut TextureSet, what: &str| {
                let mut best = std::time::Duration::MAX;
                for _ in 0..8 {
                    set.touch();
                    let t0 = std::time::Instant::now();
                    comp.update(&device, &queue, set);
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    best = best.min(t0.elapsed());
                }
                eprintln!("{n}: {what}: {best:?}");
            };
            time(&mut set, "no filter");
            for (kind, radius) in [(FilterKind::Blur, 8.0), (FilterKind::Blur, 64.0), (FilterKind::Sharpen, 2.0), (FilterKind::Levels, 0.0), (FilterKind::Warp, 0.0)] {
                set.layers.truncate(3);
                set.layers.push(Layer::filter(Filter { radius, ..Filter::new(kind) }));
                time(&mut set, &format!("{} {radius}", kind.name()));
            }
            // A stroke's frame, one tile in the middle painted on "b", under each filter.
            let tiles = (n / TILE) as usize;
            let marks = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (tiles * tiles * 4) as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let mut flags = vec![0u32; tiles * tiles];
            flags[tiles / 2 * tiles + tiles / 2] = 1;
            for (kind, radius) in [(None, 0.0), (Some(FilterKind::Blur), 8.0), (Some(FilterKind::Blur), 64.0), (Some(FilterKind::Sharpen), 2.0), (Some(FilterKind::Warp), 0.0)] {
                set.layers.truncate(3);
                if let Some(kind) = kind {
                    set.layers.push(Layer::filter(Filter { radius, ..Filter::new(kind) }));
                }
                set.touch();
                comp.update(&device, &queue, &mut set);
                let mut best = std::time::Duration::MAX;
                for _ in 0..8 {
                    queue.write_buffer(&marks, 0, bytemuck::cast_slice(&flags));
                    set.paint_touch(1);
                    comp.painting = Some((n, marks.clone()));
                    let t0 = std::time::Instant::now();
                    comp.update(&device, &queue, &mut set);
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    best = best.min(t0.elapsed());
                }
                comp.painting = None;
                eprintln!("{n}: stroke under {}: {best:?} (tiles {}, ring {})", kind.map_or("nothing".into(), |k| format!("{} {radius}", k.name())), comp.only_tiles, comp.tile_ring);
            }
        }
    }

    #[test]
    fn fill_layers_blend() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        set.layers = vec![Layer::fill("a", fill(Color32::from_rgb(200, 100, 50)))];
        assert!(comp.update(&device, &queue, &mut set));
        assert!(!comp.update(&device, &queue, &mut set), "unchanged stack recomposites");
        let color = set.output_textures()[0].clone();
        assert_eq!(read_texel(&device, &queue, &color, 10, 10, 4), vec![200, 100, 50, 0]);

        // Multiply by mid grey at half opacity: 200 -> mix(200, 200 * 128/255, 0.5) ~ 150.
        let mut top = Layer::fill("b", fill(Color32::from_gray(128)));
        top.blend = BlendMode::Multiply;
        top.opacity = 0.5;
        set.layers.push(top);
        assert!(comp.update(&device, &queue, &mut set));
        let px = read_texel(&device, &queue, &color, 10, 10, 4);
        assert!((px[0] as i32 - 150).abs() <= 1, "{px:?}");

        // Hidden layers drop out.
        set.layers[1].visible = false;
        comp.update(&device, &queue, &mut set);
        assert_eq!(read_texel(&device, &queue, &color, 10, 10, 4)[0], 200);
    }

    #[test]
    fn folders_pass_through_or_blend_as_one() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        let mut grey = Layer::fill("grey", fill(Color32::from_gray(128)));
        grey.in_folder = true;
        let mut folder = Layer::folder("F");
        folder.blend = BlendMode::Multiply;
        set.layers = vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), grey, folder];
        let color = set.output_textures()[0].clone();

        // Pass through: the folder's own blend doesn't count, so the grey just covers the base.
        comp.update(&device, &queue, &mut set);
        assert_eq!(read_texel(&device, &queue, &color, 10, 10, 4)[..3], [128, 128, 128]);

        // As one, with Multiply: the grey multiplies the base, 200 * 128/255 ~ 100.
        set.layers[2].blends_alone = true;
        comp.update(&device, &queue, &mut set);
        let px = read_texel(&device, &queue, &color, 10, 10, 4);
        assert!((px[0] as i32 - 100).abs() <= 1 && (px[1] as i32 - 50).abs() <= 1, "{px:?}");

        // Its colour adjustments work on what it holds, before it's laid on, as a layer's do on
        // its own colour: the grey down a fifth (0.5 to 0.3), then multiplied, 200 * 0.3 = 60.
        set.layers[2].adjust.brightness = -0.2;
        comp.update(&device, &queue, &mut set);
        let dimmer = read_texel(&device, &queue, &color, 10, 10, 4);
        assert!((dimmer[0] as i32 - 60).abs() <= 2, "{dimmer:?}");
        set.layers[2].adjust = Adjust::default();

        // Its opacity and visibility still work on the whole folder.
        set.layers[2].opacity = 0.0;
        comp.update(&device, &queue, &mut set);
        assert_eq!(read_texel(&device, &queue, &color, 10, 10, 4)[0], 200);
        set.layers[2].opacity = 1.0;
        set.layers[2].visible = false;
        comp.update(&device, &queue, &mut set);
        assert_eq!(read_texel(&device, &queue, &color, 10, 10, 4)[0], 200);
    }

    /// Sets of different sizes flatten side by side, each into maps at its own size.
    #[test]
    fn sets_keep_their_own_sizes() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut small = comp.new_set(&device, &queue, &mesh::Material::named("Crate"), 512);
        let mut big = comp.new_set(&device, &queue, &mesh::Material::named("Hero"), 1024);
        small.layers = vec![Layer::fill("a", fill(Color32::from_rgb(10, 20, 30)))];
        big.layers = vec![Layer::fill("b", fill(Color32::from_rgb(200, 100, 50)))];
        for _ in 0..2 {
            small.touch();
            big.touch();
            assert!(comp.update(&device, &queue, &mut small));
            assert!(comp.update(&device, &queue, &mut big));
        }
        assert_eq!(small.output_textures()[0].width(), 512);
        assert_eq!(big.output_textures()[0].width(), 1024);
        assert_eq!(read_texel(&device, &queue, small.output_textures()[0], 511, 511, 4), vec![10, 20, 30, 0]);
        assert_eq!(read_texel(&device, &queue, big.output_textures()[0], 1023, 1023, 4), vec![200, 100, 50, 0]);
        let layer = Layer::paint(&device, "p", small.size);
        assert_eq!(layer.pixels().unwrap().size(), 512);
    }

    #[test]
    fn paint_layer_coverage_per_channel() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        let paint = Layer::paint(&device, "p", size());
        let px = paint.pixels().unwrap().clone();
        // Colour fully covered red; material covered only for roughness (value 1.0).
        let red: Vec<u8> = [255u8, 0, 0, 255].repeat((size() * size()) as usize);
        write_full(&queue, &px.color, &red, 4);
        let one = half::f16::from_f32(1.0).to_bits().to_le_bytes();
        let mat: Vec<u8> = [one, one, one, one].concat().repeat((size() * size()) as usize);
        write_full(&queue, &px.mat, &mat, 8);
        write_full(&queue, &px.cov, &[255u8, 0, 0, 0].repeat((size() * size()) as usize), 4);
        set.layers = vec![Layer::fill("base", fill(Color32::from_gray(10))), paint];
        comp.update(&device, &queue, &mut set);
        let [color, mat_out, _] = set.output_textures();
        assert_eq!(read_texel(&device, &queue, color, 5, 5, 4), vec![255, 0, 0, 0]);
        let m = read_texel(&device, &queue, mat_out, 5, 5, 8);
        let f = |i: usize| half::f16::from_le_bytes([m[i * 2], m[i * 2 + 1]]).to_f32();
        assert_eq!((f(0), f(1), f(2)), (1.0, 1.0, 0.5), "roughness painted, metal and height untouched");
    }

    /// Paint layers' own materials reach the view: each texel shows the one the top layer
    /// laid there, and layers laying the same material share it.
    #[test]
    fn strokes_materials_reach_the_view() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        let n = (size() * size()) as usize;
        let material = |rgba: [u8; 4]| crate::brush_texture::GpuTexture::upload(&device, &queue, &crate::brush_texture::Pixels::from_image(mesh::Image { width: 1, height: 1, rgba: rgba.to_vec() }));
        let (rust, moss) = (material([150, 70, 20, 255]), material([40, 120, 30, 255]));
        let laid = |texture: &crate::brush_texture::GpuTexture| crate::live::Stroked {
            source: crate::brush_texture::Source::Model(0),
            texture: texture.clone(),
            paint: crate::brush::TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 1.0, rotation: 0.0, offset: [0.0; 2], break_up: false },
            height: 0.5,
        };
        // Rust across all of the bottom layer.
        let bottom = Layer::paint(&device, "bottom", size());
        let px = bottom.pixels().unwrap().clone();
        write_full(&queue, &px.color, &[255u8, 255, 255, 255].repeat(n), 4);
        let ids = px.ensure_live(&device);
        assert_eq!(ids.id_of(laid(&rust)), 1);
        write_full(&queue, &ids.texture, &vec![1u8; n], 1);
        // Over it, moss on the right, rust again on the left, and nothing on the top rows.
        let top = Layer::paint(&device, "top", size());
        let px = top.pixels().unwrap().clone();
        let s = size() as usize;
        // Rows s/4 to 3s/8 half shown, so moss and rust each show about half on the right.
        let colour: Vec<u8> = (0..n).flat_map(|i| [255, 255, 255, if i / s < s / 4 { 0 } else if i / s < s * 3 / 8 { 128 } else { 255 }]).collect();
        write_full(&queue, &px.color, &colour, 4);
        let ids = px.ensure_live(&device);
        assert_eq!((ids.id_of(laid(&moss)), ids.id_of(laid(&rust)), ids.id_of(laid(&moss))), (1, 2, 1));
        let local: Vec<u8> = (0..n).map(|i| if i % s < s / 2 { 2 } else { 1 }).collect();
        write_full(&queue, &ids.texture, &local, 1);
        set.layers = vec![bottom, top];
        comp.update(&device, &queue, &mut set);
        let live = set.live.as_ref().expect("live");
        assert_eq!(live.now.len(), 2, "rust shared by both layers, then moss");
        let at = |x, y| u32::from_le_bytes(read_texel(&device, &queue, &live.texture, x, y, 4).try_into().unwrap());
        // Two materials a texel, 16 bits each: the material in the top 4, how much shows in 12.
        let (rust_id, moss_id) = (1u32 << 12 | 4095, 2u32 << 12 | 4095);
        assert_eq!(at(5, size() / 2), rust_id, "the top layer's rust on the left");
        assert_eq!(at(size() - 5, size() / 2), moss_id, "its moss on the right");
        assert_eq!(at(size() - 5, 5), rust_id, "the bottom layer's rust where the top has nothing");
        let half = at(size() - 5, size() / 4 + 2);
        let (first, second) = (half & 0xffff, half >> 16);
        assert_eq!((first >> 12, second >> 12), (2, 1), "moss, showing a little more, then the rust under it");
        let w = |h: u32| (h & 0xfff) as f32 / 4095.0;
        assert!((w(first) - 128.0 / 255.0).abs() < 0.002 && (w(second) - 127.0 / 255.0).abs() < 0.002, "{} {}", w(first), w(second));
    }

    /// A set keeps alpha, effects and anisotropy maps only while a layer has them: before,
    /// and once that layer goes, they read as solid with none, and take no memory.
    #[test]
    fn alpha_maps_come_and_go_with_the_layers_that_paint_them() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        let plain = Layer::paint(&device, "plain", size());
        set.layers = vec![Layer::fill("base", fill(Color32::from_gray(10))), plain.clone()];
        comp.update(&device, &queue, &mut set);
        let small = set.map_bytes();
        let id = set.outputs_id();
        assert_eq!(set.maps().read_extras(&device, &queue, 0)[0][..4], [255, 0, 0, 255], "solid, no coat");

        let see_through = Layer::paint(&device, "glass", size());
        let px = see_through.pixels().unwrap().clone();
        let x = px.ensure_extras(&device);
        // Alpha 0.5, fully covered; halfway up the anisotropy, covered.
        write_full(&queue, &x.extra, &[128u8, 255, 0, 0].repeat((size() * size()) as usize), 4);
        write_full(&queue, &x.aniso, &[255u8, 128, 128, 255].repeat((size() * size()) as usize), 4);
        set.layers.push(see_through);
        comp.update(&device, &queue, &mut set);
        assert_ne!(set.outputs_id(), id, "maps made again");
        assert!(set.map_bytes() > small);
        let [extra, _, aniso] = set.maps().read_extras(&device, &queue, 0);
        assert_eq!(extra[..2], [128, 0], "alpha laid down");
        assert_eq!(aniso[0], 255, "anisotropy laid down");
        let [extra, ..] = set.maps().read_extras(&device, &queue, 2);
        assert_eq!(extra.len() as u32, (size() >> 2) * (size() >> 2) * 4, "smaller mips read back too");

        set.layers.pop();
        comp.update(&device, &queue, &mut set);
        assert_eq!(set.map_bytes(), small, "gone with the layer");
        let [extra, ..] = set.maps().read_extras(&device, &queue, 1);
        assert_eq!(extra.len() as u32, (size() >> 1) * (size() >> 1) * 4);
        assert_eq!(extra[..4], [255, 0, 0, 255]);
    }

    /// Alpha, effects and anisotropy build up in 8 bits: many layers at low opacity still land
    /// within a step or two of the exact blend.
    #[test]
    fn eight_bit_extras_blend_cleanly() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        set.layers = vec![Layer::fill("base", fill(Color32::from_gray(10)))];
        let n = 8;
        for i in 0..n {
            let mut layer = Layer::paint(&device, format!("glass {i}"), size());
            layer.opacity = 0.3;
            let x = layer.pixels().unwrap().ensure_extras(&device);
            let texels = (size() * size()) as usize;
            // See-through (alpha 0), fully covered; sheen 0.8 covered; anisotropy 0.6 covered.
            write_full(&queue, &x.extra, &[0u8, 255, 0, 0].repeat(texels), 4);
            write_full(&queue, &x.effects, &[204u8, 255, 0, 0].repeat(texels), 4);
            write_full(&queue, &x.aniso, &[153u8, 128, 128, 255].repeat(texels), 4);
            set.layers.push(layer);
        }
        comp.update(&device, &queue, &mut set);
        let [extra, effects, aniso] = set.maps().read_extras(&device, &queue, 0);
        let keep = 0.7f32.powi(n);
        let exact = |from: f32, to: f32| ((from * keep + to * (1.0 - keep)) * 255.0).round() as i32;
        let near = |got: u8, want: i32, what: &str| assert!((got as i32 - want).abs() <= 2, "{what}: {got} for {want}");
        near(extra[0], exact(1.0, 0.0), "alpha");
        near(effects[0], exact(0.0, 0.8), "sheen");
        near(aniso[0], exact(0.0, 0.6), "anisotropy");
    }

    /// Transmission goes through layers, their opacity and the folders that blend as one, and
    /// comes out in the set's extra map (blue): none where nothing paints it.
    #[test]
    fn transmission_blends_through_layers_and_folders() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        set.layers = vec![Layer::fill("base", fill(Color32::from_gray(10)))];
        let texels = (size() * size()) as usize;
        let glass = |name: &str, value: u8, opacity: f32, in_folder: bool| {
            let mut layer = Layer::paint(&device, name, size());
            layer.opacity = opacity;
            layer.in_folder = in_folder;
            let x = layer.pixels().unwrap().ensure_extras(&device);
            // Alpha solid and covered, no coat; transmission as asked, covered.
            write_full(&queue, &x.extra, &[255u8, 0, 0, 0].repeat(texels), 4);
            write_full(&queue, &x.trans, &[value, 255, 0, 0].repeat(texels), 4);
            x.trans_used.set(true);
            layer
        };
        // Straight onto the stack: 0.8 at 0.5 opacity over none, 0.4.
        set.layers.push(glass("pane", 204, 0.5, false));
        comp.update(&device, &queue, &mut set);
        assert!(set.transmissive, "the set knows something is see-through");
        let blue = |set: &TextureSet| set.maps().read_extras(&device, &queue, 0)[0][2] as i32;
        assert!((blue(&set) - 102).abs() <= 1, "half of 0.8: {}", blue(&set));

        // Through a folder that blends as one: 0.6 in the folder, laid over at full opacity,
        // wins the pane under it.
        set.layers.push(glass("water", 153, 1.0, true));
        let mut folder = Layer::folder("F");
        folder.blends_alone = true;
        set.layers.push(folder);
        comp.update(&device, &queue, &mut set);
        assert!((blue(&set) - 153).abs() <= 1, "the folder's: {}", blue(&set));

        // Gone with the layers: nothing is see-through.
        set.layers.truncate(1);
        comp.update(&device, &queue, &mut set);
        assert!(!set.transmissive);
        assert_eq!(blue(&set), 0);
    }

    /// Painting the top layer blends only that layer over what the stack below left, and gets
    /// what compositing everything again would.
    #[test]
    fn painting_the_top_layer_matches_a_full_composite() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), size());
        let mut middle = Layer::fill("middle", fill(Color32::from_rgb(40, 160, 90)));
        middle.blend = BlendMode::Multiply;
        middle.opacity = 0.7;
        let paint = Layer::paint(&device, "p", size());
        let px = paint.pixels().unwrap().clone();
        set.layers = vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), middle, paint];
        assert!(comp.update(&device, &queue, &mut set));
        let color = set.output_textures()[0].clone();
        let n = (size() * size()) as usize;
        for (k, value) in [(0u8, 120u8), (1, 30)] {
            // Half covered in a colour, as a stroke would leave it.
            let half: Vec<u8> = (0..n).flat_map(|i| if i % 2 == k as usize { [value, 0, 255 - value, 200] } else { [0; 4] }).collect();
            write_full(&queue, &px.color, &half, 4);
            set.paint_touch(2);
            assert!(comp.update(&device, &queue, &mut set));
            assert!(comp.only_top, "stroke {k} blended only the top layer");
            let quick: Vec<Vec<u8>> = (0..4).map(|x| read_texel(&device, &queue, &color, x, 3, 4)).collect();
            set.touch();
            comp.update(&device, &queue, &mut set);
            assert!(!comp.only_top);
            let full: Vec<Vec<u8>> = (0..4).map(|x| read_texel(&device, &queue, &color, x, 3, 4)).collect();
            assert_eq!(quick, full, "stroke {k}");
            assert_ne!(quick[0], quick[1], "the paint shows");
        }
    }

    /// Painting a layer under others composites only the tiles the stroke marked (and their
    /// neighbours), and every map at every level comes out as compositing all of it would.
    #[test]
    fn compositing_only_marked_tiles_matches_a_full_composite() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let n = 1024;
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), n);
        let paint = Layer::paint(&device, "p", n);
        let px = paint.pixels().unwrap().clone();
        let mut above = Layer::fill("above", fill(Color32::from_rgb(40, 160, 90)));
        above.blend = BlendMode::Multiply;
        above.opacity = 0.6;
        set.layers = vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), paint, above];
        comp.update(&device, &queue, &mut set);
        // Tile (1, 2) painted: a red square with bumps in it.
        let tiles = (n / TILE) as usize;
        let marks = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (tiles * tiles * 4) as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let mut flags = vec![0u32; tiles * tiles];
        flags[2 * tiles + 1] = 1;
        queue.write_buffer(&marks, 0, bytemuck::cast_slice(&flags));
        let red: Vec<u8> = (0..TILE * TILE).flat_map(|i| [220, 10, 10, if i % 7 == 0 { 255 } else { 180 }]).collect();
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TILE * 4), rows_per_image: Some(TILE) };
        queue.write_texture(tile_copy(&px.color, [1, 2]), &red, layout, tile_extent());
        let one = half::f16::from_f32(1.0).to_bits().to_le_bytes();
        let bumps: Vec<u8> = (0..TILE * TILE).flat_map(|i| {
            let h = half::f16::from_f32(if (i / 16) % 2 == 0 { 0.8 } else { 0.4 }).to_bits().to_le_bytes();
            [one, one, h, one].concat()
        }).collect();
        queue.write_texture(tile_copy(&px.mat, [1, 2]), &bumps, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TILE * 8), rows_per_image: Some(TILE) }, tile_extent());
        queue.write_texture(tile_copy(&px.cov, [1, 2]), &[255u8; (TILE * TILE * 4) as usize], layout, tile_extent());
        set.paint_touch(1);
        comp.painting = Some((n, marks.clone()));
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.only_tiles && !comp.only_top, "only the marked tiles, under another layer");
        let read_all = |set: &TextureSet| -> Vec<Vec<u8>> {
            let [c, m, nm] = set.output_textures();
            (0..c.mip_level_count()).flat_map(|l| [read_level(&device, &queue, c, l, 4).1, read_level(&device, &queue, m, l, 8).1, read_level(&device, &queue, nm, l, 4).1]).collect()
        };
        let quick = read_all(&set);
        let cleared: Vec<u32> = bytemuck::cast_slice(&read_buffer(&device, &queue, &marks)).to_vec();
        assert!(cleared.iter().all(|&f| f == 0), "marks cleared for next time");
        comp.painting = None;
        set.touch();
        comp.update(&device, &queue, &mut set);
        assert!(!comp.only_tiles);
        let full = read_all(&set);
        for (i, (q, f)) in quick.iter().zip(&full).enumerate() {
            assert!(q == f, "map {i} (level {}) differs", i / 3);
        }
        assert_ne!(quick[0][((2 * TILE + 5) * n + TILE + 5) as usize * 4], quick[0][5 * 4], "the paint shows");
    }

    /// Each step works far enough out for the filters over it to read it.
    #[test]
    fn rings_grow_under_filters() {
        // No filters: the stroke's tiles and their neighbours, everywhere.
        assert_eq!(step_rings(&[0, 0, 0], Some(2)), (1, 1, vec![1, 1, 1]));
        // A small blur over the paint (step 1): the maps change a little way out, and the steps
        // under it are needed a little further, all in the neighbouring tiles.
        assert_eq!(step_rings(&[0, 0, 36], Some(1)), (37, 1, vec![1, 1, 1]));
        // A wide one: the maps change into the next ring of tiles, and the steps under it are
        // needed further out again.
        assert_eq!(step_rings(&[0, 0, 300], Some(1)), (301, 2, vec![3, 3, 2]));
        // Under the paint (step 2), it doesn't spread the stroke.
        assert_eq!(step_rings(&[0, 300, 0], Some(2)), (1, 1, vec![2, 1, 1]));
        // Two, over: each reads what the one under it made, further out.
        assert_eq!(step_rings(&[0, 0, 100, 300, 0], Some(1)), (401, 2, vec![4, 4, 3, 2, 2]));
        // Not knowing what was painted, every filter might spread it.
        assert_eq!(step_rings(&[0, 300, 0], None), (301, 2, vec![3, 2, 2]));
    }

    /// Painting under (or over) a blur, sharpen or warp still composites tile by tile, over as
    /// many tiles round the stroke as the filters reach, and comes out as a whole composite would.
    #[test]
    fn painting_under_a_reaching_filter_stays_tile_by_tile() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let n = 2048;
        let tiles = (n / TILE) as usize;
        let marks = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (tiles * tiles * 4) as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let read_all = |set: &TextureSet| -> Vec<Vec<u8>> {
            let [c, m, nm] = set.output_textures();
            (0..c.mip_level_count()).flat_map(|l| [read_level(&device, &queue, c, l, 4).1, read_level(&device, &queue, m, l, 8).1, read_level(&device, &queue, nm, l, 4).1]).collect()
        };
        let filter = |f: Filter| {
            let mut l = Layer::filter(f);
            l.opacity = 0.8;
            l
        };
        let blur = Filter { radius: 8.0, ..Filter::new(FilterKind::Blur) };
        let cases: Vec<(&str, Vec<Layer>, usize, u32)> = vec![
            // A blur over the paint spreads it and reads round it, within the stroke's
            // neighbouring tiles.
            ("blur over", vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), Layer::paint(&device, "p", n), filter(blur)], 1, 1),
            ("sharpen over", vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), Layer::paint(&device, "p", n), filter(Filter::new(FilterKind::Sharpen))], 1, 1),
            ("warp over", vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), Layer::paint(&device, "p", n), filter(Filter::new(FilterKind::Warp))], 1, 1),
            // Under another layer, with a blur below the paint: it doesn't spread the stroke, so
            // the maps are made again only round it, but the stack under the blur is built
            // further out.
            ("blur under", vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), filter(blur), Layer::paint(&device, "p", n), Layer::fill("above", fill(Color32::from_rgb(40, 160, 90)))], 2, 1),
            // A layer over the blur: what's under the blur has to be built afresh round the
            // stroke, since the accumulator it was in holds the layer over it.
            ("blur between", vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), Layer::paint(&device, "p", n), filter(blur), Layer::fill("above", fill(Color32::from_rgb(40, 160, 90)))], 1, 1),
            // Wide enough to spread the stroke into the next ring of tiles.
            ("wide blur between", vec![Layer::fill("base", fill(Color32::from_rgb(200, 100, 50))), Layer::paint(&device, "p", n), filter(Filter { radius: 80.0, ..blur }), Layer::fill("above", fill(Color32::from_rgb(40, 160, 90)))], 1, 2),
        ];
        for (what, mut layers, painted, ring) in cases {
            if let Some(top) = layers.last_mut().filter(|l| l.filter_settings().is_none() && matches!(l.kind, LayerKind::Fill(_))) {
                top.blend = BlendMode::Multiply;
                top.opacity = 0.6;
            }
            let px = layers[painted].pixels().unwrap().clone();
            // Paint already there just past the tiles round the stroke, in tile (3, 2).
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TILE * 4), rows_per_image: Some(TILE) };
            queue.write_texture(tile_copy(&px.color, [3, 2]), &[30u8, 200, 30, 255].repeat((TILE * TILE) as usize), layout, tile_extent());
            queue.write_texture(tile_copy(&px.cov, [3, 2]), &[255u8; (TILE * TILE * 4) as usize], layout, tile_extent());
            let mut set = comp.new_set(&device, &queue, &mesh::Material::named("Test"), n);
            set.layers = layers;
            comp.update(&device, &queue, &mut set);
            // Tile (1, 2) painted: a red square with bumps in it.
            let mut flags = vec![0u32; tiles * tiles];
            flags[2 * tiles + 1] = 1;
            queue.write_buffer(&marks, 0, bytemuck::cast_slice(&flags));
            let red: Vec<u8> = (0..TILE * TILE).flat_map(|i| [220, 10, 10, if i % 7 == 0 { 255 } else { 180 }]).collect();
            queue.write_texture(tile_copy(&px.color, [1, 2]), &red, layout, tile_extent());
            let one = half::f16::from_f32(1.0).to_bits().to_le_bytes();
            let bumps: Vec<u8> = (0..TILE * TILE).flat_map(|i| {
                let h = half::f16::from_f32(if (i / 16) % 2 == 0 { 0.8 } else { 0.4 }).to_bits().to_le_bytes();
                [one, one, h, one].concat()
            }).collect();
            queue.write_texture(tile_copy(&px.mat, [1, 2]), &bumps, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TILE * 8), rows_per_image: Some(TILE) }, tile_extent());
            queue.write_texture(tile_copy(&px.cov, [1, 2]), &[255u8; (TILE * TILE * 4) as usize], layout, tile_extent());
            set.paint_touch(painted);
            comp.painting = Some((n, marks.clone()));
            assert!(comp.update(&device, &queue, &mut set));
            assert!(comp.only_tiles && !comp.only_top, "{what}: tile by tile");
            assert_eq!(comp.tile_ring, ring, "{what}: tiles round the stroke");
            let quick = read_all(&set);
            // The accumulators are put right once the stroke is over.
            comp.painting = None;
            assert!(comp.patchy(&set), "{what}: patchy past the stroke");
            comp.painting = Some((n, marks.clone()));
            assert!(!comp.update(&device, &queue, &mut set), "{what}: not while the stroke goes on");
            comp.painting = None;
            assert!(comp.update(&device, &queue, &mut set));
            assert!(!comp.only_tiles && !comp.patchy(&set));
            assert_eq!(read_all(&set), quick, "{what}: putting the accumulators right changes nothing shown");
            set.touch();
            comp.update(&device, &queue, &mut set);
            let full = read_all(&set);
            for (i, (q, f)) in quick.iter().zip(&full).enumerate() {
                let off = q.iter().zip(f).filter(|(a, b)| a != b).count();
                assert!(off == 0, "{what}: map {i} (level {}) differs in {off} bytes", i / 3);
            }
        }
    }

    /// Undo tiles leave video memory, packed small in main memory, and still undo once packed;
    /// the buffer they left through is used again.
    #[test]
    fn tile_snapshots_pack_into_main_memory() {
        let (device, queue) = gpu();
        let pixels = Rc::new(PaintPixels::new(&device, size()));
        let tile = [1u32, 2u32];
        let at = |x, y| read_texel(&device, &queue, &pixels.color, x, y, 4)[0];
        let mut before = TileSnapshot::capture(&device, &queue, pixels.targets(), vec![tile]);
        let raw = before.bytes();
        assert_eq!(raw, 3 * TILE_ALIGN, "colour, material and coverage, each from a multiple of the biggest tile");
        let started = std::time::Instant::now();
        while !matches!(before.saved, Saved::Packed(_)) {
            device.poll(wgpu::PollType::Poll).unwrap();
            before.settle(&device, &queue);
            assert!(started.elapsed().as_secs() < 10, "packed in time");
        }
        assert!(before.bytes() < raw / 50, "empty tiles pack small: {} of {raw}", before.bytes());
        assert_eq!(READBACK_POOL.with(|p| p.lock().unwrap().len()), 1, "buffer kept for the next stroke");
        let mut again = TileSnapshot::capture(&device, &queue, pixels.targets(), vec![tile]);
        again.settle(&device, &queue);
        assert!(matches!(again.saved, Saved::Reading { .. }), "straight on its way out");
        assert_eq!(READBACK_POOL.with(|p| p.lock().unwrap().len()), 0, "through the kept buffer");
        drop(again);

        queue.write_texture(
            tile_copy(&pixels.color, tile),
            &vec![200u8; (TILE * TILE * 4) as usize],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TILE * 4), rows_per_image: Some(TILE) },
            tile_extent(),
        );
        assert_eq!(at(TILE + 5, 2 * TILE + 5), 200);
        let redo = before.restore(&device, &queue);
        assert_eq!(at(TILE + 5, 2 * TILE + 5), 0, "undo from packed tiles");
        redo.restore(&device, &queue);
        assert_eq!(at(TILE + 5, 2 * TILE + 5), 200, "redo");
    }

    /// A save's deferred copies are made before anything changes their textures, so it gets
    /// the work as it was; untouched ones wait for their turn.
    #[test]
    fn deferred_copies_come_before_changes() {
        let (device, queue) = gpu();
        let n = 64;
        let make = || layer_texture(&device, "t", COLOR_FORMAT, n);
        let (a, b, a_copy, b_copy) = (make(), make(), make(), make());
        write_full(&queue, &a, &vec![10; (n * n * 4) as usize], 4);
        write_full(&queue, &b, &vec![20; (n * n * 4) as usize], 4);
        let copy = |from: &wgpu::Texture, to: &wgpu::Texture| {
            let (from, to) = (from.clone(), to.clone());
            DeferredCopy {
                texture: from.clone(),
                bytes: (n * n * 4) as u64,
                encode: Box::new(move |enc: &mut wgpu::CommandEncoder| enc.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size())),
            }
        };
        defer_copies(vec![copy(&a, &a_copy), copy(&b, &b_copy)]);
        before_write(&device, &queue, &[&a]);
        write_full(&queue, &a, &vec![200; (n * n * 4) as usize], 4);
        assert_eq!(read_texel(&device, &queue, &a_copy, 5, 5, 4)[0], 10, "copied before the change");
        assert_eq!(read_texel(&device, &queue, &b_copy, 5, 5, 4)[0], 0, "the other still waits");
        assert_eq!(copy_deferred(&device, &queue, 1), 0, "one at least, whatever the budget");
        assert_eq!(read_texel(&device, &queue, &b_copy, 5, 5, 4)[0], 20);
    }

    /// A whole layer's worth of tiles, more than one buffer of video memory holds, undoes from
    /// video memory and from main memory alike.
    #[test]
    fn big_snapshots_span_buffers() {
        let (device, queue) = gpu();
        let n = 2048;
        let pixels = PaintPixels::new(&device, n);
        pixels.ensure_extras(&device);
        let all: Vec<[u32; 2]> = (0..n / TILE).flat_map(|y| (0..n / TILE).map(move |x| [x, y])).collect();
        let fill = |v: u8| {
            for (tex, bpp) in pixels.textures() {
                write_full(&queue, tex, &vec![v; (n * n * bpp) as usize], bpp);
            }
        };
        let last = |snap_check: &str| {
            for (tex, bpp) in pixels.textures() {
                assert_eq!(read_texel(&device, &queue, tex, n - 1, n - 1, bpp)[0], 7, "{snap_check}: {:?}", tex.format());
            }
        };
        fill(7);
        let snap = TileSnapshot::capture(&device, &queue, pixels.targets(), all.clone());
        assert!(snap.raw > GPU_CHUNK, "more than one buffer");
        fill(99);
        let mut redo = snap.restore(&device, &queue);
        last("from video memory");
        let started = std::time::Instant::now();
        while !matches!(redo.saved, Saved::Packed(_)) {
            device.poll(wgpu::PollType::Poll).unwrap();
            redo.settle(&device, &queue);
            assert!(started.elapsed().as_secs() < 20, "packed in time");
        }
        let undo = redo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &pixels.extras().unwrap().aniso, n - 1, n - 1, 4)[0], 99, "redo from main memory");
        undo.restore(&device, &queue);
        last("undo again");
    }

    #[test]
    fn tile_snapshots_undo_and_redo() {
        let (device, queue) = gpu();
        let pixels = Rc::new(PaintPixels::new(&device, size()));
        let tile = [1u32, 2u32];
        let tiles = tiles_in_rect([TILE + 10, 2 * TILE + 10], [TILE + 20, 2 * TILE + 20]);
        assert_eq!(tiles, vec![tile]);
        assert_eq!(tiles_in_rect([TILE - 1, 0], [TILE + 1, 1]).len(), 2);

        let write_tile = |value: u8| {
            queue.write_texture(
                tile_copy(&pixels.color, tile),
                &vec![value; (TILE * TILE * 4) as usize],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TILE * 4), rows_per_image: Some(TILE) },
                tile_extent(),
            );
        };
        let at = |x, y| read_texel(&device, &queue, &pixels.color, x, y, 4)[0];
        write_tile(40);
        let before = TileSnapshot::capture(&device, &queue, pixels.targets(), tiles);
        write_tile(200);
        assert_eq!(at(TILE + 5, 2 * TILE + 5), 200);
        let redo = before.restore(&device, &queue);
        assert_eq!(at(TILE + 5, 2 * TILE + 5), 40, "undo puts the old tile back");
        assert_eq!(at(0, 0), 0, "other tiles untouched");
        redo.restore(&device, &queue);
        assert_eq!(at(TILE + 5, 2 * TILE + 5), 200, "redo puts the change back");
    }

    /// What a material fill layer's textures take (run with --ignored --nocapture): the number
    /// quoted for keeping fills as settings instead.
    #[test]
    #[ignore]
    fn fill_layer_video_memory() {
        let (device, _queue) = gpu();
        for size in [2048u32, 4096] {
            let l = Layer::paint(&device, "fill", size);
            let mb = l.pixels().expect("pixels").bytes() as f64 / (1 << 20) as f64;
            eprintln!("{size}: one material fill layer holds {mb:.0} MiB (colour, material, coverage)");
        }
    }

    /// A fill laying material `k`, as a project would give it back, with a texture of its own.
    fn placed_for_test(device: &wgpu::Device, queue: &wgpu::Queue, k: usize) -> Placement {
        let info: crate::project::PlacedInfo = serde_json::from_value(serde_json::json!({
            "source": {"Model": k}, "colour": [1.0, 1.0, 1.0], "material": [0.5, 0.0, 0.5], "channels": [true, true, true, true],
            "hardness": 1.0, "fill_opacity": 1.0, "projection": "Uv", "tile": 1.0, "rotation": 0.0, "break_up": false, "base_tile": 1.0,
            "scale": 1.0, "turn": 0.0, "offset": [0.0, 0.0], "view_proj": [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            "eye": [0.0, 0.0, 1.0], "size": [64, 64], "along": null, "flat": false
        }))
        .expect("a placement");
        let tex = crate::brush_texture::GpuTexture::upload(device, queue, &crate::brush_texture::Pixels::from_image(mesh::Image { width: 1, height: 1, rgba: vec![k as u8 * 10 + 5; 4] }));
        info.placement(tex)
    }

    /// Past four materials, none of the live ones fall back to their texels: every material
    /// laid over its own band of the set shows in the live map, the top layer as 1.
    #[test]
    fn more_than_four_live_materials_all_stay_live() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let n = 512;
        let mut set = comp.new_set(&device, &queue, &mesh::Material::named("t"), n);
        let count = crate::live::limit(&device).min(9);
        let band = n as usize / count;
        let mut layers = vec![Layer::fill("base", Fill { colour: Color32::GRAY, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL })];
        for k in 0..count {
            let mut l = Layer::paint(&device, "band", n);
            let data: Vec<u8> = (0..(n * n) as usize).flat_map(|i| if i / n as usize / band == k { [200, 100, 50, 255] } else { [0; 4] }).collect();
            write_full(&queue, &l.pixels().unwrap().color, &data, 4);
            l.placed = Some(placed_for_test(&device, &queue, k));
            layers.push(l);
        }
        set.layers = layers;
        comp.update(&device, &queue, &mut set);
        let live = set.live.as_ref().expect("live materials");
        assert_eq!(live.sources.len(), count, "every material gets a slot");
        let mut seen = Vec::new();
        for k in 0..count {
            let texel = read_texel(&device, &queue, &live.texture, 7, (k * band + band / 2) as u32, 4);
            let v = u32::from_le_bytes([texel[0], texel[1], texel[2], texel[3]]);
            let (id, weight) = ((v >> 12) & 15, v & 0xfff);
            assert_eq!(id as usize, count - k, "band {k} shows the material of the layer that paints it (the top layer is 1)");
            assert!(weight > 4000, "and shows it all: {weight}");
            seen.push(id);
        }
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), count);
    }
}

/// Draw `src` scaled into `dst` (any sizes, same kind of texel), filtered: for changing the
/// texture size of existing work.
fn resample_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("resample"),
        source: wgpu::ShaderSource::Wgsl(
            r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct Out { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Out;
    o.clip = vec4<f32>(p * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}
@fragment fn fs(i: Out) -> @location(0) vec4<f32> { return textureSampleLevel(src, samp, i.uv, 0.0); }
"#
            .into(),
        ),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("resample"),
        layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

pub fn resample(device: &wgpu::Device, queue: &wgpu::Queue, src: &wgpu::Texture, dst: &wgpu::Texture) {
    // Made once for each kind of texel and kept: changing a big work's texture size resamples
    // dozens of textures, and making the pipeline each time was most of the wait.
    thread_local! {
        static PIPELINES: std::cell::RefCell<Vec<(wgpu::Device, wgpu::TextureFormat, wgpu::RenderPipeline)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let format = dst.format();
    let kept = PIPELINES.with(|p| p.borrow().iter().find(|(d, f, _)| d == device && *f == format).map(|(.., p)| p.clone()));
    let pipeline = kept.unwrap_or_else(|| {
        let made = resample_pipeline(device, format);
        PIPELINES.with(|p| p.borrow_mut().push((device.clone(), format, made.clone())));
        made
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
    let src_view = src.create_view(&wgpu::TextureViewDescriptor { mip_level_count: Some(1), ..Default::default() });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("resample"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
        ],
    });
    let dst_view = dst.create_view(&wgpu::TextureViewDescriptor { mip_level_count: Some(1), ..Default::default() });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("resample"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }
    queue.submit([enc.finish()]);
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    fn stack(spec: &str) -> Vec<Layer> {
        // Bottom first: "F" a folder, "a" a loose layer, "A" one in a folder.
        spec.chars()
            .map(|c| {
                let mut l = if c == 'F' { Layer::folder("F") } else { Layer::fill(c.to_ascii_lowercase().to_string(), Fill { colour: Color32::WHITE, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL }) };
                l.in_folder = c.is_ascii_uppercase() && c != 'F';
                if c.is_ascii_uppercase() && c != 'F' {
                    l.name = c.to_ascii_lowercase().to_string();
                }
                l
            })
            .collect()
    }

    fn spell(layers: &[Layer]) -> String {
        layers.iter().map(|l| if l.is_folder() { 'F' } else if l.in_folder { l.name.to_ascii_uppercase().chars().next().unwrap() } else { l.name.chars().next().unwrap() }).collect()
    }

    #[test]
    fn folders_know_their_layers() {
        let s = stack("aBCFd");
        assert_eq!(folder_of(&s, 1), Some(3));
        assert_eq!(folder_of(&s, 0), None);
        assert_eq!(folder_members(&s, 3), 1..3);
        assert_eq!(stack_units(&s), vec![0..1, 1..4, 4..5]);
    }

    #[test]
    fn dropping_in_a_gap_moves_a_layer_and_a_folder() {
        // a, B C (folder F), d: gaps 0..=5 round them.
        let mut s = stack("aBCFd");
        // d down to the very bottom.
        assert_eq!(move_to_gap(&mut s, 4, 0), Some(0));
        assert_eq!(spell(&s), "daBCF");
        // a up between B and C: it joins the folder.
        assert_eq!(move_to_gap(&mut s, 1, 3), Some(2));
        assert_eq!(spell(&s), "dBACF");
        assert!(s[2].in_folder);
        // C out to above the folder.
        assert_eq!(move_to_gap(&mut s, 3, 5), Some(4));
        assert_eq!(spell(&s), "dBAFc");
        assert!(!s[4].in_folder);
        // Just under the heading is the top of the folder; just over the bottom layer is outside.
        assert_eq!(move_to_gap(&mut s, 0, 3), Some(2));
        assert_eq!(spell(&s), "BADFc");
        assert!(s[2].in_folder);
        assert_eq!(move_to_gap(&mut s, 2, 0), Some(0));
        assert!(!s[0].in_folder);
        // A gap beside the layer itself changes nothing.
        let before = spell(&s);
        assert_eq!(move_to_gap(&mut s, 0, 0), Some(0));
        assert_eq!(move_to_gap(&mut s, 0, 1), Some(0));
        assert_eq!(spell(&s), before);
    }

    #[test]
    fn a_folder_drops_whole_and_never_into_another() {
        let mut s = stack("aBCFdEGFh");
        // The first folder (index 3) up past d.
        assert_eq!(move_to_gap(&mut s, 3, 5), Some(4));
        assert_eq!(spell(&s), "adBCFEGFh");
        // Into the middle of the other folder: refused.
        assert_eq!(move_to_gap(&mut s, 4, 6), None);
        // Into itself: refused.
        assert_eq!(move_to_gap(&mut s, 4, 3), None);
        assert_eq!(spell(&s), "adBCFEGFh");
        // To the top, past the last layer.
        assert_eq!(move_to_gap(&mut s, 4, 9), Some(8));
        assert_eq!(spell(&s), "adEGFhBCF");
        assert!(s[6].in_folder && s[7].in_folder && s[8].is_folder() && !s[5].in_folder);
    }

    #[test]
    fn layers_go_in_and_out_of_folders_at_the_edges() {
        let mut s = stack("aBFc");
        // a, below the folder, goes in at its bottom, then up past B, then out of the top.
        assert_eq!(move_in_stack(&mut s, 0, true), Some(0));
        assert_eq!(spell(&s), "ABFc");
        assert_eq!(move_in_stack(&mut s, 0, true), Some(1));
        assert_eq!(spell(&s), "BAFc");
        assert_eq!(move_in_stack(&mut s, 1, true), Some(2));
        assert_eq!(spell(&s), "BFac");
        // c, above the folder, goes in at its top on the way down.
        assert_eq!(move_in_stack(&mut s, 3, false), Some(2));
        assert_eq!(spell(&s), "BFca");
        assert_eq!(move_in_stack(&mut s, 2, false), Some(1));
        assert_eq!(spell(&s), "BCFa");
        // And out of its bottom.
        assert_eq!(move_in_stack(&mut s, 0, false), Some(0));
        assert_eq!(spell(&s), "bCFa");
    }

    #[test]
    fn folders_move_as_a_block() {
        let mut s = stack("aBCFd");
        assert_eq!(move_in_stack(&mut s, 3, true), Some(4));
        assert_eq!(spell(&s), "adBCF");
        assert_eq!(move_in_stack(&mut s, 4, false), Some(3));
        assert_eq!(move_in_stack(&mut s, 3, false), Some(2));
        assert_eq!(spell(&s), "BCFad");
        assert_eq!(move_in_stack(&mut s, 2, false), None);
    }
}

#[cfg(test)]
mod imported_maps_tests {
    use std::sync::Arc;

    use super::*;
    use crate::mesh::{ChannelMap, Image, Material};

    fn solid(w: u32, rgba: [u8; 4]) -> Arc<Image> {
        Arc::new(Image { width: w, height: w, rgba: rgba.iter().copied().cycle().take((w * w * 4) as usize).collect() })
    }

    /// A texture set seeded from a model's maps, composited, and the texel at (3, 3) of each map.
    fn composited(material: &Material, n: u32) -> (Vec<u8>, Vec<u8>, Vec<u8>, TextureSet) {
        let (device, queue) = tests::gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, material, n);
        assert!(comp.update(&device, &queue, &mut set));
        let [color, mat, normal] = set.output_textures().map(|t| read_texel(&device, &queue, t, 3, 3, if t.format() == wgpu::TextureFormat::Rgba16Float { 8 } else { 4 }));
        (color, mat, normal, set)
    }

    fn half(bytes: &[u8], channel: usize) -> f32 {
        f16_to_f32(bytes[channel * 2], bytes[channel * 2 + 1])
    }

    #[test]
    fn a_model_with_a_full_set_of_maps_opens_painted_over_them() {
        let packed = solid(4, [255, 51, 204, 255]); // roughness 0.2, metalness 0.8
        let mut m = Material::named("Bottle");
        m.base_color_texture = Some(solid(4, [200, 40, 40, 255]));
        m.roughness_texture = Some(ChannelMap { image: packed.clone(), channel: 1 });
        m.metallic_texture = Some(ChannelMap { image: packed, channel: 2 });
        m.roughness = 1.0;
        m.metallic = 1.0;
        m.occlusion_texture = Some(ChannelMap { image: solid(4, [100, 0, 0, 255]), channel: 0 });
        m.normal_texture = Some(solid(4, [200, 128, 200, 255]));
        let (color, mat, normal, set) = composited(&m, 256);
        assert_eq!(set.layers.len(), 2, "the fill and the imported maps");
        assert_eq!(set.layers[1].name, "Imported texture");
        assert!(color[0] > 190 && color[1] < 60, "the base colour shows: {color:?}");
        assert!((half(&mat, 0) - 0.2).abs() < 0.01, "roughness {}", half(&mat, 0));
        assert!((half(&mat, 1) - 0.8).abs() < 0.01, "metalness {}", half(&mat, 1));
        assert!((half(&mat, 3) - 100.0 / 255.0).abs() < 0.02, "occlusion {}", half(&mat, 3));
        assert!(normal[0] > 150, "the normal map leans the surface: {normal:?}");
        assert!(set.imported.is_some());
    }

    #[test]
    fn imported_occlusion_stays_off_when_the_set_says_not_to_darken() {
        let mut m = Material::named("Pot");
        m.occlusion_texture = Some(ChannelMap { image: solid(4, [100, 0, 0, 255]), channel: 0 });
        let (device, queue) = tests::gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &m, 256);
        set.baked_ao = false;
        set.touch();
        assert!(comp.update(&device, &queue, &mut set));
        let mat = read_texel(&device, &queue, set.output_textures()[1], 3, 3, 8);
        assert!((half(&mat, 3) - 1.0).abs() < 0.01, "occlusion {}", half(&mat, 3));
    }

    #[test]
    fn imported_maps_survive_a_change_of_size() {
        let mut m = Material::named("Pot");
        m.occlusion_texture = Some(ChannelMap { image: solid(4, [100, 0, 0, 255]), channel: 0 });
        m.normal_texture = Some(solid(4, [200, 128, 200, 255]));
        let (device, queue) = tests::gpu();
        let comp = Compositor::new(&device, &queue);
        let set = comp.new_set(&device, &queue, &m, 256);
        let bigger = set.imported.as_ref().unwrap().resampled(&device, &queue, 512);
        assert_eq!(bigger.size, 512);
        assert_eq!(bigger.ao.as_ref().unwrap().len(), 512 * 512);
        assert_eq!(bigger.normal.as_ref().unwrap().len(), 512 * 512 * 4);
        assert_eq!(bigger.ao.as_ref().unwrap()[1000], 100);
    }

    #[test]
    fn opacity_and_glow_seed_the_base_layer() {
        let row = [255, 0, 0, 255, 255, 0, 0, 0];
        let leaf = Arc::new(Image { width: 2, height: 2, rgba: [row, row].concat() });
        let mut m = Material::named("Leaf");
        m.base_color_texture = Some(leaf.clone());
        m.opacity_texture = Some(ChannelMap { image: leaf, channel: 3 });
        m.emissive_texture = Some(solid(2, [255, 255, 255, 255]));
        m.emissive = [1.0; 3];
        let (device, queue) = tests::gpu();
        let comp = Compositor::new(&device, &queue);
        let set = comp.new_set(&device, &queue, &m, 256);
        let pixels = set.layers[1].pixels().unwrap();
        assert!(pixels.extras().is_some(), "something is see-through");
        let extra = read_texel(&device, &queue, &pixels.extras().unwrap().extra, 0, 0, 4);
        assert_eq!(extra[0], 255, "the left half is solid");
        let extra = read_texel(&device, &queue, &pixels.extras().unwrap().extra, 255, 0, 4);
        assert_eq!(extra[0], 0, "the right half is cut away");
        assert_eq!(extra[1], 255, "and covered");
        let mat = read_texel(&device, &queue, &pixels.mat, 0, 0, 8);
        assert!(half(&mat, 3) > 0.1, "it glows: {}", half(&mat, 3));
    }
}

#[cfg(test)]
mod readback_timing {
    use super::*;

    /// `cargo test --release texset::readback_timing -- --ignored --nocapture`: how long reading a
    /// texture set's three output maps back holds things up, at 4K and 8K.
    #[test]
    #[ignore]
    fn reading_maps_back() {
        let (device, queue) = tests::gpu();
        for size in [4096u32, 8192] {
            let make = |format: wgpu::TextureFormat| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            };
            let (color, mat, normal) = (make(wgpu::TextureFormat::Rgba8Unorm), make(wgpu::TextureFormat::Rgba16Float), make(wgpu::TextureFormat::Rgba8Unorm));
            let t0 = std::time::Instant::now();
            let _ = read_level(&device, &queue, &color, 0, 4);
            let _ = read_level(&device, &queue, &mat, 0, 8);
            let _ = read_level(&device, &queue, &normal, 0, 4);
            eprintln!("{size}: colour, material and normal read back in {:?}", t0.elapsed());
        }
    }
}
