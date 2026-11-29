//! A fill kept as settings and laid by the compositor must look, composite and export exactly
//! as the same fill made as pixels by the brush (see `shaders/lay.wgsl`).

use crate::brush::{BrushEngine, Dab, Mode, MeshDraw, Paint, Target, TexturePaint, View};
use crate::brush_texture::{Grain, GpuTexture, Pattern, Pixels, Projection, Source};
use crate::mesh::{Image, Vertex};
use crate::texset::tests::gpu;
use crate::texset::{read_level, BlendMode, TILE, Channels, Compositor, Fill, Layer, PaintPixels, Placement, TextureSet};
use eframe::egui::Color32;
use eframe::egui_wgpu::wgpu;
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use glam::{Mat4, Vec3};

const N: u32 = 512;

/// A texture with detail at every size, so how finely it is looked up shows: bricks of varying
/// colour, a gradient and fine noise, with height, roughness and metalness of their own.
fn material(device: &wgpu::Device, queue: &wgpu::Queue) -> GpuTexture {
    material_with(device, queue, false, false)
}

/// The same, with maps of its own for glow, sheen and subsurface, and (`see_through`) a surface
/// that lets light through in patches, as a graph's transmission output does.
fn material_with(device: &wgpu::Device, queue: &wgpu::Queue, effects: bool, see_through: bool) -> GpuTexture {
    let w = 256u32;
    let hash = |x: u32, y: u32| ((x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)).wrapping_mul(2246822519) >> 24) as u8;
    let mut colour = Vec::new();
    let mut surface = Vec::new();
    let mut fx = Vec::new();
    for y in 0..w {
        for x in 0..w {
            let brick = hash(x / 32, y / 16 + (x / 32) % 2 * 3);
            let mortar = x % 32 < 2 || y % 16 < 2;
            let noise = hash(x, y) / 8;
            let c = if mortar { [60, 58, 55] } else { [brick / 2 + 100 + noise / 2, (x * 255 / w) as u8 / 2 + 40, (y * 255 / w) as u8 / 3 + noise] };
            colour.extend([c[0], c[1], c[2], 255]);
            let h = if mortar { 40 } else { 150 + noise };
            surface.extend([h, 60 + brick / 3, if (x / 64 + y / 64) % 2 == 0 { 30 } else { 200 }, if see_through { 255 - (x / 8 % 8 * 30) as u8 } else { 255 }]);
            fx.extend([(x * 255 / w) as u8, (y * 255 / w) as u8, hash(y, x) / 2, 255]);
        }
    }
    let px = Pixels {
        colour: Image { width: w, height: w, rgba: colour },
        height: Image { width: w, height: w, rgba: surface },
        effects: effects.then_some(Image { width: w, height: w, rgba: fx }),
        rough_map: true,
        metal_map: true,
        found: if effects { vec!["glow", "sheen", "subsurface"] } else { Vec::new() },
    };
    GpuTexture::upload(device, queue, &px)
}

/// A smooth texture, red across and green down: a fill with it shows where each texel looked, so
/// its place can be compared without the filtering of a detailed one.
fn ramp(device: &wgpu::Device, queue: &wgpu::Queue) -> GpuTexture {
    let w = 256u32;
    let mut colour = Vec::new();
    let mut surface = Vec::new();
    for y in 0..w {
        for x in 0..w {
            colour.extend([x as u8, y as u8, 128, 255]);
            surface.extend([128, 128, 128, 255]);
        }
    }
    let px = Pixels { colour: Image { width: w, height: w, rgba: colour }, height: Image { width: w, height: w, rgba: surface }, effects: None, rough_map: true, metal_map: true, found: Vec::new() };
    GpuTexture::upload(device, queue, &px)
}

/// A model to lay on, with its buffers: the whole UV square as two triangles to start with, or
/// any mesh.
struct Quad {
    vertices: wgpu::Buffer,
    ids: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    long_z: bool,
    view: View,
}

impl Quad {
    fn new(device: &wgpu::Device) -> Self {
        let v = |x: f32, y: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)];
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        Self::from_parts(device, &verts, &idx, &[1u32; 4])
    }

    /// A mesh, seen from the front and a little above.
    fn of(device: &wgpu::Device, mesh: &crate::mesh::Mesh) -> Self {
        Self::from_parts(device, &mesh.vertices, &mesh.indices, &mesh.uv_island_of_vertices())
    }

    fn from_parts(device: &wgpu::Device, verts: &[Vertex], idx: &[u32], islands: &[u32]) -> Self {
        let init = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view_proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        Quad {
            vertices: init(bytemuck::cast_slice(verts), wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE),
            ids: init(bytemuck::cast_slice(islands), wgpu::BufferUsages::VERTEX),
            indices: init(bytemuck::cast_slice(idx), wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE),
            count: idx.len() as u32,
            long_z: false,
            view: View { view_proj, eye, size: [256, 256], along: None, flat: false },
        }
    }

    fn draw(&self) -> MeshDraw<'_> {
        MeshDraw { vertices: &self.vertices, indices: &self.indices, ranges: vec![0..self.count], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: self.long_z }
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
    projection: Projection,
    tile: f32,
    turn: f32,
    offset: [f32; 2],
    opacity: f32,
    channels: [bool; 4],
    break_up: bool,
    maps: [bool; 2],
    /// Glow, alpha, coat, sheen, subsurface, anisotropy and transmission, as the brush paints them.
    fx: [Option<f32>; 7],
    /// Which way the texture's streaks run, which a surface fill keeps across the model's edges (none: as the texture's own).
    grain: Option<Grain>,
}

const PLAIN: Look = Look { projection: Projection::Uv, tile: 0.25, turn: 0.0, offset: [0.0; 2], opacity: 1.0, channels: [true; 4], break_up: false, maps: [true, true], fx: [None; 7], grain: None };

