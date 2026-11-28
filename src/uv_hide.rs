//! **Hide seams**: Auto unwrap's own cutting, which puts the cuts where a player won't see
//! them. xatlas can't be told where cutting costs more, so the pieces are found here and xatlas
//! only packs them.
//!
//! 1. Every edge gets a price for cutting it: its length, times how much it shows. Edges show
//!    less in a crease, underneath, round the back (turned away from the view the unwrap was
//!    started from) and where the model hides them from itself (rays cast out from each face).
//! 2. The surface is split at sharp creases and marked seams: those cuts are free.
//! 3. Each part is cut open as cheaply as it can be to lie flat: everything is joined by its
//!    dearest edges first (a spanning tree of the faces), and what that leaves uncut, trimmed of
//!    loose ends, is the cut: a barrel body opens along one line down the back.
//! 4. Each piece is laid flat (least squares conformal, then as rigid as possible). Where it
//!    stretches too much, a cut runs from the worst spot to the edge along the cheapest way;
//!    as a last resort the piece is split in two along its cheapest edges.

use std::collections::{BinaryHeap, HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::highpoly::Bvh;
use crate::mesh::Mesh;
use crate::unwrap::{Edge, Progress, edge_key};
use crate::uv_solve::Region;

/// Bends sharper than this are cut for nothing: a seam there hides in the crease.
const CREASE: f32 = 60.0;
/// Rays cast from each face to see how hidden it is.
const RAYS: usize = 16;
/// Cuts added to take the stretch out of one piece before it is split instead.
const MOST_RELIEF_CUTS: usize = 10;
/// The most a piece's faces may differ in size from the model on average (log of the ratio).
const MOST_SPREAD: f32 = 0.18;
/// The most a piece's faces may be squashed out of shape on average (long side over short, 1
/// is none).
const MOST_SHAPE: f32 = 1.1;
/// Longer than this many times its width, and longer than [`LONGEST_OVERALL`] times the side
/// of a square as big as the whole surface, a piece is halved across so it packs well (a tube
/// opened along its length). Planks and trims are long too, but short beside the whole.
const LONGEST: f32 = 4.0;
const LONGEST_OVERALL: f32 = 1.5;
/// How many times a piece may be split in two.
const MOST_SPLITS: u32 = 6;

/// A part laid flat: its triangles, their corners as points of the piece, and where each
/// point lies.
type Piece = (Vec<u32>, Vec<[u32; 3]>, Vec<Vec2>);
/// Per piece, the new vertex made for each of its points and source vertices.
type Made = Vec<HashMap<(u32, u32), u32>>;

/// Which way is up, and which way the player looks from (none: no back to prefer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hints {
    pub up: Vec3,
    pub front: Option<Vec3>,
}

impl Default for Hints {
    fn default() -> Self {
        Self { up: Vec3::Y, front: None }
    }
}

/// One edge between welded points.
struct EdgeInfo {
    ends: [u32; 3 - 1],
    /// Faces on it, by local triangle number, and the corner the edge starts from in each.
    faces: Vec<(u32, u8)>,
    /// What cutting it costs: its length times how much it shows.
    cost: f32,
    /// Cut whatever happens: a marked seam, a crease, an edge of the surface, or one that
    /// doesn't join exactly two faces the same way round.
    hard: bool,
}

struct Surface {
    /// Each triangle's corners as welded points.
    corner: Vec<[u32; 3]>,
    pos: Vec<[Vec3; 3]>,
    normal: Vec<Vec3>,
    area: Vec<f32>,
    /// Each triangle's three edges (from corner c to c + 1).
    edges_of: Vec<[u32; 3]>,
    /// Triangles with two corners at one point (a pole's slivers): left out of the cutting
    /// and laid with whichever piece they touch.
    sliver: Vec<bool>,
    /// The side of a square as big as the whole surface.
    side: f32,
    edges: Vec<EdgeInfo>,
}

/// Lay out `tris` of `mesh` with the cuts hidden. Returns, like the projections, the source
/// vertex of each new vertex, three indices per triangle (in the order given) and two UV
/// floats per vertex, in model units, each piece apart from the others.
pub fn charts(mesh: &Mesh, tris: &[usize], seams: &HashSet<Edge>, hints: Hints, progress: &Progress, span: (f32, f32)) -> (Vec<u32>, Vec<u32>, Vec<f32>) {
    let tell = |f: f32| progress.reach(span.0 + (span.1 - span.0) * f);
    let surface = Surface::new(mesh, tris, seams, hints);
    tell(0.35);
    // Parts between hard cuts.
    let parts = surface.parts();
    let total = parts.iter().map(Vec::len).sum::<usize>().max(1);
    // Parts lay flat on their own, so they share out over the cores: each worker takes the
    // next waiting part (biggest first, so the long ones start early), and a part split in two
    // goes back on the list.
    struct Queue {
        todo: Vec<(Vec<u32>, u32)>,
        busy: usize,
        done_tris: usize,
        pieces: Vec<Piece>,
    }
    let mut todo: Vec<(Vec<u32>, u32)> = parts.into_iter().map(|p| (p, 0)).collect();
    todo.sort_by_key(|(p, _)| p.len());
    let queue = std::sync::Mutex::new(Queue { todo, busy: 0, done_tris: 0, pieces: Vec::new() });
    let wake = std::sync::Condvar::new();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let (part, splits) = {
                    let mut q = queue.lock().expect("queue");
                    loop {
                        if progress.is_cancelled() {
                            wake.notify_all();
                            return;
                        }
                        if let Some(next) = q.todo.pop() {
                            q.busy += 1;
                            break next;
                        }
                        if q.busy == 0 {
                            wake.notify_all();
                            return;
                        }
                        q = wake.wait(q).expect("queue");
                    }
                };
                let laid = surface.lay_flat(&part, splits >= MOST_SPLITS).map_err(|how| surface.split(&part, how));
                let mut q = queue.lock().expect("queue");
                match laid {
                    Ok((points, uv)) => {
                        q.done_tris += part.len();
                        tell(0.35 + 0.6 * q.done_tris as f32 / total as f32);
                        q.pieces.push((part, points, uv));
                    }
                    Err(halves) => q.todo.extend(halves.into_iter().map(|h| (h, splits + 1))),
                }
                q.busy -= 1;
                wake.notify_all();
            });
        }
    });
    let mut pieces = queue.into_inner().expect("queue").pieces;
    // The same layout every time, whichever worker finished first.
    pieces.sort_by_key(|(part, ..)| part.iter().copied().min());
    assemble(mesh, tris, &surface, &pieces)
}

