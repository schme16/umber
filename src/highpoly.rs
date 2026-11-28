//! Baking from a high-poly model. For every texel of the game model's UV layout, a ray leaves
//! its surface from `reach` outside, heading in along the normal to `reach` inside, and the
//! first surface of the detailed model it meets gives that texel its normal (turned into the
//! game model's tangent space, for the normal map) and a point to work occlusion, curvature
//! and thickness out from (see [`crate::bake`]).
//!
//! The rays run on every core through a bounding-volume tree of the high-poly triangles.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use glam::{Vec2, Vec3, Vec4};

use crate::mesh::Mesh;

/// The detailed model, ready to be traced against.
pub struct HighPoly {
    pub path: PathBuf,
    pub mesh: Mesh,
    bvh: Bvh,
    /// Each triangle's colour ID: its material when there are several, otherwise the
    /// separate piece of the model it's part of.
    ids: Vec<u16>,
}

impl HighPoly {
    pub fn load(path: &Path) -> Result<Self> {
        let mesh = crate::mesh::load_with(path, false)?;
        Ok(Self::from_mesh(path.to_path_buf(), mesh))
    }

    pub fn from_mesh(path: PathBuf, mesh: Mesh) -> Self {
        let bvh = Bvh::build(&mesh);
        let ids = triangle_ids(&mesh);
        Self { path, mesh, bvh, ids }
    }

    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(|| self.mesh.name.clone(), |n| n.to_string_lossy().into_owned())
    }

    /// The smoothed normal at a point on a triangle.
    fn normal(&self, tri: u32, u: f32, v: f32) -> Vec3 {
        let i = tri as usize * 3;
        let idx = &self.mesh.indices[i..i + 3];
        let vert = |k: usize| &self.mesh.vertices[idx[k] as usize];
        let n = Vec3::from(vert(0).normal) * (1.0 - u - v) + Vec3::from(vert(1).normal) * u + Vec3::from(vert(2).normal) * v;
        if n.length_squared() > 1e-12 {
            return n.normalize();
        }
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(vert(k).pos));
        (b - a).cross(c - a).normalize_or(Vec3::Z)
    }
}

// ---------------------------------------------------------------- colour IDs

/// No ID: nothing of the model at that texel.
pub const NO_ID: u16 = u16::MAX;

