//! Selections: which part of a texture set painting can reach.
//!
//! A selection is a grey map in the set's UV layout, white where it's selected, with soft
//! edges where it's feathered. The brush, eraser, fill and decals all multiply what they lay
//! down by it. It lives on the GPU (for painting through and for showing its outline) and as
//! bytes in memory, which is where it's combined with new shapes: a new selection, added to
//! the old one or taken out of it.

use std::collections::VecDeque;
use std::rc::Rc;

use eframe::egui_wgpu::wgpu;

use crate::texset::Mask;

/// What a new shape does to the selection already there.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Combine {
    /// Replaces it.
    #[default]
    New,
    Add,
    Remove,
    /// Keeps only what both the old selection and the new shape cover.
    Intersect,
}

/// How the Select tool picks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    #[default]
    Rectangle,
    Ellipse,
    /// Click a colour: everything joined to it (or anywhere, with Contiguous off) that's alike.
    Wand,
    /// Paint over part of an area and the selection grows out to its edges.
    Quick,
    /// Draw round it freehand; letting go closes the loop.
    Lasso,
    /// Click the corners; a click on the first one (or a double click) closes it.
    Polygon,
    /// Click along the outline and the line between clicks snaps to the edges it passes.
    Magnetic,
    /// Click a piece of the model: a mesh part, a UV island, a flat face or a colour ID.
    Object,
}

/// What the Object tool takes in with a click.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Unit {
    /// Everything joined to it: one separate piece of the mesh.
    #[default]
    Part,
    /// Its UV island.
    Island,
    /// The flat face it is on (triangles that bend less than the edge angle).
    Face,
    /// Every part the bake gave the same colour ID.
    ColourId,
}

impl Unit {
    pub const ALL: [Unit; 4] = [Unit::Part, Unit::Island, Unit::Face, Unit::ColourId];
    pub fn name(self) -> &'static str {
        match self {
            Unit::Part => "Mesh part",
            Unit::Island => "UV island",
            Unit::Face => "Flat face",
            Unit::ColourId => "Colour ID",
        }
    }
}

/// A selection: the map on the GPU and the same grey values in memory, one byte a texel.
#[derive(Clone)]
pub struct Selection {
    pub mask: Rc<Mask>,
    pub bytes: Rc<Vec<u8>>,
}

impl Selection {
    /// A selection from one grey byte a texel, square (the set's size).
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, bytes: Vec<u8>) -> Self {
        let size = (bytes.len() as f64).sqrt() as u32;
        let rgba: Vec<u8> = bytes.iter().flat_map(|&v| [v, v, v, 255]).collect();
        Self { mask: Rc::new(Mask::upload(device, queue, size, &rgba)), bytes: Rc::new(bytes) }
    }

    /// GPU and CPU memory it takes.
    pub fn bytes_used(&self) -> u64 {
        self.bytes.len() as u64 * 5
    }

    /// Whether anything at all is selected.
    pub fn is_empty(&self) -> bool {
        self.bytes.iter().all(|&v| v < 8)
    }
}

/// `shape` laid onto `base` (no selection when `None`).
pub fn combine(base: Option<&[u8]>, shape: &[u8], how: Combine) -> Vec<u8> {
    match (how, base) {
        (Combine::New, _) | (Combine::Add, None) => shape.to_vec(),
        (Combine::Add, Some(b)) => b.iter().zip(shape).map(|(&a, &s)| a.max(s)).collect(),
        // Taking a shape out of no selection leaves everything else selected.
        (Combine::Remove, None) => shape.iter().map(|&s| 255 - s).collect(),
        (Combine::Remove, Some(b)) => b.iter().zip(shape).map(|(&a, &s)| ((a as u32 * (255 - s as u32) + 127) / 255) as u8).collect(),
        // Everything was selected, so keeping what the shape covers is the shape.
        (Combine::Intersect, None) => shape.to_vec(),
        (Combine::Intersect, Some(b)) => b.iter().zip(shape).map(|(&a, &s)| a.min(s)).collect(),
    }
}

/// One row of a polygon: the dab-sized strip across `y` from `x0` to `x1`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    pub y: f32,
    pub x0: f32,
    pub x1: f32,
}

