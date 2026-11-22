//! The brush engine: projection painting into paint layers and layer masks.
//!
//! A stroke starts by copying the layer it paints into `base` and clearing the stroke buffer.
//! Each frame the app turns pointer movement into dabs (screen-space ellipses) and
//! [`BrushEngine::paint`] draws the mesh in UV space so every texel tests itself against them
//! (see `shaders/brush.wgsl`). The shader marks the undo tiles it touches; when the stroke ends,
//! [`BrushEngine::end`] reads those marks back and saves the touched tiles of `base` as one undo
//! step.

use std::ops::Range;

use eframe::egui_wgpu::wgpu;
use glam::{Mat4, Vec3};

use crate::texset::{self, TileSnapshot, TILE};

/// Dabs per draw. A frame with more (a fast stroke with a tiny brush) draws several times.
const DABS_PER_PASS: usize = 512;
/// Tiles in a texture `size` square.
fn tile_count(size: u32) -> usize {
    ((size / TILE).max(1) * (size / TILE).max(1)) as usize
}

/// What a stroke needs at the size of the texture it paints: each set has its own, so these
/// are made again whenever a stroke starts on a set of another size.
struct Sized {
    size: u32,
    tiles: wgpu::Buffer,
    /// Tiles marked since the compositor last looked (see [`BrushEngine::frame_marks`]).
    frame_tiles: wgpu::Buffer,
    tiles_read: wgpu::Buffer,
    stroke_view: wgpu::TextureView,
    /// The painted textures as they were when the stroke started: colour (or mask), material,
    /// coverage...
    base: [(wgpu::Texture, wgpu::TextureView); 3],
    /// ...and alpha, effects and anisotropy, made when a stroke first paints a layer with them.
    base_extras: Option<[(wgpu::Texture, wgpu::TextureView); 3]>,
    /// A mask as it was, made when a stroke first paints a mask.
    base_mask: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl Sized {
    fn new(device: &wgpu::Device, size: u32) -> Self {
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: (tile_count(size) * 4) as u64, usage, mapped_at_creation: false })
        };
        let tiles = buffer("stroke tiles", wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC);
        let frame_tiles = buffer("stroke tiles this frame", wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let tiles_read = buffer("stroke tiles readback", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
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
        let stroke = texture("stroke", wgpu::TextureFormat::R32Float, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT);
        let [cf, mf, vf, ..] = texset::PAINT_FORMATS;
        let base = [("stroke base colour", cf), ("stroke base material", mf), ("stroke base coverage", vf)].map(|(label, format)| base_texture(device, size, label, format));
        Self { size, tiles, frame_tiles, tiles_read, stroke_view: stroke.create_view(&Default::default()), base, base_extras: None, base_mask: None }
    }

    /// The stroke's copy of alpha, effects and anisotropy, made the first time it's needed.
    fn ensure_extras(&mut self, device: &wgpu::Device) {
        if self.base_extras.is_none() {
            let [.., xf, ef, af] = texset::PAINT_FORMATS;
            let size = self.size;
            self.base_extras = Some([("stroke base alpha", xf), ("stroke base effects", ef), ("stroke base anisotropy", af)].map(|(label, format)| base_texture(device, size, label, format)));
        }
    }

    /// The copies, as many as `n` targets need (a mask's own when `mask`).
    fn bases(&self, n: usize, mask: bool) -> Vec<&wgpu::Texture> {
        if mask {
            return self.base_mask.iter().map(|(t, _)| t).collect();
        }
        self.base.iter().chain(self.base_extras.iter().flatten()).take(n).map(|(t, _)| t).collect()
    }
}

fn base_texture(device: &wgpu::Device, size: u32, label: &str, format: wgpu::TextureFormat) -> (wgpu::Texture, wgpu::TextureView) {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let v = t.create_view(&Default::default());
    (t, v)
}
const DIST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Dab {
    /// Viewport pixels.
    pub center: [f32; 2],
    /// Unit vector along the ellipse's squashed axis.
    pub axis: [f32; 2],
    /// Pixels.
    pub radius: f32,
    /// 1 is round; smaller flattens the dab along `axis`.
    pub squash: f32,
    /// The most this dab can add to the stroke, 0..1.
    pub strength: f32,
    /// How far each dab moves a texel towards `strength`, 0..1.
    pub flow: f32,
    /// The stamp's turn on screen as cosine and sine (see [`Paint::stamped`]).
    pub turn: [f32; 2],
    pub _pad: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Paint = 0,
    Erase = 1,
    Fill = 2,
    /// A fill that erases: everything the selection allows, at once.
    Clear = 3,
}

/// What a stroke lays down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub mode: Mode,
    /// sRGB colour, 0..1. For masks only red counts (the grey value).
    pub colour: [f32; 3],
    /// Roughness, metalness, height.
    pub material: [f32; 3],
    /// Colour, roughness, metalness, height.
    pub channels: [bool; 4],
    /// Glow: how strongly the paint lays down light of its own colour, 0 to 1, when the brush
    /// paints glow (`None` leaves glow as it is).
    pub glow: Option<f32>,
    /// Alpha: how solid the paint leaves the surface, 0 (see-through) to 1, when the brush
    /// paints alpha (`None` leaves it as it is).
    pub alpha: Option<f32>,
    /// Clear coat: how much glossy varnish the paint lays over the surface, 0 to 1, when the
    /// brush paints coat (`None` leaves it as it is).
    pub coat: Option<f32>,
    /// Sheen: the soft rim cloth and velvet have, 0 to 1 (`None` leaves it as it is).
    pub sheen: Option<f32>,
    /// Subsurface: light passing into the surface and out softened, 0 to 1 (`None` leaves it).
    pub subsurface: Option<f32>,
    /// Anisotropy: highlights stretched across a grain running the way the stroke goes, as in
    /// brushed metal, hair and satin, 0 to 1 (`None` leaves it).
    pub aniso: Option<f32>,
    pub hardness: f32,
    /// Fill mode only: the coverage the fill lays down.
    pub fill_opacity: f32,
    /// Paint with the brush texture (see [`BrushEngine::set_texture`]) instead of `colour`.
    pub texture: Option<TexturePaint>,
    /// Dabs are the stamp (see [`BrushEngine::set_stamp`]) rather than round.
    pub stamped: bool,
    /// The stroke shows through the grain (see [`BrushEngine::set_grain`]).
    pub grain: Option<GrainPaint>,
    /// One dab lays the decal (see [`BrushEngine::set_decal`]) across its square, in place of
    /// the colour, the texture and the tip.
    pub decal: bool,
    /// Dabs are solid squares (stretched by their squash into rectangles), for selecting.
    pub square: bool,
    /// Paint what the view showed (see [`BrushEngine::set_source`]) this many viewport pixels
    /// away, instead of the brush's colour: cloning and smudging.
    pub source: Option<[f32; 2]>,
    /// Smear the source along `source` rather than copying it from there.
    pub smear: bool,
    /// Paint the mirror images too: across each axis in the mask (x 1, y 2, z 4) through the
    /// point given, and every combination of them, so x and z together paint four ways.
    pub mirror: Option<(u32, [f32; 3])>,
}

