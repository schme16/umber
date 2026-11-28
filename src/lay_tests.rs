//! A fill kept as settings and laid by the compositor must look, composite and export exactly
//! as the same fill made as pixels by the brush (see `shaders/lay.wgsl`).

use crate::brush::{BrushEngine, Dab, Mode, MeshDraw, Paint, Target, TexturePaint, View};
use crate::brush_texture::{GpuTexture, Pattern, Pixels, Projection, Source};
use crate::mesh::{Image, Vertex};
use crate::texset::tests::gpu;
use crate::texset::{read_level, BlendMode, Channels, Compositor, Fill, Layer, PaintPixels, Placement, TextureSet};
use eframe::egui::Color32;
use eframe::egui_wgpu::wgpu;
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use glam::{Mat4, Vec3};

const N: u32 = 512;

/// A texture with detail at every size, so how finely it is looked up shows: bricks of varying
/// colour, a gradient and fine noise, with height, roughness and metalness of their own.
fn material(device: &wgpu::Device, queue: &wgpu::Queue) -> GpuTexture {
    let w = 256u32;
    let hash = |x: u32, y: u32| ((x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)).wrapping_mul(2246822519) >> 24) as u8;
    let mut colour = Vec::new();
    let mut surface = Vec::new();
    for y in 0..w {
        for x in 0..w {
            let brick = hash(x / 32, y / 16 + (x / 32) % 2 * 3);
            let mortar = x % 32 < 2 || y % 16 < 2;
            let noise = hash(x, y) / 8;
            let c = if mortar { [60, 58, 55] } else { [brick / 2 + 100 + noise / 2, (x * 255 / w) as u8 / 2 + 40, (y * 255 / w) as u8 / 3 + noise] };
            colour.extend([c[0], c[1], c[2], 255]);
            let h = if mortar { 40 } else { 150 + noise };
            surface.extend([h, 60 + brick / 3, if (x / 64 + y / 64) % 2 == 0 { 30 } else { 200 }, 255]);
        }
    }
    let px = Pixels {
        colour: Image { width: w, height: w, rgba: colour },
        height: Image { width: w, height: w, rgba: surface },
        effects: None,
        rough_map: true,
        metal_map: true,
        found: Vec::new(),
    };
    GpuTexture::upload(device, queue, &px)
}

/// The whole UV square as two triangles, for painting into and for the islands.
struct Quad {
    vertices: wgpu::Buffer,
    ids: wgpu::Buffer,
    indices: wgpu::Buffer,
    view: View,
}

impl Quad {
    fn new(device: &wgpu::Device) -> Self {
        let v = |x: f32, y: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)];
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let init = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view_proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        Quad {
            vertices: init(bytemuck::cast_slice(&verts), wgpu::BufferUsages::VERTEX),
            ids: init(bytemuck::cast_slice(&[1u32; 4]), wgpu::BufferUsages::VERTEX),
            indices: init(bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX),
            view: View { view_proj, eye, size: [256, 256], along: None, flat: false },
        }
    }

    fn draw(&self) -> MeshDraw<'_> {
        MeshDraw { vertices: &self.vertices, indices: &self.indices, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false }
    }
}

/// A brush's paint with nothing set but a fill's colour and a texture's place to be added.
pub(crate) fn plain_paint() -> Paint {
    Paint {
        mode: Mode::Fill,
        colour: [1.0, 1.0, 1.0],
        material: [0.45, 0.15, 0.7],
        channels: [true; 4],
        glow: None,
        alpha: None,
        coat: None,
        sheen: None,
        subsurface: None,
        aniso: None,
        transmission: None,
        hardness: 1.0,
        fill_opacity: 1.0,
        texture: None,
        stamped: false,
        grain: None,
        decal: false,
        square: false,
        source: None,
        smear: false,
        blur: None,
        gradient: None,
        mirror: None,
    }
}

/// How a fill is laid, for the matrix of looks below.
#[derive(Clone, Copy)]
struct Look {
    tile: f32,
    turn: f32,
    offset: [f32; 2],
    opacity: f32,
    channels: [bool; 4],
    break_up: bool,
    maps: [bool; 2],
}

const PLAIN: Look = Look { tile: 0.25, turn: 0.0, offset: [0.0; 2], opacity: 1.0, channels: [true; 4], break_up: false, maps: [true, true] };

