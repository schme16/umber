//! UDIM tiles of one material across a border: selections, masks, joining tiles whose layers
//! differ, and editing a path or decal that lies over a border. The model is a flat strip of two
//! squares side by side, "Body 1001" on the left and "Body 1002" on the right, that meet along the
//! line down the middle, each with the whole of its own texture.

use std::rc::Rc;

use crate::brush::{BrushEngine, Dab, MeshDraw, Mode, Paint, StrokeSlot, Target, View};
use crate::lay_tests::plain_paint;
use crate::mesh::{Material, Mesh, Submesh, Vertex};
use crate::selection::{self, Selection};
use crate::texset::tests::gpu;
use crate::texset::{self, Compositor, Layer, Mask, PaintPixels, TextureSet};
use crate::tiles;
use eframe::egui_wgpu::wgpu;
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use glam::{Mat4, Vec3};

const N: u32 = 256;

/// The two squares, as buffers to paint through and as a mesh to find where they meet.
struct Strip {
    mesh: Mesh,
    vertices: [wgpu::Buffer; 2],
    indices: [wgpu::Buffer; 2],
    view: View,
}

impl Strip {
    fn new(device: &wgpu::Device) -> Self {
        // Tile 0 is x from -1 to 0, tile 1 is x from 0 to 1; each has its own texture, 0 to 1.
        let corner = |x: f32, y: f32, tile: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [x + 1.0 - tile, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let square = |tile: f32| vec![corner(-1.0 + tile, -1.0, tile), corner(tile, -1.0, tile), corner(tile, 1.0, tile), corner(-1.0 + tile, 1.0, tile)];
        let (a, b) = (square(0.0), square(1.0));
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let init = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        let mut vertices = a.clone();
        vertices.extend(b.clone());
        let mut indices = idx.to_vec();
        indices.extend(idx.iter().map(|i| i + 4));
        let mut mesh = Mesh::test_mesh(vertices, indices);
        mesh.materials = vec![Material::named("Body 1001"), Material::named("Body 1002")];
        mesh.submeshes = vec![Submesh { material: 0, index_start: 0, index_count: 6 }, Submesh { material: 1, index_start: 6, index_count: 6 }];
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view_proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        Strip {
            mesh,
            vertices: [init(bytemuck::cast_slice(&a), wgpu::BufferUsages::VERTEX), init(bytemuck::cast_slice(&b), wgpu::BufferUsages::VERTEX)],
            indices: [init(bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX), init(bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX)],
            view: View { view_proj, eye, size: [N, N], along: None, flat: false },
        }
    }

    fn draw(&self, tile: usize) -> MeshDraw<'_> {
        MeshDraw { vertices: &self.vertices[tile], indices: &self.indices[tile], ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false }
    }
}

/// Two joined tiles with a paint layer each.
fn tile_sets(device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<TextureSet> {
    let comp = Compositor::new(device, queue);
    let mut sets: Vec<TextureSet> = ["Body 1001", "Body 1002"]
        .iter()
        .map(|n| {
            let mut s = comp.new_set(device, queue, &Material::named(*n), N);
            s.layers.push(Layer::paint(device, "Paint", N));
            s.selected = 1;
            s.committed = s.layers.clone();
            s
        })
        .collect();
    sets.iter_mut().for_each(|s| s.joined = true);
    tiles::relink(&mut sets, &[0, 1]);
    sets
}

fn dab(x: f32, y: f32, radius: f32, squash: f32) -> Dab {
    Dab { center: [x, y], axis: [1.0, 0.0], radius, squash, strength: 1.0, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] }
}

fn red() -> Paint {
    Paint { mode: Mode::Paint, colour: [1.0, 0.0, 0.0], hardness: 1.0, ..plain_paint() }
}

/// The alpha of the paint at (u, v) of `layer`, in 0 to 1 of its tile.
fn alpha(device: &wgpu::Device, queue: &wgpu::Queue, layer: &Layer, u: f32, v: f32) -> u8 {
    texset::read_texel(device, queue, &layer.pixels().expect("paint").color, (u * N as f32) as u32, (v * N as f32) as u32, 4)[3]
}

/// A stroke of `dabs` over the paint layer of each tile in turn, the first on the engine itself and
/// the rest in slots of their own, as a stroke over a border goes, each inside its tile's part of
/// the selection (if there is one).
fn stroke(device: &wgpu::Device, queue: &wgpu::Queue, engine: &mut BrushEngine, strip: &Strip, sets: &[TextureSet], dabs: &[Dab]) {
    stroke_of(device, queue, engine, strip, sets, dabs, 1);
}