/// The inside of a closed polygon (corners in view pixels), as one strip every `step` pixels
/// down it, taken through the middle of each strip. Even-odd, so a loop that crosses itself
/// leaves its crossing out.
pub fn polygon_spans(points: &[[f32; 2]], step: f32) -> Vec<Span> {
    let mut out = Vec::new();
    if points.len() < 3 || step <= 0.0 {
        return out;
    }
    let top = points.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    let bottom = points.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    let mut y = top + step * 0.5;
    let mut xs: Vec<f32> = Vec::new();
    while y < bottom + step * 0.5 {
        let yc = y.min(bottom);
        xs.clear();
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            if (a[1] <= yc) != (b[1] <= yc) {
                xs.push(a[0] + (yc - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks_exact(2) {
            if pair[1] - pair[0] > 0.01 {
                out.push(Span { y: yc, x0: pair[0], x1: pair[1] });
            }
        }
        y += step;
    }
    out
}

/// How much a pixel looks like part of an edge, 0 (flat) to 1: the brightness step to its
/// neighbours, and wherever `ids` (what each pixel shows: 0 the background, else a piece) changes.
/// `rgba` and `ids` are `w` by `h`.
pub fn edge_strength(rgba: &[u8], ids: &[u32], w: usize, h: usize) -> Vec<f32> {
    let luma = |i: usize| (rgba[i * 4] as f32 * 0.299 + rgba[i * 4 + 1] as f32 * 0.587 + rgba[i * 4 + 2] as f32 * 0.114) / 255.0;
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let (r, d) = (if x + 1 < w { i + 1 } else { i }, if y + 1 < h { i + w } else { i });
            let l = if x > 0 { i - 1 } else { i };
            let u = if y > 0 { i - w } else { i };
            let g = ((luma(r) - luma(l)).abs() + (luma(d) - luma(u)).abs()) * 0.5;
            let mut e = (g * 6.0).min(1.0);
            if ids[r] != ids[l] || ids[d] != ids[u] || ids[i] != ids[r] || ids[i] != ids[d] {
                e = 1.0;
            }
            out[i] = e;
        }
    }
    out
}

/// The cheapest way from `from` to `to` over a `w` by `h` grid, where stepping onto a pixel
/// costs more the less it looks like an edge (`edge`, 0 to 1 from [`edge_strength`]): the
/// line a magnetic lasso follows. Kept to the box the two corners make, `margin` pixels wider,
/// so a long drag across a big view costs little. Pixels from `from` to `to`, both included.
pub fn snap_path(edge: &[f32], w: usize, h: usize, from: [i32; 2], to: [i32; 2], margin: i32) -> Vec<[i32; 2]> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let clamp = |p: [i32; 2]| [p[0].clamp(0, w as i32 - 1), p[1].clamp(0, h as i32 - 1)];
    let (from, to) = (clamp(from), clamp(to));
    let x0 = (from[0].min(to[0]) - margin).max(0);
    let y0 = (from[1].min(to[1]) - margin).max(0);
    let x1 = (from[0].max(to[0]) + margin).min(w as i32 - 1);
    let y1 = (from[1].max(to[1]) + margin).min(h as i32 - 1);
    let (bw, bh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let local = |p: [i32; 2]| (p[1] - y0) as usize * bw + (p[0] - x0) as usize;
    let mut best = vec![f32::MAX; bw * bh];
    let mut came = vec![u32::MAX; bw * bh];
    // Costs as whole thousandths, so the heap can order them.
    let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
    best[local(from)] = 0.0;
    heap.push(Reverse((0, local(from) as u32)));
    while let Some(Reverse((cost, at))) = heap.pop() {
        let at = at as usize;
        if cost as f32 / 1000.0 > best[at] + 1e-3 {
            continue;
        }
        let p = [x0 + (at % bw) as i32, y0 + (at / bw) as i32];
        if p == to {
            break;
        }
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let q = [p[0] + dx, p[1] + dy];
            if q[0] < x0 || q[0] > x1 || q[1] < y0 || q[1] > y1 {
                continue;
            }
            let step = if dx != 0 && dy != 0 { 1.414 } else { 1.0 };
            // Flat ground costs 1 a pixel, an edge a tenth of that, so it pays to detour onto one.
            let c = best[at] + step * (0.1 + 0.9 * (1.0 - edge[q[1] as usize * w + q[0] as usize]));
            let l = local(q);
            if c < best[l] {
                best[l] = c;
                came[l] = at as u32;
                heap.push(Reverse(((c * 1000.0) as u64, l as u32)));
            }
        }
    }
    let mut path = vec![to];
    let mut at = local(to);
    while at != local(from) {
        let prev = came[at];
        if prev == u32::MAX {
            return vec![from, to];
        }
        at = prev as usize;
        path.push([x0 + (at % bw) as i32, y0 + (at / bw) as i32]);
    }
    path.reverse();
    path
}