fn placement(texture: &GpuTexture, quad: &Quad, look: Look) -> Placement {
    let mut texture = texture.clone();
    texture.maps = look.maps;
    let paint = Paint {
        mode: Mode::Fill,
        colour: [1.0, 1.0, 1.0],
        material: [0.45, 0.15, 0.7],
        channels: look.channels,
        glow: None,
        alpha: None,
        coat: None,
        sheen: None,
        subsurface: None,
        aniso: None,
        transmission: None,
        hardness: 1.0,
        fill_opacity: look.opacity,
        texture: Some(TexturePaint { projection: Projection::Uv, tile: look.tile, rotation: look.turn.to_radians(), offset: look.offset, break_up: look.break_up }),
        stamped: false,
        grain: None,
        decal: false,
        square: false,
        source: None,
        smear: false,
        blur: None,
        gradient: None,
        mirror: None,
    };
    Placement { source: Source::Pattern(Pattern::Bricks), texture, paint, view: quad.view, base_tile: look.tile, scale: 1.0, turn: look.turn, offset: look.offset, origin: [0.0; 2] }
}

/// The fill as the brush lays it into a new layer (what a fill has always been).
fn brushed(device: &wgpu::Device, queue: &wgpu::Queue, quad: &Quad, placed: &Placement) -> PaintPixels {
    brushed_at(device, queue, quad, placed, N)
}

fn brushed_at(device: &wgpu::Device, queue: &wgpu::Queue, quad: &Quad, placed: &Placement, size: u32) -> PaintPixels {
    let pixels = PaintPixels::new(device, size);
    let mut brush = BrushEngine::new(device, queue);
    brush.set_texture(&placed.texture);
    let paint = Paint { texture: placed.laid(), ..placed.paint };
    brush.begin(device, queue, Target::Layer(&pixels));
    brush.paint(device, queue, &quad.draw(), &placed.view, &paint, &[]);
    brush.end(device, queue);
    pixels
}

fn base(colour: Color32) -> Layer {
    Layer::fill("base", Fill { colour, rough: 0.8, metal: 0.0, height: 0.5, channels: Channels::ALL })
}

/// A set at N texels with its islands (the whole square) worked out, a base fill and `top`.
fn set_with(device: &wgpu::Device, queue: &wgpu::Queue, comp: &Compositor, quad: &Quad, top: Layer) -> TextureSet {
    let mut set = comp.new_set(device, queue, &crate::mesh::Material::named("t"), N);
    comp.set_islands(device, queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..6]);
    set.layers = vec![base(Color32::from_rgb(90, 120, 60)), top];
    set
}

struct Maps {
    colour: Vec<u8>,
    mat: Vec<u8>,
    normal: Vec<u8>,
}

fn maps(device: &wgpu::Device, queue: &wgpu::Queue, set: &TextureSet) -> Maps {
    let [c, m, n] = set.output_textures();
    Maps { colour: read_level(device, queue, c, 0, 4).1, mat: read_level(device, queue, m, 0, 8).1, normal: read_level(device, queue, n, 0, 4).1 }
}

/// How the same map made two ways differs: texels that differ, and by how many 8-bit levels at most.
/// The texture is looked up at a texel's place found by the hardware's own interpolation in one
/// and worked out in the other, which can part by a billionth of a texel: enough, now and then, to
/// tip a filtered value over to the next level, and never more than that.
struct Gap {
    texels: usize,
    of: usize,
    levels: f32,
}

impl Gap {
    fn of_bytes(a: &[u8], b: &[u8], bpp: usize) -> Gap {
        assert_eq!(a.len(), b.len());
        let value = |v: &[u8], at: usize| {
            if bpp == 8 { half::f16::from_le_bytes([v[at], v[at + 1]]).to_f32() * 255.0 } else { v[at] as f32 }
        };
        let step = bpp / 4;
        let mut gap = Gap { texels: 0, of: a.len() / bpp, levels: 0.0 };
        for (x, y) in a.chunks_exact(bpp).zip(b.chunks_exact(bpp)) {
            let most = (0..4).map(|c| (value(x, c * step) - value(y, c * step)).abs()).fold(0.0f32, f32::max);
            if x != y {
                gap.texels += 1;
            }
            gap.levels = gap.levels.max(most);
        }
        gap
    }

    fn within(&self, what: &str, levels: f32, share: f32) {
        eprintln!("{what}: {} of {} texels differ ({:.2}%), by {:.2} levels at most", self.texels, self.of, 100.0 * self.texels as f32 / self.of as f32, self.levels);
        assert!(self.levels <= levels && (self.texels as f32) <= share * self.of as f32, "{what}: {} of {} texels differ, by {:.2} levels at most", self.texels, self.of, self.levels);
    }
}

fn assert_same(what: &str, a: &Maps, b: &Maps) {
    Gap::of_bytes(&a.colour, &b.colour, 4).within(&format!("{what}, colour"), 1.0, 0.07);
    Gap::of_bytes(&a.mat, &b.mat, 8).within(&format!("{what}, material"), 1.0, 0.1);
    // The normal comes from the slope of the height between neighbouring texels, so a level of height is several of normal.
    Gap::of_bytes(&a.normal, &b.normal, 4).within(&format!("{what}, normal"), 4.0, 0.1);
}