/// [`stroke`] with the dabs laid `frames` times over, as a stroke is over its frames.
fn stroke_of(device: &wgpu::Device, queue: &wgpu::Queue, engine: &mut BrushEngine, strip: &Strip, sets: &[TextureSet], dabs: &[Dab], frames: usize) {
    let paint = red();
    let target = |s: usize| sets[s].selected_layer().and_then(|l| l.pixels().cloned()).expect("paint layer");
    let pixels: Vec<Rc<PaintPixels>> = (0..sets.len()).map(target).collect();
    let mut slots: Vec<StrokeSlot> = (1..sets.len()).map(|_| StrokeSlot::new(device)).collect();
    let select = |engine: &mut BrushEngine, s: usize| match tiles::reach(sets, s) {
        tiles::Reach::Everywhere => engine.set_selection(None),
        tiles::Reach::Only(x) => engine.set_selection(Some(x.mask.view())),
        tiles::Reach::Nothing => unreachable!("every tile has its part"),
    };
    select(engine, 0);
    engine.begin(device, queue, Target::Layer(&pixels[0]));
    for (k, slot) in slots.iter_mut().enumerate() {
        engine.swap_slot(slot);
        select(engine, k + 1);
        engine.begin(device, queue, Target::Layer(&pixels[k + 1]));
        engine.swap_slot(slot);
    }
    for _ in 0..frames {
        engine.paint(device, queue, &strip.draw(0), &strip.view, &paint, dabs);
        for (k, slot) in slots.iter_mut().enumerate() {
            engine.swap_slot(slot);
            engine.paint(device, queue, &strip.draw(k + 1), &strip.view, &paint, dabs);
            engine.swap_slot(slot);
        }
    }
    engine.end(device, queue);
    for slot in &mut slots {
        engine.swap_slot(slot);
        engine.end(device, queue);
        engine.swap_slot(slot);
    }
}

/// The part of a pick in each tile, given what the view shows: a rectangle over the middle of the strip.
fn marquee(device: &wgpu::Device, queue: &wgpu::Queue, engine: &mut BrushEngine, strip: &Strip, w: f32, h: f32) -> Vec<(usize, Vec<u8>)> {
    let d = dab(N as f32 * 0.5, N as f32 * 0.5, h * 0.5, w / h);
    selection::shapes_under(engine, device, queue, &strip.view, &[d], true, (0..2).map(|i| (i, N, strip.draw(i))))
}

fn at(shape: &[u8], u: f32, v: f32) -> u8 {
    shape[(v * N as f32) as usize * N as usize + (u * N as f32) as usize]
}

/// A marquee over the line where two tiles meet selects in both, each its own side of it.
#[test]
fn a_marquee_over_a_tile_border_selects_in_both_tiles() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let mut engine = BrushEngine::new(&device, &queue);
    let shapes = marquee(&device, &queue, &mut engine, &strip, 60.0, 100.0);
    assert_eq!(shapes.len(), 2, "every tile has its part of the pick");
    let (left, right) = (&shapes[0].1, &shapes[1].1);
    assert!(at(left, 0.95, 0.5) > 200 && at(right, 0.05, 0.5) > 200, "both sides of the border are in it");
    assert!(at(left, 0.2, 0.5) < 20 && at(right, 0.8, 0.5) < 20, "and not far from it");
    assert!(at(left, 0.95, 0.02) < 20 && at(right, 0.05, 0.02) < 20, "or above it");
}

/// A lasso (a polygon closed over the line) is the same pick: its strips cross the border.
#[test]
fn a_lasso_over_a_tile_border_selects_in_both_tiles() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let mut engine = BrushEngine::new(&device, &queue);
    let n = N as f32;
    let corners = [[n * 0.35, n * 0.3], [n * 0.65, n * 0.3], [n * 0.5, n * 0.7]];
    let step = 2.0;
    let dabs: Vec<Dab> = selection::polygon_spans(&corners, step).into_iter().map(|s| dab((s.x0 + s.x1) * 0.5, s.y, step, (s.x1 - s.x0) / (step * 2.0))).collect();
    let shapes = selection::shapes_under(&mut engine, &device, &queue, &strip.view, &dabs, true, (0..2).map(|i| (i, N, strip.draw(i))));
    let (left, right) = (&shapes[0].1, &shapes[1].1);
    assert!(at(left, 0.97, 0.45) > 200 && at(right, 0.03, 0.45) > 200, "the lasso holds both sides of the line");
    assert!(at(left, 0.5, 0.45) < 20 && at(right, 0.5, 0.45) < 20);
}

