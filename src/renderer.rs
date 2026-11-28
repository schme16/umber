//! 3D viewport renderer. Draws the model into an offscreen MSAA target which egui then
//! shows as an image, so the floating panels sit on top of a full-bleed viewport.

use eframe::egui_wgpu::{self, wgpu};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::mesh::{Mesh, Vertex};
use std::rc::Rc;

use crate::texset::{Mask, TextureSet};

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Lit = 0,
    Colour = 1,
    UvCheck = 2,
    Normals = 3,
    /// Lit, with the UVs' stretch over it as a heat map.
    Stretch = 4,
    /// One channel of the material on its own, as grey (glow as its colour).
    Roughness = 5,
    Metal = 6,
    Height = 7,
    Occlusion = 8,
    Glow = 9,
    Alpha = 10,
    /// What was baked from the model, as grey: the app binds the bake as the overlay.
    Curvature = 11,
    Thickness = 12,
    BakedOcclusion = 13,
    /// The world-space normal the bake made, in its own colours.
    BakedNormal = 14,
    /// The colour each part of the bake was given, in its own colours.
    ColourId = 15,
}

impl ViewMode {
    /// Every view, in the order the cycle key steps through them.
    pub const ALL: [ViewMode; 16] = [
        ViewMode::Lit,
        ViewMode::Colour,
        ViewMode::Roughness,
        ViewMode::Metal,
        ViewMode::Height,
        ViewMode::Occlusion,
        ViewMode::Glow,
        ViewMode::Alpha,
        ViewMode::Normals,
        ViewMode::Curvature,
        ViewMode::Thickness,
        ViewMode::BakedOcclusion,
        ViewMode::BakedNormal,
        ViewMode::ColourId,
        ViewMode::UvCheck,
        ViewMode::Stretch,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ViewMode::Lit => "Lit",
            ViewMode::Colour => "Colour",
            ViewMode::UvCheck => "UV check",
            ViewMode::Normals => "Normals",
            ViewMode::Stretch => "Stretch",
            ViewMode::Roughness => "Roughness",
            ViewMode::Metal => "Metal",
            ViewMode::Height => "Height",
            ViewMode::Occlusion => "Occlusion",
            ViewMode::Glow => "Glow",
            ViewMode::Alpha => "Alpha",
            ViewMode::Curvature => "Curvature",
            ViewMode::Thickness => "Thickness",
            ViewMode::BakedOcclusion => "Baked occlusion",
            ViewMode::BakedNormal => "Baked normal",
            ViewMode::ColourId => "Colour ID",
        }
    }

    /// The view after this one in the cycle, or the one before.
    pub fn step(self, back: bool) -> ViewMode {
        let at = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(at + Self::ALL.len() + if back { Self::ALL.len() - 1 } else { 1 }) % Self::ALL.len()]
    }

    /// A view that shows one map of what was baked, which the app binds as the overlay.
    pub fn is_bake(self) -> bool {
        matches!(self, ViewMode::Curvature | ViewMode::Thickness | ViewMode::BakedOcclusion | ViewMode::BakedNormal | ViewMode::ColourId)
    }

    /// A bake shown in colours of its own rather than grey.
    pub fn is_colour_bake(self) -> bool {
        matches!(self, ViewMode::BakedNormal | ViewMode::ColourId)
    }

    /// What the shader draws: a bake is the colour view with the bake laid over it.
    fn shader_mode(self) -> u32 {
        if self.is_bake() { ViewMode::Colour as u32 } else { self as u32 }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    key_dir: [f32; 4],
    fill_dir: [f32; 4],
    /// mask overlay, mask inverted, view mode, unused
    params: [f32; 4],
    /// exposure, unused...
    misc: [f32; 4],
    /// The rig's light colours times their strength, and the ambient sky and ground.
    key_col: [f32; 4],
    fill_col: [f32; 4],
    rim_col: [f32; 4],
    sky: [f32; 4],
    ground: [f32; 4],
    /// Environment: on, its last mip level, blur 0..1, shown behind the model.
    env: [f32; 4],
    /// The environment's turn as cosine and sine, and the ground shadow's strength.
    env_rot: [f32; 4],
    /// The ground shadow: centre x, floor height, centre z, radius.
    shadow: [f32; 4],
    /// The flat texture view: where UV (0, 0) lands in clip space, and how far UV (1, 1) is.
    flat: [f32; 4],
    /// Diffuse light from the environment: nine spherical harmonics, cosine-convolved.
    sh: [[f32; 4]; 9],
    /// Image-based lighting: the prefiltered environment's last mip (its roughest), unused.
    ibl: [f32; 4],
}

/// Ready-made light rigs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum LightPreset {
    #[default]
    Studio,
    Outdoor,
    Dramatic,
    Soft,
}

impl LightPreset {
    pub const ALL: [LightPreset; 4] = [LightPreset::Studio, LightPreset::Outdoor, LightPreset::Dramatic, LightPreset::Soft];

    pub fn name(self) -> &'static str {
        match self {
            LightPreset::Studio => "Studio",
            LightPreset::Outdoor => "Outdoor",
            LightPreset::Dramatic => "Dramatic",
            LightPreset::Soft => "Soft",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            LightPreset::Studio => "A warm key, a cool fill and a rim light: even, for painting",
            LightPreset::Outdoor => "High sun and blue sky, as a prop sits in a game's daylight",
            LightPreset::Dramatic => "A low, strong key with a bright rim and little fill, to check height and edges",
            LightPreset::Soft => "Overcast: light from everywhere, few shadows, to judge colour",
        }
    }

    /// Radians the key sits round from the light rotation: the dramatic one comes from the side.
    fn key_turn(self) -> f32 {
        match self {
            LightPreset::Studio | LightPreset::Soft => 0.0,
            LightPreset::Outdoor => 0.5,
            LightPreset::Dramatic => 1.7,
        }
    }

    /// Key, fill and rim colours times strength, how high the key sits (0 level, 1 overhead),
    /// and the ambient sky and ground.
    fn rig(self) -> ([f32; 3], [f32; 3], [f32; 3], f32, [f32; 3], [f32; 3]) {
        let k = |c: [f32; 3], s: f32| c.map(|v| v * s);
        match self {
            LightPreset::Studio => (k([1.0, 0.95, 0.88], 3.2), k([0.55, 0.65, 0.85], 0.9), k([0.9, 0.92, 1.0], 0.8), 0.62, [0.30, 0.33, 0.38], [0.11, 0.10, 0.09]),
            LightPreset::Outdoor => (k([1.0, 0.90, 0.72], 4.6), k([0.40, 0.58, 1.0], 0.7), k([0.9, 0.95, 1.0], 0.2), 1.6, [0.30, 0.42, 0.68], [0.22, 0.17, 0.10]),
            LightPreset::Dramatic => (k([1.0, 0.82, 0.62], 5.5), k([0.30, 0.40, 0.60], 0.08), k([0.75, 0.88, 1.0], 3.0), 0.25, [0.04, 0.05, 0.07], [0.02, 0.02, 0.02]),
            LightPreset::Soft => (k([1.0, 0.98, 0.95], 1.1), k([0.90, 0.92, 1.0], 1.0), k([1.0, 1.0, 1.0], 0.3), 0.9, [0.62, 0.63, 0.66], [0.40, 0.38, 0.36]),
        }
    }
}

/// What a preview ball is drawn from, as the viewport's shader reads it, `n` texels square: the
/// shelf's balls (see [`Renderer::render_preview`]) and the Material tab's ball, which follows
/// the brush's settings, are both made by [`BallMaps::build`].
pub struct BallMaps {
    pub n: u32,
    /// sRGB colour, with glow in the alpha.
    pub colour: Vec<u8>,
    /// Roughness, metalness and height, as half floats, and 1.
    pub mat: Vec<u8>,
    pub normal: Vec<u8>,
    /// Alpha, clear coat and transmission.
    pub extra: Vec<u8>,
    /// Sheen and subsurface.
    pub effects: Vec<u8>,
    /// Anisotropy, with its grain running along the texture.
    pub aniso: Vec<u8>,
    /// Some of it is see-through, so it's drawn as glass is.
    pub sees: bool,
}