fn looks() -> Vec<(&'static str, Look)> {
    vec![
        ("plain", PLAIN),
        ("turned and shifted", Look { turn: 37.0, offset: [0.13, -0.21], ..PLAIN }),
        ("fine tiling", Look { tile: 0.05, ..PLAIN }),
        ("one big repeat", Look { tile: 1.7, ..PLAIN }),
        ("half opacity", Look { opacity: 0.5, ..PLAIN }),
        ("a third opacity, colour only", Look { opacity: 0.33, channels: [true, false, false, false], ..PLAIN }),
        ("roughness and height only", Look { channels: [false, true, false, true], ..PLAIN }),
        ("broken up repeats", Look { break_up: true, turn: 11.0, ..PLAIN }),
        ("the sliders' own roughness and metal", Look { maps: [false, false], opacity: 0.8, ..PLAIN }),
    ]
}

#[test]
fn a_lazy_fill_composites_exactly_as_the_same_fill_made_as_pixels() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    for (what, look) in looks() {
        for (blend, opacity) in [(BlendMode::Normal, 1.0), (BlendMode::Multiply, 0.6), (BlendMode::Overlay, 0.85)] {
            let placed = placement(&texture, &quad, look);
            let mut made = Layer::paint_from("pixels", brushed(&device, &queue, &quad, &placed));
            made.placed = Some(placed.clone());
            let mut lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N), placed);
            for l in [&mut made, &mut lazy] {
                (l.blend, l.opacity) = (blend, opacity);
            }
            let mut a = set_with(&device, &queue, &comp, &quad, made);
            let mut b = set_with(&device, &queue, &comp, &quad, lazy);
            comp.update(&device, &queue, &mut a);
            comp.update(&device, &queue, &mut b);
            assert!(b.layers[1].raster().is_none(), "{what}: compositing a fill that was never painted on makes no pixels for it");
            assert_same(&format!("{what}, {blend:?} at {opacity}"), &maps(&device, &queue, &a), &maps(&device, &queue, &b));
        }
    }
}

#[test]
fn a_lazy_fills_pixels_are_the_brushes_when_something_needs_them() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    for (what, look) in looks() {
        let placed = placement(&texture, &quad, look);
        let want = brushed(&device, &queue, &quad, &placed);
        let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N), placed);
        assert!(lazy.raster().is_none() && lazy.is_paint());
        let got = lazy.pixels().expect("made when asked for");
        assert!(lazy.raster().is_some(), "and kept");
        for (name, (g, w)) in ["colour", "material", "coverage"].into_iter().zip(got.textures().into_iter().zip(want.textures())) {
            let (a, b) = (read_level(&device, &queue, g.0, 0, g.1).1, read_level(&device, &queue, w.0, 0, w.1).1);
            Gap::of_bytes(&a, &b, g.1 as usize).within(&format!("{what}, made {name}"), 1.0, 0.1);
        }
    }
}

#[test]
fn export_reads_the_same_maps_from_a_lazy_fill() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let placed = placement(&texture, &quad, Look { turn: 20.0, opacity: 0.9, ..PLAIN });
    let mut made = Layer::paint_from("pixels", brushed(&device, &queue, &quad, &placed));
    made.placed = Some(placed.clone());
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N), placed);
    let mut a = set_with(&device, &queue, &comp, &quad, made);
    let mut b = set_with(&device, &queue, &comp, &quad, lazy);
    comp.update(&device, &queue, &mut a);
    comp.update(&device, &queue, &mut b);
    let (ma, mb) = (crate::export::read_maps(&device, &queue, &a.maps(), N, true), crate::export::read_maps(&device, &queue, &b.maps(), N, true));
    let plain = |a: &[u8], b: &[u8]| {
        assert_eq!(a.len(), b.len());
        Gap { texels: a.iter().zip(b).filter(|(x, y)| x != y).count(), of: a.len(), levels: a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs()).fold(0.0, f32::max) }
    };
    plain(&ma.albedo, &mb.albedo).within("exported albedo", 1.0, 0.04);
    plain(&ma.orm, &mb.orm).within("exported occlusion, roughness, metalness", 1.0, 0.01);
    plain(&ma.normal, &mb.normal).within("exported normal", 4.0, 0.1);
    plain(ma.height.as_deref().expect("height"), mb.height.as_deref().expect("height")).within("exported height", 1.0, 0.01);
    let wide = |a: &Option<Vec<u16>>, b: &Option<Vec<u16>>| {
        let (a, b) = (a.as_ref().expect("deep"), b.as_ref().expect("deep"));
        Gap { texels: a.iter().zip(b).filter(|(x, y)| x != y).count(), of: a.len(), levels: a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs() / 257.0).fold(0.0, f32::max) }
    };
    wide(&ma.height16, &mb.height16).within("exported 16-bit height", 1.0, 0.1);
    wide(&ma.normal16, &mb.normal16).within("exported 16-bit normal", 4.0, 0.1);
    assert!(b.layers[1].raster().is_none(), "exporting the composite needs no pixels of the fill");
}