/// A selection the pick made in both tiles keeps a stroke over the border inside it, in both.
#[test]
fn a_stroke_inside_a_selection_over_a_border_paints_both_tiles() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let mut engine = BrushEngine::new(&device, &queue);
    let mut sets = tile_sets(&device, &queue);
    for (i, bytes) in marquee(&device, &queue, &mut engine, &strip, 60.0, 100.0) {
        sets[i].selection = Some(Selection::upload(&device, &queue, bytes));
    }
    assert!(matches!(tiles::reach(&sets, 1), tiles::Reach::Only(_)));
    // A wide dab over the border, much wider than the selection.
    stroke(&device, &queue, &mut engine, &strip, &sets, &[dab(N as f32 * 0.5, N as f32 * 0.5, 90.0, 1.0)]);
    let (a, b) = (&sets[0].layers[1], &sets[1].layers[1]);
    assert!(alpha(&device, &queue, a, 0.95, 0.5) > 200, "painted in the left tile, inside the selection");
    assert!(alpha(&device, &queue, b, 0.05, 0.5) > 200, "and in the right one");
    assert_eq!(alpha(&device, &queue, a, 0.7, 0.5), 0, "left alone in the left tile outside it");
    assert_eq!(alpha(&device, &queue, b, 0.3, 0.5), 0, "and in the right one");
    // A tile holding none of the selection is out of reach, with something selected in the other.
    sets[1].selection = None;
    assert!(matches!(tiles::reach(&sets, 1), tiles::Reach::Nothing));
    sets[0].selection = None;
    assert!(matches!(tiles::reach(&sets, 1), tiles::Reach::Everywhere));
}

/// What a stroke over a border inside a selection costs: no more than about two strokes in one tile.
#[test]
fn a_stroke_in_a_selection_over_a_border_costs_about_two_strokes_in_one_tile() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let mut engine = BrushEngine::new(&device, &queue);
    let mut sets = tile_sets(&device, &queue);
    for (i, bytes) in marquee(&device, &queue, &mut engine, &strip, 120.0, 160.0) {
        sets[i].selection = Some(Selection::upload(&device, &queue, bytes));
    }
    let dabs: Vec<Dab> = (0..8).map(|k| dab(60.0 + k as f32 * 20.0, 128.0, 18.0, 1.0)).collect();
    let time = |sets: &[TextureSet], engine: &mut BrushEngine| {
        let mut best = f64::MAX;
        for _ in 0..4 {
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let started = std::time::Instant::now();
            for _ in 0..4 {
                stroke_of(&device, &queue, engine, &strip, sets, &dabs, 30);
            }
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            best = best.min(started.elapsed().as_secs_f64());
        }
        best
    };
    let one = time(&sets[..1], &mut engine);
    let both = time(&sets, &mut engine);
    eprintln!("4 strokes of 30 frames in a selection: one tile {:.1} ms, across the border {:.1} ms ({:.2}x)", one * 1e3, both * 1e3, both / one);
    assert!(both < one * 2.6, "{:.1} ms against {:.1} ms for one tile", both * 1e3, one * 1e3);
    // And the selection itself adds little to a stroke over the border.
    sets.iter_mut().for_each(|s| s.selection = None);
    let unselected = time(&sets, &mut engine);
    eprintln!("without a selection {:.1} ms", unselected * 1e3);
    assert!(both < unselected * 1.6, "{:.1} ms against {:.1} ms with no selection", both * 1e3, unselected * 1e3);
}

fn solid(colour: [u8; 3]) -> Vec<u8> {
    (0..N * N).flat_map(|_| [colour[0], colour[1], colour[2], 255]).collect()
}