impl BallMaps {
    /// From a colour map and a surface map (height, roughness and metalness, with how solid it
    /// is in the alpha) and the effects map (glow, sheen, subsurface) if there is one, all `n`
    /// texels square. Roughness and metalness come from the surface map where it has them
    /// (`rough_map`, `metal_map`), and are 0.5 and 0 where it doesn't.
    #[allow(clippy::too_many_arguments)]
    pub fn build(n: u32, colour: &[u8], surface: &[u8], fx: Option<&[u8]>, rough_map: bool, metal_map: bool, coat: f32, aniso: f32) -> Self {
        let texels = (n * n) as usize;
        let k = crate::texset::normal_strength(n);
        let h = |x: i64, y: i64| surface[((y.rem_euclid(n as i64) as u32 * n + x.rem_euclid(n as i64) as u32) * 4) as usize] as f32 / 255.0;
        let mut mat = Vec::with_capacity(texels * 8);
        let mut normal = Vec::with_capacity(texels * 4);
        let mut extra = Vec::with_capacity(texels * 4);
        // How much light passes, in the surface's alpha (how solid it is): glass, water, the
        // holes in a mesh.
        let mut sees = false;
        let coat = (coat.clamp(0.0, 1.0) * 255.0).round() as u8;
        for y in 0..n as i64 {
            for x in 0..n as i64 {
                let i = (y as usize * n as usize + x as usize) * 4;
                let rough = if rough_map { surface[i + 1] as f32 / 255.0 } else { 0.5 };
                let metal = if metal_map { surface[i + 2] as f32 / 255.0 } else { 0.0 };
                for v in [rough, metal, h(x, y), 1.0] {
                    mat.extend_from_slice(&half::f16::from_f32(v).to_le_bytes());
                }
                let (dx, dy) = ((h(x + 1, y) - h(x - 1, y)) * 0.5, (h(x, y + 1) - h(x, y - 1)) * 0.5);
                let nv = Vec3::new(-dx * k, dy * k, 1.0).normalize();
                normal.extend_from_slice(&[(nv.x * 127.5 + 127.5) as u8, (nv.y * 127.5 + 127.5) as u8, (nv.z * 127.5 + 127.5) as u8, 255]);
                let trans = 255 - surface[i + 3];
                sees |= trans as f32 / 255.0 > 0.02;
                extra.extend_from_slice(&[colour[i + 3], coat, trans, 255]);
            }
        }
        // Glow, sheen and subsurface from the material's effects map, when it has one: glow
        // rides in the colour's alpha, as a layer's does.
        let colour: Vec<u8> = colour.chunks_exact(4).enumerate().flat_map(|(i, p)| [p[0], p[1], p[2], fx.map_or(0, |f| f[i * 4])]).collect();
        let effects: Vec<u8> = match fx {
            Some(f) => f.chunks_exact(4).flat_map(|e| [e[1], e[2], 0, 0]).collect(),
            None => vec![0u8; texels * 4],
        };
        let aniso = match (aniso * 255.0).round() as u8 {
            0 => vec![0u8; texels * 4],
            a => [a, 255, 128, 255].repeat(texels),
        };
        Self { n, colour, mat, normal, extra, effects, aniso, sees }
    }
}

/// How the model is lit.
#[derive(Clone, Copy, Debug)]
pub struct Lighting {
    pub preset: LightPreset,
    /// Radians: turns the key light, or the environment.
    pub yaw: f32,
    pub exposure: f32,
    /// The target engine's tonemapper, from the export settings.
    pub tonemap: crate::export::Tonemap,
    /// Light from the loaded environment image instead of the rig.
    pub env: bool,
    /// 0..1: how blurred the environment looks behind the model.
    pub blur: f32,
    pub background: bool,
    /// 0..1, with the floor's centre, height and radius.
    pub shadow: f32,
    pub floor: (Vec3, f32),
}

#[derive(Clone)]
pub struct FrameParams {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    pub light: Lighting,
    pub view_mode: ViewMode,
    /// Show texture set `set` flat instead of the model: clip-space position of UV (0, 0) and
    /// the clip-space size of the whole square.
    pub flat: Option<(usize, [f32; 4])>,
    /// With `flat`: the sets laid out side by side, each with its UDIM tile's number less 1001
    /// (so 1002 is 1, 1011 is 10): the tiles of a material that share a stack. Empty draws only
    /// `flat`'s set, as the first tile.
    pub tiles: Vec<(usize, u32)>,
    /// How the mask bound with [`ViewportRenderer::sync`] shows.
    pub overlay: Overlay,
    /// How deep the height channel's whole range runs, in model units, for parallax: 0 shows
    /// height only through the normal map.
    pub relief: f32,
    /// Shade creases and where things touch from the view (ambient occlusion and contact
    /// shadows), as well as from any baked occlusion.
    pub occlusion: bool,
    /// How strongly the model's triangle edges show over it, 0 for none.
    pub wireframe: f32,
}

/// How a layer's mask shows on the model while it's being painted.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Overlay {
    #[default]
    Off = 0,
    /// A red tint over what the mask hides, on top of the paint.
    Tint = 1,
    /// The mask alone, in grey: white shows the layer, black hides it.
    Alone = 2,
    /// A heat map over the model: blue where the value is low, through green and yellow to red.
    Heat = 3,
    /// UV islands lit up: brass over the picked ones, paler over the one under the pen.
    Islands = 4,
    /// The heat map, with nothing where the value is 0 (outside the islands).
    Density = 5,
    /// The map in its own colours, as they are in the file: a world normal, a colour ID.
    Colour = 6,
}

struct GpuMesh {
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    /// Index range and which texture set (material) draws it.
    submeshes: Vec<(std::ops::Range<u32>, usize)>,
    /// One bind group per texture set.
    materials: Vec<wgpu::BindGroup>,
    /// Each set's glass (bend, depth) for the shader, written as it changes.
    glass: Vec<wgpu::Buffer>,
    /// The vertices and indices as storage, for drawing the triangles' edges.
    wire: wgpu::BindGroup,
}

struct Targets {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    resolve: wgpu::TextureView,
    /// The same pixels as plain bytes (sRGB-encoded), for egui and for the brush.
    display: wgpu::TextureView,
    depth: wgpu::TextureView,
    egui_id: egui::TextureId,
}

/// The scene drawn without its see-through surfaces, copied with a mip chain of blurrier
/// copies: what glass shows behind itself.
struct Behind {
    size: [u32; 2],
    texture: wgpu::Texture,
    /// Each level to draw into, and the pass that makes it from the one before.
    levels: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
    group: wgpu::BindGroup,
}

pub struct ViewportRenderer {
    /// Drawing see-through surfaces: the scene without them, then them over it.
    behind_pipeline: wgpu::RenderPipeline,
    see_pipeline: wgpu::RenderPipeline,
    mip_pipeline: wgpu::RenderPipeline,
    behind_layout: wgpu::BindGroupLayout,
    behind_sampler: wgpu::Sampler,
    behind: Option<Behind>,
    /// A clear texel for the pipelines that can draw glass but aren't drawing any.
    no_behind: wgpu::BindGroup,
    /// The sphere the preview balls are drawn on: its vertices, its indices and how many. Made
    /// once, since working out its tangents took 15 ms of every ball.
    ball_sphere: Option<(wgpu::Buffer, wgpu::Buffer, u32)>,
    /// What each set's glass buffer holds, and whether any set shows see-through paint.
    glass_now: Vec<[f32; 4]>,
    see: bool,
    /// Occlusion and contact shadows worked out from the view, read by the lit shader.
    ssao: crate::ssao::Ssao,
    /// The model's bounding sphere, for the key light's shadow map, and a count of meshes set
    /// so the map is drawn again for a new one.
    mesh_sphere: (Vec3, f32),
    /// Whether the model is longer front to back (Z) than across (X).
    long_z: bool,
    /// What the viewport draws when some parts are hidden: the model's index ranges cut where
    /// they are, each with its material. `None` draws the whole model.
    drawn: Option<Vec<(std::ops::Range<u32>, usize)>>,
    mesh_generation: u64,
    pipeline: wgpu::RenderPipeline,
    /// The texture laid flat, for painting in UV space.
    flat_pipeline: wgpu::RenderPipeline,
    /// The environment behind the model, and the shadow on the floor under it.
    sky_pipeline: wgpu::RenderPipeline,
    ground_pipeline: wgpu::RenderPipeline,
    globals_layout: wgpu::BindGroupLayout,
    env_sampler: wgpu::Sampler,
    /// The environment image's mip count, 0 with none loaded.
    env_levels: u32,
    /// The environment's diffuse light, and its GGX-prefiltered reflections with the split-sum
    /// table that weighs them.
    env_sh: [[f32; 4]; 9],
    env_spec: wgpu::TextureView,
    lut: wgpu::TextureView,
    /// Draws each pixel's UV and texture set, for reading back.
    uv_pipeline: wgpu::RenderPipeline,
    /// The model's triangle edges over it, on the model and on the texture laid flat, and
    /// the layout of the mesh buffers they read.
    wire_pipeline: wgpu::RenderPipeline,
    wire_flat_pipeline: wgpu::RenderPipeline,
    wire_layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mesh: Option<GpuMesh>,
    targets: Option<Targets>,
    /// The unlit picture clone and smudge paint from (see [`ViewportRenderer::render_source`]).
    source_targets: Option<Targets>,
    /// The second half of the view when the model and its layout are side by side.
    side_targets: Option<Targets>,
    /// Drawing the source: clear to nothing and leave the selection off.
    source_pass: bool,
    /// The picture [`Self::render_offscreen`] draws into, at the size asked for, and what it
    /// clears to instead of the viewport's colour.
    export_targets: Option<Targets>,
    clear_override: Option<wgpu::Color>,
    /// Drawing a render: no selection tint over the paint.
    clean_pass: bool,
    /// A clear texel, bound where no mask is shown.
    no_overlay: wgpu::TextureView,
    /// Whether the mask shown is inverted.
    overlay_inverted: bool,
    /// Per texture set, what its bind group shows: the mask and the selection (as pointers,
    /// 0 for none).
    bound: Vec<(usize, usize, u64, u64)>,
    no_live: NoLive,
}