/// Each triangle's colour ID: its material when the model has several, otherwise which
/// separate piece (triangles joined through shared corners) it belongs to.
pub fn triangle_ids(mesh: &Mesh) -> Vec<u16> {
    let tris = mesh.triangle_count();
    if mesh.materials.len() > 1 {
        return (0..tris).map(|t| mesh.material_of(t).min(NO_ID as usize - 1) as u16).collect();
    }
    // Corners at the same place are one corner, whatever their normals and UVs say.
    let (lo, hi) = mesh.bounds();
    let scale = (1u32 << 20) as f32 / (hi - lo).max_element().max(1e-6);
    let mut weld = std::collections::HashMap::with_capacity(mesh.vertices.len());
    let corner: Vec<u32> = mesh
        .vertices
        .iter()
        .map(|v| {
            let q = ((Vec3::from(v.pos) - lo) * scale).round().as_ivec3();
            let next = weld.len() as u32;
            *weld.entry([q.x, q.y, q.z]).or_insert(next)
        })
        .collect();
    let mut parent: Vec<u32> = (0..weld.len() as u32).collect();
    fn root(parent: &mut [u32], mut a: u32) -> u32 {
        while parent[a as usize] != a {
            parent[a as usize] = parent[parent[a as usize] as usize];
            a = parent[a as usize];
        }
        a
    }
    for t in mesh.indices.chunks_exact(3) {
        let a = root(&mut parent, corner[t[0] as usize]);
        for &k in &t[1..] {
            let b = root(&mut parent, corner[k as usize]);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    // Pieces numbered in the order they first appear, so the same model gives the same IDs.
    let mut number = std::collections::HashMap::new();
    mesh.indices
        .chunks_exact(3)
        .map(|t| {
            let r = root(&mut parent, corner[t[0] as usize]);
            let next = number.len().min(NO_ID as usize - 1) as u16;
            *number.entry(r).or_insert(next)
        })
        .collect()
}

/// A colour for an ID, spread round the colour wheel so neighbours differ.
pub fn id_colour(id: u16) -> [u8; 3] {
    if id == NO_ID {
        return [0, 0, 0];
    }
    let h = (id as f32 * 0.618_034).fract() * 6.0;
    let (s, v) = (0.65, 0.92);
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8]
}

/// Per texel of the game model's layout: the colour ID of its own piece there (for when
/// there's no high-poly model), and how far up the model the texel is (0 at its lowest point,
/// 255 at its highest).
pub fn layout_ids(low: &Mesh, ranges: &[Range<u32>], size: u32) -> (Vec<u16>, Vec<u8>) {
    let ids = triangle_ids(low);
    let s = size as usize;
    let fsize = size as f32;
    let mut out = vec![NO_ID; s * s];
    let mut heights = vec![0u8; s * s];
    let (blo, bhi) = low.bounds();
    let span = (bhi.y - blo.y).max(1e-6);
    for r in ranges {
        for tri in (r.start / 3)..(r.end / 3) {
            let idx = &low.indices[tri as usize * 3..tri as usize * 3 + 3];
            let uv = [0, 1, 2].map(|k| Vec2::from(low.vertices[idx[k] as usize].uv) * fsize);
            let ys = [0, 1, 2].map(|k| low.vertices[idx[k] as usize].pos[1]);
            let area = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]);
            if area.abs() < 1e-12 {
                continue;
            }
            let (lo, hi) = (uv[0].min(uv[1]).min(uv[2]), uv[0].max(uv[1]).max(uv[2]));
            let (x0, y0) = ((lo.x - 0.5).ceil().max(0.0) as i64, (lo.y - 0.5).ceil().max(0.0) as i64);
            let (x1, y1) = (((hi.x - 0.5).floor() as i64).min(s as i64 - 1), ((hi.y - 0.5).floor() as i64).min(s as i64 - 1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let l0 = (uv[2] - uv[1]).perp_dot(c - uv[1]) / area;
                    let l1 = (uv[0] - uv[2]).perp_dot(c - uv[2]) / area;
                    if l0 >= -1e-5 && l1 >= -1e-5 && 1.0 - l0 - l1 >= -1e-5 {
                        let i = y as usize * s + x as usize;
                        out[i] = ids[tri as usize];
                        let up = (ys[0] * l0 + ys[1] * l1 + ys[2] * (1.0 - l0 - l1) - blo.y) / span;
                        heights[i] = (up.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
            }
        }
    }
    (out, heights)
}

// ---------------------------------------------------------------- the tree

#[derive(Clone, Copy)]
struct Node {
    lo: Vec3,
    hi: Vec3,
    /// A leaf's first triangle, or an inner node's left child (the right one follows it).
    start: u32,
    /// Triangles in a leaf; 0 for an inner node.
    count: u32,
}

pub(crate) struct Bvh {
    nodes: Vec<Node>,
    /// Corners of each triangle, in the tree's order.
    tris: Vec<[Vec3; 3]>,
    /// Each of those triangles' number in the mesh.
    ids: Vec<u32>,
    /// And the other way: where each of the mesh's triangles sits in the tree's order.
    slots: Vec<u32>,
}

const LEAF: usize = 4;

impl Bvh {
    pub(crate) fn build(mesh: &Mesh) -> Self {
        let corners: Vec<[Vec3; 3]> =
            mesh.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| Vec3::from(mesh.vertices[t[k] as usize].pos))).collect();
        let centre: Vec<Vec3> = corners.iter().map(|c| (c[0] + c[1] + c[2]) / 3.0).collect();
        let mut ids: Vec<u32> = (0..corners.len() as u32).collect();
        let bounds = |ids: &[u32]| {
            ids.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &i| {
                let c = &corners[i as usize];
                (lo.min(c[0]).min(c[1]).min(c[2]), hi.max(c[0]).max(c[1]).max(c[2]))
            })
        };
        let (lo, hi) = bounds(&ids);
        let mut nodes = vec![Node { lo, hi, start: 0, count: ids.len() as u32 }];
        let mut todo = vec![0usize];
        while let Some(n) = todo.pop() {
            let Node { start, count, .. } = nodes[n];
            if (count as usize) <= LEAF {
                continue;
            }
            let span = &mut ids[start as usize..(start + count) as usize];
            // Split at the middle triangle along the axis the centres spread furthest.
            let (clo, chi) = span.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &i| {
                (lo.min(centre[i as usize]), hi.max(centre[i as usize]))
            });
            let ext = chi - clo;
            let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
            let mid = span.len() / 2;
            span.select_nth_unstable_by(mid, |&a, &b| centre[a as usize][axis].total_cmp(&centre[b as usize][axis]));
            let left = nodes.len() as u32;
            for (s, c) in [(start, mid as u32), (start + mid as u32, count - mid as u32)] {
                let (lo, hi) = bounds(&ids[s as usize..(s + c) as usize]);
                nodes.push(Node { lo, hi, start: s, count: c });
            }
            nodes[n].start = left;
            nodes[n].count = 0;
            todo.push(left as usize);
            todo.push(left as usize + 1);
        }
        let tris = ids.iter().map(|&i| corners[i as usize]).collect();
        let mut slots = vec![0u32; ids.len()];
        for (slot, &i) in ids.iter().enumerate() {
            slots[i as usize] = slot as u32;
        }
        Self { nodes, tris, ids, slots }
    }

    /// The nearest triangle the ray meets between 0 and `tmax`, either side counted: its
    /// number in the mesh, the distance and the barycentric u and v.
    pub(crate) fn nearest(&self, o: Vec3, d: Vec3, tmax: f32) -> Option<(u32, f32, f32, f32)> {
        // A ray straight along an axis would give 0 x infinity in the box test; nudge it.
        let tiny = |x: f32| if x.abs() < 1e-12 { 1e-12f32.copysign(x) } else { x };
        let inv = Vec3::new(tiny(d.x), tiny(d.y), tiny(d.z)).recip();
        let mut best: Option<(u32, f32, f32, f32)> = None;
        let mut far = tmax;
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if slab(node, o, inv) > far {
                continue;
            }
            if node.count == 0 {
                let (a, b) = (&self.nodes[node.start as usize], &self.nodes[node.start as usize + 1]);
                let (ta, tb) = (slab(a, o, inv), slab(b, o, inv));
                // Nearer child on top, so it's looked at first.
                let (first, second, tf, ts) = if ta <= tb { (node.start, node.start + 1, ta, tb) } else { (node.start + 1, node.start, tb, ta) };
                if ts <= far && top < 64 {
                    stack[top] = second;
                    top += 1;
                }
                if tf <= far && top < 64 {
                    stack[top] = first;
                    top += 1;
                }
                continue;
            }
            for k in node.start..node.start + node.count {
                let [a, b, c] = self.tris[k as usize];
                let (e1, e2) = (b - a, c - a);
                let p = d.cross(e2);
                let det = e1.dot(p);
                if det.abs() < 1e-20 {
                    continue;
                }
                let inv_det = 1.0 / det;
                let s = o - a;
                // A little slack, so a ray down an edge two triangles share can't slip
                // between them.
                const SLACK: f32 = 1e-5;
                let u = s.dot(p) * inv_det;
                if !(-SLACK..=1.0 + SLACK).contains(&u) {
                    continue;
                }
                let q = s.cross(e1);
                let v = d.dot(q) * inv_det;
                if v < -SLACK || u + v > 1.0 + SLACK {
                    continue;
                }
                let t = e2.dot(q) * inv_det;
                if t >= 0.0 && t <= far {
                    far = t;
                    best = Some((self.ids[k as usize], t, u, v));
                }
            }
        }
        best
    }

    /// The nearest point to `p` on any triangle facing the way `facing` does (a face turned
    /// more than 90 degrees from it is passed over, so the back of a thin plate is never taken
    /// for its front), no further off than `reach`: the triangle's number in the mesh, the
    /// distance and the barycentric u and v. `hint` is a triangle to measure first, such as the
    /// last texel's, which makes most searches start with a tight bound.
    pub(crate) fn closest(&self, p: Vec3, facing: Vec3, reach: f32, hint: Option<u32>) -> Option<(u32, f32, f32, f32)> {
        let mut best: Option<(u32, f32, f32, f32)> = None;
        let mut far2 = reach * reach;
        let consider = |slot: usize, far2: &mut f32, best: &mut Option<(u32, f32, f32, f32)>| {
            let [a, b, c] = self.tris[slot];
            if (b - a).cross(c - a).dot(facing) <= 0.0 {
                return;
            }
            let (q, u, v) = closest_on_triangle(p, a, b, c);
            let d2 = (q - p).length_squared();
            if d2 < *far2 {
                *far2 = d2;
                *best = Some((self.ids[slot], d2, u, v));
            }
        };
        if let Some(slot) = hint.and_then(|h| self.slot_of(h)) {
            consider(slot, &mut far2, &mut best);
            // A touch more, so a neighbour exactly as near still wins on its own merits.
            far2 *= 1.0001;
        }
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if box_distance2(node, p) > far2 {
                continue;
            }
            if node.count == 0 {
                let (a, b) = (node.start, node.start + 1);
                let (da, db) = (box_distance2(&self.nodes[a as usize], p), box_distance2(&self.nodes[b as usize], p));
                let (first, second, df, ds) = if da <= db { (a, b, da, db) } else { (b, a, db, da) };
                if ds <= far2 && top < 64 {
                    stack[top] = second;
                    top += 1;
                }
                if df <= far2 && top < 64 {
                    stack[top] = first;
                    top += 1;
                }
            } else {
                for slot in node.start as usize..(node.start + node.count) as usize {
                    consider(slot, &mut far2, &mut best);
                }
            }
        }
        best.map(|(t, d2, u, v)| (t, d2.sqrt(), u, v))
    }

    /// Where triangle `tri` of the mesh sits in the tree's order.
    fn slot_of(&self, tri: u32) -> Option<usize> {
        self.slots.get(tri as usize).map(|&s| s as usize)
    }
}

