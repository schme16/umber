//! Joining and cutting the layout by hand. **Stitch** brings the island across a seam over to
//! the picked side and joins the two along it; **Split** cuts the layout along picked edges,
//! moving a piece that comes away clear of the rest.

use std::collections::{BTreeSet, HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::mesh::Mesh;
use crate::uv_edit::Topology;

/// A point's place on the model, exactly, to find the same corner on both sides of a seam.
fn place(mesh: &Mesh, topo: &Topology, p: u32) -> [u32; 3] {
    mesh.vertices[topo.vertices(p)[0] as usize].pos.map(f32::to_bits)
}

/// Each border edge's other side across its seam, by their places in [`Topology::edges`].
pub fn twins(mesh: &Mesh, topo: &Topology) -> HashMap<usize, usize> {
    let mut by_place: HashMap<([u32; 3], [u32; 3]), Vec<usize>> = HashMap::new();
    for (i, e) in topo.edges.iter().enumerate() {
        if topo.border[i] {
            let (a, b) = (place(mesh, topo, e[0]), place(mesh, topo, e[1]));
            by_place.entry(if a <= b { (a, b) } else { (b, a) }).or_default().push(i);
        }
    }
    let mut out = HashMap::new();
    for list in by_place.values() {
        if let [a, b] = list[..] {
            out.insert(a, b);
            out.insert(b, a);
        }
    }
    out
}

/// Each triangle's neighbours on the model across its three sides (by position, so seams
/// don't part them), `u32::MAX` where there's none.
pub struct Neighbours(pub Vec<[u32; 3]>);

impl Neighbours {
    pub fn new(mesh: &Mesh) -> Self {
        let key = |v: u32| mesh.vertices[v as usize].pos.map(f32::to_bits);
        let mut by_side: HashMap<([u32; 3], [u32; 3]), [u32; 2]> = HashMap::with_capacity(mesh.indices.len());
        for t in 0..mesh.triangle_count() {
            for k in 0..3 {
                let (a, b) = (key(mesh.indices[t * 3 + k]), key(mesh.indices[t * 3 + (k + 1) % 3]));
                let e = by_side.entry(if a <= b { (a, b) } else { (b, a) }).or_insert([u32::MAX; 2]);
                if e[0] == u32::MAX {
                    e[0] = t as u32;
                } else if e[1] == u32::MAX {
                    e[1] = t as u32;
                }
            }
        }
        let mut out = vec![[u32::MAX; 3]; mesh.triangle_count()];
        for t in 0..mesh.triangle_count() {
            for k in 0..3 {
                let (a, b) = (key(mesh.indices[t * 3 + k]), key(mesh.indices[t * 3 + (k + 1) % 3]));
                let e = by_side[&if a <= b { (a, b) } else { (b, a) }];
                out[t][k] = if e[0] == t as u32 { e[1] } else { e[0] };
            }
        }
        Neighbours(out)
    }

    /// The triangles joined to `seed` (where `allowed`) whose middles are within `reach` of
    /// `centre`, without crossing a crease sharper than the angle whose cosine is `crease`:
    /// what a brush over the model takes in.
    pub fn region(&self, mesh: &Mesh, seed: usize, centre: Vec3, reach: f32, crease: f32, allowed: &[bool]) -> Vec<usize> {
        let corner = |t: usize, k: usize| Vec3::from(mesh.vertices[mesh.indices[t * 3 + k] as usize].pos);
        let normal = |t: usize| (corner(t, 1) - corner(t, 0)).cross(corner(t, 2) - corner(t, 0)).normalize_or_zero();
        let middle = |t: usize| (corner(t, 0) + corner(t, 1) + corner(t, 2)) / 3.0;
        let mut seen: HashSet<usize> = [seed].into();
        let mut todo = vec![seed];
        let mut out = vec![seed];
        while let Some(t) = todo.pop() {
            let n = normal(t);
            for &u in &self.0[t] {
                let u = u as usize;
                if u == u32::MAX as usize || !allowed.get(u).copied().unwrap_or(false) || !seen.insert(u) {
                    continue;
                }
                if middle(u).distance(centre) > reach || normal(u).dot(n) < crease {
                    continue;
                }
                out.push(u);
                todo.push(u);
            }
        }
        out
    }
}

/// The triangles `tris` made one island of their own: given vertices of their own, joined
/// wherever they meet on the model (across any seams between them), and laid flat afresh about
/// where they were, at `scale` texture lengths per model unit. Gives the new mesh and each
/// vertex's UV to carry paint from.
pub fn make_island(mesh: &Mesh, tris: &[usize], scale: f32) -> (Mesh, Vec<[f32; 2]>) {
    let mut out = mesh.clone();
    let mut old_uv: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.uv).collect();
    let mut joined: HashMap<[u32; 3], u32> = HashMap::new();
    for &t in tris {
        for k in 0..3 {
            let v = mesh.indices[t * 3 + k];
            let key = mesh.vertices[v as usize].pos.map(f32::to_bits);
            let new = *joined.entry(key).or_insert_with(|| {
                out.vertices.push(mesh.vertices[v as usize]);
                old_uv.push(mesh.vertices[v as usize].uv);
                out.vertices.len() as u32 - 1
            });
            out.indices[t * 3 + k] = new;
        }
    }
    let region = crate::uv_solve::Region::with_points(&out, tris, &|v| v, Some(scale), scale);
    let laid = region.unfold(&vec![false; region.len()], 12);
    for (&v, uv) in region.points.iter().zip(&laid) {
        out.vertices[v as usize].uv = uv.to_array();
    }
    crate::mesh::compute_tangents(&mut out.vertices, &out.indices);
    (out, old_uv)
}

