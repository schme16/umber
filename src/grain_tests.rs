//! A grained material (wood, brushed metal) keeps one grain direction across the model's edges.

use crate::brush::{BrushEngine, MeshDraw, Mode, Paint, Target, TexturePaint, View};
use crate::brush_texture::{Grain, GpuTexture, Pixels, Projection};
use crate::mesh::{Image, Vertex};
use crate::texset::tests::gpu;
use crate::texset::{read_level, PaintPixels};
use eframe::egui_wgpu::wgpu;
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use glam::{Mat4, Vec3};

const N: u32 = 512;

/// A texture that changes only across its rows, as streaks do: `across` rows of a smooth colour
/// cycle (so the grain runs along U), or the same turned on its side.
fn streaks(device: &wgpu::Device, queue: &wgpu::Queue, along_v: bool) -> GpuTexture {
    let w = 128u32;
    let mut rgba = Vec::new();
    for y in 0..w {
        for x in 0..w {
            let t = (if along_v { x } else { y }) as f32 / w as f32 * std::f32::consts::TAU;
            // A touch of fine noise along the streak, as real grain has.
            let n = ((x * 7 + y * 13) % 5) as f32;
            rgba.extend([(128.0 + 100.0 * t.sin() + n) as u8, (128.0 + 100.0 * t.cos()) as u8, 90, 255]);
        }
    }
    let flat = Image { width: w, height: w, rgba: [128u8, 128, 128, 255].repeat((w * w) as usize) };
    let px = Pixels { colour: Image { width: w, height: w, rgba }, height: flat, effects: None, rough_map: false, metal_map: false, found: Vec::new() };
    GpuTexture::upload(device, queue, &px)
}

#[test]
fn grain_is_found_from_which_way_a_picture_changes() {
    let (device, queue) = gpu();
    assert_eq!(streaks(&device, &queue, false).grain, Grain::AlongU);
    assert_eq!(streaks(&device, &queue, true).grain, Grain::AlongV);
    let noise: Vec<u8> = (0..128u32 * 128).flat_map(|i| {
        let (x, y) = (i % 128, i / 128);
        let h = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)).wrapping_mul(2246822519).wrapping_add(i) >> 24;
        let h = h as u8;
        [h, h / 2 + 60, 100, 255]
    }).collect();
    assert_eq!(Grain::of_rgba(&noise, 128, 128), Grain::None, "noise has no direction");
    let bricks: Vec<u8> = (0..128u32 * 128).flat_map(|i| {
        let (x, y) = (i % 128, i / 128);
        let mortar = x % 32 < 3 || y % 32 < 3;
        if mortar { [60, 60, 60, 255] } else { [180, 90, 70, 255] }
    }).collect();
    assert_eq!(Grain::of_rgba(&bricks, 128, 128), Grain::None, "bricks change about as much both ways");
    assert_eq!(Grain::of_rgba(&[128u8; 128 * 128 * 4], 128, 128), Grain::None, "flat has none");
}

/// A box's top and its front, side by side in the texture, as the seat of a chair and its front
/// edge are: the top faces up and the front faces +Z.
fn top_and_front(device: &wgpu::Device) -> (wgpu::Buffer, wgpu::Buffer) {
    let v = |pos: [f32; 3], normal: [f32; 3], uv: [f32; 2]| Vertex { pos, normal, uv, tangent: [1.0, 0.0, 0.0, 1.0] };
    let up = [0.0, 1.0, 0.0];
    let front = [0.0, 0.0, 1.0];
    let top = |x: f32, z: f32| v([x, 1.0, z], up, [(x + 1.0) / 4.0, (z + 1.0) / 2.0]);
    let face = |x: f32, y: f32| v([x, y, 1.0], front, [0.5 + (x + 1.0) / 4.0, 1.0 - y / 2.0 - 0.25]);
    let verts = [top(-1.0, -1.0), top(1.0, -1.0), top(1.0, 1.0), top(-1.0, 1.0), face(-1.0, 0.0), face(1.0, 0.0), face(1.0, 1.0), face(-1.0, 1.0)];
    let idx: [u32; 12] = [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7];
    let init = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
    (init(bytemuck::cast_slice(&verts), wgpu::BufferUsages::VERTEX), init(bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX))
}

/// The painted colour map of the top and front quads as the surface projection lays `texture`,
/// with a way to read the colour at a UV.
struct Laid {
    map: Vec<u8>,
}