impl Surface {
    fn new(mesh: &Mesh, tris: &[usize], seams: &HashSet<Edge>, hints: Hints) -> Self {
        let mut weld: HashMap<[u32; 3], u32> = HashMap::new();
        let mut corner = Vec::with_capacity(tris.len());
        let mut pos = Vec::with_capacity(tris.len());
        for &t in tris {
            let p = [0, 1, 2].map(|c| mesh.vertices[mesh.indices[t * 3 + c] as usize].pos);
            corner.push(p.map(|p| {
                let n = weld.len() as u32;
                // Adding nothing turns -0 into 0, so they weld.
                *weld.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(n)
            }));
            pos.push(p.map(Vec3::from));
        }
        let (normal, area): (Vec<Vec3>, Vec<f32>) = pos
            .iter()
            .map(|p| {
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                (n.normalize_or_zero(), n.length() * 0.5)
            })
            .unzip();
        let seen = shows(mesh, tris, &pos, &normal, hints);
        let mut index: HashMap<(u32, u32), u32> = HashMap::new();
        let mut edges: Vec<EdgeInfo> = Vec::new();
        let mut edges_of = vec![[0u32; 3]; tris.len()];
        let sliver: Vec<bool> = corner.iter().map(|c| c[0] == c[1] || c[1] == c[2] || c[2] == c[0]).collect();
        for k in (0..tris.len()).filter(|&k| !sliver[k]) {
            for c in 0..3 {
                let (a, b) = (corner[k][c], corner[k][(c + 1) % 3]);
                let key = (a.min(b), a.max(b));
                let e = *index.entry(key).or_insert_with(|| {
                    edges.push(EdgeInfo { ends: [key.0, key.1], faces: Vec::new(), cost: 0.0, hard: false });
                    edges.len() as u32 - 1
                });
                edges[e as usize].faces.push((k as u32, c as u8));
                edges_of[k][c] = e;
            }
        }
        let crease = CREASE.to_radians().cos();
        for e in &mut edges {
            let (k0, c0) = e.faces[0];
            let p = pos[k0 as usize];
            let (a, b) = (p[c0 as usize], p[(c0 as usize + 1) % 3]);
            let len = a.distance(b);
            let marked = seams.contains(&edge_key(a.to_array(), b.to_array()));
            if e.faces.len() != 2 || marked {
                e.hard = true;
                e.cost = 0.0;
                continue;
            }
            let (k1, c1) = e.faces[1];
            // A face with no area (a pole's sliver) goes with its neighbour: it has nothing to
            // show and no way to face.
            if a == b || area[k0 as usize] <= 0.0 || area[k1 as usize] <= 0.0 {
                e.cost = 0.0;
                continue;
            }
            // Joined the same way round: the second face runs the edge backwards.
            let same_way = corner[k0 as usize][c0 as usize] == corner[k1 as usize][(c1 as usize + 1) % 3];
            let bend = normal[k0 as usize].dot(normal[k1 as usize]);
            e.hard = !same_way || bend < crease;
            // A softer bend hides a seam partly: between 15° and the crease, less and less.
            let angle = bend.clamp(-1.0, 1.0).acos().to_degrees();
            let soft = ((angle - 15.0) / (CREASE - 15.0)).clamp(0.0, 1.0);
            let show = 0.5 * (seen[k0 as usize] + seen[k1 as usize]);
            e.cost = len * (0.03 + show) * (1.0 - 0.8 * soft * soft * (3.0 - 2.0 * soft));
        }
        let side = area.iter().sum::<f32>().sqrt();
        Surface { corner, pos, normal, area, edges_of, sliver, side, edges }
    }

    /// Triangles joined by edges that aren't hard cuts.
    fn parts(&self) -> Vec<Vec<u32>> {
        let mut uf = UnionFind::new(self.corner.len());
        for e in self.edges.iter().filter(|e| !e.hard) {
            uf.join(e.faces[0].0 as usize, e.faces[1].0 as usize);
        }
        let mut groups = uf.groups(0..self.corner.len());
        for g in &mut groups {
            g.retain(|&k| !self.sliver[k as usize]);
        }
        groups.retain(|g| !g.is_empty());
        groups
    }

