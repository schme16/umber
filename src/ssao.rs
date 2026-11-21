//! Screen-space ambient occlusion and contact shadows for the viewport. Each frame the model is
//! drawn once more, small, into a depth and normal buffer; a half-resolution pass works out
//! how much of the sky each pixel sees past the model's nearby shapes, and whether a short ray
//! towards the main light is blocked; a blur that keeps to surfaces smooths it. The lit shader
//! reads the result (group 2) to darken creases and the shadowed side of what touches.

use eframe::egui_wgpu::wgpu;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    light: [f32; 4],
    params: [f32; 4],
}

/// What a frame's occlusion is worked out from.
pub struct Frame {
    pub view_proj: Mat4,
    pub eye: Vec3,
    /// Towards the main light, and how dark its contact shadows go (0 for none).
    pub light: Vec3,
    pub contact: f32,
    /// How far, in model units, nearby shapes darken a surface.
    pub radius: f32,
}

struct Targets {
    size: [u32; 2],
    depth: wgpu::TextureView,
    normal: wgpu::TextureView,
    raw: wgpu::TextureView,
    ao: wgpu::TextureView,
    ao_group: wgpu::BindGroup,
    blur_group: wgpu::BindGroup,
    /// The lit shader's group 2: the blurred result.
    frame_group: wgpu::BindGroup,
}

pub struct Ssao {
    gbuf: wgpu::RenderPipeline,
    ao: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    frame_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// Group 2 with nothing occluded, for frames without it and for material previews.
    none: wgpu::BindGroup,
    targets: Option<Targets>,
}

impl Ssao {
    /// `viewport` is the viewport shader (its `vs_main` and `fs_gbuf` draw the buffers), drawn
    /// with the frame's globals in group 0.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, viewport: &wgpu::ShaderModule, globals: &wgpu::BindGroupLayout, vertex: wgpu::VertexBufferLayout<'_>) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssao"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ssao.wgsl").into()),
        });
        let tex = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                tex(1, wgpu::TextureSampleType::Depth),
                tex(2, float),
                tex(3, float),
            ],
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport occlusion"),
            entries: &[
                tex(0, wgpu::TextureSampleType::Float { filterable: true }),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let gbuf_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssao buffers"),
            bind_group_layouts: &[Some(globals)],
            ..Default::default()
        });
        let gbuf = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ssao buffers"),
            layout: Some(&gbuf_layout),
            vertex: wgpu::VertexState { module: viewport, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[Some(vertex)] },
            fragment: Some(wgpu::FragmentState {
                module: viewport,
                entry_point: Some("fs_gbuf"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: NORMAL_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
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
        let pass_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssao"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let full = |label, entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pass_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: AO_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let ao = full("ssao", "fs_ssao");
        let blur = full("ssao blur", "fs_blur");
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ssao params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ssao"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let white = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("no occlusion"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255u8; 4],
            )
            .create_view(&Default::default());
        let none = frame_group(device, &frame_layout, &white, &sampler);
        Self { gbuf, ao, blur, layout, frame_layout, params, sampler, none, targets: None }
    }

    /// The lit shader's group 2 layout.
    pub fn frame_layout(&self) -> &wgpu::BindGroupLayout {
        &self.frame_layout
    }

    /// Group 2 with nothing occluded.
    pub fn none(&self) -> &wgpu::BindGroup {
        &self.none
    }

    /// Group 2 with this frame's occlusion; nothing occluded before the first [`Ssao::run`].
    pub fn group(&self) -> &wgpu::BindGroup {
        self.targets.as_ref().map(|t| &t.frame_group).unwrap_or(&self.none)
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let make = |label, format, w: u32, h: u32, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (w, h) = (size[0], size[1]);
        let depth = make("ssao depth", DEPTH_FORMAT, w, h, usage);
        let normal = make("ssao normals", NORMAL_FORMAT, w, h, usage);
        let raw = make("ssao raw", AO_FORMAT, w.div_ceil(2), h.div_ceil(2), usage);
        let ao = make("ssao", AO_FORMAT, w.div_ceil(2), h.div_ceil(2), usage);
        let group = |third: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ssao"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&normal) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(third) },
                ],
            })
        };
        // The occlusion pass reads no result yet; the normals stand in for binding 3.
        let ao_group = group(&normal);
        let blur_group = group(&raw);
        let frame_group = frame_group(device, &self.frame_layout, &ao, &self.sampler);
        self.targets = Some(Targets { size, depth, normal, raw, ao, ao_group, blur_group, frame_group });
    }

    /// Work out this frame's occlusion. `draw` draws the model's triangles with the pass's
    /// pipeline and globals already set (vertex and index buffers are its to set).
    pub fn run(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, size: [u32; 2], globals: &wgpu::BindGroup, f: &Frame, draw: impl FnOnce(&mut wgpu::RenderPass<'_>)) {
        self.ensure_targets(device, size);
        let t = self.targets.as_ref().expect("made above");
        let p = Params {
            view_proj: f.view_proj.to_cols_array_2d(),
            inv_view_proj: f.view_proj.inverse().to_cols_array_2d(),
            cam_pos: f.eye.extend(1.0).to_array(),
            light: f.light.normalize_or(Vec3::Y).extend(f.contact).to_array(),
            params: [f.radius, 1.8, size[0] as f32, size[1] as f32],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssao buffers"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.normal,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 1.0, b: 0.0, a: 0.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.gbuf);
            pass.set_bind_group(0, globals, &[]);
            draw(&mut pass);
        }
        for (pipeline, group, target, label) in [(&self.ao, &t.ao_group, &t.raw, "ssao"), (&self.blur, &t.blur_group, &t.ao, "ssao blur")] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn frame_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("viewport occlusion"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

/// The direction most of an environment's light comes from, from its diffuse harmonics (the
/// order and turn [`crate::renderer`] gives them), and how much more it comes from there than
/// from everywhere (0 even, towards 1 like a sun).
pub fn main_light(sh: &[[f32; 4]; 9], turn: f32) -> (Vec3, f32) {
    let lum = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    // The harmonics are in the environment's own frame: y, z, x in bands 1 to 3.
    let e = Vec3::new(lum(sh[3]), lum(sh[1]), lum(sh[2]));
    let (c, s) = (turn.cos(), turn.sin());
    // Back into the world: the turn the viewport applies to look things up, undone.
    let world = Vec3::new(c * e.x + s * e.z, e.y, -s * e.x + c * e.z);
    let strength = (world.length() / lum(sh[0]).max(1e-5) * 0.9).clamp(0.0, 1.0);
    (world.normalize_or(Vec3::Y), strength)
}