impl Laid {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, texture: &GpuTexture, long_z: bool) -> Self {
        let (vb, ib) = top_and_front(device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..12], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z };
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view = View { view_proj: Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), eye, size: [256, 256], along: None, flat: false };
        let paint = Paint {
            mode: Mode::Fill,
            colour: [1.0; 3],
            material: [0.5, 0.0, 0.5],
            channels: [true, false, false, false],
            glow: None,
            alpha: None,
            coat: None,
            sheen: None,
            subsurface: None,
            aniso: None,
            transmission: None,
            hardness: 1.0,
            fill_opacity: 1.0,
            // One repeat across 2 model units.
            texture: Some(TexturePaint { projection: Projection::Surface, tile: 2.0, rotation: 0.0, offset: [0.0; 2], break_up: false }),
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
        let pixels = PaintPixels::new(device, N);
        let mut brush = BrushEngine::new(device, queue);
        brush.set_texture(texture);
        brush.begin(device, queue, Target::Layer(&pixels));
        brush.paint(device, queue, &mesh, &view, &paint, &[]);
        brush.end(device, queue);
        Laid { map: read_level(device, queue, &pixels.color, 0, 4).1 }
    }

    fn at(&self, u: f32, v: f32) -> [i32; 3] {
        let (x, y) = ((u * N as f32) as usize, (v * N as f32) as usize);
        let p = &self.map[(y * N as usize + x) * 4..];
        [p[0] as i32, p[1] as i32, p[2] as i32]
    }

    /// The colour on the top at `(x, z)`.
    fn top(&self, x: f32, z: f32) -> [i32; 3] {
        self.at((x + 1.0) / 4.0, (z + 1.0) / 2.0)
    }

    /// The colour on the front at `(x, y)`.
    fn front(&self, x: f32, y: f32) -> [i32; 3] {
        self.at(0.5 + (x + 1.0) / 4.0, 1.0 - y / 2.0 - 0.25)
    }
}

fn apart(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).max().unwrap_or(0)
}

#[test]
fn grain_carries_over_the_edge_from_the_top_onto_the_end_face() {
    let (device, queue) = gpu();
    let xs = [-0.8f32, -0.55, -0.3, 0.05, 0.3, 0.55, 0.8];
    // Streaks along U: the top's run front to back (the model is longer that way, as a chair seat's
    // chair is), so on the front, which ends them, they must go on down it, at the same places across.
    let texture = streaks(&device, &queue, false);
    assert_eq!(texture.grain, Grain::AlongU);
    let laid = Laid::new(&device, &queue, &texture, true);
    let off = xs.iter().map(|&x| apart(laid.top(x, 0.0), laid.front(x, 0.5))).max().unwrap();
    assert!(off <= 6, "the front's streaks line up with the top's: off by {off}");
    // Without the grain known, the front's streaks ran across: the bug.
    let was = Laid::new(&device, &queue, &GpuTexture { grain: Grain::None, ..texture.clone() }, true);
    let off = xs.iter().map(|&x| apart(was.top(x, 0.0), was.front(x, 0.5))).max().unwrap();
    assert!(off > 40, "they turned at the edge: {off}");

    // Streaks along V run across the top (the other way), parallel to the front edge: on the front
    // they must run across it too, the same colour all along a line, changing at the pace they do on the top.
    let texture = streaks(&device, &queue, true);
    assert_eq!(texture.grain, Grain::AlongV);
    let laid = Laid::new(&device, &queue, &texture, true);
    let along_front = xs.windows(2).map(|w| apart(laid.front(w[0], 0.5), laid.front(w[1], 0.5))).max().unwrap();
    assert!(along_front <= 6, "the streaks run along the front: {along_front}");
    // One step of 0.2 across the top, and the same step down the front.
    let (top, front) = (apart(laid.top(0.0, 0.0), laid.top(0.0, 0.2)), apart(laid.front(0.0, 0.5), laid.front(0.0, 0.3)));
    assert!(top > 8 && (top - front).abs() <= 8, "the same scale on both: {top} and {front}");
    let was = Laid::new(&device, &queue, &GpuTexture { grain: Grain::None, ..texture.clone() }, true);
    let across = xs.windows(2).map(|w| apart(was.front(w[0], 0.5), was.front(w[1], 0.5))).max().unwrap();
    assert!(across > 40, "they turned at the edge: {across}");
}

#[test]
fn a_texture_without_a_grain_is_laid_as_it_always_was() {
    let (device, queue) = gpu();
    let texture = streaks(&device, &queue, false);
    let plain = GpuTexture { grain: Grain::None, ..texture.clone() };
    // The front's streaks run across in the old projection: the same colour all the way across it.
    let laid = Laid::new(&device, &queue, &plain, true);
    let across = [-0.8f32, -0.3, 0.3, 0.8].windows(2).map(|w| apart(laid.front(w[0], 0.5), laid.front(w[1], 0.5))).max().unwrap();
    assert!(across <= 6, "{across}");
}

/// Which starter materials count as grained (run with --ignored --nocapture).
#[test]
#[ignore]
fn which_starters_are_grained() {
    for m in crate::materials::Material::ALL {
        let px = crate::starters::aged(m.into()).render(256);
        eprintln!("{:<14} {:?}", m.name(), Grain::of_rgba(&px.colour.rgba, px.colour.width, px.colour.height));
    }
}