    /// The cuts that open `part` out into one piece: the edges a spanning tree of its faces
    /// over its dearest edges leaves out, trimmed of loose ends.
    fn cut_graph(&self, part: &[u32], inside: &HashSet<u32>) -> HashSet<u32> {
        // Edges inside the part that two of its faces share, dearest first.
        let mut inner: Vec<u32> = part
            .iter()
            .flat_map(|&k| self.edges_of[k as usize])
            .filter(|&e| self.joins(e, inside))
            .collect();
        inner.sort_unstable();
        inner.dedup();
        inner.sort_by(|&a, &b| self.edges[b as usize].cost.total_cmp(&self.edges[a as usize].cost).then(a.cmp(&b)));
        let local: HashMap<u32, usize> = part.iter().enumerate().map(|(i, &k)| (k, i)).collect();
        let mut uf = UnionFind::new(part.len());
        let mut cut: HashSet<u32> = HashSet::new();
        for &e in &inner {
            let f = &self.edges[e as usize].faces;
            if !uf.join(local[&f[0].0], local[&f[1].0]) {
                cut.insert(e);
            }
        }
        // Trim: a cut edge with an end nothing else is cut or open at goes back.
        let mut degree: HashMap<u32, u32> = HashMap::new();
        let open = |e: u32| !self.joins(e, inside);
        let border: Vec<u32> = {
            let mut b: Vec<u32> = part.iter().flat_map(|&k| self.edges_of[k as usize]).filter(|&e| open(e)).collect();
            b.sort_unstable();
            b.dedup();
            b
        };
        for &e in cut.iter().chain(&border) {
            for v in self.edges[e as usize].ends {
                *degree.entry(v).or_default() += 1;
            }
        }
        let mut by_point: HashMap<u32, Vec<u32>> = HashMap::new();
        for &e in &cut {
            for v in self.edges[e as usize].ends {
                by_point.entry(v).or_default().push(e);
            }
        }
        let mut loose: Vec<u32> = degree.iter().filter(|(_, d)| **d == 1).map(|(v, _)| *v).collect();
        while let Some(v) = loose.pop() {
            let Some(list) = by_point.get(&v) else { continue };
            let Some(&e) = list.iter().find(|e| cut.contains(e)) else { continue };
            cut.remove(&e);
            for w in self.edges[e as usize].ends {
                let d = degree.entry(w).or_default();
                *d = d.saturating_sub(1);
                if *d == 1 {
                    loose.push(w);
                }
            }
        }
        if cut.is_empty() && border.is_empty() {
            // Closed all round and with no handles (a ball): one cheap edge opens it, and the
            // stretch it lays out with brings more cuts from the worst spots.
            if let Some(&e) = inner.last() {
                cut.insert(e);
            }
        }
        cut
    }

    /// Edge `e` joins two faces of the part across a soft edge.
    fn joins(&self, e: u32, inside: &HashSet<u32>) -> bool {
        let info = &self.edges[e as usize];
        !info.hard && info.faces.len() == 2 && inside.contains(&info.faces[0].0) && inside.contains(&info.faces[1].0)
    }

    /// Lay `part` flat in one piece: its corners as points of the piece, and where each point
    /// lies. `Err` when it can't without too much stretch and should be split (unless `last`).
    #[allow(clippy::type_complexity)]
    fn lay_flat(&self, part: &[u32], last: bool) -> Result<(Vec<[u32; 3]>, Vec<Vec2>), Split> {
        let inside: HashSet<u32> = part.iter().copied().collect();
        let mut cut = self.cut_graph(part, &inside);
        let mut best: Option<(f32, Vec<[u32; 3]>, Vec<Vec2>)> = None;
        let mut stale = 0;
        for round in 0..=MOST_RELIEF_CUTS {
            let (points, welded) = self.points(part, &inside, &cut);
            let uv = self.solve(part, &points);
            let check = self.check(part, &points, &uv);
            let better = best.as_ref().is_none_or(|(b, ..)| check.badness < *b * 0.9);
            if best.as_ref().is_none_or(|(b, ..)| check.badness < *b) {
                best = Some((check.badness, points.clone(), uv.clone()));
            }
            if check.badness <= 0.0 {
                break;
            }
            // Cuts that don't help soon won't: split it instead.
            stale = if better { 0 } else { stale + 1 };
            if stale >= 2 {
                break;
            }
            // Cut from the worst point to the nearest open edge, the cheapest way.
            let Some(from) = check.worst.map(|p| welded[p as usize]) else { break };
            let Some(path) = self.cheapest_to_edge(part, &inside, &cut, from) else { break };
            if path.is_empty() || round == MOST_RELIEF_CUTS {
                break;
            }
            cut.extend(path);
        }
        let (badness, points, uv) = best.ok_or(Split::ByFacing)?;
        if !last && part.len() >= 8 {
            if badness > 0.0 {
                return Err(Split::ByFacing);
            }
            // Long and thin packs badly (a tube opened along its length): halve it across.
            if let Some(along) = long_way(&points, &uv, self.side * LONGEST_OVERALL) {
                let t: Vec<f32> = points.iter().map(|p| p.iter().map(|&q| uv[q as usize].dot(along)).sum::<f32>() / 3.0).collect();
                return Err(Split::Across(t));
            }
        }
        Ok((points, uv))
    }