fn placement(texture: &GpuTexture, quad: &Quad, look: Look) -> Placement {
    let mut texture = texture.clone();
    texture.maps = look.maps;
    texture.grain = look.grain.unwrap_or(texture.grain);
    let paint = Paint {
        mode: Mode::Fill,
        colour: [1.0, 1.0, 1.0],
        material: [0.45, 0.15, 0.7],
        channels: look.channels,
        glow: look.fx[0],
        alpha: look.fx[1],
        coat: look.fx[2],
        sheen: look.fx[3],
        subsurface: look.fx[4],
        aniso: look.fx[5],
        transmission: look.fx[6],
        hardness: 1.0,
        fill_opacity: look.opacity,
        texture: Some(TexturePaint { projection: look.projection, tile: look.tile, rotation: look.turn.to_radians(), offset: look.offset, break_up: look.break_up }),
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
    comp.set_islands(device, queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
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
    /// Texels that part by more than a level.
    over: usize,
}

impl Gap {
    fn of_bytes(a: &[u8], b: &[u8], bpp: usize) -> Gap {
        assert_eq!(a.len(), b.len());
        let value = |v: &[u8], at: usize| {
            if bpp == 8 { half::f16::from_le_bytes([v[at], v[at + 1]]).to_f32() * 255.0 } else { v[at] as f32 }
        };
        let step = bpp / 4;
        let mut gap = Gap { texels: 0, of: a.len() / bpp, levels: 0.0, over: 0 };
        for (x, y) in a.chunks_exact(bpp).zip(b.chunks_exact(bpp)) {
            let most = (0..4).map(|c| (value(x, c * step) - value(y, c * step)).abs()).fold(0.0f32, f32::max);
            if x != y {
                gap.texels += 1;
            }
            gap.levels = gap.levels.max(most);
            gap.over += (most > 1.001) as usize;
        }
        gap
    }

    /// Within a level but for a few texels: `share` of them may differ, `over_share` by more than a
    /// level, and none by more than `levels`. The hardware's filter picks how many samples to take
    /// by a footprint that, in a triangle where it lands on the edge of a step, can tip over to
    /// the next on a hair's difference in how the surface's points were worked out.
    fn mostly(&self, what: &str, levels: f32, share: f32, over_share: f32) {
        eprintln!("{what}: {} of {} texels differ ({:.2}%), {} by more than a level ({:.4}%), by {:.2} levels at most", self.texels, self.of, 100.0 * self.texels as f32 / self.of as f32, self.over, 100.0 * self.over as f32 / self.of as f32, self.levels);
        assert!(
            self.levels <= levels && (self.texels as f32) <= share * self.of as f32 && (self.over as f32) <= over_share * self.of as f32,
            "{what}: {} of {} texels differ, {} by more than a level, by {:.2} levels at most",
            self.texels,
            self.of,
            self.over,
            self.levels
        );
    }

    fn within(&self, what: &str, levels: f32, share: f32) {
        eprintln!("{what}: {} of {} texels differ ({:.2}%), by {:.2} levels at most", self.texels, self.of, 100.0 * self.texels as f32 / self.of as f32, self.levels);
        assert!(self.levels <= levels && (self.texels as f32) <= share * self.of as f32, "{what}: {} of {} texels differ, by {:.2} levels at most", self.texels, self.of, self.levels);
    }
}

/// The same, for a fill laid from the model's own points: the brush has them from the hardware's
/// interpolation across each triangle, with the corners snapped to a grid of 256 steps a texel, and
/// here they are worked out the same way, so what is left apart is rounding, and the rare texel
/// where the filter's footprint is on the edge of a step.
fn assert_close(what: &str, a: &Maps, b: &Maps) {
    // Fixed to the view, a texel's place is the sum of large numbers, and the filter's footprint
    // is worked out from the difference of two of them: it parts more, and in more texels.
    let (levels, over) = if what.contains("view") { (16.0, 0.0003) } else { (8.0, 0.0002) };
    Gap::of_bytes(&a.colour, &b.colour, 4).mostly(&format!("{what}, colour"), levels, 0.07, over);
    Gap::of_bytes(&a.mat, &b.mat, 8).mostly(&format!("{what}, material"), levels, 0.1, over);
    // The normal comes from the slope of the height between neighbouring texels, so a level of height is several of normal.
    Gap::of_bytes(&a.normal, &b.normal, 4).mostly(&format!("{what}, normal"), levels * 3.0, 0.1, over * 2.0);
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
            let mut lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placed);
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
        let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placed);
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
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placed);
    let mut a = set_with(&device, &queue, &comp, &quad, made);
    let mut b = set_with(&device, &queue, &comp, &quad, lazy);
    comp.update(&device, &queue, &mut a);
    comp.update(&device, &queue, &mut b);
    let (ma, mb) = (crate::export::read_maps(&device, &queue, &a.maps(), N, true), crate::export::read_maps(&device, &queue, &b.maps(), N, true));
    let plain = |a: &[u8], b: &[u8]| {
        assert_eq!(a.len(), b.len());
        Gap { texels: a.iter().zip(b).filter(|(x, y)| x != y).count(), of: a.len(), levels: a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs()).fold(0.0, f32::max), over: a.iter().zip(b).filter(|(x, y)| (**x as f32 - **y as f32).abs() > 1.001).count() }
    };
    plain(&ma.albedo, &mb.albedo).within("exported albedo", 1.0, 0.04);
    plain(&ma.orm, &mb.orm).within("exported occlusion, roughness, metalness", 1.0, 0.01);
    plain(&ma.normal, &mb.normal).within("exported normal", 4.0, 0.1);
    plain(ma.height.as_deref().expect("height"), mb.height.as_deref().expect("height")).within("exported height", 1.0, 0.01);
    let wide = |a: &Option<Vec<u16>>, b: &Option<Vec<u16>>| {
        let (a, b) = (a.as_ref().expect("deep"), b.as_ref().expect("deep"));
        Gap { texels: a.iter().zip(b).filter(|(x, y)| x != y).count(), of: a.len(), levels: a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs() / 257.0).fold(0.0, f32::max), over: 0 }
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
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placed);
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
    let layer = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, PLAIN));
    let seen_by_history = layer.clone();
    assert!(layer.same(&seen_by_history));
    layer.pixels();
    assert!(layer.same(&seen_by_history), "making the pixels is not a change: the history's copy has them too");
    assert!(seen_by_history.raster().is_some(), "and a stroke that is undone puts back what the copies hold");

    let mut again = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, PLAIN));
    let before = again.clone();
    again.placed.as_mut().unwrap().scale = 2.0;
    again.laid_again();
    assert!(!again.same(&before), "laid again with other settings is a change the history finds");
    again.pixels();
    assert!(before.raster().is_none(), "and its pixels are not the old fill's");

    let copy = again.duplicate(&device, &queue);
    assert!(copy.raster().is_some() && !std::rc::Rc::ptr_eq(copy.raster().unwrap(), again.raster().unwrap()), "a copy of made pixels has pixels of its own");
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, PLAIN));
    let copy = lazy.duplicate(&device, &queue);
    assert!(copy.raster().is_none() && !copy.same(&lazy), "a copy of a lazy fill is a lazy fill of its own");
}

#[test]
fn only_the_fills_it_can_lay_are_left_as_settings() {
    let (device, queue) = gpu();
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    assert!(placement(&texture, &quad, PLAIN).lays_from_settings());
    for projection in [Projection::Surface, Projection::View] {
        assert!(placement(&texture, &quad, Look { projection, ..PLAIN }).lays_from_settings(), "{projection:?} is laid from the model's own points");
    }
    let mut flat = placement(&texture, &quad, Look { projection: Projection::Surface, ..PLAIN });
    flat.view.flat = true;
    assert!(!flat.lays_from_settings(), "painted on the texture laid flat, the view places UVs, not the model");
    let glow = placement(&texture, &quad, Look { fx: [Some(0.5), Some(0.5), Some(0.3), Some(0.2), Some(0.1), Some(0.4), Some(0.6)], ..PLAIN });
    assert!(glow.lays_from_settings(), "glow, alpha, coat, sheen, subsurface, anisotropy and transmission are laid too");
    let mut holes = placement(&texture, &quad, PLAIN);
    holes.texture.opaque = false;
    assert!(!holes.lays_from_settings(), "a texture with see-through parts lays a different amount at each texel");
    let mut stamped = placement(&texture, &quad, PLAIN);
    stamped.paint.gradient = Some(crate::brush::Gradient { from: [0.0; 2], to: [1.0; 2], colour_to: [0.0; 3], radial: false, fade: false });
    assert!(!stamped.lays_from_settings(), "a gradient is not a texture");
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
    let mut lazy = Layer::fill_lazy("Bricks", comp.lazy_fill(N, &Default::default()), placed.clone());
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
    comp.set_islands(&device, &queue, &mut set2, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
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
            let mut layer = if lazy { Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placed.clone()) } else { Layer::paint_from("pixels", brushed(&device, &queue, &quad, &placed)) };
            layer.placed = Some(placed);
            layers.push(layer);
        }
        let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
        comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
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
                comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
                set.layers = vec![base(Color32::from_rgb(90, 120, 60))];
                comp.update(&device, &queue, &mut set);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                let before = used(&device);
                for k in 0..count {
                    let placed = placement(&texture, &quad, Look { tile: 0.1 + 0.03 * k as f32, opacity: 0.8, ..PLAIN });
                    let layer = Layer::fill_lazy("fill", comp.lazy_fill(size, &Default::default()), placed);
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
            let mut layer = if lazy { Layer::fill_lazy("fill", comp.lazy_fill(size, &Default::default()), placed.clone()) } else { Layer::paint_from("fill", brushed_at(&device, &queue, &quad, &placed, size)) };
            layer.placed = Some(placed);
            (layer.blend, layer.opacity) = (blend, opacity);
            let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), size);
            comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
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
    let mut lower = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, Look { turn: 20.0, opacity: 0.8, ..PLAIN }));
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
    let mut layer = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, Look { opacity: 0.5, ..PLAIN }));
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
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &Default::default()), placed);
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
    let mut fill = Layer::fill_lazy("Bricks", comp.lazy_fill(N, &Default::default()), placed);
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