/// A wand pick carries into the next tile where the colour does, and stops where it doesn't.
#[test]
fn the_wand_carries_over_a_tile_border_where_the_colour_does() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let sets = tile_sets(&device, &queue);
    let n = N as usize;
    // The left tile is red all over. In the right one the half by the border is red, the far half blue,
    // and a red patch sits by itself in the far corner.
    let mut right = solid([200, 30, 30]);
    for y in 0..n {
        for x in n / 2..n {
            right[(y * n + x) * 4..(y * n + x) * 4 + 3].copy_from_slice(&[30, 30, 200]);
        }
    }
    for y in 0..8 {
        for x in n - 8..n {
            right[(y * n + x) * 4..(y * n + x) * 4 + 3].copy_from_slice(&[200, 30, 30]);
        }
    }
    let colours = vec![solid([200, 30, 30]), right.clone()];
    let pick = |contiguous: bool, colours: &[Vec<u8>]| tiles::like(Some(&strip.mesh), &sets, colours, 0, &[n * n / 2 + n / 2], [200, 30, 30], 0.9, contiguous);
    let shapes = pick(true, &colours);
    let (a, b) = (&shapes[0].1, &shapes[1].1);
    assert!(at(a, 0.5, 0.5) > 200);
    assert!(at(b, 0.1, 0.5) > 200 && at(b, 0.4, 0.9) > 200, "the red beside the border is picked in the next tile");
    assert!(at(b, 0.8, 0.5) < 20, "its blue half is not");
    assert!(at(b, 0.99, 0.01) < 20, "nor a red patch that is not joined to it");
    // With Contiguous off the colour is found anywhere, in every tile.
    let all = pick(false, &colours);
    assert!(at(&all[1].1, 0.99, 0.01) > 200 && at(&all[1].1, 0.8, 0.5) < 20);
    // Blue against the border: nothing carries over.
    let mut blue_edge = right;
    for y in 0..n {
        blue_edge[y * n * 4..y * n * 4 + 3].copy_from_slice(&[30, 30, 200]);
    }
    let stopped = pick(true, &[solid([200, 30, 30]), blue_edge]);
    assert!(stopped[1].1.iter().all(|&v| v < 20), "a different colour at the border stops it");
    // A tile of another material is left out.
    let mut apart = tile_sets(&device, &queue);
    apart[1].joined = false;
    let alone = tiles::like(Some(&strip.mesh), &apart, &colours, 0, &[n * n / 2], [200, 30, 30], 0.9, true);
    assert_eq!(alone.len(), 1, "tiles that aren't joined are left alone");
}

/// A mask made from a selection is made in every tile, each from its own part of it.
#[test]
fn a_mask_from_a_selection_is_made_in_every_tile() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let mut engine = BrushEngine::new(&device, &queue);
    let mut sets = tile_sets(&device, &queue);
    for (i, bytes) in marquee(&device, &queue, &mut engine, &strip, 60.0, 100.0) {
        sets[i].selection = Some(Selection::upload(&device, &queue, bytes));
    }
    assert!(tiles::mask_from_selection(&mut sets, 0, &device, &queue));
    let grey = |s: usize, u: f32, v: f32| {
        let mask = sets[s].layers[1].mask.as_ref().expect("a mask");
        let (_, px) = texset::read_level(&device, &queue, &mask.texture, 0, 1);
        px[(v * N as f32) as usize * N as usize + (u * N as f32) as usize]
    };
    assert!(grey(0, 0.95, 0.5) > 200 && grey(1, 0.05, 0.5) > 200, "shown where the selection is, in both tiles");
    assert!(grey(0, 0.2, 0.5) < 20 && grey(1, 0.8, 0.5) < 20, "and hidden elsewhere");
    // No selection: nothing to make a mask from.
    sets.iter_mut().for_each(|s| s.selection = None);
    assert!(!tiles::mask_from_selection(&mut sets, 0, &device, &queue));
}

/// A smart mask a tile did not have starts as the recipe makes it from that tile's own bakes, not white.
#[test]
fn a_new_smart_mask_starts_the_same_in_every_tile() {
    use crate::bake::MaskFrom;
    use crate::smart_mask::{MaskRecipe, SmartMask};
    let (device, queue) = gpu();
    let mut sets = tile_sets(&device, &queue);
    let ao_view = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::R8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default());
    let n = N as usize;
    // Low down all over the left tile, high up all over the right one.
    let bakes = |up: u8| {
        Rc::new(crate::bake::Bakes { size: N, ao: vec![128; n * n], curvature: vec![128; n * n], thickness: vec![128; n * n], normal: vec![128; n * n * 3], ao_view: ao_view.clone(), ids: vec![0; n * n], up: vec![up; n * n], high: None })
    };
    sets[0].bakes = Some(bakes(0));
    sets[1].bakes = Some(bakes(255));
    let recipe = MaskRecipe::new(MaskFrom::LowDown);
    let made = recipe.evaluate(&sets[0].bakes.as_ref().unwrap().inputs());
    sets[0].layers[1].mask = Some(Rc::new(Mask::upload_grey(&device, &queue, N, &made)));
    sets[0].layers[1].smart = Some(SmartMask { recipe, last: Some(Rc::new(made)) });
    tiles::mirror(&mut sets, 0, &device, &queue);
    let grey = |s: usize| texset::read_level(&device, &queue, &sets[s].layers[1].mask.as_ref().expect("a mask").texture, 0, 1).1[n * n / 2];
    assert!(grey(0) > 240, "the recipe shows the layer low down: {}", grey(0));
    assert!(grey(1) < 15, "the other tile's own bake says it is high up, so the mask hides: {}", grey(1));
    assert!(sets[1].layers[1].smart.is_some());
    // A plain mask is the same in every tile too: white.
    sets[0].layers[0].mask = Some(Rc::new(Mask::white(&device, &queue, N)));
    tiles::mirror(&mut sets, 0, &device, &queue);
    assert!(sets[1].layers[0].mask.is_some());
}