impl ViewportRenderer {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = &rs.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewport shader"),
            source: wgpu::ShaderSource::Wgsl(crate::live::shader(device, include_str!("shaders/viewport.wgsl")).into()),
        });

        // The frame's camera and lights, and the environment image with its sampler.
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // The prefiltered environment and the split-sum table.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        // The live materials' textures (see crate::live): an array of colours and one of surfaces,
        // or four pairs.
        let live_entries: Vec<wgpu::BindGroupLayoutEntry> = if crate::live::binds_arrays(device) {
            [12, 13].map(|binding| wgpu::BindGroupLayoutEntry { count: std::num::NonZeroU32::new(crate::live::SLOTS as u32), ..texture_entry(binding) }).to_vec()
        } else {
            (12..20).map(texture_entry).collect()
        };
        // Colour, sampler, material (rough, metal, height, AO), normal, and a mask to show
        // over it (grey in red; alpha 0 where none is shown).
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material layout"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                texture_entry(3),
                texture_entry(4),
                texture_entry(5),
                texture_entry(6),
                texture_entry(7),
                texture_entry(8),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                // Live materials (see crate::live): which shows at each texel, what each is,
                // and their colour and surface textures.
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ]
            .iter()
            .cloned()
            .chain(live_entries)
            .collect::<Vec<_>>(),
        });
        // What's behind see-through surfaces.
        let behind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("behind layout"), entries: &[texture_entry(0)] });

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let env_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("environment"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let no_env = device
            .create_texture_with_data(
                &rs.queue,
                &wgpu::TextureDescriptor {
                    label: Some("no environment"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[0u8; 8],
            )
            .create_view(&Default::default());
        let lut = crate::ibl::lut_texture(device, &rs.queue).create_view(&Default::default());
        let globals_bg = Self::globals_group(device, &globals_layout, &globals, &no_env, &env_sampler, &no_env, &lut);

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4],
        };
        let ssao = crate::ssao::Ssao::new(device, &rs.queue, &shader, &globals_layout, vertex_layout);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewport layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&material_layout), Some(ssao.frame_layout()), Some(&behind_layout)],
            ..Default::default()
        });

        let main_pipeline = |label: &str, entry: &str, blend: Option<wgpu::BlendState>| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
            multiview_mask: None,
            cache: None,
        });
        let pipeline = main_pipeline("viewport pipeline", "fs_main", None);
        let behind_pipeline = main_pipeline("viewport behind pipeline", "fs_behind", Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
        let see_pipeline = main_pipeline("viewport see-through pipeline", "fs_see", None);
        let behind_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("behind"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let mip_pipeline = {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("blit down"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/blit_down.wgsl").into()) });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("behind mips"),
                layout: None,
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let no_behind = {
            let clear = device
                .create_texture_with_data(
                    &rs.queue,
                    &wgpu::TextureDescriptor {
                        label: Some("no behind"),
                        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    &[0u8; 4],
                )
                .create_view(&Default::default());
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("no behind"),
                layout: &behind_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&clear) }],
            })
        };

        let plain = |entry: &str, label: &str, blend: Option<wgpu::BlendState>, depth_write: bool, compare: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&uv_layout_for_extras(device, &globals_layout)),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(&format!("vs_{entry}")), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(&format!("fs_{entry}")),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                multiview_mask: None,
                cache: None,
            })
        };
        let sky_pipeline = plain("sky", "sky", None, false, wgpu::CompareFunction::Always);
        let flat_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flat texture"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_flat"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_flat"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
            multiview_mask: None,
            cache: None,
        });
        let ground_pipeline = plain("ground", "ground shadow", Some(wgpu::BlendState::ALPHA_BLENDING), false, wgpu::CompareFunction::Less);

        let uv_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("uv id layout"),
            bind_group_layouts: &[Some(&globals_layout)],
            ..Default::default()
        });
        let uv_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("uv id pipeline"),
            layout: Some(&uv_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_uv_id"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_uv_id"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba32Float, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let wire_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("wireframe"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/wire.wgsl").into()) });
        let storage_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let wire_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("wireframe layout"), entries: &[storage_entry(0), storage_entry(1)] });
        let wire_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("wireframe pipeline layout"), bind_group_layouts: &[Some(&globals_layout), Some(&wire_layout)], ..Default::default() });
        let wire_pipeline = |label: &str, entry: &str, bias: wgpu::DepthBiasState| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&wire_pipeline_layout),
            vertex: wgpu::VertexState { module: &wire_module, entry_point: Some(entry), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &wire_module,
                entry_point: Some("fs_wire"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            // Over the model's own depth, nudged towards the eye so the edges aren't cut by it.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias,
            }),
            multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
            multiview_mask: None,
            cache: None,
        });
        let wire_model = wire_pipeline("wireframe", "vs_wire", wgpu::DepthBiasState { constant: -4, slope_scale: -2.0, clamp: 0.0 });
        let wire_flat = wire_pipeline("wireframe flat", "vs_wire_flat", Default::default());

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 16,
            ..Default::default()
        });

        let no_overlay = device.create_texture_with_data(
            &rs.queue,
            &wgpu::TextureDescriptor {
                label: Some("no overlay"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255, 255, 255, 0],
        );
        let no_overlay = no_overlay.create_view(&Default::default());
        let no_live = NoLive {
            texture: device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("no live materials"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: crate::live::LIVE_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default()),
            uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("no live materials"),
                contents: bytemuck::bytes_of(&crate::live::LiveUniform::default()),
                usage: wgpu::BufferUsages::STORAGE,
            }),
        };
        Self { behind_pipeline, see_pipeline, mip_pipeline, behind_layout, behind_sampler, behind: None, no_behind, ball_sphere: None, glass_now: Vec::new(), see: false, ssao, mesh_sphere: (Vec3::ZERO, 1.0), long_z: false, drawn: None, mesh_generation: 0, pipeline, flat_pipeline, sky_pipeline, ground_pipeline, globals_layout, env_sampler, env_levels: 0, env_sh: [[0.0; 4]; 9], env_spec: no_env, lut, uv_pipeline, wire_pipeline: wire_model, wire_flat_pipeline: wire_flat, wire_layout, globals, globals_bg, material_layout, sampler, mesh: None, targets: None, source_targets: None, side_targets: None, source_pass: false, export_targets: None, clear_override: None, clean_pass: false, no_overlay, no_live, overlay_inverted: false, bound: Vec::new() }
    }

    fn globals_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        env: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        spec: &wgpu::TextureView,
        lut: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(env) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(spec) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(lut) },
            ],
        })
    }

    /// Light from an equirectangular image (`width` x `height` linear RGBA floats), or none.
    /// Its mips stand in for blurring: rougher surfaces and a blurred background read further
    /// down them.
    pub fn set_environment(&mut self, rs: &egui_wgpu::RenderState, image: Option<(u32, u32, &[f32])>) {
        let device = &rs.device;
        let Some((w, h, px)) = image else {
            self.env_levels = 0;
            return;
        };
        let levels = 32 - w.max(h).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("environment"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut level: Vec<f32> = px.to_vec();
        let mut sh_from = None;
        let (mut lw, mut lh) = (w, h);
        for l in 0..levels {
            let bytes: Vec<u8> = level.iter().flat_map(|&v| half::f16::from_f32(v.min(60000.0)).to_le_bytes()).collect();
            rs.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: l, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &bytes,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(lw * 8), rows_per_image: Some(lh) },
                wgpu::Extent3d { width: lw, height: lh, depth_or_array_layers: 1 },
            );
            // Box filter down to the next level.
            let (nw, nh) = ((lw / 2).max(1), (lh / 2).max(1));
            let mut next = vec![0f32; (nw * nh * 4) as usize];
            for y in 0..nh {
                for x in 0..nw {
                    for c in 0..4 {
                        let at = |xx: u32, yy: u32| level[((yy.min(lh - 1) * lw + xx.min(lw - 1)) * 4 + c) as usize];
                        next[((y * nw + x) * 4 + c) as usize] = (at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1)) * 0.25;
                    }
                }
            }
            level = next;
            (lw, lh) = (nw, nh);
            // Diffuse light from a small level: plenty for nine harmonics.
            if lw <= 128 && sh_from.is_none() {
                sh_from = Some(crate::ibl::irradiance_sh(lw, lh, &level));
            }
        }
        self.env_sh = sh_from.unwrap_or_else(|| crate::ibl::irradiance_sh(w, h, px));
        let view = texture.create_view(&Default::default());
        let started = std::time::Instant::now();
        let spec = crate::ibl::prefilter(device, &rs.queue, &view, w, levels).create_view(&Default::default());
        log::info!("prefiltered the environment in {:.0} ms", started.elapsed().as_secs_f32() * 1000.0);
        self.globals_bg = Self::globals_group(device, &self.globals_layout, &self.globals, &view, &self.env_sampler, &spec, &self.lut);
        self.env_spec = spec;
        self.env_levels = levels;
    }

    pub fn has_environment(&self) -> bool {
        self.env_levels > 0
    }

    fn material_bg(&self, device: &wgpu::Device, set: &TextureSet, glass: &wgpu::Buffer, overlay: Option<&wgpu::TextureView>, selection: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        let live = set.live.as_ref();
        let live_tex = |i: usize, surface: bool| live.and_then(|l| l.sources.get(i)).map_or(&self.no_overlay, |t| if surface { &t.height } else { &t.colour });
        let slots = crate::live::slots(device);
        let colours: Vec<&wgpu::TextureView> = (0..slots).map(|i| live_tex(i, false)).collect();
        let surfaces: Vec<&wgpu::TextureView> = (0..slots).map(|i| live_tex(i, true)).collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material bg"),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(set.color_view()) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(set.mat_view()) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(set.normal_view()) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(overlay.unwrap_or(&self.no_overlay)) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(selection.unwrap_or(&self.no_overlay)) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(set.extra_view()) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(set.effects_view()) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(set.aniso_view()) },
                wgpu::BindGroupEntry { binding: 9, resource: glass.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::TextureView(live.map_or(&self.no_live.texture, |l| &l.view)) },
                wgpu::BindGroupEntry { binding: 11, resource: live.map_or(&self.no_live.uniform, |l| &l.uniform).as_entire_binding() },
            ]
            .into_iter()
            .chain(live_bind_entries(crate::live::binds_arrays(device), &colours, &surfaces))
            .collect::<Vec<_>>(),
        })
    }

    /// Texture set `index`'s maps at `size`, more texels than it has, with its live materials
    /// drawn into them as sharp as the view draws them with a texel of the set this many pixels
    /// across (see live_bake.wgsl). `None` without a model. The commands are sent; reading the
    /// maps back waits for them.
    pub fn bake_live(&self, device: &wgpu::Device, queue: &wgpu::Queue, index: usize, set: &TextureSet, size: u32) -> Option<crate::texset::SetTextures> {
        let mesh = self.mesh.as_ref()?;
        let glass = mesh.glass.get(index)?;
        let maps = set.maps();
        let extras = maps.has_extras();
        let bg = self.material_bg(device, set, glass, None, None);
        let make = |label, format, view_formats: &'static [wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats,
            })
        };
        use wgpu::TextureFormat as F;
        let outputs = [make("baked colour", F::Rgba8Unorm, &[F::Rgba8UnormSrgb]), make("baked material", F::Rgba16Float, &[]), make("baked normal", F::Rgba8Unorm, &[])];
        let extra = extras.then(|| [make("baked alpha", F::Rgba8Unorm, &[]), make("baked effects", F::Rgba8Unorm, &[]), make("baked anisotropy", F::Rgba8Unorm, &[])]);
        let srgb = wgpu::TextureViewDescriptor { format: Some(F::Rgba8UnormSrgb), ..Default::default() };
        let mut views = vec![outputs[0].create_view(&srgb), outputs[1].create_view(&Default::default()), outputs[2].create_view(&Default::default())];
        let mut formats = vec![F::Rgba8UnormSrgb, F::Rgba16Float, F::Rgba8Unorm];
        if let Some(e) = &extra {
            views.extend(e.iter().map(|t| t.create_view(&Default::default())));
            formats.extend([F::Rgba8Unorm; 3]);
        }

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("live bake"),
            source: wgpu::ShaderSource::Wgsl(crate::live::shader(device, include_str!("shaders/live_bake.wgsl")).into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("live bake"), bind_group_layouts: &[None, Some(&self.material_layout)], ..Default::default() });
        let pipeline = |label: &str, vs: &str, fs: &str, formats: &[F], buffers: &[Option<wgpu::VertexBufferLayout>]| {
            let targets: Vec<Option<wgpu::ColorTargetState>> = formats.iter().map(|&format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })).collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &targets }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let up = pipeline("live bake: up", "vs_full", if extras { "fs_up6" } else { "fs_up3" }, &formats, &[]);
        let vertex = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4],
        };
        let flat = pipeline("live bake: detail", "vs_flat", "fs_live", &formats[..3], &[Some(vertex)]);

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("live bake") });
        fn attach(views: &[wgpu::TextureView], load: wgpu::LoadOp<wgpu::Color>) -> Vec<Option<wgpu::RenderPassColorAttachment<'_>>> {
            views.iter().map(|view| Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })).collect()
        }
        {
            let targets = attach(&views, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("live bake: up"), color_attachments: &targets, ..Default::default() });
            pass.set_pipeline(&up);
            pass.set_bind_group(1, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            views.truncate(3);
            let targets = attach(&views, wgpu::LoadOp::Load);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("live bake: detail"), color_attachments: &targets, ..Default::default() });
            pass.set_pipeline(&flat);
            pass.set_bind_group(1, &bg, &[]);
            pass.set_vertex_buffer(0, mesh.vertex.slice(..));
            pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
            for (range, s) in &mesh.submeshes {
                if *s == index {
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }
            }
        }
        queue.submit([enc.finish()]);
        Some(maps.baked(size, outputs, extra))
    }

    /// Bind `overlays` (a mask to show over each texture set named, and whether it's inverted) and
    /// each set's selection. Cheap to call every frame: a set's bind group is only rebuilt when
    /// what it shows changed.
    pub fn sync(&mut self, device: &wgpu::Device, sets: &[TextureSet], overlays: &[(usize, &Rc<Mask>, bool)]) {
        self.overlay_inverted = overlays.first().is_some_and(|(.., i)| *i);
        let Some(count) = self.mesh.as_ref().map(|m| m.materials.len()) else { return };
        // What each set's glass is, for the shader, and whether anything is see-through.
        self.glass_now = sets.iter().take(count).map(|s| [s.glass.ior, s.glass.depth, self.long_z as u32 as f32, 0.0]).collect();
        self.see = sets.iter().take(count).any(|s| s.transmissive);
        self.bound.resize(count, (0, 0, 0, 0));
        for (i, set) in sets.iter().enumerate().take(count) {
            let mask = overlays.iter().find(|(s, ..)| *s == i).map(|(_, m, _)| *m);
            let selection = set.selection.as_ref().map(|s| &s.mask);
            let key = (mask.map_or(0, |m| Rc::as_ptr(m) as usize), selection.map_or(0, |m| Rc::as_ptr(m) as usize), set.outputs_id(), set.live.as_ref().map_or(0, |l| l.id));
            if self.bound[i] == key {
                continue;
            }
            let Some(glass) = self.mesh.as_ref().and_then(|m| m.glass.get(i)).cloned() else { continue };
            let bg = self.material_bg(device, set, &glass, mask.map(|m| m.view()), selection.map(|m| m.view()));
            if let Some(slot) = self.mesh.as_mut().and_then(|m| m.materials.get_mut(i)) {
                *slot = bg;
            }
            self.bound[i] = key;
        }
    }

    /// `sets` holds one texture set per mesh material, in the same order.
    pub fn set_mesh(&mut self, rs: &egui_wgpu::RenderState, mesh: &Mesh, sets: &[TextureSet]) {
        let device = &rs.device;
        let vertex = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
        });
        let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE,
        });
        let wire = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wireframe"),
            layout: &self.wire_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: vertex.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: index.as_entire_binding() },
            ],
        });
        let glass: Vec<wgpu::Buffer> = sets
            .iter()
            .map(|set| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("glass"),
                    contents: bytemuck::cast_slice(&[set.glass.ior, set.glass.depth, 0.0, 0.0]),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                })
            })
            .collect();
        let materials = sets.iter().zip(&glass).map(|(set, glass)| self.material_bg(device, set, glass, None, None)).collect();
        let submeshes = mesh
            .submeshes
            .iter()
            .map(|s| (s.index_start..s.index_start + s.index_count, s.material.min(sets.len().saturating_sub(1))))
            .collect();
        self.mesh = Some(GpuMesh { vertex, index, submeshes, materials, glass, wire });
        let (lo, hi) = mesh.bounds();
        self.mesh_sphere = ((lo + hi) * 0.5, ((hi - lo).length() * 0.5).max(1e-3));
        self.long_z = hi.z - lo.z > hi.x - lo.x;
        self.mesh_generation += 1;
        self.bound = sets.iter().map(|s| (0, 0, s.outputs_id(), s.live.as_ref().map_or(0, |l| l.id))).collect();
    }

    /// The mesh's vertex and index buffers, and the index ranges each texture set draws.
    pub fn mesh_draw(&self, set: usize) -> Option<crate::brush::MeshDraw<'_>> {
        let mesh = self.mesh.as_ref()?;
        let ranges = mesh.submeshes.iter().filter(|(_, m)| *m == set).map(|(r, _)| r.clone()).collect();
        Some(crate::brush::MeshDraw { vertices: &mesh.vertex, indices: &mesh.index, ranges, only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: self.long_z })
    }

    /// Hide parts of the model from the view: only these index ranges are drawn (`None`: all).
    pub fn set_drawn(&mut self, drawn: Option<Vec<(std::ops::Range<u32>, usize)>>) {
        self.drawn = drawn;
    }

    /// [`Renderer::mesh_draw`] for painting: what's hidden takes no stroke, and no longer hides
    /// what's behind it from the brush.
    pub fn paint_draw(&self, set: usize) -> Option<crate::brush::MeshDraw<'_>> {
        let mut draw = self.mesh_draw(set)?;
        if let Some(drawn) = &self.drawn {
            draw.ranges = drawn.iter().filter(|(_, m)| *m == set).map(|(r, _)| r.clone()).collect();
            draw.occluders = Some(drawn.iter().map(|(r, _)| r.clone()).collect());
        }
        Some(draw)
    }

    /// What a frame of the viewport draws.
    pub fn draw_counts(&self) -> crate::stats::DrawCounts {
        let Some(mesh) = &self.mesh else { return Default::default() };
        let drawn = self.drawn.as_deref().unwrap_or(&mesh.submeshes).iter().filter(|(_, m)| mesh.materials.get(*m).is_some());
        let (triangles, draw_calls) = drawn.fold((0u64, 0u32), |(t, d), (r, _)| (t + (r.len() / 3) as u64, d + 1));
        crate::stats::DrawCounts { triangles, draw_calls }
    }

    /// Render one frame at `size` physical pixels and return the egui texture showing it.
    /// The frame's camera, lights and environment, for the shaders.
    fn write_globals(&self, rs: &egui_wgpu::RenderState, p: &FrameParams) {
        let l = &p.light;
        let (key_col, fill_col, rim_col, _, sky, ground) = l.preset.rig();
        let key = key_dir(l);
        let fill = Vec3::new(-key.x, 0.25, -key.z).normalize();
        let env = l.env && self.env_levels > 0;
        let vp = p.proj * p.view;
        let four = |c: [f32; 3]| [c[0], c[1], c[2], 0.0];
        let g = Globals {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            // w is 0 for an orthographic view, where every pixel looks the same way.
            cam_pos: p.eye.extend(if p.proj.w_axis.w > 0.5 { 0.0 } else { 1.0 }).to_array(),
            key_dir: key.extend(0.0).to_array(),
            fill_dir: fill.extend(0.0).to_array(),
            params: [p.overlay as u32 as f32, self.overlay_inverted as u32 as f32, p.view_mode.shader_mode() as f32, (self.source_pass || self.clean_pass) as u32 as f32],
            misc: [l.exposure, p.relief, l.tonemap.shader_index(), 0.0],
            key_col: four(key_col),
            fill_col: four(fill_col),
            rim_col: four(rim_col),
            sky: four(sky),
            ground: four(ground),
            env: [env as u32 as f32, self.env_levels.saturating_sub(1) as f32, l.blur, (env && l.background) as u32 as f32],
            env_rot: [l.yaw.cos(), l.yaw.sin(), l.shadow, 0.0],
            shadow: [l.floor.0.x, l.floor.0.y, l.floor.0.z, l.floor.1],
            flat: p.flat.map_or([0.0; 4], |(_, f)| f),
            sh: self.env_sh,
            ibl: [(crate::ibl::LEVELS - 1) as f32, self.mesh_sphere.1, if self.source_pass || self.clean_pass { 0.0 } else { p.wireframe }, 0.0],
        };
        rs.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
    }

    pub fn render(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], p: &FrameParams) -> egui::TextureId {
        let size = [size[0].clamp(1, 8192), size[1].clamp(1, 8192)];
        self.ensure_targets(rs, size);

        self.write_globals(rs, p);
        let l = &p.light;
        let env = l.env && self.env_levels > 0;
        // Glass: the scene is drawn without it, copied and blurred, then it's drawn over that.
        let see = self.see && self.mesh.is_some() && p.flat.is_none() && !self.source_pass && matches!(p.view_mode, ViewMode::Lit | ViewMode::Stretch);
        if let Some(mesh) = &self.mesh {
            for (buffer, glass) in mesh.glass.iter().zip(&self.glass_now) {
                rs.queue.write_buffer(buffer, 0, bytemuck::cast_slice(glass));
            }
        }
        if see {
            self.ensure_behind(&rs.device, size);
        }

        let mut encoder = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("viewport") });
        // Occlusion and contact shadows, from a quick pass over the model first.
        let occlusion = p.occlusion && p.flat.is_none() && matches!(p.view_mode, ViewMode::Lit | ViewMode::Stretch) && !self.source_pass;
        if let (true, Some(mesh)) = (occlusion, self.mesh.as_ref()) {
            let (light, contact) = if env {
                let (d, s) = crate::ssao::main_light(&self.env_sh, l.yaw);
                (d, s * 0.8)
            } else {
                (key_dir(l), if l.preset == LightPreset::Soft { 0.3 } else { 0.75 })
            };
            // Under the rig the key light shadows the model itself, softly.
            let key = (!env).then(|| {
                let (centre, radius) = self.mesh_sphere;
                crate::ssao::KeyLight {
                    view_proj: crate::ssao::light_view(centre, radius, light),
                    strength: if l.preset == LightPreset::Soft { 0.4 } else { 0.85 },
                    offset: radius * 0.006,
                    mesh: self.mesh_generation,
                }
            });
            let frame = crate::ssao::Frame { view_proj: p.proj * p.view, eye: p.eye, light, contact, radius: l.floor.1 * 0.15, key };
            self.ssao.run(&rs.device, &rs.queue, &mut encoder, size, &self.globals_bg, &frame, |pass| {
                pass.set_vertex_buffer(0, mesh.vertex.slice(..));
                pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
                for (range, _) in self.drawn.as_deref().unwrap_or(&mesh.submeshes) {
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }
            });
        }
        let targets = self.targets.as_ref().expect("targets just created");
        let frame_group = if occlusion { self.ssao.group() } else { self.ssao.none() };
        let timer = crate::stats::timestamps("Drawing the model");
        {
            let bg = srgb_to_linear(crate::theme::pal().viewport);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.msaa,
                    depth_slice: None,
                    resolve_target: Some(&targets.resolve),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(if self.source_pass { wgpu::Color::TRANSPARENT } else { self.clear_override.unwrap_or(wgpu::Color { r: bg[0], g: bg[1], b: bg[2], a: 1.0 }) }),
                        store: if see { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: if see { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard } }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer.as_ref().map(crate::stats::Slot::render),
                ..Default::default()
            });
            if let (Some((set, _)), Some(mesh)) = (p.flat, &self.mesh) {
                pass.set_pipeline(&self.flat_pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_bind_group(2, frame_group, &[]);
                pass.set_bind_group(3, &self.no_behind, &[]);
                let shown: &[(usize, u32)] = if p.tiles.is_empty() { &[(set, 0)] } else { &p.tiles };
                for &(tile_set, code) in shown {
                    if let Some(bg) = mesh.materials.get(tile_set) {
                        pass.set_bind_group(1, bg, &[]);
                        pass.draw(0..6, code..code + 1);
                    }
                }
            } else if env && l.background {
                pass.set_pipeline(&self.sky_pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.draw(0..3, 0..1);
            }
            if let (Some(mesh), None) = (&self.mesh, p.flat) {
                pass.set_pipeline(if see { &self.behind_pipeline } else { &self.pipeline });
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_bind_group(2, frame_group, &[]);
                pass.set_bind_group(3, &self.no_behind, &[]);
                pass.set_vertex_buffer(0, mesh.vertex.slice(..));
                pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
                for (range, material) in self.drawn.as_deref().unwrap_or(&mesh.submeshes) {
                    if let Some(bg) = mesh.materials.get(*material) {
                        pass.set_bind_group(1, bg, &[]);
                        pass.draw_indexed(range.clone(), 0, 0..1);
                    }
                }
            }
            // The triangles' edges, over the model or the texture laid flat.
            if let (Some(mesh), true) = (&self.mesh, p.wireframe > 0.0 && !self.source_pass && !self.clean_pass) {
                pass.set_pipeline(if p.flat.is_some() { &self.wire_flat_pipeline } else { &self.wire_pipeline });
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_bind_group(1, &mesh.wire, &[]);
                for (range, material) in &mesh.submeshes {
                    match p.flat {
                        None => pass.draw(range.clone(), 0..1),
                        Some((set, _)) if p.tiles.is_empty() => {
                            if set == *material {
                                pass.draw(range.clone(), 0..1);
                            }
                        }
                        Some(_) => {
                            if let Some(&(_, code)) = p.tiles.iter().find(|(s, _)| s == material) {
                                pass.draw(range.clone(), code..code + 1);
                            }
                        }
                    }
                }
            }
            if l.shadow > 0.0 && self.mesh.is_some() && p.view_mode == ViewMode::Lit && p.flat.is_none() {
                pass.set_pipeline(&self.ground_pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.draw(0..6, 0..1);
            }
        }
        if let (true, Some(behind), Some(mesh)) = (see, &self.behind, &self.mesh) {
            // The scene so far, and a mip a level blurrier, for glass to look through.
            let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
            encoder.copy_texture_to_texture(targets.display.texture().as_image_copy(), behind.texture.as_image_copy(), extent);
            for (dst, src) in &behind.levels {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("behind mip"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: dst,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.mip_pipeline);
                pass.set_bind_group(0, src, &[]);
                pass.draw(0..3, 0..1);
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("see-through pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.msaa,
                    depth_slice: None,
                    resolve_target: Some(&targets.resolve),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.see_pipeline);
            pass.set_bind_group(0, &self.globals_bg, &[]);
            pass.set_bind_group(2, frame_group, &[]);
            pass.set_bind_group(3, &behind.group, &[]);
            pass.set_vertex_buffer(0, mesh.vertex.slice(..));
            pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
            for (range, material) in self.drawn.as_deref().unwrap_or(&mesh.submeshes) {
                if let Some(bg) = mesh.materials.get(*material) {
                    pass.set_bind_group(1, bg, &[]);
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }
            }
        }
        rs.queue.submit([encoder.finish()]);
        targets.egui_id
    }

    /// The copy of the scene glass looks through, at `size`, with its blurrier levels.
    fn ensure_behind(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.behind.as_ref().is_some_and(|b| b.size == size) {
            return;
        }
        let levels = 32 - size[0].min(size[1]).max(1).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("behind"),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
            view_formats: &[COLOR_FORMAT],
        });
        let level = |l: u32| texture.create_view(&wgpu::TextureViewDescriptor { format: Some(COLOR_FORMAT), base_mip_level: l, mip_level_count: Some(1), ..Default::default() });
        let passes = (1..levels)
            .map(|l| {
                let src = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("behind mip"),
                    layout: &self.mip_pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&level(l - 1)) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.behind_sampler) },
                    ],
                });
                (level(l), src)
            })
            .collect();
        let full = texture.create_view(&wgpu::TextureViewDescriptor { format: Some(COLOR_FORMAT), ..Default::default() });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("behind"),
            layout: &self.behind_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&full) }],
        });
        self.behind = Some(Behind { size, texture, levels: passes, group });
    }

    /// The model drawn at exactly `size` into a picture of its own, without touching the
    /// viewport's, and read back as RGBA bytes row by row (sRGB). `background` is what's
    /// behind the model; `None` leaves it clear, and then the bytes are premultiplied, as the
    /// picture is blended. The sky of an environment, if `p` shows one, draws over either.
    pub fn render_offscreen(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], p: &FrameParams, background: Option<egui::Color32>) -> Vec<u8> {
        let size = [size[0].clamp(1, 8192), size[1].clamp(1, 8192)];
        self.clear_override = Some(match background {
            Some(c) => {
                let l = srgb_to_linear(c);
                wgpu::Color { r: l[0], g: l[1], b: l[2], a: 1.0 }
            }
            None => wgpu::Color::TRANSPARENT,
        });
        self.clean_pass = true;
        std::mem::swap(&mut self.targets, &mut self.export_targets);
        self.render(rs, size, p);
        std::mem::swap(&mut self.targets, &mut self.export_targets);
        self.clear_override = None;
        self.clean_pass = false;
        let texture = self.export_targets.as_ref().expect("just drawn").display.texture();
        read_rgba(&rs.device, &rs.queue, texture, size)
    }

    /// Let go of the picture [`Self::render_offscreen`] drew into, once the last one is read.
    pub fn release_offscreen(&mut self, rs: &egui_wgpu::RenderState) {
        if let Some(t) = self.export_targets.take() {
            rs.renderer.write().free_texture(&t.egui_id);
        }
    }

    /// A material's preview: a sphere wearing it, lit as the viewport is lit, `size` pixels
    /// square, nothing behind it (alpha 0). For the shelf, so materials are judged as they'll
    /// look rather than as flat swatches.
    pub fn render_preview(&mut self, rs: &egui_wgpu::RenderState, px: &crate::brush_texture::Pixels, light: &Lighting, size: u32) -> egui::ColorImage {
        // The maps at 256, with mips, as a texture set's outputs would be.
        let n = 256u32;
        let small = |img: &crate::mesh::Image| crate::brush_texture::shrink(&img.rgba, img.width, img.height, n, n);
        let fx = px.effects.as_ref().map(small);
        let maps = BallMaps::build(n, &small(&px.colour), &small(&px.height), fx.as_deref(), px.rough_map, px.metal_map, 0.0, 0.0);
        self.render_ball(rs, &maps, light, size)
    }

    /// [`Self::render_preview`] from maps already made, for a ball that follows the brush's
    /// settings (see [`BallMaps`]).
    pub fn render_ball(&mut self, rs: &egui_wgpu::RenderState, maps: &BallMaps, light: &Lighting, size: u32) -> egui::ColorImage {
        let (device, queue) = (&rs.device, &rs.queue);
        let n = maps.n;
        let sees = maps.sees;
        let upload = |label, format: wgpu::TextureFormat, bytes: &[u8], bpp: u32| {
            device
                .create_texture_with_data(
                    queue,
                    &wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    &bytes[..(n * n * bpp) as usize],
                )
                .create_view(&Default::default())
        };
        let colour_view = upload("preview colour", wgpu::TextureFormat::Rgba8UnormSrgb, &maps.colour, 4);
        let mat_view = upload("preview material", wgpu::TextureFormat::Rgba16Float, &maps.mat, 8);
        let normal_view = upload("preview normal", wgpu::TextureFormat::Rgba8Unorm, &maps.normal, 4);
        let extra_view = upload("preview alpha", wgpu::TextureFormat::Rgba8Unorm, &maps.extra, 4);
        let effects_view = upload("preview effects", wgpu::TextureFormat::Rgba8Unorm, &maps.effects, 4);
        let no_aniso = upload("preview anisotropy", wgpu::TextureFormat::Rgba8Unorm, &maps.aniso, 4);
        let no_live_views: Vec<&wgpu::TextureView> = vec![&self.no_overlay; crate::live::slots(device)];
        let preview_glass = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("preview glass"),
            contents: bytemuck::cast_slice(&[1.5f32, 0.05, 0.0, 0.0]),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("preview material"),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&mat_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&normal_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.no_overlay) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.no_overlay) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&extra_view) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&effects_view) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&no_aniso) },
                wgpu::BindGroupEntry { binding: 9, resource: preview_glass.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::TextureView(&self.no_live.texture) },
                wgpu::BindGroupEntry { binding: 11, resource: self.no_live.uniform.as_entire_binding() },
            ]
            .into_iter()
            .chain(live_bind_entries(crate::live::binds_arrays(device), &no_live_views, &no_live_views))
            .collect::<Vec<_>>(),
        });
        // A sphere, the texture round it twice so its texels stay square at the equator.
        let (vertex, index, indices) = self.ball_sphere.get_or_insert_with(|| {
            let mut sphere = crate::mesh::sphere(96, 48);
            for v in &mut sphere.vertices {
                v.uv[0] *= 2.0;
            }
            crate::mesh::compute_tangents(&mut sphere.vertices, &sphere.indices);
            let vertex = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("preview sphere"), contents: bytemuck::cast_slice(&sphere.vertices), usage: wgpu::BufferUsages::VERTEX });
            let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("preview sphere"), contents: bytemuck::cast_slice(&sphere.indices), usage: wgpu::BufferUsages::INDEX });
            (vertex, index, sphere.indices.len() as u32)
        });
        let (vertex, index, indices) = (vertex.clone(), index.clone(), *indices);

        // Far enough back that the sphere fills about 85% of the picture.
        let eye = Vec3::new(0.0, 1.5, 4.7);
        let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(26f32.to_radians(), 1.0, 0.1, 20.0);
        let p = FrameParams {
            view,
            proj,
            eye,
            light: Lighting { background: false, shadow: 0.0, ..*light },
            view_mode: ViewMode::Lit,
            flat: None,
            tiles: Vec::new(),
            overlay: Overlay::Off,
            relief: 2.0 * 3f32.sqrt() * 0.04,
            occlusion: false,
            wireframe: 0.0,
        };
        self.write_globals(rs, &p);

        let target = |label, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let msaa = target("preview msaa", COLOR_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
        let resolve = target("preview", COLOR_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let resolve_view = resolve.create_view(&Default::default());
        let depth = target("preview depth", DEPTH_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("preview") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("preview"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &msaa,
                    depth_slice: None,
                    resolve_target: Some(&resolve_view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_bg, &[]);
            pass.set_bind_group(1, &material, &[]);
            pass.set_bind_group(2, self.ssao.none(), &[]);
            pass.set_vertex_buffer(0, vertex.slice(..));
            pass.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
            if sees {
                // A see-through ball is seen against a soft checker, as the viewport's glass is
                // against the scene: its far wall first, then its front over it.
                let behind = self.preview_backdrop(rs, size);
                pass.set_bind_group(3, &behind, &[]);
                pass.set_pipeline(&self.behind_pipeline);
                pass.draw_indexed(0..indices, 0, 0..1);
                pass.set_pipeline(&self.see_pipeline);
                pass.draw_indexed(0..indices, 0, 0..1);
            } else {
                pass.set_bind_group(3, &self.no_behind, &[]);
                pass.set_pipeline(&self.pipeline);
                pass.draw_indexed(0..indices, 0, 0..1);
            }
        }
        queue.submit([encoder.finish()]);
        let (_, rgba) = crate::texset::read_level(device, queue, &resolve, 0, 4);
        egui::ColorImage::from_rgba_premultiplied([size as usize, size as usize], &rgba)
    }

    /// What a see-through preview ball is seen against: a soft dark checker the size of the
    /// picture, with its blurrier levels for rough glass.
    fn preview_backdrop(&self, rs: &egui_wgpu::RenderState, size: u32) -> wgpu::BindGroup {
        let levels = 32 - size.max(1).leading_zeros();
        let texture = rs.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("preview backdrop"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let check = (size / 8).max(1);
        let mut img = image::RgbaImage::from_fn(size, size, |x, y| {
            let v = if ((x / check) + (y / check)) % 2 == 0 { 0x5a } else { 0x2c };
            image::Rgba([v, v - 4, v - 8, 255])
        });
        for l in 0..levels {
            let w = img.width();
            rs.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: l, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                img.as_raw(),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None },
                wgpu::Extent3d { width: w, height: img.height(), depth_or_array_layers: 1 },
            );
            img = image::imageops::resize(&img, (w / 2).max(1), (img.height() / 2).max(1), image::imageops::FilterType::Triangle);
        }
        let view = texture.create_view(&Default::default());
        rs.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("preview backdrop"), layout: &self.behind_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }] })
    }

    /// The model as painted, unlit, with no selection drawn and nothing behind it (alpha 0):
    /// what clone and smudge paint from. Its pixels are sRGB bytes, like brush textures.
    pub fn render_source(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], p: &FrameParams) -> wgpu::TextureView {
        let q = FrameParams {
            view: p.view,
            proj: p.proj,
            eye: p.eye,
            light: Lighting { env: false, background: false, shadow: 0.0, ..p.light },
            view_mode: ViewMode::Colour,
            flat: p.flat,
            tiles: p.tiles.clone(),
            overlay: Overlay::Off,
            // What's painted where it lies on the texture, so clone and smudge line up.
            relief: 0.0,
            occlusion: false,
            wireframe: 0.0,
        };
        std::mem::swap(&mut self.targets, &mut self.source_targets);
        self.source_pass = true;
        self.render(rs, size, &q);
        self.source_pass = false;
        std::mem::swap(&mut self.targets, &mut self.source_targets);
        self.source_targets.as_ref().expect("just drawn").display.clone()
    }

    /// Like [`Self::render`], into a second picture of its own, for the half of a
    /// side-by-side view that isn't being worked in.
    pub fn render_side(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], p: &FrameParams) -> egui::TextureId {
        std::mem::swap(&mut self.targets, &mut self.side_targets);
        let id = self.render(rs, size, p);
        std::mem::swap(&mut self.targets, &mut self.side_targets);
        id
    }

    /// The UV and texture set under every pixel of a `size` view, row by row: `None` where
    /// the model isn't. Reads back from the GPU, so it's for one-off actions like copying.
    pub fn uvs_on_screen(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], p: &FrameParams) -> Vec<Option<([f32; 2], usize)>> {
        let Some(mesh) = &self.mesh else { return Vec::new() };
        let device = &rs.device;
        let size = [size[0].clamp(1, 8192), size[1].clamp(1, 8192)];
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let make = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor { label: Some(label), size: extent, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] })
        };
        let color = make("uv id", wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let depth = make("uv id depth", DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let g = Globals {
            view_proj: (p.proj * p.view).to_cols_array_2d(),
            cam_pos: p.eye.extend(1.0).to_array(),
            misc: [1.0, 0.0, 0.0, 0.0],
            ..bytemuck::Zeroable::zeroed()
        };
        rs.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("uv id") });
        {
            let cv = color.create_view(&Default::default());
            let dv = depth.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("uv id"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dv,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.uv_pipeline);
            pass.set_bind_group(0, &self.globals_bg, &[]);
            pass.set_vertex_buffer(0, mesh.vertex.slice(..));
            pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
            for (range, set) in &mesh.submeshes {
                pass.draw_indexed(range.clone(), 0, *set as u32..*set as u32 + 1);
            }
        }
        rs.queue.submit([enc.finish()]);
        let row = size[0] * 16;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uv id read"),
            size: padded as u64 * size[1] as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(size[1]) } },
            extent,
        );
        rs.queue.submit([enc.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = buffer.slice(..).get_mapped_range().expect("mapped");
        let mut out = Vec::with_capacity((size[0] * size[1]) as usize);
        for y in 0..size[1] as usize {
            let line: &[f32] = bytemuck::cast_slice(&mapped[y * padded as usize..y * padded as usize + row as usize]);
            out.extend(line.chunks_exact(4).map(|t| (t[3] > 0.5).then(|| ([t[0], t[1]], t[2] as usize))));
        }
        out
    }

    fn ensure_targets(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let device = &rs.device;
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let make = |label, format, samples, usage, view_formats: &[wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats,
            })
        };
        let msaa = make("viewport msaa", COLOR_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT, &[])
            .create_view(&Default::default());
        // egui shows native textures without any colour conversion, so it gets a plain
        // UNORM view of the same bytes while we render through an sRGB view.
        let resolve_tex = make(
            "viewport resolve",
            wgpu::TextureFormat::Rgba8Unorm,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            &[COLOR_FORMAT],
        );
        let resolve = resolve_tex.create_view(&wgpu::TextureViewDescriptor { format: Some(COLOR_FORMAT), ..Default::default() });
        let display = resolve_tex.create_view(&Default::default());
        let depth = make("viewport depth", DEPTH_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT, &[])
            .create_view(&Default::default());

        let mut renderer = rs.renderer.write();
        let egui_id = match &self.targets {
            Some(old) => {
                renderer.update_egui_texture_from_wgpu_texture(device, &display, wgpu::FilterMode::Nearest, old.egui_id);
                old.egui_id
            }
            None => renderer.register_native_texture(device, &display, wgpu::FilterMode::Nearest),
        };
        self.targets = Some(Targets { size, msaa, resolve, display, depth, egui_id });
    }
}