// ---- fills wrapped round the model, or fixed to the view

fn models(device: &wgpu::Device) -> Vec<(&'static str, Quad)> {
    let mut long = Quad::of(device, &crate::mesh::sphere(40, 28));
    long.long_z = true;
    vec![("sphere", Quad::of(device, &crate::mesh::sphere(40, 28))), ("sphere, longer front to back", long), ("cube", Quad::of(device, &crate::mesh::cube()))]
}

const SURFACE: Look = Look { projection: Projection::Surface, tile: 0.4, ..PLAIN };

fn model_looks() -> Vec<(&'static str, Look)> {
    let view = Look { projection: Projection::View, tile: 24.0, ..PLAIN };
    vec![
        ("surface", SURFACE),
        ("surface, turned and shifted", Look { turn: 37.0, offset: [0.13, -0.21], ..SURFACE }),
        ("surface, fine", Look { tile: 0.05, ..SURFACE }),
        ("surface, one big repeat", Look { tile: 2.5, ..SURFACE }),
        ("surface, half opacity, colour and height", Look { opacity: 0.5, channels: [true, false, false, true], ..SURFACE }),
        ("surface, broken up repeats", Look { break_up: true, turn: 11.0, ..SURFACE }),
        ("surface, the sliders' own roughness and metal", Look { maps: [false, false], opacity: 0.8, ..SURFACE }),
        ("surface, grained along U", Look { grain: Some(Grain::AlongU), ..SURFACE }),
        ("surface, grained along V, broken up and turned", Look { grain: Some(Grain::AlongV), break_up: true, turn: 19.0, ..SURFACE }),
        ("view", view),
        ("view, turned", Look { turn: 25.0, offset: [0.3, 0.1], ..view }),
    ]
}

/// A model's fill as the brush lays it, and the same left as settings, composited.
fn model_pair(device: &wgpu::Device, queue: &wgpu::Queue, comp: &mut Compositor, quad: &Quad, texture: &GpuTexture, look: Look) -> (TextureSet, TextureSet) {
    let placed = placement(texture, quad, look);
    let mut made = Layer::paint_from("pixels", brushed(device, queue, quad, &placed));
    made.placed = Some(placed.clone());
    let mut a = set_with(device, queue, comp, quad, made);
    let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &a.surface), placed);
    let mut b = set_with(device, queue, comp, quad, lazy);
    comp.update(device, queue, &mut a);
    comp.update(device, queue, &mut b);
    assert!(b.layers[1].raster().is_none(), "compositing a fill that was never painted on makes no pixels for it");
    (a, b)
}

#[test]
fn a_lazy_surface_or_view_fill_composites_as_the_same_fill_made_as_pixels() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let texture = material(&device, &queue);
    for (name, quad) in models(&device) {
        for (what, look) in model_looks() {
            let (a, b) = model_pair(&device, &queue, &mut comp, &quad, &texture, look);
            assert_close(&format!("{name}, {what}"), &maps(&device, &queue, &a), &maps(&device, &queue, &b));
        }
    }
}

/// Where a lazy fill's pixels part from the brush's: how many texels one covers and the other
/// doesn't, and how far apart the rest are.
#[test]
#[ignore]
fn where_a_lazy_surface_fills_pixels_part_from_the_brushs() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let texture = if std::env::var_os("RAMP").is_some() { ramp(&device, &queue) } else { material(&device, &queue) };
    for (name, quad) in models(&device) {
        for (what, look) in model_looks() {
            let placed = placement(&texture, &quad, look);
            let want = brushed(&device, &queue, &quad, &placed);
            let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
            comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
            let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &set.surface), placed);
            let got = lazy.pixels().expect("made").clone();
            let (g, w) = (got.textures()[0], want.textures()[0]);
            let (a, b) = (read_level(&device, &queue, g.0, 0, 4).1, read_level(&device, &queue, w.0, 0, 4).1);
            let (mut only_lazy, mut only_brush, mut hist) = (0, 0, [0usize; 8]);
            let mut far: Vec<usize> = Vec::new();
            if let Some(dir) = std::env::var_os("UMBER_LOOK_DIR") {
                let loud: Vec<u8> = a.chunks_exact(4).zip(b.chunks_exact(4)).flat_map(|(x, y)| {
                    let d = (0..3).map(|c| (x[c] as i32 - y[c] as i32).unsigned_abs()).max().unwrap_or(0) as u8;
                    let v = d.saturating_mul(80);
                    [v, v, v, 255]
                }).collect();
                let file = format!("diff-{name}-{what}.png").replace([' ', ','], "_");
                image::save_buffer(std::path::Path::new(&dir).join(file), &loud, N, N, image::ColorType::Rgba8).expect("written");
            }
            for (at, (x, y)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
                match (x[3] > 0, y[3] > 0) {
                    (true, false) => only_lazy += 1,
                    (false, true) => only_brush += 1,
                    (true, true) if (0..3).map(|c| (x[c] as i32 - y[c] as i32).unsigned_abs()).max().unwrap() >= 2 => {
                        far.push(at);
                        hist[(0..3).map(|c| (x[c] as i32 - y[c] as i32).unsigned_abs() as usize).max().unwrap().min(7)] += 1;
                    }
                    (true, true) => hist[(0..3).map(|c| (x[c] as i32 - y[c] as i32).unsigned_abs() as usize).max().unwrap().min(7)] += 1,
                    _ => {}
                }
            }
            if std::env::var_os("SHOW_PATCH").is_some() && what == "surface" && name == "sphere" {
                for y in 308..330usize {
                    let row: Vec<String> = (60..90usize).map(|x| { let i = (y * N as usize + x) * 4; format!("{:+}", a[i + 1] as i32 - b[i + 1] as i32) }).collect();
                    eprintln!("{y}: {}", row.join(" "));
                }
            }
            eprintln!("{name}, {what}: far at {:?}", far.iter().take(30).map(|i| (i % N as usize, i / N as usize)).collect::<Vec<_>>());
            eprintln!("{name}, {what}: covered only by the lazy {only_lazy}, only by the brush {only_brush}; colour apart by 0..7+ levels: {hist:?}");
        }
    }
}

// ---- fills that lay glow, alpha, coat, sheen, subsurface, anisotropy and transmission

fn effect_looks(projection: Projection) -> Vec<(&'static str, Look)> {
    let base = Look { projection, tile: if projection == Projection::Uv { 0.25 } else { 0.4 }, ..PLAIN };
    vec![
        ("glow", Look { fx: [Some(0.8), None, None, None, None, None, None], ..base }),
        ("alpha", Look { fx: [None, Some(0.35), None, None, None, None, None], opacity: 0.9, ..base }),
        ("coat", Look { fx: [None, None, Some(0.6), None, None, None, None], ..base }),
        ("sheen and subsurface", Look { fx: [None, None, None, Some(0.7), Some(0.4), None, None], opacity: 0.6, ..base }),
        ("anisotropy", Look { fx: [None, None, None, None, None, Some(0.8), None], ..base }),
        ("transmission", Look { fx: [None, None, None, None, None, None, Some(0.5)], ..base }),
        ("all of them, colour off", Look { fx: [Some(0.3), Some(0.5), Some(0.2), Some(0.9), Some(0.1), Some(0.6), Some(0.7)], channels: [false, true, true, true], opacity: 0.7, ..base }),
    ]
}