/// A mask from a colour ID picks that part in every tile that has it.
#[test]
fn a_mask_from_a_colour_id_is_made_in_every_tile() {
    let (device, queue) = gpu();
    let mut sets = tile_sets(&device, &queue);
    let ao_view = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::R8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default());
    let n = N as usize;
    for (s, set) in sets.iter_mut().enumerate() {
        // Part 3 is the top half in the left tile and the bottom half in the right.
        let ids = (0..n * n).map(|i| if (i / n < n / 2) == (s == 0) { 3 } else { 4 }).collect();
        set.bakes = Some(Rc::new(crate::bake::Bakes { size: N, ao: vec![128; n * n], curvature: vec![128; n * n], thickness: vec![128; n * n], normal: vec![128; n * n * 3], ao_view: ao_view.clone(), ids, up: vec![0; n * n], high: None }));
    }
    tiles::mask_from_id(&mut sets, 0, 3, &device, &queue);
    let grey = |s: usize, y: usize| texset::read_level(&device, &queue, &sets[s].layers[1].mask.as_ref().expect("a mask").texture, 0, 1).1[y * n + 10];
    assert!(grey(0, 10) > 240 && grey(0, n - 10) < 15, "the top half in the left tile");
    assert!(grey(1, 10) < 15 && grey(1, n - 10) > 240, "the bottom half in the right one, from its own bake");
}

/// Old tiles with different layers join as they are: the layers they share become one, each lacks
/// the ones only the other has (empty), and every tile keeps its paint.
#[test]
fn tiles_with_different_layers_join_with_empty_layers_for_the_gaps() {
    let (device, queue) = gpu();
    let comp = Compositor::new(&device, &queue);
    let mut sets: Vec<TextureSet> = ["Body 1001", "Body 1002"].iter().map(|n| comp.new_set(&device, &queue, &Material::named(*n), N)).collect();
    let paint = |name: &str| Layer::paint(&device, name, N);
    sets[0].layers.extend([paint("Paint"), paint("Dirt")]);
    sets[1].layers.extend([paint("Paint"), paint("Rust")]);
    // Marks of their own in the tiles' own layers.
    let mark = |l: &Layer| texset::write_full(&queue, &l.pixels().unwrap().color, &vec![200u8; (N * N * 4) as usize], 4);
    mark(&sets[0].layers[2]);
    mark(&sets[1].layers[2]);
    assert!(!tiles::stacks_match(&sets, &[0, 1]));
    let given = tiles::join_gaps(&mut sets, &[0, 1], &device, &queue);
    let names = |s: usize| sets[s].layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(0), ["Base material", "Paint", "Rust", "Dirt"]);
    assert_eq!(names(1), names(0), "one stack in both");
    assert_eq!(sets[0].layers.iter().map(|l| l.uid).collect::<Vec<_>>(), sets[1].layers.iter().map(|l| l.uid).collect::<Vec<_>>(), "the same layers, twin for twin");
    assert!(sets.iter().all(|s| s.joined) && tiles::group(&sets, 0) == vec![0, 1]);
    assert_eq!(given.iter().map(|(s, n)| (*s, n.clone())).collect::<Vec<_>>(), vec![(0, vec!["Rust".to_owned()]), (1, vec!["Dirt".to_owned()])]);
    assert_eq!(alpha(&device, &queue, &sets[0].layers[3], 0.01, 0.01), 200, "1001's Dirt keeps its paint");
    assert_eq!(alpha(&device, &queue, &sets[1].layers[2], 0.01, 0.01), 200, "1002's Rust keeps its paint");
    assert_eq!(alpha(&device, &queue, &sets[0].layers[2], 0.01, 0.01), 0, "the Rust 1001 was given is empty");
    assert_eq!(alpha(&device, &queue, &sets[1].layers[3], 0.01, 0.01), 0, "so is the Dirt 1002 was given");
    assert_eq!(alpha(&device, &queue, &sets[0].layers[1], 0.01, 0.01), 0, "the shared Paint is each tile's own: nothing in 1001");
    // Nothing is left to do once they are, and the stack is recorded as it is.
    assert!(tiles::changed(&sets, 0).is_empty());
    assert!(tiles::joinable(&sets).is_empty());
}

