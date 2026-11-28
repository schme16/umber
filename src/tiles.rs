//! UDIM tiles that share one layer stack.
//!
//! A model whose UVs spread over several UDIM tiles opens with each tile as a texture set of
//! its own ("Body 1001", "Body 1002"), at the project's map size, so no texture is bigger than
//! the others. Joined, the tiles of one material act as a single material: one list of layers
//! (the panel shows one), where a layer made, changed, hidden, masked or moved in one tile is
//! the same layer in all of them, and a stroke, fill or decal that reaches over a tile's border
//! carries on into the next tile's texture.
//!
//! The layers of the tiles are twins: they have the same [`Layer::uid`], and everything about
//! them but their pixels (and mask pixels) is the same. Pixels stay each tile's own. After any
//! change to a stack, [`mirror`] brings the other tiles' stacks into line with the one that
//! changed, making a blank twin for a layer they lack and keeping the pixels of those they have.

use std::rc::Rc;

use eframe::egui_wgpu::wgpu;

use crate::mesh::udim_of;
use crate::texset::{self, Layer, LayerKind, Mask, PaintPixels, TextureSet};

/// "Body" and 1002 for "Body 1002".
pub fn parts(name: &str) -> Option<(&str, u32)> {
    let n = udim_of(name)?;
    Some((name.strip_suffix(&format!(" {n}"))?, n))
}

/// Where UDIM tile `n` starts in UV space, as Umber lays UVs (right, and down): tile 1002 is one
/// to the right, 1011 one up.
pub fn origin_of(n: u32) -> [f32; 2] {
    let i = n.saturating_sub(1001);
    [(i % 10) as f32, -((i / 10) as f32)]
}

/// Where the tile `set` paints starts in UV space: nothing unless it's joined.
pub fn origin(set: &TextureSet) -> [f32; 2] {
    if !set.joined {
        return [0.0; 2];
    }
    parts(&set.name).map_or([0.0; 2], |(_, n)| origin_of(n))
}

/// The tile a set paints, when it's joined.
pub fn tile_of(set: &TextureSet) -> Option<u32> {
    set.joined.then(|| parts(&set.name).map(|(_, n)| n)).flatten()
}

/// Sets that share `of`'s stack, in tile order (`of` among them); just `of` when it isn't joined.
pub fn group(sets: &[TextureSet], of: usize) -> Vec<usize> {
    let Some(base) = sets.get(of).filter(|s| s.joined).and_then(|s| parts(&s.name)).map(|(b, _)| b) else { return vec![of] };
    let mut all: Vec<(u32, usize)> = sets.iter().enumerate().filter(|(_, s)| s.joined).filter_map(|(i, s)| parts(&s.name).filter(|(b, _)| *b == base).map(|(_, n)| (n, i))).collect();
    all.sort_unstable();
    all.into_iter().map(|(_, i)| i).collect()
}

/// Every group of joined tiles, each in tile order.
pub fn groups(sets: &[TextureSet]) -> Vec<Vec<usize>> {
    let mut seen = vec![false; sets.len()];
    let mut out = Vec::new();
    for i in 0..sets.len() {
        if seen[i] || !sets[i].joined {
            continue;
        }
        let g = group(sets, i);
        for &m in &g {
            seen[m] = true;
        }
        if g.len() > 1 {
            out.push(g);
        }
    }
    out
}

/// Tiles of one material that are separate sets as they were made (by name), for offering to
/// join them: each group in tile order, with sets already joined left out.
pub fn joinable(sets: &[TextureSet]) -> Vec<Vec<usize>> {
    let mut by_base: Vec<(String, Vec<(u32, usize)>)> = Vec::new();
    for (i, s) in sets.iter().enumerate().filter(|(_, s)| !s.joined) {
        let Some((base, n)) = parts(&s.name) else { continue };
        match by_base.iter_mut().find(|(b, _)| b == base) {
            Some((_, list)) => list.push((n, i)),
            None => by_base.push((base.to_owned(), vec![(n, i)])),
        }
    }
    by_base
        .into_iter()
        .filter(|(_, l)| l.len() > 1)
        .map(|(_, mut l)| {
            l.sort_unstable();
            l.into_iter().map(|(_, i)| i).collect()
        })
        .collect()
}