#[test]
fn after_the_first_stroke_a_lazy_fill_is_what_the_pixel_fill_is() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let placed = placement(&texture, &quad, Look { turn: 15.0, opacity: 0.8, ..PLAIN });
    let mut made = Layer::paint_from("pixels", brushed(&device, &queue, &quad, &placed));
    made.placed = Some(placed.clone());
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N), placed);
    let mut a = set_with(&device, &queue, &comp, &quad, made);
    let mut b = set_with(&device, &queue, &comp, &quad, lazy);
    comp.update(&device, &queue, &mut a);
    comp.update(&device, &queue, &mut b);
    assert!(b.layers[1].raster().is_none());

    // The same stroke on each, which is what makes the lazy fill pixels.
    let stroke = Paint { mode: Mode::Paint, colour: [0.9, 0.1, 0.1], texture: None, fill_opacity: 1.0, ..a.layers[1].placed.as_ref().unwrap().paint };
    let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 50.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
    let mut brush = BrushEngine::new(&device, &queue);
    for set in [&mut a, &mut b] {
        let layer = &mut set.layers[1];
        layer.unplace(&device, &queue);
        let pixels = layer.pixels().expect("paint").clone();
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &quad.draw(), &quad.view, &stroke, &[dab]);
        brush.end(&device, &queue).expect("painted");
        set.touch();
    }
    comp.update(&device, &queue, &mut a);
    comp.update(&device, &queue, &mut b);
    assert_same("after the first stroke", &maps(&device, &queue, &a), &maps(&device, &queue, &b));
    let mid = N / 2;
    let at = |set: &TextureSet| crate::texset::read_texel(&device, &queue, set.output_textures()[0], mid, mid, 4);
    assert!(at(&a)[0] > 200 && at(&a)[1] < 80, "the stroke is there: {:?}", at(&a));
}

#[test]
fn laying_it_again_is_a_new_fill_and_making_pixels_is_not() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let layer = Layer::fill_lazy("lazy", comp.lazy_fill(N), placement(&texture, &quad, PLAIN));
    let seen_by_history = layer.clone();
    assert!(layer.same(&seen_by_history));
    layer.pixels();
    assert!(layer.same(&seen_by_history), "making the pixels is not a change: the history's copy has them too");
    assert!(seen_by_history.raster().is_some(), "and a stroke that is undone puts back what the copies hold");

    let mut again = Layer::fill_lazy("lazy", comp.lazy_fill(N), placement(&texture, &quad, PLAIN));
    let before = again.clone();
    again.placed.as_mut().unwrap().scale = 2.0;
    again.laid_again();
    assert!(!again.same(&before), "laid again with other settings is a change the history finds");
    again.pixels();
    assert!(before.raster().is_none(), "and its pixels are not the old fill's");

    let copy = again.duplicate(&device, &queue);
    assert!(copy.raster().is_some() && !std::rc::Rc::ptr_eq(copy.raster().unwrap(), again.raster().unwrap()), "a copy of made pixels has pixels of its own");
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N), placement(&texture, &quad, PLAIN));
    let copy = lazy.duplicate(&device, &queue);
    assert!(copy.raster().is_none() && !copy.same(&lazy), "a copy of a lazy fill is a lazy fill of its own");
}

#[test]
fn only_the_fills_it_can_lay_are_left_as_settings() {
    let (device, queue) = gpu();
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    assert!(placement(&texture, &quad, PLAIN).lays_from_settings());
    let mut surface = placement(&texture, &quad, PLAIN);
    surface.paint.texture = surface.paint.texture.map(|t| TexturePaint { projection: Projection::Surface, ..t });
    assert!(!surface.lays_from_settings(), "a texture wrapped on from three sides needs the model's own points");
    let mut glow = placement(&texture, &quad, PLAIN);
    glow.paint.glow = Some(0.5);
    assert!(!glow.lays_from_settings(), "glow has channels of its own");
    let mut holes = placement(&texture, &quad, PLAIN);
    holes.texture.opaque = false;
    assert!(!holes.lays_from_settings(), "a texture with see-through parts lays a different amount at each texel");
}