fn path_object() -> crate::path_tool::PathObject {
    use crate::path_tool::{Path, PathObject, Profile, Space};
    PathObject { path: Path::new(Space::Model), profile: Profile { taper_in: 0.0, taper_out: 0.0, press_in: 1.0, press_out: 1.0 }, seed: 1, brush: Default::default(), colour: [255, 0, 0], width: 0.1, decal: None }
}

/// Editing a path on joined tiles clears its layer in every tile, so laying it again over the
/// border paints all of them afresh; giving the edit up puts back what each held.
#[test]
fn editing_a_path_over_a_tile_border_clears_and_relays_every_tile() {
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let mut engine = BrushEngine::new(&device, &queue);
    let mut sets = tile_sets(&device, &queue);
    // The path as it was laid: over the border, on the paint layer of each tile, kept in each.
    stroke(&device, &queue, &mut engine, &strip, &sets, &[dab(N as f32 * 0.5, 100.0, 20.0, 1.0)]);
    let uid = sets[0].layers[1].uid;
    sets[0].layers[1].path = Some(path_object());
    tiles::mirror(&mut sets, 0, &device, &queue);
    assert!(sets[1].layers[1].path.is_some(), "the other tile's layer is a path layer too");
    assert!(alpha(&device, &queue, &sets[0].layers[1], 0.95, 100.0 / N as f32) > 200 && alpha(&device, &queue, &sets[1].layers[1], 0.05, 100.0 / N as f32) > 200);

    // Edit path: the layer is clear in both tiles, and no longer a path in either.
    let object = sets[0].layers[1].path.take().expect("kept");
    let old_a = sets[0].layers[1].pixels().cloned().unwrap();
    sets[0].layers[1].set_pixels(Some(Rc::new(PaintPixels::new(&device, N))));
    let olds = tiles::clear_twins(&mut sets, 0, uid, &device, true, true);
    tiles::mirror(&mut sets, 0, &device, &queue);
    assert_eq!(olds.len(), 1);
    assert!(sets.iter().all(|s| s.layers[1].path.is_none()), "being edited, it is not a path in either tile");
    assert_eq!(alpha(&device, &queue, &sets[1].layers[1], 0.05, 100.0 / N as f32), 0, "the old paint is out of the other tile");

    // Laid again somewhere else, still over the border: both tiles take it.
    stroke(&device, &queue, &mut engine, &strip, &sets, &[dab(N as f32 * 0.5, 180.0, 20.0, 1.0)]);
    assert!(alpha(&device, &queue, &sets[0].layers[1], 0.95, 180.0 / N as f32) > 200 && alpha(&device, &queue, &sets[1].layers[1], 0.05, 180.0 / N as f32) > 200);
    assert_eq!(alpha(&device, &queue, &sets[0].layers[1], 0.95, 100.0 / N as f32), 0, "where it was is clear");
    // Set down: it is a path again in both.
    sets[0].layers[1].path = Some(object.clone());
    tiles::mirror(&mut sets, 0, &device, &queue);
    assert!(sets[1].layers[1].path.is_some());

    // Esc instead: each tile has what it had.
    sets[0].layers[1].set_pixels(Some(old_a));
    tiles::restore_twins(&mut sets, olds, uid, Some(&object));
    assert!(alpha(&device, &queue, &sets[0].layers[1], 0.95, 100.0 / N as f32) > 200 && alpha(&device, &queue, &sets[1].layers[1], 0.05, 100.0 / N as f32) > 200, "back as it was in both tiles");
    assert_eq!(alpha(&device, &queue, &sets[1].layers[1], 0.05, 180.0 / N as f32), 0);
}