    /// Each corner of `part` as a point of the piece: corners at one welded point share a
    /// point while the faces between them are joined by edges not cut. Also each piece
    /// point's welded point.
    fn points(&self, part: &[u32], inside: &HashSet<u32>, cut: &HashSet<u32>) -> (Vec<[u32; 3]>, Vec<u32>) {
        let local: HashMap<u32, usize> = part.iter().enumerate().map(|(i, &k)| (k, i)).collect();
        let mut uf = UnionFind::new(part.len() * 3);
        for (i, &k) in part.iter().enumerate() {
            for c in 0..3 {
                let e = self.edges_of[k as usize][c];
                if cut.contains(&e) || !self.joins(e, inside) {
                    continue;
                }
                let info = &self.edges[e as usize];
                let (other, oc) = if info.faces[0].0 == k { info.faces[1] } else { info.faces[0] };
                let j = local[&other];
                // This face runs the edge c -> c+1; the other runs it backwards, oc -> oc+1.
                uf.join(i * 3 + c, j * 3 + (oc as usize + 1) % 3);
                uf.join(i * 3 + (c + 1) % 3, j * 3 + oc as usize);
            }
        }
        let mut id: HashMap<usize, u32> = HashMap::new();
        let mut welded = Vec::new();
        let corners = part
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                [0, 1, 2].map(|c| {
                    let r = uf.root(i * 3 + c);
                    *id.entry(r).or_insert_with(|| {
                        welded.push(self.corner[k as usize][c]);
                        welded.len() as u32 - 1
                    })
                })
            })
            .collect();
        (corners, welded)
    }

    /// Lay the piece flat, at its size on the model.
    fn solve(&self, part: &[u32], points: &[[u32; 3]]) -> Vec<Vec2> {
        let n = points.iter().flatten().max().map_or(0, |m| *m as usize + 1);
        // A start: flat along the piece's mean facing, so the solve settles quickly.
        let mean = part.iter().map(|&k| self.normal[k as usize] * self.area[k as usize]).sum::<Vec3>().normalize_or(Vec3::Z);
        let x = mean.any_orthonormal_vector();
        let y = mean.cross(x);
        let mut start = vec![Vec2::ZERO; n];
        for (i, &k) in part.iter().enumerate() {
            for c in 0..3 {
                let p = self.pos[k as usize][c];
                start[points[i][c] as usize] = Vec2::new(p.dot(x), p.dot(y));
            }
        }
        let corners: Vec<[Vec3; 3]> = part.iter().map(|&k| self.pos[k as usize]).collect();
        let region = Region::from_parts((0..n as u32).collect(), points.to_vec(), &corners, start, 1.0, false);
        if n < 3 {
            return region.uv;
        }
        region.unfold(&vec![false; n], 40)
    }

    /// How far the piece is from lying flat well.
    fn check(&self, part: &[u32], points: &[[u32; 3]], uv: &[Vec2]) -> Check {
        let n = uv.len();
        let total: f32 = part.iter().map(|&k| self.area[k as usize]).sum::<f32>().max(1e-20);
        let flat_total: f32 = points.iter().map(|t| tri_area(uv, t).abs()).sum::<f32>().max(1e-20);
        let k_area = total / flat_total;
        let (mut flipped, mut stretched, mut spread, mut shape) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut point_log = vec![(0.0f32, 0.0f32); n];
        for (i, &k) in part.iter().enumerate() {
            let a3 = self.area[k as usize];
            if a3 < total * 1e-7 {
                continue;
            }
            let a2 = tri_area(uv, &points[i]) * k_area;
            if a2 <= 0.0 {
                flipped += a3;
            }
            let ratio = (a2.max(1e-12) / a3).ln();
            spread += ratio.abs() * a3;
            shape += shape_stretch(self.pos[k as usize], points[i].map(|q| uv[q as usize])).min(4.0) * a3;
            if ratio.abs() > 1.1 {
                stretched += a3;
            }
            for &p in &points[i] {
                let e = &mut point_log[p as usize];
                e.0 += ratio * a3;
                e.1 += a3;
            }
        }
        let overlap = overlap(points, uv);
        // On average a face may be about a fifth bigger or smaller than it should, and a few
        // three times.
        // A little overlap is often the model's own (faces doubled back on each other), which
        // no cut fixes.
        let badness = (flipped / total - 0.0005).max(0.0)
            + (stretched / total - 0.02).max(0.0)
            + (spread / total - MOST_SPREAD).max(0.0)
            + (shape / total - MOST_SHAPE).max(0.0)
            + (overlap - 0.01).max(0.0);
        // The point that lies flattest, or most spread, on average: where a cut does most.
        let worst = (0..n)
            .filter(|&p| point_log[p].1 > 0.0)
            .max_by(|&a, &b| (point_log[a].0 / point_log[a].1).abs().total_cmp(&(point_log[b].0 / point_log[b].1).abs()))
            .map(|p| p as u32);
        Check { badness, worst }
    }

    /// The cheapest run of edges from welded point `from` to an edge of the piece (a cut, or
    /// the part's own edge), over edges not cut yet.
    fn cheapest_to_edge(&self, part: &[u32], inside: &HashSet<u32>, cut: &HashSet<u32>, from: u32) -> Option<Vec<u32>> {
        let mut adj: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
        let mut on_edge: HashSet<u32> = HashSet::new();
        let mut seen_edges = HashSet::new();
        for &k in part {
            for e in self.edges_of[k as usize] {
                if !seen_edges.insert(e) {
                    continue;
                }
                let [a, b] = self.edges[e as usize].ends;
                if cut.contains(&e) || !self.joins(e, inside) {
                    on_edge.insert(a);
                    on_edge.insert(b);
                } else {
                    adj.entry(a).or_default().push((b, e));
                    adj.entry(b).or_default().push((a, e));
                }
            }
        }
        if on_edge.contains(&from) {
            // Already on an edge: the worst point is there, cut into the piece from it instead
            // by the cheapest single edge.
            return adj.get(&from)?.iter().min_by(|a, b| self.edges[a.1 as usize].cost.total_cmp(&self.edges[b.1 as usize].cost)).map(|&(_, e)| vec![e]);
        }
        let mut dist: HashMap<u32, f32> = HashMap::new();
        let mut back: HashMap<u32, (u32, u32)> = HashMap::new();
        let mut heap = BinaryHeap::new();
        dist.insert(from, 0.0);
        heap.push((std::cmp::Reverse(Ordered(0.0)), from));
        while let Some((std::cmp::Reverse(Ordered(d)), v)) = heap.pop() {
            if d > dist[&v] {
                continue;
            }
            if on_edge.contains(&v) {
                let mut path = Vec::new();
                let mut at = v;
                while let Some(&(prev, e)) = back.get(&at) {
                    path.push(e);
                    at = prev;
                }
                return Some(path);
            }
            for &(w, e) in adj.get(&v).map(Vec::as_slice).unwrap_or(&[]) {
                let nd = d + self.edges[e as usize].cost + 1e-6;
                if dist.get(&w).is_none_or(|&old| nd < old) {
                    dist.insert(w, nd);
                    back.insert(w, (v, e));
                    heap.push((std::cmp::Reverse(Ordered(nd)), w));
                }
            }
        }
        None
    }

    /// `part` in two, each facing its own way, with the line between along the cheapest
    /// edges it can find (a few rounds of each face taking the side that costs least).
    fn split(&self, part: &[u32], how: Split) -> Vec<Vec<u32>> {
        let mean = part.iter().map(|&k| self.normal[k as usize] * self.area[k as usize]).sum::<Vec3>().normalize_or(Vec3::Z);
        // Across a long piece: each side of the middle, the line free to wander to cheap edges
        // within a fifth of the length either way.
        let across = match how {
            Split::Across(t) => {
                let mut sorted = t.clone();
                sorted.sort_by(f32::total_cmp);
                let middle = sorted[sorted.len() / 2];
                let band = ((sorted[sorted.len() - 1] - sorted[0]) * 0.2).max(1e-9);
                Some((t, middle, band))
            }
            Split::ByFacing => None,
        };
        let far = |from: Vec3| part.iter().copied().min_by(|&a, &b| self.normal[a as usize].dot(from).total_cmp(&self.normal[b as usize].dot(from))).unwrap_or(part[0]);
        let a = far(mean);
        let b = far(self.normal[a as usize]);
        let mut centre = [self.normal[a as usize], self.normal[b as usize]];
        let local: HashMap<u32, usize> = part.iter().enumerate().map(|(i, &k)| (k, i)).collect();
        let mut label: Vec<u8> = match &across {
            Some((t, middle, _)) => t.iter().map(|&x| u8::from(x > *middle)).collect(),
            None => part.iter().map(|&k| u8::from(self.normal[k as usize].dot(centre[1]) > self.normal[k as usize].dot(centre[0]))).collect(),
        };
        let typical = part.iter().map(|&k| self.area[k as usize]).sum::<f32>() / part.len() as f32;
        let edge_scale = typical.sqrt().max(1e-9);
        for _ in 0..8 {
            for (i, &k) in part.iter().enumerate() {
                let n = self.normal[k as usize];
                let mut cost = [0.0f32; 2];
                for (l, c) in cost.iter_mut().enumerate() {
                    *c = match &across {
                        // Past the middle on the wrong side costs more the further it is.
                        Some((t, middle, band)) => {
                            let past = if l == 0 { t[i] - middle } else { middle - t[i] };
                            (past / band).max(0.0) * 4.0 * self.area[k as usize] / typical
                        }
                        None => (1.0 - n.dot(centre[l])) * self.area[k as usize] / typical,
                    };
                }
                for e in self.edges_of[k as usize] {
                    let info = &self.edges[e as usize];
                    if info.hard || info.faces.len() != 2 {
                        continue;
                    }
                    let other = if info.faces[0].0 == k { info.faces[1].0 } else { info.faces[0].0 };
                    let Some(&j) = local.get(&other) else { continue };
                    // Parting here costs what cutting the edge does.
                    cost[1 - label[j] as usize] += info.cost / edge_scale;
                }
                label[i] = u8::from(cost[1] < cost[0]);
            }
            for (l, c) in centre.iter_mut().enumerate() {
                *c = part.iter().zip(&label).filter(|(_, x)| **x as usize == l).map(|(&k, _)| self.normal[k as usize] * self.area[k as usize]).sum::<Vec3>().normalize_or(*c);
            }
        }
        if label.iter().all(|&l| l == label[0]) {
            // All one way: halve it across its longest side instead.
            let mid: Vec<Vec3> = part.iter().map(|&k| (self.pos[k as usize][0] + self.pos[k as usize][1] + self.pos[k as usize][2]) / 3.0).collect();
            let (lo, hi) = mid.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
            let axis = (hi - lo).max_position();
            let middle = (lo[axis] + hi[axis]) * 0.5;
            label = mid.iter().map(|p| u8::from(p[axis] > middle)).collect();
        }
        // Each side's joined runs of faces, apart.
        let mut uf = UnionFind::new(part.len());
        for (i, &k) in part.iter().enumerate() {
            for e in self.edges_of[k as usize] {
                let info = &self.edges[e as usize];
                if info.hard || info.faces.len() != 2 {
                    continue;
                }
                let other = if info.faces[0].0 == k { info.faces[1].0 } else { info.faces[0].0 };
                if let Some(&j) = local.get(&other)
                    && label[i] == label[j]
                {
                    uf.join(i, j);
                }
            }
        }
        let mut groups = uf.groups(0..part.len());
        if groups.len() < 2 {
            // Couldn't part it: one triangle off, so it can't come back the same.
            let (first, rest) = part.split_at(1);
            return vec![first.to_vec(), rest.to_vec()];
        }
        for g in &mut groups {
            for i in g.iter_mut() {
                *i = part[*i as usize];
            }
        }
        groups
    }
}