/// How this GPU's render targets round a float to 8 bits and to a half float.
#[test]
#[ignore]
fn how_render_targets_round() {
    let (device, queue) = gpu();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(
            "struct O { @builtin(position) p: vec4<f32>, @location(0) x: f32 };
             @vertex fn vs(@builtin(vertex_index) i: u32) -> O { let q = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)); var o: O; o.p = vec4<f32>(q * 2.0 - 1.0, 0.0, 1.0); o.x = 0.0; return o; }
             @group(0) @binding(0) var<uniform> v: vec4<f32>;
             @fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> { return vec4<f32>(v.x, v.y, v.z, v.w) * (1.0 + 0.0 * p.x); }"
                .into(),
        ),
    });
    for format in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba16Float] {
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let bpp = if format == wgpu::TextureFormat::Rgba8Unorm { 4 } else { 8 };
        for frac in [0.1f32, 0.5, 0.9] {
            let v = if bpp == 4 { (89.0 + frac) / 255.0 } else { 0.2352294 + frac * 1.2207e-4 };
            let target = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
            let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[v, v, v, v]), usage: wgpu::BufferUsages::UNIFORM });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }] });
            let view = target.create_view(&Default::default());
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], ..Default::default() });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.draw(0..3, 0..1);
            }
            queue.submit([enc.finish()]);
            let px = crate::texset::read_texel(&device, &queue, &target, 0, 0, bpp);
            if bpp == 4 {
                eprintln!("8 bits: 89 + {frac} -> {}", px[0]);
            } else {
                eprintln!("half: {v} (0x3387 + {frac}) -> {:#06x}", u16::from_le_bytes([px[0], px[1]]));
            }
        }
    }
}

#[test]
fn a_lazy_fill_is_saved_as_its_settings_and_opens_as_one() {
    use std::sync::atomic::AtomicU32;
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let placed = placement(&texture, &quad, Look { turn: 12.0, opacity: 0.9, ..PLAIN });
    let mut lazy = Layer::fill_lazy("Bricks", comp.lazy_fill(N), placed.clone());
    lazy.opacity = 0.7;
    lazy.blend = BlendMode::Overlay;
    // A paint layer with pixels beside it, saved as always.
    let mut painted = Layer::paint_from("Painted", brushed(&device, &queue, &quad, &placement(&texture, &quad, Look { tile: 0.5, ..PLAIN })));
    painted.opacity = 0.5;
    let mut set = set_with(&device, &queue, &comp, &quad, lazy);
    set.layers.push(painted);
    comp.update(&device, &queue, &mut set);
    let before = maps(&device, &queue, &set);

    let mesh = crate::mesh::cube();
    let dir = std::env::temp_dir().join(format!("umber-lazy-test-{}", std::process::id()));
    let path = dir.join("lazy.umber");
    let snapshot = crate::project::Snapshot::take(&device, &queue, &mesh, std::slice::from_ref(&set), Default::default(), None);
    assert_eq!(crate::texset::copy_deferred(&device, &queue, u64::MAX), 0);
    snapshot.write(&path, &AtomicU32::new(0)).unwrap();
    assert!(set.layers[1].raster().is_none(), "saving a fill nothing has painted on makes no pixels for it");
    let names: Vec<String> = {
        let zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        zip.file_names().filter_map(Result::ok).map(|n| n.into_owned()).collect()
    };
    assert!(!names.iter().any(|n| n.starts_with("sets/0/1/")), "the fill has no maps in the file: {names:?}");
    assert!(names.iter().any(|n| n == "sets/0/2/colour.png"), "the painted layer does: {names:?}");

    let (_, _, mut sets, placed_back) = crate::project::read(&path, &AtomicU32::new(0)).unwrap().into_sets(&device, &queue, &comp);
    std::fs::remove_dir_all(&dir).unwrap();
    let mut set2 = sets.remove(0);
    assert!(set2.layers[1].awaits_pixels() && set2.layers[1].raster().is_none(), "it opens as a fill laid from its settings");
    assert_eq!((set2.layers[1].name.as_str(), set2.layers[1].opacity, set2.layers[1].blend), ("Bricks", 0.7, BlendMode::Overlay));
    // The app draws its texture again and hands the settings back.
    let (si, li, info) = placed_back.into_iter().find(|(_, li, _)| *li == 1).expect("its settings came back");
    assert_eq!(si, 0);
    set2.layers[li].placed = Some(info.placement(texture.clone()));
    set2.touch();
    // Not the same set object as `set`, so its islands are worked out again.
    comp.set_islands(&device, &queue, &mut set2, &quad.vertices, &quad.ids, &quad.indices, &[0..6]);
    comp.update(&device, &queue, &mut set2);
    assert!(set2.layers[1].raster().is_none(), "and shows without pixels");
    assert_same("after saving and opening", &before, &maps(&device, &queue, &set2));
}

