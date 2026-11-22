//! Laying parts of a layout flat again. **Unfold** spreads a region out from its seams (least
//! squares conformal maps, LSCM), **Relax** takes the stretch out of it (as rigid as possible,
//! ARAP), and **Straighten strip** lays a run of four-sided faces out as a straight grid. Pinned
//! points stay where they are through all of them.
//!
//! The sums are a cotangent-weighted Laplacian, solved by conjugate gradients started from the
//! layout as it is, so a small fix on a big island settles in a few rounds.

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::mesh::Mesh;
use crate::uv_edit::Topology;

/// A part of the layout to solve: its triangles over points of its own.
pub struct Region {
    /// The layout point behind each of the region's points.
    pub points: Vec<u32>,
    /// The triangles, as the region's point numbers.
    tris: Vec<[u32; 3]>,
    /// Each triangle laid flat in its own plane, at the layout's scale.
    flat: Vec<[Vec2; 3]>,
    /// The weight of the side across from each corner: half its angle's cotangent.
    weight: Vec<[f64; 3]>,
    /// Where each point sits in the layout now.
    pub uv: Vec<Vec2>,
    /// Texture lengths per model unit the solve keeps to.
    pub scale: f32,
    /// The layout runs clockwise (mirrored), so an unfold lays it out that way too.
    mirrored: bool,
}

/// The sides of a triangle, as the corners at each end, across from corner 0, 1 and 2.
const SIDES: [(usize, usize); 3] = [(1, 2), (2, 0), (0, 1)];

impl Region {
    /// The triangles `tris` of `mesh` as a region. `fallback_scale` (texture lengths per model
    /// unit) is used when the region has no area in the layout to take its scale from.
    pub fn new(mesh: &Mesh, topo: &Topology, tris: &[usize], fallback_scale: f32) -> Self {
        Self::with_points(mesh, tris, &|v| topo.point_of[v as usize], None, fallback_scale)
    }