/// How far `p` is from the node's box, squared (0 inside it).
fn box_distance2(n: &Node, p: Vec3) -> f32 {
    let d = (n.lo - p).max(p - n.hi).max(Vec3::ZERO);
    d.length_squared()
}

/// The nearest point to `p` on the triangle a, b, c, with its barycentric u (towards b) and v
/// (towards c). Ericson's region test, from Real-Time Collision Detection.
pub(crate) fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, f32, f32) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 0.0, 0.0);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let u = d1 / (d1 - d3);
        return (a + ab * u, u, 0.0);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let v = d2 / (d2 - d6);
        return (a + ac * v, 0.0, v);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, 1.0 - w, w);
    }
    let denom = 1.0 / (va + vb + vc);
    let (u, v) = (vb * denom, vc * denom);
    (a + ab * u + ac * v, u, v)
}

/// Where the ray enters the node's box, or infinity if it misses.
fn slab(n: &Node, o: Vec3, inv: Vec3) -> f32 {
    let t1 = (n.lo - o) * inv;
    let t2 = (n.hi - o) * inv;
    let near = t1.min(t2).max_element().max(0.0);
    let far = t1.max(t2).min_element();
    if near <= far { near } else { f32::INFINITY }
}

// ---------------------------------------------------------------- tracing the layout