/// Texels covered by triangles in UV space (`size` across): each as three corners in 0..1,
/// counting a texel when its middle is inside, or within under one texel of the edge, so a
/// thin sliver or a seam doesn't lose its edge texels. A triangle outside the first tile of
/// the UV square is counted as if it sat in it.
pub fn triangles_mask(triangles: impl Iterator<Item = [[f32; 2]; 3]>, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size];
    let n = size as f32;
    for t in triangles {
        let p = t.map(|c| [c[0] * n, c[1] * n]);
        let shift = [(p[0][0].min(p[1][0]).min(p[2][0]) / n).floor() * n, (p[0][1].min(p[1][1]).min(p[2][1]) / n).floor() * n];
        let p = p.map(|c| [c[0] - shift[0], c[1] - shift[1]]);
        let lo = [p.iter().map(|c| c[0]).fold(f32::MAX, f32::min), p.iter().map(|c| c[1]).fold(f32::MAX, f32::min)];
        let hi = [p.iter().map(|c| c[0]).fold(f32::MIN, f32::max), p.iter().map(|c| c[1]).fold(f32::MIN, f32::max)];
        let (xa, xb) = ((lo[0] - 1.0).floor().max(0.0) as usize, ((hi[0] + 1.0).ceil().max(0.0) as usize).min(size));
        let (ya, yb) = ((lo[1] - 1.0).floor().max(0.0) as usize, ((hi[1] + 1.0).ceil().max(0.0) as usize).min(size));
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-9 {
            continue;
        }
        let sign = area.signum();
        // How far a texel's middle may sit outside an edge, in texels.
        let slack = 0.75;
        let edges = [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])];
        for y in ya..yb {
            for x in xa..xb {
                let c = [x as f32 + 0.5, y as f32 + 0.5];
                let inside = edges.iter().all(|(a, b)| {
                    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt().max(1e-6);
                    let d = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * sign / len;
                    d >= -slack
                });
                if inside {
                    out[y * size + x] = 255;
                }
            }
        }
    }
    out
}

/// A shape of the texels whose colour ID is `id`.
pub fn from_ids(ids: &[u16], id: u16) -> Vec<u8> {
    ids.iter().map(|&v| if v == id { 255 } else { 0 }).collect()
}

/// Soften edges by about `radius` texels: three box blurs, which together look like a
/// Gaussian.
pub fn feather(bytes: &mut [u8], size: usize, radius: f32) {
    let r = (radius / 1.7).round() as usize;
    if r == 0 {
        return;
    }
    let mut a: Vec<u32> = bytes.iter().map(|&v| v as u32).collect();
    let mut b = vec![0u32; a.len()];
    // Box blurs along rows are the same in either order, so all three go along the rows, the map
    // is turned on its side, and all three go along what were the columns: the passes run a row
    // at a time, on every core, and never stride across memory.
    for _ in 0..3 {
        box_rows(&a, &mut b, size, r);
        std::mem::swap(&mut a, &mut b);
    }
    transpose(&a, &mut b, size);
    std::mem::swap(&mut a, &mut b);
    for _ in 0..3 {
        box_rows(&a, &mut b, size, r);
        std::mem::swap(&mut a, &mut b);
    }
    transpose(&a, &mut b, size);
    for (o, v) in bytes.iter_mut().zip(b) {
        *o = v.min(255) as u8;
    }
}