    /// As [`Region::new`], with the point each vertex is at given by `point_of` (a point is
    /// placed at its first vertex's UV), and the scale to keep given outright by `scale`, if it is.
    pub fn with_points(mesh: &Mesh, tris: &[usize], point_of: &dyn Fn(u32) -> u32, scale: Option<f32>, fallback_scale: f32) -> Self {
        let mut first_vertex: Vec<u32> = Vec::new();
        let mut local: HashMap<u32, u32> = HashMap::new();
        let mut points = Vec::new();
        let mut out_tris = Vec::with_capacity(tris.len());
        let mut corners3 = Vec::with_capacity(tris.len());
        let (mut area_uv, mut area_3d, mut signed) = (0.0f64, 0.0f64, 0.0f64);
        for &t in tris {
            let idx = &mesh.indices[t * 3..t * 3 + 3];
            let p = [0, 1, 2].map(|k| {
                let gp = point_of(idx[k]);
                *local.entry(gp).or_insert_with(|| {
                    points.push(gp);
                    first_vertex.push(idx[k]);
                    points.len() as u32 - 1
                })
            });
            let pos = [0, 1, 2].map(|k| Vec3::from(mesh.vertices[idx[k] as usize].pos));
            let uv = [0, 1, 2].map(|k| Vec2::from(mesh.vertices[idx[k] as usize].uv));
            let twice = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]) as f64;
            area_uv += twice.abs() * 0.5;
            signed += twice;
            area_3d += ((pos[1] - pos[0]).cross(pos[2] - pos[0]).length() * 0.5) as f64;
            out_tris.push(p);
            corners3.push(pos);
        }
        let scale = scale.unwrap_or(if area_uv > 1e-14 && area_3d > 1e-14 { (area_uv / area_3d).sqrt() as f32 } else { fallback_scale });
        let uv = first_vertex.iter().map(|&v| Vec2::from(mesh.vertices[v as usize].uv)).collect();
        Self::from_parts(points, out_tris, &corners3, uv, scale, signed < 0.0)
    }

    /// A region from its triangles over points of its own (`tris`), each triangle's corners on
    /// the model (`corners`), and where each point starts in the layout (`uv`). `mirrored`: the
    /// layout runs clockwise.
    pub fn from_parts(points: Vec<u32>, tris: Vec<[u32; 3]>, corners: &[[Vec3; 3]], uv: Vec<Vec2>, scale: f32, mirrored: bool) -> Self {
        let out_tris = tris;
        let corners3 = corners;
        // Laid flat, every triangle runs anticlockwise; a layout that runs the other way gets
        // them mirrored to match, since the solve can only turn a triangle, never flip it.
        let mirror = if mirrored { -1.0 } else { 1.0 };
        let mut flat = Vec::with_capacity(out_tris.len());
        let mut weight = Vec::with_capacity(out_tris.len());
        for pos in corners3 {
            let (e1, e2) = (pos[1] - pos[0], pos[2] - pos[0]);
            let len = e1.length();
            let x = if len > 0.0 { e1 / len } else { Vec3::X };
            let n = e1.cross(e2);
            let y = n.cross(e1).normalize_or_zero();
            let f = [Vec2::ZERO, Vec2::new(len, 0.0), Vec2::new(e2.dot(x), e2.dot(y) * mirror)].map(|v| v * scale);
            let double_area = (f[1] - f[0]).perp_dot(f[2] - f[0]) as f64;
            let w = [0, 1, 2].map(|k| {
                if double_area.abs() < 1e-20 {
                    return 0.0;
                }
                let (a, b) = (f[SIDES[k].0] - f[k], f[SIDES[k].1] - f[k]);
                // Clamped so a thin, obtuse triangle can't pull the solve inside out.
                (0.5 * a.dot(b) as f64 / double_area.abs()).clamp(1e-4, 1e4)
            });
            flat.push(f);
            weight.push(w);
        }
        Region { points, tris: out_tris, flat, weight, uv, scale, mirrored }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// The region's area in the layout as it is, signed: negative when its triangles run
    /// clockwise.
    fn signed_area(&self, uv: &[Vec2]) -> f64 {
        self.tris.iter().map(|t| ((uv[t[1] as usize] - uv[t[0] as usize]).perp_dot(uv[t[2] as usize] - uv[t[0] as usize]) * 0.5) as f64).sum()
    }

    /// The area the region has on the model, at the solve's scale.
    fn flat_area(&self) -> f64 {
        self.flat.iter().map(|f| ((f[1] - f[0]).perp_dot(f[2] - f[0]) * 0.5).abs() as f64).sum()
    }

    /// The cotangent Laplacian over the region's points.
    fn laplacian(&self) -> Sparse {
        let mut m = Sparse::new(self.len());
        for (t, w) in self.tris.iter().zip(&self.weight) {
            for (k, &(i, j)) in SIDES.iter().enumerate() {
                m.add_edge(t[i] as usize, t[j] as usize, w[k]);
            }
        }
        m.finish()
    }

    /// Take the stretch out, keeping the `fixed` points where they are, over `rounds` rounds.
    /// With nothing fixed, the point nearest the middle stays put and the rest settle round it.
    pub fn relax(&self, uv: &mut [Vec2], fixed: &[bool], rounds: usize) {
        if self.len() < 3 {
            return;
        }
        let mut fixed = fixed.to_vec();
        if !fixed.iter().any(|f| *f) {
            fixed[self.nearest_middle(uv)] = true;
        }
        let lap = self.laplacian();
        let mut x: Vec<f64> = uv.iter().map(|p| p.x as f64).collect();
        let mut y: Vec<f64> = uv.iter().map(|p| p.y as f64).collect();
        let (mut bx, mut by) = (vec![0.0f64; self.len()], vec![0.0f64; self.len()]);
        for _ in 0..rounds {
            bx.iter_mut().for_each(|b| *b = 0.0);
            by.iter_mut().for_each(|b| *b = 0.0);
            for ((t, f), w) in self.tris.iter().zip(&self.flat).zip(&self.weight) {
                // The turn that best matches the triangle as it lies to its flat shape.
                let (mut a, mut b) = (0.0f64, 0.0f64);
                for (k, &(i, j)) in SIDES.iter().enumerate() {
                    let (pi, pj) = (t[i] as usize, t[j] as usize);
                    let du = (x[pi] - x[pj], y[pi] - y[pj]);
                    let dx = f[i] - f[j];
                    let dx = (dx.x as f64, dx.y as f64);
                    a += w[k] * (du.0 * dx.0 + du.1 * dx.1);
                    b += w[k] * (du.1 * dx.0 - du.0 * dx.1);
                }
                let len = (a * a + b * b).sqrt();
                let (c, s) = if len > 1e-30 { (a / len, b / len) } else { (1.0, 0.0) };
                for (k, &(i, j)) in SIDES.iter().enumerate() {
                    let dx = f[i] - f[j];
                    let (dx0, dx1) = (dx.x as f64, dx.y as f64);
                    let r = (c * dx0 - s * dx1, s * dx0 + c * dx1);
                    let (pi, pj) = (t[i] as usize, t[j] as usize);
                    bx[pi] += w[k] * r.0;
                    by[pi] += w[k] * r.1;
                    bx[pj] -= w[k] * r.0;
                    by[pj] -= w[k] * r.1;
                }
            }
            std::thread::scope(|scope| {
                scope.spawn(|| lap.solve(&bx, &mut x, &fixed, 300, 1e-7));
                lap.solve(&by, &mut y, &fixed, 300, 1e-7);
            });
        }
        for (i, p) in uv.iter_mut().enumerate() {
            *p = Vec2::new(x[i] as f32, y[i] as f32);
        }
    }

    /// Lay the region out afresh from its seams, the way it would unwrap on its own, keeping
    /// pinned points (`pins`) where they are. Without two pins it stays about where it was,
    /// at its size and turned the same way.
    pub fn unfold(&self, pins: &[bool], rounds: usize) -> Vec<Vec2> {
        let n = self.len();
        let mut uv = self.uv.clone();
        if n < 3 {
            return uv;
        }
        let orient = if self.mirrored { -1.0 } else { 1.0 };
        let mut anchors: Vec<usize> = (0..n).filter(|&i| pins[i]).collect();
        let user_pinned = anchors.len() >= 2;
        if !user_pinned {
            anchors = self.far_apart();
            // Pinned where they are, or a model's length apart if the layout has them together.
            let (a, b) = (anchors[0], anchors[1]);
            if uv[a].distance(uv[b]) < 1e-7 {
                uv[b] = uv[a] + Vec2::X * (self.flat_area().sqrt() as f32).max(1e-4);
            }
        }
        // The conformal fit, over x then y of every point: the Laplacian twice, tied together
        // by the outline's area.
        let lap = self.laplacian();
        let mut m = Sparse::new(2 * n);
        for row in 0..n {
            for k in lap.start[row]..lap.start[row + 1] {
                let (col, v) = (lap.col[k] as usize, lap.val[k]);
                m.add(row, col, v);
                m.add(n + row, n + col, v);
            }
        }
        let mut sides: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &self.tris {
            for &(i, j) in &SIDES {
                *sides.entry((t[i], t[j])).or_default() += 1;
            }
        }
        for t in &self.tris {
            for &(i, j) in &SIDES {
                let (a, b) = (t[i], t[j]);
                if sides.contains_key(&(b, a)) {
                    continue;
                }
                let (a, b) = (a as usize, b as usize);
                let h = 0.5 * orient;
                m.add(a, n + b, -h);
                m.add(n + b, a, -h);
                m.add(b, n + a, h);
                m.add(n + a, b, h);
            }
        }
        let m = m.finish();
        let mut z: Vec<f64> = uv.iter().map(|p| p.x as f64).chain(uv.iter().map(|p| p.y as f64)).collect();
        let mut fixed = vec![false; 2 * n];
        for &a in &anchors {
            fixed[a] = true;
            fixed[n + a] = true;
        }
        let zero = vec![0.0; 2 * n];
        m.solve(&zero, &mut z, &fixed, 3000, 1e-7);
        for (i, p) in uv.iter_mut().enumerate() {
            *p = Vec2::new(z[i] as f32, z[n + i] as f32);
        }
        if !user_pinned {
            // Back to its size on the model, about its middle.
            let area = self.signed_area(&uv).abs();
            if area > 1e-20 {
                let k = (self.flat_area() / area).sqrt() as f32;
                let mid = uv.iter().copied().sum::<Vec2>() / n as f32;
                uv.iter_mut().for_each(|p| *p = mid + (*p - mid) * k);
            }
            fit_onto(&mut uv, &self.uv);
        }
        let fixed: Vec<bool> = (0..n).map(|i| pins[i]).collect();
        self.relax(&mut uv, &fixed, rounds);
        uv
    }

    fn nearest_middle(&self, uv: &[Vec2]) -> usize {
        let mid = uv.iter().copied().sum::<Vec2>() / uv.len().max(1) as f32;
        (0..uv.len()).min_by(|&a, &b| uv[a].distance_squared(mid).total_cmp(&uv[b].distance_squared(mid))).unwrap_or(0)
    }

    /// Two points far apart along the region, walked over its sides, to pin while unfolding.
    fn far_apart(&self) -> Vec<usize> {
        let adj = self.neighbours();
        let far = |from: usize| {
            let mut dist = vec![f32::MAX; self.len()];
            dist[from] = 0.0;
            let mut todo = std::collections::BinaryHeap::new();
            todo.push((std::cmp::Reverse(0u32), from));
            while let Some((_, p)) = todo.pop() {
                for &(q, len) in &adj[p] {
                    let d = dist[p] + len;
                    if d < dist[q] {
                        dist[q] = d;
                        todo.push((std::cmp::Reverse((d * 1e6) as u32), q));
                    }
                }
            }
            (0..self.len()).filter(|&i| dist[i] < f32::MAX).max_by(|&a, &b| dist[a].total_cmp(&dist[b])).unwrap_or(from)
        };
        let a = far(0);
        let b = far(a);
        if a == b { vec![0, (1).min(self.len() - 1)] } else { vec![a, b] }
    }

    /// Each point's neighbours and the length of the side to them on the model.
    fn neighbours(&self) -> Vec<Vec<(usize, f32)>> {
        let mut adj = vec![Vec::new(); self.len()];
        for (t, f) in self.tris.iter().zip(&self.flat) {
            for &(i, j) in &SIDES {
                let len = f[i].distance(f[j]);
                adj[t[i] as usize].push((t[j] as usize, len));
                adj[t[j] as usize].push((t[i] as usize, len));
            }
        }
        adj
    }
}

