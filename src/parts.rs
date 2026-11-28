//! Showing and hiding the parts of a model while you paint.
//!
//! A model's **parts** are the objects its file was made of: a glTF's nodes, an FBX's models,
//! an OBJ's `o` and `g` groups (see [`crate::mesh::Part`]). Each material is a part of the
//! picture too, since each is its own texture set. [`Visibility`] says which of either are
//! hidden. It is a view setting only: hidden parts aren't drawn, take no strokes and can't be
//! picked, but exports and bakes still hold every part.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::mesh::Mesh;

/// Which parts and materials are hidden.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Visibility {
    pub parts: BTreeSet<usize>,
    pub materials: BTreeSet<usize>,
}

/// Parts that share a name and a place in the hierarchy (a node with several primitives), as
/// one row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    /// What it hangs under, outermost first.
    pub parents: Vec<String>,
    /// Indices into [`Mesh::parts`].
    pub parts: Vec<usize>,
    pub triangles: usize,
}

/// Whether the mesh's parts still say where its triangles are: they tile its index list in order.
pub fn usable(mesh: &Mesh) -> bool {
    let mut at = 0u32;
    for p in &mesh.parts {
        if p.index_start != at {
            return false;
        }
        at += p.index_count;
    }
    !mesh.parts.is_empty() && at as usize == mesh.indices.len()
}

/// The rows of the parts list, in the order the file has them.
pub fn groups(mesh: &Mesh) -> Vec<Group> {
    if !usable(mesh) {
        return Vec::new();
    }
    let mut out: Vec<Group> = Vec::new();
    for (i, p) in mesh.parts.iter().enumerate() {
        match out.iter_mut().find(|g| g.name == p.name && g.parents == p.parents) {
            Some(g) => {
                g.parts.push(i);
                g.triangles += p.index_count as usize / 3;
            }
            None => out.push(Group { name: p.name.clone(), parents: p.parents.clone(), parts: vec![i], triangles: p.index_count as usize / 3 }),
        }
    }
    out
}

impl Visibility {
    pub fn is_clear(&self) -> bool {
        self.parts.is_empty() && self.materials.is_empty()
    }

    pub fn show_all(&mut self) {
        self.parts.clear();
        self.materials.clear();
    }

    /// Hidden parts that no longer exist (the model changed under them) go.
    pub fn trim(&mut self, mesh: &Mesh) {
        let n = if usable(mesh) { mesh.parts.len() } else { 0 };
        self.parts.retain(|&p| p < n);
        self.materials.retain(|&m| m < mesh.materials.len());
    }

    /// Whether every one of `parts` is hidden.
    pub fn all_hidden(&self, parts: &[usize]) -> bool {
        !parts.is_empty() && parts.iter().all(|p| self.parts.contains(p))
    }

    /// Hide a row of the list if any of it shows, else show it.
    pub fn toggle_parts(&mut self, parts: &[usize]) {
        if self.all_hidden(parts) {
            for p in parts {
                self.parts.remove(p);
            }
        } else {
            self.parts.extend(parts.iter().copied());
        }
    }

    pub fn toggle_material(&mut self, m: usize) {
        if !self.materials.remove(&m) {
            self.materials.insert(m);
        }
    }

    /// Show only `keep` (indices into the parts), hiding the rest, whatever the material.
    pub fn isolate_parts(&mut self, mesh: &Mesh, keep: &[usize]) {
        self.materials.clear();
        self.parts = (0..mesh.parts.len()).filter(|p| !keep.contains(p)).collect();
    }

    /// Show only material `m`.
    pub fn isolate_material(&mut self, mesh: &Mesh, m: usize) {
        self.parts.clear();
        self.materials = (0..mesh.materials.len()).filter(|&k| k != m).collect();
    }

    /// Whether `keep` is all that shows (so pressing Solo again should bring everything back).
    pub fn is_isolated_parts(&self, mesh: &Mesh, keep: &[usize]) -> bool {
        self.materials.is_empty() && !keep.is_empty() && self.parts.len() + keep.len() == mesh.parts.len() && keep.iter().all(|p| !self.parts.contains(p))
    }

    pub fn is_isolated_material(&self, mesh: &Mesh, m: usize) -> bool {
        self.parts.is_empty() && mesh.materials.len() > 1 && self.materials.len() + 1 == mesh.materials.len() && !self.materials.contains(&m)
    }

    /// Per triangle: whether it shows.
    pub fn shown(&self, mesh: &Mesh) -> Vec<bool> {
        let mut shown = vec![true; mesh.indices.len() / 3];
        if usable(mesh) {
            for &p in &self.parts {
                let part = &mesh.parts[p];
                shown[(part.index_start / 3) as usize..((part.index_start + part.index_count) / 3) as usize].fill(false);
            }
        }
        for s in &mesh.submeshes {
            if self.materials.contains(&s.material) {
                shown[(s.index_start / 3) as usize..((s.index_start + s.index_count) / 3) as usize].fill(false);
            }
        }
        shown
    }