/// The maps a composite leaves for alpha, coat, sheen, subsurface and anisotropy.
fn extras_of(device: &wgpu::Device, queue: &wgpu::Queue, set: &TextureSet) -> Option<Vec<Vec<u8>>> {
    set.extra_textures().map(|t| t.iter().map(|t| read_level(device, queue, t, 0, 4).1).collect())
}

fn assert_same_effects(what: &str, a: &TextureSet, b: &TextureSet, device: &wgpu::Device, queue: &wgpu::Queue) {
    assert_eq!(a.transmissive, b.transmissive, "{what}: the set knows whether something lets light through");
    let (ea, eb) = (extras_of(device, queue, a), extras_of(device, queue, b));
    assert_eq!(ea.is_some(), eb.is_some(), "{what}: the set keeps the same further maps");
    let (view, levels, over) = if what.contains("view") { (true, 16.0, 0.0003) } else { (false, 8.0, 0.0002) };
    let _ = view;
    for (k, (x, y)) in ea.into_iter().flatten().zip(eb.into_iter().flatten()).enumerate() {
        Gap::of_bytes(&x, &y, 4).mostly(&format!("{what}, {}", ["alpha and coat", "sheen and subsurface", "anisotropy"][k]), levels, 0.07, over);
    }
}

#[test]
fn a_lazy_fill_with_effects_composites_as_the_same_fill_made_as_pixels() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let plain = material(&device, &queue);
    let rich = material_with(&device, &queue, true, true);
    let sphere = Quad::of(&device, &crate::mesh::sphere(40, 28));
    let flat = Quad::new(&device);
    for (name, quad, projection) in [("flat", &flat, Projection::Uv), ("sphere", &sphere, Projection::Surface)] {
        for (texture_name, texture) in [("plain texture", &plain), ("texture with effects and see-through parts", &rich)] {
            for (what, look) in effect_looks(projection) {
                let what = format!("{name}, {texture_name}, {what}");
                let (a, b) = model_pair(&device, &queue, &mut comp, quad, texture, look);
                assert_close(&what, &maps(&device, &queue, &a), &maps(&device, &queue, &b));
                assert_same_effects(&what, &a, &b, &device, &queue);
            }
        }
    }
}

#[test]
fn a_lazy_fills_pixels_are_the_brushes_on_a_model_and_with_effects() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let rich = material_with(&device, &queue, true, true);
    let sphere = Quad::of(&device, &crate::mesh::sphere(40, 28));
    let looks: Vec<(&str, Look)> = model_looks().into_iter().chain(effect_looks(Projection::Surface)).collect();
    for (what, look) in looks {
        let placed = placement(&rich, &sphere, look);
        let want = brushed(&device, &queue, &sphere, &placed);
        let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
        comp.set_islands(&device, &queue, &mut set, &sphere.vertices, &sphere.ids, &sphere.indices, &[0..sphere.count], sphere.long_z);
        let lazy = Layer::fill_lazy("lazy", comp.lazy_fill(N, &set.surface), placed);
        let got = lazy.pixels().expect("made when asked for");
        let (levels, over) = if what.contains("view") { (16.0, 0.0003) } else { (8.0, 0.0002) };
        for (name, (g, w)) in ["colour", "material", "coverage"].into_iter().zip(got.textures().into_iter().zip(want.textures())) {
            let (a, b) = (read_level(&device, &queue, g.0, 0, g.1).1, read_level(&device, &queue, w.0, 0, w.1).1);
            Gap::of_bytes(&a, &b, g.1 as usize).mostly(&format!("{what}, made {name}"), levels, 0.1, over);
        }
        assert_eq!(got.extras().is_some(), want.extras().is_some(), "{what}: the layer has its further maps when the brush's has them");
        if let (Some(g), Some(w)) = (got.extras(), want.extras()) {
            assert_eq!(g.trans_used.get(), w.trans_used.get(), "{what}: and the view knows whether it lets light through");
            for (name, (g, w)) in ["alpha and coat", "sheen and subsurface", "anisotropy", "transmission"].into_iter().zip(g.textures().into_iter().zip(w.textures())) {
                let (a, b) = (read_level(&device, &queue, g.0, 0, g.1).1, read_level(&device, &queue, w.0, 0, w.1).1);
                Gap::of_bytes(&a, &b, g.1 as usize).mostly(&format!("{what}, made {name}"), levels, 0.1, over);
            }
        }
    }
}

// ---- fills inside a selection

/// A soft round selection over part of the set.
fn selection(device: &wgpu::Device, queue: &wgpu::Queue) -> crate::selection::Selection {
    let bytes: Vec<u8> = (0..N * N)
        .map(|i| {
            let (x, y) = ((i % N) as f32 / N as f32 - 0.45, (i / N) as f32 / N as f32 - 0.5);
            ((1.0 - ((x * x + y * y).sqrt() - 0.25) / 0.1).clamp(0.0, 1.0) * 255.0) as u8
        })
        .collect();
    crate::selection::Selection::upload(device, queue, bytes)
}

#[test]
fn a_lazy_fill_inside_a_selection_is_what_the_brush_lays_there() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let rich = material_with(&device, &queue, true, true);
    let sphere = Quad::of(&device, &crate::mesh::sphere(40, 28));
    let flat = Quad::new(&device);
    let chosen = selection(&device, &queue);
    for (name, quad, projection) in [("flat", &flat, Projection::Uv), ("sphere", &sphere, Projection::Surface)] {
        for (what, look) in [("plain", Look { projection, tile: 0.3, ..PLAIN }), ("with effects", Look { projection, tile: 0.3, opacity: 0.8, fx: [Some(0.5), Some(0.4), None, Some(0.3), None, None, Some(0.6)], ..PLAIN })] {
            let what = format!("{name}, {what}, in a selection");
            let placed = placement(&rich, quad, look);
            let pixels = PaintPixels::new(&device, N);
            let mut brush = BrushEngine::new(&device, &queue);
            brush.set_texture(&placed.texture);
            brush.set_selection(Some(chosen.mask.view()));
            brush.begin(&device, &queue, Target::Layer(&pixels));
            brush.paint(&device, &queue, &quad.draw(), &placed.view, &Paint { texture: placed.laid(), ..placed.paint }, &[]);
            brush.end(&device, &queue);
            let mut a = set_with(&device, &queue, &comp, quad, Layer::paint_from("pixels", pixels));
            let lazy = Layer::paint_lazy("lazy", comp.lazy_fill(N, &a.surface).within(placed, chosen.mask.clone()));
            let mut b = set_with(&device, &queue, &comp, quad, lazy);
            b.layers[1].bind_surface(&b.surface);
            comp.update(&device, &queue, &mut a);
            comp.update(&device, &queue, &mut b);
            assert!(b.layers[1].raster().is_none(), "{what}: compositing a fill nobody painted on makes no pixels for it");
            assert_close(&what, &maps(&device, &queue, &a), &maps(&device, &queue, &b));
            assert_same_effects(&what, &a, &b, &device, &queue);
            // And what a stroke finds once it needs the pixels is the same.
            let made = b.layers[1].pixels().expect("made when asked for");
            let (g, w) = (made.textures()[0], a.layers[1].pixels().expect("pixels").textures()[0]);
            let (ga, wa) = (read_level(&device, &queue, g.0, 0, 4).1, read_level(&device, &queue, w.0, 0, 4).1);
            Gap::of_bytes(&ga, &wa, 4).mostly(&format!("{what}, made colour"), 8.0, 0.1, 0.0002);
        }
    }
    let lazy = Layer::paint_lazy("lazy", comp.lazy_fill(N, &Default::default()).within(placement(&rich, &flat, PLAIN), chosen.mask.clone()));
    assert!(lazy.lazy_mask().is_some() && lazy.lazy_placement().is_some() && lazy.placed.is_none(), "a fill inside a selection keeps both, and has no placement to move");
    assert!(lazy.lazy_resized(N * 2).is_none(), "and at another size it is laid again as pixels: the selection would have to be resampled");
}