/// Which way a piece that won't lie flat well comes apart.
enum Split {
    /// Into faces facing one way and faces facing another.
    ByFacing,
    /// Across its length; each face's place along it, laid flat.
    Across(Vec<f32>),
}

/// The way along a laid-out piece, if it's more than [`LONGEST`] times as long as it is wide.
fn long_way(points: &[[u32; 3]], uv: &[Vec2], longer_than: f32) -> Option<Vec2> {
    if uv.len() < 3 {
        return None;
    }
    let mid = uv.iter().copied().sum::<Vec2>() / uv.len() as f32;
    let (mut xx, mut xy, mut yy) = (0.0f32, 0.0f32, 0.0f32);
    for p in uv {
        let d = *p - mid;
        xx += d.x * d.x;
        xy += d.x * d.y;
        yy += d.y * d.y;
    }
    // The main axis of the points' spread.
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    let along = Vec2::new(angle.cos(), angle.sin());
    let side = along.perp();
    let (mut lo, mut hi) = (Vec2::MAX, Vec2::MIN);
    for t in points {
        for &q in t {
            let d = uv[q as usize] - mid;
            let r = Vec2::new(d.dot(along), d.dot(side));
            lo = lo.min(r);
            hi = hi.max(r);
        }
    }
    let size = hi - lo;
    (size.x > LONGEST * size.y.max(1e-9) && size.x > longer_than).then_some(along)
}