/// What came back from the rays, besides the rows handed over as they finished.
pub struct Traced {
    /// RGBA tangent-space normal, OpenGL convention (+Y towards the top of the image), alpha
    /// 255 where the game model covers the texel.
    pub normal_map: Vec<u8>,
    /// Texels the game model covers, and how many of those found nothing within reach.
    /// The colour ID of the high-poly surface each texel's ray met ([`NO_ID`] for none).
    pub ids: Vec<u16>,
    /// How far out (above 128) or in (below) the high-poly surface is from the game model's,
    /// over the reach either side: 255 is a full reach out, 0 a full reach in.
    pub height: Vec<u8>,
    pub covered: usize,
    pub missed: usize,
}

/// Rows traced at once. Each band's points are handed over and dropped before the next, so
/// an 8K map never holds more than this many rows of floats.
const CHUNK_ROWS: u32 = 256;
/// Rows each thread takes at a time.
const BAND_ROWS: u32 = 8;

/// Trace the triangles in `ranges` of `low` (one texture set) at `size` texels a side.
/// `rows(y, count, points, normals)` gets each finished band: per texel, the point on the
/// high-poly model and its normal (w is 1 where the game model covers the texel).
pub fn trace(low: &Mesh, ranges: &[Range<u32>], high: &HighPoly, size: u32, reach: f32, mut rows: impl FnMut(u32, u32, &[[f32; 4]], &[[f32; 4]])) -> Traced {
    let s = size as usize;
    let fsize = size as f32;
    // Each triangle of the layout, listed under every band of rows it touches.
    let bands = size.div_ceil(BAND_ROWS) as usize;
    let mut in_band: Vec<Vec<u32>> = vec![Vec::new(); bands];
    for r in ranges {
        for tri in (r.start / 3)..(r.end / 3) {
            let idx = &low.indices[tri as usize * 3..tri as usize * 3 + 3];
            let ys = idx.iter().map(|&i| low.vertices[i as usize].uv[1] * fsize);
            let (y0, y1) = ys.fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
            if !(y1 >= 0.0 && y0 < fsize) {
                continue;
            }
            let first = (y0.max(0.0) as u32 / BAND_ROWS) as usize;
            let last = ((y1.min(fsize - 1.0)) as u32 / BAND_ROWS) as usize;
            for b in in_band.iter_mut().take(last.min(bands - 1) + 1).skip(first) {
                b.push(tri);
            }
        }
    }

    let mut normal_map = [128u8, 128, 255, 0].repeat(s * s);
    let mut ids = vec![NO_ID; s * s];
    let mut height = vec![128u8; s * s];
    let (mut covered, mut missed) = (0usize, 0usize);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut points = vec![[0f32; 4]; CHUNK_ROWS as usize * s];
    let mut normals = vec![[0f32; 4]; CHUNK_ROWS as usize * s];
    for y0 in (0..size).step_by(CHUNK_ROWS as usize) {
        let count = CHUNK_ROWS.min(size - y0);
        let n = count as usize * s;
        points[..n].fill([0.0; 4]);
        normals[..n].fill([0.0; 4]);
        let band_len = BAND_ROWS as usize * s;
        let nm = &mut normal_map[y0 as usize * s * 4..(y0 as usize * s + n) * 4];
        let id_rows = &mut ids[y0 as usize * s..y0 as usize * s + n];
        let height_rows = &mut height[y0 as usize * s..y0 as usize * s + n];
        let work: Vec<_> = points[..n]
            .chunks_mut(band_len)
            .zip(normals[..n].chunks_mut(band_len))
            .zip(nm.chunks_mut(band_len * 4))
            .zip(id_rows.chunks_mut(band_len))
            .zip(height_rows.chunks_mut(band_len))
            .enumerate()
            .map(|(k, ((((p, nrm), m), id), h))| (y0 / BAND_ROWS + k as u32, p, nrm, m, id, h))
            .collect();
        let work = Mutex::new(work);
        let totals = Mutex::new((0usize, 0usize));
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let (mut cov, mut miss) = (0, 0);
                    loop {
                        let Some((band, p, nrm, m, id, h)) = work.lock().unwrap_or_else(|e| e.into_inner()).pop() else { break };
                        let (c, mi) = trace_band(low, high, size, reach, band, &in_band[band as usize], p, nrm, m, id, h);
                        cov += c;
                        miss += mi;
                    }
                    let mut t = totals.lock().unwrap_or_else(|e| e.into_inner());
                    t.0 += cov;
                    t.1 += miss;
                });
            }
        });
        let (c, m) = totals.into_inner().unwrap_or_else(|e| e.into_inner());
        covered += c;
        missed += m;
        rows(y0, count, &points[..n], &normals[..n]);
    }
    Traced { normal_map, ids, height, covered, missed }
}