#[test]
fn lazy_fills_are_live_materials_with_the_coverage_their_pixels_would_have() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let (a, b) = (material(&device, &queue), {
        let mut t = material(&device, &queue);
        t.maps = [false, false];
        t
    });
    let build = |comp: &Compositor, lazy: bool| {
        let mut layers = vec![base(Color32::from_rgb(90, 120, 60))];
        for (k, (texture, opacity)) in [(&a, 1.0), (&b, 0.6), (&a, 0.35)].into_iter().enumerate() {
            let placed = placement(texture, &quad, Look { tile: 0.1 + 0.2 * k as f32, opacity, ..PLAIN });
            let mut layer = if lazy { Layer::fill_lazy("lazy", comp.lazy_fill(N), placed.clone()) } else { Layer::paint_from("pixels", brushed(&device, &queue, &quad, &placed)) };
            layer.placed = Some(placed);
            layers.push(layer);
        }
        let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
        comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..6]);
        set.layers = layers;
        set
    };
    let (mut pixels, mut lazy) = (build(&comp, false), build(&comp, true));
    comp.update(&device, &queue, &mut pixels);
    comp.update(&device, &queue, &mut lazy);
    let live = |set: &TextureSet| read_level(&device, &queue, &set.live.as_ref().expect("live materials").texture, 0, 4).1;
    Gap::of_bytes(&live(&lazy), &live(&pixels), 4).within("which materials show, and how much", 0.0, 0.0);
    assert!(lazy.layers[1..].iter().all(|l| l.raster().is_none()), "the live pass makes no pixels either");
}

/// Video memory and compositing time with 1, 5 and 10 material fills, as pixels and as settings
/// (run with --ignored --nocapture): the numbers pixel-free fills are measured by.
#[test]
#[ignore]
fn lazy_fill_video_memory_and_frame_time() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let used = |device: &wgpu::Device| device.generate_allocator_report().map_or(0, |r| r.total_allocated_bytes) as f64 / (1 << 20) as f64;
    for size in [2048u32, 4096] {
        for count in [1usize, 5, 10] {
            let mut row = Vec::new();
            for lazy in [false, true] {
                let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), size);
                comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..6]);
                set.layers = vec![base(Color32::from_rgb(90, 120, 60))];
                comp.update(&device, &queue, &mut set);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                let before = used(&device);
                for k in 0..count {
                    let placed = placement(&texture, &quad, Look { tile: 0.1 + 0.03 * k as f32, opacity: 0.8, ..PLAIN });
                    let layer = Layer::fill_lazy("fill", comp.lazy_fill(size), placed);
                    if !lazy {
                        layer.pixels();
                    }
                    set.layers.push(layer);
                }
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                let held: u64 = set.layers.iter().filter_map(|l| l.raster()).map(|p| p.bytes()).sum();
                let mut times = Vec::new();
                for round in 0..6 {
                    set.touch();
                    let started = std::time::Instant::now();
                    comp.update(&device, &queue, &mut set);
                    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                    if round > 0 {
                        times.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                let idle = std::time::Instant::now();
                let worked = comp.update(&device, &queue, &mut set);
                let idle = idle.elapsed().as_secs_f64() * 1000.0;
                times.sort_by(|a, b| a.total_cmp(b));
                let after = used(&device);
                row.push((lazy, held as f64 / (1 << 20) as f64, after - before, times[times.len() / 2], worked, idle));
            }
            for (lazy, held, grown, ms, worked, idle) in row {
                eprintln!(
                    "{size} x {count:>2} fills, {}: layers hold {held:>7.0} MiB, video memory grew {grown:>7.0} MiB, a whole composite takes {ms:>6.2} ms; a frame with nothing changed: worked {worked}, {idle:.2} ms",
                    if lazy { "settings" } else { "pixels  " }
                );
            }
        }
    }
}

