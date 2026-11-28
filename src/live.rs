//! Live materials: a material laid on the model is drawn sharp in the view at any zoom, not
//! just as sharp as the texture set's texels.
//!
//! The stack is still put together in texels, and that is what filters, following masks,
//! undo and export read. Alongside it, a pass over the same tiles works out for every texel
//! which live material shows most at the top of the stack, and how much of it shows (see
//! `live.wgsl`). The view then looks that material up per screen pixel, the same way the brush
//! laid it, and adds what the texels couldn't hold: the difference between the material seen
//! at the pixel's size and at the texel's (see `viewport.wgsl`). Zoomed out, the two are the
//! same and nothing is added. The material's finer bumps bend the light too, and with depth
//! shown, the parallax finds where the view meets them rather than only the texels' height.
//!
//! A layer is live while it holds a material placed across it (a fill a texture laid, which
//! can still be moved, sized and turned), projected onto the surface or the UVs. A paint layer
//! is live where its strokes laid a material: each stroke writes, per texel, which of the
//! layer's materials it laid (see [`LayerIds`]) wherever its colour shows more than what was
//! under it, and a stroke of plain colour writes none.

use crate::texset::Layer;
use eframe::egui_wgpu::wgpu;

/// Live materials one texture set can hold: the live map keeps which shows in 4 bits.
pub const MAX_SOURCES: usize = 15;

/// Places the uniform keeps a live material in, 16 so the shader's index needs no check.
pub const SLOTS: usize = 16;

/// What the view's shader reads live materials with: an array of textures, each at its own
/// size, where the device can bind one (see [`binds_arrays`]), or four pairs of textures.
const FALLBACK_SOURCES: usize = 4;

/// The features the device asks for, where the adapter has them, to bind every live material's
/// textures as one array.
pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let want = wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;
    if adapter.features().contains(want) && adapter.limits().max_binding_array_elements_per_shader_stage >= 2 * SLOTS as u32 { want } else { wgpu::Features::empty() }
}

/// Raise the limit on a binding array's size to what [`wanted_features`] needs.
pub fn raise_limits(adapter: &wgpu::Adapter, limits: &mut wgpu::Limits) {
    if !wanted_features(adapter).is_empty() {
        limits.max_binding_array_elements_per_shader_stage = limits.max_binding_array_elements_per_shader_stage.max(2 * SLOTS as u32);
    }
}

/// Whether the live materials' textures are bound as an array.
pub fn binds_arrays(device: &wgpu::Device) -> bool {
    device.features().contains(wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING) && device.limits().max_binding_array_elements_per_shader_stage >= 2 * SLOTS as u32
}

/// How many live materials the view can draw in one texture set (more show as their texels).
pub fn limit(device: &wgpu::Device) -> usize {
    if binds_arrays(device) { MAX_SOURCES } else { FALLBACK_SOURCES }
}

/// How many entries the shader's source list and texture arrays have.
pub fn slots(device: &wgpu::Device) -> usize {
    if binds_arrays(device) { SLOTS } else { FALLBACK_SOURCES }
}

/// A shader that draws live materials: `head`, then live_view.wgsl and the way to read the
/// textures that suits the device.
pub fn shader(device: &wgpu::Device, head: &str) -> String {
    let (enable, slots) = if binds_arrays(device) { ("enable wgpu_binding_array;\n", include_str!("shaders/live_slots_array.wgsl")) } else { ("", include_str!("shaders/live_slots_four.wgsl")) };
    [enable, head, include_str!("shaders/live_view.wgsl"), slots].concat().replace("LIVE_N", &self::slots(device).to_string())
}

/// Texels the live pass works on at once, matching the compositor's.
pub const LIVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

/// One live material, as the view looks it up.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable, Debug)]
pub struct SourceGpu {
    /// Projection (1 surface, 2 UV), repeats per unit, then the cosine and sine of its turn.
    pub tex: [f32; 4],
    /// Shift across and up in repeats; then 1 when laid in hexagons to break up its repeats;
    /// then which channels the texture brings (1 roughness, 2 metalness).
    pub shift: [f32; 4],
    /// The height slider (0.5 flat).
    pub material: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LiveUniform {
    /// Live materials in use, then the texture set's size in texels.
    pub count: [f32; 4],
    pub sources: [SourceGpu; SLOTS],
}

/// A material laid this way, as the view looks it up: `None` when it can't be live (fixed to
/// the view, which moves).
pub fn gpu_of(t: &crate::brush::TexturePaint, maps: [bool; 2], grain: crate::brush_texture::Grain, height: f32) -> Option<SourceGpu> {
    let mode = match t.projection {
        crate::brush_texture::Projection::Surface => 1.0,
        crate::brush_texture::Projection::Uv => 2.0,
        crate::brush_texture::Projection::View => return None,
    };
    // Which maps it brings (1 roughness, 2 metalness), then its grain (4 along U, 8 along V).
    let maps = maps[0] as u32 as f32 + 2.0 * maps[1] as u32 as f32 + 4.0 * grain.code() as f32;
    Some(SourceGpu {
        tex: [mode, 1.0 / t.tile.max(1e-6), t.rotation.cos(), t.rotation.sin()],
        shift: [t.offset[0], t.offset[1], t.break_up as u32 as f32, maps],
        material: [height, 0.0, 0.0, 0.0],
    })
}

/// A layer's material, if it is live.
pub fn source_of(layer: &Layer) -> Option<(SourceGpu, crate::brush_texture::GpuTexture)> {
    let p = layer.placed.as_ref()?;
    let t = p.paint.texture.as_ref()?;
    if p.paint.decal || !layer.visible {
        return None;
    }
    Some((gpu_of(t, p.texture.maps, p.texture.grain, p.paint.material[2])?, p.texture.clone()))
}

/// A layer's placed material as one its strokes could have laid, for a fill painted on: it
/// stays live where it still shows.
pub fn stroked_of(layer: &Layer) -> Option<Stroked> {
    let p = layer.placed.as_ref()?;
    let paint = p.paint.texture?;
    if p.paint.decal || !p.paint.channels[0] {
        return None;
    }
    gpu_of(&paint, p.texture.maps, p.texture.grain, p.paint.material[2])?;
    Some(Stroked { source: p.source.clone(), texture: p.texture.clone(), paint, height: p.paint.material[2] })
}

/// A material a stroke laid in a paint layer.
#[derive(Clone)]
pub struct Stroked {
    /// What it was, to save and draw again on opening.
    pub source: crate::brush_texture::Source,
    pub texture: crate::brush_texture::GpuTexture,
    /// How it was laid on.
    pub paint: crate::brush::TexturePaint,
    /// The height slider.
    pub height: f32,
}

impl Stroked {
    pub fn gpu(&self) -> Option<SourceGpu> {
        gpu_of(&self.paint, self.texture.maps, self.texture.grain, self.height)
    }