/// How far a triangle is squashed out of shape laid flat: its longest stretch over its
/// shortest (1 when it keeps its shape).
fn shape_stretch(p: [Vec3; 3], q: [Vec2; 3]) -> f32 {
    let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
    let len = e1.length();
    if len <= 0.0 {
        return 1.0;
    }
    let x = e1 / len;
    let y = e1.cross(e2).cross(e1).normalize_or_zero();
    // The triangle in its own plane, and the map from there to the layout.
    let (a, b) = (Vec2::new(len, 0.0), Vec2::new(e2.dot(x), e2.dot(y)));
    let det = a.x * b.y - a.y * b.x;
    if det.abs() < 1e-20 {
        return 1.0;
    }
    let (u1, u2) = (q[1] - q[0], q[2] - q[0]);
    // J = [u1 u2] * inverse([a b])
    let inv = [[b.y / det, -b.x / det], [-a.y / det, a.x / det]];
    let j = [
        [u1.x * inv[0][0] + u2.x * inv[1][0], u1.x * inv[0][1] + u2.x * inv[1][1]],
        [u1.y * inv[0][0] + u2.y * inv[1][0], u1.y * inv[0][1] + u2.y * inv[1][1]],
    ];
    let (e, f) = ((j[0][0] + j[1][1]) * 0.5, (j[0][0] - j[1][1]) * 0.5);
    let (g, h) = ((j[1][0] + j[0][1]) * 0.5, (j[1][0] - j[0][1]) * 0.5);
    let (qq, rr) = ((e * e + h * h).sqrt(), (f * f + g * g).sqrt());
    let (big, small) = (qq + rr, (qq - rr).abs());
    if small < 1e-12 { 4.0 } else { big / small }
}

struct Check {
    /// 0 when it lies flat well; more the worse it is.
    badness: f32,
    /// The point with the most stretch.
    worst: Option<u32>,
}

/// How much each face shows, 0 to 1: less in the model's own shade, facing down, or facing
/// away from the view.
fn shows(mesh: &Mesh, tris: &[usize], pos: &[[Vec3; 3]], normal: &[Vec3], hints: Hints) -> Vec<f32> {
    let bvh = Bvh::build(mesh);
    let (lo, hi) = mesh.bounds();
    let reach = (hi - lo).length() * 0.5;
    let lift = (hi - lo).length() * 1e-4;
    // Directions spread over the half sphere, cosine weighted (a Fibonacci spiral).
    let dirs: Vec<Vec3> = (0..RAYS)
        .map(|i| {
            let u = (i as f32 + 0.5) / RAYS as f32;
            let r = u.sqrt();
            let a = i as f32 * 2.399_963;
            Vec3::new(r * a.cos(), r * a.sin(), (1.0 - u).sqrt())
        })
        .collect();
    let open: Vec<f32> = {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
        let chunk = tris.len().div_ceil(threads).max(1);
        let mut out = vec![1.0f32; tris.len()];
        std::thread::scope(|s| {
            for (c, slot) in out.chunks_mut(chunk).enumerate() {
                let (bvh, dirs) = (&bvh, &dirs);
                s.spawn(move || {
                    for (j, o) in slot.iter_mut().enumerate() {
                        let k = c * chunk + j;
                        let n = normal[k];
                        if n == Vec3::ZERO {
                            continue;
                        }
                        let x = n.any_orthonormal_vector();
                        let y = n.cross(x);
                        // Each face turns the spiral its own way, so neighbours don't all miss
                        // the same gap.
                        let (s, cth) = ((k as f32) * 0.618_034).fract().mul_add(std::f32::consts::TAU, 0.0).sin_cos();
                        let from = (pos[k][0] + pos[k][1] + pos[k][2]) / 3.0 + n * lift;
                        let hits = dirs
                            .iter()
                            .filter(|d| {
                                let (dx, dy) = (d.x * cth - d.y * s, d.x * s + d.y * cth);
                                let dir = (x * dx + y * dy + n * d.z).normalize_or(n);
                                bvh.nearest(from, dir, reach).is_some()
                            })
                            .count();
                        *o = 1.0 - hits as f32 / dirs.len() as f32;
                    }
                });
            }
        });
        out
    };
    normal
        .iter()
        .zip(open)
        .map(|(n, open)| {
            let down = (-n.dot(hints.up)).clamp(0.0, 1.0);
            let back = hints.front.map_or(0.0, |f| (-n.dot(f)).clamp(0.0, 1.0));
            (open * (1.0 - 0.7 * down) * (1.0 - 0.7 * back)).max(0.02)
        })
        .collect()
}

