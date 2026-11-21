//! Mesh bakes for a texture set: ambient occlusion, curvature, thickness and world normals,
//! worked out on the GPU from views of the model all round it (see `shaders/bake.wgsl`).
//! They light the material (occlusion) and make layer masks: worn edges from curvature,
//! grime in the crevices from occlusion, thin parts from thickness.

use eframe::egui_wgpu::wgpu;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::mesh::{Mesh, Vertex};

/// How many directions the model is seen from. More is smoother and slower.
const VIEWS: usize = 96;
/// Each view's size in pixels.
const VIEW_RES: u32 = 768;
/// How far either side the curvature looks, in view pixels: wider gives broader edges.
const REACH: f32 = 8.0;

/// One texture set's bakes, as grey bytes one per texel (and RGB for the normal), at its set's size.
pub struct Bakes {
    /// Texels along each side.
    pub size: u32,
    pub ao: Vec<u8>,
    /// 0.5 is flat; brighter is convex, darker is a crease.
    pub curvature: Vec<u8>,
    /// White where the model is thin.
    pub thickness: Vec<u8>,
    /// RGB, world space, 0.5 is zero.
    pub normal: Vec<u8>,
    /// The occlusion on the GPU, for lighting the material.
    pub ao_view: wgpu::TextureView,
    /// Colour ID per texel: the part or material of the high-poly model there, or of this one
    /// without one ([`crate::highpoly::NO_ID`] where nothing is).
    pub ids: Vec<u16>,
    /// How far up the model each texel is: 0 at its lowest point, 255 at its highest.
    pub up: Vec<u8>,
    /// Baked from a high-poly model: its name, the tangent-space normal map (RGBA, on the
    /// GPU too, laid under the painted height's normals), and the share of texels whose rays
    /// found nothing within reach.
    pub high: Option<HighBake>,
}

pub struct HighBake {
    pub normal_map: Vec<u8>,
    pub normal_view: wgpu::TextureView,
    /// The high-poly surface's height over the game model's (128 level), added to the
    /// material's height in the maps.
    pub height: Vec<u8>,
    pub height_view: wgpu::TextureView,
    pub missed: f32,
}

/// A high-poly model to bake from: the model, its triangles on the GPU, and how far the rays
/// reach either side of the game model's surface, in model units.
pub struct FromHigh<'a> {
    pub model: &'a crate::highpoly::HighPoly,
    pub vertices: &'a wgpu::Buffer,
    pub indices: &'a wgpu::Buffer,
    pub reach: f32,
}

/// Which bake a mask is made from, and how.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MaskFrom {
    /// Convex edges, for wear.
    Edges,
    /// Creases and corners the light doesn't reach, for grime.
    Crevices,
    /// Thin parts, for light shining through or worn-through paint.
    Thin,
    /// Surfaces facing the sky, for dust, snow and moss.
    FacingUp,
    /// The lower part of the model, for dirt and mud splashed up from the ground.
    LowDown,
}

impl MaskFrom {
    pub const ALL: [MaskFrom; 5] = [MaskFrom::Edges, MaskFrom::Crevices, MaskFrom::Thin, MaskFrom::FacingUp, MaskFrom::LowDown];

    pub fn name(self) -> &'static str {
        match self {
            MaskFrom::Edges => "Edges",
            MaskFrom::Crevices => "Crevices",
            MaskFrom::Thin => "Thin parts",
            MaskFrom::FacingUp => "Facing up",
            MaskFrom::LowDown => "Low down",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            MaskFrom::Edges => "Shows the layer on the model's outer edges, from its curvature: worn paint, chipped corners",
            MaskFrom::Crevices => "Shows the layer where light doesn't reach, from its occlusion: dirt and grime",
            MaskFrom::Thin => "Shows the layer where the model is thin, from its thickness",
            MaskFrom::FacingUp => "Shows the layer on surfaces facing the sky: dust, snow, moss, bird mess",
            MaskFrom::LowDown => "Shows the layer on the lower part of the model, fading upwards: dirt and mud from the ground",
        }
    }

    /// The mask's grey, white showing the layer.
    pub fn mask(self, b: &Bakes) -> Vec<u8> {
        let ramp = |v: u8, lo: f32, hi: f32| (crate::brush_texture::smoothstep(lo, hi, v as f32 / 255.0) * 255.0).round() as u8;
        match self {
            MaskFrom::Edges => b.curvature.iter().map(|&v| ramp(v, 0.53, 0.7)).collect(),
            MaskFrom::Crevices => b.ao.iter().map(|&v| ramp(255 - v, 0.15, 0.6)).collect(),
            MaskFrom::Thin => b.thickness.iter().map(|&v| ramp(v, 0.3, 0.9)).collect(),
            // World normal Y, stored with 0.5 for level: fading in from about 65 degrees off
            // straight up, full by about 35.
            MaskFrom::FacingUp => b.normal.chunks_exact(3).map(|n| ramp(n[1], 0.72, 0.9)).collect(),
            MaskFrom::LowDown => b.up.iter().map(|&v| ramp(255 - v, 0.6, 0.92)).collect(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    dir: [f32; 4],
    misc: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
}

/// Directions spread evenly over a sphere.
fn directions(n: usize) -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
            let r = (1.0 - y * y).sqrt();
            let a = golden * i as f32;
            Vec3::new(r * a.cos(), y, r * a.sin())
        })
        .collect()
}