/// Video memory and composite time of shelf materials filled round a model, as pixels and as
/// settings (run with --ignored --nocapture): five fills, and a smart material's parts, at 4K.
#[test]
#[ignore]
fn surface_fill_video_memory_and_frame_time() {
    use crate::materials::{Material, Starter};
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let mut mesh = crate::mesh::sphere(96, 64);
    // A model's islands rarely fill the square: UMBER_COVER=0.76 pulls them in to that much of each side.
    let cover: f32 = std::env::var("UMBER_COVER").ok().and_then(|c| c.parse().ok()).unwrap_or(1.0);
    for v in &mut mesh.vertices {
        v.uv = [0.5 + (v.uv[0] - 0.5) * cover, 0.5 + (v.uv[1] - 0.5) * cover];
    }
    let model = Quad::of(&device, &mesh);
    eprintln!("the islands cover about {:.0}% of the square", 100.0 * cover * cover);
    let used = |device: &wgpu::Device| device.generate_allocator_report().map_or(0, |r| r.total_allocated_bytes) as f64 / (1 << 20) as f64;
    let upload = |m: Material| GpuTexture::upload(&device, &queue, &crate::materials::pixels(Starter::new(m)));
    let shelf: Vec<(Material, GpuTexture)> = [Material::Steel, Material::Rust, Material::Brass, Material::Cobblestone, Material::Grass].into_iter().map(|m| (m, upload(m))).collect();
    let smart = &crate::smart::ALL[1];
    let parts: Vec<(Material, f32, GpuTexture)> = smart.parts.iter().map(|p| (p.material, p.opacity, upload(p.material))).collect();
    let size = 4096u32;
    let cases: Vec<(String, Vec<(GpuTexture, f32, bool)>)> = vec![
        ("1 shelf material".to_string(), shelf.iter().take(1).map(|(_, t)| (t.clone(), 1.0, false)).collect()),
        ("5 shelf materials".to_string(), shelf.iter().map(|(_, t)| (t.clone(), 1.0, false)).collect()),
        (format!("smart material \"{}\", {} parts", smart.name, parts.len()), parts.iter().map(|(_, o, t)| (t.clone(), *o, true)).collect()),
    ];
    for (name, fills) in cases {
        let mut row = Vec::new();
        for lazy in [false, true] {
            let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), size);
            comp.set_islands(&device, &queue, &mut set, &model.vertices, &model.ids, &model.indices, &[0..model.count], model.long_z);
            set.layers = vec![base(Color32::from_rgb(90, 120, 60))];
            comp.update(&device, &queue, &mut set);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let before = used(&device);
            for (k, (texture, opacity, broken)) in fills.iter().enumerate() {
                let look = Look { projection: Projection::Surface, tile: 0.35 + 0.05 * k as f32, opacity: *opacity, break_up: *broken, ..PLAIN };
                let placed = placement(texture, &model, look);
                let layer = Layer::fill_lazy("fill", comp.lazy_fill(size, &set.surface), placed);
                if !lazy {
                    layer.pixels();
                }
                set.layers.push(layer);
            }
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            comp.update(&device, &queue, &mut set);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let held: u64 = set.layers.iter().filter_map(|l| l.raster()).map(|p| p.bytes()).sum();
            let mut times = Vec::new();
            for round in 0..8 {
                set.touch();
                let started = std::time::Instant::now();
                comp.update(&device, &queue, &mut set);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                if round > 0 {
                    times.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            times.sort_by(|a, b| a.total_cmp(b));
            let idle = std::time::Instant::now();
            let worked = comp.update(&device, &queue, &mut set);
            let idle = idle.elapsed().as_secs_f64() * 1000.0;
            let after = used(&device);
            // A stroke on a paint layer on top: only it is blended again, over what the stack under it kept.
            set.layers.push(Layer::paint(&device, "paint", size));
            comp.update(&device, &queue, &mut set);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let top = set.layers.len() - 1;
            let mut strokes = Vec::new();
            for round in 0..8 {
                set.paint_touch(top);
                let started = std::time::Instant::now();
                comp.update(&device, &queue, &mut set);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                if round > 0 {
                    strokes.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            strokes.sort_by(|a, b| a.total_cmp(b));
            row.push((lazy, held as f64 / (1 << 20) as f64, set.map_bytes() as f64 / (1 << 20) as f64, after - before, times[times.len() / 2], times[0], worked, idle, strokes[strokes.len() / 2]));
        }
        for (lazy, held, maps, grown, ms, best, worked, idle, stroke) in row {
            eprintln!(
                "4K, {name}, {}: layers hold {held:>5.0} MiB, set's maps {maps:>4.0} MiB, video memory grew {grown:>6.0} MiB, a whole composite takes {ms:>6.2} ms (best {best:.2}); a stroke's frame {stroke:.2} ms; nothing changed: worked {worked}, {idle:.2} ms",
                if lazy { "settings" } else { "pixels  " }
            );
        }
    }
}

#[test]
fn faces_laid_over_each_other_in_the_uvs_show_the_first_as_the_brush_does() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let texture = material(&device, &queue);
    // Every face of the cube shares one square of the UVs, as the mirrored halves of a model do.
    let mut mesh = crate::mesh::cube();
    for (i, v) in mesh.vertices.iter_mut().enumerate() {
        let corner = i % 4;
        v.uv = [0.05 + 0.9 * [0.0, 1.0, 1.0, 0.0][corner], 0.05 + 0.9 * [1.0, 1.0, 0.0, 0.0][corner]];
    }
    let quad = Quad::of(&device, &mesh);
    let (a, b) = model_pair(&device, &queue, &mut comp, &quad, &texture, SURFACE);
    assert_close("cube with its faces over each other", &maps(&device, &queue, &a), &maps(&device, &queue, &b));
}

#[test]
fn a_surface_fill_with_effects_is_saved_as_its_settings_and_opens_as_one() {
    use std::sync::atomic::AtomicU32;
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let mesh = crate::mesh::sphere(40, 28);
    let quad = Quad::of(&device, &mesh);
    let rich = material_with(&device, &queue, true, true);
    let look = Look { projection: Projection::Surface, tile: 0.4, turn: 20.0, opacity: 0.85, break_up: true, fx: [Some(0.5), Some(0.6), Some(0.3), Some(0.4), None, Some(0.7), Some(0.5)], ..PLAIN };
    let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
    comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
    let mut lazy = Layer::fill_lazy("Rich", comp.lazy_fill(N, &set.surface), placement(&rich, &quad, look));
    lazy.opacity = 0.8;
    set.layers = vec![base(Color32::from_rgb(90, 120, 60)), lazy];
    comp.update(&device, &queue, &mut set);
    assert!(set.layers[1].raster().is_none());
    let (before, before_extras, transmissive) = (maps(&device, &queue, &set), extras_of(&device, &queue, &set), set.transmissive);
    assert!(before_extras.is_some() && transmissive, "the set keeps what the fill lays for alpha, coat, sheen, anisotropy and transmission without pixels");

    let dir = std::env::temp_dir().join(format!("umber-lazy-surface-test-{}", std::process::id()));
    let path = dir.join("lazy.umber");
    let snapshot = crate::project::Snapshot::take(&device, &queue, &mesh, std::slice::from_ref(&set), Default::default(), None);
    assert_eq!(crate::texset::copy_deferred(&device, &queue, u64::MAX), 0);
    snapshot.write(&path, &AtomicU32::new(0)).unwrap();
    assert!(set.layers[1].raster().is_none(), "saving it makes no pixels");
    let (_, _, mut sets, placed_back) = crate::project::read(&path, &AtomicU32::new(0)).unwrap().into_sets(&device, &queue, &comp);
    std::fs::remove_dir_all(&dir).unwrap();
    let mut set2 = sets.remove(0);
    assert!(set2.layers[1].awaits_pixels(), "it opens as a fill laid from its settings");
    let (_, li, info) = placed_back.into_iter().find(|(_, li, _)| *li == 1).expect("its settings came back");
    set2.layers[li].placed = Some(info.placement(rich.clone()));
    set2.touch();
    comp.set_islands(&device, &queue, &mut set2, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
    comp.update(&device, &queue, &mut set2);
    assert!(set2.layers[1].raster().is_none(), "and shows without pixels");
    assert_close("after saving and opening", &before, &maps(&device, &queue, &set2));
    assert_same_effects("after saving and opening", &set, &set2, &device, &queue);
    // Something needs its pixels: made from the model the set holds.
    assert!(set2.layers[1].pixels().is_some_and(|p| p.extras().is_some()), "its pixels have the further maps");
}

/// A shelf material filled round the model, and a smart material's parts, as pixels and as
/// settings, written as pictures to look at (run with --ignored; the folder is $UMBER_LOOK_DIR): the
/// colour map each way, and where they differ, 80 times as strong.
#[test]
#[ignore]
fn write_pictures_of_surface_fills_both_ways() {
    use crate::materials::{Material, Starter};
    let dir = std::path::PathBuf::from(std::env::var("UMBER_LOOK_DIR").expect("a folder to write to"));
    let size = 1024u32;
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let mut mesh = crate::mesh::sphere(64, 48);
    for v in &mut mesh.vertices {
        v.uv = [0.5 + (v.uv[0] - 0.5) * 0.94, 0.5 + (v.uv[1] - 0.5) * 0.94];
    }
    let model = Quad::of(&device, &mesh);
    let upload = |m: Material| GpuTexture::upload(&device, &queue, &crate::materials::pixels(Starter::new(m)));
    // A soft mask standing in for the bakes a smart material's parts are masked by.
    let stripes = |k: f32| -> Vec<u8> { (0..size * size).map(|i| (((((i % size) as f32 * k).sin() * ((i / size) as f32 * k * 0.7).cos()) * 0.5 + 0.5).powf(2.0) * 255.0) as u8).collect() };
    let cases: Vec<(&str, Vec<(Material, f32, bool, Option<Vec<u8>>)>)> = vec![
        ("shelf", vec![(Material::Brass, 1.0, false, None)]),
        ("smart", vec![(Material::Iron, 1.0, true, None), (Material::Rust, 1.0, true, Some(stripes(0.021))), (Material::Dirt, 0.8, true, Some(stripes(0.013)))]),
    ];
    for (name, parts) in cases {
        let mut made = Vec::new();
        for lazy in [false, true] {
            let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), size);
            comp.set_islands(&device, &queue, &mut set, &model.vertices, &model.ids, &model.indices, &[0..model.count], model.long_z);
            set.layers = vec![base(Color32::from_rgb(90, 120, 60))];
            for (k, (m, opacity, broken, mask)) in parts.iter().enumerate() {
                let look = Look { projection: Projection::Surface, tile: 0.3 + 0.04 * k as f32, break_up: *broken, ..PLAIN };
                let placed = placement(&upload(*m), &model, look);
                let mut layer = if lazy { Layer::fill_lazy("fill", comp.lazy_fill(size, &set.surface), placed) } else { Layer::paint_from("fill", brushed_at(&device, &queue, &model, &placed, size)) };
                layer.opacity = *opacity;
                if let Some(bytes) = mask {
                    let rgba: Vec<u8> = bytes.iter().flat_map(|&v| [v, v, v, 255]).collect();
                    layer.mask = Some(std::rc::Rc::new(crate::texset::Mask::upload(&device, &queue, size, &rgba)));
                }
                set.layers.push(layer);
            }
            comp.update(&device, &queue, &mut set);
            let colour = read_level(&device, &queue, set.output_textures()[0], 0, 4).1;
            image::save_buffer(dir.join(format!("{name}-{}.png", if lazy { "settings" } else { "pixels" })), &colour, size, size, image::ColorType::Rgba8).expect("written");
            made.push(colour);
        }
        let loud: Vec<u8> = made[0]
            .chunks_exact(4)
            .zip(made[1].chunks_exact(4))
            .flat_map(|(a, b)| {
                let v = (0..3).map(|c| (a[c] as i32 - b[c] as i32).unsigned_abs()).max().unwrap_or(0).min(3) as u8 * 80;
                [v, v, v, 255]
            })
            .collect();
        image::save_buffer(dir.join(format!("{name}-difference.png")), &loud, size, size, image::ColorType::Rgba8).expect("written");
    }
}