/// The same fill as pixels and as settings, written as pictures to look at (run with --ignored; the
/// folder is $UMBER_LOOK_DIR): the colour map each way, and where they differ, 64 times as strong.
#[test]
#[ignore]
fn write_pictures_of_a_fill_both_ways() {
    let dir = std::path::PathBuf::from(std::env::var("UMBER_LOOK_DIR").expect("a folder to write to"));
    let size = 1024u32;
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let mut maps_of = Vec::new();
    for (name, look, blend, opacity) in [("straight", PLAIN, BlendMode::Normal, 1.0), ("turned", Look { turn: 37.0, offset: [0.13, -0.21], tile: 0.125, opacity: 0.8, ..PLAIN }, BlendMode::Multiply, 0.9)] {
        for lazy in [false, true] {
            let placed = placement(&texture, &quad, look);
            let mut layer = if lazy { Layer::fill_lazy("fill", comp.lazy_fill(size), placed.clone()) } else { Layer::paint_from("fill", brushed_at(&device, &queue, &quad, &placed, size)) };
            layer.placed = Some(placed);
            (layer.blend, layer.opacity) = (blend, opacity);
            let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), size);
            comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..6]);
            set.layers = vec![base(Color32::from_rgb(90, 120, 60)), layer];
            comp.update(&device, &queue, &mut set);
            let colour = read_level(&device, &queue, set.output_textures()[0], 0, 4).1;
            image::save_buffer(dir.join(format!("{name}-{}.png", if lazy { "settings" } else { "pixels" })), &colour, size, size, image::ColorType::Rgba8).expect("written");
            maps_of.push(colour);
        }
        let n = maps_of.len();
        let loud: Vec<u8> = maps_of[n - 2].chunks_exact(4).zip(maps_of[n - 1].chunks_exact(4)).flat_map(|(a, b)| {
            let d = (0..3).map(|c| (a[c] as i32 - b[c] as i32).unsigned_abs()).max().unwrap_or(0) as u8;
            let v = d.saturating_mul(64);
            [v, v, v, 255]
        }).collect();
        image::save_buffer(dir.join(format!("{name}-difference.png")), &loud, size, size, image::ColorType::Rgba8).expect("written");
    }
}

#[test]
fn merge_down_onto_a_lazy_fill_makes_its_pixels_first_and_looks_the_same() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let mut lower = Layer::fill_lazy("lazy", comp.lazy_fill(N), placement(&texture, &quad, Look { turn: 20.0, opacity: 0.8, ..PLAIN }));
    lower.opacity = 0.9;
    // A half solid green over the top half.
    let upper = Layer::paint(&device, "upper", N);
    let colour: Vec<u8> = (0..N * N).flat_map(|i| if i / N < N / 2 { [30, 200, 60, 128] } else { [0; 4] }).collect();
    let cov: Vec<u8> = colour.chunks_exact(4).flat_map(|p| [p[3]; 4]).collect();
    upper.pixels().unwrap().write_map(&queue, 0, &colour);
    upper.pixels().unwrap().write_map(&queue, 2, &cov);
    let mut apart = set_with(&device, &queue, &comp, &quad, lower.clone());
    apart.layers.push(upper.clone());
    comp.update(&device, &queue, &mut apart);
    assert!(lower.raster().is_none());
    let merged = crate::layer_merge::merge_down(&device, &queue, N, &lower, &upper);
    assert!(lower.raster().is_some(), "merging reads the fill's pixels, so they are made first");
    assert!(merged.raster().is_some() && !merged.awaits_pixels());
    let mut together = set_with(&device, &queue, &comp, &quad, merged);
    comp.update(&device, &queue, &mut together);
    let (a, b) = (maps(&device, &queue, &apart), maps(&device, &queue, &together));
    Gap::of_bytes(&a.colour, &b.colour, 4).within("merged down onto a lazy fill, colour", 3.0, 0.6);
    Gap::of_bytes(&a.mat, &b.mat, 8).within("merged down onto a lazy fill, material", 1.0, 1.0);
}

#[test]
fn alpha_lock_paints_on_a_lazy_fill_once_it_has_pixels() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let mut layer = Layer::fill_lazy("lazy", comp.lazy_fill(N), placement(&texture, &quad, Look { opacity: 0.5, ..PLAIN }));
    layer.alpha_lock = true;
    assert!(layer.raster().is_none());
    // What a stroke does on starting: forget the placement, which needs the pixels, and paint.
    layer.unplace(&device, &queue);
    assert!(layer.raster().is_some(), "the stroke has pixels to paint");
    let pixels = layer.pixels().expect("paint").clone();
    let mid = N / 2;
    let before = crate::texset::read_texel(&device, &queue, &pixels.color, mid, mid, 4);
    assert_eq!(before[3], 127, "half solid, as the fill laid it");
    let red = Paint { mode: Mode::Paint, colour: [1.0, 0.0, 0.0], channels: [true, false, false, false], hardness: 1.0, texture: None, fill_opacity: 1.0, ..placement(&texture, &quad, PLAIN).paint };
    let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 40.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
    let mut brush = BrushEngine::new(&device, &queue);
    brush.begin(&device, &queue, Target::Layer(&pixels));
    brush.set_locked(true);
    brush.paint(&device, &queue, &quad.draw(), &quad.view, &red, &[dab]);
    brush.end(&device, &queue).expect("painted");
    let inside = crate::texset::read_texel(&device, &queue, &pixels.color, mid, mid, 4);
    assert_eq!((inside[0], inside[1], inside[2]), (255, 0, 0), "recoloured: {inside:?}");
    assert_eq!(inside[3], before[3], "and how solid it was is left alone");
    let far = crate::texset::read_texel(&device, &queue, &pixels.color, 10, 10, 4);
    assert!(far[0] < 250, "outside the stroke it is the fill still: {far:?}");
}