/// Bake the triangles in `ranges` (one texture set) of `mesh`, already on the GPU as
/// `vertices` and `indices`, carried past UV island edges with `padding` (see
/// [`crate::texset::TextureSet::padding_map`]).
pub fn bake(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mesh: &Mesh,
    vertices: &wgpu::Buffer,
    indices: &wgpu::Buffer,
    ranges: &[std::ops::Range<u32>],
    padding: Option<&[u32]>,
    size: u32,
    high: Option<FromHigh<'_>>,
) -> Bakes {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("bake"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/bake.wgsl").into()) });
    let (mut lo, mut hi) = mesh.bounds();
    if let Some(h) = &high {
        // The views take in the high-poly model too, in case it reaches past the game one.
        let (hlo, hhi) = h.model.mesh.bounds();
        (lo, hi) = (lo.min(hlo), hi.max(hhi));
    }
    let centre = (lo + hi) * 0.5;
    let diameter = (hi - lo).length().max(1e-4);
    let radius = diameter * 0.5;

    let tex = |label, size: u32, format, usage| {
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
    let attach = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let layout_pos = tex("bake positions", size, wgpu::TextureFormat::Rgba32Float, attach | wgpu::TextureUsages::COPY_DST);
    let layout_normal = tex("bake normals", size, wgpu::TextureFormat::Rgba32Float, attach | wgpu::TextureUsages::COPY_DST);
    let view_normal = tex("view normal", VIEW_RES, wgpu::TextureFormat::Rgba16Float, attach);
    let view_near = tex("view near", VIEW_RES, wgpu::TextureFormat::Depth32Float, attach);
    let view_far = tex("view far", VIEW_RES, wgpu::TextureFormat::Depth32Float, attach);
    let view_curv = tex("view curvature", VIEW_RES, wgpu::TextureFormat::R32Float, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING);
    let storage_out = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
    let out_maps = tex("bake maps", size, wgpu::TextureFormat::Rgba8Unorm, storage_out);
    let out_normal = tex("bake world normal", size, wgpu::TextureFormat::Rgba8Unorm, storage_out);
    let view = |t: &wgpu::Texture| t.create_view(&Default::default());
    let texels = (size * size) as u64;
    let tally = device.create_buffer(&wgpu::BufferDescriptor { label: Some("bake tally"), size: texels * 32, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bake uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let vertex_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
    };
    let render = |label: &str, vs: &str, fs: &str, targets: &[Option<wgpu::ColorTargetState>], depth: Option<wgpu::CompareFunction>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[Some(vertex_layout.clone())] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some(fs), compilation_options: Default::default(), targets }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: depth.map(|compare| wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let target = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
    let layout_pipe = render("bake layout", "vs_layout", "fs_layout", &[target(wgpu::TextureFormat::Rgba32Float), target(wgpu::TextureFormat::Rgba32Float)], None);
    let near_pipe = render("bake view", "vs_view", "fs_view", &[target(wgpu::TextureFormat::Rgba16Float)], Some(wgpu::CompareFunction::Less));
    let far_pipe = render("bake far", "vs_view", "fs_far", &[], Some(wgpu::CompareFunction::Greater));
    let compute = |entry: &str| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: None, module: &shader, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
    };
    let (curv_pipe, gather_pipe, finish_pipe) = (compute("curvature"), compute("gather"), compute("finish"));

    let draw_all = |pass: &mut wgpu::RenderPass<'_>| {
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for r in ranges {
            pass.draw_indexed(r.clone(), 0, 0..1);
        }
    };
    // What the views see: the high-poly model when there is one, so its detail shades and
    // shadows the bakes.
    let draw_occluder = |pass: &mut wgpu::RenderPass<'_>| match &high {
        Some(h) => {
            pass.set_vertex_buffer(0, h.vertices.slice(..));
            pass.set_index_buffer(h.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..h.model.mesh.indices.len() as u32, 0, 0..1);
        }
        None => draw_all(pass),
    };

    // The UV layout's positions and normals: on the game model, or where its rays meet the
    // high-poly one.
    let mut traced = None;
    if let Some(h) = &high {
        let write = |tex: &wgpu::Texture, y: u32, rows: u32, data: &[[f32; 4]]| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: 0, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(data),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 16), rows_per_image: Some(rows) },
                wgpu::Extent3d { width: size, height: rows, depth_or_array_layers: 1 },
            );
        };
        let started = std::time::Instant::now();
        traced = Some(crate::highpoly::trace(mesh, ranges, h.model, size, h.reach, |y, rows, points, normals| {
            write(&layout_pos, y, rows, points);
            write(&layout_normal, y, rows, normals);
        }));
        log::info!("traced {size}x{size} texels against {} triangles in {:.2}s", h.model.mesh.triangle_count(), started.elapsed().as_secs_f32());
    }
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bake layout") });
    if high.is_none() {
        let (pv, nv) = (view(&layout_pos), view(&layout_normal));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bake layout"),
            color_attachments: &[colour_attach(&pv, wgpu::Color::TRANSPARENT), colour_attach(&nv, wgpu::Color::TRANSPARENT)],
            ..Default::default()
        });
        pass.set_pipeline(&layout_pipe);
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout_pipe.get_bind_group_layout(0), entries: &[] });
        pass.set_bind_group(0, &bg, &[]);
        draw_all(&mut pass);
    }
    enc.clear_buffer(&tally, 0, None);
    queue.submit([enc.finish()]);

    let px_world = diameter / VIEW_RES as f32;
    for dir in directions(VIEWS) {
        let eye = centre + dir * diameter;
        let up_hint = if dir.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
        let view_m = Mat4::look_at_rh(eye, centre, up_hint);
        let proj = Mat4::orthographic_rh(-radius, radius, -radius, radius, 0.0, diameter * 2.0);
        let right = view_m.inverse().transform_vector3(Vec3::X);
        let up = view_m.inverse().transform_vector3(Vec3::Y);
        let u = Uniforms {
            view_proj: (proj * view_m).to_cols_array_2d(),
            dir: dir.extend(px_world).to_array(),
            misc: [diameter, VIEW_RES as f32, REACH, 0.0],
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
        };
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(&u));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bake view") });
        let (nv, nearv, farv, curvv) = (view(&view_normal), view(&view_near), view(&view_far), view(&view_curv));
        for (pipe, colour, depth, clear) in [(&near_pipe, Some(&nv), &nearv, 1.0), (&far_pipe, None, &farv, 0.0)] {
            let colours: Vec<_> = colour.iter().map(|c| colour_attach(c, wgpu::Color::TRANSPARENT)).collect();
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake view"),
                color_attachments: &colours,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0), entries: &[entry(0, uniforms.as_entire_binding())] });
            pass.set_bind_group(0, &bg, &[]);
            draw_occluder(&mut pass);
        }
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&curv_pipe);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &curv_pipe.get_bind_group_layout(0),
                entries: &[
                    entry(0, uniforms.as_entire_binding()),
                    entry(1, wgpu::BindingResource::TextureView(&nv)),
                    entry(2, wgpu::BindingResource::TextureView(&nearv)),
                    entry(3, wgpu::BindingResource::TextureView(&curvv)),
                ],
            });
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(VIEW_RES.div_ceil(8), VIEW_RES.div_ceil(8), 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&gather_pipe);
            let (pv, lnv) = (view(&layout_pos), view(&layout_normal));
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &gather_pipe.get_bind_group_layout(0),
                entries: &[
                    entry(0, uniforms.as_entire_binding()),
                    entry(2, wgpu::BindingResource::TextureView(&nearv)),
                    entry(4, wgpu::BindingResource::TextureView(&pv)),
                    entry(5, wgpu::BindingResource::TextureView(&lnv)),
                    entry(6, wgpu::BindingResource::TextureView(&farv)),
                    entry(7, wgpu::BindingResource::TextureView(&curvv)),
                    entry(8, tally.as_entire_binding()),
                ],
            });
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), 1);
        }
        queue.submit([enc.finish()]);
    }

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bake finish") });
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&finish_pipe);
        let (pv, lnv, mv, onv) = (view(&layout_pos), view(&layout_normal), view(&out_maps), view(&out_normal));
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &finish_pipe.get_bind_group_layout(0),
            entries: &[
                entry(4, wgpu::BindingResource::TextureView(&pv)),
                entry(5, wgpu::BindingResource::TextureView(&lnv)),
                entry(8, tally.as_entire_binding()),
                entry(9, wgpu::BindingResource::TextureView(&mv)),
                entry(10, wgpu::BindingResource::TextureView(&onv)),
            ],
        });
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), 1);
    }
    queue.submit([enc.finish()]);
    let (_, maps) = crate::texset::read_level(device, queue, &out_maps, 0, 4);
    let (_, normal) = crate::texset::read_level(device, queue, &out_normal, 0, 4);
    let channel = |k: usize| maps.chunks_exact(4).map(|c| c[k]).collect::<Vec<u8>>();
    let (mut ao, mut curvature, mut thickness) = (channel(0), channel(1), channel(2));
    if let Some(padding) = padding {
        for bytes in [&mut ao, &mut curvature, &mut thickness] {
            crate::selection::pad(bytes, padding, size as usize);
        }
    }
    let ao_texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("baked occlusion"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &ao,
    );
    let ao_view = ao_texture.create_view(&Default::default());
    let (own_ids, mut up) = crate::highpoly::layout_ids(mesh, ranges, size);
    let mut ids = match &mut traced {
        Some(t) => std::mem::take(&mut t.ids),
        None => own_ids,
    };
    if let Some(padding) = padding {
        for (t, &p) in padding.iter().enumerate() {
            let from = (p >> 16) as usize * size as usize + (p & 0xffff) as usize;
            if p != u32::MAX && from != t && from < ids.len() {
                ids[t] = ids[from];
                up[t] = up[from];
            }
        }
    }
    let high = traced.map(|mut t| {
        if let Some(padding) = padding {
            pad_rgba(&mut t.normal_map, padding, size as usize);
            crate::selection::pad(&mut t.height, padding, size as usize);
        }
        let height_texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("baked height"),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &t.height,
        );
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("baked normal map"),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &t.normal_map,
        );
        HighBake {
            normal_view: texture.create_view(&Default::default()),
            normal_map: t.normal_map,
            height_view: height_texture.create_view(&Default::default()),
            height: t.height,
            missed: if t.covered == 0 { 0.0 } else { t.missed as f32 / t.covered as f32 },
        }
    });
    let mut normal = normal;
    if let Some(padding) = padding {
        pad_rgba(&mut normal, padding, size as usize);
    }
    Bakes { size, curvature, thickness, normal: normal.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect(), ao, ao_view, ids, up, high }
}