/// For painting across seams in the flat view: beside each island, the faces of every island it
/// meets across a seam, laid against it there (turned, scaled and mirrored to fit the seam best),
/// as far as `reach` from the seam. Each comes back as three stand-in corners for the brush:
/// placed beside the seam (in the layout's 0 to 1, as the flat view places texels), painting its
/// own UVs. `active` says which triangles are in the material being painted.
pub fn seam_ghosts(mesh: &Mesh, topo: &Topology, active: &[bool], reach: f32) -> Vec<crate::mesh::Vertex> {
    let twins = twins(mesh, topo);
    let uv = |p: u32| topo.uv(mesh, p);
    // Matching corners across each seam, by the pair of islands: (here, there) -> [(there's
    // point, here's point)].
    let mut seams: HashMap<(u32, u32), Vec<(u32, u32)>> = HashMap::new();
    for (&i, &j) in &twins {
        let (e, f) = (topo.edges[i], topo.edges[j]);
        if !active.get(e[2] as usize).copied().unwrap_or(false) || !active.get(f[2] as usize).copied().unwrap_or(false) {
            continue;
        }
        let list = seams.entry((topo.island(e[0]), topo.island(f[0]))).or_default();
        for &p in &e[..2] {
            if let Some(&q) = f[..2].iter().find(|&&q| place(mesh, topo, q) == place(mesh, topo, p)) {
                list.push((q, p));
            }
        }
    }
    // Each island's triangles, and each point's.
    let mut by_point: HashMap<u32, Vec<usize>> = HashMap::new();
    for t in 0..mesh.triangle_count() {
        if active.get(t).copied().unwrap_or(false) {
            for k in 0..3 {
                by_point.entry(topo.point_of[mesh.indices[t * 3 + k] as usize]).or_default().push(t);
            }
        }
    }
    let mut out = Vec::new();
    for ((_, _), mut meets) in seams {
        meets.sort_unstable();
        meets.dedup();
        if meets.len() < 2 {
            continue;
        }
        // The turn, scale and shift (after a mirror, if that fits better) that lays there's
        // seam over here's.
        let from: Vec<Vec2> = meets.iter().map(|&(q, _)| uv(q)).collect();
        let to: Vec<Vec2> = meets.iter().map(|&(_, p)| uv(p)).collect();
        let fit = |flip: bool| {
            let pre = |p: Vec2| if flip { Vec2::new(-p.x, p.y) } else { p };
            let n = from.len() as f32;
            let cf = from.iter().map(|p| pre(*p)).sum::<Vec2>() / n;
            let ct = to.iter().copied().sum::<Vec2>() / n;
            let (mut c, mut s, mut sf) = (0.0f32, 0.0f32, 0.0f32);
            for (a, b) in from.iter().zip(&to) {
                let (a, b) = (pre(*a) - cf, *b - ct);
                c += a.x * b.x + a.y * b.y;
                s += a.x * b.y - a.y * b.x;
                sf += a.length_squared();
            }
            let k = (c * c + s * s).sqrt() / sf.max(1e-20);
            let r = Vec2::from_angle(s.atan2(c)) * k;
            let err: f32 = from.iter().zip(&to).map(|(a, b)| (ct + r.rotate(pre(*a) - cf)).distance_squared(*b)).sum();
            (flip, cf, ct, r, err)
        };
        let (a, b) = (fit(false), fit(true));
        let (flip, cf, ct, r, _) = if a.4 <= b.4 { a } else { b };
        let lay = |p: Vec2| ct + r.rotate(if flip { Vec2::new(-p.x, p.y) } else { p } - cf);
        // There's faces near the seam, found outward from it.
        let seam_at: Vec<Vec2> = to.clone();
        let near_seam = |p: Vec2| seam_at.iter().map(|s| s.distance_squared(p)).fold(f32::MAX, f32::min) <= reach * reach;
        let mut seen: HashSet<usize> = HashSet::new();
        let mut todo: Vec<usize> = meets.iter().flat_map(|&(q, _)| by_point.get(&q).cloned().unwrap_or_default()).collect();
        while let Some(t) = todo.pop() {
            if !seen.insert(t) {
                continue;
            }
            let corners = [0, 1, 2].map(|k| mesh.indices[t * 3 + k]);
            let laid = corners.map(|v| lay(Vec2::from(mesh.vertices[v as usize].uv)));
            if !laid.iter().any(|p| near_seam(*p)) {
                continue;
            }
            for (k, &v) in corners.iter().enumerate() {
                let mut g = mesh.vertices[v as usize];
                g.pos = [laid[k].x, laid[k].y, 0.0];
                out.push(g);
            }
            for &v in &corners {
                todo.extend(by_point.get(&topo.point_of[v as usize]).into_iter().flatten().copied().filter(|n| !seen.contains(n)));
            }
        }
    }
    out
}

