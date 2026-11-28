//! Spreading a material's islands over more UDIM tiles. In Umber each tile is a material and
//! texture set of its own ("Body 1001", "Body 1002"), as UDIM models open and export, so a new
//! tile is a new material that some of the triangles move to.

use crate::mesh::{Mesh, Submesh, udim_of};
use std::collections::HashMap;

/// A material's name without its tile number: "Body" for "Body 1002", and for "Body".
pub fn base_name(name: &str) -> &str {
    match udim_of(name) {
        Some(n) => name.strip_suffix(&format!(" {n}")).unwrap_or(name),
        None => name,
    }
}

/// The tiles already taken by materials named `base`.
fn taken(mesh: &Mesh, base: &str) -> Vec<u32> {
    mesh.materials.iter().filter(|m| base_name(&m.name) == base).filter_map(|m| udim_of(&m.name)).collect()
}

/// Move each group of `material`'s triangles to a new material of its own, named for the next
/// free tiles ("Body 1002", "Body 1003"), and number `material` too ("Body" becomes "Body
/// 1001") if it wasn't a tile yet. Triangles keep their places in the index list, so anything
/// kept by triangle (pins, picks, seams) still points at the same ones; a submesh splits where
/// moved and unmoved triangles meet. Returns the new materials, one per group.
pub fn move_to_new_tiles(mesh: &mut Mesh, material: usize, groups: &[Vec<usize>]) -> Vec<usize> {
    let Some(source) = mesh.materials.get(material).cloned() else { return Vec::new() };
    let base = base_name(&source.name).to_owned();
    if udim_of(&source.name).is_none() {
        // 1001 is the first tile, so it's free unless another material already took it.
        let first = (1001..=1100).find(|n| !taken(mesh, &base).contains(n)).unwrap_or(1001);
        mesh.materials[material].name = format!("{base} {first}");
    }
    let mut made = Vec::with_capacity(groups.len());
    for _ in groups {
        let used = taken(mesh, &base);
        let next = (1001..=1100).find(|n| !used.contains(n)).unwrap_or(1100);
        let mut m = source.clone();
        m.name = format!("{base} {next}");
        made.push(mesh.materials.len());
        mesh.materials.push(m);
    }
    let mut goes: HashMap<usize, usize> = HashMap::new();
    for (g, tris) in groups.iter().enumerate() {
        for &t in tris {
            goes.insert(t, made[g]);
        }
    }
    let mut submeshes: Vec<Submesh> = Vec::with_capacity(mesh.submeshes.len() + groups.len());
    for s in &mesh.submeshes {
        if s.material != material {
            submeshes.push(s.clone());
            continue;
        }
        let first = s.index_start / 3;
        for t in first..first + s.index_count / 3 {
            let to = goes.get(&(t as usize)).copied().unwrap_or(material);
            match submeshes.last_mut() {
                Some(last) if last.material == to && last.index_start + last.index_count == t * 3 => last.index_count += 3,
                _ => submeshes.push(Submesh { material: to, index_start: t * 3, index_count: 3 }),
            }
        }
    }
    mesh.submeshes = submeshes;
    made
}

/// Islands shared out over `n` tiles so each gets about the same surface, so the texel density
/// comes out about the same on every tile once each is packed. `islands` gives each triangle's
/// island and `tris` the triangles to share out; biggest islands go first, each to the tile with
/// the least so far. The first group stays where it is.
pub fn share_out(mesh: &Mesh, tris: &[usize], islands: &[u32], n: usize) -> Vec<Vec<usize>> {
    let n = n.max(1);
    let mut area: HashMap<u32, f32> = HashMap::new();
    let mut members: HashMap<u32, Vec<usize>> = HashMap::new();
    for &t in tris {
        let p = [0, 1, 2].map(|c| glam::Vec3::from(mesh.vertices[mesh.indices[t * 3 + c] as usize].pos));
        let a = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
        let i = islands.get(t).copied().unwrap_or(u32::MAX);
        *area.entry(i).or_default() += a;
        members.entry(i).or_default().push(t);
    }
    let mut order: Vec<(u32, f32)> = area.into_iter().collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut groups = vec![Vec::new(); n];
    let mut load = vec![0.0f32; n];
    for (island, a) in order {
        let g = (0..n).min_by(|&x, &y| load[x].total_cmp(&load[y])).unwrap_or(0);
        load[g] += a;
        groups[g].extend(members.remove(&island).unwrap_or_default());
    }
    for g in &mut groups {
        g.sort_unstable();
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Material, Vertex};

    /// Four separate unit triangles in one submesh of material 0, a fifth in material 1.
    fn five() -> Mesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for t in 0..5 {
            for c in 0..3 {
                let mut v = Vertex::default();
                v.pos = [t as f32 * 2.0 + if c == 1 { 1.0 } else { 0.0 }, if c == 2 { 1.0 } else { 0.0 }, 0.0];
                indices.push(vertices.len() as u32);
                vertices.push(v);
            }
        }
        Mesh {
            name: "five".into(),
            vertices,
            indices,
            submeshes: vec![Submesh { material: 0, index_start: 0, index_count: 12 }, Submesh { material: 1, index_start: 12, index_count: 3 }],
            has_uvs: true,
            materials: vec![Material::named("Body"), Material::named("Trim")],
            parts: Vec::new(),
            source: None,
        }
    }

    #[test]
    fn moved_triangles_get_a_tile_of_their_own() {
        let mut mesh = five();
        let made = move_to_new_tiles(&mut mesh, 0, &[vec![1, 3]]);
        assert_eq!(made, vec![2]);
        let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Body 1001", "Trim", "Body 1002"]);
        // Triangle by triangle, in place: 0 stays, 1 moves, 2 stays, 3 moves; Trim untouched.
        let of = |t: u32| mesh.submeshes.iter().find(|s| (s.index_start..s.index_start + s.index_count).contains(&(t * 3))).map(|s| s.material);
        assert_eq!((0..5).map(of).collect::<Vec<_>>(), [Some(0), Some(2), Some(0), Some(2), Some(1)]);
        assert_eq!(mesh.indices.len(), 15);
    }

    #[test]
    fn a_second_move_takes_the_next_tile() {
        let mut mesh = five();
        move_to_new_tiles(&mut mesh, 0, &[vec![3]]);
        let made = move_to_new_tiles(&mut mesh, 2, &[vec![3]]);
        assert_eq!(mesh.materials[made[0]].name, "Body 1003");
        assert_eq!(mesh.materials[2].name, "Body 1002");
    }

    #[test]
    fn islands_share_out_by_surface() {
        let mesh = five();
        // Islands: triangles 0 and 1 together, 2 alone, 3 alone.
        let groups = share_out(&mesh, &[0, 1, 2, 3], &[7, 7, 8, 9, 0], 2);
        assert_eq!(groups.len(), 2);
        let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
        assert_eq!(sizes, [2, 2]);
        assert!(groups.iter().any(|g| g == &vec![0, 1]));
        assert_eq!(base_name("Body 1002"), "Body");
        assert_eq!(base_name("Crate 2"), "Crate 2");
    }
}