/// What a stack makes composited from the bottom, on a set of its own.
fn made_afresh(device: &wgpu::Device, queue: &wgpu::Queue, comp: &mut Compositor, quad: &Quad, layers: &[Layer]) -> Maps {
    let mut set = comp.new_set(device, queue, &crate::mesh::Material::named("t"), N);
    comp.set_islands(device, queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
    set.layers = layers.to_vec();
    comp.update(device, queue, &mut set);
    maps(device, queue, &set)
}

fn assert_identical(what: &str, a: &Maps, b: &Maps) {
    assert!(a.colour == b.colour && a.mat == b.mat && a.normal == b.normal, "{what}: not the same maps as compositing the whole stack");
}

#[test]
fn a_change_at_the_top_of_the_stack_blends_from_what_was_kept_and_makes_the_same_maps() {
    changes_at_the_top(false);
}

#[test]
fn the_same_with_alpha_effects_and_anisotropy_in_the_stack() {
    changes_at_the_top(true);
}

fn changes_at_the_top(effects: bool) {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    // Another compositor makes the maps to compare with: one keeps what it blended for one set at a time.
    let mut other = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material_with(&device, &queue, effects, false);
    let fill = |comp: &Compositor, k: usize| {
        let mut l = Layer::fill_lazy(format!("fill {k}"), comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, Look { tile: 0.1 + 0.07 * k as f32, opacity: 0.7, fx: if effects { [Some(0.3), Some(0.8), Some(0.4), Some(0.5), Some(0.5), Some(0.6), Some(0.5)] } else { [None; 7] }, ..PLAIN }));
        l.blend = [BlendMode::Normal, BlendMode::Multiply, BlendMode::Overlay][k % 3];
        l
    };
    let layers = vec![base(Color32::from_rgb(90, 120, 60)), fill(&comp, 1), fill(&comp, 2), fill(&comp, 3)];
    let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
    comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
    set.layers = layers;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "the first composite starts from the bottom");

    // A slider on the top layer: no touch at all, the stack differs.
    set.layers[3].opacity = 0.4;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "the top layer's opacity");
    assert_identical("opacity of the top layer", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));

    // Its fill laid again with other settings, as the Placement sliders do.
    let mut placed = set.layers[3].placed.clone().expect("a fill");
    placed.turn = 23.0;
    placed.paint.texture.as_mut().expect("a texture").rotation = 23f32.to_radians();
    set.layers[3].placed = Some(placed);
    set.layers[3].laid_again();
    set.touch_from(3);
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "the top fill laid again");
    assert_identical("the top fill laid again", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));

    // A layer put on top, and again, and then hidden.
    for k in 4..6 {
        set.layers.push(fill(&comp, k));
        set.touch_from(set.layers.len() - 1);
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.resumed, "layer {k} put on");
        assert_identical(&format!("layer {k} put on"), &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    }
    set.layers[5].visible = false;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "the top layer hidden");
    assert_identical("the top layer hidden", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));

    // What the stack under the top two layers was can't be built on: the whole stack again.
    set.layers[2].opacity = 0.2;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "a layer further down");
    assert_identical("a layer further down", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));

    // With a fill laid from its settings under it, the stack under the selected layer is kept: a
    // change to that layer, or above it, blends from there; to one under it, from the bottom.
    set.touch();
    set.selected = 3;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "touched");
    set.layers[3].opacity = 0.35;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "the selected layer, with others above it");
    assert_identical("the selected layer, with others above it", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    set.layers[4].opacity = 0.8;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "a layer above the selected one");
    assert_identical("a layer above the selected one", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    set.layers[3].blend = BlendMode::Screen;
    set.layers[2].opacity = 0.6;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "a layer under the selected one");
    assert_identical("a layer under the selected one", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    set.layers[3].opacity = 0.9;
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "the selected layer again, once what was under it is kept anew");
    assert_identical("the selected layer again", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));

    // A plain touch says nothing of where the change was, so it starts from the bottom, and so does
    // one that says it was lower than what is blended.
    set.layers[4].opacity = 0.9;
    set.touch();
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "touched");
    set.layers[4].opacity = 0.5;
    set.touch_from(1);
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "touched from a lower layer");
    assert_identical("touched", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
}