/// Carry RGBA texels past UV island edges, as [`crate::selection::pad`] does for one channel.
fn pad_rgba(px: &mut [u8], padding: &[u32], size: usize) {
    for (t, &p) in padding.iter().enumerate() {
        if p == u32::MAX {
            continue;
        }
        let from = (p >> 16) as usize * size + (p & 0xffff) as usize;
        if from != t && from * 4 + 4 <= px.len() {
            px.copy_within(from * 4..from * 4 + 4, t * 4);
        }
    }
}

fn colour_attach(v: &wgpu::TextureView, clear: wgpu::Color) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment { view: v, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store } })
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cube: its faces see the whole sky (no occlusion), its edges are convex, and it
    /// isn't thin anywhere.
    #[test]
    fn a_cube_bakes_open_faces_and_convex_edges() {
        let (device, queue) = crate::texset::tests::gpu();
        let mesh = crate::mesh::cube();
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&mesh.vertices), usage: wgpu::BufferUsages::VERTEX });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&mesh.indices), usage: wgpu::BufferUsages::INDEX });
        let b = bake(&device, &queue, &mesh, &vertices, &indices, &[0..mesh.indices.len() as u32], None, crate::texset::size(), None);
        // The middle of the first face's UVs, and a point just inside its edge.
        let size = b.size as usize;
        let tri = &mesh.indices[0..3];
        let uv = |k: usize| glam::Vec2::from(mesh.vertices[tri[k] as usize].uv);
        let (a, bb, c) = (uv(0), uv(1), uv(2));
        let at = |p: glam::Vec2| ((p.y * size as f32) as usize).min(size - 1) * size + ((p.x * size as f32) as usize).min(size - 1);
        let middle = at((a + bb + c) / 3.0);
        assert!(b.ao[middle] > 230, "an open face isn't occluded: {}", b.ao[middle]);
        assert!((b.curvature[middle] as i32 - 128).abs() < 20, "a flat face is flat: {}", b.curvature[middle]);
        let near_edge = at(a.lerp(bb, 0.5).lerp((a + bb + c) / 3.0, 0.004));
        assert!(b.curvature[near_edge] > 170, "an outer edge is convex: {}", b.curvature[near_edge]);
        assert!(b.thickness[middle] < 80, "a solid cube isn't thin: {}", b.thickness[middle]);
    }

    #[test]
    fn directions_cover_the_sphere_evenly() {
        let d = directions(VIEWS);
        assert!(d.iter().all(|v| (v.length() - 1.0).abs() < 1e-4));
        let mean = d.iter().copied().sum::<Vec3>() / d.len() as f32;
        assert!(mean.length() < 0.05, "no side favoured: {mean}");
    }
}