/// One band of rows: every texel the band's triangles cover, traced.
#[allow(clippy::too_many_arguments)]
fn trace_band(
    low: &Mesh,
    high: &HighPoly,
    size: u32,
    reach: f32,
    band: u32,
    tris: &[u32],
    points: &mut [[f32; 4]],
    normals: &mut [[f32; 4]],
    normal_map: &mut [u8],
    ids: &mut [u16],
    heights: &mut [u8],
) -> (usize, usize) {
    let s = size as usize;
    let fsize = size as f32;
    let row0 = band * BAND_ROWS;
    let rows = (points.len() / s) as u32;
    let (mut covered, mut missed) = (0, 0);
    for &tri in tris {
        let idx = &low.indices[tri as usize * 3..tri as usize * 3 + 3];
        let v = [0, 1, 2].map(|k| &low.vertices[idx[k] as usize]);
        let uv = v.map(|v| Vec2::from(v.uv) * fsize);
        let area = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]);
        if area.abs() < 1e-12 {
            continue;
        }
        let (lo, hi) = (uv[0].min(uv[1]).min(uv[2]), uv[0].max(uv[1]).max(uv[2]));
        let x0 = (lo.x - 0.5).ceil().max(0.0) as u32;
        let x1 = ((hi.x - 0.5).floor() as i64).min(size as i64 - 1);
        let y0 = ((lo.y - 0.5).ceil().max(row0 as f32)) as u32;
        let y1 = ((hi.y - 0.5).floor() as i64).min((row0 + rows) as i64 - 1);
        if x1 < x0 as i64 || y1 < y0 as i64 {
            continue;
        }
        for y in y0..=y1 as u32 {
            for x in x0..=x1 as u32 {
                let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                // Each corner's weight is the share of the triangle on the far side of it.
                let l0 = (uv[2] - uv[1]).perp_dot(c - uv[1]) / area;
                let l1 = (uv[0] - uv[2]).perp_dot(c - uv[2]) / area;
                let l2 = 1.0 - l0 - l1;
                const EPS: f32 = -1e-5;
                if l0 < EPS || l1 < EPS || l2 < EPS {
                    continue;
                }
                let w = [l0, l1, l2];
                let pick = |f: &dyn Fn(usize) -> Vec3| -> Vec3 { f(0) * w[0] + f(1) * w[1] + f(2) * w[2] };
                let p = pick(&|k| Vec3::from(v[k].pos));
                let n = pick(&|k| Vec3::from(v[k].normal)).normalize_or(Vec3::Z);
                let t4: Vec4 = (0..3).map(|k| Vec4::from(v[k].tangent) * w[k]).sum();
                let sign = if v[0].tangent[3] < 0.0 { -1.0 } else { 1.0 };

                let i = (y - row0) as usize * s + x as usize;
                covered += 1;
                let (hp, mut hn) = match high.bvh.nearest(p + n * reach, -n, reach * 2.0) {
                    Some((ht, t, u, vv)) => {
                        ids[i] = high.ids[ht as usize];
                        // Out from the game model's surface is up: the ray started a reach out.
                        let up = (reach - t) / reach;
                        heights[i] = ((up * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                        (p + n * reach - n * t, high.normal(ht, u, vv))
                    }
                    None => {
                        missed += 1;
                        (p, n)
                    }
                };
                // Detail modelled with its normals inside out still faces the way the game
                // model does.
                if hn.dot(n) < 0.0 {
                    hn = -hn;
                }
                points[i] = [hp.x, hp.y, hp.z, 1.0];
                normals[i] = [hn.x, hn.y, hn.z, 1.0];
                let t = (t4.truncate() - n * n.dot(t4.truncate())).normalize_or(n.any_orthonormal_vector());
                let b_up = -n.cross(t) * sign;
                let nt = Vec3::new(hn.dot(t), hn.dot(b_up), hn.dot(n)).normalize_or(Vec3::Z);
                let px = &mut normal_map[i * 4..i * 4 + 4];
                px[0] = ((nt.x * 0.5 + 0.5) * 255.0).round() as u8;
                px[1] = ((nt.y * 0.5 + 0.5) * 255.0).round() as u8;
                px[2] = ((nt.z * 0.5 + 0.5) * 255.0).round() as u8;
                px[3] = 255;
            }
        }
    }
    (covered, missed)
}