/// The pieces as the projections hand them over: a new vertex for each point of a piece and
/// source vertex it came from (so split normals stay split), each piece moved apart from the
/// others so no two share a UV.
fn assemble(mesh: &Mesh, tris: &[usize], surface: &Surface, pieces: &[Piece]) -> (Vec<u32>, Vec<u32>, Vec<f32>) {
    let size = pieces
        .iter()
        .map(|(_, _, uv)| {
            let (lo, hi) = uv.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
            (hi - lo).max_element()
        })
        .fold(0.0f32, f32::max)
        .max(1e-6)
        * 1.5;
    let across = (pieces.len() as f32).sqrt().ceil().max(1.0) as usize;
    let mut source = Vec::new();
    let mut uvs = Vec::new();
    let mut idx = vec![0u32; tris.len() * 3];
    let mut made: Made = vec![HashMap::new(); pieces.len()];
    let mut at = Vec::with_capacity(pieces.len());
    // Where each welded point is in each piece (its first point there).
    let mut found: HashMap<u32, Vec<(usize, u32)>> = HashMap::new();
    let put = |p: usize, point: u32, src: u32, made: &mut Made, at: &[Vec2], source: &mut Vec<u32>, uvs: &mut Vec<f32>| {
        *made[p].entry((point, src)).or_insert_with(|| {
            source.push(src);
            let q = pieces[p].2[point as usize] + at[p];
            uvs.extend([q.x, q.y]);
            source.len() as u32 - 1
        })
    };
    for (p, (part, points, uv)) in pieces.iter().enumerate() {
        let lo = uv.iter().fold(Vec2::MAX, |lo, q| lo.min(*q));
        at.push(Vec2::new((p % across) as f32, (p / across) as f32) * size - lo);
        for (i, &k) in part.iter().enumerate() {
            for c in 0..3 {
                let src = mesh.indices[tris[k as usize] * 3 + c];
                let point = points[i][c];
                let list = found.entry(surface.corner[k as usize][c]).or_default();
                if list.last().is_none_or(|l| l.0 != p) {
                    list.push((p, point));
                }
                idx[k as usize * 3 + c] = put(p, point, src, &mut made, &at, &mut source, &mut uvs);
            }
        }
    }
    // Slivers go with a piece that has all their corners, where those corners are.
    for k in (0..tris.len()).filter(|&k| surface.sliver[k]) {
        let w = surface.corner[k];
        let home = found.get(&w[0]).and_then(|list| {
            list.iter().map(|l| l.0).find(|&p| w.iter().all(|x| found.get(x).is_some_and(|l| l.iter().any(|e| e.0 == p))))
        });
        for c in 0..3 {
            let src = mesh.indices[tris[k] * 3 + c];
            idx[k * 3 + c] = match home {
                Some(p) => {
                    let point = found[&w[c]].iter().find(|e| e.0 == p).map_or(0, |e| e.1);
                    put(p, point, src, &mut made, &at, &mut source, &mut uvs)
                }
                // Nothing to join: a corner of its own, off to the side; it has no area to paint.
                None => {
                    source.push(src);
                    uvs.extend([-size, -size]);
                    source.len() as u32 - 1
                }
            };
        }
    }
    (source, idx, uvs)
}

fn tri_area(uv: &[Vec2], t: &[u32; 3]) -> f32 {
    let [a, b, c] = t.map(|i| uv[i as usize]);
    (b - a).perp_dot(c - a) * 0.5
}

/// The share of the piece's texels that more than one of its triangles covers.
fn overlap(points: &[[u32; 3]], uv: &[Vec2]) -> f32 {
    let (lo, hi) = uv.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let extent = (hi - lo).max_element();
    if extent <= 0.0 || points.len() < 2 {
        return 0.0;
    }
    let grid = ((points.len() as f32).sqrt() * 6.0).clamp(64.0, 512.0) as usize;
    let k = grid as f32 / extent;
    let mut count = vec![0u8; grid * grid];
    for t in points {
        let q = t.map(|i| (uv[i as usize] - lo) * k);
        let area = (q[1] - q[0]).perp_dot(q[2] - q[0]);
        if area.abs() < 1e-12 {
            continue;
        }
        let (a, b) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        let (x0, y0) = ((a.x - 0.5).ceil().max(0.0) as usize, (a.y - 0.5).ceil().max(0.0) as usize);
        let (x1, y1) = (((b.x - 0.5).floor() as i64).min(grid as i64 - 1), ((b.y - 0.5).floor() as i64).min(grid as i64 - 1));
        for y in y0 as i64..=y1 {
            for x in x0 as i64..=x1 {
                let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let l0 = (q[2] - q[1]).perp_dot(c - q[1]) / area;
                let l1 = (q[0] - q[2]).perp_dot(c - q[2]) / area;
                if l0 > 1e-4 && l1 > 1e-4 && 1.0 - l0 - l1 > 1e-4 {
                    let cell = &mut count[y as usize * grid + x as usize];
                    *cell = cell.saturating_add(1);
                }
            }
        }
    }
    let covered = count.iter().filter(|&&c| c > 0).count().max(1);
    count.iter().filter(|&&c| c > 1).count() as f32 / covered as f32
}

#[derive(PartialEq)]
struct Ordered(f32);
impl Eq for Ordered {}
impl PartialOrd for Ordered {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Ordered {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

struct UnionFind(Vec<usize>);

impl UnionFind {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    /// False when they were joined already.
    fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return false;
        }
        self.0[a] = b;
        true
    }