/// Towards the rig's key light.
fn key_dir(l: &Lighting) -> Vec3 {
    let up = l.preset.rig().3;
    let yaw = l.yaw + l.preset.key_turn();
    Vec3::new(yaw.sin() * 0.75, up, yaw.cos() * 0.75).normalize()
}

/// A pipeline layout with just the frame's globals, for the passes that draw no material.
fn uv_layout_for_extras(device: &wgpu::Device, globals: &wgpu::BindGroupLayout) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("globals only"), bind_group_layouts: &[Some(globals)], ..Default::default() })
}

fn srgb_to_linear(c: egui::Color32) -> [f64; 3] {
    let f = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    [f(c.r()), f(c.g()), f(c.b())]
}

/// A whole `size` texture of 4-byte pixels as bytes, row by row with no padding.
fn read_rgba(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, size: [u32; 2]) -> Vec<u8> {
    let row = size[0] * 4;
    let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read render"),
        size: padded as u64 * size[1] as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(size[1]) } },
        wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let mapped = buffer.slice(..).get_mapped_range().expect("mapped");
    let mut out = Vec::with_capacity((row * size[1]) as usize);
    for y in 0..size[1] as usize {
        out.extend_from_slice(&mapped[y * padded as usize..y * padded as usize + row as usize]);
    }
    out
}