/// How the grain is laid on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainPaint {
    /// Size of one repeat in model units.
    pub tile: f32,
    /// 0..1: how bare the grain's low points stay.
    pub depth: f32,
}

/// How the brush texture is laid on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexturePaint {
    pub projection: crate::brush_texture::Projection,
    /// Size of one repeat: model units (surface), UV units (UV) or physical pixels (view).
    pub tile: f32,
    /// Radians.
    pub rotation: f32,
    /// Shift across and up, in repeats.
    pub offset: [f32; 2],
}

/// Where the camera is, for projecting texels onto the screen.
#[derive(Clone, Copy)]
pub struct View {
    pub view_proj: Mat4,
    pub eye: Vec3,
    /// Viewport size in physical pixels.
    pub size: [u32; 2],
    /// Projecting straight along this direction (towards the eye), as a decal does, rather
    /// than spreading out from the eye.
    pub along: Option<Vec3>,
    /// `view_proj` places UVs rather than the model's points: painting on the texture laid
    /// flat, where nothing hides anything.
    pub flat: bool,
}

/// The mesh to draw: shared buffers and the index ranges of the texture set being painted.
pub struct MeshDraw<'a> {
    pub vertices: &'a wgpu::Buffer,
    pub indices: &'a wgpu::Buffer,
    pub ranges: Vec<Range<u32>>,
    /// Paint only these triangles (an index buffer and its index count). The whole mesh still
    /// hides what's behind it.
    pub only: Option<(&'a wgpu::Buffer, u32)>,
    /// Stand-ins, drawn after the rest (a vertex buffer of whole triangles and its vertex
    /// count): each paints its own texels (its UVs) but is placed on screen by its positions,
    /// unhidden and always facing the brush. A decal wrapping over a rounded edge unfolds the
    /// faces past it into its plane; in the flat view, the faces across a seam sit beside it.
    pub stand_ins: Option<(&'a wgpu::Buffer, u32)>,
}

/// What a stroke paints into.
pub enum Target<'a> {
    Layer(&'a texset::PaintPixels),
    Mask(&'a texset::Mask),
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    target: [f32; 4],
    colour: [f32; 4],
    material: [f32; 4],
    channels: [f32; 4],
    shape: [f32; 4],
    tex: [f32; 4],
    tip: [f32; 4],
    along: [f32; 4],
    /// The texture's shift, in repeats; then 1 when the brush paints glow, and alpha.
    shift: [f32; 4],
    /// The mirror's centre, then its axes as a mask (0 for none).
    mirror: [f32; 4],
    /// 1 when the brush paints clear coat, then how much; then the sheen and the subsurface
    /// it paints, -1 for none.
    coat: [f32; 4],
    /// The anisotropy it paints (-1 for none), then the stroke's way on screen (zero: along U).
    aniso: [f32; 4],
    /// 1 while drawing [`MeshDraw::stand_ins`].
    stand_in: [f32; 4],
}

struct Active {
    mask: bool,
    /// The painted layer's alpha, effects and anisotropy, which the stroke makes if it paints
    /// them and the layer has none yet.
    extras: Option<texset::ExtrasCell>,
    /// The textures being painted, with bytes per texel.
    targets: Vec<(wgpu::Texture, u32)>,
    views: Vec<wgpu::TextureView>,
}

struct DistTarget {
    size: [u32; 2],
    view_proj: [f32; 16],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

pub struct BrushEngine {
    layout: wgpu::BindGroupLayout,
    layer_pipeline: wgpu::RenderPipeline,
    /// For layers with only colour, material and coverage.
    layer3_pipeline: wgpu::RenderPipeline,
    mask_pipeline: wgpu::RenderPipeline,
    dist_pipeline: wgpu::RenderPipeline,
    dist_bg: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    dabs: wgpu::Buffer,
    sized: Sized,
    dist: Option<DistTarget>,
    no_dist: wgpu::TextureView,
    /// The brush texture's colour and surface (height, roughness, metalness).
    texture: (wgpu::TextureView, wgpu::TextureView),
    /// Whether the texture's roughness and metalness replace the brush's own.
    texture_maps: [bool; 2],
    /// The decal's colour and surface, and whether its roughness and metalness maps paint.
    decal: (wgpu::TextureView, wgpu::TextureView),
    decal_maps: [bool; 2],
    /// The tip's stamp and the grain; a white texel while they're unused.
    stamp: wgpu::TextureView,
    grain: wgpu::TextureView,
    white: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// Clamped at the edges, for decals.
    edge_sampler: wgpu::Sampler,
    active: Option<Active>,
    /// The next composite should cover the whole set (a stroke just started, or was put back).
    whole_next: bool,
    /// Where strokes can reach (see [`BrushEngine::set_selection`]).
    selection: Option<wgpu::TextureView>,
    /// The picture cloning and smudging paint from.
    source: Option<wgpu::TextureView>,
    /// Which way the stroke runs on screen (unit), for anisotropy's grain; zero until it moves.
    stroke_way: [f32; 2],
    /// Where the stroke's way was last measured from.
    stroke_from: Option<[f32; 2]>,
}

fn whole_layer(mode: Mode) -> bool {
    matches!(mode, Mode::Fill | Mode::Clear)
}

impl BrushEngine {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brush"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/brush.wgsl").into()),
        });

        let frag = wgpu::ShaderStages::FRAGMENT;
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let filterable = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let storage_buffer = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("brush layout"),
            entries: &[
                uniform_entry,
                storage_buffer(1, true),
                tex(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: frag,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::ReadWrite,
                        format: wgpu::TextureFormat::R32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                tex(4),
                tex(5),
                tex(6),
                storage_buffer(7, false),
                storage_buffer(19, false),
                filterable(8),
                filterable(9),
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: frag,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                filterable(11),
                filterable(12),
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: frag,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                filterable(14),
                filterable(15),
                tex(16),
                tex(17),
                tex(18),
            ],
        });
        // The distance pass renders into the texture the paint pass reads, so it gets a layout
        // of its own with just the camera.
        let dist_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("brush distance layout"),
            entries: &[uniform_entry],
        });

        let vertex_layout = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<crate::mesh::Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
        })];
        let pipeline = |label, layout: &wgpu::BindGroupLayout, vs, fs, targets: &[Option<wgpu::ColorTargetState>], depth: bool| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                ..Default::default()
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &vertex_layout,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: depth.then(|| wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let out = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let [cf, mf, vf, xf, ef, af] = texset::PAINT_FORMATS;
        let layer_pipeline = pipeline("brush layer", &layout, "vs_uv", "fs_layer", &[out(cf), out(mf), out(vf), out(xf), out(ef), out(af)], false);
        let layer3_pipeline = pipeline("brush layer", &layout, "vs_uv", "fs_layer3", &[out(cf), out(mf), out(vf)], false);
        let mask_pipeline = pipeline("brush mask", &layout, "vs_uv", "fs_mask", &[out(texset::MASK_FORMAT)], false);
        let dist_pipeline = pipeline("brush distance", &dist_layout, "vs_dist", "fs_dist", &[out(DIST_FORMAT)], true);

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brush uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dist_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brush distance"),
            layout: &dist_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let dabs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dabs"),
            size: (DABS_PER_PASS * size_of::<Dab>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };

        let white = crate::mesh::Image { width: 1, height: 1, rgba: vec![255; 4] };
        let white_view = crate::brush_texture::upload(device, queue, "white", &white);
        let plain = crate::brush_texture::GpuTexture::upload(device, queue, &crate::brush_texture::Pixels::from_image(white));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("brush texture"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let edge_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("decal"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });

        Self {
            layout,
            layer_pipeline,
            layer3_pipeline,
            mask_pipeline,
            dist_pipeline,
            dist_bg,
            uniforms,
            dabs,
            sized: Sized::new(device, texset::size()),
            dist: None,
            no_dist: texture("no distance", DIST_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default()),
            decal: (plain.colour.clone(), plain.height.clone()),
            decal_maps: [false; 2],
            texture: (plain.colour, plain.height),
            texture_maps: [false; 2],
            stamp: white_view.clone(),
            grain: white_view.clone(),
            white: white_view,
            selection: None,
            source: None,
            sampler,
            edge_sampler,
            active: None,
            whole_next: true,
            stroke_way: [0.0; 2],
            stroke_from: None,
        }
    }

    /// The texture strokes paint with when [`Paint::texture`] is set.
    /// Keep what strokes lay down inside a selection (white reaches, black doesn't), or let
    /// them reach everywhere.
    pub fn set_selection(&mut self, selection: Option<&wgpu::TextureView>) {
        self.selection = selection.cloned();
    }

    /// What the view shows, unlit, for clone and smudge to paint from.
    pub fn set_source(&mut self, source: Option<&wgpu::TextureView>) {
        self.source = source.cloned();
    }

    /// The brush texture as it is now, to put back after painting with another.
    pub fn texture(&self) -> crate::brush_texture::GpuTexture {
        crate::brush_texture::GpuTexture { colour: self.texture.0.clone(), height: self.texture.1.clone(), maps: self.texture_maps }
    }

    pub fn set_texture(&mut self, texture: &crate::brush_texture::GpuTexture) {
        self.texture = (texture.colour.clone(), texture.height.clone());
        self.texture_maps = texture.maps;
    }

    /// The picture a decal lays down when [`Paint::decal`] is set.
    pub fn set_decal(&mut self, decal: &crate::brush_texture::GpuTexture) {
        self.decal = (decal.colour.clone(), decal.height.clone());
        self.decal_maps = decal.maps;
    }

    /// Whether the decal's roughness and metalness replace the brush's own.
    pub fn decal_maps(&self) -> [bool; 2] {
        self.decal_maps
    }

    /// The stamp dabs lay down when [`Paint::stamped`] is set: greyscale, white paints.
    pub fn set_stamp(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, stamp: Option<&crate::mesh::Image>) {
        self.stamp = stamp.map_or_else(|| self.white.clone(), |img| crate::brush_texture::upload(device, queue, "brush stamp", img));
    }

    /// The grain strokes show through when [`Paint::grain`] is set: greyscale, tiling.
    pub fn set_grain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, grain: Option<&crate::mesh::Image>) {
        self.grain = grain.map_or_else(|| self.white.clone(), |img| crate::brush_texture::upload(device, queue, "brush grain", img));
    }

    /// Whether the brush texture's roughness and metalness replace the brush's own.
    pub fn texture_maps(&self) -> [bool; 2] {
        self.texture_maps
    }

    /// Start a stroke on `target`: remember how it looks now and clear the stroke buffer.
    pub fn begin(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: Target<'_>) {
        let (mask, targets, extras) = match target {
            Target::Layer(p) => (false, p.targets(), Some(p.extras_cell())),
            Target::Mask(m) => (true, vec![(m.texture.clone(), 1)], None),
        };
        texset::before_write(device, queue, &targets.iter().map(|(t, _)| t).collect::<Vec<_>>());
        let size = targets[0].0.width();
        if self.sized.size != size {
            self.sized = Sized::new(device, size);
        }
        if targets.len() > 3 {
            self.sized.ensure_extras(device);
        }
        if mask && self.sized.base_mask.is_none() {
            self.sized.base_mask = Some(base_texture(device, size, "stroke base mask", texset::MASK_FORMAT));
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke begin") });
        for ((tex, _), base) in targets.iter().zip(self.sized.bases(targets.len(), mask)) {
            enc.copy_texture_to_texture(tex.as_image_copy(), base.as_image_copy(), tex.size());
        }
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear stroke"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.sized.stroke_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        queue.write_buffer(&self.sized.tiles, 0, &vec![0u8; tile_count(size) * 4]);
        queue.write_buffer(&self.sized.frame_tiles, 0, &vec![0u8; tile_count(size) * 4]);
        self.whole_next = true;
        queue.submit([enc.finish()]);
        let views = targets.iter().map(|(t, _)| t.create_view(&Default::default())).collect();
        self.active = Some(Active { mask, extras, targets, views });
        self.stroke_way = [0.0; 2];
        self.stroke_from = None;
    }

    /// Put the target back as it was when the stroke started and clear the stroke, keeping it
    /// open: a decal being moved is painted afresh each time. Undo still covers everywhere it
    /// has been.
    pub fn restart(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(active) = &self.active else { return };
        // Everywhere it had painted changes back, not just this frame's tiles.
        self.whole_next = true;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke restart") });
        for ((tex, _), base) in active.targets.iter().zip(self.sized.bases(active.targets.len(), active.mask)) {
            enc.copy_texture_to_texture(base.as_image_copy(), tex.as_image_copy(), tex.size());
        }
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear stroke"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.sized.stroke_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        queue.submit([enc.finish()]);
    }

    /// Drop the stroke and put the target back as it was, leaving no undo step.
    pub fn cancel(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.restart(device, queue);
        self.active = None;
    }

    /// Give the layer being painted its alpha, effects and anisotropy textures, if it hasn't
    /// got them, and paint them from here on.
    fn add_extras(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(active) = &mut self.active else { return };
        if active.mask || active.targets.len() > 3 {
            return;
        }
        let Some(cell) = &active.extras else { return };
        let size = active.targets[0].0.width();
        let extras = cell.get_or_init(|| texset::Extras::new(device, size));
        self.sized.ensure_extras(device);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke extras") });
        for ((tex, bpp), (base, _)) in extras.textures().into_iter().zip(self.sized.base_extras.iter().flatten()) {
            // New, so empty: that's how the layer was before the stroke.
            enc.copy_texture_to_texture(tex.as_image_copy(), base.as_image_copy(), tex.size());
            active.targets.push((tex.clone(), bpp));
            active.views.push(tex.create_view(&Default::default()));
        }
        queue.submit([enc.finish()]);
    }

    /// Lay `dabs` (or, in fill mode, the whole of `mesh`) into the active stroke.
    pub fn paint(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshDraw<'_>, view: &View, paint: &Paint, dabs: &[Dab]) {
        if self.active.is_none() {
            return;
        }
        // Painting alpha, coat, sheen, subsurface or anisotropy for the first time on this
        // layer: make its textures for them now, empty, and the stroke's copy of them.
        let paints_extras = paint.alpha.is_some() || paint.coat.is_some() || paint.sheen.is_some() || paint.subsurface.is_some() || paint.aniso.is_some();
        if paints_extras && !matches!(paint.mode, Mode::Erase | Mode::Clear) {
            self.add_extras(device, queue);
        }
        let size = [view.size[0].max(1), view.size[1].max(1)];
        let mut u = Uniforms {
            view_proj: view.view_proj.to_cols_array_2d(),
            eye: view.eye.extend(0.0).to_array(),
            target: [size[0] as f32, size[1] as f32, 0.0, paint.mode as u32 as f32],
            colour: [paint.colour[0], paint.colour[1], paint.colour[2], paint.alpha.unwrap_or(1.0)],
            material: [paint.material[0], paint.material[1], paint.material[2], paint.glow.unwrap_or(0.0)],
            channels: paint.channels.map(|c| if c { 1.0 } else { 0.0 }),
            shape: {
                let maps = if paint.decal {
                    self.decal_maps
                } else if paint.texture.is_some() {
                    self.texture_maps
                } else {
                    [false; 2]
                };
                [paint.hardness, paint.fill_opacity, maps[0] as u32 as f32, maps[1] as u32 as f32]
            },
            tex: match paint.texture {
                _ if paint.source.is_some() => {
                    let [x, y] = paint.source.unwrap_or_default();
                    [if paint.smear { 6.0 } else { 5.0 }, 1.0, x, y]
                }
                _ if paint.decal => [4.0, 1.0, 1.0, 0.0],
                Some(t) => [t.projection.code() as f32, 1.0 / t.tile.max(1e-6), t.rotation.cos(), t.rotation.sin()],
                None => [0.0, 1.0, 1.0, 0.0],
            },
            tip: {
                let (repeat, depth) = paint.grain.map_or((1.0, 0.0), |g| (1.0 / g.tile.max(1e-6), g.depth.clamp(0.0, 1.0)));
                let tip = if paint.decal || paint.square { 2.0 } else { paint.stamped as u32 as f32 };
                [tip, crate::brush_tip::TIP as f32, repeat, depth]
            },
            // The texture's shift, then whether the brush paints glow.
            shift: {
                let [x, y] = paint.texture.map_or([0.0; 2], |t| t.offset);
                [x, y, paint.glow.is_some() as u32 as f32, paint.alpha.is_some() as u32 as f32]
            },
            mirror: paint.mirror.map_or([0.0; 4], |(mask, c)| [c[0], c[1], c[2], mask as f32]),
            // Coat on and how much; then sheen and subsurface, each -1 when not painted.
            coat: [paint.coat.is_some() as u32 as f32, paint.coat.unwrap_or(0.0), paint.sheen.unwrap_or(-1.0), paint.subsurface.unwrap_or(-1.0)],
            aniso: {
                // The way the stroke is going: from where it was a few pixels back to its newest
                // dab (a batch often holds just one), or as it last went.
                if let Some(b) = dabs.last() {
                    let from = self.stroke_from.or(dabs.first().map(|a| a.center)).unwrap_or(b.center);
                    let d = [b.center[0] - from[0], b.center[1] - from[1]];
                    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                    if len > 3.0 {
                        self.stroke_way = [d[0] / len, d[1] / len];
                        self.stroke_from = Some(b.center);
                    } else if self.stroke_from.is_none() {
                        self.stroke_from = Some(from);
                    }
                }
                let way = if whole_layer(paint.mode) { [0.0; 2] } else { self.stroke_way };
                [paint.aniso.unwrap_or(-1.0), way[0], way[1], 0.0]
            },
            along: if view.flat { [0.0, 0.0, 0.0, 2.0] } else { view.along.map_or([0.0; 4], |d| d.normalize_or(Vec3::Z).extend(1.0).to_array()) },
            stand_in: [0.0; 4],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        let whole = matches!(paint.mode, Mode::Fill | Mode::Clear);
        if !whole && !view.flat {
            self.ensure_distance(device, queue, mesh, view, size);
        }

        // A fill never reads the distance buffer, but the bind group still needs a texture there.
        let dist = self.dist.as_ref().map(|d| &d.color).unwrap_or(&self.no_dist);
        let active = self.active.as_ref().expect("checked above");
        let base_extra = |i: usize| self.sized.base_extras.as_ref().map(|b| &b[i].1).unwrap_or(&self.white);
        let ink = if paint.decal { (&self.decal.0, &self.decal.1) } else { (&self.texture.0, &self.texture.1) };
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brush"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.dabs.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(dist) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.sized.stroke_view) },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(match (&self.sized.base_mask, active.mask) {
                        (Some((_, v)), true) => v,
                        _ => &self.sized.base[0].1,
                    }),
                },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.sized.base[1].1) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&self.sized.base[2].1) },
                wgpu::BindGroupEntry { binding: 16, resource: wgpu::BindingResource::TextureView(base_extra(0)) },
                wgpu::BindGroupEntry { binding: 17, resource: wgpu::BindingResource::TextureView(base_extra(1)) },
                wgpu::BindGroupEntry { binding: 18, resource: wgpu::BindingResource::TextureView(base_extra(2)) },
                wgpu::BindGroupEntry { binding: 7, resource: self.sized.tiles.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 19, resource: self.sized.frame_tiles.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(ink.0) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(ink.1) },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 11, resource: wgpu::BindingResource::TextureView(&self.stamp) },
                wgpu::BindGroupEntry { binding: 12, resource: wgpu::BindingResource::TextureView(&self.grain) },
                wgpu::BindGroupEntry { binding: 13, resource: wgpu::BindingResource::Sampler(&self.edge_sampler) },
                wgpu::BindGroupEntry { binding: 14, resource: wgpu::BindingResource::TextureView(self.selection.as_ref().unwrap_or(&self.white)) },
                wgpu::BindGroupEntry { binding: 15, resource: wgpu::BindingResource::TextureView(self.source.as_ref().unwrap_or(&self.white)) },
            ],
        });

        let chunks: Vec<&[Dab]> = if whole { vec![&[]] } else { dabs.chunks(DABS_PER_PASS).collect() };
        for chunk in chunks {
            u.target[2] = chunk.len() as f32;
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
            if !chunk.is_empty() {
                queue.write_buffer(&self.dabs, 0, bytemuck::cast_slice(chunk));
            }
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("brush") });
            let timer = crate::stats::timestamps(if whole { "Fill" } else { "Brush dabs" });
            {
                let attachments: Vec<_> = active
                    .views
                    .iter()
                    .map(|view| {
                        Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                        })
                    })
                    .collect();
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("brush"),
                    color_attachments: &attachments,
                    timestamp_writes: timer.as_ref().map(crate::stats::Slot::render),
                    ..Default::default()
                });
                pass.set_pipeline(if active.mask {
                    &self.mask_pipeline
                } else if active.targets.len() > 3 {
                    &self.layer_pipeline
                } else {
                    &self.layer3_pipeline
                });
                pass.set_bind_group(0, &bg, &[]);
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                match mesh.only {
                    Some((only, count)) => {
                        pass.set_index_buffer(only.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..count, 0, 0..1);
                    }
                    None => {
                        pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                        for range in &mesh.ranges {
                            pass.draw_indexed(range.clone(), 0, 0..1);
                        }
                    }
                }
            }
            queue.submit([enc.finish()]);
            // Stand-ins in a pass of their own after, so they never race the real faces for a
            // texel: each takes the stroke as the real faces left it.
            if let Some((buffer, count)) = mesh.stand_ins.filter(|(_, n)| *n > 0 && !whole) {
                u.stand_in[0] = 1.0;
                queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
                u.stand_in[0] = 0.0;
                let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("brush stand-ins") });
                {
                    let attachments: Vec<_> = active
                        .views
                        .iter()
                        .map(|view| {
                            Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                            })
                        })
                        .collect();
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("brush stand-ins"), color_attachments: &attachments, ..Default::default() });
                    pass.set_pipeline(if active.mask {
                        &self.mask_pipeline
                    } else if active.targets.len() > 3 {
                        &self.layer_pipeline
                    } else {
                        &self.layer3_pipeline
                    });
                    pass.set_bind_group(0, &bg, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..count, 0..1);
                }
                queue.submit([enc.finish()]);
            }
        }
    }

    /// While a stroke is painting: the size of what it paints and the tiles it has marked since
    /// this was last asked, for the compositor to work on only those (it clears them). `None`
    /// when the whole set needs compositing.
    pub fn frame_marks(&mut self) -> Option<(u32, wgpu::Buffer)> {
        self.active.as_ref()?;
        if std::mem::take(&mut self.whole_next) {
            return None;
        }
        Some((self.sized.size, self.sized.frame_tiles.clone()))
    }

    /// Finish the stroke. Returns the undo step for it, or `None` when it changed nothing.
    pub fn end(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<TileSnapshot> {
        let active = self.active.take()?;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke tiles") });
        let sized = &self.sized;
        enc.copy_buffer_to_buffer(&sized.tiles, 0, &sized.tiles_read, 0, (tile_count(sized.size) * 4) as u64);
        queue.submit([enc.finish()]);
        sized.tiles_read.slice(..).map_async(wgpu::MapMode::Read, |r| {
            if let Err(e) = r {
                log::error!("reading stroke tiles failed: {e}");
            }
        });
        if let Err(e) = device.poll(wgpu::PollType::wait_indefinitely()) {
            log::error!("waiting for stroke tiles failed: {e}");
            return None;
        }
        let flags: Vec<u32> = {
            let Ok(mapped) = sized.tiles_read.slice(..).get_mapped_range() else { return None };
            bytemuck::cast_slice(&mapped).to_vec()
        };
        sized.tiles_read.unmap();
        let n = (sized.size / TILE).max(1);
        let touched: Vec<[u32; 2]> =
            flags.iter().enumerate().filter(|(_, f)| **f != 0).map(|(i, _)| [i as u32 % n, i as u32 / n]).collect();
        if touched.is_empty() {
            return None;
        }
        let sources = sized.bases(active.targets.len(), active.mask);
        Some(TileSnapshot::capture_from(device, queue, &sources, active.targets, touched))
    }

    /// Render the camera's distance to the nearest surface, unless the camera hasn't moved.
    fn ensure_distance(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshDraw<'_>, view: &View, size: [u32; 2]) {
        let key = view.view_proj.to_cols_array();
        if self.dist.as_ref().is_some_and(|d| d.size == size && d.view_proj == key) {
            return;
        }
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let make = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let target = match self.dist.take() {
            Some(d) if d.size == size => DistTarget { view_proj: key, ..d },
            _ => DistTarget {
                size,
                view_proj: key,
                color: make("brush distance", DIST_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING),
                depth: make("brush depth", DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT),
            },
        };
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("brush distance") });
        let timer = crate::stats::timestamps("Brush depth");
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("brush distance"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 1e30, g: 0.0, b: 0.0, a: 0.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer.as_ref().map(crate::stats::Slot::render),
                ..Default::default()
            });
            pass.set_pipeline(&self.dist_pipeline);
            pass.set_bind_group(0, &self.dist_bg, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            // Every material occludes, not just the one being painted.
            let count = (mesh.indices.size() / 4) as u32;
            pass.draw_indexed(0..count, 0, 0..1);
        }
        queue.submit([enc.finish()]);
        self.dist = Some(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;
    use crate::texset::tests::{gpu, read_texel};
    use crate::texset::size;
    use eframe::egui_wgpu::wgpu::util::DeviceExt;

    /// A 2 x 2 square facing +Z with UVs over the whole texture, seen from +Z.
    fn quad(device: &wgpu::Device) -> (wgpu::Buffer, wgpu::Buffer, View) {
        let v = |x: f32, y: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)];
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view_proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        (vb, ib, View { view_proj, eye, size: [256, 256], along: None, flat: false })
    }

    fn paint() -> Paint {
        Paint { mode: Mode::Paint, colour: [1.0, 0.0, 0.0], material: [0.2, 1.0, 0.5], channels: [true, true, false, false], glow: None, alpha: None, coat: None, sheen: None, subsurface: None, aniso: None, hardness: 0.8, fill_opacity: 1.0, texture: None, stamped: false, grain: None, decal: false, square: false, source: None, smear: false, mirror: None }
    }

    #[test]
    fn a_stand_in_paints_its_own_texels_where_it_stands() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        // A triangle whose texels are in the texture's top-left corner, standing in the middle
        // of the screen where the dab is.
        let v = |x: f32, y: f32, u: f32, w: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], tangent: [1.0, 0.0, 0.0, 1.0] };
        let stand = [v(-0.5, -0.5, 0.0, 0.0), v(0.5, -0.5, 0.1, 0.0), v(0.0, 0.5, 0.0, 0.1)];
        let sb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&stand), usage: wgpu::BufferUsages::VERTEX });
        let corner = (size() as f32 * 0.04) as u32;
        for (with, painted) in [(false, false), (true, true)] {
            let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: with.then_some((&sb, 3)) };
            let pixels = texset::PaintPixels::new(&device, size());
            let mut brush = BrushEngine::new(&device, &queue);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
            brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
            let mid = size() / 2;
            assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 255, "the real face under the dab painted");
            assert_eq!(read_texel(&device, &queue, &pixels.color, corner, corner, 4)[3] > 0, painted, "corner painted only through the stand-in ({with})");
        }
    }

    #[test]
    fn dab_paints_where_the_camera_looks_and_undo_restores() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);

        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255], "centre painted red");
        assert_eq!(read_texel(&device, &queue, &pixels.color, 10, 10, 4)[3], 0, "corner untouched");
        let cov = read_texel(&device, &queue, &pixels.cov, mid, mid, 4);
        assert_eq!((cov[0], cov[1]), (255, 0), "roughness covered, metalness not");

        let undo = brush.end(&device, &queue).expect("the stroke changed something");
        assert!(undo.bytes() > 0);
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "undo clears the dab");
    }

    /// A layer has no alpha, effects or anisotropy textures until a stroke paints one; the
    /// stroke that makes them paints them, and undo leaves them empty again.
    #[test]
    fn alpha_textures_are_made_when_first_painted() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        let mid = size() / 2;

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        brush.end(&device, &queue).expect("painted");
        assert!(pixels.extras().is_none(), "colour alone makes no alpha texture");
        assert_eq!(pixels.textures().len(), 3);

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &Paint { alpha: Some(0.25), ..paint() }, &[dab]);
        let extras = pixels.extras().expect("painting alpha makes the textures");
        let alpha = read_texel(&device, &queue, &extras.extra, mid, mid, 4);
        assert_eq!((alpha[0], alpha[1]), (64, 255), "alpha a quarter, fully covered");
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255], "colour kept");
        let undo = brush.end(&device, &queue).expect("painted");
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &extras.extra, mid, mid, 4)[1], 0, "undo takes the alpha away");
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255], "and leaves the colour from before");
    }

    /// Masks are one channel: painting black hides, undo shows again, and painting a layer
    /// after a mask (one stroke copy each) still works.
    #[test]
    fn paints_masks_and_undo_restores_them() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let mask = texset::Mask::white(&device, &queue, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        let mid = size() / 2;
        brush.begin(&device, &queue, Target::Mask(&mask));
        brush.paint(&device, &queue, &mesh, &view, &Paint { colour: [0.0; 3], ..paint() }, &[dab]);
        assert_eq!(read_texel(&device, &queue, &mask.texture, mid, mid, 1)[0], 0, "painted black");
        assert_eq!(read_texel(&device, &queue, &mask.texture, 10, 10, 1)[0], 255, "corner still white");
        let undo = brush.end(&device, &queue).expect("painted");
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &mask.texture, mid, mid, 1)[0], 255, "undo shows it again");

        let pixels = texset::PaintPixels::new(&device, size());
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255]);
        brush.end(&device, &queue);
    }

    /// One engine paints layers of different sizes in turn (materials with sizes of their
    /// own), the dab landing in the same place on each and undo covering it.
    #[test]
    fn paints_layers_of_any_size() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let mut brush = BrushEngine::new(&device, &queue);
        for n in [512, 2048, 512] {
            let pixels = texset::PaintPixels::new(&device, n);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
            brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
            assert_eq!(read_texel(&device, &queue, &pixels.color, n / 2, n / 2, 4), vec![255, 0, 0, 255], "centre painted at {n}");
            assert_eq!(read_texel(&device, &queue, &pixels.color, n / 20, n / 20, 4)[3], 0, "corner untouched at {n}");
            let undo = brush.end(&device, &queue).expect("the stroke changed something");
            undo.restore(&device, &queue);
            assert_eq!(read_texel(&device, &queue, &pixels.color, n / 2, n / 2, 4)[3], 0, "undo clears the dab at {n}");
        }
    }

    #[test]
    fn stamped_dabs_paint_the_stamp_turned_to_their_angle() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // White on the left half, black on the right.
        let n = 64u32;
        let rgba = (0..n * n).flat_map(|i| if i % n < n / 2 { [255u8; 4] } else { [0, 0, 0, 255] }).collect();
        brush.set_stamp(&device, &queue, Some(&crate::mesh::Image { width: n, height: n, rgba }));
        let stamped = Paint { stamped: true, ..paint() };
        let mid = size() / 2;
        // About ten texels to a screen pixel, so 100 texels is well inside a 20 px dab.
        let (left, right) = (mid - 100, mid + 100);
        for (turn, painted, bare) in [([1.0, 0.0], left, right), ([-1.0, 0.0], right, left)] {
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, turn, ..Default::default() };
            brush.paint(&device, &queue, &mesh, &view, &stamped, &[dab]);
            assert_eq!(read_texel(&device, &queue, &pixels.color, painted, mid, 4)[3], 255, "turn {turn:?}: the white half paints");
            assert_eq!(read_texel(&device, &queue, &pixels.color, bare, mid, 4)[3], 0, "turn {turn:?}: the black half doesn't");
            brush.end(&device, &queue).expect("painted").restore(&device, &queue);
        }
    }

    #[test]
    fn a_decal_lands_its_picture_and_moving_it_leaves_nothing_behind() {
        let (device, queue) = gpu();
        let (vb, ib, _) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // 8 x 8: the left half opaque red, the right half see-through.
        let rgba = (0..64).flat_map(|i| if i % 8 < 4 { [255, 0, 0, 255] } else { [0, 0, 255, 0] }).collect();
        let px = crate::brush_texture::Pixels::from_image(crate::mesh::Image { width: 8, height: 8, rgba });
        brush.set_decal(&crate::brush_texture::GpuTexture::upload(&device, &queue, &px));
        let decal = Paint { decal: true, colour: [0.0, 1.0, 0.0], ..paint() };
        // A texel of the square at a point on it (the quad's UVs run x right, y down).
        let texel = |x: f32, y: f32| (((x + 1.0) * 0.5 * size() as f32) as u32, ((1.0 - y) * 0.5 * size() as f32) as u32);
        let alpha = |x: f32, y: f32| {
            let (u, v) = texel(x, y);
            read_texel(&device, &queue, &pixels.color, u, v, 4)
        };

        brush.begin(&device, &queue, Target::Layer(&pixels));
        let at = crate::decal::Placed::new(Vec3::ZERO, Vec3::Z, Vec3::Y, 1.0, 0.0, 1.0);
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        assert_eq!(alpha(-0.25, 0.0), vec![255, 0, 0, 255], "the picture's red, not the brush colour");
        assert_eq!(alpha(0.25, 0.0)[3], 0, "its see-through half lays nothing");
        assert_eq!(alpha(-0.75, 0.0)[3], 0, "nothing outside it");

        // Slid right: painted afresh, and the old spot is clean again.
        brush.restart(&device, &queue);
        let moved = at.moved_to(Vec3::new(0.5, 0.0, 0.0), Vec3::Z);
        brush.paint(&device, &queue, &mesh, &moved.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        assert_eq!(alpha(-0.25, 0.0)[3], 0, "the old spot is clean");
        assert_eq!(alpha(0.25, 0.0)[3], 255, "the new spot is painted");

        let undo = brush.end(&device, &queue).expect("it painted");
        undo.restore(&device, &queue);
        assert_eq!(alpha(0.25, 0.0)[3], 0, "one undo takes it all back");

        // Removing one leaves the layer as it was.
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        brush.cancel(&device, &queue);
        assert_eq!(alpha(-0.25, 0.0)[3], 0, "removed");
    }

    #[test]
    fn grain_keeps_paint_off_its_low_points_until_pushed() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // All low point.
        brush.set_grain(&device, &queue, Some(&crate::mesh::Image { width: 4, height: 4, rgba: [0, 0, 0, 255].repeat(16) }));
        let mid = size() / 2;
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        for (depth, alpha) in [(1.0, 0), (0.5, 255)] {
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let grained = Paint { grain: Some(GrainPaint { tile: 0.5, depth }), ..paint() };
            brush.paint(&device, &queue, &mesh, &view, &grained, &[dab]);
            assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], alpha, "depth {depth}");
            if let Some(undo) = brush.end(&device, &queue) {
                undo.restore(&device, &queue);
            }
        }
    }

    #[test]
    fn opacity_caps_overlapping_dabs_and_erase_removes() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let mid = size() / 2;
        let half = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 0.5, flow: 1.0, ..Default::default() };

        brush.begin(&device, &queue, Target::Layer(&pixels));
        for _ in 0..5 {
            brush.paint(&device, &queue, &mesh, &view, &paint(), &[half, half]);
        }
        let a = read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3];
        assert!((a as i32 - 128).abs() <= 1, "one stroke at 50% stays at 50%, got {a}");
        brush.end(&device, &queue);

        let erase = Paint { mode: Mode::Erase, ..paint() };
        let full = Dab { strength: 1.0, ..half };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &erase, &[full]);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "erased");
        brush.end(&device, &queue);
    }

    #[test]
    fn texture_paints_its_colours_and_skips_see_through_parts() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        // 8 x 8: the left half opaque red, the right half see-through blue.
        let mut rgba = Vec::new();
        for _ in 0..8 {
            for x in 0..8 {
                rgba.extend_from_slice(if x < 4 { &[255, 0, 0, 255] } else { &[0, 0, 255, 0] });
            }
        }
        let img = crate::mesh::Image { width: 8, height: 8, rgba };
        let tex = crate::brush_texture::GpuTexture::upload(&device, &queue, &crate::brush_texture::Pixels::from_image(img));
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.set_texture(&tex);
        let textured = Paint {
            mode: Mode::Fill,
            colour: [0.0, 1.0, 0.0],
            texture: Some(TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 1.0, rotation: 0.0, offset: [0.0; 2] }),
            ..paint()
        };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &textured, &[]);
        let left = read_texel(&device, &queue, &pixels.color, size() / 4, size() / 2, 4);
        assert_eq!(left, vec![255, 0, 0, 255], "the texture's red, not the brush colour");
        let right = read_texel(&device, &queue, &pixels.color, size() * 3 / 4, size() / 2, 4);
        assert_eq!(right[3], 0, "nothing lands where the texture is see-through");
        brush.end(&device, &queue);
    }

    #[test]
    fn only_the_chosen_triangles_are_painted() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        // The first of the quad's two triangles: below the diagonal from (-1,-1) to (1,1).
        let first = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[0u32, 1, 2]),
            usage: wgpu::BufferUsages::INDEX,
        });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: Some((&first, 3)), stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 400.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        assert_eq!(read_texel(&device, &queue, &pixels.color, size() * 3 / 4, size() * 3 / 4, 4)[3], 255, "chosen triangle painted");
        assert_eq!(read_texel(&device, &queue, &pixels.color, size() / 4, size() / 4, 4)[3], 0, "the other one left alone");
        brush.end(&device, &queue);
    }

    #[test]
    fn hidden_surfaces_are_not_painted() {
        let (device, queue) = gpu();
        let (_, _, view) = quad(&device);
        // The painted square at z = 0, and a smaller square in front of its middle (another
        // material, not painted) that hides it from the camera.
        let v = |x: f32, y: f32, z: f32| Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0, 0.0), v(1.0, -1.0, 0.0), v(1.0, 1.0, 0.0), v(-1.0, 1.0, 0.0), v(-0.3, -0.3, 1.0), v(0.3, -0.3, 1.0), v(0.3, 0.3, 1.0), v(-0.3, 0.3, 1.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        // Covers the whole view.
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 400.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "hidden middle stays clean");
        assert_eq!(read_texel(&device, &queue, &pixels.color, 40, 40, 4)[3], 255, "visible corner painted");
        brush.end(&device, &queue);
    }

    #[test]
    fn a_decal_stops_at_the_first_surface_it_meets() {
        let (device, queue) = gpu();
        // The painted square at z = 0, and a smaller one (not painted) just in front of its middle.
        let v = |x: f32, y: f32, z: f32| Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0, 0.0), v(1.0, -1.0, 0.0), v(1.0, 1.0, 0.0), v(-1.0, 1.0, 0.0), v(-0.3, -0.3, 0.5), v(0.3, -0.3, 0.5), v(0.3, 0.3, 0.5), v(-0.3, 0.3, 0.5)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let at = crate::decal::Placed::new(Vec3::ZERO, Vec3::Z, Vec3::Y, 1.6, 0.0, 1.0);
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &Paint { decal: true, ..paint() }, &[crate::decal::Placed::dab(1.0)]);
        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "hidden middle stays clean");
        let edge = (size() as f32 * 0.25) as u32;
        assert_eq!(read_texel(&device, &queue, &pixels.color, edge, mid, 4)[3], 255, "the rest of it lands");
        brush.end(&device, &queue);
    }

    #[test]
    fn maps_are_padded_past_island_edges() {
        let (device, queue) = gpu();
        // One triangle covering the left half of the UV square only.
        let v = |u: f32, w: f32| Vertex { pos: [u, w, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(0.0, 0.0), v(0.5, 0.0), v(0.5, 1.0), v(0.0, 1.0)];
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mut comp = texset::Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("Test"), size());
        // Green inside the island, blue outside it: the blue must never show.
        let layer = texset::Layer::paint(&device, "p", size());
        let mut rgba = Vec::with_capacity((size() * size() * 4) as usize);
        for _ in 0..size() {
            for x in 0..size() {
                rgba.extend_from_slice(if x < size() / 2 { &[10, 200, 30, 255] } else { &[0, 0, 255, 255] });
            }
        }
        queue.write_texture(
            layer.pixels.as_ref().unwrap().color.as_image_copy(),
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size() * 4), rows_per_image: Some(size()) },
            wgpu::Extent3d { width: size(), height: size(), depth_or_array_layers: 1 },
        );
        set.layers = vec![layer];
        comp.update(&device, &queue, &mut set);
        let color = set.output_textures()[0].clone();
        assert_eq!(read_texel(&device, &queue, &color, size() * 3 / 4, size() / 2, 4), vec![0, 0, 255, 0], "unpadded first");
        comp.set_islands(&device, &queue, &mut set, &vb, &ib, &[0..6]);
        comp.update(&device, &queue, &mut set);
        let px = read_texel(&device, &queue, &color, size() * 3 / 4, size() / 2, 4);
        assert_eq!(px, vec![10, 200, 30, 0], "outside the island takes the nearest island colour");
    }
}
