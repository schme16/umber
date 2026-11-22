//! Stacking islands that are the same shape on the model (every bolt, every rivet, a prop's
//! mirrored halves) so they share texels and paint, and finding which already do.

use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::mesh::Mesh;

/// An island and the corner-for-corner match from its vertices to the first island of its
/// group.
pub struct Alike {
    pub island: u32,
    pub to_first: HashMap<u32, u32>,
}

/// The islands among `which` that are the same shape on the model, in groups of two or more,
/// each led by the lowest-numbered (or `lead`, when it's in the group). Two islands match when
/// their triangles, taken in order, have the same sides as each other: copies of one part, or
/// its mirror image.
pub fn alike(mesh: &Mesh, islands: &[u32], which: &HashSet<u32>, lead: Option<u32>) -> Vec<Vec<Alike>> {
    let mut tris: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (t, &i) in islands.iter().enumerate() {
        if which.contains(&i) {
            tris.entry(i).or_default().push(t);
        }
    }
    let pos = |v: u32| Vec3::from(mesh.vertices[v as usize].pos);
    // Each island's area on the model, to rule most pairs out at a glance.
    let area: HashMap<u32, f32> = tris
        .iter()
        .map(|(&i, ts)| {
            let a = ts.iter().map(|&t| {
                let [a, b, c] = [0, 1, 2].map(|k| pos(mesh.indices[t * 3 + k]));
                (b - a).cross(c - a).length() * 0.5
            });
            (i, a.sum())
        })
        .collect();
    let mut order: Vec<u32> = tris.keys().copied().collect();
    if let Some(l) = lead.filter(|l| tris.contains_key(l)) {
        order.retain(|i| *i != l);
        order.insert(0, l);
    }
    let mut taken: HashSet<u32> = HashSet::new();
    let mut groups = Vec::new();
    for (n, &a) in order.iter().enumerate() {
        if taken.contains(&a) {
            continue;
        }
        let mut group = vec![Alike { island: a, to_first: tris[&a].iter().flat_map(|&t| (0..3).map(move |k| mesh.indices[t * 3 + k])).map(|v| (v, v)).collect() }];
        for &b in &order[n + 1..] {
            if taken.contains(&b) || tris[&b].len() != tris[&a].len() {
                continue;
            }
            let (x, y) = (area[&a], area[&b]);
            if (x - y).abs() > 1e-3 * x.max(y) {
                continue;
            }
            if let Some(to_first) = matched(mesh, &tris[&a], &tris[&b]) {
                taken.insert(b);
                group.push(Alike { island: b, to_first });
            }
        }
        if group.len() > 1 {
            taken.insert(a);
            groups.push(group);
        }
    }
    groups
}

/// Lay the island of triangles `member` exactly over the one of `lead` (the same shape, in
/// order), carrying paint from `lead`'s old place: `old_uv` is each vertex's UV to take paint
/// from. False if they don't match.
pub fn lay_over(mesh: &mut Mesh, old_uv: &mut [[f32; 2]], lead: &[usize], member: &[usize]) -> bool {
    let Some(map) = matched(mesh, lead, member) else { return false };
    for (v, f) in map {
        mesh.vertices[v as usize].uv = mesh.vertices[f as usize].uv;
        old_uv[v as usize] = old_uv[f as usize];
    }
    true
}

/// The match from `b`'s vertices to `a`'s, if their triangles, in order, have the same sides.
fn matched(mesh: &Mesh, a: &[usize], b: &[usize]) -> Option<HashMap<u32, u32>> {
    let pos = |v: u32| Vec3::from(mesh.vertices[v as usize].pos);
    let mean = a.iter().map(|&t| pos(mesh.indices[t * 3]).distance(pos(mesh.indices[t * 3 + 1]))).sum::<f32>() / a.len().max(1) as f32;
    let tol = 1e-3 * mean.max(1e-6);
    let mut map: HashMap<u32, u32> = HashMap::new();
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1], [2, 1, 0], [1, 0, 2]];
    for (&ta, &tb) in a.iter().zip(b) {
        let va = [0, 1, 2].map(|k| mesh.indices[ta * 3 + k]);
        let vb = [0, 1, 2].map(|k| mesh.indices[tb * 3 + k]);
        let sides = |v: [u32; 3]| [0, 1, 2].map(|k| pos(v[k]).distance(pos(v[(k + 1) % 3])));
        let sa = sides(va);
        let fits = ORDERS.iter().find(|o| {
            let w = o.map(|k| vb[k]);
            let sw = sides(w);
            (0..3).all(|k| (sa[k] - sw[k]).abs() <= tol) && (0..3).all(|k| map.get(&w[k]).is_none_or(|&m| m == va[k]))
        })?;
        for k in 0..3 {
            map.insert(vb[fits[k]], va[k]);
        }
    }
    Some(map)
}

