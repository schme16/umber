//! Editing a UV layout by hand below the level of whole islands: points, edges and faces,
//! picked on the model or in the layout, then moved, turned and scaled, snapped to texels,
//! with soft pick bringing the points round them part of the way.
//!
//! The mesh is triangles with a UV on each corner, split where the layout is cut. A UV point
//! is the corners at the same place on the model and in the layout: they move as one, so an
//! island never tears. Picks are kept as vertex and triangle numbers, which stay the same
//! when the UVs move, rather than point numbers, which are worked out again for each layout.

use std::collections::{BTreeSet, HashMap, HashSet};

use glam::Vec2;

use crate::mesh::Mesh;

/// What a tap picks while arranging the layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    #[default]
    Islands,
    Points,
    Edges,
    Faces,
}

/// What a UV brush does to the points it passes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UvBrush {
    /// Drag them along with the pen, those at the middle furthest.
    Grab,
    /// Even them out: each moves toward the middle of its neighbours.
    Relax,
    /// Draw them in toward the pen.
    Pinch,
}

/// How much of a brush's push reaches a point `d` from its middle, out to the rim at `r`: all
/// of it in the middle, none at the rim, easing between as soft pick does.
pub fn brush_falloff(d: f32, r: f32) -> f32 {
    if r <= 0.0 { 0.0 } else { falloff(d / r) }
}

/// One picked piece of the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Element {
    /// A UV point, by the lowest-numbered vertex at it.
    Point(u32),
    /// An edge, by the points at its ends (as above), lower first.
    Edge(u32, u32),
    /// A face, by its lower-numbered triangle: a four-sided face is both of them.
    Face(u32),
}

/// The layout's points, edges and faces, worked out once per layout.
pub struct Topology {
    /// Each vertex's UV point.
    pub point_of: Vec<u32>,
    /// The vertices at each point, lowest first: `members[start[p]..start[p + 1]]`.
    start: Vec<u32>,
    members: Vec<u32>,
    /// Each point's island.
    island: Vec<u32>,
    /// Each edge of the layout as its two points and a triangle on it. The diagonals that
    /// cut four-sided faces in two are left out, since they aren't edges to the artist.
    pub edges: Vec<[u32; 3]>,
    /// Whether each edge is on an island's border.
    pub border: Vec<bool>,
    /// The triangle each one makes a four-sided face with, or `u32::MAX`.
    partner: Vec<u32>,
    /// Where each point's UDIM tile starts in the layout, when the tiles of a material are laid out
    /// side by side (the points' own UVs are in their tile, 0 to 1); empty when there is one tile.
    origin: Vec<Vec2>,
}

impl Topology {
    /// `islands` gives each triangle's island, as [`Mesh::uv_islands`] works them out.
    #[cfg(test)]
    pub fn new(mesh: &Mesh, islands: &[u32]) -> Self {
        Self::new_tiled(mesh, islands, &[])
    }