/// Whether the stacks of these sets have the same layers (their kinds and order), which is what
/// joining them as they are needs.
pub fn stacks_match(sets: &[TextureSet], members: &[usize]) -> bool {
    let Some(first) = members.first().and_then(|&i| sets.get(i)) else { return true };
    members.iter().all(|&m| {
        let s = &sets[m];
        s.layers.len() == first.layers.len() && s.layers.iter().zip(&first.layers).all(|(a, b)| a.name == b.name && std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind) && a.in_folder == b.in_folder && a.is_paint() == b.is_paint())
    })
}

/// Give the layers at the same place in each of these sets' stacks one `uid`, as they are when a
/// project is opened or tiles are joined: they must have the same number of layers.
pub fn relink(sets: &mut [TextureSet], members: &[usize]) {
    let n = members.iter().map(|&m| sets[m].layers.len()).min().unwrap_or(0);
    for k in 0..n {
        let uid = texset::fresh_uid();
        for &m in members {
            sets[m].layers[k].uid = uid;
        }
    }
}

/// Settings of `a` laid on `twin`, which keeps its own pixels (and mask pixels).
fn follow(twin: &Layer, a: &Layer, size: u32, origin: [f32; 2], device: &wgpu::Device, queue: &wgpu::Queue) -> (Layer, bool) {
    let mut n = a.clone();
    // A fill the layer was painted on (so it lost its settings) is laid as it was first, here too.
    n.px = if twin.awaits_pixels() && twin.placed.is_some() && a.placed.is_none() {
        let mut laid = twin.clone();
        laid.unplace(device, queue);
        laid.px
    } else {
        twin.px.clone()
    };
    n.mask = match (&a.mask, &twin.mask) {
        (Some(_), Some(m)) => Some(m.clone()),
        (Some(_), None) => Some(Rc::new(Mask::white(device, queue, size))),
        (None, _) => None,
    };
    // What a smart mask was last made from is this tile's own; the recipe is the layer's, and
    // a mask made from another recipe is made again from this tile's bakes.
    let stale = a.smart.as_ref().map(|s| s.recipe) != twin.smart.as_ref().map(|s| s.recipe);
    if let (Some(sm), Some(t)) = (&mut n.smart, &twin.smart) {
        sm.last = t.last.clone();
    }
    n.placed = a.placed.clone().map(|mut p| {
        p.origin = origin;
        p
    });
    // A fill laid from its settings is laid again when they are not the twin's.
    if twin.awaits_pixels() && n.placed.as_ref().map(|p| (p.scale, p.turn, p.offset, p.base_tile, p.origin)) != twin.placed.as_ref().map(|p| (p.scale, p.turn, p.offset, p.base_tile, p.origin)) {
        n.laid_again();
    }
    (n, stale)
}

/// A layer like `a` for a tile that has none: a copy of `a`'s twin's source when it was copied,
/// a fill laid from the same settings, or a blank layer of the same kind.
fn blank_twin(a: &Layer, old: &[Layer], size: u32, origin: [f32; 2], device: &wgpu::Device, queue: &wgpu::Queue) -> (Layer, bool) {
    let copied = a.from.and_then(|f| old.iter().find(|l| l.uid == f)).filter(|l| l.is_paint() && a.is_paint());
    let n = match copied {
        Some(source) => {
            let mut c = source.duplicate(device, queue);
            if let (Some(m), Some(_)) = (&source.mask, &a.mask) {
                let fresh = Mask::blank(device, size);
                texset::resample(device, queue, &m.texture, &fresh.texture);
                c.mask = Some(Rc::new(fresh));
            }
            c.name = a.name.clone();
            c
        }
        None => {
            let mut c = a.clone();
            c.mask = None;
            if a.is_paint() {
                match a.lazy_resized(size) {
                    Some(px) => c.px = px,
                    None => c.set_pixels(Some(Rc::new(PaintPixels::new(device, size)))),
                }
            }
            c.smart = None;
            c
        }
    };
    // Settings like the original's, the twin's own mask, and one `uid`.
    let kept = n.clone();
    let (mut n, stale) = follow(&kept, a, size, origin, device, queue);
    n.px = kept.px;
    n.uid = a.uid;
    n.from = a.from;
    if matches!(n.kind, LayerKind::Paint) && n.mask.is_none() && a.mask.is_some() {
        n.mask = Some(Rc::new(Mask::white(device, queue, size)));
    }
    (n, stale)
}