    /// The members of each group, in the order first met.
    fn groups(&mut self, items: std::ops::Range<usize>) -> Vec<Vec<u32>> {
        let mut at: HashMap<usize, usize> = HashMap::new();
        let mut out: Vec<Vec<u32>> = Vec::new();
        for i in items {
            let r = self.root(i);
            let g = *at.entry(r).or_insert_with(|| {
                out.push(Vec::new());
                out.len() - 1
            });
            out[g].push(i as u32);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh;

    /// Pieces, by how many triangles each has, and the UVs' stretch.
    fn laid(m: &Mesh, hints: Hints) -> (usize, Vec<u32>, Vec<u32>, Vec<f32>) {
        let tris: Vec<usize> = (0..m.triangle_count()).collect();
        let (source, idx, uvs) = charts(m, &tris, &HashSet::new(), hints, &Progress::default(), (0.0, 1.0));
        // Pieces: triangles joined by sharing a new vertex.
        let mut uf = UnionFind::new(tris.len());
        let mut first: HashMap<u32, usize> = HashMap::new();
        for (t, c) in idx.chunks(3).enumerate() {
            for &v in c {
                if let Some(&o) = first.get(&v) {
                    uf.join(t, o);
                } else {
                    first.insert(v, t);
                }
            }
        }
        (uf.groups(0..tris.len()).len(), source, idx, uvs)
    }

    fn stretch(m: &Mesh, idx: &[u32], uvs: &[f32]) -> f32 {
        // Area-weighted spread of UV area against model area, over the whole layout.
        let mut ratios = Vec::new();
        for (t, c) in idx.chunks(3).enumerate() {
            let p = [0, 1, 2].map(|k| Vec3::from(m.vertices[m.indices[t * 3 + k] as usize].pos));
            let q = [c[0], c[1], c[2]].map(|v| Vec2::new(uvs[v as usize * 2], uvs[v as usize * 2 + 1]));
            let a3 = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
            let a2 = (q[1] - q[0]).perp_dot(q[2] - q[0]) * 0.5;
            if a3 > 1e-9 {
                ratios.push((a2 / a3, a3));
            }
        }
        let total: f32 = ratios.iter().map(|r| r.1).sum();
        ratios.iter().map(|(r, a)| (r.max(1e-9).ln()).abs() * a).sum::<f32>() / total
    }

    /// An open tube round Y, radius 1, height 2, with smooth normals.
    fn tube(around: u32, up: u32) -> Mesh {
        let mut vertices = Vec::new();
        for j in 0..=up {
            for i in 0..around {
                let a = i as f32 / around as f32 * std::f32::consts::TAU;
                let mut v = mesh::Vertex::default();
                v.pos = [a.cos(), j as f32 / up as f32 * 2.0, a.sin()];
                v.normal = [a.cos(), 0.0, a.sin()];
                vertices.push(v);
            }
        }
        let mut indices = Vec::new();
        for j in 0..up {
            for i in 0..around {
                let (a, b) = (j * around + i, j * around + (i + 1) % around);
                let (c, d) = (a + around, b + around);
                indices.extend([a, c, b, b, c, d]);
            }
        }
        let count = indices.len() as u32;
        Mesh { name: "tube".into(), vertices, indices, submeshes: vec![mesh::Submesh { material: 0, index_start: 0, index_count: count }], has_uvs: false, materials: vec![mesh::Material::named("Tube")], parts: Vec::new(), source: None }
    }

    #[test]
    fn a_tube_opens_along_one_line_at_the_back() {
        // A cylinder without caps, round Y, looked at from +Z: one piece, cut where it faces -Z.
        let m = tube(32, 8);
        let (pieces, source, idx, uvs) = laid(&m, Hints { up: Vec3::Y, front: Some(Vec3::Z) });
        assert_eq!(pieces, 1);
        assert!(stretch(&m, &idx, &uvs) < 0.05, "stretch {}", stretch(&m, &idx, &uvs));
        // The cut: points that came apart (one source position, two UVs) are all at the back.
        let mut at: HashMap<[u32; 3], Vec<[u32; 2]>> = HashMap::new();
        for (v, &s) in source.iter().enumerate() {
            let p = m.vertices[s as usize].pos;
            let uv = [uvs[v * 2].to_bits(), uvs[v * 2 + 1].to_bits()];
            let list = at.entry(p.map(f32::to_bits)).or_default();
            if !list.contains(&uv) {
                list.push(uv);
            }
        }
        let split: Vec<Vec3> = at.iter().filter(|(_, l)| l.len() > 1).map(|(p, _)| Vec3::from(p.map(f32::from_bits))).collect();
        assert!(!split.is_empty());
        for p in &split {
            assert!(p.z < 0.0, "cut at {p}, not round the back");
        }
    }

    #[test]
    fn a_ball_lies_flat_without_much_stretch_or_overlap() {
        // Closed all round: the texture seam welded shut.
        let mut m = mesh::sphere(32, 16);
        for v in &mut m.vertices {
            v.pos = v.pos.map(|x| (x * 1e4).round() / 1e4);
        }
        let (pieces, _, idx, uvs) = laid(&m, Hints::default());
        assert!(pieces <= 12, "{pieces} pieces");
        let s = stretch(&m, &idx, &uvs);
        assert!(s < 0.25, "stretch {s}");
    }

    #[test]
    fn a_cube_comes_apart_at_its_edges() {
        let m = mesh::cube();
        let (pieces, ..) = laid(&m, Hints::default());
        assert_eq!(pieces, 6);
    }
}

/// Plain Auto against Hide seams on real models: `UMBER_HIDE_MODELS="a.glb b.obj" cargo test
/// --release hide_seams_on_models -- --ignored --nocapture`.
#[cfg(test)]
mod on_models {
    use crate::unwrap::{Mode, Progress, health, run};
    use std::collections::HashSet;

    #[test]
    #[ignore]
    fn hide_seams_on_models() {
        let list = std::env::var("UMBER_HIDE_MODELS").unwrap_or_default();
        for path in list.split_whitespace() {
            let mesh = crate::mesh::load(std::path::Path::new(path)).expect("load");
            for (name, mode) in [("auto", Mode::Unwrap), ("hidden", Mode::Hidden(super::Hints { up: glam::Vec3::Y, front: Some(glam::Vec3::Z) }))] {
                let t = std::time::Instant::now();
                let out = run(&mesh, mode, &Progress::default(), &HashSet::new()).expect("unwrap");
                let ms = t.elapsed().as_millis();
                for m in 0..out.mesh.materials.len() {
                    let h = health(&out.mesh, m);
                    println!("{path} [{m}] {name}: {ms} ms, {} tris, {} islands, used {:.0}%, stretch {:.2}, badly {:.1}%, overlap {:.2}%", mesh.triangle_count(), h.islands, h.used * 100.0, h.stretch, h.badly_stretched * 100.0, h.overlap * 100.0);
                }
            }
        }
    }
}