    /// [`Self::new`] for a model whose UDIM tiles are laid out side by side: `origins` gives where each
    /// vertex's tile starts (empty for none). Points of different tiles are never welded.
    pub fn new_tiled(mesh: &Mesh, islands: &[u32], origins: &[Vec2]) -> Self {
        let mut welded: HashMap<[u32; 7], u32> = HashMap::with_capacity(mesh.vertices.len());
        let point_of: Vec<u32> = mesh
            .vertices
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let o = origins.get(i).copied().unwrap_or(Vec2::ZERO);
                let key = [v.pos[0].to_bits(), v.pos[1].to_bits(), v.pos[2].to_bits(), v.uv[0].to_bits(), v.uv[1].to_bits(), o.x.to_bits(), o.y.to_bits()];
                let next = welded.len() as u32;
                *welded.entry(key).or_insert(next)
            })
            .collect();
        let n = welded.len();
        let mut start = vec![0u32; n + 1];
        for &p in &point_of {
            start[p as usize + 1] += 1;
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut fill = start.clone();
        let mut members = vec![0u32; point_of.len()];
        for (v, &p) in point_of.iter().enumerate() {
            members[fill[p as usize] as usize] = v as u32;
            fill[p as usize] += 1;
        }
        let tris = mesh.indices.len() / 3;
        let mut island = vec![u32::MAX; n];
        // Each edge's triangles, and each triangle's longest side on the model.
        let mut sides: HashMap<(u32, u32), (u32, u32, u8)> = HashMap::with_capacity(tris * 2);
        let mut longest = vec![(0u32, 0u32); tris];
        for t in 0..tris {
            let idx = &mesh.indices[t * 3..t * 3 + 3];
            let p = [0, 1, 2].map(|k| point_of[idx[k] as usize]);
            for &q in &p {
                island[q as usize] = islands.get(t).copied().unwrap_or(0);
            }
            let mut long = (-1.0f32, (0, 0));
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                if a == b {
                    continue;
                }
                let key = (a.min(b), a.max(b));
                let e = sides.entry(key).or_insert((t as u32, u32::MAX, 0));
                if e.2 == 1 {
                    e.1 = t as u32;
                }
                e.2 = e.2.saturating_add(1);
                let len = (glam::Vec3::from(mesh.vertices[idx[k] as usize].pos) - glam::Vec3::from(mesh.vertices[idx[(k + 1) % 3] as usize].pos)).length_squared();
                if len > long.0 {
                    long = (len, key);
                }
            }
            longest[t] = long.1;
        }
        let mut partner = vec![u32::MAX; tris];
        let mut list: Vec<((u32, u32), [u32; 3], bool)> = Vec::with_capacity(sides.len());
        for (key, (t0, t1, count)) in sides {
            if count == 2 && longest[t0 as usize] == key && longest[t1 as usize] == key && partner[t0 as usize] == u32::MAX && partner[t1 as usize] == u32::MAX {
                partner[t0 as usize] = t1;
                partner[t1 as usize] = t0;
                continue;
            }
            list.push((key, [key.0, key.1, t0], count == 1));
        }
        list.sort_unstable_by_key(|e| e.0);
        let origin = if origins.is_empty() { Vec::new() } else { (0..n).map(|p| origins.get(members[start[p] as usize] as usize).copied().unwrap_or(Vec2::ZERO)).collect() };
        Topology { point_of, start, members, island, edges: list.iter().map(|e| e.1).collect(), border: list.iter().map(|e| e.2).collect(), partner, origin }
    }

    /// Carry this over to `mesh`, a new layout of the same model, when every point's corners
    /// still sit together (as they do after moving, turning or scaling points), so a hand edit
    /// doesn't sort a million triangles again. `islands` is the new layout's.
    pub fn carried_to(mut self, mesh: &Mesh, islands: &[u32]) -> Option<Self> {
        if mesh.vertices.len() != self.point_of.len() {
            return None;
        }
        for p in 0..self.point_count() {
            let at = self.vertices(p as u32);
            let uv = mesh.vertices[at[0] as usize].uv;
            if at[1..].iter().any(|&v| mesh.vertices[v as usize].uv != uv) {
                return None;
            }
        }
        for (t, idx) in mesh.indices.chunks_exact(3).enumerate() {
            for &v in idx {
                self.island[self.point_of[v as usize] as usize] = islands.get(t).copied().unwrap_or(0);
            }
        }
        Some(self)
    }

    /// Each point's neighbours along the layout's edges (four-sided faces' diagonals left out).
    pub fn neighbours(&self) -> Vec<Vec<u32>> {
        let mut out = vec![Vec::new(); self.point_count()];
        for e in &self.edges {
            out[e[0] as usize].push(e[1]);
            out[e[1] as usize].push(e[0]);
        }
        out
    }

    /// The island point `p` is in.
    pub fn island(&self, p: u32) -> u32 {
        self.island[p as usize]
    }

    /// Where the edge between points `a` and `b` is in [`Topology::edges`], if they make one.
    pub fn edge_index(&self, a: u32, b: u32) -> Option<usize> {
        let key = (a.min(b), a.max(b));
        self.edges.binary_search_by(|e| (e[0], e[1]).cmp(&key)).ok()
    }

    pub fn point_count(&self) -> usize {
        self.island.len()
    }

    /// The vertices at point `p`.
    pub fn vertices(&self, p: u32) -> &[u32] {
        &self.members[self.start[p as usize] as usize..self.start[p as usize + 1] as usize]
    }

    /// The vertex a pick names point `p` by.
    fn name(&self, p: u32) -> u32 {
        self.members[self.start[p as usize] as usize]
    }

    /// Point `p`'s UVs, in its own tile.
    pub fn uv(&self, mesh: &Mesh, p: u32) -> Vec2 {
        Vec2::from(mesh.vertices[self.name(p) as usize].uv)
    }

    /// Where point `p`'s tile starts in the layout.
    pub fn origin_of(&self, p: u32) -> Vec2 {
        self.origin.get(p as usize).copied().unwrap_or(Vec2::ZERO)
    }

    /// Point `p` where it lies in the layout: its UVs moved on by its tile's place in it.
    pub fn layout(&self, mesh: &Mesh, p: u32) -> Vec2 {
        self.uv(mesh, p) + self.origin_of(p)
    }

    /// The triangle `t` makes a four-sided face with, if it does.
    pub fn partner(&self, t: usize) -> Option<usize> {
        self.partner.get(t).copied().filter(|p| *p != u32::MAX).map(|p| p as usize)
    }

    /// The triangles of the face `t` is part of.
    pub fn face(&self, t: usize) -> impl Iterator<Item = usize> {
        std::iter::once(t).chain(self.partner(t))
    }

    pub fn point(&self, p: u32) -> Element {
        Element::Point(self.name(p))
    }

    pub fn edge(&self, a: u32, b: u32) -> Element {
        let (a, b) = (self.name(a), self.name(b));
        Element::Edge(a.min(b), a.max(b))
    }

    pub fn face_of(&self, t: usize) -> Element {
        Element::Face(self.face(t).min().unwrap_or(t) as u32)
    }

    /// The points an element is made of.
    pub fn points_of(&self, mesh: &Mesh, e: Element, out: &mut BTreeSet<u32>) {
        let p = |v: u32| self.point_of.get(v as usize).copied();
        match e {
            Element::Point(v) => out.extend(p(v)),
            Element::Edge(a, b) => out.extend(p(a).into_iter().chain(p(b))),
            Element::Face(t) => {
                if (t as usize) < self.partner.len() {
                    for tri in self.face(t as usize) {
                        out.extend((0..3).filter_map(|k| p(mesh.indices[tri * 3 + k])));
                    }
                }
            }
        }
    }

    /// Every point the picked elements are made of.
    pub fn points(&self, mesh: &Mesh, picked: &BTreeSet<Element>) -> BTreeSet<u32> {
        let mut out = BTreeSet::new();
        for e in picked {
            self.points_of(mesh, *e, &mut out);
        }
        out
    }

    /// What of kind `pick` a tap on triangle `t` at the corner weights `bary` takes hold of:
    /// the corner it's nearest, the side it's nearest (not a diagonal), or the face.
    pub fn on_triangle(&self, mesh: &Mesh, pick: Pick, t: usize, bary: [f32; 3]) -> Option<Element> {
        let idx = mesh.indices.get(t * 3..t * 3 + 3)?;
        let p = [0, 1, 2].map(|k| self.point_of[idx[k] as usize]);
        match pick {
            Pick::Islands => None,
            Pick::Faces => Some(self.face_of(t)),
            Pick::Points => {
                let k = (0..3).max_by(|a, b| bary[*a].total_cmp(&bary[*b]))?;
                Some(self.point(p[k]))
            }
            Pick::Edges => {
                // The side opposite the corner the tap is furthest from, unless that's the
                // diagonal the face is cut along.
                let mut order = [0, 1, 2];
                order.sort_by(|a, b| bary[*a].total_cmp(&bary[*b]));
                let diagonal = self.partner(t).map(|o| {
                    let other: HashSet<u32> = (0..3).map(|k| self.point_of[mesh.indices[o * 3 + k] as usize]).collect();
                    other
                });
                order.into_iter().map(|k| (p[(k + 1) % 3], p[(k + 2) % 3])).find(|(a, b)| !diagonal.as_ref().is_some_and(|d| d.contains(a) && d.contains(b))).map(|(a, b)| self.edge(a, b))
            }
        }
    }

    /// The point nearest `uv` within `reach`, among triangles `active` marks.
    pub fn point_near(&self, mesh: &Mesh, active: &[bool], uv: Vec2, reach: f32) -> Option<Element> {
        let mut best = (reach * reach, None);
        for e in &self.edges {
            if !active.get(e[2] as usize).copied().unwrap_or(false) {
                continue;
            }
            for p in [e[0], e[1]] {
                let d = self.layout(mesh, p).distance_squared(uv);
                if d < best.0 {
                    best = (d, Some(p));
                }
            }
        }
        best.1.map(|p| self.point(p))
    }

    /// The edge nearest `uv` within `reach`, among triangles `active` marks.
    pub fn edge_near(&self, mesh: &Mesh, active: &[bool], uv: Vec2, reach: f32) -> Option<Element> {
        let mut best = (reach, None);
        for e in &self.edges {
            if !active.get(e[2] as usize).copied().unwrap_or(false) {
                continue;
            }
            let d = to_segment(uv, self.layout(mesh, e[0]), self.layout(mesh, e[1]));
            if d < best.0 {
                best = (d, Some((e[0], e[1])));
            }
        }
        best.1.map(|(a, b)| self.edge(a, b))
    }

    /// Everything of kind `pick` wholly inside the box from `lo` to `hi`.
    pub fn inside(&self, mesh: &Mesh, active: &[bool], pick: Pick, lo: Vec2, hi: Vec2) -> Vec<Element> {
        let within = |p: u32| {
            let q = self.layout(mesh, p);
            q.cmpge(lo).all() && q.cmple(hi).all()
        };
        let mut out = BTreeSet::new();
        match pick {
            Pick::Islands => {}
            Pick::Points => {
                for e in self.edges.iter().filter(|e| active.get(e[2] as usize).copied().unwrap_or(false)) {
                    out.extend([e[0], e[1]].into_iter().filter(|p| within(*p)).map(|p| self.point(p)));
                }
            }
            Pick::Edges => {
                for e in self.edges.iter().filter(|e| active.get(e[2] as usize).copied().unwrap_or(false)) {
                    if within(e[0]) && within(e[1]) {
                        out.insert(self.edge(e[0], e[1]));
                    }
                }
            }
            Pick::Faces => {
                for t in (0..self.partner.len()).filter(|t| active.get(*t).copied().unwrap_or(false)) {
                    if self.face(t).all(|f| (0..3).all(|k| within(self.point_of[mesh.indices[f * 3 + k] as usize]))) {
                        out.insert(self.face_of(t));
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// How much each point follows a move: all the way for `picked`, and with soft pick
    /// (`soft` the reach, in the layout's 0 to 1), less the further the points in the same
    /// islands are from the nearest picked one.
    pub fn weights(&self, mesh: &Mesh, picked: &BTreeSet<u32>, soft: f32) -> Vec<(u32, f32)> {
        let mut out: Vec<(u32, f32)> = picked.iter().map(|p| (*p, 1.0)).collect();
        if soft <= 0.0 || picked.is_empty() {
            return out;
        }
        let at: Vec<Vec2> = picked.iter().map(|p| self.layout(mesh, *p)).collect();
        let (lo, hi) = bounds(&at);
        let (lo, hi) = (lo - Vec2::splat(soft), hi + Vec2::splat(soft));
        let islands: HashSet<u32> = picked.iter().map(|p| self.island[*p as usize]).collect();
        for p in 0..self.point_count() as u32 {
            if picked.contains(&p) || !islands.contains(&self.island[p as usize]) {
                continue;
            }
            let q = self.layout(mesh, p);
            if q.cmplt(lo).any() || q.cmpgt(hi).any() {
                continue;
            }
            let d = at.iter().map(|a| a.distance_squared(q)).fold(f32::MAX, f32::min).sqrt();
            let w = falloff(d / soft);
            if w > 0.0 {
                out.push((p, w));
            }
        }
        out
    }

    /// Where each point goes under `xf` (a move in the layout), each moved by its weight, as its UVs
    /// in its own tile. With `snap` (the texture's size), the points that move all the way land on
    /// texel corners.
    pub fn moved(&self, mesh: &Mesh, weights: &[(u32, f32)], xf: &Xform, snap: Option<f32>) -> Vec<(u32, Vec2)> {
        weights
            .iter()
            .map(|&(p, w)| {
                let from = self.layout(mesh, p);
                let mut to = xf.apply(from);
                if let Some(size) = snap.filter(|_| w >= 1.0) {
                    to = (to * size).round() / size;
                }
                (p, from + (to - from) * w - self.origin_of(p))
            })
            .collect()
    }

    /// Put the moved points into `uvs`, every vertex at each of them.
    pub fn write(&self, uvs: &mut [Vec2], moved: &[(u32, Vec2)]) {
        for &(p, uv) in moved {
            for &v in self.vertices(p) {
                uvs[v as usize] = uv;
            }
        }
    }
}

/// The distance from `p` to the segment `a`–`b`.
fn to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-20)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

/// The smallest box round `points`.
pub fn bounds(points: &[Vec2]) -> (Vec2, Vec2) {
    points.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
}

/// Soft pick's falloff: 1 at the picked points, easing to 0 at the edge of its reach.
fn falloff(t: f32) -> f32 {
    if t >= 1.0 {
        return 0.0;
    }
    let t = t.max(0.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// A move, turn and scale in the layout: scaled along the layout's axes about `pivot`, then
/// turned about it, then shifted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    pub pivot: Vec2,
    pub shift: Vec2,
    /// Radians, clockwise as the layout is seen (its v runs down the screen).
    pub turn: f32,
    pub scale: Vec2,
}

impl Default for Xform {
    fn default() -> Self {
        Xform { pivot: Vec2::ZERO, shift: Vec2::ZERO, turn: 0.0, scale: Vec2::ONE }
    }
}

impl Xform {
    pub fn apply(&self, p: Vec2) -> Vec2 {
        self.pivot + self.shift + Vec2::from_angle(self.turn).rotate((p - self.pivot) * self.scale)
    }

    pub fn is_identity(&self) -> bool {
        self.shift.length_squared() < 1e-14 && self.turn.abs() < 1e-6 && (self.scale - Vec2::ONE).abs().max_element() < 1e-6
    }
}

/// What a press on the box round the picked points takes hold of. Corners go top-left,
/// top-right, bottom-right, bottom-left; sides top, right, bottom, left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Move,
    Corner(u8),
    Side(u8),
    Turn,
}

/// The box's corners, in [`Grip::Corner`] order.
pub fn corners(lo: Vec2, hi: Vec2) -> [Vec2; 4] {
    [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]
}

/// The middles of the box's sides, in [`Grip::Side`] order.
pub fn sides(lo: Vec2, hi: Vec2) -> [Vec2; 4] {
    let c = (lo + hi) * 0.5;
    [Vec2::new(c.x, lo.y), Vec2::new(hi.x, c.y), Vec2::new(c.x, hi.y), Vec2::new(lo.x, c.y)]
}

/// The move, turn or scale a drag on `grip` from `from` to `to` makes of the box `lo`–`hi`.
/// `shift` frees a corner to stretch, and steps a turn by 15°.
pub fn drag(grip: Grip, lo: Vec2, hi: Vec2, from: Vec2, to: Vec2, shift: bool) -> Xform {
    let centre = (lo + hi) * 0.5;
    match grip {
        Grip::Move => Xform { shift: to - from, ..Default::default() },
        Grip::Turn => {
            let angle = |v: Vec2| v.y.atan2(v.x);
            let mut turn = angle(to - centre) - angle(from - centre);
            if shift {
                let step = 15f32.to_radians();
                turn = (turn / step).round() * step;
            }
            Xform { pivot: centre, turn, ..Default::default() }
        }
        Grip::Corner(i) => {
            let c = corners(lo, hi);
            let pivot = c[(i as usize + 2) % 4];
            let d = c[i as usize % 4] - pivot;
            let at = to - pivot;
            let per_axis = |at: f32, d: f32| if d.abs() > 1e-9 { at / d } else { 1.0 };
            let scale = if shift {
                Vec2::new(per_axis(at.x, d.x), per_axis(at.y, d.y))
            } else {
                Vec2::splat(at.dot(d) / d.length_squared().max(1e-18))
            };
            Xform { pivot, scale, ..Default::default() }
        }
        Grip::Side(i) => {
            let s = sides(lo, hi);
            let pivot = s[(i as usize + 2) % 4];
            let d = s[i as usize % 4] - pivot;
            let along = if i % 2 == 0 { (to.y - pivot.y, d.y) } else { (to.x - pivot.x, d.x) };
            let k = if along.1.abs() > 1e-9 { along.0 / along.1 } else { 1.0 };
            let scale = if i % 2 == 0 { Vec2::new(1.0, k) } else { Vec2::new(k, 1.0) };
            Xform { pivot, scale, ..Default::default() }
        }
    }
}

/// The shift that puts the box's top-left corner on a texel corner, for moving whole islands
/// with snapping on without bending them.
pub fn snap_shift(lo: Vec2, shift: Vec2, size: f32) -> Vec2 {
    ((lo + shift) * size).round() / size - lo
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Mesh, Vertex};

    /// A strip of two quads side by side in one island, each cut along its diagonal:
    ///
    /// ```text
    /// 0 - 1 - 2
    /// | / | / |
    /// 3 - 4 - 5
    /// ```
    fn strip() -> Mesh {
        let at = |x: f32, y: f32| Vertex { pos: [x, 0.0, y], normal: [0.0, 1.0, 0.0], uv: [x * 0.25, y * 0.25], tangent: [1.0, 0.0, 0.0, 1.0] };
        let vertices = vec![at(0.0, 0.0), at(1.0, 0.0), at(2.0, 0.0), at(0.0, 1.0), at(1.0, 1.0), at(2.0, 1.0)];
        let indices = vec![0, 3, 1, 1, 3, 4, 1, 4, 2, 2, 4, 5];
        let mut m = Mesh::test_mesh(vertices, indices);
        m.has_uvs = true;
        m
    }

    fn topo(m: &Mesh) -> Topology {
        Topology::new(m, &m.uv_islands())
    }

    #[test]
    fn quads_are_faces_and_their_diagonals_are_not_edges() {
        let m = strip();
        let t = topo(&m);
        assert_eq!(t.partner(0), Some(1));
        assert_eq!(t.partner(2), Some(3));
        // Seven sides: two along the top, two along the bottom and three upright.
        assert_eq!(t.edges.len(), 7);
        assert_eq!(t.border.iter().filter(|b| **b).count(), 6, "all but the middle upright");
        let mut pts = BTreeSet::new();
        t.points_of(&m, t.face_of(1), &mut pts);
        assert_eq!(pts.len(), 4, "a quad's four corners");
    }

    #[test]
    fn moving_points_keeps_the_layout_and_tearing_them_does_not() {
        let m = strip();
        let t = topo(&m);
        // Move the middle bottom point: the shape is the same and every point still holds.
        let mut moved = m.clone();
        moved.vertices[1].uv = [0.3, 0.1];
        assert!(m.same_shape(&moved));
        let carried = topo(&m).carried_to(&moved, &moved.uv_islands()).expect("whole points moved");
        assert_eq!(carried.point_of, t.point_of);
        assert_eq!(carried.edges, t.edges);
        // Two vertices that were one point now apart: it has to be worked out again.
        let mut doubled = m.clone();
        doubled.vertices.push(doubled.vertices[1]);
        doubled.indices[6] = 6;
        let t2 = topo(&doubled);
        let mut torn = doubled.clone();
        torn.vertices[6].uv = [0.9, 0.9];
        assert!(t2.carried_to(&torn, &torn.uv_islands()).is_none());
        // A moved corner is a new shape.
        let mut bent = m.clone();
        bent.vertices[4].pos[1] = 0.5;
        assert!(!m.same_shape(&bent));
    }

    #[test]
    fn corners_split_at_a_seam_are_two_points() {
        let mut m = strip();
        // Vertex 1 doubled with the same place but a different UV, for the right-hand quad.
        let mut v = m.vertices[1];
        v.uv = [0.9, 0.9];
        m.vertices.push(v);
        let n = m.vertices.len() as u32 - 1;
        for i in 6..12 {
            if m.indices[i] == 1 {
                m.indices[i] = n;
            }
        }
        let t = topo(&m);
        assert_ne!(t.point_of[1], t.point_of[n as usize]);
        // Same place, same UV: one point, however many vertices.
        let mut w = m.vertices[4];
        w.normal = [1.0, 0.0, 0.0];
        m.vertices.push(w);
        let t = topo(&m);
        assert_eq!(t.point_of[4], t.point_of[m.vertices.len() - 1]);
        assert_eq!(t.vertices(t.point_of[4]).len(), 2);
    }

    #[test]
    fn taps_take_the_nearest_corner_side_or_face() {
        let m = strip();
        let t = topo(&m);
        // Triangle 0 is 0, 3, 1. Near corner 3:
        assert_eq!(t.on_triangle(&m, Pick::Points, 0, [0.1, 0.8, 0.1]), Some(Element::Point(3)));
        // Furthest from corner 1 (weight 0) means the side 0–3; but the side opposite corner 3
        // (0–1) is fine too. Nearest the diagonal 3–1 must not give the diagonal.
        assert_eq!(t.on_triangle(&m, Pick::Edges, 0, [0.45, 0.45, 0.1]), Some(Element::Edge(0, 3)));
        let e = t.on_triangle(&m, Pick::Edges, 0, [0.02, 0.49, 0.49]).unwrap();
        assert_ne!(e, Element::Edge(1, 3), "the diagonal is not an edge");
        assert_eq!(t.on_triangle(&m, Pick::Faces, 1, [0.3, 0.3, 0.4]), Some(Element::Face(0)));
    }

    #[test]
    fn near_and_inside_in_the_layout() {
        let m = strip();
        let t = topo(&m);
        let all = vec![true; 4];
        assert_eq!(t.point_near(&m, &all, Vec2::new(0.26, 0.01), 0.05), Some(Element::Point(1)));
        assert_eq!(t.point_near(&m, &all, Vec2::new(0.6, 0.6), 0.05), None);
        assert_eq!(t.edge_near(&m, &all, Vec2::new(0.125, 0.01), 0.05), Some(Element::Edge(0, 1)));
        let left = t.inside(&m, &all, Pick::Faces, Vec2::splat(-0.01), Vec2::new(0.26, 0.26));
        assert_eq!(left, vec![Element::Face(0)]);
        let pts = t.inside(&m, &all, Pick::Points, Vec2::splat(-0.01), Vec2::new(0.26, 0.26));
        assert_eq!(pts.len(), 4);
        let none = vec![false; 4];
        assert_eq!(t.point_near(&m, &none, Vec2::new(0.26, 0.01), 0.05), None, "only the active material");
    }

    #[test]
    fn soft_pick_eases_off_with_distance() {
        let m = strip();
        let t = topo(&m);
        let picked: BTreeSet<u32> = [t.point_of[0]].into();
        assert_eq!(t.weights(&m, &picked, 0.0).len(), 1);
        let w: HashMap<u32, f32> = t.weights(&m, &picked, 0.4).into_iter().collect();
        assert_eq!(w[&t.point_of[0]], 1.0);
        let near = w[&t.point_of[1]];
        let far = w.get(&t.point_of[4]).copied().unwrap_or(0.0);
        assert!(near > far && near < 1.0, "{near} {far}");
        assert!(!w.contains_key(&t.point_of[2]), "beyond the reach");
    }

    #[test]
    fn moving_writes_every_vertex_and_snaps() {
        let mut m = strip();
        let mut w = m.vertices[4];
        w.normal = [1.0, 0.0, 0.0];
        m.vertices.push(w);
        let t = topo(&m);
        let p = t.point_of[4];
        let xf = Xform { shift: Vec2::new(0.013, 0.0), ..Default::default() };
        let moved = t.moved(&m, &[(p, 1.0)], &xf, Some(16.0));
        assert!((moved[0].1 - Vec2::new(0.25, 0.25)).length() < 1e-6, "0.263 snaps back to 4/16: {:?}", moved[0].1);
        let moved = t.moved(&m, &[(p, 0.5)], &Xform { shift: Vec2::new(0.1, 0.0), ..Default::default() }, Some(16.0));
        assert!((moved[0].1.x - 0.3).abs() < 1e-6, "half a move, not snapped");
        let mut uvs: Vec<Vec2> = m.vertices.iter().map(|v| Vec2::from(v.uv)).collect();
        t.write(&mut uvs, &moved);
        assert_eq!(uvs[4], uvs[6]);
        assert!((uvs[4].x - 0.3).abs() < 1e-6);
    }

    #[test]
    fn handles_move_turn_and_scale() {
        let (lo, hi) = (Vec2::ZERO, Vec2::new(2.0, 1.0));
        let m = drag(Grip::Move, lo, hi, Vec2::ONE, Vec2::new(1.5, 1.0), false);
        assert_eq!(m.apply(lo), Vec2::new(0.5, 0.0));
        // Bottom-right corner pulled out to twice the size, from the top-left.
        let s = drag(Grip::Corner(2), lo, hi, hi, hi * 2.0, false);
        assert!((s.apply(hi) - hi * 2.0).length() < 1e-5 && s.apply(lo) == lo);
        // Uniform unless Shift: pulled only sideways, it still keeps its proportions.
        let s = drag(Grip::Corner(2), lo, hi, hi, Vec2::new(4.0, 1.0), false);
        assert!((s.scale.x - s.scale.y).abs() < 1e-6);
        let s = drag(Grip::Corner(2), lo, hi, hi, Vec2::new(4.0, 1.0), true);
        assert!((s.scale - Vec2::new(2.0, 1.0)).length() < 1e-5);
        // The right side, from the left one.
        let s = drag(Grip::Side(1), lo, hi, Vec2::new(2.0, 0.5), Vec2::new(3.0, 0.7), false);
        assert!((s.scale - Vec2::new(1.5, 1.0)).length() < 1e-5);
        // A quarter turn about the middle, and steps of 15° with Shift.
        let c = (lo + hi) * 0.5;
        let r = drag(Grip::Turn, lo, hi, c + Vec2::new(0.0, -1.0), c + Vec2::new(1.0, 0.0), false);
        assert!((r.turn - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let r = drag(Grip::Turn, lo, hi, c + Vec2::new(1.0, 0.0), c + Vec2::from_angle(0.2), true);
        assert!((r.turn - 15f32.to_radians()).abs() < 1e-5);
        // A box with no height (a level edge) still scales from a corner.
        let flat = drag(Grip::Corner(1), lo, Vec2::new(2.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), false);
        assert!((flat.scale.x - 1.5).abs() < 1e-5);
        assert!((snap_shift(Vec2::new(0.1, 0.1), Vec2::new(0.02, 0.0), 10.0) - Vec2::new(0.0, 0.0)).length() < 1e-6);
    }
}

#[cfg(test)]
mod timing {
    use super::*;
    use crate::mesh::{Mesh, Vertex};

    /// `cargo test --release uv_edit::timing -- --ignored --nocapture`: how long a million
    /// triangles take to sort into points and edges, and to look through once for a pick.
    #[test]
    #[ignore]
    fn a_million_triangles() {
        let n = 708u32;
        let mut vertices = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
                vertices.push(Vertex { pos: [u, 0.0, v], normal: [0.0, 1.0, 0.0], uv: [u, v], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut indices = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                let b = a + n + 1;
                indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        let m = Mesh::test_mesh(vertices, indices);
        let t0 = std::time::Instant::now();
        let islands = m.uv_islands();
        let t1 = std::time::Instant::now();
        let topo = Topology::new(&m, &islands);
        let t2 = std::time::Instant::now();
        let active = vec![true; m.triangle_count()];
        let near = topo.edge_near(&m, &active, Vec2::splat(0.5), 0.001);
        let t3 = std::time::Instant::now();
        let picked: BTreeSet<u32> = [topo.point_of[(n / 2 * (n + 1) + n / 2) as usize]].into();
        let w = topo.weights(&m, &picked, 0.05);
        let t4 = std::time::Instant::now();
        let _bvh = crate::highpoly::Bvh::build(&m);
        let t5 = std::time::Instant::now();
        let _graph = crate::unwrap::EdgeGraph::new(&m);
        let t6 = std::time::Instant::now();
        let edge_count = topo.edges.len();
        let mut moved = m.clone();
        moved.vertices[(n / 2 * (n + 1) + n / 2) as usize].uv[0] += 0.001;
        let t7 = std::time::Instant::now();
        assert!(m.same_shape(&moved));
        let islands = moved.uv_islands();
        let t8 = std::time::Instant::now();
        assert!(topo.carried_to(&moved, &islands).is_some());
        let t9 = std::time::Instant::now();
        eprintln!("after a hand edit: same shape check and islands {:?}, points and edges carried over {:?}", t8 - t7, t9 - t8);
        eprintln!(
            "{} triangles: islands {:?}, topology {:?} ({} edges), edge pick {:?} ({near:?}), soft weights {:?} ({} points), model tree {:?}, edge graph {:?}",
            m.triangle_count(), t1 - t0, t2 - t1, edge_count, t3 - t2, t4 - t3, w.len(), t5 - t4, t6 - t5
        );
    }
}