    /// The same material, laid the same way.
    fn same(&self, o: &Stroked) -> bool {
        self.texture.colour == o.texture.colour && self.texture.height == o.texture.height && self.paint == o.paint && self.height == o.height
    }
}

/// The id map's format: one byte a texel, 0 for none.
pub const IDS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;

/// Which of a paint layer's materials each of its texels shows, made with the first stroke
/// that lays a live material on the layer. Strokes write it as they write the layer.
pub struct LayerIds {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// What ids 1, 2, .. stand for, in the order first laid. Only grows: an id undone or
    /// painted over stays, unused.
    pub table: std::cell::RefCell<Vec<Stroked>>,
}

impl LayerIds {
    /// All 0: no material anywhere.
    pub fn new(device: &wgpu::Device, size: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("layer live materials"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IDS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self { view: texture.create_view(&Default::default()), texture, table: Default::default() }
    }

    /// Write every texel's id, a byte each.
    pub fn upload(&self, queue: &wgpu::Queue, ids: &[u8]) {
        let size = self.texture.width();
        if ids.len() != (size * size) as usize {
            return;
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            ids,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size), rows_per_image: Some(size) },
            wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        );
    }

    /// Draw each material's texture again from what it was (on opening a project), with
    /// `draw`; one that can't be drawn any more is never live again.
    pub fn redraw(&self, mut draw: impl FnMut(&crate::brush_texture::Source) -> Option<crate::brush_texture::GpuTexture>) {
        for s in self.table.borrow_mut().iter_mut() {
            match draw(&s.source) {
                Some(t) => s.texture = t,
                None => s.paint.projection = crate::brush_texture::Projection::View,
            }
        }
    }

    /// The id `s` has in this layer, given one if it hasn't; 0 once the layer has 255.
    pub fn id_of(&self, s: Stroked) -> u32 {
        let mut table = self.table.borrow_mut();
        if let Some(i) = table.iter().position(|t| t.same(&s)) {
            return i as u32 + 1;
        }
        if table.len() >= 255 {
            return 0;
        }
        table.push(s);
        table.len() as u32
    }
}

/// What a texture set's view needs to draw its live materials.
pub struct Live {
    /// For every texel, the two live materials showing most, in 16 bits each, the one showing
    /// more in the low half: the material (1..=MAX_SOURCES, 0 none) in its top 4 bits and how
    /// much of it shows (0..4095) in its low 12 (see live.wgsl).
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub uniform: wgpu::Buffer,
    pub sources: Vec<crate::brush_texture::GpuTexture>,
    /// What `uniform` holds, to write it only when it changes.
    pub now: Vec<SourceGpu>,
    /// Changes when `sources` does, so the view binds them again.
    pub id: u64,
}

impl Live {
    pub fn new(device: &wgpu::Device, size: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("live materials"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: LIVE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("live materials"),
            size: size_of::<LiveUniform>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { texture, view, uniform, sources: Vec::new(), now: Vec::new(), id: next_id() }
    }

    /// Take on these live materials (top of the stack first), writing the uniform and
    /// changing `id` when they differ from last time.
    pub fn set_sources(&mut self, queue: &wgpu::Queue, size: u32, list: Vec<(SourceGpu, crate::brush_texture::GpuTexture)>) {
        let now: Vec<SourceGpu> = list.iter().map(|(s, _)| *s).collect();
        let same_views = list.len() == self.sources.len() && list.iter().zip(&self.sources).all(|((_, a), b)| a.colour == b.colour && a.height == b.height);
        if now == self.now && same_views {
            return;
        }
        let mut u = LiveUniform { count: [now.len() as f32, size as f32, 0.0, 0.0], ..Default::default() };
        u.sources[..now.len()].copy_from_slice(&now);
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
        if !same_views {
            self.id = next_id();
        }
        self.sources = list.into_iter().map(|(_, t)| t).collect();
        self.now = now;
    }
}

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// One step of the live pass, as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct StepParams {
    /// 0 clear, 1 paint layer, 2 fill layer, 3 paint layer with materials of its own (see
    /// [`LayerIds`]).
    pub kind: u32,
    /// The layer's live material (1..=MAX_SOURCES), 0 for none.
    pub id: u32,
    pub opacity: f32,
    pub mask_invert: u32,
    pub folder_mask_invert: u32,
    /// A fill layer: whether it paints colour.
    pub fill_cov: f32,
    pub _pad: [u32; 2],
    /// A paint layer's own materials: for each live material, the layer's id for it (0 none).
    pub locals: [u32; SLOTS],
}