/// Turn and move `uv` to sit as close as it can over `target` (point for point), without
/// mirroring or scaling it.
fn fit_onto(uv: &mut [Vec2], target: &[Vec2]) {
    let n = uv.len().max(1) as f32;
    let (ca, cb) = (uv.iter().copied().sum::<Vec2>() / n, target.iter().copied().sum::<Vec2>() / n);
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for (p, q) in uv.iter().zip(target) {
        let (p, q) = (*p - ca, *q - cb);
        a += (p.x * q.x + p.y * q.y) as f64;
        b += (p.x * q.y - p.y * q.x) as f64;
    }
    let angle = if a.abs() + b.abs() > 1e-20 { b.atan2(a) as f32 } else { 0.0 };
    let r = Vec2::from_angle(angle);
    for p in uv.iter_mut() {
        *p = cb + r.rotate(*p - ca);
    }
}

/// A run of four-sided faces laid out as a straight grid: each face a rectangle as long and as
/// wide as it is on the model, the run following on from the face nearest the middle. Points
/// on faces that aren't four-sided stay where they are. Gives each moved layout point and where
/// it goes.
pub fn straighten_strip(mesh: &Mesh, topo: &Topology, tris: &[usize], scale: f32) -> Vec<(u32, Vec2)> {
    let in_region: HashSet<usize> = tris.iter().copied().collect();
    // Each four-sided face as its points round it, in the order its first triangle runs.
    let mut quads: Vec<[u32; 4]> = Vec::new();
    let mut seen = HashSet::new();
    for &t in tris {
        let Some(u) = topo.partner(t) else { continue };
        if !in_region.contains(&u) || !seen.insert(t.min(u)) {
            continue;
        }
        let a = [0, 1, 2].map(|k| topo.point_of[mesh.indices[t * 3 + k] as usize]);
        let b = [0, 1, 2].map(|k| topo.point_of[mesh.indices[u * 3 + k] as usize]);
        let Some(ri) = (0..3).find(|&k| !b.contains(&a[k])) else { continue };
        let Some(&s) = b.iter().find(|p| !a.contains(p)) else { continue };
        let (r, x, y) = (a[ri], a[(ri + 1) % 3], a[(ri + 2) % 3]);
        quads.push([r, x, s, y]);
    }
    if quads.is_empty() {
        return Vec::new();
    }
    let pos = |p: u32| Vec3::from(mesh.vertices[topo.vertices(p)[0] as usize].pos);
    let uv0 = |p: u32| topo.uv(mesh, p);
    let len = |a: u32, b: u32| pos(a).distance(pos(b)) * scale;
    let mut by_side: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (q, quad) in quads.iter().enumerate() {
        for k in 0..4 {
            let (a, b) = (quad[k], quad[(k + 1) % 4]);
            by_side.entry((a.min(b), a.max(b))).or_default().push(q);
        }
    }
    // The biggest run of faces joined side to side, started from its face nearest the middle
    // of it (a bent run's middle can sit off it, in the bend).
    let mut run = vec![usize::MAX; quads.len()];
    let mut biggest = (0, 0);
    for start in 0..quads.len() {
        if run[start] != usize::MAX {
            continue;
        }
        run[start] = start;
        let (mut todo, mut size) = (vec![start], 0);
        while let Some(q) = todo.pop() {
            size += 1;
            for k in 0..4 {
                let (a, b) = (quads[q][k], quads[q][(k + 1) % 4]);
                for &n in by_side.get(&(a.min(b), a.max(b))).into_iter().flatten() {
                    if run[n] == usize::MAX {
                        run[n] = start;
                        todo.push(n);
                    }
                }
            }
        }
        if size > biggest.1 {
            biggest = (start, size);
        }
    }
    let members: Vec<usize> = (0..quads.len()).filter(|&q| run[q] == biggest.0).collect();
    let centre = |q: usize| quads[q].iter().map(|&p| uv0(p)).sum::<Vec2>() / 4.0;
    let mid = members.iter().map(|&q| centre(q)).sum::<Vec2>() / members.len() as f32;
    let first = members.iter().copied().min_by(|&a, &b| centre(a).distance_squared(mid).total_cmp(&centre(b).distance_squared(mid))).unwrap_or(0);
    let q0 = quads[first];
    // Its sides as rectangle edges, running the way the layout already did.
    let w = (len(q0[0], q0[1]) + len(q0[3], q0[2])) * 0.5;
    let h = (len(q0[1], q0[2]) + len(q0[0], q0[3])) * 0.5;
    let wound = (uv0(q0[1]) - uv0(q0[0])).perp_dot(uv0(q0[3]) - uv0(q0[0])) >= 0.0;
    let along = uv0(q0[1]) - uv0(q0[0]);
    let quarter = (along.y.atan2(along.x) / std::f32::consts::FRAC_PI_2).round() * std::f32::consts::FRAC_PI_2;
    let dir = Vec2::from_angle(quarter);
    let across = if wound { dir.perp() } else { -dir.perp() };
    let mut at: HashMap<u32, Vec2> = HashMap::new();
    at.insert(q0[0], Vec2::ZERO);
    at.insert(q0[1], dir * w);
    at.insert(q0[2], dir * w + across * h);
    at.insert(q0[3], across * h);
    let mut placed = vec![false; quads.len()];
    placed[first] = true;
    let mut todo = std::collections::VecDeque::from([first]);
    while let Some(q) = todo.pop_front() {
        let quad = quads[q];
        for k in 0..4 {
            let (a, b) = (quad[k], quad[(k + 1) % 4]);
            for &n in by_side.get(&(a.min(b), a.max(b))).into_iter().flatten() {
                if placed[n] {
                    continue;
                }
                placed[n] = true;
                todo.push_back(n);
                let nq = quads[n];
                // The neighbour's own corners: d after a, c after b, going round away from the
                // side they share.
                let Some(ia) = nq.iter().position(|&p| p == a) else { continue };
                let Some(ib) = nq.iter().position(|&p| p == b) else { continue };
                let (c, d) = if (ib + 1) % 4 == ia { (nq[(ib + 3) % 4], nq[(ia + 1) % 4]) } else { (nq[(ib + 1) % 4], nq[(ia + 3) % 4]) };
                let (pa, pb) = (at[&a], at[&b]);
                let side = pb - pa;
                let centre = (quad.iter().map(|p| at.get(p).copied().unwrap_or(pa)).sum::<Vec2>()) / 4.0;
                let mut out = side.perp().normalize_or_zero();
                if out.dot((pa + pb) * 0.5 - centre) < 0.0 {
                    out = -out;
                }
                let step = (len(b, c) + len(a, d)) * 0.5;
                at.entry(c).or_insert(pb + out * step);
                at.entry(d).or_insert(pa + out * step);
            }
        }
    }
    // Back over where the run was.
    let pts: Vec<u32> = at.keys().copied().collect();
    let n = pts.len() as f32;
    let was = pts.iter().map(|&p| uv0(p)).sum::<Vec2>() / n;
    let now = pts.iter().map(|p| at[p]).sum::<Vec2>() / n;
    pts.into_iter().map(|p| (p, at[&p] - now + was)).collect()
}