/// The live materials' textures as bind group entries from 12: each list is one array bound
/// whole, or (without arrays) a pair for each material.
fn live_bind_entries<'a>(arrays: bool, colours: &'a [&'a wgpu::TextureView], surfaces: &'a [&'a wgpu::TextureView]) -> Vec<wgpu::BindGroupEntry<'a>> {
    if arrays {
        return vec![
            wgpu::BindGroupEntry { binding: 12, resource: wgpu::BindingResource::TextureViewArray(colours) },
            wgpu::BindGroupEntry { binding: 13, resource: wgpu::BindingResource::TextureViewArray(surfaces) },
        ];
    }
    let mut out = Vec::new();
    for (i, (c, s)) in colours.iter().zip(surfaces).enumerate() {
        out.push(wgpu::BindGroupEntry { binding: 12 + i as u32 * 2, resource: wgpu::BindingResource::TextureView(c) });
        out.push(wgpu::BindGroupEntry { binding: 13 + i as u32 * 2, resource: wgpu::BindingResource::TextureView(s) });
    }
    out
}

/// Stand-ins bound while a texture set has no live materials.
struct NoLive {
    texture: wgpu::TextureView,
    uniform: wgpu::Buffer,
}

#[cfg(test)]
mod tonemap_tests {
    use eframe::egui_wgpu::wgpu;
    use wgpu::util::DeviceExt;

    /// The viewport shader's tonemappers, run on a ramp of scene light: `result[mode][i]` is
    /// what grey `ramp()[i]` becomes (red channel; the ramp is grey, so all three agree).
    fn run() -> (Vec<f32>, Vec<Vec<f32>>) {
        let (device, queue) = crate::texset::tests::gpu();
        let source = include_str!("shaders/viewport.wgsl");
        let (a, b) = (source.find("fn aces(").expect("aces"), source.find("fn uv_checker(").expect("uv_checker"));
        let wgsl = format!(
            "struct Globals {{ misc: vec4<f32> }};\n@group(0) @binding(0) var<uniform> g: Globals;\n@group(0) @binding(1) var<storage, read> ramp: array<f32>;\n@group(0) @binding(2) var<storage, read_write> out: array<vec4<f32>>;\n{}\n@compute @workgroup_size(1)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {{ let x = ramp[id.x]; out[id.x] = vec4<f32>(tonemap(vec3<f32>(x)), 1.0); }}\n",
            &source[a..b]
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("tonemap test"), source: wgpu::ShaderSource::Wgsl(wgsl.into()) });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: None, layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
        let ramp: Vec<f32> = (0..=64).map(|i| (i as f32 / 64.0).powi(2) * 8.0).collect();
        let ramp_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&ramp), usage: wgpu::BufferUsages::STORAGE });
        let mut results = Vec::new();
        for mode in 0..4 {
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[1.0f32, 0.0, mode as f32, 0.0]), usage: wgpu::BufferUsages::UNIFORM });
            let out = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: ramp.len() as u64 * 16, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
            let read = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: ramp.len() as u64 * 16, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: ramp_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: out.as_entire_binding() },
                ],
            });
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(ramp.len() as u32, 1, 1);
            }
            enc.copy_buffer_to_buffer(&out, 0, &read, 0, ramp.len() as u64 * 16);
            queue.submit([enc.finish()]);
            read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let data: Vec<f32> = bytemuck::cast_slice::<u8, f32>(&read.slice(..).get_mapped_range().expect("mapped")).chunks_exact(4).map(|p| p[0]).collect();
            results.push(data);
        }
        (ramp, results)
    }

    fn at(ramp: &[f32], result: &[f32], x: f32) -> f32 {
        let i = ramp.iter().position(|&r| r >= x).expect("on the ramp");
        result[i]
    }

    #[test]
    fn every_tonemapper_stays_in_range_and_only_ever_brightens_with_the_light() {
        let (ramp, results) = run();
        for (mode, r) in results.iter().enumerate() {
            assert!(r.iter().all(|v| (0.0..=1.0).contains(v)), "mode {mode} stays within the screen's range");
            assert!(r.windows(2).all(|w| w[1] >= w[0] - 1e-4), "mode {mode} never darkens as light rises");
            assert!(r[0] < 0.02, "mode {mode}: black stays black, not {}", r[0]);
            assert!(*r.last().unwrap() > 0.85, "mode {mode}: 8 times white is bright, not {}", r.last().unwrap());
        }
        // Linear is the light itself, clipped.
        for (x, v) in ramp.iter().zip(&results[3]) {
            assert!((v - x.min(1.0)).abs() < 1e-5, "linear {x} -> {v}");
        }
        // Neutral leaves ordinary colours alone (to within the 0.04 it lifts off the bottom).
        assert!((at(&ramp, &results[2], 0.5) - 0.46).abs() < 0.05);
        // Mid grey stays mid grey under AgX and ACES, the point of both curves.
        for mode in [0usize, 1] {
            let v = at(&ramp, &results[mode], 0.18);
            assert!((0.12..=0.32).contains(&v), "mode {mode} maps 18% grey to {v}");
        }
        // The curves differ where it matters: a bright highlight.
        let high: Vec<f32> = results.iter().map(|r| at(&ramp, r, 2.0)).collect();
        assert!(high[3] > high[0] && high[0] > high[1], "linear clips, ACES is brighter than AgX at 2.0: {high:?}");
    }
}