/// How far the rays reach by default: a share of the game model's size.
pub const DEFAULT_REACH: f32 = 0.02;

#[cfg(test)]
mod tests {
    use super::*;

    /// A sphere with bumps pushed out of it, as a stand-in for a sculpt.
    fn bumpy(segments: u32, rings: u32) -> Mesh {
        let mut m = crate::mesh::sphere(segments, rings);
        for v in &mut m.vertices {
            let p = Vec3::from(v.pos);
            let bump = 1.0 + 0.08 * ((p.x * 9.0).sin() * (p.y * 9.0).sin() * (p.z * 9.0).sin()).abs();
            v.pos = (p * bump).to_array();
        }
        crate::mesh::compute_normals(&mut m.vertices, &m.indices);
        m
    }

    /// A tube of `sides` flat faces, smooth normals, its UVs wrapped once round.
    fn tube(sides: u32) -> Mesh {
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        for i in 0..=sides {
            let a = i as f32 / sides as f32 * std::f32::consts::TAU;
            let (c, s) = (a.cos(), a.sin());
            for y in [0.0f32, 1.0] {
                verts.push(crate::mesh::Vertex { pos: [c, y - 0.5, s], normal: [c, 0.0, s], uv: [i as f32 / sides as f32, 1.0 - y], tangent: [0.0; 4] });
            }
        }
        for i in 0..sides {
            let (b0, t0, b1, t1) = (i * 2, i * 2 + 1, i * 2 + 2, i * 2 + 3);
            indices.extend([b0, t0, b1, b1, t0, t1]);
        }
        Mesh::test_mesh(verts, indices)
    }