/// Run `f` on bands of rows of `dst` (`size` wide, `band` rows to a band: the first row's number
/// and the band), spread over the cores.
fn par_bands(dst: &mut [u32], size: usize, band: usize, f: impl Fn(usize, &mut [u32]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    // Bands are dealt out a thread at a time, each thread taking every `threads`th one.
    let mut bands: Vec<(usize, &mut [u32])> = dst.chunks_mut(band * size).enumerate().map(|(k, c)| (k * band, c)).collect();
    let mut lanes: Vec<Vec<(usize, &mut [u32])>> = (0..threads).map(|_| Vec::new()).collect();
    for (k, b) in bands.drain(..).enumerate() {
        lanes[k % threads].push(b);
    }
    std::thread::scope(|scope| {
        for lane in lanes {
            let f = &f;
            scope.spawn(move || {
                for (row, chunk) in lane {
                    f(row, chunk);
                }
            });
        }
    });
}

/// One box blur along every row, edges clamped.
fn box_rows(src: &[u32], dst: &mut [u32], size: usize, r: usize) {
    let width = 2 * r as u32 + 1;
    par_bands(dst, size, 16, |row0, chunk| {
        for (j, out) in chunk.chunks_mut(size).enumerate() {
            let line = &src[(row0 + j) * size..(row0 + j + 1) * size];
            let get = |i: isize| line[i.clamp(0, size as isize - 1) as usize];
            let mut sum: u32 = (-(r as isize)..=r as isize).map(get).sum();
            for (i, o) in out.iter_mut().enumerate() {
                *o = (sum + width / 2) / width;
                sum += get(i as isize + r as isize + 1);
                sum -= get(i as isize - r as isize);
            }
        }
    });
}

/// The map turned on its side, in tiles so both ends of each copy stay close in memory.
fn transpose(src: &[u32], dst: &mut [u32], size: usize) {
    const TILE: usize = 32;
    par_bands(dst, size, TILE, |row0, chunk| {
        let rows = chunk.len() / size;
        for x0 in (0..size).step_by(TILE) {
            for y in 0..rows {
                for x in x0..(x0 + TILE).min(size) {
                    chunk[y * size + x] = src[x * size + row0 + y];
                }
            }
        }
    });
}

/// How alike two colours are, 0 (opposites) to 1 (the same): the largest channel difference.
fn alike(a: &[u8], b: [u8; 3]) -> f32 {
    let d = (0..3).map(|i| (a[i] as i32 - b[i] as i32).unsigned_abs()).max().unwrap_or(0);
    1.0 - d as f32 / 255.0
}

/// Texels whose colour is at least `similarity` alike `reference`: every one joined to a seed
/// through others like it, or with `contiguous` off, every one anywhere. `colours` is RGBA8,
/// `size` across.
pub fn similar(colours: &[u8], size: usize, seeds: &[usize], reference: [u8; 3], similarity: f32, contiguous: bool) -> Vec<u8> {
    let ok = |i: usize| alike(&colours[i * 4..i * 4 + 3], reference) >= similarity;
    let mut out = vec![0u8; size * size];
    if !contiguous {
        for (i, o) in out.iter_mut().enumerate() {
            if ok(i) {
                *o = 255;
            }
        }
        for &s in seeds {
            out[s] = 255;
        }
        return out;
    }
    let mut queue: VecDeque<usize> = VecDeque::new();
    for &s in seeds {
        if out[s] == 0 {
            out[s] = 255;
            queue.push_back(s);
        }
    }
    while let Some(i) = queue.pop_front() {
        let (x, y) = (i % size, i / size);
        let mut visit = |j: usize| {
            if out[j] == 0 && ok(j) {
                out[j] = 255;
                queue.push_back(j);
            }
        };
        if x > 0 {
            visit(i - 1);
        }
        if x + 1 < size {
            visit(i + 1);
        }
        if y > 0 {
            visit(i - size);
        }
        if y + 1 < size {
            visit(i + size);
        }
    }
    out
}

/// What `dabs` (rectangles or ellipses in view pixels, seen through `cam`) cover of the model, as a
/// map for each of the texture sets in `sets` (its index, its size and how it is drawn): the same
/// view picks out all of a UDIM material's tiles, wherever it crosses from one into the next.
pub fn shapes_under<'a>(
    engine: &mut crate::brush::BrushEngine,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cam: &crate::brush::View,
    dabs: &[crate::brush::Dab],
    square: bool,
    sets: impl Iterator<Item = (usize, u32, crate::brush::MeshDraw<'a>)>,
) -> Vec<(usize, Vec<u8>)> {
    let paint = crate::brush::Paint {
        mode: crate::brush::Mode::Paint,
        colour: [1.0; 3],
        material: [0.5; 3],
        channels: [true; 4],
        glow: None,
        alpha: None,
        coat: None,
        sheen: None,
        subsurface: None,
        aniso: None,
        transmission: None,
        hardness: 0.98,
        fill_opacity: 1.0,
        texture: None,
        stamped: false,
        grain: None,
        decal: false,
        square,
        source: None,
        smear: false,
        blur: None,
        gradient: None,
        mirror: None,
    };
    engine.set_selection(None);
    let mut shapes = Vec::new();
    for (i, size, draw) in sets {
        let scratch = Mask::black(device, queue, size);
        engine.begin(device, queue, crate::brush::Target::Mask(&scratch));
        engine.paint(device, queue, &draw, cam, &paint, dabs);
        engine.end(device, queue);
        let (_, px) = scratch.read_rgba(device, queue);
        shapes.push((i, px.chunks_exact(4).map(|c| c[0]).collect()));
    }
    shapes
}

/// [`similar`], contiguous, from the `seeds` that are themselves alike `reference` (the others are
/// not part of what is being picked, and take nothing with them).
pub fn similar_from(colours: &[u8], size: usize, seeds: &[usize], reference: [u8; 3], similarity: f32) -> Vec<u8> {
    let seeds: Vec<usize> = seeds.iter().copied().filter(|&s| alike(&colours[s * 4..s * 4 + 3], reference) >= similarity).collect();
    similar(colours, size, &seeds, reference, similarity, true)
}

/// Carry the selection past UV island edges the way the maps are padded: each texel outside
/// an island takes the value of the nearest one inside (`padding`, packed x | y << 16). Then
/// the edge of an island never shows as an edge of the selection.
pub fn pad(bytes: &mut [u8], padding: &[u32], size: usize) {
    for (t, &p) in padding.iter().enumerate() {
        if p == u32::MAX {
            continue;
        }
        let from = (p >> 16) as usize * size + (p & 0xffff) as usize;
        if from != t && from < bytes.len() {
            bytes[t] = bytes[from];
        }
    }
}

/// The average colour of the texels at `at`.
pub fn average(colours: &[u8], at: &[usize]) -> [u8; 3] {
    if at.is_empty() {
        return [0; 3];
    }
    let mut sum = [0u64; 3];
    for &i in at {
        for c in 0..3 {
            sum[c] += colours[i * 4 + c] as u64;
        }
    }
    sum.map(|s| (s / at.len() as u64) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_and_removing_shapes() {
        let base = [0u8, 255, 255, 0];
        let shape = [255u8, 255, 0, 0];
        assert_eq!(combine(Some(&base), &shape, Combine::New), shape.to_vec());
        assert_eq!(combine(Some(&base), &shape, Combine::Add), vec![255, 255, 255, 0]);
        assert_eq!(combine(Some(&base), &shape, Combine::Remove), vec![0, 0, 255, 0]);
        assert_eq!(combine(None, &shape, Combine::Remove), vec![0, 0, 255, 255], "taken out of everything");
        assert_eq!(combine(Some(&base), &shape, Combine::Intersect), vec![0, 255, 0, 0], "only what both cover");
        assert_eq!(combine(None, &shape, Combine::Intersect), shape.to_vec(), "kept out of everything is the shape");
    }

    #[test]
    fn a_polygon_gives_strips_across_its_inside() {
        // A 10 by 10 square from (2, 3): strips every 2 px, each the full width.
        let square = [[2.0, 3.0], [12.0, 3.0], [12.0, 13.0], [2.0, 13.0]];
        let spans = polygon_spans(&square, 2.0);
        assert_eq!(spans.len(), 5);
        assert!(spans.iter().all(|s| (s.x0 - 2.0).abs() < 1e-4 && (s.x1 - 12.0).abs() < 1e-4));
        assert!((spans[0].y - 4.0).abs() < 1e-4 && (spans[4].y - 12.0).abs() < 1e-4);
        // A triangle narrows towards its point.
        let tri = [[0.0, 0.0], [20.0, 0.0], [10.0, 20.0]];
        let spans = polygon_spans(&tri, 1.0);
        let widths: Vec<f32> = spans.iter().map(|s| s.x1 - s.x0).collect();
        assert!(widths.windows(2).all(|w| w[0] >= w[1]), "narrower going down");
        let area: f32 = widths.iter().sum();
        assert!((area - 200.0).abs() < 4.0, "area {area}");
        // A bow tie (crossing itself) never gives a strip wider than its box.
        let bow = [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]];
        let spans = polygon_spans(&bow, 1.0);
        assert!(spans.iter().all(|s| s.x1 - s.x0 < 10.0 + 1e-3));
        assert!(polygon_spans(&bow[..2], 1.0).is_empty(), "two corners enclose nothing");
    }

    #[test]
    fn the_magnetic_line_follows_an_edge_it_passes() {
        // A 40 by 20 view with a bright bar one row thick along y = 10 on a dark ground.
        let (w, h) = (40, 20);
        let mut rgba = vec![20u8; w * h * 4];
        for x in 0..w {
            for c in 0..3 {
                rgba[(10 * w + x) * 4 + c] = 250;
            }
        }
        let ids = vec![1u32; w * h];
        let edge = edge_strength(&rgba, &ids, w, h);
        let path = snap_path(&edge, w, h, [2, 9], [37, 11], 6);
        assert_eq!(path.first(), Some(&[2, 9]));
        assert_eq!(path.last(), Some(&[37, 11]));
        let on_bar = path.iter().filter(|p| (9..=11).contains(&p[1])).count();
        assert!(on_bar as f32 > path.len() as f32 * 0.9, "{on_bar} of {} on the bar", path.len());
        // Where nothing stands out it goes straight.
        let flat = vec![0.0; w * h];
        let path = snap_path(&flat, w, h, [2, 2], [30, 2], 6);
        assert!(path.iter().all(|p| p[1] == 2), "no detours on flat ground");
    }

    #[test]
    fn a_piece_boundary_is_an_edge_even_where_colours_match() {
        let (w, h) = (8, 4);
        let rgba = vec![100u8; w * h * 4];
        let ids: Vec<u32> = (0..w * h).map(|i| if i % w < 4 { 1 } else { 2 }).collect();
        let e = edge_strength(&rgba, &ids, w, h);
        assert_eq!(e[w + 3], 1.0);
        assert_eq!(e[w + 1], 0.0);
    }

    #[test]
    fn triangles_fill_their_texels_and_hug_the_edge() {
        // The lower left half of a 16 texel square.
        let m = triangles_mask([[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]].into_iter(), 16);
        assert_eq!(m[0], 255);
        assert_eq!(m[15 * 16], 255);
        assert_eq!(m[15], 255, "the corner on the long edge is touched");
        assert_eq!(m[15 * 16 + 15], 0, "the far corner is out");
        let n = m.iter().filter(|&&v| v == 255).count();
        assert!((136..=180).contains(&n), "about half a 16 texel square: {n}");
        let ids = [1u16, 2, 2, 3];
        assert_eq!(from_ids(&ids, 2), vec![0, 255, 255, 0]);
    }

    #[test]
    fn feathering_softens_an_edge_and_keeps_the_middle() {
        let size = 64;
        let mut b: Vec<u8> = (0..size * size).map(|i| if i % size < 32 { 255 } else { 0 }).collect();
        feather(&mut b, size, 6.0);
        let row = &b[10 * size..11 * size];
        assert_eq!(row[0], 255, "far inside stays selected");
        assert_eq!(row[63], 0, "far outside stays clear");
        assert!(row[31] > 100 && row[31] < 255 && row[32] > 0 && row[32] < 160, "edge is soft: {} {}", row[31], row[32]);
        assert!(row.windows(2).all(|w| w[0] >= w[1]), "falls off evenly");
    }

    #[test]
    fn padding_copies_the_nearest_island_texel() {
        // A 2x2 map: texel 0 is an island, 1 and 2 are padding pointing at it, 3 is far off.
        let mut b = vec![200u8, 0, 0, 7];
        pad(&mut b, &[0, 0, 0, u32::MAX], 2);
        assert_eq!(b, vec![200, 200, 200, 7]);
    }

    #[test]
    fn the_wand_stays_inside_what_is_joined_up() {
        // Two red squares with blue between: contiguous takes one, not both.
        let size = 8;
        let mut colours = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                let c: [u8; 4] = if x < 3 || x > 4 { [200, 10, 10, 255] } else { [10, 10, 200, 255] };
                colours[(y * size + x) * 4..(y * size + x) * 4 + 4].copy_from_slice(&c);
            }
        }
        let seed = 0;
        let joined = similar(&colours, size, &[seed], [200, 10, 10], 0.9, true);
        assert_eq!(joined.iter().filter(|&&v| v == 255).count(), 3 * size);
        let anywhere = similar(&colours, size, &[seed], [200, 10, 10], 0.9, false);
        assert_eq!(anywhere.iter().filter(|&&v| v == 255).count(), 6 * size);
        assert_eq!(average(&colours, &[0, 3]), [105, 10, 105]);
    }

    #[test]
    fn every_triangle_of_the_cube_covers_texels() {
        let m = crate::mesh::cube();
        for t in 0..12 {
            let idx = &m.indices[t * 3..t * 3 + 3];
            let uvs: Vec<[f32; 2]> = idx.iter().map(|&i| m.vertices[i as usize].uv).collect();
            let mask = triangles_mask([[uvs[0], uvs[1], uvs[2]]].into_iter(), 256);
            assert!(mask.iter().any(|&v| v == 255), "triangle {t} {uvs:?}");
        }
    }
}