/// A symmetric matrix in compressed rows, built from its parts.
struct Sparse {
    rows: Vec<HashMap<u32, f64>>,
    start: Vec<usize>,
    col: Vec<u32>,
    val: Vec<f64>,
    diag: Vec<f64>,
}

impl Sparse {
    fn new(n: usize) -> Self {
        Sparse { rows: vec![HashMap::new(); n], start: Vec::new(), col: Vec::new(), val: Vec::new(), diag: Vec::new() }
    }

    fn add(&mut self, r: usize, c: usize, v: f64) {
        *self.rows[r].entry(c as u32).or_default() += v;
    }

    /// A side between points `i` and `j` of weight `w`, as the Laplacian has it.
    fn add_edge(&mut self, i: usize, j: usize, w: f64) {
        self.add(i, i, w);
        self.add(j, j, w);
        self.add(i, j, -w);
        self.add(j, i, -w);
    }

    fn finish(mut self) -> Self {
        let n = self.rows.len();
        self.start = Vec::with_capacity(n + 1);
        self.diag = vec![0.0; n];
        self.start.push(0);
        for (r, row) in std::mem::take(&mut self.rows).into_iter().enumerate() {
            let mut row: Vec<(u32, f64)> = row.into_iter().collect();
            row.sort_unstable_by_key(|e| e.0);
            for (c, v) in row {
                if c as usize == r {
                    self.diag[r] = v;
                }
                self.col.push(c);
                self.val.push(v);
            }
            self.start.push(self.col.len());
        }
        self
    }

