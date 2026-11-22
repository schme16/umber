//! Automatic UV unwrapping and repacking (xatlas), and the UV health readout.
//!
//! Each material has its own texture set, so each gets its own 0 to 1 UV square: the mesh is
//! unwrapped one material at a time. Triangles keep their order, so submesh ranges stay valid.
//! Every new vertex remembers the UV it had before, so paint can follow it to the new layout.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use anyhow::{bail, Result};
use glam::{Vec2, Vec3};
use xatlas_rs_v2 as xatlas;

use crate::mesh::{self, Mesh};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Cut the mesh into charts from scratch and pack them.
    Unwrap,
    /// As Unwrap, with the cuts where a player won't see them (see [`crate::uv_hide`]).
    Hidden(crate::uv_hide::Hints),
    /// Lay the surface out by projecting it onto a simple shape, then pack the pieces.
    Project(Projection),
    /// Keep every island's shape and lay them out again, tighter.
    Repack,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Projection {
    /// Flat, looking down `-dir` with `up` at the top. Faces turned away get their own
    /// mirrored island, so the back never shares texels with the front.
    Planar { dir: Vec3, up: Vec3 },
    /// Each face flat along whichever of the six axis directions it faces most.
    Box,
    /// Around `axis`, unrolled; faces looking along the axis become flat caps.
    Cylinder { axis: Vec3 },
    /// Longitude and latitude around `axis`.
    Sphere { axis: Vec3 },
}

impl Mode {
    /// What it's doing, for the progress card: "Unwrapping".
    pub fn doing(self) -> &'static str {
        match self {
            Mode::Unwrap | Mode::Hidden(_) | Mode::Project(_) => "Unwrapping",
            Mode::Repack => "Repacking",
        }
    }

    /// What it did, for the toast: "Unwrapped".
    pub fn done(self) -> &'static str {
        match self {
            Mode::Unwrap | Mode::Hidden(_) | Mode::Project(_) => "Unwrapped",
            Mode::Repack => "Repacked",
        }
    }
}

