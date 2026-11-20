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
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    key_dir: [f32; 4],
    fill_dir: [f32; 4],
    /// unused, unused, view mode, unused
    params: [f32; 4],
    /// exposure, unused...
    misc: [f32; 4],
}

pub struct FrameParams {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    pub light_yaw: f32,
    pub view_mode: ViewMode,
    pub exposure: f32,
    /// How the mask bound with [`ViewportRenderer::sync`] shows.
    pub overlay: Overlay,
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
}

struct GpuMesh {
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    /// Index range and which texture set (material) draws it.
    submeshes: Vec<(std::ops::Range<u32>, usize)>,
    /// One bind group per texture set.
    materials: Vec<wgpu::BindGroup>,
}

struct Targets {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    resolve: wgpu::TextureView,
    depth: wgpu::TextureView,
    egui_id: egui::TextureId,
}

pub struct ViewportRenderer {
    pipeline: wgpu::RenderPipeline,
    /// Draws each pixel's UV and texture set, for reading back.
    uv_pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mesh: Option<GpuMesh>,
    targets: Option<Targets>,
    /// A clear texel, bound where no mask is shown.
    no_overlay: wgpu::TextureView,
    /// Whether the mask shown is inverted.
    overlay_inverted: bool,
    /// Per texture set, what its bind group shows: the mask and the selection (as pointers,
    /// 0 for none).
    bound: Vec<(usize, usize)>,
}

impl ViewportRenderer {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = &rs.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewport shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/viewport.wgsl").into()),
        });

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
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
            ],
        });

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals bg"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewport layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&material_layout)],
            ..Default::default()
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("viewport pipeline"),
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
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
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
        Self { pipeline, uv_pipeline, globals, globals_bg, material_layout, sampler, mesh: None, targets: None, no_overlay, overlay_inverted: false, bound: Vec::new() }
    }

    fn material_bg(&self, device: &wgpu::Device, set: &TextureSet, overlay: Option<&wgpu::TextureView>, selection: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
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
            ],
        })
    }

    /// Bind `overlay` (a mask to show over texture set `set`, and whether it's inverted) and
    /// each set's selection. Cheap to call every frame: a set's bind group is only rebuilt when
    /// what it shows changed.
    pub fn sync(&mut self, device: &wgpu::Device, sets: &[TextureSet], overlay: Option<(usize, &Rc<Mask>, bool)>) {
        self.overlay_inverted = overlay.is_some_and(|(.., i)| i);
        let Some(count) = self.mesh.as_ref().map(|m| m.materials.len()) else { return };
        self.bound.resize(count, (0, 0));
        for (i, set) in sets.iter().enumerate().take(count) {
            let mask = overlay.filter(|(s, ..)| *s == i).map(|(_, m, _)| m);
            let selection = set.selection.as_ref().map(|s| &s.mask);
            let key = (mask.map_or(0, |m| Rc::as_ptr(m) as usize), selection.map_or(0, |m| Rc::as_ptr(m) as usize));
            if self.bound[i] == key {
                continue;
            }
            let bg = self.material_bg(device, set, mask.map(|m| m.view()), selection.map(|m| m.view()));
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
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let materials = sets.iter().map(|set| self.material_bg(device, set, None, None)).collect();
        let submeshes = mesh
            .submeshes
            .iter()
            .map(|s| (s.index_start..s.index_start + s.index_count, s.material.min(sets.len().saturating_sub(1))))
            .collect();
        self.mesh = Some(GpuMesh { vertex, index, submeshes, materials });
        self.bound = vec![(0, 0); sets.len()];
    }

    /// The mesh's vertex and index buffers, and the index ranges each texture set draws.
    pub fn mesh_draw(&self, set: usize) -> Option<crate::brush::MeshDraw<'_>> {
        let mesh = self.mesh.as_ref()?;
        let ranges = mesh.submeshes.iter().filter(|(_, m)| *m == set).map(|(r, _)| r.clone()).collect();
        Some(crate::brush::MeshDraw { vertices: &mesh.vertex, indices: &mesh.index, ranges, only: None })
    }

    /// What a frame of the viewport draws.
    pub fn draw_counts(&self) -> crate::stats::DrawCounts {
        let Some(mesh) = &self.mesh else { return Default::default() };
        let drawn = mesh.submeshes.iter().filter(|(_, m)| mesh.materials.get(*m).is_some());
        let (triangles, draw_calls) = drawn.fold((0u64, 0u32), |(t, d), (r, _)| (t + (r.len() / 3) as u64, d + 1));
        crate::stats::DrawCounts { triangles, draw_calls }
    }

    /// Render one frame at `size` physical pixels and return the egui texture showing it.
    pub fn render(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], p: &FrameParams) -> egui::TextureId {
        let size = [size[0].clamp(1, 8192), size[1].clamp(1, 8192)];
        self.ensure_targets(rs, size);
        let targets = self.targets.as_ref().expect("targets just created");

        let key = Vec3::new(p.light_yaw.sin() * 0.75, 0.62, p.light_yaw.cos() * 0.75).normalize();
        let fill = Vec3::new(-key.x, 0.25, -key.z).normalize();
        let g = Globals {
            view_proj: (p.proj * p.view).to_cols_array_2d(),
            cam_pos: p.eye.extend(1.0).to_array(),
            key_dir: key.extend(0.0).to_array(),
            fill_dir: fill.extend(0.0).to_array(),
            params: [p.overlay as u32 as f32, self.overlay_inverted as u32 as f32, p.view_mode as u32 as f32, 0.0],
            misc: [p.exposure, 0.0, 0.0, 0.0],
        };
        rs.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));

        let mut encoder = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("viewport") });
        let timer = crate::stats::timestamps("Drawing the model");
        {
            let bg = srgb_to_linear(crate::theme::VIEWPORT);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.msaa,
                    depth_slice: None,
                    resolve_target: Some(&targets.resolve),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0], g: bg[1], b: bg[2], a: 1.0 }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer.as_ref().map(crate::stats::Slot::render),
                ..Default::default()
            });
            if let Some(mesh) = &self.mesh {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_vertex_buffer(0, mesh.vertex.slice(..));
                pass.set_index_buffer(mesh.index.slice(..), wgpu::IndexFormat::Uint32);
                for (range, material) in &mesh.submeshes {
                    if let Some(bg) = mesh.materials.get(*material) {
                        pass.set_bind_group(1, bg, &[]);
                        pass.draw_indexed(range.clone(), 0, 0..1);
                    }
                }
            }
        }
        rs.queue.submit([encoder.finish()]);
        targets.egui_id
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
            key_dir: [0.0; 4],
            fill_dir: [0.0; 4],
            params: [0.0; 4],
            misc: [1.0, 0.0, 0.0, 0.0],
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
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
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
        self.targets = Some(Targets { size, msaa, resolve, depth, egui_id });
    }
}

fn srgb_to_linear(c: egui::Color32) -> [f64; 3] {
    let f = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    [f(c.r()), f(c.g()), f(c.b())]
}