    fn mul(&self, x: &[f64], out: &mut [f64]) {
        for (r, o) in out.iter_mut().enumerate() {
            let mut s = 0.0;
            for k in self.start[r]..self.start[r + 1] {
                s += self.val[k] * x[self.col[k] as usize];
            }
            *o = s;
        }
    }

    /// Solve this times `x` = `b` for the rows not `fixed`, the fixed ones keeping the values
    /// `x` comes in with. Conjugate gradients, scaled by the diagonal, from `x` as it is.
    fn solve(&self, b: &[f64], x: &mut [f64], fixed: &[bool], rounds: usize, tolerance: f64) {
        let n = x.len();
        let mut r = vec![0.0; n];
        self.mul(x, &mut r);
        for i in 0..n {
            r[i] = if fixed[i] { 0.0 } else { b[i] - r[i] };
        }
        let inv: Vec<f64> = self.diag.iter().map(|d| if d.abs() > 1e-30 { 1.0 / d } else { 1.0 }).collect();
        // Done once the leftover is this small a part of what there was to solve, or of the
        // leftover it started with when the right-hand side is nothing.
        let scale = b.iter().zip(fixed).filter(|(_, f)| !**f).map(|(v, _)| v * v).sum::<f64>().sqrt().max(r.iter().map(|v| v * v).sum::<f64>().sqrt());
        let mut z: Vec<f64> = r.iter().zip(&inv).map(|(r, i)| r * i).collect();
        let mut p = z.clone();
        let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let mut ap = vec![0.0; n];
        for _ in 0..rounds {
            if r.iter().map(|v| v * v).sum::<f64>().sqrt() <= tolerance * scale {
                break;
            }
            self.mul(&p, &mut ap);
            for i in 0..n {
                if fixed[i] {
                    ap[i] = 0.0;
                }
            }
            let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
            if pap.abs() < 1e-300 {
                break;
            }
            let alpha = rz / pap;
            for i in 0..n {
                x[i] += alpha * p[i];
                r[i] -= alpha * ap[i];
            }
            for i in 0..n {
                z[i] = r[i] * inv[i];
            }
            let next: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
            let beta = next / rz;
            rz = next;
            for i in 0..n {
                p[i] = z[i] + beta * p[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;

    /// A grid of `n` x `n` squares, bent up the middle like an open book, with UVs given by `uv`.
    fn book(n: u32, uv: impl Fn(f32, f32) -> [f32; 2]) -> Mesh {
        let mut vertices = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
                let pos = if u <= 0.5 { [u, 0.0, v] } else { [0.5, u - 0.5, v] };
                vertices.push(Vertex { pos, normal: [0.0, 1.0, 0.0], uv: uv(u, v), tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut indices = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                let b = a + n + 1;
                indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        let mut m = Mesh::test_mesh(vertices, indices);
        m.has_uvs = true;
        m
    }

    fn stretch(mesh: &Mesh, uv: &[Vec2], region: &Region) -> f32 {
        // How far each side's length in the layout is from its length on the model, at the
        // region's scale, worst first.
        let _ = mesh;
        let mut worst = 0.0f32;
        for (t, f) in region.tris.iter().zip(&region.flat) {
            for &(i, j) in &SIDES {
                let l_uv = uv[t[i] as usize].distance(uv[t[j] as usize]);
                let l_3d = f[i].distance(f[j]);
                if l_3d > 0.0 {
                    worst = worst.max((l_uv / l_3d - 1.0).abs());
                }
            }
        }
        worst
    }

    #[test]
    fn relax_takes_the_stretch_out_of_a_squashed_layout() {
        // The bent book laid out as if flat, then squashed hard along one side.
        let m = book(8, |u, v| [u * u, v * 0.5]);
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let region = Region::new(&m, &topo, &tris, 1.0);
        let before = stretch(&m, &region.uv, &region);
        let mut uv = region.uv.clone();
        region.relax(&mut uv, &vec![false; region.len()], 20);
        let after = stretch(&m, &uv, &region);
        assert!(after < before * 0.25, "stretch {before} -> {after}");
        assert!(after < 0.05, "an open book flattens without stretch: {after}");
    }

    #[test]
    fn a_layout_that_runs_clockwise_relaxes_and_unfolds_without_folding() {
        let m = book(8, |u, v| [-(u * u), v * 0.5]);
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let region = Region::new(&m, &topo, &tris, 1.0);
        assert!(region.signed_area(&region.uv) < 0.0);
        let mut uv = region.uv.clone();
        region.relax(&mut uv, &vec![false; region.len()], 20);
        assert!(stretch(&m, &uv, &region) < 0.05, "relaxed: {}", stretch(&m, &uv, &region));
        let uv = region.unfold(&vec![false; region.len()], 10);
        assert!(stretch(&m, &uv, &region) < 0.05, "unfolded: {}", stretch(&m, &uv, &region));
        // No triangle turned over.
        for t in &region.tris {
            let [a, b, c] = t.map(|i| uv[i as usize]);
            assert!((b - a).perp_dot(c - a) < 0.0);
        }
    }

    #[test]
    fn relax_keeps_pins_where_they_are() {
        let m = book(6, |u, v| [u * u, v]);
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let region = Region::new(&m, &topo, &tris, 1.0);
        let mut fixed = vec![false; region.len()];
        fixed[0] = true;
        fixed[5] = true;
        let mut uv = region.uv.clone();
        region.relax(&mut uv, &fixed, 10);
        assert_eq!(uv[0], region.uv[0]);
        assert_eq!(uv[5], region.uv[5]);
    }

    #[test]
    fn unfold_lays_a_crumpled_layout_flat_where_it_was() {
        // Every point scattered: unfold has only the model to go on.
        let m = book(8, |u, v| [0.3 + ((u * 37.0 + v * 11.0).sin() * 0.05), 0.4 + ((u * 13.0 - v * 29.0).cos() * 0.05)]);
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let region = Region::new(&m, &topo, &tris, 0.25);
        let uv = region.unfold(&vec![false; region.len()], 10);
        assert!(stretch(&m, &uv, &region) < 0.05, "stretch {}", stretch(&m, &uv, &region));
        let mid = uv.iter().copied().sum::<Vec2>() / uv.len() as f32;
        let was = region.uv.iter().copied().sum::<Vec2>() / uv.len() as f32;
        assert!(mid.distance(was) < 1e-3, "stays where it was: {mid} vs {was}");
        assert!(region.signed_area(&uv) * region.signed_area(&region.uv) >= 0.0, "not mirrored");
    }

    #[test]
    fn unfold_keeps_two_pins() {
        let m = book(6, |u, v| [u * u, v]);
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let region = Region::new(&m, &topo, &tris, 1.0);
        let mut pins = vec![false; region.len()];
        pins[0] = true;
        pins[region.len() - 1] = true;
        let uv = region.unfold(&pins, 5);
        assert_eq!(uv[0], region.uv[0]);
        assert_eq!(uv[region.len() - 1], region.uv[region.len() - 1]);
    }

    #[test]
    fn a_wavy_strip_comes_out_straight() {
        // A belt of 8 x 1 quads, laid out along a wave.
        let n = 8u32;
        let mut vertices = Vec::new();
        for y in 0..=1 {
            for x in 0..=n {
                let (u, v) = (x as f32 / n as f32, y as f32 * 0.1);
                let wave = (u * 6.0).sin() * 0.1;
                vertices.push(Vertex { pos: [u, 0.0, v], normal: [0.0, 1.0, 0.0], uv: [u, v + wave], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut indices = Vec::new();
        for x in 0..n {
            let (a, b) = (x, x + n + 1);
            indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
        let mut m = Mesh::test_mesh(vertices, indices);
        m.has_uvs = true;
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let moved = straighten_strip(&m, &topo, &tris, 1.0);
        assert_eq!(moved.len(), 18, "every point of the belt");
        let at: HashMap<u32, Vec2> = moved.into_iter().collect();
        // Both rails level, the belt as long and as wide as on the model.
        let rail = |y: u32| (0..=n).map(|x| at[&topo.point_of[(y * (n + 1) + x) as usize]]).collect::<Vec<_>>();
        for y in 0..=1 {
            let r = rail(y);
            assert!(r.iter().all(|p| (p.y - r[0].y).abs() < 1e-5), "rail {y} level: {r:?}");
            assert!((r[n as usize].x - r[0].x - 1.0).abs() < 1e-4);
        }
        assert!(((rail(1)[0].y - rail(0)[0].y).abs() - 0.1).abs() < 1e-5);
    }
}

#[cfg(test)]
mod timing {
    use super::*;
    use crate::mesh::Vertex;

    /// `cargo test --release uv_solve::timing -- --ignored --nocapture`: Relax and Unfold on one
    /// island of 180,000 triangles.
    #[test]
    #[ignore]
    fn a_big_island() {
        for n in [100u32, 300] {
            big(n);
        }
    }

    fn big(n: u32) {
        let mut vertices = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
                let a = u * 3.0;
                vertices.push(Vertex { pos: [a.cos(), a.sin(), v * 2.0], normal: [0.0, 1.0, 0.0], uv: [u * u, v], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut indices = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                let b = a + n + 1;
                indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        let m = Mesh::test_mesh(vertices, indices);
        let topo = Topology::new(&m, &m.uv_islands());
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let t0 = std::time::Instant::now();
        let region = Region::new(&m, &topo, &tris, 1.0);
        let t1 = std::time::Instant::now();
        let mut uv = region.uv.clone();
        region.relax(&mut uv, &vec![false; region.len()], 12);
        let t2 = std::time::Instant::now();
        let _ = region.unfold(&vec![false; region.len()], 12);
        let t3 = std::time::Instant::now();
        eprintln!("{} triangles: region {:?}, relax {:?}, unfold {:?}", tris.len(), t1 - t0, t2 - t1, t3 - t2);
    }
}