/// Shared with the worker thread: how far along it is (0 to 1000) and whether to stop.
#[derive(Clone, Default)]
pub struct Progress {
    permille: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        self.permille.load(Ordering::Relaxed) as f32 / 1000.0
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// At least this far along (0 to 1).
    pub fn reach(&self, f: f32) {
        self.permille.fetch_max((f.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
}

/// The mesh with its new UVs, and for every vertex the UV it had before.
pub struct Unwrapped {
    pub mesh: Mesh,
    pub old_uv: Vec<[f32; 2]>,
}

/// Charts are packed at this resolution, then scaled to fill the texture. Packing at the
/// full texture size took half as long again for the same layout.
const PACK_RESOLUTION: u32 = 1024;
/// Texels between charts at the packing resolution (about twice that in the texture).
const PADDING: u32 = 3;

/// How charts are packed into the square.
#[derive(Clone, Debug, Default)]
pub struct Packing {
    /// Texels between islands in each material's texture, by material: none leaves the
    /// usual gap (about six texels at 2K).
    pub padding: Option<u32>,
    /// Each material's texture size, to turn `padding` into a gap at the packing resolution.
    pub sizes: Vec<u32>,
    /// Islands keep the way they face, for wood grain, fabric and trims that run one way.
    pub keep_orientation: bool,
    /// What isn't pinned keeps its size, fitted by its shape into the gaps the pinned islands
    /// leave (and made smaller only if it can't fit), rather than filling the biggest clear
    /// rectangle.
    pub keep_scale: bool,
    /// Triangles of islands stacked on others: left out of the packing and left where they
    /// are, without keeping room for them, to be laid back over their islands afterwards.
    pub riders: HashSet<usize>,
}

impl Packing {
    /// The gap between charts at the packing resolution for `material`.
    fn padding_for(&self, material: usize) -> u32 {
        match (self.padding, self.sizes.get(material)) {
            (Some(texels), Some(&size)) if size > 0 => (texels * PACK_RESOLUTION).div_ceil(size).max(1),
            _ => PADDING,
        }
    }
}

/// An edge of the model by where its ends are (bit patterns, smaller end first), so it means
/// the same edge whichever split copies of its corners a triangle uses.
pub type Edge = ([u32; 3], [u32; 3]);

pub fn edge_key(a: [f32; 3], b: [f32; 3]) -> Edge {
    let (a, b) = (a.map(f32::to_bits), b.map(f32::to_bits));
    if a <= b { (a, b) } else { (b, a) }
}

/// The model's hard edges, by their ends: where the shading breaks (the corners either side
/// have different normals), so cutting there lets a normal map bake clean. A model smooth all
/// over has none of those, so then it's edges whose faces meet at more than `sharp` degrees.
/// Gives them and whether they came from the shading.
pub fn hard_edges(mesh: &Mesh, sharp: f32) -> (Vec<Edge>, bool) {
    let mut sides: HashMap<Edge, Vec<(usize, [u32; 2])>> = HashMap::new();
    for t in 0..mesh.triangle_count() {
        for k in 0..3 {
            let (a, b) = (mesh.indices[t * 3 + k], mesh.indices[t * 3 + (k + 1) % 3]);
            sides.entry(edge_key(mesh.vertices[a as usize].pos, mesh.vertices[b as usize].pos)).or_default().push((t, [a, b]));
        }
    }
    let normal = |v: u32| Vec3::from(mesh.vertices[v as usize].normal);
    let face = |t: usize| {
        let p = [0, 1, 2].map(|k| Vec3::from(mesh.vertices[mesh.indices[t * 3 + k] as usize].pos));
        (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero()
    };
    let mut shading = Vec::new();
    let mut angle = Vec::new();
    let limit = sharp.to_radians().cos();
    for (e, list) in &sides {
        let [(t0, v0), (t1, v1)] = list[..] else { continue };
        // Each end's corner normal on one side against the other's, matched by position.
        let pos = |v: u32| mesh.vertices[v as usize].pos;
        let other = |v: u32| if pos(v1[0]) == pos(v) { v1[0] } else { v1[1] };
        if v0.iter().any(|&v| normal(v).dot(normal(other(v))) < 0.999) {
            shading.push(*e);
        }
        if face(t0).dot(face(t1)) < limit {
            angle.push(*e);
        }
    }
    if shading.is_empty() { (angle, false) } else { (shading, true) }
}

/// Which side of the marked seams each triangle is on: triangles joined by edges that aren't
/// seams share a number. Pieces the seams close off get numbers of their own.
fn seam_regions(mesh: &Mesh, tris: &[usize], seams: &HashSet<Edge>) -> Vec<u32> {
    let mut parent: Vec<usize> = (0..tris.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut first_face: HashMap<Edge, usize> = HashMap::new();
    for (k, &t) in tris.iter().enumerate() {
        let v = [0, 1, 2].map(|c| mesh.vertices[mesh.indices[t * 3 + c] as usize].pos);
        for c in 0..3 {
            let e = edge_key(v[c], v[(c + 1) % 3]);
            if seams.contains(&e) {
                continue;
            }
            match first_face.get(&e) {
                Some(&o) => {
                    let (a, b) = (root(&mut parent, k), root(&mut parent, o));
                    parent[a] = b;
                }
                None => {
                    first_face.insert(e, k);
                }
            }
        }
    }
    let mut ids: HashMap<usize, u32> = HashMap::new();
    (0..tris.len())
        .map(|k| {
            let r = root(&mut parent, k);
            let n = ids.len() as u32;
            *ids.entry(r).or_insert(n)
        })
        .collect()
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn run(mesh: &Mesh, mode: Mode, progress: &Progress, seams: &HashSet<Edge>) -> Result<Unwrapped> {
    run_pinned(mesh, mode, progress, seams, &HashSet::new())
}

/// [`run`], leaving the triangles in `pinned` exactly where they are in the UV square: the
/// rest are laid out, then fitted into the biggest clear space the pinned ones leave.
pub fn run_pinned(mesh: &Mesh, mode: Mode, progress: &Progress, seams: &HashSet<Edge>, pinned: &HashSet<usize>) -> Result<Unwrapped> {
    run_packed(mesh, mode, progress, seams, pinned, &Packing::default())
}

/// [`run_pinned`], packing the way `packing` says.
pub fn run_packed(mesh: &Mesh, mode: Mode, progress: &Progress, seams: &HashSet<Edge>, pinned: &HashSet<usize>, packing: &Packing) -> Result<Unwrapped> {
    // Triangles of each material, in mesh order.
    let mut by_material: Vec<Vec<usize>> = vec![Vec::new(); mesh.materials.len().max(1)];
    let last = by_material.len() - 1;
    for s in &mesh.submeshes {
        let first = s.index_start as usize / 3;
        by_material[s.material.min(last)].extend(first..first + s.index_count as usize / 3);
    }
    let groups: Vec<(usize, &Vec<usize>)> = by_material.iter().enumerate().filter(|(_, t)| !t.is_empty()).collect();

    let mut vertices = Vec::new();
    let mut old_uv = Vec::new();
    let mut indices = vec![0u32; mesh.indices.len()];
    for (g, &(material, tris)) in groups.iter().enumerate() {
        let span = (g as f32 / groups.len() as f32, (g + 1) as f32 / groups.len() as f32);
        let pack = Pack { padding: packing.padding_for(material), keep_orientation: packing.keep_orientation, keep_scale: packing.keep_scale };
        let charts = if tris.iter().any(|t| pinned.contains(t) || packing.riders.contains(t)) {
            let held: HashSet<usize> = pinned.union(&packing.riders).copied().collect();
            around_pinned(mesh, tris, mode, progress, span, seams, &held, &packing.riders, pack)?
        } else {
            unwrap_group(mesh, tris, mode, progress, span, seams, pack)?
        };
        let base = vertices.len() as u32;
        for (src, uv) in charts.vertices {
            let mut v = mesh.vertices[src as usize];
            old_uv.push(v.uv);
            v.uv = uv;
            vertices.push(v);
        }
        for (k, &t) in tris.iter().enumerate() {
            for c in 0..3 {
                indices[t * 3 + c] = base + charts.indices[k * 3 + c];
            }
        }
    }
    mesh::compute_tangents(&mut vertices, &indices);
    let mut out = mesh.clone();
    out.vertices = vertices;
    out.indices = indices;
    out.has_uvs = true;
    progress.permille.store(1000, Ordering::Relaxed);
    Ok(Unwrapped { mesh: out, old_uv })
}

/// One material's triangles laid out with some of them pinned: the free ones laid out as
/// usual, then fitted into the clear space; the pinned ones keep their UVs.
#[allow(clippy::too_many_arguments)]
fn around_pinned(mesh: &Mesh, tris: &[usize], mode: Mode, progress: &Progress, span: (f32, f32), seams: &HashSet<Edge>, pinned: &HashSet<usize>, riders: &HashSet<usize>, pack: Pack) -> Result<Charts> {
    let free: Vec<usize> = tris.iter().copied().filter(|t| !pinned.contains(t)).collect();
    // Only what's really pinned keeps its room; riders get laid over their islands after.
    let walls: HashSet<usize> = pinned.difference(riders).copied().collect();
    let mut laid = if free.is_empty() { Charts { vertices: Vec::new(), indices: Vec::new() } } else { unwrap_group(mesh, &free, mode, progress, span, seams, pack)? };
    // Where the pinned triangles sit, on a grid, to find the space they leave.
    const GRID: usize = 128;
    let mut taken = vec![false; GRID * GRID];
    let uv_of = |t: usize, c: usize| Vec2::from(mesh.vertices[mesh.indices[t * 3 + c] as usize].uv);
    for &t in tris.iter().filter(|t| walls.contains(t)) {
        let q = [0, 1, 2].map(|c| uv_of(t, c) * GRID as f32);
        let (lo, hi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        // Padded by a cell, so nothing is laid right up against a pinned island.
        for y in (lo.y.floor() as i32 - 1).max(0)..=(hi.y.ceil() as i32).min(GRID as i32 - 1) {
            for x in (lo.x.floor() as i32 - 1).max(0)..=(hi.x.ceil() as i32).min(GRID as i32 - 1) {
                taken[y as usize * GRID + x as usize] = true;
            }
        }
    }
    if !laid.vertices.is_empty() {
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for (_, uv) in &laid.vertices {
            lo = lo.min(Vec2::from(*uv));
            hi = hi.max(Vec2::from(*uv));
        }
        let size = (hi - lo).max(Vec2::splat(1e-6));
        let fitted = pack.keep_scale.then(|| fit_by_shape(mesh, tris, &free, &laid, lo, &walls)).flatten();
        let (at, k) = fitted.unwrap_or_else(|| {
            let (at, room) = clear_space(&taken, GRID, size);
            (at, (room.x / size.x).min(room.y / size.y))
        });
        for (_, uv) in &mut laid.vertices {
            *uv = (at + (Vec2::from(*uv) - lo) * k).to_array();
        }
    }
    // The pinned triangles keep their own corners and UVs.
    let mut vertices = Vec::new();
    let mut indices = Vec::with_capacity(tris.len() * 3);
    let mut seen: HashMap<u32, u32> = HashMap::new();
    let mut free_at = 0usize;
    for &t in tris {
        if pinned.contains(&t) {
            for c in 0..3 {
                let src = mesh.indices[t * 3 + c];
                let i = *seen.entry(src).or_insert_with(|| {
                    vertices.push((src, mesh.vertices[src as usize].uv));
                    vertices.len() as u32 - 1
                });
                indices.push(i);
            }
        } else {
            for c in 0..3 {
                indices.push(u32::MAX - laid.indices[free_at * 3 + c]);
            }
            free_at += 1;
        }
    }
    // The laid-out corners go after the pinned ones.
    let base = vertices.len() as u32;
    vertices.extend(laid.vertices);
    for i in &mut indices {
        if *i > u32::MAX / 2 {
            *i = base + (u32::MAX - *i);
        }
    }
    Ok(Charts { vertices, indices })
}

/// Where the freshly laid charts fit, at the size they had before (or smaller, if there's no
/// room for that), among the pinned triangles of `tris`, going by the shapes of both: where
/// to put the corner `lo` and how much to scale them by.
fn fit_by_shape(mesh: &Mesh, tris: &[usize], free: &[usize], laid: &Charts, lo: Vec2, pinned: &HashSet<usize>) -> Option<(Vec2, f32)> {
    const FIT: usize = 512;
    let uv_of = |t: usize, c: usize| Vec2::from(mesh.vertices[mesh.indices[t * 3 + c] as usize].uv);
    // The cells the pinned triangles cover, grown by one all round, so islands keep a gap and
    // slivers too thin to cover a cell's middle still count.
    let mut covered = vec![false; FIT * FIT];
    for &t in tris.iter().filter(|t| pinned.contains(t)) {
        raster_in([0, 1, 2].map(|c| uv_of(t, c) * FIT as f32), FIT, |x, y| covered[y * FIT + x] = true);
    }
    let mut taken = covered.clone();
    for y in 0..FIT {
        for x in 0..FIT {
            if covered[y * FIT + x] {
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if (0..FIT as i32).contains(&nx) && (0..FIT as i32).contains(&ny) {
                        taken[ny as usize * FIT + nx as usize] = true;
                    }
                }
            }
        }
    }
    // How much the laid charts must grow to be as dense as the triangles were.
    let laid_uv = |k: usize, c: usize| Vec2::from(laid.vertices[laid.indices[k * 3 + c] as usize].1);
    let (mut area, mut laid_area) = (0.0f64, 0.0f64);
    for (k, &t) in free.iter().enumerate() {
        let (q0, q1, q2) = (uv_of(t, 0), uv_of(t, 1), uv_of(t, 2));
        area += ((q1 - q0).perp_dot(q2 - q0).abs() * 0.5) as f64;
        let (l0, l1, l2) = (laid_uv(k, 0), laid_uv(k, 1), laid_uv(k, 2));
        laid_area += ((l1 - l0).perp_dot(l2 - l0).abs() * 0.5) as f64;
    }
    if area <= 0.0 || laid_area <= 0.0 {
        return None;
    }
    let mut scale = (area / laid_area).sqrt() as f32;
    for _ in 0..24 {
        let mut shape = Vec::new();
        for k in 0..free.len() {
            raster_in([0, 1, 2].map(|c| (laid_uv(k, c) - lo) * scale * FIT as f32), FIT, |x, y| shape.push((x as i32, y as i32)));
        }
        shape.sort_unstable();
        shape.dedup();
        let (w, h) = shape.iter().fold((0, 0), |(w, h), &(x, y)| (w.max(x + 1), h.max(y + 1)));
        // Bigger than the square at this size: rastering clipped it, so try smaller.
        let whole = laid.vertices.iter().all(|(_, uv)| ((Vec2::from(*uv) - lo) * scale).max_element() <= 1.0);
        if whole && !shape.is_empty() && w <= FIT as i32 && h <= FIT as i32 {
            for oy in 0..=FIT as i32 - h {
                for ox in 0..=FIT as i32 - w {
                    if shape.iter().all(|&(x, y)| !taken[(y + oy) as usize * FIT + (x + ox) as usize]) {
                        return Some((Vec2::new(ox as f32, oy as f32) / FIT as f32, scale));
                    }
                }
            }
        }
        scale *= 0.9;
    }
    None
}

/// The biggest rectangle of clear cells (row by row from the top-left) to fit something of
/// shape `size` into: where it starts and its size, in UV units.
fn clear_space(taken: &[bool], grid: usize, size: Vec2) -> (Vec2, Vec2) {
    let cell = 1.0 / grid as f32;
    let mut heights = vec![0usize; grid];
    let mut best = (Vec2::ZERO, Vec2::ZERO, 0.0f32);
    for y in 0..grid {
        for x in 0..grid {
            heights[x] = if taken[y * grid + x] { 0 } else { heights[x] + 1 };
        }
        // Every run of columns at least as tall as the shortest in it.
        for x0 in 0..grid {
            let mut h = usize::MAX;
            for x1 in x0..grid {
                h = h.min(heights[x1]);
                if h == 0 {
                    break;
                }
                let room = Vec2::new((x1 - x0 + 1) as f32, h as f32) * cell;
                let fits = (room.x / size.x).min(room.y / size.y);
                if fits > best.2 {
                    best = (Vec2::new(x0 as f32 * cell, (y + 1 - h) as f32 * cell), room, fits);
                }
            }
        }
    }
    if best.2 <= 0.0 { (Vec2::ZERO, Vec2::splat(cell)) } else { (best.0, best.1) }
}

/// One material's triangles laid out in their own UV square.
struct Charts {
    /// Source vertex (index into the whole mesh) and its new UV.
    vertices: Vec<(u32, [f32; 2])>,
    /// Three per triangle, in the order the triangles were given, into `vertices`.
    indices: Vec<u32>,
}

/// One material's packing: the gap between charts at the packing resolution, and whether
/// charts may be turned.
#[derive(Clone, Copy)]
struct Pack {
    padding: u32,
    keep_orientation: bool,
    keep_scale: bool,
}

fn unwrap_group(mesh: &Mesh, tris: &[usize], mode: Mode, progress: &Progress, span: (f32, f32), seams: &HashSet<Edge>, pack_with: Pack) -> Result<Charts> {
    // Marked seams split the surface: xatlas never puts triangles of different "materials" in
    // one piece, so each region the seams close off gets its own.
    let regions = (mode == Mode::Unwrap && !seams.is_empty()).then(|| seam_regions(mesh, tris, seams));
    // A compact vertex list for just these triangles.
    let mut local: HashMap<u32, u32> = HashMap::new();
    let mut source = Vec::new();
    let mut idx = Vec::with_capacity(tris.len() * 3);
    for &t in tris {
        for &v in &mesh.indices[t * 3..t * 3 + 3] {
            let next = source.len() as u32;
            let l = *local.entry(v).or_insert_with(|| {
                source.push(v);
                next
            });
            idx.push(l);
        }
    }
    let mut uvs: Vec<f32> = source.iter().flat_map(|&v| mesh.vertices[v as usize].uv).collect();
    if let Mode::Project(projection) = mode {
        // Projected corners split wherever a vertex lands in two places (a seam).
        (source, idx, uvs) = project(mesh, tris, projection);
    }
    if let Mode::Hidden(hints) = mode {
        // Cut and laid flat here; xatlas only packs the pieces.
        (source, idx, uvs) = crate::uv_hide::charts(mesh, tris, seams, hints, progress, (span.0, span.0 + (span.1 - span.0) * 0.6));
        if progress.cancelled() {
            bail!("Cancelled");
        }
    }
    let pos: Vec<f32> = source.iter().flat_map(|&v| mesh.vertices[v as usize].pos).collect();
    let nrm: Vec<f32> = source.iter().flat_map(|&v| mesh.vertices[v as usize].normal).collect();

    // Declarations must outlive the atlas, which reads them in place.
    let decl = xatlas::MeshDecl {
        vertex_position_data: xatlas::MeshData::Contiguous(&pos),
        vertex_normal_data: Some(xatlas::MeshData::Contiguous(&nrm)),
        index_data: Some(xatlas::IndexData::U32(&idx)),
        face_count: tris.len() as u32,
        face_material_data: regions.as_deref(),
        ..Default::default()
    };
    let uv_decl = xatlas::UvMeshDecl {
        // Contiguous data is counted in threes, so two-float UVs need an explicit stride.
        vertex_uv_data: Some(xatlas::MeshData::WithStride { data: bytemuck::cast_slice(&uvs), stride: 8 }),
        face_material_data: None,
        index_data: Some(xatlas::IndexData::U32(&idx)),
    };
    let mut atlas = xatlas::Xatlas::new();
    let added = match mode {
        Mode::Unwrap => atlas.add_mesh(&decl),
        Mode::Repack | Mode::Project(_) | Mode::Hidden(_) => atlas.add_uv_mesh(&uv_decl),
    };
    if let Err(e) = added {
        bail!("xatlas couldn't read the mesh ({e:?})");
    }

    {
        let progress = progress.clone();
        atlas.set_progress_callback(move |category, pct| {
            // Charting is the long part of an unwrap; packing is all a repack does.
            let (from, to) = match category {
                xatlas::ProgressCategory::AddMesh => (0.0, 0.05),
                xatlas::ProgressCategory::ComputeCharts => (0.05, 0.6),
                xatlas::ProgressCategory::PackCharts => (0.6, 0.97),
                xatlas::ProgressCategory::BuildOutputMeshes => (0.97, 1.0),
            };
            let local = from + (to - from) * pct as f32 / 100.0;
            let overall = span.0 + (span.1 - span.0) * local;
            progress.permille.fetch_max((overall * 1000.0) as u32, Ordering::Relaxed);
            !progress.cancelled()
        });
    }

    let charts = xatlas::ChartOptions { fix_winding: true, ..Default::default() };
    atlas.compute_charts(&charts);
    if progress.cancelled() {
        bail!("Cancelled");
    }
    // xatlas picks the scale for the resolution; when its estimate spills onto a second
    // atlas, shrink until everything fits on one. (Searching upwards from the estimate never
    // fitted more in on test models, and brute-force packing gains a few percent for ten
    // times the wait.)
    let mut pack = xatlas::PackOptions {
        resolution: PACK_RESOLUTION,
        padding: pack_with.padding,
        rotate_charts: !pack_with.keep_orientation,
        rotate_charts_to_axis: !pack_with.keep_orientation,
        ..Default::default()
    };
    atlas.pack_charts(&pack);
    for _ in 0..12 {
        if atlas.atlas_count() <= 1 || progress.cancelled() {
            break;
        }
        pack.texels_per_unit = atlas.texels_per_unit() * 0.9;
        atlas.pack_charts(&pack);
    }
    if progress.cancelled() {
        bail!("Cancelled");
    }
    if atlas.atlas_count() > 1 {
        bail!("Couldn't fit the charts into one texture");
    }

    // The atlas comes back cropped to what it used, not always square. One scale for both
    // axes keeps every chart's shape.
    let scale = atlas.width().max(atlas.height()).max(1) as f32;
    let meshes = atlas.meshes();
    let Some(out) = meshes.first() else { bail!("xatlas returned nothing") };
    if out.index_array.len() != idx.len() {
        bail!("xatlas dropped some triangles");
    }
    let mut uv: Vec<Option<[f32; 2]>> =
        out.vertex_array.iter().map(|v| (v.chart_index >= 0).then(|| [v.uv[0] / scale, v.uv[1] / scale])).collect();
    // xatlas leaves faces with no UV area out of every chart, and a vertex only they use keeps
    // its old UV, which can be anywhere. Pin it to a placed corner of one of its faces: the face
    // had no area to paint before and still has none.
    loop {
        let mut changed = false;
        for tri in out.index_array.chunks_exact(3) {
            if let Some(placed) = tri.iter().find_map(|&i| uv[i as usize]) {
                for &i in tri {
                    if uv[i as usize].is_none() {
                        uv[i as usize] = Some(placed);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    Ok(Charts {
        vertices: out.vertex_array.iter().zip(uv).map(|(v, uv)| (source[v.xref as usize], uv.unwrap_or_default())).collect(),
        indices: out.index_array.to_vec(),
    })
}

// ---------------------------------------------------------------- projections

/// Lay `tris` out by `projection`, in model units. Returns, like the compact list in
/// [`unwrap_group`], the source vertex of each new vertex, three indices per triangle and two
/// UV floats per vertex. Corners of one source vertex share a new vertex when they land on the
/// same island at the same spot, so islands stay connected and xatlas packs them whole.
fn project(mesh: &Mesh, tris: &[usize], projection: Projection) -> (Vec<u32>, Vec<u32>, Vec<f32>) {
    let pos = |v: u32| Vec3::from(mesh.vertices[v as usize].pos);
    // Centre of these triangles' bounds: the axis of a cylinder, the middle of a sphere.
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &t in tris {
        for &v in &mesh.indices[t * 3..t * 3 + 3] {
            lo = lo.min(pos(v));
            hi = hi.max(pos(v));
        }
    }
    let centre = (lo + hi) * 0.5;
    let axis = match projection {
        Projection::Cylinder { axis } | Projection::Sphere { axis } => axis.normalize_or(Vec3::Y),
        _ => Vec3::Y,
    };
    let (e1, e2) = frame(axis);
    // Mean distance from the axis (cylinder) or the centre (sphere): unrolled at that radius,
    // one unit of the layout is about one unit of surface.
    let radius = {
        let (mut sum, mut n) = (0.0f64, 0usize);
        for &t in tris {
            for &v in &mesh.indices[t * 3..t * 3 + 3] {
                let d = pos(v) - centre;
                let r = match projection {
                    Projection::Sphere { .. } => d.length(),
                    _ => (d - axis * d.dot(axis)).length(),
                };
                sum += r as f64;
                n += 1;
            }
        }
        if n > 0 { (sum / n as f64).max(1e-6) as f32 } else { 1.0 }
    };
    // Angle around the axis, 0 to 2 pi, counter-clockwise looking down it.
    let angle = |d: Vec3| d.dot(e2).atan2(d.dot(e1)).rem_euclid(std::f32::consts::TAU);

    // xatlas leaves out faces under a fixed UV area (FLT_EPSILON) when it packs, and then lays
    // other islands over them. Measured in model units, thin faces on small models fall under
    // it, so the layout is scaled to about a thousand units across first.
    let scale = 1000.0 / (hi - lo).length().max(1e-12);
    // Wider than any island: an unrolled cylinder is pi times the model's width.
    let apart = 8000.0;
    let mut weld: HashMap<(u32, u8, [u32; 2]), u32> = HashMap::new();
    let mut source = Vec::new();
    let mut idx = Vec::with_capacity(tris.len() * 3);
    let mut uvs = Vec::new();
    for &t in tris {
        let corners: [u32; 3] = mesh.indices[t * 3..t * 3 + 3].try_into().expect("three corners");
        let p = corners.map(pos);
        // A face with no area (a sphere's pole fan, say) goes where its corners' normals point,
        // not wherever a zero normal happens to fall.
        // Rounding leaves such faces a sliver of area, so "no area" is relative to its size.
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        let longest = [p[1] - p[0], p[2] - p[1], p[0] - p[2]].map(|e| e.length_squared()).into_iter().fold(0.0, f32::max);
        let normal = if cross.length() > longest * 1e-5 {
            cross.normalize()
        } else {
            corners.iter().map(|&v| Vec3::from(mesh.vertices[v as usize].normal)).sum::<Vec3>().normalize_or(Vec3::Z)
        };
        // Which island the face goes to, and its corners' UVs.
        let (island, uv): (u8, [Vec2; 3]) = match projection {
            Projection::Planar { dir, up } => {
                let dir = dir.normalize_or(Vec3::Z);
                if normal.dot(dir) >= 0.0 {
                    (0, flat(p, dir, up))
                } else {
                    (1, flat(p, -dir, up))
                }
            }
            Projection::Box => {
                let a = normal.abs();
                let (k, dir) = if a.x >= a.y && a.x >= a.z {
                    (0, Vec3::X * normal.x.signum())
                } else if a.y >= a.z {
                    (2, Vec3::Y * normal.y.signum())
                } else {
                    (4, Vec3::Z * normal.z.signum())
                };
                let side = if dir.max_element() > 0.0 { 0 } else { 1 };
                (k + side, flat(p, dir, Vec3::Y))
            }
            Projection::Cylinder { .. } if normal.dot(axis).abs() > 0.75 => {
                // Caps: flat along the axis, top and bottom apart.
                let dir = axis * normal.dot(axis).signum();
                (if dir.dot(axis) > 0.0 { 1 } else { 2 }, flat(p, dir, e1))
            }
            Projection::Cylinder { .. } => {
                let d = p.map(|q| q - centre);
                let height = d.map(|d| d.dot(axis));
                let around = unwrapped_angles(d.map(|d| d - axis * d.dot(axis)), radius, &angle);
                (0, [0, 1, 2].map(|k| Vec2::new(around[k] * radius, -height[k])))
            }
            Projection::Sphere { .. } => {
                let d = p.map(|q| q - centre);
                let around = unwrapped_angles(d.map(|d| d - axis * d.dot(axis)), radius, &angle);
                let latitude = d.map(|d| d.normalize_or_zero().dot(axis).clamp(-1.0, 1.0).asin());
                (0, [0, 1, 2].map(|k| Vec2::new(around[k] * radius, -latitude[k] * radius)))
            }
        };
        // Islands start far apart: xatlas joins faces that touch in UV space, and a box's
        // opposite sides (or a plane's front and back) would otherwise sit on top of each other.
        let uv = uv.map(|q| q * scale + Vec2::X * island as f32 * apart);
        for (k, &v) in corners.iter().enumerate() {
            let key = (v, island, [uv[k].x.to_bits(), uv[k].y.to_bits()]);
            let next = source.len() as u32;
            let local = *weld.entry(key).or_insert_with(|| {
                source.push(v);
                uvs.extend([uv[k].x, uv[k].y]);
                next
            });
            idx.push(local);
        }
    }
    (source, idx, uvs)
}

/// Two unit vectors at right angles to `axis` and each other, with `e1 x e2 = axis`.
fn frame(axis: Vec3) -> (Vec3, Vec3) {
    let hint = if axis.dot(Vec3::Y).abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let e2 = axis.cross(hint).normalize();
    let e1 = e2.cross(axis);
    (e1, e2)
}

/// Corners `p` flattened looking down `-dir`, `up` towards the top of the layout. The axes
/// keep a face's winding: a face pointing along `dir` stays counter-clockwise.
fn flat(p: [Vec3; 3], dir: Vec3, up: Vec3) -> [Vec2; 3] {
    let up = (up - dir * up.dot(dir)).try_normalize().unwrap_or_else(|| frame(dir).0);
    let right = up.cross(dir);
    // v runs down the image, so the top of the layout is the smallest v.
    p.map(|q| Vec2::new(q.dot(right), -q.dot(up)))
}

/// Angle around the axis of each corner (`radial` is the corner's offset from the axis),
/// kept within half a turn of the others so a face across the seam doesn't span the whole
/// layout. A corner on the axis itself takes the angle of the face's middle. Used with v
/// running down the image (up the axis at the top), the sides wind the same way as the
/// faces [`flat`] lays out.
fn unwrapped_angles(radial: [Vec3; 3], radius: f32, angle: &dyn Fn(Vec3) -> f32) -> [f32; 3] {
    use std::f32::consts::{PI, TAU};
    let middle = angle(radial[0] + radial[1] + radial[2]);
    let mut a = radial.map(|r| if r.length() < radius * 1e-4 { middle } else { angle(r) });
    let lowest = a.iter().cloned().fold(f32::MAX, f32::min);
    let highest = a.iter().cloned().fold(f32::MIN, f32::max);
    if highest - lowest > PI {
        for x in &mut a {
            if *x < PI {
                *x += TAU;
            }
        }
    }
    a
}

// ---------------------------------------------------------------- health

/// Side of the coverage map the health check rasterises into.
pub const MAP: usize = 512;

/// How one material's UVs hold up for painting.
#[derive(Clone)]
pub struct Health {
    /// Triangles with surface area (the ones that can take paint).
    pub surfaced: usize,
    pub islands: usize,
    /// Share of the UV square covered.
    pub used: f32,
    /// Share of the covered texels that more than one triangle claims.
    pub overlap: f32,
    /// Share of the UV area that lies outside the 0 to 1 square.
    pub outside: f32,
    /// Area-weighted mean of each triangle's stretch (long axis over short axis, 1 is none).
    pub stretch: f32,
    /// Share of the surface stretched more than 1.5 to 1.
    pub badly_stretched: f32,
    /// Texels per model unit (metres for glTF) for each texel along the texture's side: times
    /// the material's texture size, it's the density it paints at.
    pub density: f32,
    /// How much the density varies: the 90th percentile over the 10th, by area.
    pub density_spread: f32,
    /// Triangles with surface area but no UV area: paint can't land on them.
    pub collapsed: usize,
    /// Per texel of the coverage map: 0 empty, 1 one triangle, 2 overlapping.
    pub map: Vec<u8>,
}

impl Health {
    /// Fewer than one triangle in a hundred has UV area: the model has no usable UVs.
    pub fn unusable(&self) -> bool {
        self.surfaced > 0 && self.collapsed * 100 > self.surfaced * 99
    }
}

/// Check the UVs of one material's triangles.
pub fn health(mesh: &Mesh, material: usize) -> Health {
    let tris: Vec<usize> = mesh
        .submeshes
        .iter()
        .filter(|s| s.material == material)
        .flat_map(|s| {
            let first = s.index_start as usize / 3;
            first..first + s.index_count as usize / 3
        })
        .collect();

    let corner = |t: usize, c: usize| &mesh.vertices[mesh.indices[t * 3 + c] as usize];
    // Per triangle: surface area, UV area, stretch.
    let mut rows: Vec<(f32, f32, f32)> = Vec::with_capacity(tris.len());
    let mut outside_area = 0.0f64;
    let mut collapsed = 0;
    let mut surfaced = 0;
    for &t in &tris {
        let [a, b, c] = [0, 1, 2].map(|k| corner(t, k));
        let (p0, p1, p2) = (Vec3::from(a.pos), Vec3::from(b.pos), Vec3::from(c.pos));
        let (q0, q1, q2) = (Vec2::from(a.uv), Vec2::from(b.uv), Vec2::from(c.uv));
        let area = (p1 - p0).cross(p2 - p0).length() * 0.5;
        let uv_area = (q1 - q0).perp_dot(q2 - q0).abs() * 0.5;
        if area <= f32::EPSILON {
            continue;
        }
        surfaced += 1;
        if uv_area <= 1e-12 {
            collapsed += 1;
            continue;
        }
        rows.push((area, uv_area, stretch_of([p0, p1, p2], [q0, q1, q2])));
        outside_area += uv_area as f64 * (1.0 - clipped_fraction([q0, q1, q2]) as f64);
    }

    let area_sum: f64 = rows.iter().map(|r| r.0 as f64).sum();
    let uv_sum: f64 = rows.iter().map(|r| r.1 as f64).sum();
    let weighted = |f: &dyn Fn(&(f32, f32, f32)) -> f64| {
        if area_sum > 0.0 { rows.iter().map(|r| r.0 as f64 * f(r)).sum::<f64>() / area_sum } else { 0.0 }
    };
    // Capped, so a few faces seen edge-on (stretched near infinitely) don't swamp the rest.
    let stretch = weighted(&|r| r.2.min(10.0) as f64) as f32;
    let badly_stretched = weighted(&|r| if r.2 > 1.5 { 1.0 } else { 0.0 }) as f32;
    let density = if area_sum > 0.0 { (uv_sum / area_sum).sqrt() as f32 } else { 0.0 };

    // Spread of per-triangle density, by area.
    let mut dens: Vec<(f32, f32)> = rows.iter().map(|r| ((r.1 / r.0).sqrt(), r.0)).collect();
    dens.sort_by(|a, b| a.0.total_cmp(&b.0));
    let percentile = |p: f64| {
        let mut acc = 0.0;
        for &(d, a) in &dens {
            acc += a as f64;
            if acc >= p * area_sum {
                return d;
            }
        }
        dens.last().map_or(0.0, |d| d.0)
    };
    let density_spread = if dens.is_empty() { 1.0 } else { percentile(0.9) / percentile(0.1).max(f32::MIN_POSITIVE) };

    // Coverage map. A triangle laid exactly over another (alike islands stacked to share
    // their texels) is meant, so it counts once.
    let mut count = vec![0u8; MAP * MAP];
    let mut laid: HashSet<[[u32; 2]; 3]> = HashSet::with_capacity(tris.len());
    for &t in &tris {
        let mut key = [0, 1, 2].map(|k| corner(t, k).uv.map(f32::to_bits));
        key.sort_unstable();
        if !laid.insert(key) {
            continue;
        }
        let q = [0, 1, 2].map(|k| Vec2::from(corner(t, k).uv) * MAP as f32);
        raster(q, |x, y| {
            let c = &mut count[y * MAP + x];
            *c = c.saturating_add(1);
        });
    }
    let covered = count.iter().filter(|&&c| c > 0).count();
    let overlapping = count.iter().filter(|&&c| c > 1).count();
    let map = count.iter().map(|&c| c.min(2)).collect();

    let islands = {
        let all = mesh.uv_islands();
        let mut seen: Vec<u32> = tris.iter().map(|&t| all[t]).collect();
        seen.sort_unstable();
        seen.dedup();
        seen.len()
    };

    Health {
        surfaced,
        islands,
        used: covered as f32 / (MAP * MAP) as f32,
        overlap: if covered > 0 { overlapping as f32 / covered as f32 } else { 0.0 },
        outside: if uv_sum > 0.0 { (outside_area / uv_sum) as f32 } else { 0.0 },
        stretch,
        badly_stretched,
        density,
        density_spread,
        collapsed,
        map,
    }
}

/// Texture lengths per model unit over the triangles given: UV area over surface area, square
/// rooted. Times the texture size, it's texels per metre (per model unit).
pub fn density_of(mesh: &Mesh, tris: impl IntoIterator<Item = usize>) -> f32 {
    let (mut area, mut uv_area) = (0.0f64, 0.0f64);
    for t in tris {
        let [a, b, c] = [0, 1, 2].map(|k| &mesh.vertices[mesh.indices[t * 3 + k] as usize]);
        let (p0, p1, p2) = (Vec3::from(a.pos), Vec3::from(b.pos), Vec3::from(c.pos));
        let (q0, q1, q2) = (Vec2::from(a.uv), Vec2::from(b.uv), Vec2::from(c.uv));
        area += ((p1 - p0).cross(p2 - p0).length() * 0.5) as f64;
        uv_area += ((q1 - q0).perp_dot(q2 - q0).abs() * 0.5) as f64;
    }
    if area > 0.0 { (uv_area / area).sqrt() as f32 } else { 0.0 }
}

/// Each island's density against `overall`, as a value for the heat overlay: the middle for
/// the same, towards 0 for fewer texels and 1 for more, reaching the ends at four times off.
pub fn density_values(mesh: &Mesh, tris: &[usize], islands: &[u32], overall: f32) -> Vec<(usize, u8)> {
    let mut by_island: std::collections::HashMap<u32, Vec<usize>> = std::collections::HashMap::new();
    for &t in tris {
        by_island.entry(islands[t]).or_default().push(t);
    }
    let mut out = Vec::with_capacity(tris.len());
    for group in by_island.values() {
        let d = density_of(mesh, group.iter().copied());
        let t = if overall > 0.0 && d > 0.0 { 0.5 + (d / overall).log2() / 4.0 } else { 0.0 };
        let v = (t.clamp(0.0, 1.0) * 254.0) as u8 + 1;
        out.extend(group.iter().map(|&t| (t, v)));
    }
    out
}

/// The triangles given, each filled with its value, as an RGBA map `size` texels square over
/// the layout (only red counts): for lighting up islands on the model.
pub fn triangle_map(mesh: &Mesh, tris: &[(usize, u8)], size: u32) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    for &(tri, v) in tris {
        let idx = &mesh.indices[tri * 3..tri * 3 + 3];
        let t = [0, 1, 2].map(|k| Vec2::from(mesh.vertices[idx[k] as usize].uv) * size as f32);
        let den = (t[1] - t[0]).perp_dot(t[2] - t[0]);
        if den.abs() < 1e-9 {
            continue;
        }
        let lo = t[0].min(t[1]).min(t[2]).floor() - 1.0;
        let hi = t[0].max(t[1]).max(t[2]).ceil() + 1.0;
        let len = [(t[2] - t[1]).length(), (t[0] - t[2]).length(), (t[1] - t[0]).length()];
        for y in (lo.y.max(0.0) as usize)..(hi.y.min(size as f32).max(0.0) as usize) {
            for x in (lo.x.max(0.0) as usize)..(hi.x.min(size as f32).max(0.0) as usize) {
                let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                // Inside, or within a texel of an edge, so neighbours meet without a gap.
                let w = [(t[1] - c).perp_dot(t[2] - c), (t[2] - c).perp_dot(t[0] - c), (t[0] - c).perp_dot(t[1] - c)].map(|a| a / den);
                if (0..3).all(|k| w[k] * den.abs() / len[k].max(1e-6) > -1.0) {
                    let o = (y * n + x) * 4;
                    if v > out[o] {
                        out[o..o + 4].copy_from_slice(&[v, v, v, 255]);
                    }
                }
            }
        }
    }
    out
}

/// Long axis over short axis of the ellipse a circle on the surface becomes in UV space.
/// Each triangle's stretch drawn into its place in the UV square, `size` across: red is
/// 0 (none) to 255 (2.5 to 1 or worse), alpha 255 where a triangle is, a texel either side of
/// the edges too so seams don't show.
pub fn stretch_map(mesh: &Mesh, ranges: &[std::ops::Range<u32>], size: u32) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    for r in ranges {
        for tri in (r.start / 3)..(r.end / 3) {
            let idx = &mesh.indices[tri as usize * 3..tri as usize * 3 + 3];
            let p = [0, 1, 2].map(|k| Vec3::from(mesh.vertices[idx[k] as usize].pos));
            let q = [0, 1, 2].map(|k| Vec2::from(mesh.vertices[idx[k] as usize].uv));
            let s = stretch_of(p, q);
            let v = (((s - 1.0) / 1.5).clamp(0.0, 1.0) * 255.0) as u8;
            let t = q.map(|u| u * size as f32);
            let lo = t[0].min(t[1]).min(t[2]).floor() - 1.0;
            let hi = t[0].max(t[1]).max(t[2]).ceil() + 1.0;
            let den = (t[1] - t[0]).perp_dot(t[2] - t[0]);
            if den.abs() < 1e-9 {
                continue;
            }
            for y in (lo.y.max(0.0) as usize)..(hi.y.min(size as f32) as usize) {
                for x in (lo.x.max(0.0) as usize)..(hi.x.min(size as f32) as usize) {
                    let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    // Inside, or within a texel of an edge.
                    let w = [(t[1] - c).perp_dot(t[2] - c), (t[2] - c).perp_dot(t[0] - c), (t[0] - c).perp_dot(t[1] - c)].map(|a| a / den);
                    let len = [(t[2] - t[1]).length(), (t[0] - t[2]).length(), (t[1] - t[0]).length()];
                    let near = (0..3).all(|k| w[k] * den.abs() / len[k].max(1e-6) > -1.0);
                    if near {
                        let o = (y * n + x) * 4;
                        if out[o + 3] == 0 || v > out[o] {
                            out[o..o + 4].copy_from_slice(&[v, v, v, 255]);
                        }
                    }
                }
            }
        }
    }
    out
}

fn stretch_of(p: [Vec3; 3], q: [Vec2; 3]) -> f32 {
    // The triangle in its own plane.
    let e1 = p[1] - p[0];
    let e2 = p[2] - p[0];
    let x = e1.normalize_or_zero();
    let y = e1.cross(e2).cross(e1).normalize_or_zero();
    let (a, b) = (Vec2::new(e1.length(), 0.0), Vec2::new(e2.dot(x), e2.dot(y)));
    let (d1, d2) = (q[1] - q[0], q[2] - q[0]);
    // M maps surface offsets to UV offsets: M [a b] = [d1 d2].
    let det = a.x * b.y - b.x * a.y;
    if det.abs() < f32::MIN_POSITIVE {
        return 1.0;
    }
    let inv = [[b.y / det, -b.x / det], [-a.y / det, a.x / det]]; // rows of [a b]^-1
    let m = [
        [d1.x * inv[0][0] + d2.x * inv[1][0], d1.x * inv[0][1] + d2.x * inv[1][1]],
        [d1.y * inv[0][0] + d2.y * inv[1][0], d1.y * inv[0][1] + d2.y * inv[1][1]],
    ];
    // Singular values of a 2x2 matrix.
    let (p_, q_) = ((m[0][0] + m[1][1]) * 0.5, (m[0][0] - m[1][1]) * 0.5);
    let (r_, s_) = ((m[1][0] + m[0][1]) * 0.5, (m[1][0] - m[0][1]) * 0.5);
    let (h1, h2) = ((p_ * p_ + s_ * s_).sqrt(), (q_ * q_ + r_ * r_).sqrt());
    let (big, small) = (h1 + h2, (h1 - h2).abs());
    if small <= big * 1e-6 { 1e6 } else { big / small }
}

/// Share of a UV triangle's area inside the 0 to 1 square, by sampling.
fn clipped_fraction(q: [Vec2; 3]) -> f32 {
    let inside = |p: Vec2| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y);
    if q.iter().all(|&p| inside(p)) {
        return 1.0;
    }
    const N: u32 = 6;
    let (mut hit, mut total) = (0, 0);
    for i in 0..N {
        for j in 0..N - i {
            let (u, v) = ((i as f32 + 1.0 / 3.0) / N as f32, (j as f32 + 1.0 / 3.0) / N as f32);
            total += 1;
            if inside(q[0] + (q[1] - q[0]) * u + (q[2] - q[0]) * v) {
                hit += 1;
            }
        }
    }
    hit as f32 / total as f32
}

/// Every texel centre of the map inside the triangle (in texels), with a top-left rule so
/// triangles sharing an edge never both claim a texel on it.
fn raster(q: [Vec2; 3], plot: impl FnMut(usize, usize)) {
    raster_in(q, MAP, plot)
}

/// [`raster`] on a grid `n` cells square.
fn raster_in(q: [Vec2; 3], n: usize, mut plot: impl FnMut(usize, usize)) {
    let [mut a, mut b, c] = q;
    if (b - a).perp_dot(c - a) < 0.0 {
        std::mem::swap(&mut a, &mut b);
    }
    let area = (b - a).perp_dot(c - a);
    if area <= 0.0 {
        return;
    }
    let lo = a.min(b).min(c).floor().max(Vec2::ZERO);
    let hi = a.max(b).max(c).ceil().min(Vec2::splat(n as f32));
    if lo.x >= hi.x || lo.y >= hi.y {
        return;
    }
    // Edge from u to v owns its points when it's a top edge or a left edge.
    let owns = |u: Vec2, v: Vec2| {
        let d = v - u;
        (d.y == 0.0 && d.x < 0.0) || d.y > 0.0
    };
    let edges = [(b, c), (c, a), (a, b)];
    let bias: [bool; 3] = edges.map(|(u, v)| owns(u, v));
    for y in lo.y as usize..hi.y as usize {
        for x in lo.x as usize..hi.x as usize {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let inside = edges.iter().zip(bias).all(|(&(u, v), own)| {
                let w = (v - u).perp_dot(p - u);
                w > 0.0 || (w == 0.0 && own)
            });
            if inside {
                plot(x, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_uvs(mut m: Mesh) -> Mesh {
        for v in &mut m.vertices {
            v.uv = [0.0; 2];
        }
        m.has_uvs = false;
        m
    }

    #[test]
    fn unwrap_gives_a_clean_layout() {
        let mesh = no_uvs(mesh::sphere(48, 24));
        assert!(health(&mesh, 0).unusable());
        let out = run(&mesh, Mode::Unwrap, &Progress::default(), &HashSet::new()).expect("unwrap");
        assert_eq!(out.mesh.indices.len(), mesh.indices.len());
        assert_eq!(out.old_uv.len(), out.mesh.vertices.len());
        let h = health(&out.mesh, 0);
        assert_eq!(h.collapsed, 0);
        assert!(h.overlap < 0.002, "overlap {}", h.overlap);
        assert!(h.outside == 0.0, "outside {}", h.outside);
        assert!(h.used > 0.4, "used {}", h.used);
        assert!(h.stretch < 1.3, "stretch {}", h.stretch);
        // Same triangles, same places.
        for (a, b) in mesh.indices.iter().zip(&out.mesh.indices) {
            assert_eq!(mesh.vertices[*a as usize].pos, out.mesh.vertices[*b as usize].pos);
        }
    }

    /// Density agrees with the health check's, doubles when the UVs do, and the overlay puts
    /// an island at the overall density in the middle, an eighth as dense at the bottom.
    #[test]
    fn density_measures_and_colours() {
        let out = run(&no_uvs(mesh::sphere(48, 24)), Mode::Unwrap, &Progress::default(), &HashSet::new()).expect("unwrap");
        let mut mesh = out.mesh;
        let all: Vec<usize> = (0..mesh.triangle_count()).collect();
        let d = density_of(&mesh, all.iter().copied());
        assert!((d - health(&mesh, 0).density).abs() < d * 0.02, "{d} vs {}", health(&mesh, 0).density);
        let islands = mesh.uv_islands();
        let values = density_values(&mesh, &all, &islands, d);
        // The biggest island, not a sliver of the pole's flat triangles.
        let mut counts = std::collections::HashMap::new();
        for i in &islands {
            *counts.entry(*i).or_insert(0) += 1;
        }
        let first = *counts.iter().max_by_key(|(_, n)| **n).unwrap().0;
        let v = values.iter().find(|(t, _)| islands[*t] == first).unwrap().1;
        assert!((v as f32 - 128.0).abs() < 40.0, "an ordinary island lands mid-scale, got {v}");
        assert!(density_values(&mesh, &all, &islands, d * 8.0).iter().all(|(_, v)| *v == 1));
        for v in &mut mesh.vertices {
            v.uv = [v.uv[0] * 2.0, v.uv[1] * 2.0];
        }
        let doubled = density_of(&mesh, all.iter().copied());
        assert!((doubled / d - 2.0).abs() < 1e-3, "{doubled} / {d}");
    }

    /// More padding leaves less of the square to the islands, and Keep orientation only moves
    /// and scales them: every UV edge still points the way it did.
    #[test]
    fn packing_padding_and_orientation() {
        let first = run(&no_uvs(mesh::sphere(48, 24)), Mode::Unwrap, &Progress::default(), &HashSet::new()).expect("unwrap").mesh;
        let used = |padding: u32| {
            let packing = Packing { padding: Some(padding), sizes: vec![1024], ..Default::default() };
            health(&run_packed(&first, Mode::Repack, &Progress::default(), &HashSet::new(), &HashSet::new(), &packing).expect("repack").mesh, 0).used
        };
        let (tight, loose) = (used(1), used(24));
        assert!(loose < tight * 0.95, "24 texels of padding used {loose}, 1 used {tight}");

        let packing = Packing { sizes: vec![1024], keep_orientation: true, ..Default::default() };
        let out = run_packed(&first, Mode::Repack, &Progress::default(), &HashSet::new(), &HashSet::new(), &packing).expect("repack").mesh;
        let dir = |m: &Mesh, t: usize| {
            let uv = |c: usize| Vec2::from(m.vertices[m.indices[t * 3 + c] as usize].uv);
            (uv(1) - uv(0)).normalize_or_zero()
        };
        let mut checked = 0;
        for t in 0..first.triangle_count() {
            let (a, b) = (dir(&first, t), dir(&out, t));
            if a != Vec2::ZERO && b != Vec2::ZERO {
                assert!(a.dot(b) > 0.999, "triangle {t} turned: {a} -> {b}");
                checked += 1;
            }
        }
        assert!(checked > first.triangle_count() / 2);
    }

    /// An island moved off the square comes back into a gap the size it was, without landing
    /// on the others, which stay put.
    #[test]
    fn packs_into_the_gaps_at_its_own_size() {
        let mut mesh = run(&no_uvs(mesh::sphere(48, 24)), Mode::Unwrap, &Progress::default(), &HashSet::new()).expect("unwrap").mesh;
        let islands = mesh.uv_islands();
        let mut counts = HashMap::new();
        for i in &islands {
            *counts.entry(*i).or_insert(0usize) += 1;
        }
        // A middling island, so there's room for it.
        let mut by_size: Vec<(u32, usize)> = counts.into_iter().filter(|(_, n)| *n > 20).collect();
        by_size.sort_by_key(|(i, n)| (*n, *i));
        let island = by_size[by_size.len() / 2].0;
        let free: Vec<usize> = (0..mesh.triangle_count()).filter(|t| islands[*t] == island).collect();
        let before = density_of(&mesh, free.iter().copied());
        let overlap = health(&mesh, 0).overlap;
        let mut moved = HashSet::new();
        for &t in &free {
            for c in 0..3 {
                moved.insert(mesh.indices[t * 3 + c]);
            }
        }
        for v in moved {
            let uv = &mut mesh.vertices[v as usize].uv;
            *uv = [uv[0] + 5.0, uv[1] + 5.0];
        }
        let pinned: HashSet<usize> = (0..mesh.triangle_count()).filter(|t| islands[*t] != island).collect();
        let packing = Packing { sizes: vec![1024], keep_scale: true, ..Default::default() };
        let out = run_packed(&mesh, Mode::Repack, &Progress::default(), &HashSet::new(), &pinned, &packing).expect("pack").mesh;
        let after = density_of(&out, free.iter().copied());
        assert!((after / before - 1.0).abs() < 0.02, "density {before} -> {after}");
        let h = health(&out, 0);
        assert_eq!(h.outside, 0.0);
        assert!(h.overlap <= overlap + 0.0005, "overlap {overlap} -> {}", h.overlap);
        for &t in pinned.iter().take(50) {
            for c in 0..3 {
                assert_eq!(mesh.vertices[mesh.indices[t * 3 + c] as usize].uv, out.vertices[out.indices[t * 3 + c] as usize].uv);
            }
        }
    }

    /// Every projection gives every face a place of its own in the square.
    #[test]
    fn projections_give_clean_layouts() {
        let tilted = Vec3::new(0.3, 0.5, 1.0);
        let cases = [
            ("planar", Projection::Planar { dir: tilted, up: Vec3::Y }),
            ("box", Projection::Box),
            ("cylinder", Projection::Cylinder { axis: Vec3::Y }),
            ("sphere", Projection::Sphere { axis: Vec3::Z }),
        ];
        for (name, projection) in cases {
            for mesh in [no_uvs(mesh::sphere(48, 24)), mesh::cube()] {
                let out = run(&mesh, Mode::Project(projection), &Progress::default(), &HashSet::new()).expect(name);
                for (a, b) in mesh.indices.iter().zip(&out.mesh.indices) {
                    assert_eq!(mesh.vertices[*a as usize].pos, out.mesh.vertices[*b as usize].pos, "{name}");
                }
                let h = health(&out.mesh, 0);
                assert!(h.overlap < 0.002, "{name} on {} tris: overlap {} islands {}", mesh.triangle_count(), h.overlap, h.islands);
                assert!(h.outside == 0.0, "{name}: outside {}", h.outside);
                // A cube wrapped as a sphere is a thin band, which is right but fills little.
                if mesh.triangle_count() > 12 {
                    assert!(h.used > 0.2, "{name}: used {}", h.used);
                    assert!(h.collapsed * 50 < h.surfaced, "{name}: {} of {} collapsed", h.collapsed, h.surfaced);
                }
            }
        }
    }

    #[test]
    fn box_and_cylinder_keep_flat_faces_unstretched() {
        let cube = mesh::cube();
        for projection in [Projection::Box, Projection::Cylinder { axis: Vec3::Y }] {
            let out = run(&cube, Mode::Project(projection), &Progress::default(), &HashSet::new()).expect("project");
            let h = health(&out.mesh, 0);
            // Unrolling bends a flat side around the axis a little; the box keeps it exact.
            let limit = if projection == Projection::Box { 1.01 } else { 1.12 };
            assert!(h.stretch < limit, "{projection:?}: stretch {}", h.stretch);
            assert_eq!(h.islands, if projection == Projection::Box { 6 } else { 3 }, "{projection:?}");
        }
    }

    #[test]
    fn cylinder_seam_does_not_span_the_layout() {
        // Without the wrap fix, faces across the seam would stretch over the whole width.
        let out = run(&no_uvs(mesh::sphere(48, 24)), Mode::Project(Projection::Cylinder { axis: Vec3::Y }), &Progress::default(), &HashSet::new())
            .expect("cylinder");
        let h = health(&out.mesh, 0);
        assert!(h.badly_stretched < 0.25, "badly stretched {}", h.badly_stretched);
    }

    #[test]
    fn repack_keeps_island_shapes() {
        // The cube's six faces squeezed into a quarter of the square.
        let mut mesh = mesh::cube();
        for v in &mut mesh.vertices {
            v.uv = [v.uv[0] * 0.5, v.uv[1] * 0.5];
        }
        let before = health(&mesh, 0);
        let out = run(&mesh, Mode::Repack, &Progress::default(), &HashSet::new()).expect("repack");
        let after = health(&out.mesh, 0);
        assert_eq!(after.islands, before.islands);
        assert!((after.stretch - before.stretch).abs() < 0.01, "{} vs {}", before.stretch, after.stretch);
        assert!(after.used > before.used, "{} vs {}", before.used, after.used);
        assert!(after.overlap == 0.0);
    }

    #[test]
    fn health_finds_overlaps_and_spills() {
        // Two quads on the same UVs, half of each outside the square.
        let mut m = mesh::cube();
        for v in &mut m.vertices {
            v.uv = [v.uv[0] * 3.0 % 1.0, v.uv[1] * 2.0 % 1.0];
        }
        let h = health(&m, 0);
        assert!(h.overlap > 0.9, "overlap {}", h.overlap);
        let mut m = mesh::cube();
        for v in &mut m.vertices {
            v.uv = [v.uv[0] + 0.5, v.uv[1]];
        }
        let h = health(&m, 0);
        assert!(h.outside > 0.3 && h.outside < 0.7, "outside {}", h.outside);
    }

    /// A seam all the way round a sphere's middle cuts it in two; the rest stays joined.
    #[test]
    fn a_closed_seam_splits_the_surface() {
        let sphere = mesh::sphere(24, 12);
        let tris: Vec<usize> = (0..sphere.triangle_count()).collect();
        let mut seams = HashSet::new();
        for t in &tris {
            let v = [0, 1, 2].map(|c| sphere.vertices[sphere.indices[t * 3 + c] as usize].pos);
            for c in 0..3 {
                let (a, b) = (v[c], v[(c + 1) % 3]);
                if a[1].abs() < 1e-4 && b[1].abs() < 1e-4 {
                    seams.insert(edge_key(a, b));
                }
            }
        }
        assert!(!seams.is_empty(), "the sphere has an equator");
        let regions = seam_regions(&sphere, &tris, &seams);
        let distinct: HashSet<u32> = regions.iter().copied().collect();
        assert_eq!(distinct.len(), 2, "two halves");
        assert_eq!(seam_regions(&sphere, &tris, &HashSet::new()).iter().collect::<HashSet<_>>().len(), 1, "no seams, one piece");
    }

    #[test]
    fn stretch_measures_shape_not_scale() {
        let p = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let even = stretch_of(p, [Vec2::ZERO, Vec2::X * 0.1, Vec2::Y * 0.1]);
        assert!((even - 1.0).abs() < 1e-4);
        let squashed = stretch_of(p, [Vec2::ZERO, Vec2::X * 0.2, Vec2::Y * 0.1]);
        assert!((squashed - 2.0).abs() < 1e-4);
    }
}

/// The model's edges as a graph of welded corners, for marking seams a loop or a path at a
/// time.
pub struct EdgeGraph {
    points: Vec<Vec3>,
    keys: Vec<[u32; 3]>,
    index: HashMap<[u32; 3], usize>,
    /// Neighbours of each point: (point, edge length, how sharply the surface bends there, 0..1).
    adj: Vec<Vec<(usize, f32, f32)>>,
    /// Edges that cut a four-sided face in two: the longest side of both their triangles.
    /// Loops don't run along these.
    diagonals: HashSet<(usize, usize)>,
}

impl EdgeGraph {
    pub fn new(mesh: &Mesh) -> Self {
        let mut points = Vec::new();
        let mut keys = Vec::new();
        let mut index: HashMap<[u32; 3], usize> = HashMap::new();
        let mut id = |p: [f32; 3], points: &mut Vec<Vec3>, keys: &mut Vec<[u32; 3]>| {
            let k = p.map(f32::to_bits);
            *index.entry(k).or_insert_with(|| {
                points.push(Vec3::from(p));
                keys.push(k);
                points.len() - 1
            })
        };
        // Each edge's two faces' normals, to tell creases from flat runs.
        let mut faces: HashMap<(usize, usize), Vec<Vec3>> = HashMap::new();
        let mut longest: HashMap<(usize, usize), u32> = HashMap::new();
        for t in mesh.indices.chunks_exact(3) {
            let ids = [t[0], t[1], t[2]].map(|i| id(mesh.vertices[i as usize].pos, &mut points, &mut keys));
            let n = (points[ids[1]] - points[ids[0]]).cross(points[ids[2]] - points[ids[0]]).normalize_or_zero();
            let mut long = (0.0f32, (0, 0));
            for k in 0..3 {
                let (a, b) = (ids[k], ids[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                faces.entry(key).or_default().push(n);
                let len = (points[a] - points[b]).length();
                if len > long.0 {
                    long = (len, key);
                }
            }
            *longest.entry(long.1).or_default() += 1;
        }
        let diagonals = longest.into_iter().filter(|(e, count)| *count == 2 && faces.get(e).is_some_and(|f| f.len() == 2)).map(|(e, _)| e).collect();
        let mut adj = vec![Vec::new(); points.len()];
        for ((a, b), ns) in faces {
            let crease = if ns.len() >= 2 { ((1.0 - ns[0].dot(ns[1])) * 2.0).clamp(0.0, 1.0) } else { 1.0 };
            let len = (points[a] - points[b]).length();
            adj[a].push((b, len, crease));
            adj[b].push((a, len, crease));
        }
        EdgeGraph { points, keys, index, adj, diagonals }
    }

    fn edge(&self, a: usize, b: usize) -> Edge {
        let (ka, kb) = (self.keys[a], self.keys[b]);
        if ka <= kb { (ka, kb) } else { (kb, ka) }
    }

    /// Whether `edge` cuts a four-sided face in two, rather than being one of its sides.
    pub fn is_diagonal(&self, edge: Edge) -> bool {
        match (self.point_of(edge.0), self.point_of(edge.1)) {
            (Some(a), Some(b)) => self.diagonals.contains(&(a.min(b), a.max(b))),
            _ => false,
        }
    }

    fn point_of(&self, key: [u32; 3]) -> Option<usize> {
        self.index.get(&key).copied()
    }

    /// The corner nearest `p`.
    pub fn nearest(&self, p: Vec3) -> Option<usize> {
        (0..self.points.len()).min_by(|&a, &b| (self.points[a] - p).length_squared().total_cmp(&(self.points[b] - p).length_squared()))
    }

    /// The loop running through `edge`: from each end, carry on along whichever edge goes on
    /// most nearly straight, until it comes back round, reaches a border, or turns more than
    /// about 35 degrees.
    pub fn edge_loop(&self, edge: Edge) -> Vec<Edge> {
        let (Some(a), Some(b)) = (self.point_of(edge.0), self.point_of(edge.1)) else { return Vec::new() };
        let mut out = vec![self.edge(a, b)];
        for (from, to) in [(a, b), (b, a)] {
            let (mut prev, mut at) = (from, to);
            for _ in 0..100_000 {
                let dir = (self.points[at] - self.points[prev]).normalize_or_zero();
                let next = self.adj[at]
                    .iter()
                    .filter(|(n, ..)| *n != prev && !self.diagonals.contains(&(at.min(*n), at.max(*n))))
                    .map(|&(n, ..)| (n, (self.points[n] - self.points[at]).normalize_or_zero().dot(dir)))
                    .max_by(|x, y| x.1.total_cmp(&y.1));
                let Some((n, straight)) = next else { break };
                if straight < 0.82 {
                    break;
                }
                let e = self.edge(at, n);
                if out.contains(&e) {
                    break;
                }
                out.push(e);
                (prev, at) = (at, n);
            }
        }
        out
    }

    /// The cheapest run of edges from the corner nearest `from` to the corner nearest `to`,
    /// where edges along creases cost less, so a rough line drawn near a crease snaps onto it.
    pub fn trace(&self, from: Vec3, to: Vec3) -> Vec<Edge> {
        let (Some(s), Some(t)) = (self.nearest(from), self.nearest(to)) else { return Vec::new() };
        if s == t {
            return Vec::new();
        }
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let mut dist = vec![f32::INFINITY; self.points.len()];
        let mut back = vec![usize::MAX; self.points.len()];
        let mut heap = BinaryHeap::new();
        dist[s] = 0.0;
        heap.push(Reverse((0u32, s)));
        // Costs as ordered integers for the heap: fine enough for any model's scale.
        let scale = 1e6 / (self.points[s] - self.points[t]).length().max(1e-6);
        while let Some(Reverse((_, u))) = heap.pop() {
            if u == t {
                break;
            }
            for &(v, len, crease) in &self.adj[u] {
                let d = dist[u] + len * (1.0 + 3.0 * (1.0 - crease));
                if d < dist[v] {
                    dist[v] = d;
                    back[v] = u;
                    heap.push(Reverse(((d * scale).min(u32::MAX as f32) as u32, v)));
                }
            }
        }
        if back[t] == usize::MAX {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut v = t;
        while v != s {
            let u = back[v];
            out.push(self.edge(u, v));
            v = u;
        }
        out
    }
}

#[cfg(test)]
mod pinned_tests {
    use super::*;

    /// Repacking the cube with one face pinned leaves that face's UVs exactly as they were,
    /// and lays the other five where they don't overlap it.
    #[test]
    fn pinned_faces_stay_put() {
        let mesh = crate::mesh::cube();
        let pinned: HashSet<usize> = [0, 1].into_iter().collect();
        let before: Vec<[f32; 2]> = (0..6).map(|c| mesh.vertices[mesh.indices[c] as usize].uv).collect();
        let out = run_pinned(&mesh, Mode::Repack, &Progress::default(), &HashSet::new(), &pinned).unwrap();
        let after: Vec<[f32; 2]> = (0..6).map(|c| out.mesh.vertices[out.mesh.indices[c] as usize].uv).collect();
        assert_eq!(before, after);
        let h = health(&out.mesh, 0);
        assert!(h.overlap < 0.002, "overlap {}", h.overlap);
        assert_eq!(h.islands, 6);
    }
}

#[cfg(test)]
mod edge_graph_tests {
    use super::*;

    /// A loop from one edge of the sphere's equator goes all the way round it, and a trace
    /// between opposite corners of a cube's face runs along two of the cube's edges (its
    /// creases) rather than across the face.
    #[test]
    fn loops_and_traces() {
        let mesh = crate::mesh::sphere(24, 12);
        let g = EdgeGraph::new(&mesh);
        // A ring round the sphere: start on an edge along the equator and it goes all the way.
        let (mut best, mut ring) = (None, Vec::new());
        for t in mesh.indices.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (mesh.vertices[t[k] as usize].pos, mesh.vertices[t[(k + 1) % 3] as usize].pos);
                if a[1].abs() < 1e-4 && b[1].abs() < 1e-4 {
                    best = Some(edge_key(a, b));
                }
            }
        }
        if let Some(e) = best {
            ring = g.edge_loop(e);
        }
        assert_eq!(ring.len(), 24, "the equator is 24 edges round");

        let cube = crate::mesh::cube();
        let g = EdgeGraph::new(&cube);
        let path = g.trace(Vec3::new(-0.8, 0.8, 0.8), Vec3::new(0.8, 0.8, -0.8));
        // Two cube edges, not the face's diagonal: the creases are cheaper.
        assert_eq!(path.len(), 2, "{path:?}");
    }
}

/// The turn (radians) that sets a set of UV points square to the texture: the angle of their
/// tightest bounding rectangle, within a quarter turn either way, so it turns as little as it can.
pub fn straighten_angle(points: &[Vec2]) -> f32 {
    let hull = convex_hull(points);
    if hull.len() < 3 {
        return 0.0;
    }
    let mut best = (f32::MAX, 0.0f32);
    for i in 0..hull.len() {
        let e = hull[(i + 1) % hull.len()] - hull[i];
        if e.length_squared() < 1e-12 {
            continue;
        }
        let a = e.y.atan2(e.x);
        let (c, s) = (a.cos(), a.sin());
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for p in &hull {
            let q = Vec2::new(p.x * c + p.y * s, -p.x * s + p.y * c);
            lo = lo.min(q);
            hi = hi.max(q);
        }
        let area = (hi - lo).x * (hi - lo).y;
        if area < best.0 - 1e-9 {
            best = (area, a);
        }
    }
    // The same rectangle can be had a quarter turn round: take the smallest turn.
    let q = std::f32::consts::FRAC_PI_2;
    let mut a = best.1.rem_euclid(q);
    if a > q * 0.5 {
        a -= q;
    }
    a
}

fn convex_hull(points: &[Vec2]) -> Vec<Vec2> {
    let mut p: Vec<Vec2> = points.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut hull: Vec<Vec2> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

#[cfg(test)]
mod straighten_tests {
    use super::*;

    #[test]
    fn finds_the_turn() {
        // A 2 x 1 rectangle turned 20 degrees comes back by 20 degrees.
        let a = 20f32.to_radians();
        let pts: Vec<Vec2> = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)].iter().map(|&(x, y)| Vec2::from_angle(a).rotate(Vec2::new(x, y))).collect();
        assert!((straighten_angle(&pts) - a).abs() < 1e-3, "{}", straighten_angle(&pts).to_degrees());
        let square: Vec<Vec2> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        assert!(straighten_angle(&square).abs() < 1e-4);
    }
}


#[cfg(test)]
mod hard_edge_tests {
    use super::*;

    #[test]
    fn a_cube_with_split_normals_is_hard_along_its_twelve_edges() {
        // Six faces of four corners each, every face with its own normals.
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ];
        for (n, u, v) in faces {
            let (n, u, v) = (Vec3::from(n), Vec3::from(u), Vec3::from(v));
            let base = vertices.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                vertices.push(crate::mesh::Vertex { pos: (n + u * a + v * b).into(), normal: n.into(), uv: [0.0, 0.0], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
        }
        let cube = Mesh::test_mesh(vertices, indices);
        let (edges, shading) = hard_edges(&cube, 60.0);
        assert!(shading);
        assert_eq!(edges.len(), 12);
    }
}