/// What a stitch does: where the moved points go, and the seams it closes (by their ends on
/// the model) so unwrapping keeps them closed.
pub struct Stitched {
    pub moved: Vec<(u32, Vec2)>,
    pub closed: Vec<([f32; 3], [f32; 3])>,
}

/// Stitch along the picked edges (`picked`, as layout points at their ends). For each one on an
/// island's border, the island on the other side of that seam turns and moves (mirrored if it
/// lies the other way round) so the whole seam the two share meets, and its points join the
/// picked side's. A seam within one island closes by meeting in the middle.
pub fn stitch(mesh: &Mesh, topo: &Topology, islands: &[u32], picked: &[(u32, u32)]) -> Stitched {
    let _ = islands;
    let island_of = |p: u32| topo.island(p);
    // Every border edge, found by its two ends on the model.
    let mut by_place: HashMap<([u32; 3], [u32; 3]), Vec<usize>> = HashMap::new();
    for (i, e) in topo.edges.iter().enumerate() {
        if topo.border[i] {
            let (a, b) = (place(mesh, topo, e[0]), place(mesh, topo, e[1]));
            by_place.entry(if a <= b { (a, b) } else { (b, a) }).or_default().push(i);
        }
    }
    let key = |i: usize| {
        let e = topo.edges[i];
        let (a, b) = (place(mesh, topo, e[0]), place(mesh, topo, e[1]));
        if a <= b { (a, b) } else { (b, a) }
    };
    let twin = |i: usize| by_place.get(&key(i)).and_then(|l| l.iter().copied().find(|&j| j != i));
    // The pairs of islands to join, picked side first.
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for &(a, b) in picked {
        let Some(i) = topo.edge_index(a, b) else { continue };
        if !topo.border[i] {
            continue;
        }
        let Some(j) = twin(i) else { continue };
        let pair = (island_of(topo.edges[i][0]), island_of(topo.edges[j][0]));
        if !pairs.contains(&pair) && !pairs.contains(&(pair.1, pair.0)) {
            pairs.push(pair);
        }
    }
    let mut at: HashMap<u32, Vec2> = HashMap::new();
    let mut closed = Vec::new();
    let uv = |at: &HashMap<u32, Vec2>, p: u32| at.get(&p).copied().unwrap_or_else(|| topo.uv(mesh, p));
    for (keep, moving) in pairs {
        // The seam's matching corners: each point on the moving side and the one it meets.
        let mut meets: Vec<(u32, u32)> = Vec::new();
        for (i, e) in topo.edges.iter().enumerate() {
            if !topo.border[i] || island_of(e[0]) != keep {
                continue;
            }
            let Some(j) = twin(i) else { continue };
            let f = topo.edges[j];
            if island_of(f[0]) != moving {
                continue;
            }
            for &p in &e[..2] {
                if let Some(&q) = f[..2].iter().find(|&&q| place(mesh, topo, q) == place(mesh, topo, p)) {
                    meets.push((q, p));
                }
            }
            let ends = |p: u32| mesh.vertices[topo.vertices(p)[0] as usize].pos;
            closed.push((ends(e[0]), ends(e[1])));
        }
        meets.sort_unstable();
        meets.dedup();
        if meets.is_empty() {
            continue;
        }
        if keep == moving {
            // One island meeting itself: both sides to the middle.
            for &(q, p) in &meets {
                let mid = (uv(&at, q) + uv(&at, p)) * 0.5;
                at.insert(q, mid);
                at.insert(p, mid);
            }
            continue;
        }
        let points: Vec<u32> = (0..topo.point_count() as u32).filter(|&p| island_of(p) == moving).collect();
        // Mirrored first if the two lie opposite ways round, then the turn and shift that fits
        // the seam best.
        let flip = winding(mesh, islands, keep) * winding(mesh, islands, moving) < 0.0;
        let pre = |p: Vec2| if flip { Vec2::new(-p.x, p.y) } else { p };
        let from: Vec<Vec2> = meets.iter().map(|&(q, _)| pre(uv(&at, q))).collect();
        let to: Vec<Vec2> = meets.iter().map(|&(_, p)| uv(&at, p)).collect();
        let n = from.len() as f32;
        let (cf, ct) = (from.iter().copied().sum::<Vec2>() / n, to.iter().copied().sum::<Vec2>() / n);
        let (mut c, mut s) = (0.0f64, 0.0f64);
        for (a, b) in from.iter().zip(&to) {
            let (a, b) = (*a - cf, *b - ct);
            c += (a.x * b.x + a.y * b.y) as f64;
            s += (a.x * b.y - a.y * b.x) as f64;
        }
        let r = Vec2::from_angle(if c.abs() + s.abs() > 1e-20 { s.atan2(c) as f32 } else { 0.0 });
        for p in points {
            let q = pre(uv(&at, p));
            at.insert(p, ct + r.rotate(q - cf));
        }
        for &(q, p) in &meets {
            at.insert(q, uv(&at, p));
        }
    }
    Stitched { moved: at.into_iter().collect(), closed }
}

