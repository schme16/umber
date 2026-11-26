//! Live materials: a material laid on the model is drawn sharp in the view at any zoom, not
//! just as sharp as the texture set's texels.
//!
//! The stack is still put together in texels, and that is what filters, following masks,
//! undo and export read. Alongside it, a pass over the same tiles works out for every texel
//! which live material shows most at the top of the stack, and how much of it shows (see
//! `live.wgsl`). The view then looks that material up per screen pixel, the same way the brush
//! laid it, and adds what the texels couldn't hold: the difference between the material seen
//! at the pixel's size and at the texel's (see `viewport.wgsl`). Zoomed out, the two are the
//! same and nothing is added.
//!
//! A layer is live while it holds a material placed across it (a fill a texture laid, which
//! can still be moved, sized and turned), projected onto the surface or the UVs.

use crate::texset::Layer;
use eframe::egui_wgpu::wgpu;

/// Live materials the view can draw in one texture set; others show as their texels.
pub const MAX_SOURCES: usize = 4;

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
    pub sources: [SourceGpu; MAX_SOURCES],
}

/// A layer's material, if it is live.
pub fn source_of(layer: &Layer) -> Option<(SourceGpu, crate::brush_texture::GpuTexture)> {
    let p = layer.placed.as_ref()?;
    let t = p.paint.texture.as_ref()?;
    if p.paint.decal || !layer.visible {
        return None;
    }
    let mode = match t.projection {
        crate::brush_texture::Projection::Surface => 1.0,
        crate::brush_texture::Projection::Uv => 2.0,
        crate::brush_texture::Projection::View => return None,
    };
    let maps = p.texture.maps[0] as u32 as f32 + 2.0 * p.texture.maps[1] as u32 as f32;
    Some((
        SourceGpu {
            tex: [mode, 1.0 / t.tile.max(1e-6), t.rotation.cos(), t.rotation.sin()],
            shift: [t.offset[0], t.offset[1], t.break_up as u32 as f32, maps],
            material: [p.paint.material[2], 0.0, 0.0, 0.0],
        },
        p.texture.clone(),
    ))
}

/// What a texture set's view needs to draw its live materials.
pub struct Live {
    /// For every texel: the live material showing most (1..=MAX_SOURCES, 0 none) in the top
    /// 8 bits and how much of it shows (0..65535) in the low 16.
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
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("live materials"),
            size: size_of::<LiveUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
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
    /// 0 clear, 1 paint layer, 2 fill layer.
    pub kind: u32,
    /// The layer's live material (1..=MAX_SOURCES), 0 for none.
    pub id: u32,
    pub opacity: f32,
    pub mask_invert: u32,
    pub folder_mask_invert: u32,
    /// A fill layer: whether it paints colour.
    pub fill_cov: f32,
    pub _pad: [u32; 2],
}