/// A decal across a tile border, edited: moved, it is laid again in both tiles from clear ones; given
/// up, the old picture comes back in both.
#[test]
fn editing_a_decal_over_a_tile_border_moves_it_in_both_tiles() {
    use crate::decal::Placed;
    let (device, queue) = gpu();
    let strip = Strip::new(&device);
    let sets_texture = {
        let w = 8u32;
        let rgba: Vec<u8> = (0..w * w).flat_map(|_| [220, 40, 40, 255]).collect();
        let img = |rgba: Vec<u8>| crate::mesh::Image { width: w, height: w, rgba };
        crate::brush_texture::GpuTexture::upload(&device, &queue, &crate::brush_texture::Pixels { colour: img(rgba.clone()), height: img(rgba), effects: None, rough_map: false, metal_map: false, found: Vec::new() })
    };
    let mut engine = BrushEngine::new(&device, &queue);
    engine.set_decal(&sets_texture);
    let mut sets = tile_sets(&device, &queue);
    let place = |x: f32| Placed { at: Vec3::new(x, 0.0, 0.0), normal: Vec3::Z, up: Vec3::Y, turn: 0.0, size: 0.8, aspect: 1.0 };
    // Lay a decal at `x` on the paint layer of each tile (the first on the engine, the other in a slot).
    let lay = |engine: &mut BrushEngine, sets: &[TextureSet], x: f32| {
        let paint = Paint { mode: Mode::Paint, decal: true, hardness: 1.0, ..plain_paint() };
        let view = place(x).view(2.0);
        let mut slot = StrokeSlot::new(&device);
        let px = |s: usize| sets[s].layers[1].pixels().cloned().unwrap();
        engine.set_selection(None);
        engine.begin(&device, &queue, Target::Layer(&px(0)));
        engine.swap_slot(&mut slot);
        engine.begin(&device, &queue, Target::Layer(&px(1)));
        engine.swap_slot(&mut slot);
        engine.paint(&device, &queue, &strip.draw(0), &view, &paint, &[Placed::dab(1.0)]);
        engine.swap_slot(&mut slot);
        engine.paint(&device, &queue, &strip.draw(1), &view, &paint, &[Placed::dab(1.0)]);
        engine.swap_slot(&mut slot);
        engine.end(&device, &queue);
        engine.swap_slot(&mut slot);
        engine.end(&device, &queue);
        engine.swap_slot(&mut slot);
    };
    lay(&mut engine, &sets, 0.0);
    // x from -0.4 to 0.4: the right of the left tile (u from 0.7) and the left of the right one (u to 0.4).
    assert!(alpha(&device, &queue, &sets[0].layers[1], 0.85, 0.5) > 200 && alpha(&device, &queue, &sets[1].layers[1], 0.2, 0.5) > 200, "the decal is in both tiles");
    assert_eq!(alpha(&device, &queue, &sets[0].layers[1], 0.5, 0.5), 0);
    // Edit it: the layer is cleared in both tiles (the old paint is kept aside), and the decal laid at its new place.
    let uid = sets[0].layers[1].uid;
    let old_a = sets[0].layers[1].pixels().cloned().unwrap();
    sets[0].layers[1].set_pixels(Some(Rc::new(PaintPixels::new(&device, N))));
    let olds = tiles::clear_twins(&mut sets, 0, uid, &device, true, false);
    lay(&mut engine, &sets, 0.5);
    // x from 0.1 to 0.9: nothing in the left tile now, the right tile from u of 0.1 to 0.9.
    assert_eq!(alpha(&device, &queue, &sets[0].layers[1], 0.85, 0.5), 0, "gone from where it was in the left tile");
    assert!(alpha(&device, &queue, &sets[1].layers[1], 0.7, 0.5) > 200, "and where it is now in the right one");
    assert_eq!(alpha(&device, &queue, &sets[1].layers[1], 0.05, 0.5), 0, "with none of the old one left there");
    // Esc: both tiles are as they were.
    sets[0].layers[1].set_pixels(Some(old_a));
    tiles::restore_twins(&mut sets, olds, uid, None);
    assert!(alpha(&device, &queue, &sets[0].layers[1], 0.85, 0.5) > 200 && alpha(&device, &queue, &sets[1].layers[1], 0.2, 0.5) > 200);
    assert_eq!(alpha(&device, &queue, &sets[1].layers[1], 0.7, 0.5), 0);
}