/// A smart mask's sliders, the follow mask and the occlusion chip each change one layer (or the
/// resolve alone): touched from there, they blend from what was kept and make the maps a whole
/// composite does.
#[test]
fn a_change_to_one_layers_mask_or_to_the_resolve_alone_blends_from_what_was_kept() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let mut other = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let fill = |comp: &Compositor, k: usize| {
        let mut l = Layer::fill_lazy(format!("fill {k}"), comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, Look { tile: 0.1 + 0.07 * k as f32, opacity: 0.7, ..PLAIN }));
        l.blend = [BlendMode::Normal, BlendMode::Multiply, BlendMode::Overlay][k % 3];
        l
    };
    let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
    comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
    set.layers = vec![base(Color32::from_rgb(90, 120, 60)), fill(&comp, 1), fill(&comp, 2), fill(&comp, 3), fill(&comp, 4)];
    assert!(comp.update(&device, &queue, &mut set));
    let mask = |seed: u32| {
        let rgba: Vec<u8> = (0..N * N).flat_map(|i| [((i % N) * seed % 256) as u8, 128, 255, 255]).collect();
        std::rc::Rc::new(crate::texset::Mask::upload(&device, &queue, N, &rgba))
    };

    // A new mask on the top layer, as a smart mask's slider makes one.
    for (round, seed) in [3u32, 5].into_iter().enumerate() {
        set.layers[4].mask = Some(mask(seed));
        set.touch_from(4);
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.resumed, "a new mask on the top layer, round {round}");
        assert_identical("a new mask on the top layer", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    }
    // And on the one under it, which keeps nothing under the two to start from.
    set.layers[3].mask = Some(mask(7));
    set.touch_from(3);
    assert!(comp.update(&device, &queue, &mut set));
    assert_identical("a new mask on the layer under the top", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    // A layer lower down: from there, which is from the bottom of what was kept.
    set.layers[1].mask = Some(mask(11));
    set.touch_from(1);
    assert!(comp.update(&device, &queue, &mut set));
    assert!(!comp.resumed, "a mask lower down");
    assert_identical("a new mask lower down", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    // Nothing in the stack changed, only what the resolve reads (the occlusion chip): no layer is blended again.
    let all = set.layers.len();
    set.touch_from(all);
    assert!(comp.update(&device, &queue, &mut set));
    assert!(comp.resumed, "the resolve alone");
    assert_identical("the resolve alone", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
}

/// A stroke's end touched from the layer it painted, as end_stroke does, blends from what was kept
/// under it, and so do the sliders after it, on that layer or one above: each makes the maps a
/// whole composite does.
#[test]
fn a_stroke_ends_from_the_layer_it_painted_and_the_slider_after_it_makes_the_same_maps() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let mut other = Compositor::new(&device, &queue);
    let quad = Quad::new(&device);
    let texture = material(&device, &queue);
    let fill = |comp: &Compositor, k: usize| {
        let mut l = Layer::fill_lazy(format!("fill {k}"), comp.lazy_fill(N, &Default::default()), placement(&texture, &quad, Look { tile: 0.1 + 0.07 * k as f32, opacity: 0.7, ..PLAIN }));
        l.blend = [BlendMode::Normal, BlendMode::Multiply, BlendMode::Overlay][k % 3];
        l
    };
    let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), N);
    comp.set_islands(&device, &queue, &mut set, &quad.vertices, &quad.ids, &quad.indices, &[0..quad.count], quad.long_z);
    let paint = Layer::paint(&device, "paint", N);
    set.layers = vec![base(Color32::from_rgb(90, 120, 60)), fill(&comp, 1), fill(&comp, 2), paint, fill(&comp, 4), fill(&comp, 5)];
    set.selected = 3;
    assert!(comp.update(&device, &queue, &mut set));
    for (round, value) in [40u8, 170].into_iter().enumerate() {
        // The stroke, in the paint layer's pixels over one row of tiles, composited while it goes
        // on: only the tiles it marked.
        let tiles = (N / TILE) as usize;
        let row = (round + 1) % tiles;
        let rows = row as u32 * TILE..(row as u32 + 1) * TILE;
        let colour: Vec<u8> = (0..N * N).flat_map(|i| if (i / N) % 3 == 0 { [value, 200, 255 - value, 160] } else { [0; 4] }).collect();
        let cov: Vec<u8> = colour.chunks_exact(4).flat_map(|p| [p[3]; 4]).collect();
        set.layers[3].pixels().unwrap().write_map_rows(&queue, 0, &colour, rows.clone());
        set.layers[3].pixels().unwrap().write_map_rows(&queue, 2, &cov, rows);
        let mut flags = vec![0u32; tiles * tiles];
        flags[row * tiles..(row + 1) * tiles].fill(1);
        let marks = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&flags), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST });
        set.paint_touch(3);
        comp.painting = Some((N, marks));
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.only_tiles, "the stroke blended only the tiles it marked, round {round}");
        comp.painting = None;
        // A last dab, over every tile, with no composite before the stroke ends.
        let dab: Vec<u8> = (0..N * N).flat_map(|i| if i % N == 7 + round as u32 { [250, 20, value, 255] } else { [0; 4] }).collect();
        let dab_cov: Vec<u8> = dab.chunks_exact(4).flat_map(|p| [p[3]; 4]).collect();
        set.layers[3].pixels().unwrap().write_map(&queue, 0, &dab);
        set.layers[3].pixels().unwrap().write_map(&queue, 2, &dab_cov);
        set.paint_touch(3);
        // Its end.
        set.touch_from(3);
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.resumed, "the stroke's end, round {round}");
        assert_identical("the stroke's end", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
        // A slider on the painted layer, then on one above it.
        set.layers[3].opacity = 0.8 - 0.3 * round as f32;
        set.touch_from(3);
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.resumed, "a slider on the painted layer, round {round}");
        assert_identical("a slider on the painted layer", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
        set.layers[5].opacity = 0.4 + 0.3 * round as f32;
        set.touch_from(5);
        assert!(comp.update(&device, &queue, &mut set));
        assert!(comp.resumed, "a slider above it, round {round}");
        assert_identical("a slider above it", &maps(&device, &queue, &set), &made_afresh(&device, &queue, &mut other, &quad, &set.layers.clone()));
    }
}