/// Whether a group's member already sits on its first: every matched corner at the same UV.
pub fn stacked(mesh: &Mesh, member: &Alike) -> bool {
    member.to_first.iter().all(|(&v, &f)| Vec2::from(mesh.vertices[v as usize].uv).distance(Vec2::from(mesh.vertices[f as usize].uv)) < 1e-6)
}

/// The mesh with every group's other islands laid exactly over its first, and each vertex's UV
/// to carry paint from: the first's, so the stack shows the first's paint.
pub fn stack(mesh: &Mesh, groups: &[Vec<Alike>]) -> (Mesh, Vec<[f32; 2]>, usize) {
    let mut out = mesh.clone();
    let mut old_uv: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.uv).collect();
    let mut moved = 0;
    for group in groups {
        for member in &group[1..] {
            if stacked(mesh, member) {
                continue;
            }
            moved += 1;
            for (&v, &f) in &member.to_first {
                out.vertices[v as usize].uv = mesh.vertices[f as usize].uv;
                old_uv[v as usize] = mesh.vertices[f as usize].uv;
            }
        }
    }
    crate::mesh::compute_tangents(&mut out.vertices, &out.indices);
    (out, old_uv, moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;

    /// Three little squares on the model: two the same, one bigger; and the second of the same
    /// pair is mirrored. Each laid out somewhere of its own.
    fn parts() -> Mesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let square = |at: Vec3, size: f32, mirror: bool, uv: Vec2, vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>| {
            let base = vertices.len() as u32;
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let x = if mirror { -x } else { x };
                vertices.push(Vertex { pos: (at + Vec3::new(x * size, 0.0, y * size)).into(), normal: [0.0, 1.0, 0.0], uv: (uv + Vec2::new(x.abs(), y) * 0.1).into(), tangent: [1.0, 0.0, 0.0, 1.0] });
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
        };
        square(Vec3::ZERO, 1.0, false, Vec2::new(0.0, 0.0), &mut vertices, &mut indices);
        square(Vec3::X * 5.0, 1.0, true, Vec2::new(0.5, 0.5), &mut vertices, &mut indices);
        square(Vec3::Z * 5.0, 2.0, false, Vec2::new(0.2, 0.7), &mut vertices, &mut indices);
        let mut m = Mesh::test_mesh(vertices, indices);
        m.has_uvs = true;
        m
    }

    #[test]
    fn the_same_part_stacks_and_a_bigger_one_does_not() {
        let m = parts();
        let islands = m.uv_islands();
        let all: HashSet<u32> = islands.iter().copied().collect();
        assert_eq!(all.len(), 3);
        let groups = alike(&m, &islands, &all, None);
        assert_eq!(groups.len(), 1, "the two small squares");
        assert_eq!(groups[0].len(), 2);
        assert!(!stacked(&m, &groups[0][1]));
        let (out, old, n) = stack(&m, &groups);
        assert_eq!(n, 1);
        assert_eq!(old.len(), out.vertices.len());
        // The second square's corners now on the first's.
        for v in 4..8 {
            let uv = Vec2::from(out.vertices[v].uv);
            assert!((0..4).any(|f| uv.distance(Vec2::from(out.vertices[f].uv)) < 1e-6), "corner {v} at {uv}");
        }
        let after = alike(&out, &out.uv_islands(), &out.uv_islands().into_iter().collect(), None);
        assert!(after.iter().flatten().skip(1).all(|m| stacked(&out, m)) || after.is_empty());
    }
}