/// The UV workspace lays a material's tiles side by side: each point is where its tile lies, a move
/// or scale in that layout carries islands across tiles together, and every point lands back as UVs
/// in its own tile.
#[test]
fn the_uv_layout_of_joined_tiles_is_edited_together() {
    use crate::uv_edit::{Element, Topology, Xform};
    use glam::Vec2;
    let (device, _) = gpu();
    let strip = Strip::new(&device);
    let mesh = &strip.mesh;
    // The right tile starts one square on, as 1002 does; the left is 1001.
    let origins: Vec<Vec2> = (0..8).map(|v| if v < 4 { Vec2::ZERO } else { Vec2::X }).collect();
    let topo = Topology::new_tiled(mesh, &mesh.uv_islands(), &origins);
    let alone = Topology::new(mesh, &mesh.uv_islands());
    let far = topo.point_of[6]; // the right tile's far top corner: u 1, v 0 in its own square
    assert_eq!(topo.uv(mesh, far), Vec2::new(1.0, 0.0));
    assert_eq!(topo.layout(mesh, far), Vec2::new(2.0, 0.0), "laid out where tile 1002 is");
    assert_eq!(alone.layout(mesh, alone.point_of[6]), Vec2::new(1.0, 0.0), "with no tiles it is where it was");
    // A point by the layout: near (2, 0) it is the right tile's corner, not anything in the left.
    let active = vec![true; 4];
    assert_eq!(topo.point_near(mesh, &active, Vec2::new(1.98, 0.02), 0.05), Some(Element::Point(6)));
    assert!(matches!(topo.point_near(mesh, &active, Vec2::new(0.0, 0.0), 0.05), Some(Element::Point(v)) if v < 4));
    // Everything picked, moved over and scaled about the middle of the layout.
    let everything: std::collections::BTreeSet<u32> = (0..topo.point_count() as u32).collect();
    let weights = topo.weights(mesh, &everything, 0.0);
    let (lo, hi) = crate::uv_edit::bounds(&everything.iter().map(|&p| topo.layout(mesh, p)).collect::<Vec<_>>());
    assert_eq!((lo, hi), (Vec2::new(0.0, 0.0), Vec2::new(2.0, 1.0)), "one box round both tiles");
    let shift = Xform { shift: Vec2::new(0.25, 0.0), ..Xform::default() };
    for (p, to) in topo.moved(mesh, &weights, &shift, None) {
        assert!((to - topo.uv(mesh, p) - Vec2::new(0.25, 0.0)).length() < 1e-6, "each tile's UVs move by the same");
    }
    let grow = Xform { pivot: Vec2::new(1.0, 0.0), scale: Vec2::splat(2.0), ..Xform::default() };
    let moved: std::collections::HashMap<u32, Vec2> = topo.moved(mesh, &weights, &grow, None).into_iter().collect();
    // The left tile's left edge (layout 0) goes to -1, the shared line stays at 1, the far edge (2) goes to 3, which is 2 in its own square.
    assert!((moved[&topo.point_of[0]].x + 1.0).abs() < 1e-6, "{:?}", moved[&topo.point_of[0]]);
    assert!((moved[&topo.point_of[1]].x - 1.0).abs() < 1e-6, "the left tile's right edge stays on the line");
    assert!(moved[&topo.point_of[4]].x.abs() < 1e-6, "and the right tile's left edge, in its own square, stays at 0");
    assert!((moved[&far].x - 2.0).abs() < 1e-6, "{:?}", moved[&far]);
    // Written, the UVs are in each tile again.
    let mut uvs: Vec<Vec2> = mesh.vertices.iter().map(|v| Vec2::from(v.uv)).collect();
    topo.write(&mut uvs, &moved.into_iter().collect::<Vec<_>>());
    assert!((uvs[6].x - 2.0).abs() < 1e-6 && (uvs[0].x + 1.0).abs() < 1e-6);
}

/// Two tiles' islands that touch at a corner with the same place and UV (the pole of a sphere) are
/// still two islands in the side by side layout, so picking one doesn't pick the other.
#[test]
fn islands_in_different_tiles_stay_apart_at_a_shared_pole() {
    use glam::Vec2;
    let v = |pos: [f32; 3], uv: [f32; 2]| Vertex { pos, normal: [0.0, 0.0, 1.0], uv, tangent: [1.0, 0.0, 0.0, 1.0] };
    let pole = v([0.0, 1.0, 0.0], [0.5, 0.0]);
    let mesh = Mesh::test_mesh(vec![pole, v([1.0, 0.0, 0.0], [0.9, 0.5]), v([0.5, 0.0, 0.0], [0.6, 0.5]), pole, v([-1.0, 0.0, 0.0], [0.1, 0.5]), v([-0.5, 0.0, 0.0], [0.4, 0.5])], vec![0, 1, 2, 3, 4, 5]);
    let one = mesh.uv_islands();
    assert_eq!(one[0], one[1], "joined at the pole, as one tile's layout sees them");
    let tiles: Vec<Vec2> = (0..6).map(|i| if i < 3 { Vec2::ZERO } else { Vec2::X }).collect();
    let apart = mesh.uv_islands_apart(&tiles);
    assert_ne!(apart[0], apart[1], "side by side in two tiles they are two");
}