/// A hash of every map a lazy fill's composite makes, for each model and look, to run before and
/// after a change to lay.wgsl that is meant to make the same bytes (run with --ignored
/// --nocapture, and compare the lines).
#[test]
#[ignore]
fn hashes_of_what_lazy_fills_composite_to() {
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    let texture = material(&device, &queue);
    let hash = |bytes: &[u8]| bytes.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    for (name, quad) in models(&device) {
        for (what, look) in model_looks() {
            let (_, set) = model_pair(&device, &queue, &mut comp, &quad, &texture, look);
            let m = maps(&device, &queue, &set);
            eprintln!("HASH {name}, {what}: {:016x} {:016x} {:016x}", hash(&m.colour), hash(&m.mat), hash(&m.normal));
        }
    }
}

/// How long a whole composite of ten fills at 4K takes laid from settings and as pixels, round
/// the model and across the UVs (run with --ignored --nocapture; UMBER_COVER pulls the islands in).
#[test]
#[ignore]
fn ten_fills_whole_composite_time() {
    use crate::materials::{Material, Starter};
    let (device, queue) = gpu();
    let mut comp = Compositor::new(&device, &queue);
    // UMBER_MODEL=assets/practice/chest.glb times a real model, UMBER_MODEL=cube a cube; a sphere otherwise.
    let mut mesh = match std::env::var_os("UMBER_MODEL") {
        None => crate::mesh::sphere(96, 64),
        Some(p) if p == "cube" => crate::mesh::cube(),
        Some(p) => crate::mesh::load(std::path::Path::new(&p)).expect("a model"),
    };
    let cover: f32 = std::env::var("UMBER_COVER").ok().and_then(|c| c.parse().ok()).unwrap_or(1.0);
    for v in &mut mesh.vertices {
        v.uv = [0.5 + (v.uv[0] - 0.5) * cover, 0.5 + (v.uv[1] - 0.5) * cover];
    }
    let tile: f32 = std::env::var("UMBER_TILE").ok().and_then(|c| c.parse().ok()).unwrap_or(2.0);
    let model = Quad::of(&device, &mesh);
    let upload = |m: Material| GpuTexture::upload(&device, &queue, &crate::materials::pixels(Starter::new(m)));
    let shelf: Vec<GpuTexture> = [Material::Steel, Material::Rust, Material::Brass, Material::Cobblestone, Material::Grass].into_iter().map(upload).collect();
    let size: u32 = std::env::var("UMBER_SIZE").ok().and_then(|c| c.parse().ok()).unwrap_or(4096);
    for (name, projection) in [("surface", Projection::Surface), ("UV", Projection::Uv)] {
        for lazy in [false, true] {
            let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("t"), size);
            comp.set_islands(&device, &queue, &mut set, &model.vertices, &model.ids, &model.indices, &[0..model.count], model.long_z);
            set.layers = vec![base(Color32::from_rgb(90, 120, 60))];
            for k in 0..std::env::var("UMBER_FILLS").ok().and_then(|c| c.parse().ok()).unwrap_or(10) {
                let look = Look { projection, tile: tile + 0.05 * k as f32, opacity: 0.8, break_up: std::env::var_os("UMBER_NOBREAK").is_none(), ..PLAIN };
                let placed = placement(&shelf[if std::env::var_os("UMBER_STEEL").is_some() { 0 } else { k % shelf.len() }], &model, look);
                let layer = Layer::fill_lazy("fill", comp.lazy_fill(size, &set.surface), placed);
                if !lazy {
                    layer.pixels();
                }
                set.layers.push(layer);
            }
            comp.update(&device, &queue, &mut set);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let mut times = Vec::new();
            for round in 0..12 {
                set.touch();
                let started = std::time::Instant::now();
                comp.update(&device, &queue, &mut set);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                if round > 0 {
                    times.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            times.sort_by(|a, b| a.total_cmp(b));
            eprintln!("4K, ten {name} fills, {}: a whole composite takes {:.2} ms (best {:.2})", if lazy { "settings" } else { "pixels  " }, times[times.len() / 2], times[0]);
            // A stroke's end on a paint layer over them, touched from the bottom (as it was) and
            // from the layer painted (as end_stroke does now).
            set.layers.push(Layer::paint(&device, "paint", size));
            set.selected = set.layers.len() - 1;
            comp.update(&device, &queue, &mut set);
            for from in [false, true] {
                let mut times = Vec::new();
                for round in 0..12 {
                    set.paint_touch(set.selected);
                    comp.update(&device, &queue, &mut set);
                    if from { set.touch_from(set.selected) } else { set.touch() }
                    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                    let started = std::time::Instant::now();
                    comp.update(&device, &queue, &mut set);
                    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                    if round > 0 {
                        times.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                times.sort_by(|a, b| a.total_cmp(b));
                eprintln!("    a stroke's end on a paint layer over them, {}: {:.2} ms (best {:.2})", if from { "from the layer" } else { "from the bottom" }, times[times.len() / 2], times[0]);
            }
        }
    }
}

/// How a compute shader's write to an 8-bit and a half float storage texture rounds, which is not
/// how a render target does (see `how_render_targets_round`): anything that blends steps in
/// registers to make the bytes the accumulators would hold needs these (run with --ignored
/// --nocapture). On the RTX 4080 a half float is cut off, and 8 bits take the value cut to 12
/// bits, then the nearest level, the lower one where it is half way.
#[test]
#[ignore]
fn how_storage_writes_round() {
    let (device, queue) = gpu();
    for (format, bpp) in [(wgpu::TextureFormat::Rgba8Unorm, 4u32), (wgpu::TextureFormat::Rgba16Float, 8)] {
        let fmt = if bpp == 4 { "rgba8unorm" } else { "rgba16float" };
        // Values given by their bits, so these are the very floats the shader writes.
        let (lo, step) = if bpp == 4 { (0x3a000000u32, 0x1600u32) } else { (0x3e400000, 0x101) };
        let src = format!(
            "@group(0) @binding(0) var dst: texture_storage_2d<{fmt}, write>;
             @compute @workgroup_size(8, 8) fn main(@builtin(global_invocation_id) g: vec3<u32>) {{
                 let i = (g.y * 64u + g.x) * 4u;
                 let v = vec4<u32>(i, i + 1u, i + 2u, i + 3u) * {step}u + vec4<u32>({lo}u);
                 textureStore(dst, vec2<i32>(g.xy), min(bitcast<vec4<f32>>(v), vec4<f32>(1.0)));
             }}"
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: None, layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
        let target = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
        let view = target.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }] });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(8, 8, 1);
        }
        queue.submit([enc.finish()]);
        let (_, px) = read_level(&device, &queue, &target, 0, bpp);
        let cut16 = |v: f32| {
            let e = (((v.to_bits() >> 23) & 255) as i32 - 127).max(-14);
            let ulp = 2f32.powi(e - 10);
            (v / ulp).floor() * ulp
        };
        let (mut nearest, mut rule) = (0, 0);
        for i in 0..64 * 64 * 4u32 {
            let v = f32::from_bits(i * step + lo).min(1.0);
            if bpp == 4 {
                let got = px[i as usize];
                nearest += (got != (v * 255.0).round() as u8) as usize;
                rule += (got != (((v * 4096.0).floor() / 4096.0 * 255.0 - 0.5).ceil()) as u8) as usize;
            } else {
                let got = u16::from_le_bytes([px[2 * i as usize], px[2 * i as usize + 1]]);
                nearest += (got != half::f16::from_f32(v).to_bits()) as usize;
                rule += (got != half::f16::from_f32(cut16(v)).to_bits()) as usize;
            }
        }
        eprintln!("{fmt}: of {} values, {nearest} are not the nearest, {rule} not as the rule says", 64 * 64 * 4);
    }
}