/// Bring the other tiles of `from`'s group into line with `from`'s stack: the same layers in the
/// same order with the same settings, each keeping its own pixels. A layer a tile lacks is made
/// blank there (or copied, when it was a copy); one `from` lacks is dropped. Gives back the
/// smart masks (set, layer) that now need making again from their set's bakes.
pub fn mirror(sets: &mut [TextureSet], from: usize, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<(usize, usize)> {
    let members = group(sets, from);
    let mut stale = Vec::new();
    if members.len() < 2 {
        return stale;
    }
    let (layers, selected) = (sets[from].layers.clone(), sets[from].selected);
    for &m in members.iter().filter(|&&m| m != from) {
        let (size, origin) = (sets[m].size, origin(&sets[m]));
        let old = std::mem::take(&mut sets[m].layers);
        let mut taken = vec![false; old.len()];
        let mut out = Vec::with_capacity(layers.len());
        for a in &layers {
            let at = old.iter().enumerate().position(|(i, l)| !taken[i] && l.uid == a.uid);
            let (layer, remake) = match at {
                Some(i) => {
                    taken[i] = true;
                    follow(&old[i], a, size, origin, device, queue)
                }
                None => blank_twin(a, &old, size, origin, device, queue),
            };
            if remake && layer.smart.is_some() {
                stale.push((m, out.len()));
            }
            out.push(layer);
        }
        let set = &mut sets[m];
        set.layers = out;
        set.selected = selected.min(set.layers.len().saturating_sub(1));
        // Bakes made for the old stack's smart masks still hold: refreshed by their owner.
        set.touch();
    }
    stale
}

/// The model as UDIM models are exchanged: each joined tile's UVs back where its tile lies (1001
/// is 0 to 1, 1002 is 1 to 2, 1011 is up one), and the tiles of a material one material again.
/// `joined` says, for each of the mesh's materials, whether it is a tile that shares a stack.
/// Also gives, for each material of the result, the material (and so set) whose maps stand for
/// it: the first tile's. Triangles stay in their order.
pub fn true_udims(mesh: &crate::mesh::Mesh, joined: &[bool]) -> (crate::mesh::Mesh, Vec<usize>) {
    let tile = |m: usize| -> Option<(&str, u32)> { joined.get(m).copied().filter(|j| *j).and_then(|_| mesh.materials.get(m)).and_then(|mat| parts(&mat.name)) };
    // Each old material's new one: tiles of a base name share, lowest tile first.
    let mut new_of = vec![0usize; mesh.materials.len()];
    let mut stand_for: Vec<usize> = Vec::new();
    let mut bases: Vec<(String, usize)> = Vec::new();
    let mut order: Vec<usize> = (0..mesh.materials.len()).collect();
    order.sort_by_key(|&m| tile(m).map_or(0, |(_, n)| n));
    for &m in &order {
        match tile(m) {
            Some((base, _)) => match bases.iter().find(|(b, _)| b == base) {
                Some(&(_, i)) => new_of[m] = i,
                None => {
                    bases.push((base.to_owned(), stand_for.len()));
                    new_of[m] = stand_for.len();
                    stand_for.push(m);
                }
            },
            None => {
                new_of[m] = stand_for.len();
                stand_for.push(m);
            }
        }
    }
    // Present them in the order the materials were in, by their first tile.
    let mut by_first: Vec<usize> = (0..stand_for.len()).collect();
    by_first.sort_by_key(|&i| (0..mesh.materials.len()).find(|&m| new_of[m] == i).unwrap_or(usize::MAX));
    let mut rank = vec![0usize; by_first.len()];
    for (r, &i) in by_first.iter().enumerate() {
        rank[i] = r;
    }
    let new_of: Vec<usize> = new_of.into_iter().map(|i| rank[i]).collect();
    let stand_for: Vec<usize> = by_first.iter().map(|&i| stand_for[i]).collect();

    let mut out = mesh.clone();
    out.materials = stand_for
        .iter()
        .map(|&m| {
            let mut material = mesh.materials[m].clone();
            if let Some((base, _)) = tile(m) {
                material.name = base.to_owned();
            }
            material
        })
        .collect();
    // A vertex a tile uses is moved into the tile; one two tiles use is made again for the second.
    let mut claimed: Vec<Option<[i32; 2]>> = vec![None; mesh.vertices.len()];
    let mut again: std::collections::HashMap<(u32, [i32; 2]), u32> = std::collections::HashMap::new();
    let mut submeshes: Vec<crate::mesh::Submesh> = Vec::new();
    for sub in &mesh.submeshes {
        let o = tile(sub.material).map_or([0.0; 2], |(_, n)| origin_of(n));
        let key = [o[0] as i32, o[1] as i32];
        for k in sub.index_start as usize..(sub.index_start + sub.index_count) as usize {
            let v = mesh.indices[k];
            match claimed[v as usize] {
                None => {
                    claimed[v as usize] = Some(key);
                    let uv = &mut out.vertices[v as usize].uv;
                    (uv[0], uv[1]) = (uv[0] + o[0], uv[1] + o[1]);
                }
                Some(c) if c == key => {}
                Some(_) => {
                    let n = *again.entry((v, key)).or_insert_with(|| {
                        let mut copy = mesh.vertices[v as usize];
                        copy.uv = [copy.uv[0] + o[0], copy.uv[1] + o[1]];
                        out.vertices.push(copy);
                        out.vertices.len() as u32 - 1
                    });
                    out.indices[k] = n;
                }
            }
        }
        let material = new_of[sub.material];
        match submeshes.last_mut() {
            Some(last) if last.material == material && last.index_start + last.index_count == sub.index_start => last.index_count += sub.index_count,
            _ => submeshes.push(crate::mesh::Submesh { material, index_start: sub.index_start, index_count: sub.index_count }),
        }
    }
    out.submeshes = submeshes;
    (out, stand_for)
}

/// Whether anything in a joined group's stacks needs [`mirror`]ing: some tile's stack has changed
/// since it was last recorded. The one to take as the truth is `active` if it is among them.
pub fn changed(sets: &[TextureSet], active: usize) -> Vec<usize> {
    let mut from = Vec::new();
    for g in groups(sets) {
        let ch: Vec<usize> = g.iter().copied().filter(|&i| !texset::same_stack(&sets[i].layers, &sets[i].committed)).collect();
        let Some(&first) = ch.first() else { continue };
        from.push(if ch.contains(&active) { active } else { first });
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_names_and_origins() {
        assert_eq!(parts("Body 1002"), Some(("Body", 1002)));
        assert_eq!(parts("Crate 2"), None);
        assert_eq!(parts("1001"), None);
        assert_eq!(origin_of(1001), [0.0, 0.0]);
        assert_eq!(origin_of(1002), [1.0, 0.0]);
        // Rows go up in the UDIM way, which is down in Umber's v.
        assert_eq!(origin_of(1012), [1.0, -1.0]);
    }
}

#[cfg(test)]
mod stack_tests {
    use super::*;
    use crate::texset::tests::gpu;
    use crate::texset::{Channels, Compositor, Fill};
    use eframe::egui::Color32;

    fn tile_sets(device: &wgpu::Device, queue: &wgpu::Queue, comp: &Compositor) -> Vec<TextureSet> {
        let mut sets: Vec<TextureSet> = ["Body 1001", "Body 1002", "Crate"]
            .iter()
            .map(|n| {
                let mut s = comp.new_set(device, queue, &crate::mesh::Material::named(*n), 256);
                s.layers.push(Layer::paint(device, "Paint", 256));
                s.committed = s.layers.clone();
                s
            })
            .collect();
        sets[0].joined = true;
        sets[1].joined = true;
        relink(&mut sets, &[0, 1]);
        sets
    }

    fn texel(device: &wgpu::Device, queue: &wgpu::Queue, layer: &Layer) -> u8 {
        texset::read_texel(device, queue, &layer.pixels().expect("paint").color, 3, 3, 4)[3]
    }

    /// A layer made, changed, copied, reordered or taken away in one tile is the same in the
    /// other, which keeps the paint on the layers it has.
    #[test]
    fn a_stack_change_in_one_tile_follows_in_the_other() {
        let (device, queue) = gpu();
        let comp = Compositor::new(&device, &queue);
        let mut sets = tile_sets(&device, &queue, &comp);
        assert_eq!(group(&sets, 1), vec![0, 1]);
        assert_eq!(group(&sets, 2), vec![2], "another material isn't in it");
        // Paint on the paint layer of tile 1002.
        texset::write_full(&queue, &sets[1].layers[1].pixels().unwrap().color, &vec![200u8; 256 * 256 * 4], 4);
        assert_eq!(texel(&device, &queue, &sets[1].layers[1]), 200);
        // A new layer, a new setting and a blend mode in 1001.
        sets[0].layers.push(Layer::fill("Rust", Fill { colour: Color32::RED, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL }));
        sets[0].layers.push(Layer::paint(&device, "Dirt", 256));
        sets[0].layers[1].opacity = 0.4;
        sets[0].layers[1].visible = false;
        sets[0].selected = 3;
        assert_eq!(changed(&sets, 0), vec![0]);
        mirror(&mut sets, 0, &device, &queue);
        let names: Vec<&str> = sets[1].layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Base material", "Paint", "Rust", "Dirt"]);
        assert_eq!(sets[1].layers[1].opacity, 0.4);
        assert!(!sets[1].layers[1].visible);
        assert_eq!(sets[1].selected, 3);
        assert_eq!(texel(&device, &queue, &sets[1].layers[1]), 200, "the paint on 1002 stays");
        assert!(sets[1].layers[3].is_paint() && !sets[1].layers[2].is_paint());
        assert_eq!(sets[1].layers[3].pixels().unwrap().size(), 256, "a layer of its own, the size of its tile");
        assert!(!std::rc::Rc::ptr_eq(sets[0].layers[3].pixels().unwrap(), sets[1].layers[3].pixels().unwrap()), "each tile paints its own texture");
        assert_eq!(sets[0].layers.iter().map(|l| l.uid).collect::<Vec<_>>(), sets[1].layers.iter().map(|l| l.uid).collect::<Vec<_>>());
        assert_eq!(sets[2].layers.len(), 2, "another material is left alone");
        // Recorded, nothing more to do.
        for s in sets.iter_mut() {
            s.committed = s.layers.clone();
        }
        assert!(changed(&sets, 0).is_empty());

        // Move the paint layer up and copy it, in 1002 this time; 1001 follows, copying its own paint.
        sets[1].layers.swap(1, 2);
        let copy = sets[1].layers[2].duplicate(&device, &queue);
        sets[1].layers.insert(3, copy);
        assert_eq!(changed(&sets, 1), vec![1]);
        mirror(&mut sets, 1, &device, &queue);
        let names: Vec<&str> = sets[0].layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Base material", "Rust", "Paint", "Paint copy", "Dirt"]);
        assert_eq!(texel(&device, &queue, &sets[0].layers[2]), 0, "1001's paint is still its own, which is none");
        // Taking one away.
        for s in sets.iter_mut() {
            s.committed = s.layers.clone();
        }
        sets[0].layers.remove(1);
        mirror(&mut sets, 0, &device, &queue);
        assert_eq!(sets[1].layers.len(), 4);
        assert!(sets[1].layers.iter().all(|l| l.name != "Rust"));
    }

    /// A tile's pattern carries on from the tile before it: reading 1002 as 1001 does, a repeat on.
    #[test]
    fn a_fill_pattern_runs_on_across_tiles() {
        let t = crate::brush::TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 0.4, rotation: 0.0, offset: [0.0; 2], break_up: false };
        let (device, queue) = gpu();
        let texture = crate::brush_texture::GpuTexture::upload(
            &device,
            &queue,
            &crate::brush_texture::Pixels {
                colour: crate::mesh::Image { width: 2, height: 2, rgba: vec![255; 16] },
                height: crate::mesh::Image { width: 2, height: 2, rgba: vec![255; 16] },
                effects: None,
                rough_map: false,
                metal_map: false,
                found: Vec::new(),
            },
        );
        let placed = |origin: [f32; 2]| {
            let paint = crate::brush::Paint { texture: Some(t), ..crate::lay_tests::plain_paint() };
            texset::Placement {
                source: crate::brush_texture::Source::Pattern(crate::brush_texture::Pattern::Bricks),
                texture: texture.clone(),
                paint,
                view: crate::brush::View { view_proj: glam::Mat4::IDENTITY, eye: glam::Vec3::ZERO, size: [1, 1], along: None, flat: false },
                base_tile: 0.4,
                scale: 1.0,
                turn: 0.0,
                offset: [0.0; 2],
                origin,
            }
        };
        // One tile over is 2.5 repeats, so the pattern starts half a repeat in.
        let at = placed([1.0, 0.0]).laid().unwrap();
        assert!((at.offset[0] + 2.5).abs() < 1e-5 && at.offset[1].abs() < 1e-5, "{:?}", at.offset);
        let up = placed([0.0, -1.0]).laid().unwrap();
        assert!((up.offset[1] - 2.5).abs() < 1e-5);
    }
}

#[cfg(test)]
mod exchange_tests {
    use super::*;
    use crate::mesh::{split_udim_tiles, Mesh, Vertex};

    /// A strip of quads whose UVs run 0 to 2, so it is UDIM tiles 1001 and 1002 meeting on a line of
    /// vertices that both use.
    fn two_tile_strip() -> Mesh {
        let (cols, rows) = (8usize, 2usize);
        let mut vertices = Vec::new();
        for j in 0..=rows {
            for i in 0..=cols {
                let u = 2.0 * i as f32 / cols as f32;
                vertices.push(Vertex { pos: [i as f32, j as f32, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, j as f32 / rows as f32], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut indices = Vec::new();
        for j in 0..rows {
            for i in 0..cols {
                let a = (j * (cols + 1) + i) as u32;
                let b = a + cols as u32 + 1;
                indices.extend([a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        Mesh::test_mesh(vertices, indices)
    }

    /// Opened as tiles and exported as UDIMs, a model's UVs and triangles are what the file had,
    /// with the tiles one material.
    #[test]
    fn exported_udims_have_the_uvs_the_file_had() {
        let original = two_tile_strip();
        let mut mesh = original.clone();
        assert_eq!(split_udim_tiles(&mut mesh), 2);
        assert_eq!(mesh.materials.len(), 2);
        assert!(mesh.vertices.iter().all(|v| (0.0..=1.0).contains(&v.uv[0])), "in the tiles each is painted in, the UVs are 0 to 1");
        let (out, stand_for) = true_udims(&mesh, &[true, true]);
        assert_eq!(out.materials.len(), 1);
        assert_eq!(out.materials[0].name, "Default");
        assert_eq!(stand_for, vec![0], "the first tile's maps stand for the material");
        assert_eq!(out.indices.len(), original.indices.len());
        assert_eq!(out.submeshes.iter().map(|s| s.index_count).sum::<u32>(), original.indices.len() as u32);
        assert!(out.submeshes.iter().all(|s| s.material == 0));
        for (k, &i) in out.indices.iter().enumerate() {
            let (v, was) = (out.vertices[i as usize], original.vertices[original.indices[k] as usize]);
            assert_eq!(v.pos, was.pos, "the same triangle corner {k}");
            assert!((v.uv[0] - was.uv[0]).abs() < 1e-6 && (v.uv[1] - was.uv[1]).abs() < 1e-6, "corner {k}: {:?} against {:?}", v.uv, was.uv);
        }
        assert!(out.vertices.iter().any(|v| v.uv[0] > 1.5), "1002 is 1 to 2");
        // Tiles that aren't joined stay as they are: two materials, each in its own square.
        let (split, stand_for) = true_udims(&mesh, &[false, false]);
        assert_eq!(split.materials.len(), 2);
        assert_eq!(stand_for, vec![0, 1]);
        assert!(split.vertices.iter().all(|v| v.uv[0] <= 1.0));
    }
}