    /// The index ranges to draw, each with its material: the model's own, cut where something
    /// is hidden.
    pub fn drawn(&self, mesh: &Mesh) -> Vec<(Range<u32>, usize)> {
        let shown = self.shown(mesh);
        let mut out = Vec::new();
        for s in &mesh.submeshes {
            let (first, last) = ((s.index_start / 3) as usize, ((s.index_start + s.index_count) / 3) as usize);
            let mut run: Option<usize> = None;
            for t in first..=last {
                let on = t < last && shown[t];
                match (run, on) {
                    (None, true) => run = Some(t),
                    (Some(from), false) => {
                        out.push((from as u32 * 3..t as u32 * 3, s.material));
                        run = None;
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

/// A selection (one grey byte a texel, `size` across) for painting through, with the texels of
/// triangles that are hidden taken out, so a stroke or a fill inside it can't land on something
/// you can't see. A texel a shown triangle also covers (overlapping UVs, a seam) stays. `None`
/// when nothing of `material` is hidden, so the selection is used as it is. The selection itself
/// isn't changed: show the part again and the cut-out texels are selected as they were.
pub fn cut_selection(mesh: &Mesh, shown: &[bool], material: usize, bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let (mut hidden, mut showing) = (Vec::new(), Vec::new());
    for t in 0..mesh.indices.len() / 3 {
        if mesh.material_of(t) != material {
            continue;
        }
        let idx = &mesh.indices[t * 3..t * 3 + 3];
        let uvs = [0, 1, 2].map(|k| mesh.vertices[idx[k] as usize].uv);
        if shown.get(t).copied().unwrap_or(true) { showing.push(uvs) } else { hidden.push(uvs) }
    }
    if hidden.is_empty() || bytes.len() != size * size {
        return None;
    }
    let (hidden, showing) = (crate::selection::triangles_mask(hidden.into_iter(), size), crate::selection::triangles_mask(showing.into_iter(), size));
    Some(bytes.iter().zip(hidden.iter().zip(&showing)).map(|(&v, (&h, &s))| if h > 0 && s == 0 { 0 } else { v }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Material, Part, Submesh, Vertex};

    /// Select across the two halves of the cube, hide one: the selection painted through has
    /// none of the hidden half's texels; show it again and it's as it was.
    #[test]
    fn a_selection_leaves_out_hidden_triangles_and_gets_them_back() {
        let mesh = crate::mesh::cube();
        let size = 64;
        let all = vec![255u8; size * size];
        let n = mesh.indices.len() / 3;
        let none_hidden = vec![true; n];
        assert!(cut_selection(&mesh, &none_hidden, 0, &all, size).is_none(), "nothing hidden: the selection is used as it is");
        let mut shown = vec![true; n];
        shown[..n / 2].fill(false);
        let cut = cut_selection(&mesh, &shown, 0, &all, size).expect("half the cube is hidden");
        let uvs = |range: std::ops::Range<usize>| -> Vec<[[f32; 2]; 3]> { range.map(|t| [0, 1, 2].map(|k| mesh.vertices[mesh.indices[t * 3 + k] as usize].uv)).collect() };
        let hidden_mask = crate::selection::triangles_mask(uvs(0..n / 2).into_iter(), size);
        let shown_mask = crate::selection::triangles_mask(uvs(n / 2..n).into_iter(), size);
        let (mut gone, mut kept) = (0, 0);
        for i in 0..size * size {
            if hidden_mask[i] > 0 && shown_mask[i] == 0 {
                assert_eq!(cut[i], 0, "texel {i} belongs to a hidden triangle only");
                gone += 1;
            } else {
                assert_eq!(cut[i], 255, "texel {i} isn't only a hidden triangle's");
                kept += 1;
            }
        }
        assert!(gone > 50 && kept > 50, "{gone} cut, {kept} kept");
        // The selection's own bytes weren't touched, and with everything shown again nothing is cut.
        assert!(all.iter().all(|&v| v == 255));
        assert!(cut_selection(&mesh, &none_hidden, 0, &all, size).is_none());
    }

    /// Six triangles: parts "Body" (two primitives, 0..2 and 4..6) and "Lid" (2..4 under
    /// "Chest"), in two materials.
    fn chest() -> Mesh {
        let v = |x: f32| Vertex { pos: [x, 0.0, 0.0], ..Default::default() };
        let part = |name: &str, parents: &[&str], from: u32, to: u32| Part { name: name.into(), parents: parents.iter().map(|s| s.to_string()).collect(), index_start: from * 3, index_count: (to - from) * 3 };
        Mesh {
            name: "chest".into(),
            vertices: (0..4).map(|i| v(i as f32)).collect(),
            indices: (0..18).map(|i| i % 4).collect(),
            submeshes: vec![Submesh { material: 0, index_start: 0, index_count: 12 }, Submesh { material: 1, index_start: 12, index_count: 6 }],
            has_uvs: true,
            materials: vec![Material::named("Wood"), Material::named("Iron")],
            parts: vec![part("Body", &["Chest"], 0, 2), part("Lid", &["Chest"], 2, 4), part("Body", &["Chest"], 4, 6)],
            source: None,
        }
    }

    #[test]
    fn primitives_of_one_node_are_one_row() {
        let g = groups(&chest());
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].name.as_str(), g[0].parts.clone(), g[0].triangles), ("Body", vec![0, 2], 4));
        assert_eq!(g[1].parents, ["Chest"]);
    }

    #[test]
    fn parts_that_dont_tile_the_triangles_are_not_used() {
        let mut m = chest();
        m.parts[1].index_start += 3;
        assert!(!usable(&m) && groups(&m).is_empty());
        let mut m = chest();
        m.parts.pop();
        assert!(!usable(&m));
    }

    #[test]
    fn hiding_a_part_cuts_its_triangles_out_of_what_is_drawn() {
        let m = chest();
        let mut v = Visibility::default();
        assert_eq!(v.drawn(&m), [(0..12, 0), (12..18, 1)]);
        v.toggle_parts(&[1]);
        assert_eq!(v.drawn(&m), [(0..6, 0), (12..18, 1)], "the lid's triangles are gone");
        v.toggle_parts(&[0, 2]);
        assert_eq!(v.drawn(&m), [], "every part hidden");
        v.toggle_parts(&[1]);
        assert_eq!(v.drawn(&m), [(6..12, 0)]);
        v.show_all();
        assert!(v.is_clear());
    }

    #[test]
    fn hiding_a_material_hides_its_parts_wherever_they_are() {
        let m = chest();
        let mut v = Visibility::default();
        v.toggle_material(1);
        assert_eq!(v.drawn(&m), [(0..12, 0)]);
        assert_eq!(v.shown(&m), [true, true, true, true, false, false]);
        v.toggle_material(1);
        assert!(v.is_clear());
    }

    #[test]
    fn isolating_shows_only_what_was_chosen_and_again_brings_it_back() {
        let m = chest();
        let mut v = Visibility::default();
        v.isolate_parts(&m, &[1]);
        assert_eq!(v.drawn(&m), [(6..12, 0)]);
        assert!(v.is_isolated_parts(&m, &[1]) && !v.is_isolated_parts(&m, &[0, 2]));
        v.isolate_material(&m, 1);
        assert_eq!(v.drawn(&m), [(12..18, 1)]);
        assert!(v.is_isolated_material(&m, 1) && !v.is_isolated_material(&m, 0));
    }

    #[test]
    fn a_hidden_part_the_model_no_longer_has_is_forgotten() {
        let mut m = chest();
        let mut v = Visibility::default();
        v.toggle_parts(&[1, 2]);
        v.toggle_material(1);
        m.parts.truncate(2);
        m.indices.truncate(12);
        m.submeshes.truncate(1);
        m.materials.truncate(1);
        v.trim(&m);
        assert_eq!(v, Visibility { parts: [1].into(), materials: BTreeSet::new() });
    }

    #[test]
    fn a_hidden_triangle_is_not_there_to_pick() {
        use glam::Vec3;
        // Two triangles stacked along z, the near one first in the list.
        let mut m = chest();
        m.vertices = vec![
            Vertex { pos: [-1.0, -1.0, 1.0], ..Default::default() },
            Vertex { pos: [1.0, -1.0, 1.0], ..Default::default() },
            Vertex { pos: [0.0, 1.0, 1.0], ..Default::default() },
            Vertex { pos: [-1.0, -1.0, 0.0], ..Default::default() },
            Vertex { pos: [1.0, -1.0, 0.0], ..Default::default() },
            Vertex { pos: [0.0, 1.0, 0.0], ..Default::default() },
        ];
        m.indices = vec![0, 1, 2, 3, 4, 5];
        let (from, dir) = (Vec3::new(0.0, 0.0, 5.0), -Vec3::Z);
        assert_eq!(m.raycast_shown(from, dir, None).unwrap().triangle, 0);
        assert_eq!(m.raycast_shown(from, dir, Some(&[false, true])).unwrap().triangle, 1, "through the hidden one");
        assert!(m.raycast_shown(from, dir, Some(&[false, false])).is_none());
    }

    #[test]
    fn what_is_hidden_is_saved_with_the_project_settings() {
        let settings = crate::project::Settings { hidden_parts: vec![1, 4], hidden_materials: vec![2], ..Default::default() };
        let back: crate::project::Settings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!((back.hidden_parts, back.hidden_materials), (vec![1, 4], vec![2]));
        let old: crate::project::Settings = serde_json::from_str("{}").unwrap();
        assert!(old.hidden_parts.is_empty(), "a project from before opens with everything showing");
    }
}