    /// A coarse tube baked against a fine one reads flat in the basis Godot, Unreal and Blender
    /// rebuild from the same mesh (MikkTSpace): the texel normals sit on +Z, not tilted round the tube.
    #[test]
    fn a_low_poly_tube_bakes_flat_in_the_engine_basis() {
        let low = tube(8);
        let ranges = [0..low.indices.len() as u32];
        let high = HighPoly::from_mesh(PathBuf::from("tube"), tube(256));
        let t = trace(&low, &ranges, &high, 128, 0.1, |_, _, _, _| {});
        let px: Vec<&[u8]> = t.normal_map.chunks_exact(4).filter(|p| p[3] == 255).collect();
        assert!(px.len() > 128 * 128 / 2);
        let flat = px.iter().filter(|p| p[2] > 250).count() as f32 / px.len() as f32;
        let mean_x = px.iter().map(|p| p[0] as f32 - 127.5).sum::<f32>() / px.len() as f32;
        println!("tube flat {flat:.4} mean x {mean_x:.3}");
        assert!(flat > 0.95, "the tube is flat in tangent space: {flat}");
        assert!(mean_x.abs() < 1.5, "and not leaning to one side: {mean_x}");
    }

    #[test]
    fn separate_pieces_get_their_own_ids() {
        // Two cubes side by side, no materials: two pieces.
        let mut m = crate::mesh::cube();
        let n = m.vertices.len() as u32;
        let more: Vec<_> = m.vertices.iter().map(|v| crate::mesh::Vertex { pos: [v.pos[0] + 5.0, v.pos[1], v.pos[2]], ..*v }).collect();
        m.vertices.extend(more);
        let idx: Vec<u32> = m.indices.iter().map(|i| i + n).collect();
        m.indices.extend(idx);
        let ids = triangle_ids(&m);
        assert_eq!(ids[0], 0);
        assert!(ids[..12].iter().all(|&i| i == 0), "the cube's faces are joined at the corners");
        assert!(ids[12..].iter().all(|&i| i == 1));
        assert_ne!(id_colour(0), id_colour(1));
    }

    #[test]
    fn rays_find_the_nearest_triangle() {
        let high = HighPoly::from_mesh(PathBuf::from("sphere"), crate::mesh::sphere(64, 32));
        let hit = high.bvh.nearest(Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, -1.0), 10.0).expect("hits the sphere");
        assert!((hit.1 - 2.0).abs() < 0.01, "front of the unit sphere is 2 away, got {}", hit.1);
        assert!(high.bvh.nearest(Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, -1.0), 1.5).is_none(), "out of reach");
        assert!(high.bvh.nearest(Vec3::new(0.0, 3.0, 3.0), Vec3::new(0.0, 0.0, -1.0), 10.0).is_none(), "passes above");
    }

    #[test]
    fn a_smooth_copy_bakes_flat_and_bumps_do_not() {
        let mut low = crate::mesh::sphere(32, 16);
        crate::mesh::compute_tangents(&mut low.vertices, &low.indices);
        let ranges = [0..low.indices.len() as u32];
        let flat_of = |high: &HighPoly| {
            let mut rows_seen = 0;
            let t = trace(&low, &ranges, high, 128, 0.1, |_, n, _, _| rows_seen += n);
            assert_eq!(rows_seen, 128);
            let px: Vec<&[u8]> = t.normal_map.chunks_exact(4).filter(|p| p[3] == 255).collect();
            assert!(px.len() > 128 * 128 / 2, "the sphere covers most of its layout");
            assert_eq!(t.missed, 0, "everything within reach");
            px.iter().filter(|p| p[2] > 250).count() as f32 / px.len() as f32
        };
        let smooth = HighPoly::from_mesh(PathBuf::from("smooth"), crate::mesh::sphere(128, 64));
        let bumps = HighPoly::from_mesh(PathBuf::from("bumps"), bumpy(256, 128));
        let (a, b) = (flat_of(&smooth), flat_of(&bumps));
        assert!(a > 0.95, "a finer sphere is all but flat in tangent space: {a}");
        assert!(b < a - 0.2, "the bumps tilt the normals: {b} vs {a}");
    }
}