/// Which way round an island's triangles run in the layout: positive anticlockwise.
fn winding(mesh: &Mesh, islands: &[u32], island: u32) -> f32 {
    let mut sum = 0.0f64;
    for (t, &i) in islands.iter().enumerate() {
        if i == island {
            let uv = [0, 1, 2].map(|k| Vec2::from(mesh.vertices[mesh.indices[t * 3 + k] as usize].uv));
            sum += (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]) as f64;
        }
    }
    sum as f32
}

/// The layout cut along the picked edges (as layout points at their ends): where the cut
/// meets at a point, each side of it gets vertices of its own. A piece that comes away moves
/// `gap` clear of the cut; a slit opens by a hair, so its two sides stay apart. Gives the new
/// mesh and each of its vertices' UV from before (the new vertices', their originals'), or None
/// if nothing was cut.
pub fn split(mesh: &Mesh, topo: &Topology, islands: &[u32], picked: &[(u32, u32)], gap: f32) -> Option<(Mesh, Vec<[f32; 2]>)> {
    let cut: HashSet<(u32, u32)> = picked.iter().map(|&(a, b)| (a.min(b), a.max(b))).filter(|e| topo.edge_index(e.0, e.1).is_some_and(|i| !topo.border[i])).collect();
    if cut.is_empty() {
        return None;
    }
    let corner = |t: usize, k: usize| topo.point_of[mesh.indices[t * 3 + k] as usize];
    let cut_points: BTreeSet<u32> = cut.iter().flat_map(|e| [e.0, e.1]).collect();
    let touched_islands: HashSet<u32> = cut_points.iter().map(|&p| topo.island(p)).collect();
    // The triangles of the islands being cut, and which piece each is in once it is.
    let tris: Vec<usize> = (0..mesh.triangle_count()).filter(|&t| touched_islands.contains(&islands[t])).collect();
    let mut by_side: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for &t in &tris {
        for k in 0..3 {
            let (a, b) = (corner(t, k), corner(t, (k + 1) % 3));
            by_side.entry((a.min(b), a.max(b))).or_default().push(t);
        }
    }
    let mut around_of: HashMap<u32, Vec<usize>> = HashMap::new();
    for &t in &tris {
        for k in 0..3 {
            let p = corner(t, k);
            if cut_points.contains(&p) {
                around_of.entry(p).or_default().push(t);
            }
        }
    }
    let mut piece: HashMap<usize, usize> = HashMap::new();
    let mut pieces = 0;
    for &start in &tris {
        if piece.contains_key(&start) {
            continue;
        }
        piece.insert(start, pieces);
        let mut todo = vec![start];
        while let Some(t) = todo.pop() {
            for k in 0..3 {
                let (a, b) = (corner(t, k), corner(t, (k + 1) % 3));
                let side = (a.min(b), a.max(b));
                if cut.contains(&side) {
                    continue;
                }
                for &n in &by_side[&side] {
                    if !piece.contains_key(&n) {
                        piece.insert(n, pieces);
                        todo.push(n);
                    }
                }
            }
        }
        pieces += 1;
    }
    // Round each point on the cut, the fans of triangles between cut edges: each fan after the
    // first gets vertices of its own.
    let mut out = mesh.clone();
    let mut old_uv: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.uv).collect();
    let mut fan_of: HashMap<(usize, u32), usize> = HashMap::new();
    let mut nudge: Vec<(u32, Vec2)> = Vec::new();
    for &p in &cut_points {
        let around: Vec<usize> = around_of.get(&p).cloned().unwrap_or_default().into_iter().collect::<BTreeSet<_>>().into_iter().collect();
        let mut fan: HashMap<usize, usize> = HashMap::new();
        let mut fans = 0;
        for &start in &around {
            if fan.contains_key(&start) {
                continue;
            }
            fan.insert(start, fans);
            let mut todo = vec![start];
            while let Some(t) = todo.pop() {
                for k in 0..3 {
                    let (a, b) = (corner(t, k), corner(t, (k + 1) % 3));
                    if a != p && b != p {
                        continue;
                    }
                    let side = (a.min(b), a.max(b));
                    if cut.contains(&side) {
                        continue;
                    }
                    for &n in by_side.get(&side).into_iter().flatten() {
                        if around.contains(&n) && !fan.contains_key(&n) {
                            fan.insert(n, fans);
                            todo.push(n);
                        }
                    }
                }
            }
            fans += 1;
        }
        if fans < 2 {
            continue;
        }
        for (&t, &f) in &fan {
            fan_of.insert((t, p), f);
        }
        // A slit's sides open by a hair, each toward the middle of its own fan.
        let at = topo.uv(mesh, p);
        for f in 1..fans {
            let mid = fan.iter().filter(|(_, g)| **g == f).flat_map(|(&t, _)| (0..3).map(move |k| (t, k))).map(|(t, k)| topo.uv(mesh, corner(t, k))).sum::<Vec2>();
            let count = fan.values().filter(|g| **g == f).count() as f32 * 3.0;
            let dir = (mid / count - at).normalize_or_zero();
            nudge.push((p, dir));
        }
    }
    if fan_of.is_empty() {
        return None;
    }
    // New vertices for each fan after the first, shared by that fan's triangles.
    let mut copies: HashMap<(u32, usize), u32> = HashMap::new();
    for (&(t, p), &f) in &fan_of {
        if f == 0 {
            continue;
        }
        for k in 0..3 {
            let v = mesh.indices[t * 3 + k];
            if topo.point_of[v as usize] != p {
                continue;
            }
            let new = *copies.entry((v, f)).or_insert_with(|| {
                out.vertices.push(mesh.vertices[v as usize]);
                old_uv.push(mesh.vertices[v as usize].uv);
                out.vertices.len() as u32 - 1
            });
            out.indices[t * 3 + k] = new;
        }
    }
    // Where the cut parts a piece from the rest, the smaller side moves clear; otherwise each
    // new copy of a point opens a hair toward its fan.
    if pieces > 1 {
        let mut size = vec![0usize; pieces];
        for &p in piece.values() {
            size[p] += 1;
        }
        let biggest = (0..pieces).max_by_key(|&p| size[p]).unwrap_or(0);
        let cut_mid = cut_points.iter().map(|&p| topo.uv(mesh, p)).sum::<Vec2>() / cut_points.len() as f32;
        let mut moved_vertices = HashSet::new();
        for (&t, &pc) in &piece {
            if pc == biggest {
                continue;
            }
            let mid = piece.iter().filter(|(_, q)| **q == pc).map(|(&t, _)| (0..3).map(|k| topo.uv(mesh, corner(t, k))).sum::<Vec2>() / 3.0).sum::<Vec2>() / size[pc] as f32;
            let away = (mid - cut_mid).normalize_or(Vec2::X) * gap;
            for k in 0..3 {
                let v = out.indices[t * 3 + k];
                if moved_vertices.insert(v) {
                    let uv = Vec2::from(out.vertices[v as usize].uv) + away;
                    out.vertices[v as usize].uv = uv.to_array();
                }
            }
        }
    } else {
        let hair = gap * 0.1;
        for ((v, f), new) in &copies {
            let p = topo.point_of[*v as usize];
            if let Some((_, dir)) = nudge.iter().filter(|(q, _)| *q == p).nth(f - 1) {
                let uv = Vec2::from(out.vertices[*new as usize].uv) + *dir * hair;
                out.vertices[*new as usize].uv = uv.to_array();
            }
        }
    }
    crate::mesh::compute_tangents(&mut out.vertices, &out.indices);
    Some((out, old_uv))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;

    /// Two squares side by side on the model, cut apart in the layout: the right one sits
    /// off to the side, turned a quarter.
    fn apart() -> Mesh {
        let v = |pos: [f32; 3], uv: [f32; 2]| Vertex { pos, normal: [0.0, 1.0, 0.0], uv, tangent: [1.0, 0.0, 0.0, 1.0] };
        let vertices = vec![
            // Left square, laid out as it is.
            v([0.0, 0.0, 0.0], [0.0, 0.0]),
            v([1.0, 0.0, 0.0], [0.1, 0.0]),
            v([1.0, 0.0, 1.0], [0.1, 0.1]),
            v([0.0, 0.0, 1.0], [0.0, 0.1]),
            // Right square, its left side the left square's right side, far off and turned.
            v([1.0, 0.0, 0.0], [0.6, 0.5]),
            v([2.0, 0.0, 0.0], [0.6, 0.6]),
            v([2.0, 0.0, 1.0], [0.5, 0.6]),
            v([1.0, 0.0, 1.0], [0.5, 0.5]),
        ];
        let indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let mut m = Mesh::test_mesh(vertices, indices);
        m.has_uvs = true;
        m
    }

    #[test]
    fn stitch_brings_the_other_side_over_and_joins_it() {
        let m = apart();
        let islands = m.uv_islands();
        let topo = Topology::new(&m, &islands);
        let (a, b) = (topo.point_of[1], topo.point_of[2]);
        let s = stitch(&m, &topo, &islands, &[(a.min(b), a.max(b))]);
        assert_eq!(s.closed.len(), 1);
        let at: HashMap<u32, Vec2> = s.moved.into_iter().collect();
        // The right square's left side now on the left square's right side, and its far side
        // a square's width on.
        assert!(at[&topo.point_of[4]].distance(Vec2::new(0.1, 0.0)) < 1e-5);
        assert!(at[&topo.point_of[7]].distance(Vec2::new(0.1, 0.1)) < 1e-5);
        assert!(at[&topo.point_of[5]].distance(Vec2::new(0.2, 0.0)) < 1e-5, "{:?}", at[&topo.point_of[5]]);
        assert!(at[&topo.point_of[6]].distance(Vec2::new(0.2, 0.1)) < 1e-5);
    }

    #[test]
    fn across_a_seam_the_other_side_stands_beside_it() {
        let m = apart();
        let islands = m.uv_islands();
        let topo = Topology::new(&m, &islands);
        let active = vec![true; m.triangle_count()];
        let ghosts = seam_ghosts(&m, &topo, &active, 0.5);
        // The right square's corners (UVs off at 0.5..0.6) stand beside the left square's right
        // edge, a square's width on: x from 0.1 to 0.2.
        let right: Vec<_> = ghosts.iter().filter(|g| g.uv[0] >= 0.5).collect();
        assert!(!right.is_empty());
        for g in &right {
            assert!(g.pos[0] > 0.1 - 1e-4 && g.pos[0] < 0.2 + 1e-4 && g.pos[1] > -1e-4 && g.pos[1] < 0.1 + 1e-4, "{:?} at {:?}", g.uv, g.pos);
        }
        // And the left square's beside the right one's seam.
        assert!(ghosts.iter().any(|g| g.uv[0] < 0.2));
    }

    #[test]
    fn split_cuts_a_piece_away() {
        // The two squares joined in the layout, then split down the middle.
        let mut m = apart();
        for (v, uv) in [(4, [0.1, 0.0]), (5, [0.2, 0.0]), (6, [0.2, 0.1]), (7, [0.1, 0.1])] {
            m.vertices[v].uv = uv;
        }
        let islands = m.uv_islands();
        assert_eq!(islands.iter().collect::<HashSet<_>>().len(), 1, "one island to start");
        let topo = Topology::new(&m, &islands);
        let (a, b) = (topo.point_of[1], topo.point_of[2]);
        let (out, old) = split(&m, &topo, &islands, &[(a.min(b), a.max(b))], 0.01).expect("cut");
        assert_eq!(old.len(), out.vertices.len());
        assert_eq!(out.uv_islands().iter().collect::<HashSet<_>>().len(), 2, "two islands after");
    }
}