/// A tile of a UDIM material that follows another is laid as if its UVs were that far on: its
/// pattern carries on across the border instead of starting again.
#[test]
fn a_tiles_fill_carries_on_from_the_tile_before() {
    let (device, queue) = gpu();
    let texture = material(&device, &queue);
    // 2.5 repeats a tile, so starting again would show.
    let look = Look { tile: 0.4, ..PLAIN };
    let here = Quad::new(&device);
    // Read 2.5 repeats along, which is where one tile on is: 1 / 0.4 repeats a tile.
    let want = brushed(&device, &queue, &here, &placement(&texture, &here, Look { offset: [-2.5, 0.0], ..look }));
    let mut placed = placement(&texture, &here, look);
    placed.origin = [1.0, 0.0];
    let got = brushed(&device, &queue, &here, &placed);
    let again = brushed(&device, &queue, &here, &placement(&texture, &here, look));
    let colour = |p: &PaintPixels| read_level(&device, &queue, &p.color, 0, 4).1;
    Gap::of_bytes(&colour(&got), &colour(&want), 4).within("the next tile", 1.0, 0.02);
    let restarts = Gap::of_bytes(&colour(&again), &colour(&want), 4);
    assert!(restarts.texels > N as usize * N as usize / 4, "a pattern that started again would look different ({} texels differ)", restarts.texels);
    // Laid from settings, as the compositor lays it, it is the same.
    let comp = Compositor::new(&device, &queue);
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N), placed);
    let made = lazy.pixels().expect("laid");
    Gap::of_bytes(&colour(made), &colour(&want), 4).within("the next tile, laid from settings", 1.0, 0.07);
}

/// A fill that is only settings in one tile is only settings in the others (no video memory for any),
/// each laid as its own tile's piece of the same pattern; alpha lock and the rest follow too.
#[test]
fn a_fill_in_one_tile_is_a_fill_in_all_and_still_no_pixels() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let make = |name: &str| {
        let mut s = comp.new_set(&device, &queue, &crate::mesh::Material::named(name), N);
        s.committed = s.layers.clone();
        s
    };
    let mut sets = vec![make("Body 1001"), make("Body 1002")];
    sets.iter_mut().for_each(|s| s.joined = true);
    crate::tiles::relink(&mut sets, &[0, 1]);
    let placed = placement(&texture, &quad, Look { tile: 0.4, ..PLAIN });
    let mut fill = Layer::fill_lazy("Bricks", comp.lazy_fill(N), placed);
    fill.alpha_lock = true;
    fill.opacity = 0.5;
    sets[0].layers.push(fill);
    sets[0].selected = 1;
    crate::tiles::mirror(&mut sets, 0, &device, &queue);
    let twin = &sets[1].layers[1];
    assert!(twin.awaits_pixels() && twin.raster().is_none(), "the fill is still settings, in the second tile too");
    assert!(twin.alpha_lock && twin.opacity == 0.5);
    let (a, b) = (sets[0].layers[1].placed.as_ref().unwrap(), twin.placed.as_ref().unwrap());
    assert_eq!((a.origin, b.origin), ([0.0, 0.0], [1.0, 0.0]), "each laid where its own tile is");
    assert_eq!(a.scale, b.scale);
    // Laid, the second tile is the first's pattern read a tile further on.
    let on = twin.pixels().expect("laid");
    let mut want = placement(&texture, &quad, Look { tile: 0.4, offset: [-2.5, 0.0], ..PLAIN });
    want.origin = [0.0; 2];
    let want = brushed(&device, &queue, &quad, &want);
    let colour = |p: &PaintPixels| read_level(&device, &queue, &p.color, 0, 4).1;
    Gap::of_bytes(&colour(on), &colour(&want), 4).within("the second tile's fill", 1.0, 0.07);
    // Painted on in the first tile, the fill stops being settings there, and in the second it is laid
    // from the settings it had, so what was under the stroke is still there.
    sets[0].layers[1].unplace(&device, &queue);
    assert!(sets[0].layers[1].raster().is_some());
    crate::tiles::mirror(&mut sets, 0, &device, &queue);
    let twin = &sets[1].layers[1];
    assert!(twin.placed.is_none(), "{}", twin.placed.is_some());
    let on = twin.raster().expect("made when the first tile's was");
    Gap::of_bytes(&colour(on), &colour(&want), 4).within("the second tile's fill, once painted on", 1.0, 0.07);
}
