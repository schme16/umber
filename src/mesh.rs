//! Mesh data and importers. Everything is flattened into one triangle list in world
//! space; submeshes remember which source material each index range came from.

use std::path::Path;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use glam::{Mat3, Mat4, Vec2, Vec3};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// xyz along +u; w is the sign that turns cross(normal, tangent) into +v (down the image).
    pub tangent: [f32; 4],
}

/// One index range drawn with one material (and so one texture set).
#[derive(Clone, Debug)]
pub struct Submesh {
    pub material: usize,
    pub index_start: u32,
    pub index_count: u32,
}

/// What the source file said about a material. It seeds the material's texture set.
#[derive(Clone)]
pub struct Material {
    pub name: String,
    /// Linear RGBA factor.
    pub base_color: [f32; 4],
    pub base_color_texture: Option<Arc<Image>>,
    pub roughness: f32,
    pub metallic: f32,
    /// Tangent space, +Y up (the OpenGL convention glTF and Godot read).
    pub normal_texture: Option<Arc<Image>>,
    /// Which channel of an image says how rough, how metal, how occluded, how high or how
    /// opaque: a packed ORM or metallic-roughness texture is one image read at several channels.
    pub roughness_texture: Option<ChannelMap>,
    pub metallic_texture: Option<ChannelMap>,
    pub occlusion_texture: Option<ChannelMap>,
    /// 0.5 is flat.
    pub height_texture: Option<ChannelMap>,
    pub opacity_texture: Option<ChannelMap>,
    /// A cut-out's threshold: opacity below it is see-through, at or above it solid.
    pub alpha_cutoff: Option<f32>,
    /// Where it glows, in sRGB.
    pub emissive_texture: Option<Arc<Image>>,
    /// Linear RGB, times its strength.
    pub emissive: [f32; 3],
    /// The file gave a glow colour with no map: the whole surface gives off `emissive`.
    pub emissive_flat: bool,
}

impl Material {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            base_color: [1.0; 4],
            base_color_texture: None,
            roughness: 0.55,
            metallic: 0.0,
            normal_texture: None,
            roughness_texture: None,
            metallic_texture: None,
            occlusion_texture: None,
            height_texture: None,
            opacity_texture: None,
            alpha_cutoff: None,
            emissive_texture: None,
            emissive: [1.0; 3],
            emissive_flat: false,
        }
    }

    /// Whether the file brought any texture (or a glow colour), so its texture set gets a layer of them.
    pub fn has_textures(&self) -> bool {
        self.base_color_texture.is_some()
            || self.normal_texture.is_some()
            || self.emissive_texture.is_some()
            || self.emissive_flat
            || [&self.roughness_texture, &self.metallic_texture, &self.occlusion_texture, &self.height_texture, &self.opacity_texture]
                .into_iter()
                .any(Option::is_some)
    }
}

/// One channel (0 red to 3 alpha) of an image, read as a grey map.
#[derive(Clone)]
pub struct ChannelMap {
    pub image: Arc<Image>,
    pub channel: usize,
}

/// Straight RGBA8 pixels in sRGB.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone)]
pub struct Mesh {
    pub name: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub submeshes: Vec<Submesh>,
    /// False when the source had no texture coordinates; the UV workspace offers to unwrap.
    pub has_uvs: bool,
    pub materials: Vec<Material>,
    /// The nodes (or objects) the model was made of, in the order of its triangles as opened:
    /// what a part is called, and which triangles are its. Only as good as the triangle order
    /// is still the one the file had.
    pub parts: Vec<Part>,
    /// A glTF's own file, kept so an export can write its rig, animations and node tree back.
    pub source: Option<Arc<crate::gltf_keep::ModelSource>>,
}

/// One node's mesh in the model as opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The node's name, or its mesh's when it has none.
    pub name: String,
    /// The names of the nodes it hangs under, outermost first: a lid under a chest.
    pub parents: Vec<String>,
    /// Its triangles' indices in `Mesh::indices`, as opened.
    pub index_start: u32,
    pub index_count: u32,
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for v in &self.vertices {
            let p = Vec3::from(v.pos);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        if self.vertices.is_empty() {
            (Vec3::ZERO, Vec3::ZERO)
        } else {
            (lo, hi)
        }
    }

    /// Centre and radius of the bounding sphere around the box.
    pub fn bounding_sphere(&self) -> (Vec3, f32) {
        let (lo, hi) = self.bounds();
        ((lo + hi) * 0.5, ((hi - lo).length() * 0.5).max(1e-4))
    }

    /// The nearest triangle the ray hits, both sides counted, through the triangles `shown`
    /// says are showing (hidden ones aren't there to hit); `None` is all of them.
    pub fn raycast_shown(&self, origin: Vec3, dir: Vec3, shown: Option<&[bool]>) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for (tri, idx) in self.indices.chunks_exact(3).enumerate() {
            if shown.is_some_and(|s| !s.get(tri).copied().unwrap_or(true)) {
                continue;
            }
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(self.vertices[idx[k] as usize].pos));
            // Moller-Trumbore.
            let (e1, e2) = (b - a, c - a);
            let p = dir.cross(e2);
            let det = e1.dot(p);
            if det.abs() < 1e-12 {
                continue;
            }
            let inv = 1.0 / det;
            let s = origin - a;
            let u = s.dot(p) * inv;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = s.cross(e1);
            let v = dir.dot(q) * inv;
            if v < 0.0 || u + v > 1.0 {
                continue;
            }
            let t = e2.dot(q) * inv;
            if t > 0.0 && best.as_ref().is_none_or(|h| t < h.t) {
                best = Some(Hit { triangle: tri, t, bary: [1.0 - u - v, u, v] });
            }
        }
        best
    }

    /// Texture coordinates at a hit.
    /// The surface's smoothed normal at a hit, or the triangle's own where the vertices have none.
    pub fn normal_at(&self, hit: &Hit) -> Vec3 {
        let idx = &self.indices[hit.triangle * 3..hit.triangle * 3 + 3];
        let n: Vec3 = (0..3).map(|k| Vec3::from(self.vertices[idx[k] as usize].normal) * hit.bary[k]).sum();
        if n.length_squared() > 1e-8 {
            return n.normalize();
        }
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(self.vertices[idx[k] as usize].pos));
        (b - a).cross(c - a).normalize_or(Vec3::Z)
    }

    pub fn uv_at(&self, hit: &Hit) -> Vec2 {
        let idx = &self.indices[hit.triangle * 3..hit.triangle * 3 + 3];
        (0..3).map(|k| Vec2::from(self.vertices[idx[k] as usize].uv) * hit.bary[k]).sum()
    }

    /// Which material (texture set) draws a triangle.
    pub fn material_of(&self, triangle: usize) -> usize {
        let index = triangle as u32 * 3;
        self.submeshes
            .iter()
            .find(|s| (s.index_start..s.index_start + s.index_count).contains(&index))
            .map(|s| s.material)
            .unwrap_or(0)
    }

    /// Whether `other` is the same model with only its UVs (or shading) changed: the same
    /// triangles over the same positions, so whatever was worked out from the shape still holds.
    pub fn same_shape(&self, other: &Mesh) -> bool {
        self.indices == other.indices
            && self.vertices.len() == other.vertices.len()
            && self.vertices.iter().zip(&other.vertices).all(|(a, b)| a.pos == b.pos)
    }

    /// Whether the vertices both have are numbered the same way (one may have more on the end),
    /// so anything kept by vertex number still means the same corner.
    pub fn keeps_vertices(&self, other: &Mesh) -> bool {
        self.vertices.iter().zip(&other.vertices).all(|(a, b)| a.pos == b.pos)
    }

    /// An island number for every triangle: triangles joined by corners with the same position
    /// and UV belong to one UV island.
    pub fn uv_islands(&self) -> Vec<u32> {
        self.uv_islands_apart(&[])
    }

    /// [`Self::uv_islands`] for a layout whose UDIM tiles lie side by side: `tiles` gives where each
    /// vertex's tile starts (empty for none), and corners in different tiles are never one corner,
    /// however alike (the pole of a sphere has the same place and UV in two tiles' squares).
    pub fn uv_islands_apart(&self, tiles: &[glam::Vec2]) -> Vec<u32> {
        use std::collections::HashMap;
        let mut welded: HashMap<[u32; 7], u32> = HashMap::new();
        let corner: Vec<u32> = self
            .vertices
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let o = tiles.get(i).copied().unwrap_or(glam::Vec2::ZERO);
                let key = [v.pos[0].to_bits(), v.pos[1].to_bits(), v.pos[2].to_bits(), v.uv[0].to_bits(), v.uv[1].to_bits(), o.x.to_bits(), o.y.to_bits()];
                let next = welded.len() as u32;
                *welded.entry(key).or_insert(next)
            })
            .collect();
        let mut parent: Vec<u32> = (0..welded.len() as u32).collect();
        fn find(parent: &mut [u32], mut x: u32) -> u32 {
            while parent[x as usize] != x {
                parent[x as usize] = parent[parent[x as usize] as usize];
                x = parent[x as usize];
            }
            x
        }
        for idx in self.indices.chunks_exact(3) {
            let a = find(&mut parent, corner[idx[0] as usize]);
            for &k in &idx[1..] {
                let b = find(&mut parent, corner[k as usize]);
                let a = find(&mut parent, a);
                if a != b {
                    parent[b as usize] = a;
                }
            }
        }
        self.indices.chunks_exact(3).map(|idx| find(&mut parent, corner[idx[0] as usize])).collect()
    }

    /// An island number for every vertex, counted from 1 (corners with the same position and
    /// UV are one island however they're split). The numbers wrap past 65535, as the 16-bit
    /// island map that filters read keeps them.
    pub fn uv_island_of_vertices(&self) -> Vec<u32> {
        let tri = self.uv_islands();
        let mut number = std::collections::HashMap::new();
        let mut of = vec![0u32; self.vertices.len()];
        for (t, idx) in self.indices.chunks_exact(3).enumerate() {
            let next = number.len() as u32;
            let n = *number.entry(tri[t]).or_insert(next);
            for &k in idx {
                of[k as usize] = n % 65535 + 1;
            }
        }
        of
    }

    /// A face number for every triangle, the way a person would see faces: neighbouring
    /// triangles (sharing an edge in space, whatever their UVs) are one face when they bend
    /// less than `edge_degrees` from each other. A shallow curve stays one face; a box corner
    /// starts another.
    pub fn faces(&self, edge_degrees: f32) -> Vec<u32> {
        use std::collections::HashMap;
        let mut welded: HashMap<[u32; 3], u32> = HashMap::new();
        let corner: Vec<u32> = self
            .vertices
            .iter()
            .map(|v| {
                let next = welded.len() as u32;
                *welded.entry(v.pos.map(f32::to_bits)).or_insert(next)
            })
            .collect();
        let tris = self.triangle_count();
        let normals: Vec<Vec3> = self
            .indices
            .chunks_exact(3)
            .map(|t| {
                let p = |i: u32| Vec3::from(self.vertices[i as usize].pos);
                (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).normalize_or_zero()
            })
            .collect();
        let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for (t, idx) in self.indices.chunks_exact(3).enumerate() {
            for k in 0..3 {
                let (a, b) = (corner[idx[k] as usize], corner[idx[(k + 1) % 3] as usize]);
                if a != b {
                    by_edge.entry((a.min(b), a.max(b))).or_default().push(t as u32);
                }
            }
        }
        let mut parent: Vec<u32> = (0..tris as u32).collect();
        fn find(parent: &mut [u32], mut x: u32) -> u32 {
            while parent[x as usize] != x {
                parent[x as usize] = parent[parent[x as usize] as usize];
                x = parent[x as usize];
            }
            x
        }
        let min_dot = if edge_degrees >= 180.0 { -2.0 } else { edge_degrees.to_radians().cos() };
        for list in by_edge.values() {
            for (i, &a) in list.iter().enumerate() {
                for &b in &list[i + 1..] {
                    let (na, nb) = (normals[a as usize], normals[b as usize]);
                    // A sliver with no direction joins whatever it touches.
                    let joined = na == Vec3::ZERO || nb == Vec3::ZERO || na.dot(nb) >= min_dot;
                    if joined {
                        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                        if ra != rb {
                            parent[rb as usize] = ra;
                        }
                    }
                }
            }
        }
        (0..tris as u32).map(|t| find(&mut parent, t)).collect()
    }

    /// A number for every triangle saying which separate piece of the mesh it is in: triangles
    /// sharing an edge in space are one piece, however they bend or are unwrapped.
    pub fn parts(&self) -> Vec<u32> {
        self.faces(180.0)
    }

    /// The other triangle of the quad `triangle` was cut from: the flat neighbour across its
    /// longest edge (a quad cut in two shares its diagonal, the longest edge of both halves).
    /// `None` where it has no such partner, as for a triangle that was always a triangle.
    pub fn quad_partner(&self, triangle: usize) -> Option<usize> {
        use std::collections::HashMap;
        let mut welded: HashMap<[u32; 3], u32> = HashMap::new();
        let corner: Vec<u32> = self
            .vertices
            .iter()
            .map(|v| {
                let next = welded.len() as u32;
                *welded.entry(v.pos.map(f32::to_bits)).or_insert(next)
            })
            .collect();
        let pos = |i: u32| Vec3::from(self.vertices[i as usize].pos);
        let corners = |t: usize| [self.indices[t * 3], self.indices[t * 3 + 1], self.indices[t * 3 + 2]];
        // The longest edge of a triangle, as the welded numbers of its ends.
        let longest = |t: usize| {
            let c = corners(t);
            let (k, _) = (0..3).map(|k| (k, (pos(c[(k + 1) % 3]) - pos(c[k])).length_squared())).max_by(|a, b| a.1.total_cmp(&b.1))?;
            let (a, b) = (corner[c[k] as usize], corner[c[(k + 1) % 3] as usize]);
            Some((a.min(b), a.max(b)))
        };
        let normal = |t: usize| {
            let c = corners(t);
            (pos(c[1]) - pos(c[0])).cross(pos(c[2]) - pos(c[0])).normalize_or_zero()
        };
        let edge = longest(triangle)?;
        let n = normal(triangle);
        (0..self.triangle_count()).filter(|&t| t != triangle).find(|&t| longest(t) == Some(edge) && n != Vec3::ZERO && normal(t).dot(n) > 0.999)
    }
}

/// Where a ray met the mesh.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub triangle: usize,
    pub t: f32,
    /// Weights of the triangle's three corners.
    pub bary: [f32; 3],
}

pub const SUPPORTED_EXTENSIONS: &[&str] = &["glb", "gltf", "obj", "fbx", "stl", "ply"];

pub fn load(path: &Path) -> Result<Mesh> {
    load_with(path, true)
}

/// `load`, optionally without tangents: a model that is only ever traced against (a high-poly
/// to bake from) needs none, and MikkTSpace takes about 1.3 s for every million triangles.
pub fn load_with(path: &Path, tangents: bool) -> Result<Mesh> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let mut mesh = match ext.as_str() {
        "glb" | "gltf" => load_gltf(path),
        "obj" => load_obj(path),
        "fbx" => load_fbx(path),
        "stl" => crate::formats::load_stl(path),
        "ply" => crate::formats::load_ply(path),
        other => bail!("Umber can't open .{other} files yet. Supported: {}", SUPPORTED_EXTENSIONS.join(", ")),
    }
    .with_context(|| format!("Couldn't open {}", path.display()))?;
    if mesh.indices.is_empty() {
        bail!("{} contains no triangles", path.display());
    }
    mesh.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if mesh.materials.is_empty() {
        mesh.materials.push(Material::named("Material"));
    }
    split_udim_tiles(&mut mesh);
    if tangents {
        compute_tangents_split(&mut mesh.vertices, &mut mesh.indices);
    }
    Ok(mesh)
}

/// The UDIM tile number a material was split off for ("Body 1002" is tile 1002).
pub fn udim_of(name: &str) -> Option<u32> {
    let n: u32 = name.rsplit(' ').next()?.parse().ok()?;
    (1001..=1100).contains(&n).then_some(n)
}

/// Most draws a UDIM model's triangles, left in their order, may be split into.
const MAX_TILE_RUNS: usize = 4096;

/// [`split_udim_tiles`] without moving a triangle: each tile of each material (`groups`, with the
/// triangles in each) is a material, the triangles' runs of one of them its submeshes, and a
/// vertex used in two tiles is made again for the second, with the tile's UVs. Its first use keeps
/// its place, so vertices and triangles are as the file had them but for the UVs.
fn split_in_order(mesh: &mut Mesh, groups: &[((usize, (i32, i32)), Vec<usize>)], tiles: &[(i32, i32)], found: usize) -> usize {
    let mut materials = Vec::new();
    let mut index_of: std::collections::HashMap<(usize, (i32, i32)), usize> = std::collections::HashMap::new();
    for ((m, (c, r)), _) in groups {
        let udim = 1001 + *c as u32 + 10 * *r as u32;
        let mut material = mesh.materials.get(*m).cloned().unwrap_or_else(|| Material::named("Material"));
        material.name = format!("{} {udim}", material.name);
        index_of.insert((*m, (*c, *r)), materials.len());
        materials.push(material);
    }
    let tris = mesh.indices.len() / 3;
    let mut owner = vec![0usize; tris];
    for ((m, tile), list) in groups {
        for &t in list {
            owner[t] = index_of[&(*m, *tile)];
        }
    }
    let shift = |uv: [f32; 2], (c, r): (i32, i32)| [uv[0] - c as f32, uv[1] + r as f32];
    let mut vertices = mesh.vertices.clone();
    let mut first: Vec<Option<(i32, i32)>> = vec![None; vertices.len()];
    let mut extra: std::collections::HashMap<(u32, (i32, i32)), u32> = std::collections::HashMap::new();
    let mut indices = mesh.indices.clone();
    for t in 0..tris {
        for k in 0..3 {
            let old = mesh.indices[t * 3 + k];
            match first[old as usize] {
                None => {
                    first[old as usize] = Some(tiles[t]);
                    vertices[old as usize].uv = shift(mesh.vertices[old as usize].uv, tiles[t]);
                }
                Some(tile) if tile == tiles[t] => {}
                Some(_) => {
                    let new = *extra.entry((old, tiles[t])).or_insert_with(|| {
                        let mut v = mesh.vertices[old as usize];
                        v.uv = shift(v.uv, tiles[t]);
                        vertices.push(v);
                        vertices.len() as u32 - 1
                    });
                    indices[t * 3 + k] = new;
                }
            }
        }
    }
    let mut submeshes: Vec<Submesh> = Vec::new();
    for t in 0..tris {
        match submeshes.last_mut() {
            Some(last) if last.material == owner[t] => last.index_count += 3,
            _ => submeshes.push(Submesh { material: owner[t], index_start: t as u32 * 3, index_count: 3 }),
        }
    }
    mesh.vertices = vertices;
    mesh.indices = indices;
    mesh.submeshes = submeshes;
    mesh.materials = materials;
    found
}

/// A model whose UVs spread over several UDIM tiles (u past 1, or v past the top) gets each
/// tile of each material as a material of its own ("Body 1001", "Body 1002"), its UVs brought
/// back into the square, so every tile is painted and exported as its own texture set, which
/// is what game engines want. Returns how many tiles it found (1 when there was nothing to do).
pub fn split_udim_tiles(mesh: &mut Mesh) -> usize {
    if !mesh.has_uvs {
        return 1;
    }
    // Each triangle's tile, from the middle of its UVs. Umber's v runs down; UDIM rows run up.
    let tile_of = |t: usize| -> (i32, i32) {
        let c = (0..3).fold([0.0f32; 2], |a, k| {
            let uv = mesh.vertices[mesh.indices[t * 3 + k] as usize].uv;
            [a[0] + uv[0] / 3.0, a[1] + uv[1] / 3.0]
        });
        (c[0].floor() as i32, (1.0 - c[1]).floor() as i32)
    };
    let tris = mesh.indices.len() / 3;
    let tiles: Vec<(i32, i32)> = (0..tris).map(tile_of).collect();
    let mut distinct: Vec<(i32, i32)> = tiles.clone();
    distinct.sort();
    distinct.dedup();
    let in_range = distinct.iter().all(|&(c, r)| (0..10).contains(&c) && (0..10).contains(&r));
    if distinct.len() < 2 || !in_range {
        return 1;
    }
    // Every (material, tile) in the order they come, each a material of its own.
    let material_of = |t: usize| -> usize {
        mesh.submeshes.iter().find(|s| (s.index_start as usize / 3..(s.index_start + s.index_count) as usize / 3).contains(&t)).map_or(0, |s| s.material)
    };
    let mut groups: Vec<((usize, (i32, i32)), Vec<usize>)> = Vec::new();
    for t in 0..tris {
        let key = (material_of(t), tiles[t]);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, list)) => list.push(t),
            None => groups.push((key, vec![t])),
        }
    }
    groups.sort_by_key(|((m, (c, r)), _)| (*m, *r, *c));
    // Triangles stay in the order the file had them, each run of one material and tile a
    // submesh, unless the tiles are mixed up so much that that is a draw for nearly every
    // triangle. Then they are grouped, as a glTF's rig can't follow (see `gltf_keep`).
    let mut runs = 0;
    for t in 0..tris {
        if t == 0 || (material_of(t), tiles[t]) != (material_of(t - 1), tiles[t - 1]) {
            runs += 1;
        }
    }
    if runs <= MAX_TILE_RUNS {
        return split_in_order(mesh, &groups, &tiles, distinct.len());
    }
    let mut vertices = Vec::new();
    let mut indices = Vec::with_capacity(mesh.indices.len());
    let mut submeshes = Vec::new();
    let mut materials = Vec::new();
    for ((m, (c, r)), list) in &groups {
        let udim = 1001 + *c as u32 + 10 * *r as u32;
        let mut material = mesh.materials.get(*m).cloned().unwrap_or_else(|| Material::named("Material"));
        material.name = format!("{} {udim}", material.name);
        let start = indices.len() as u32;
        let mut remap: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        for &t in list {
            for k in 0..3 {
                let old = mesh.indices[t * 3 + k];
                let new = *remap.entry(old).or_insert_with(|| {
                    let mut v = mesh.vertices[old as usize];
                    v.uv = [v.uv[0] - *c as f32, v.uv[1] + *r as f32];
                    vertices.push(v);
                    vertices.len() as u32 - 1
                });
                indices.push(new);
            }
        }
        submeshes.push(Submesh { material: materials.len(), index_start: start, index_count: indices.len() as u32 - start });
        materials.push(material);
    }
    mesh.vertices = vertices;
    mesh.indices = indices;
    mesh.submeshes = submeshes;
    mesh.materials = materials;
    // The triangles are in another order now, so the parts' ranges no longer mean anything.
    mesh.parts.clear();
    distinct.len()
}

fn load_gltf(path: &Path) -> Result<Mesh> {
    let (doc, buffers, images) = gltf::import(path)?;
    let (mut out, instances) = gltf_mesh(&doc, &buffers, &images, None);
    out.source = match gltf_source(path, &buffers, instances) {
        Ok(source) => Some(Arc::new(source)),
        Err(e) => {
            log::warn!("{} will export as one static mesh: {e:#}", path.display());
            // Said again when it's exported, if there's anything in the file that costs.
            let lost = std::fs::read(path).ok().and_then(|f| crate::gltf_keep::raw_json(&f).ok()).and_then(|j| crate::gltf_keep::loss_of(&j));
            lost.map(|lost| Arc::new(crate::gltf_keep::ModelSource::unusable(format!("{e:#}"), Some(lost))))
        }
    };
    Ok(out)
}

/// The glTF's default scene as one flat triangle list, with the uses of each mesh it was made
/// from. `fixed` has the materials ready made (an FBX's, whose own readers know them better) in
/// the order of the document's.
fn gltf_mesh(doc: &gltf::Document, buffers: &[gltf::buffer::Data], images: &[gltf::image::Data], fixed: Option<&[Material]>) -> (Mesh, Vec<crate::gltf_keep::Instance>) {
    let mut out = Mesh {
        name: String::new(),
        vertices: Vec::new(),
        indices: Vec::new(),
        submeshes: Vec::new(),
        has_uvs: true,
        materials: Vec::new(),
        parts: Vec::new(),
        source: None,
    };
    let mut any_missing_uvs = false;
    // glTF material index (None = the default material) -> index into out.materials.
    let mut material_slots: std::collections::HashMap<Option<usize>, usize> = Default::default();

    // Each image once, however many maps of however many materials read it.
    let mut pictures: std::collections::HashMap<usize, Option<Arc<Image>>> = Default::default();
    let mut picture = |i: usize| pictures.entry(i).or_insert_with(|| gltf_image_to_rgba(&images[i]).map(Arc::new)).clone();

    // Each node's mesh, primitive by primitive, in the order the export will look for them.
    let instances = crate::gltf_keep::instances_of(doc);
    let mut parent_of: std::collections::HashMap<usize, usize> = Default::default();
    for n in doc.nodes() {
        for c in n.children() {
            parent_of.insert(c.index(), n.index());
        }
    }
    let node_name = |i: usize| doc.nodes().nth(i).and_then(|n| n.name().map(str::to_owned)).unwrap_or_else(|| format!("Node {i}"));
    for gmesh in doc.meshes() {
        if gmesh.primitives().any(|p| p.mode() != gltf::mesh::Mode::Triangles) {
            log::warn!("Skipping non-triangle primitives in {}", gmesh.name().unwrap_or("mesh"));
        }
    }
    for inst in &instances {
        let node = doc.nodes().nth(inst.node).expect("an instance's node");
        let gmesh = node.mesh().expect("an instance's mesh");
        let world = inst.world;
        let normal_mat = Mat3::from_mat4(world).inverse().transpose();
        let flips_winding = inst.flips;

        for prim in gmesh.primitives().skip(inst.primitive).take(1) {
            let reader = prim.reader(|b| Some(&buffers[b.index()]));
            let Some(positions) = reader.read_positions() else { continue };
            let positions: Vec<Vec3> = positions.map(|p| world.transform_point3(Vec3::from(p))).collect();
            let normals: Option<Vec<Vec3>> =
                reader.read_normals().map(|n| n.map(|n| (normal_mat * Vec3::from(n)).normalize_or_zero()).collect());
            let uvs: Option<Vec<[f32; 2]>> = reader.read_tex_coords(0).map(|t| t.into_f32().collect());
            any_missing_uvs |= uvs.is_none();
            let mut idx: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            if flips_winding {
                for tri in idx.chunks_exact_mut(3) {
                    tri.swap(1, 2);
                }
            }

            let base = out.vertices.len() as u32;
            for (i, p) in positions.iter().enumerate() {
                out.vertices.push(Vertex {
                    pos: p.to_array(),
                    normal: normals.as_ref().map(|n| n[i].to_array()).unwrap_or_default(),
                    uv: uvs.as_ref().map(|u| u[i]).unwrap_or_default(),
                    tangent: [0.0; 4],
                });
            }
            if normals.is_none() {
                compute_normals(&mut out.vertices[base as usize..], &idx);
            }
            let material = prim.material();
            let slot = *material_slots.entry(material.index()).or_insert_with(|| {
                let n = out.materials.len();
                out.materials.push(match (fixed, material.index()) {
                    (Some(fixed), Some(i)) if i < fixed.len() => fixed[i].clone(),
                    _ => gltf_material(&material, n, &mut picture),
                });
                n
            });
            let mut parents = Vec::new();
            let mut at = node.index();
            while let Some(&p) = parent_of.get(&at) {
                parents.push(node_name(p));
                at = p;
            }
            parents.reverse();
            out.parts.push(Part {
                name: node.name().or(gmesh.name()).map(str::to_owned).unwrap_or_else(|| format!("Node {}", node.index())),
                parents,
                index_start: out.indices.len() as u32,
                index_count: idx.len() as u32,
            });
            out.submeshes.push(Submesh {
                material: slot,
                index_start: out.indices.len() as u32,
                index_count: idx.len() as u32,
            });
            out.indices.extend(idx.into_iter().map(|i| i + base));
        }
    }
    out.has_uvs = !any_missing_uvs && !out.vertices.is_empty();
    (out, instances)
}

/// The glTF's own structure and data, kept for the export (see [`crate::gltf_keep`]).
fn gltf_source(path: &Path, buffers: &[gltf::buffer::Data], instances: Vec<crate::gltf_keep::Instance>) -> Result<crate::gltf_keep::ModelSource> {
    let json = crate::gltf_keep::raw_json(&std::fs::read(path)?)?;
    let buffers: Vec<&[u8]> = buffers.iter().map(|b| &b[..]).collect();
    crate::gltf_keep::ModelSource::from_import(json, &buffers, instances)
}

/// A material as the glTF said it: factors, and every texture it names (its packed
/// metallic-roughness image read as two maps, its occlusion image as a third).
fn gltf_material(material: &gltf::Material, n: usize, picture: &mut dyn FnMut(usize) -> Option<Arc<Image>>) -> Material {
    use gltf::material::AlphaMode;
    let pbr = material.pbr_metallic_roughness();
    let mut out = Material::named(material.name().map(str::to_owned).unwrap_or_else(|| format!("Material {}", n + 1)));
    out.base_color = pbr.base_color_factor();
    out.base_color_texture = pbr.base_color_texture().and_then(|info| picture(info.texture().source().index()));
    out.roughness = pbr.roughness_factor();
    out.metallic = pbr.metallic_factor();
    if let Some(info) = pbr.metallic_roughness_texture() {
        if let Some(image) = picture(info.texture().source().index()) {
            // Green is roughness and blue is metalness, whatever else shares the image.
            out.roughness_texture = Some(ChannelMap { image: image.clone(), channel: 1 });
            out.metallic_texture = Some(ChannelMap { image, channel: 2 });
        }
    }
    if let Some(info) = material.occlusion_texture() {
        out.occlusion_texture = picture(info.texture().source().index()).map(|image| ChannelMap { image, channel: 0 });
    }
    if let Some(info) = material.normal_texture() {
        out.normal_texture = picture(info.texture().source().index());
    }
    let strength = material.emissive_strength().unwrap_or(1.0);
    let factor = material.emissive_factor();
    if factor.iter().any(|&f| f > 0.0) {
        out.emissive = factor.map(|f| f * strength);
        if let Some(info) = material.emissive_texture() {
            out.emissive_texture = picture(info.texture().source().index());
        }
        // A glow colour with no picture lights the whole surface.
        out.emissive_flat = out.emissive_texture.is_none();
    }
    // Only a material that says it blends or cuts out reads its colour's alpha as opacity.
    if material.alpha_mode() != AlphaMode::Opaque {
        if let Some(image) = &out.base_color_texture {
            out.opacity_texture = Some(ChannelMap { image: image.clone(), channel: 3 });
        }
        if material.alpha_mode() == AlphaMode::Mask {
            out.alpha_cutoff = Some(material.alpha_cutoff().unwrap_or(0.5));
        }
    }
    out
}

fn gltf_image_to_rgba(data: &gltf::image::Data) -> Option<Image> {
    use gltf::image::Format;
    let px = &data.pixels;
    // 16-bit images keep their high byte.
    let high = |bytes: &[u8]| -> Vec<u8> { bytes.chunks_exact(2).map(|c| c[1]).collect() };
    let rgba: Vec<u8> = match data.format {
        Format::R8G8B8A8 => px.clone(),
        Format::R8G8B8 => px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        Format::R8G8 => px.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        Format::R8 => px.iter().flat_map(|&c| [c, c, c, 255]).collect(),
        Format::R16G16B16A16 => high(px).chunks_exact(4).flat_map(|c| [c[0], c[1], c[2], c[3]]).collect(),
        Format::R16G16B16 => high(px).chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        Format::R16G16 => high(px).chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        Format::R16 => high(px).iter().flat_map(|&c| [c, c, c, 255]).collect(),
        other => {
            log::warn!("Texture format {other:?} not supported yet; ignoring it");
            return None;
        }
    };
    Some(Image { width: data.width, height: data.height, rgba })
}

fn load_obj(path: &Path) -> Result<Mesh> {
    let opts = tobj::LoadOptions { triangulate: true, single_index: true, ..Default::default() };
    let (models, materials) = tobj::load_obj(path, &opts)?;
    let materials = materials.unwrap_or_default();
    let mut pictures = Pictures::new(path.parent().unwrap_or(Path::new(".")));
    let mut out = Mesh {
        name: String::new(),
        vertices: Vec::new(),
        indices: Vec::new(),
        submeshes: Vec::new(),
        has_uvs: true,
        materials: Vec::new(),
        parts: Vec::new(),
        source: None,
    };
    // OBJ material id (None = no material) -> index into out.materials.
    let mut material_slots: std::collections::HashMap<Option<usize>, usize> = Default::default();
    for model in &models {
        let m = &model.mesh;
        let n = m.positions.len() / 3;
        let has_normals = m.normals.len() == n * 3;
        let has_uvs = m.texcoords.len() == n * 2;
        out.has_uvs &= has_uvs;
        let base = out.vertices.len() as u32;
        for i in 0..n {
            out.vertices.push(Vertex {
                pos: [m.positions[i * 3], m.positions[i * 3 + 1], m.positions[i * 3 + 2]],
                normal: if has_normals { [m.normals[i * 3], m.normals[i * 3 + 1], m.normals[i * 3 + 2]] } else { [0.0; 3] },
                // OBJ puts v = 0 at the bottom; everything else in Umber uses top-left.
                uv: if has_uvs { [m.texcoords[i * 2], 1.0 - m.texcoords[i * 2 + 1]] } else { [0.0; 2] },
                tangent: [0.0; 4],
            });
        }
        if !has_normals {
            compute_normals(&mut out.vertices[base as usize..], &m.indices);
        }
        let slot = *material_slots.entry(m.material_id).or_insert_with(|| {
            let mat = m.material_id.and_then(|id| materials.get(id));
            let mut out_mat = Material::named(mat.map(|m| m.name.clone()).unwrap_or_else(|| model.name.clone()));
            if let Some(mat) = mat {
                obj_material(&mut out_mat, mat, &mut pictures);
            }
            out.materials.push(out_mat);
            out.materials.len() - 1
        });
        out.parts.push(Part { name: model.name.clone(), parents: Vec::new(), index_start: out.indices.len() as u32, index_count: m.indices.len() as u32 });
        out.submeshes.push(Submesh {
            material: slot,
            index_start: out.indices.len() as u32,
            index_count: m.indices.len() as u32,
        });
        out.indices.extend(m.indices.iter().map(|i| i + base));
    }
    Ok(out)
}

/// Texture files read once each, however many materials name them.
struct Pictures<'a> {
    dir: &'a Path,
    read: std::collections::HashMap<std::path::PathBuf, Option<Arc<Image>>>,
}

impl<'a> Pictures<'a> {
    fn new(dir: &'a Path) -> Self {
        Self { dir, read: Default::default() }
    }

    /// The image a material file's texture line names, which may start with options ("-bm 1
    /// file.png") and use either kind of slash.
    fn get(&mut self, line: &str) -> Option<Arc<Image>> {
        let mut words = line.split_whitespace().peekable();
        let mut name: Vec<&str> = Vec::new();
        while let Some(w) = words.next() {
            if name.is_empty() && w.starts_with('-') {
                // Every option takes numbers; skip them.
                while words.peek().is_some_and(|n| n.parse::<f32>().is_ok()) {
                    words.next();
                }
                continue;
            }
            name.push(w);
        }
        let name = name.join(" ").replace('\\', "/");
        if name.is_empty() {
            return None;
        }
        let tex_path = self.dir.join(&name);
        let dir = self.dir;
        self.read
            .entry(tex_path.clone())
            .or_insert_with(|| {
                let file = name.rsplit('/').next().unwrap_or(&name);
                let candidates = [tex_path.clone(), dir.join(file), dir.join("textures").join(file)];
                match candidates.iter().find_map(|p| image::open(p).ok()) {
                    Some(img) => {
                        let img = img.to_rgba8();
                        Some(Arc::new(Image { width: img.width(), height: img.height(), rgba: img.into_raw() }))
                    }
                    None => {
                        log::warn!("Couldn't load texture {}", tex_path.display());
                        None
                    }
                }
            })
            .clone()
    }
}

/// Whether an image reads as a tangent-space normal map (bluish, red and green around the
/// middle) rather than a bump map's grey.
pub(crate) fn looks_like_normal_map(image: &Image) -> bool {
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for px in image.rgba.chunks_exact(4).step_by(37) {
        for c in 0..3 {
            sum[c] += px[c] as u64;
        }
        n += 1;
    }
    let n = n.max(1);
    let [r, g, b] = sum.map(|s| (s / n) as u8);
    b >= 170 && (90..=165).contains(&r) && (90..=165).contains(&g)
}

/// What an .mtl said: its colour, and each map it names, with PBR extensions (Pr, Pm, Ke) as
/// Blender and others write them. A bump line that holds a normal map is read as one.
fn obj_material(out: &mut Material, mat: &tobj::Material, pictures: &mut Pictures) {
    if let Some(d) = mat.diffuse {
        out.base_color = [d[0], d[1], d[2], 1.0];
    }
    if let Some(tex) = mat.diffuse_texture.as_deref().and_then(|t| pictures.get(t)) {
        out.base_color = [1.0; 4];
        out.base_color_texture = Some(tex);
    }
    let unknown = |keys: &[&str]| -> Option<&str> {
        mat.unknown_param.iter().find(|(k, _)| keys.iter().any(|w| k.eq_ignore_ascii_case(w))).map(|(_, v)| v.as_str())
    };
    let grey = |image: Arc<Image>| ChannelMap { image, channel: 0 };
    if let Some(img) = unknown(&["map_Pr"]).and_then(|t| pictures.get(t)) {
        out.roughness_texture = Some(grey(img));
        out.roughness = 1.0;
    }
    if let Some(img) = unknown(&["map_Pm"]).and_then(|t| pictures.get(t)) {
        out.metallic_texture = Some(grey(img));
        out.metallic = 1.0;
    }
    if let Some(img) = unknown(&["map_Ke"]).and_then(|t| pictures.get(t)) {
        out.emissive_texture = Some(img);
    }
    if let Some(img) = unknown(&["map_ao", "map_occlusion"]).and_then(|t| pictures.get(t)) {
        out.occlusion_texture = Some(grey(img));
    }
    if let Some(img) = unknown(&["disp", "map_disp", "displacement"]).and_then(|t| pictures.get(t)) {
        out.height_texture = Some(grey(img));
    }
    let bump = mat.normal_texture.as_deref().or_else(|| unknown(&["norm", "map_bump"])).and_then(|t| pictures.get(t));
    if let Some(img) = bump {
        if looks_like_normal_map(&img) {
            out.normal_texture = Some(img);
        } else if out.height_texture.is_none() {
            out.height_texture = Some(grey(img));
        }
    }
    if let Some(img) = mat.dissolve_texture.as_deref().and_then(|t| pictures.get(t)) {
        // The colour's own alpha when it's the same file, a grey map otherwise.
        let same = out.base_color_texture.as_ref().is_some_and(|c| Arc::ptr_eq(c, &img));
        out.opacity_texture = Some(ChannelMap { image: img, channel: if same { 3 } else { 0 } });
    }
}

/// How an FBX is read: Y up, metres, geometry baked into the target space (what glTF and Godot
/// use), and the things glTF has no word for (pivots, geometry transforms, scale-ignoring
/// parents) folded into plain transforms.
pub(crate) fn fbx_options(with_animation: bool) -> ufbx::LoadOpts<'static> {
    ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        space_conversion: ufbx::SpaceConversion::ModifyGeometry,
        geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        pivot_handling: ufbx::PivotHandling::AdjustToPivot,
        generate_missing_normals: true,
        // Blender writes its PBR materials as Phong in a fixed way; this reads them back as PBR.
        use_blender_pbr_material: true,
        ignore_animation: !with_animation,
        load_external_files: false,
        ..Default::default()
    }
}

/// An FBX with its rig: read as the glTF it describes (see [`crate::fbx_rig`]), so the node
/// tree, skin weights and animations are kept for the export the way a glTF's are. A file that
/// can't be described that way is opened as a static mesh.
fn load_fbx(path: &Path) -> Result<Mesh> {
    let scene = ufbx::load_file(&path.to_string_lossy(), fbx_options(true)).map_err(|e| anyhow::anyhow!("{}", e.description.as_ref() as &str))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let described = crate::fbx_rig::convert(&scene).and_then(|conv| {
        let mut pictures = Default::default();
        let materials: Vec<Material> = conv
            .materials
            .iter()
            .map(|slot| match slot.element_id.and_then(|id| scene.materials.iter().find(|m| m.element.element_id == id)) {
                Some(m) => fbx_material(m, dir, &mut pictures),
                None => Material::named(slot.name.clone()),
            })
            .collect();
        let glb = crate::gltf_keep::glb_bytes(&conv.json, &conv.bin);
        let (doc, buffers, images) = gltf::import_slice(&glb)?;
        let (mut out, instances) = gltf_mesh(&doc, &buffers, &images, Some(&materials));
        out.source = Some(Arc::new(crate::gltf_keep::ModelSource::from_import(conv.json, &[&conv.bin[..]], instances)?));
        Ok(out)
    });
    match described {
        Ok(out) if !out.indices.is_empty() => Ok(out),
        Ok(_) => load_fbx_flat(path),
        Err(e) => {
            log::warn!("{} opens as one static mesh: {e:#}", path.display());
            load_fbx_flat(path)
        }
    }
}

/// An FBX as one flat triangle list, with no rig.
fn load_fbx_flat(path: &Path) -> Result<Mesh> {
    let scene = ufbx::load_file(&path.to_string_lossy(), fbx_options(false)).map_err(|e| anyhow::anyhow!("{}", e.description.as_ref() as &str))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut out = Mesh {
        name: String::new(),
        vertices: Vec::new(),
        indices: Vec::new(),
        submeshes: Vec::new(),
        has_uvs: true,
        materials: Vec::new(),
        parts: Vec::new(),
        source: None,
    };
    // FBX material element id (None = no material) -> index into out.materials.
    let mut material_slots: std::collections::HashMap<Option<u32>, usize> = Default::default();
    let mut tri = Vec::new();
    let mut pictures = Default::default();

    for node in scene.nodes.iter() {
        let Some(fmesh) = &node.mesh else { continue };
        if !node.visible {
            continue;
        }
        let m = &node.geometry_to_world;
        let world = Mat4::from_cols_array(&[
            m.m00 as f32, m.m10 as f32, m.m20 as f32, 0.0,
            m.m01 as f32, m.m11 as f32, m.m21 as f32, 0.0,
            m.m02 as f32, m.m12 as f32, m.m22 as f32, 0.0,
            m.m03 as f32, m.m13 as f32, m.m23 as f32, 1.0,
        ]);
        let normal_mat = Mat3::from_mat4(world).inverse().transpose();
        let flips_winding = Mat3::from_mat4(world).determinant() < 0.0;
        let has_uvs = fmesh.vertex_uv.exists;
        out.has_uvs &= has_uvs;

        for part in fmesh.material_parts.iter() {
            if part.num_triangles == 0 {
                continue;
            }
            // Nodes can override the mesh's materials, as instances do.
            let material = node.materials.get(part.index as usize).or_else(|| fmesh.materials.get(part.index as usize));
            let slot = *material_slots.entry(material.map(|m| m.element.element_id)).or_insert_with(|| {
                out.materials.push(match material {
                    Some(m) => fbx_material(m, dir, &mut pictures),
                    None => Material::named(node.element.name.to_string()),
                });
                out.materials.len() - 1
            });

            // Corners welded by position, normal and UV, so the mesh shares vertices like any other.
            let mut welded: std::collections::HashMap<[u32; 8], u32> = Default::default();
            let base = out.vertices.len();
            let mut idx = Vec::with_capacity(part.num_triangles * 3);
            for &face in part.face_indices.iter() {
                let face = fmesh.faces[face as usize];
                let n = ufbx::triangulate_face_vec(&mut tri, fmesh, face);
                for t in 0..n as usize {
                    let corners = [tri[t * 3], tri[t * 3 + 1], tri[t * 3 + 2]];
                    let corners = if flips_winding { [corners[0], corners[2], corners[1]] } else { corners };
                    for c in corners {
                        let c = c as usize;
                        let p = fmesh.vertex_position[c];
                        let pos = world.transform_point3(Vec3::new(p.x as f32, p.y as f32, p.z as f32));
                        let normal = if fmesh.vertex_normal.exists {
                            let n = fmesh.vertex_normal[c];
                            (normal_mat * Vec3::new(n.x as f32, n.y as f32, n.z as f32)).normalize_or_zero()
                        } else {
                            Vec3::ZERO
                        };
                        // FBX puts v = 0 at the bottom; Umber uses top-left.
                        let uv = if has_uvs {
                            let t = fmesh.vertex_uv[c];
                            [t.x as f32, 1.0 - t.y as f32]
                        } else {
                            [0.0; 2]
                        };
                        let v = Vertex { pos: pos.to_array(), normal: normal.to_array(), uv, tangent: [0.0; 4] };
                        let key = [v.pos[0], v.pos[1], v.pos[2], v.normal[0], v.normal[1], v.normal[2], uv[0], uv[1]].map(f32::to_bits);
                        let next = (out.vertices.len() - base) as u32;
                        let local = *welded.entry(key).or_insert_with(|| {
                            out.vertices.push(v);
                            next
                        });
                        idx.push(local);
                    }
                }
            }
            if !fmesh.vertex_normal.exists {
                compute_normals(&mut out.vertices[base..], &idx);
            }
            let mut parents = Vec::new();
            let mut up = node.parent.as_ref();
            while let Some(p) = up {
                if !p.is_root {
                    parents.push(p.element.name.to_string());
                }
                up = p.parent.as_ref();
            }
            parents.reverse();
            out.parts.push(Part { name: node.element.name.to_string(), parents, index_start: out.indices.len() as u32, index_count: idx.len() as u32 });
            out.submeshes.push(Submesh { material: slot, index_start: out.indices.len() as u32, index_count: idx.len() as u32 });
            out.indices.extend(idx.into_iter().map(|i| i + base as u32));
        }
    }
    out.has_uvs &= !out.vertices.is_empty();
    Ok(out)
}

/// An FBX material's base colour, roughness, metalness and every texture it names (colour,
/// normal, roughness, metalness, occlusion, opacity, glow, height), from its PBR maps where
/// the exporter wrote them and the classic ones where it didn't.
fn fbx_material(m: &ufbx::Material, dir: &Path, pictures: &mut std::collections::HashMap<u32, Option<Arc<Image>>>) -> Material {
    let mut out = Material::named(m.element.name.to_string());
    let (pbr, fbx) = (&m.pbr, &m.fbx);
    let colour = if pbr.base_color.has_value { &pbr.base_color } else { &fbx.diffuse_color };
    if colour.has_value {
        let c = colour.value_vec4;
        let factor = if pbr.base_factor.has_value { pbr.base_factor.value_vec4.x } else { 1.0 };
        out.base_color = [(c.x * factor) as f32, (c.y * factor) as f32, (c.z * factor) as f32, 1.0];
    }
    // Plain Phong materials have no real roughness or metalness; guessing one from shininess
    // tends to come out as a mirror, so those keep Umber's defaults.
    if m.features.pbr.enabled {
        if pbr.roughness.has_value {
            out.roughness = pbr.roughness.value_vec4.x as f32;
        }
        if pbr.metalness.has_value {
            out.metallic = pbr.metalness.value_vec4.x as f32;
        }
    }
    let mut picture = |map: &ufbx::MaterialMap| -> Option<Arc<Image>> {
        let tex = map.texture.as_ref()?;
        pictures.entry(tex.element.element_id).or_insert_with(|| fbx_texture(tex, dir).map(Arc::new)).clone()
    };
    if let Some(img) = picture(&pbr.base_color).or_else(|| picture(&fbx.diffuse_color)) {
        out.base_color = [1.0; 4];
        out.base_color_texture = Some(img);
    }
    let grey = |image: Arc<Image>| ChannelMap { image, channel: 0 };
    if let Some(img) = picture(&pbr.roughness) {
        out.roughness_texture = Some(grey(img));
        out.roughness = 1.0;
    }
    if let Some(img) = picture(&pbr.metalness) {
        out.metallic_texture = Some(grey(img));
        out.metallic = 1.0;
    }
    out.occlusion_texture = picture(&pbr.ambient_occlusion).map(grey);
    if let Some(img) = picture(&pbr.emission_color).or_else(|| picture(&fbx.emission_color)) {
        let factor = if pbr.emission_factor.has_value { pbr.emission_factor.value_vec4.x as f32 } else { 1.0 };
        out.emissive = [factor.max(0.0); 3];
        out.emissive_texture = Some(img);
    } else {
        // A glow colour with no picture: the whole surface gives off that light.
        let colour = [&pbr.emission_color, &fbx.emission_color].into_iter().find(|c| c.has_value).map(|c| c.value_vec4);
        let factor = [&pbr.emission_factor, &fbx.emission_factor].into_iter().find(|c| c.has_value).map_or(1.0, |c| c.value_vec4.x as f32);
        if let Some(c) = colour {
            let light = [c.x as f32, c.y as f32, c.z as f32].map(|v| v.max(0.0) * factor.max(0.0));
            if light.iter().any(|&v| v > 0.004) {
                out.emissive = light;
                out.emissive_flat = true;
            }
        }
    }
    if let Some(img) = picture(&pbr.opacity) {
        // The colour's own alpha when it's the same file, a grey map otherwise.
        let same = out.base_color_texture.as_ref().is_some_and(|c| Arc::ptr_eq(c, &img));
        out.opacity_texture = Some(ChannelMap { image: img, channel: if same { 3 } else { 0 } });
    }
    out.normal_texture = picture(&pbr.normal_map).or_else(|| picture(&fbx.normal_map));
    out.height_texture = picture(&pbr.displacement_map).or_else(|| picture(&fbx.displacement)).map(grey);
    // A bump slot holds either: a normal map from exporters that have no normal slot, else a height.
    if let Some(img) = picture(&fbx.bump) {
        if out.normal_texture.is_none() && looks_like_normal_map(&img) {
            out.normal_texture = Some(img);
        } else if out.height_texture.is_none() && !looks_like_normal_map(&img) {
            out.height_texture = Some(grey(img));
        }
    }
    out
}

/// A texture's pixels: embedded in the file, at the path it names, or beside the model with
/// the same file name (how most files arrive once they've been moved between machines).
fn fbx_texture(tex: &ufbx::Texture, dir: &Path) -> Option<Image> {
    let decoded = if !tex.content.is_empty() {
        image::load_from_memory(&tex.content).ok()
    } else {
        let names = [tex.absolute_filename.to_string(), tex.relative_filename.to_string(), tex.filename.to_string()];
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        for n in names.iter().filter(|n| !n.is_empty()) {
            let p = Path::new(n);
            candidates.push(if p.is_absolute() { p.to_owned() } else { dir.join(p) });
            // Windows paths keep their backslashes on Linux; the last part is the file name.
            if let Some(file) = n.rsplit(['/', '\\']).next() {
                candidates.push(dir.join(file));
                candidates.push(dir.join("textures").join(file));
            }
        }
        candidates.into_iter().find_map(|p| image::open(&p).ok())
    };
    match decoded {
        Some(img) => {
            let img = img.to_rgba8();
            Some(Image { width: img.width(), height: img.height(), rgba: img.into_raw() })
        }
        None => {
            log::warn!("Couldn't find the texture {}", tex.filename.as_ref() as &str);
            None
        }
    }
}

/// Area-weighted smooth normals. `indices` are local to `verts`.
pub(crate) fn compute_normals(verts: &mut [Vertex], indices: &[u32]) {
    let mut acc = vec![Vec3::ZERO; verts.len()];
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let (pa, pb, pc) = (Vec3::from(verts[a].pos), Vec3::from(verts[b].pos), Vec3::from(verts[c].pos));
        let n = (pb - pa).cross(pc - pa);
        acc[a] += n;
        acc[b] += n;
        acc[c] += n;
    }
    for (v, n) in verts.iter_mut().zip(acc) {
        v.normal = n.normalize_or(Vec3::Y).to_array();
    }
}

/// What MikkTSpace gave each triangle corner, in the order of the index list.
struct CornerTangents<'a> {
    verts: &'a [Vertex],
    indices: &'a [u32],
    out: Vec<Option<bevy_mikktspace::TangentSpace>>,
}

impl bevy_mikktspace::Geometry for CornerTangents<'_> {
    fn num_faces(&self) -> usize {
        self.indices.len() / 3
    }
    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.verts[self.indices[face * 3 + vert] as usize].pos
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.verts[self.indices[face * 3 + vert] as usize].normal
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.verts[self.indices[face * 3 + vert] as usize].uv
    }
    fn set_tangent(&mut self, tangent_space: Option<bevy_mikktspace::TangentSpace>, face: usize, vert: usize) {
        self.out[face * 3 + vert] = tangent_space;
    }
}

/// MikkTSpace over one list of triangles: each corner's tangent space, None where it found none.
fn mikk(verts: &[Vertex], indices: &[u32]) -> Option<Vec<Option<bevy_mikktspace::TangentSpace>>> {
    let mut geo = CornerTangents { verts, indices, out: vec![None; indices.len() / 3 * 3] };
    bevy_mikktspace::generate_tangents(&mut geo).ok()?;
    Some(geo.out)
}

/// MikkTSpace a piece at a time, the pieces shared out over the cores: about 1.3 s a million
/// triangles on one. MikkTSpace takes corners with the same position, normal and UV as one
/// vertex, and a vertex's tangent comes only from the triangles round it, so triangles joined
/// through no such vertex never meet and the answer is the same as the whole model's at once.
fn mikk_by_pieces(verts: &[Vertex], indices: &[u32]) -> Option<Vec<Option<bevy_mikktspace::TangentSpace>>> {
    let tris = indices.len() / 3;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16);
    if tris < 20_000 || threads < 2 {
        return mikk(verts, &indices[..tris * 3]);
    }
    // One number for every vertex MikkTSpace sees as one (-0.0 counted as 0.0, as == does).
    let mut same: std::collections::HashMap<[u32; 8], u32> = std::collections::HashMap::with_capacity(verts.len());
    let canon: Vec<u32> = verts
        .iter()
        .map(|v| {
            let mut key = [0u32; 8];
            for (k, x) in key.iter_mut().zip(v.pos.iter().chain(&v.normal).chain(&v.uv)) {
                *k = (x + 0.0).to_bits();
            }
            let next = same.len() as u32;
            *same.entry(key).or_insert(next)
        })
        .collect();
    // Triangles joined through a shared vertex fall in one piece.
    let mut parent: Vec<u32> = (0..same.len() as u32).collect();
    fn root(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            parent[x as usize] = parent[parent[x as usize] as usize];
            x = parent[x as usize];
        }
        x
    }
    for t in indices[..tris * 3].chunks_exact(3) {
        let a = root(&mut parent, canon[t[0] as usize]);
        for &c in &t[1..] {
            let b = root(&mut parent, canon[c as usize]);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut pieces: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for t in 0..tris {
        let r = root(&mut parent, canon[indices[t * 3] as usize]);
        pieces.entry(r).or_default().push(t as u32);
    }
    // Biggest first onto whichever share is lightest.
    let mut pieces: Vec<Vec<u32>> = pieces.into_values().collect();
    pieces.sort_by_key(|p| (std::cmp::Reverse(p.len()), p[0]));
    if pieces[0].len() * 10 > tris * 9 {
        return mikk(verts, &indices[..tris * 3]);
    }
    let mut shares: Vec<Vec<u32>> = vec![Vec::new(); threads];
    for p in pieces {
        let lightest = shares.iter_mut().min_by_key(|s| s.len()).unwrap();
        lightest.extend(p);
    }
    shares.retain(|s| !s.is_empty());
    // In the model's own order: MikkTSpace's answer at a few corners turns on the order it meets
    // their triangles in.
    for share in &mut shares {
        share.sort_unstable();
    }
    let done: Vec<Option<Vec<Option<bevy_mikktspace::TangentSpace>>>> = std::thread::scope(|s| {
        let jobs: Vec<_> = shares
            .iter()
            .map(|share| {
                s.spawn(move || {
                    let local: Vec<u32> = share.iter().flat_map(|&t| indices[t as usize * 3..t as usize * 3 + 3].iter().copied()).collect();
                    mikk(verts, &local)
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
    });
    let mut out = vec![None; tris * 3];
    for (share, got) in shares.iter().zip(done) {
        let got = got?;
        for (k, &t) in share.iter().enumerate() {
            out[t as usize * 3..t as usize * 3 + 3].copy_from_slice(&got[k * 3..k * 3 + 3]);
        }
    }
    Some(out)
}

/// The MikkTSpace tangent of every triangle corner (xyz, then the sign that turns
/// cross(normal, tangent) into +v), or None where the triangle has no usable UVs. The UVs go in as
/// stored (v down the image), so the sign is relative to that, the way the shaders read it.
fn corner_tangents(verts: &[Vertex], indices: &[u32]) -> Vec<Option<[f32; 4]>> {
    let Some(spaces) = mikk_by_pieces(verts, indices) else {
        return vec![None; indices.len()];
    };
    spaces
        .iter()
        .enumerate()
        .map(|(c, ts)| {
            let n = Vec3::from(verts[indices[c] as usize].normal);
            let t = Vec3::from(ts.as_ref()?.tangent());
            // Square to the normal, as the engines do before they use it.
            let t = (t - n * n.dot(t)).try_normalize()?;
            let w = if ts.as_ref()?.is_orientation_preserving() { 1.0 } else { -1.0 };
            Some([t.x, t.y, t.z, w])
        })
        .collect()
}

/// Per-vertex tangents from MikkTSpace, the tangent basis Godot, Unreal, Unity and Blender all
/// bake and shade with, so a normal map baked here reads flat on the model there. A vertex shared
/// by corners that MikkTSpace gives different tangents (UVs mirrored across it) keeps the first
/// corner's; `compute_tangents_split` copies such a vertex instead, so each corner gets its own.
pub(crate) fn compute_tangents(verts: &mut [Vertex], indices: &[u32]) {
    let corners = corner_tangents(verts, indices);
    let mut done = vec![false; verts.len()];
    for (c, t) in corners.iter().enumerate() {
        let (Some(t), v) = (t, indices[c] as usize) else { continue };
        if !done[v] {
            done[v] = true;
            verts[v].tangent = *t;
        }
    }
    for (v, d) in verts.iter_mut().zip(done) {
        if !d {
            let n = Vec3::from(v.normal);
            let t = n.any_orthonormal_vector();
            v.tangent = [t.x, t.y, t.z, 1.0];
        }
    }
}

/// `compute_tangents`, with vertices copied where one is shared by corners whose MikkTSpace
/// tangents differ (UVs mirrored across it), so every corner keeps its own and the mesh Umber
/// bakes and shades is the one the glTF is written from. Nothing moves in the index list except
/// the corners that take a copy; submesh ranges stay as they are. Returns how many were copied.
pub(crate) fn compute_tangents_split(verts: &mut Vec<Vertex>, indices: &mut [u32]) -> usize {
    let corners = corner_tangents(verts, indices);
    let mut first: Vec<Option<[f32; 4]>> = vec![None; verts.len()];
    let mut copies: std::collections::HashMap<(u32, [i32; 4]), u32> = std::collections::HashMap::new();
    let same = |a: &[f32; 4], b: &[f32; 4]| a[3] == b[3] && Vec3::from([a[0], a[1], a[2]]).dot(Vec3::from([b[0], b[1], b[2]])) > 0.9999;
    let mut copied = 0;
    for (c, t) in corners.iter().enumerate() {
        let Some(t) = t else { continue };
        let v = indices[c] as usize;
        match first[v] {
            None => {
                first[v] = Some(*t);
                verts[v].tangent = *t;
            }
            Some(f) if same(&f, t) => {}
            Some(_) => {
                let key = (indices[c], t.map(|x| (x * 4096.0).round() as i32));
                let new = *copies.entry(key).or_insert_with(|| {
                    let mut copy = verts[v];
                    copy.tangent = *t;
                    verts.push(copy);
                    copied += 1;
                    verts.len() as u32 - 1
                });
                indices[c] = new;
            }
        }
    }
    for (v, f) in verts.iter_mut().zip(first) {
        if f.is_none() {
            let n = Vec3::from(v.normal);
            let t = n.any_orthonormal_vector();
            v.tangent = [t.x, t.y, t.z, 1.0];
        }
    }
    copied
}

// ---- Built-in shapes for trying the app without a file ----

pub fn sphere(segments: u32, rings: u32) -> Mesh {
    let mut vertices = Vec::new();
    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        let phi = v * std::f32::consts::PI;
        for s in 0..=segments {
            let u = s as f32 / segments as f32;
            let theta = u * std::f32::consts::TAU;
            let n = Vec3::new(phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin());
            vertices.push(Vertex { pos: n.to_array(), normal: n.to_array(), uv: [u, v], tangent: [0.0; 4] });
        }
    }
    let mut indices = Vec::new();
    let row = segments + 1;
    for r in 0..rings {
        for s in 0..segments {
            let a = r * row + s;
            let b = a + row;
            indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    builtin("Sphere", vertices, indices)
}

pub fn cube() -> Mesh {
    // Each face gets its own cell in a 3x2 atlas so the UV checker reads cleanly, inset by a
    // small gutter so filtering at one face's edge never reads the next face's texels.
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (i, (n, u, v)) in faces.into_iter().enumerate() {
        let cell = Vec2::new((i % 3) as f32 / 3.0, (i / 3) as f32 / 2.0);
        let base = vertices.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = n + u * su + v * sv;
            const GUTTER: f32 = 0.01;
            let (fu, fv) = ((su + 1.0) * 0.5, 1.0 - (sv + 1.0) * 0.5);
            let uv = cell + Vec2::new(GUTTER + fu * (1.0 / 3.0 - 2.0 * GUTTER), GUTTER + fv * (0.5 - 2.0 * GUTTER));
            vertices.push(Vertex { pos: (p * 0.8).to_array(), normal: n.to_array(), uv: uv.to_array(), tangent: [0.0; 4] });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    builtin("Cube", vertices, indices)
}

fn builtin(name: &str, mut vertices: Vec<Vertex>, indices: Vec<u32>) -> Mesh {
    compute_tangents(&mut vertices, &indices);
    let mut material = Material::named("Default");
    material.base_color = [0.78, 0.76, 0.72, 1.0];
    Mesh {
        name: name.to_owned(),
        submeshes: vec![Submesh { material: 0, index_start: 0, index_count: indices.len() as u32 }],
        vertices,
        indices,
        has_uvs: true,
        materials: vec![material],
        parts: Vec::new(),
        source: None,
    }
}

#[cfg(test)]
impl Mesh {
    /// A one-material mesh from bare corners and triangles, for tests.
    pub fn test_mesh(vertices: Vec<Vertex>, indices: Vec<u32>) -> Mesh {
        builtin("Test", vertices, indices)
    }
}

#[cfg(test)]
mod udim_tests {
    use super::*;

    /// Two faces of the cube moved one tile to the right become a material of their own,
    /// "Default 1002", with their UVs back in the square.
    #[test]
    fn tiles_split_into_materials() {
        let mut mesh = cube();
        let mut moved: Vec<usize> = (0..12).map(|c| mesh.indices[c] as usize).collect();
        moved.sort_unstable();
        moved.dedup();
        for v in moved {
            mesh.vertices[v].uv[0] += 1.0;
        }
        let tris = mesh.triangle_count();
        let before = mesh.indices.clone();
        assert_eq!(split_udim_tiles(&mut mesh), 2);
        assert_eq!(mesh.triangle_count(), tris);
        let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Default 1001", "Default 1002"]);
        assert!(mesh.vertices.iter().all(|v| (0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1])));
        let in_tile = |mesh: &Mesh, m: usize| mesh.submeshes.iter().filter(|s| s.material == m).map(|s| s.index_count).sum::<u32>();
        assert_eq!(in_tile(&mesh, 1), 12);
        assert_eq!(in_tile(&mesh, 0), mesh.indices.len() as u32 - 12);
        // The triangles are where the file had them, so a rig can follow them.
        assert!(mesh.indices.iter().zip(&before).all(|(a, b)| a == b || *a as usize >= 24), "only a vertex both tiles use is made again");
        assert_eq!(udim_of("Default 1002"), Some(1002));
        assert_eq!(udim_of("Crate 2"), None);
        // One tile only: nothing changes.
        let mut plain = cube();
        assert_eq!(split_udim_tiles(&mut plain), 1);
        assert_eq!(plain.materials.len(), 1);
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn parts_and_quad_partners() {
        let mut m = super::cube();
        let one = m.parts();
        assert!(one.iter().all(|&p| p == one[0]), "a cube is one piece");
        // Each triangle of a cube's face has the other half of that face as its partner.
        for t in 0..12 {
            let p = m.quad_partner(t).expect("every cube triangle is half a square");
            assert_eq!(m.faces(40.0)[t], m.faces(40.0)[p], "the same face");
            assert_eq!(m.quad_partner(p), Some(t), "and each is the other's partner");
        }
        // A second cube moved away is a second piece.
        let (vs, is) = (m.vertices.clone(), m.indices.clone());
        let base = m.vertices.len() as u32;
        m.vertices.extend(vs.into_iter().map(|mut v| {
            v.pos[0] += 10.0;
            v
        }));
        m.indices.extend(is.into_iter().map(|i| i + base));
        let parts = m.parts();
        let mut distinct = parts.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 2);
        assert_ne!(parts[0], parts[12]);
        // A lone triangle has no partner.
        let lone = super::Mesh::test_mesh(m.vertices[..3].to_vec(), vec![0, 1, 2]);
        assert_eq!(lone.quad_partner(0), None);
    }

    #[test]
    fn faces_split_at_corners_and_follow_shallow_curves() {
        let cube = super::cube();
        let faces = cube.faces(40.0);
        let mut distinct = faces.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 6, "a cube has six faces");
        // A strip bent 10 degrees at each of five folds is one face; at 60 it would be three.
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        let (mut x, mut z, mut angle) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..6 {
            for y in [0.0, 1.0] {
                verts.push(Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [i as f32 / 5.0, y], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
            x += angle.to_radians().cos();
            z -= angle.to_radians().sin();
            angle += 10.0;
            if i > 0 {
                let b = (i as u32 - 1) * 2;
                idx.extend_from_slice(&[b, b + 2, b + 3, b, b + 3, b + 1]);
            }
        }
        let n = idx.len() as u32;
        let strip = Mesh { name: "strip".into(), vertices: verts, indices: idx, submeshes: vec![Submesh { index_start: 0, index_count: n, material: 0 }], has_uvs: true, materials: vec![Material::named("m")], parts: Vec::new(), source: None };
        let f = strip.faces(40.0);
        assert!(f.iter().all(|&v| v == f[0]), "a shallow curve is one face");
        assert!(strip.faces(5.0).iter().any(|&v| v != f[0]), "a tight edge angle splits it");
    }
    use super::*;

    /// A Z-up quad in metres with one material, as Blender or Maya might write it in ASCII.
    const QUAD_FBX: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",100
	}
}
Objects:  {
	Geometry: 1000, "Geometry::Quad", "Mesh" {
		Vertices: *12 {
			a: 0,0,0,1,0,0,1,1,0,0,1,0
		}
		PolygonVertexIndex: *4 {
			a: 0,1,2,-4
		}
		LayerElementUV: 0 {
			Version: 101
			Name: "UVMap"
			MappingInformationType: "ByPolygonVertex"
			ReferenceInformationType: "IndexToDirect"
			UV: *8 {
				a: 0,0,1,0,1,1,0,1
			}
			UVIndex: *4 {
				a: 0,1,2,3
			}
		}
		LayerElementMaterial: 0 {
			Version: 101
			MappingInformationType: "AllSame"
			ReferenceInformationType: "IndexToDirect"
			Materials: *1 {
				a: 0
			}
		}
		Layer: 0 {
			Version: 100
			LayerElement:  {
				Type: "LayerElementUV"
				TypedIndex: 0
			}
			LayerElement:  {
				Type: "LayerElementMaterial"
				TypedIndex: 0
			}
		}
	}
	Model: 2000, "Model::Quad", "Mesh" {
		Version: 232
	}
	Material: 3000, "Material::Brass", "" {
		Version: 102
		ShadingModel: "phong"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",0.8,0.6,0.2
		}
	}
}
Connections:  {
	C: "OO",2000,0
	C: "OO",1000,2000
	C: "OO",3000,2000
}
"#;

    #[test]
    fn fbx_quad_comes_in_y_up_with_its_material() {
        let path = std::env::temp_dir().join(format!("umber-quad-{}.fbx", std::process::id()));
        std::fs::write(&path, QUAD_FBX).unwrap();
        let mesh = load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mesh.triangle_count(), 2);
        assert!(mesh.has_uvs);
        assert_eq!(mesh.materials.len(), 1);
        assert_eq!(mesh.materials[0].name, "Brass");
        assert!((mesh.materials[0].base_color[0] - 0.8).abs() < 1e-4);
        // Z up became Y up: the quad lies flat, a metre across, facing up.
        let (lo, hi) = mesh.bounds();
        assert!(lo.y.abs() < 1e-5 && hi.y.abs() < 1e-5, "{lo} {hi}");
        assert!(((hi - lo).x - 1.0).abs() < 1e-4 && ((hi - lo).z - 1.0).abs() < 1e-4, "{lo} {hi}");
        assert!(mesh.vertices.iter().all(|v| v.normal[1] > 0.99));
        // Welded: four corners, not six.
        assert_eq!(mesh.vertices.len(), 4);
        // The FBX corner at uv (0, 0) is at the bottom of the image, which is v = 1 here.
        assert!(mesh.vertices.iter().any(|v| v.uv == [0.0, 1.0]));
    }

    /// A glow colour with no map is the light of the whole surface, from an FBX and from a glTF.
    #[test]
    fn a_glow_colour_with_no_map_comes_in_as_glow() {
        let diffuse = r#"P: "DiffuseColor", "Color", "", "A",0.8,0.6,0.2"#;
        let lit = QUAD_FBX.replace(diffuse, &format!("{diffuse}\n\t\t\tP: \"EmissiveColor\", \"Color\", \"\", \"A\",1.0,0.5,0.0\n\t\t\tP: \"EmissiveFactor\", \"Number\", \"\", \"A\",0.5"));
        let path = std::env::temp_dir().join(format!("umber-lit-quad-{}.fbx", std::process::id()));
        std::fs::write(&path, lit).unwrap();
        let mesh = load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let m = &mesh.materials[0];
        assert!(m.emissive_flat && m.emissive_texture.is_none());
        assert!((m.emissive[0] - 0.5).abs() < 1e-4 && (m.emissive[1] - 0.25).abs() < 1e-4 && m.emissive[2] == 0.0, "{:?}", m.emissive);
        // A plain material (black emission) isn't a glow.
        let path = std::env::temp_dir().join(format!("umber-dark-quad-{}.fbx", std::process::id()));
        std::fs::write(&path, QUAD_FBX).unwrap();
        let plain = load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(!plain.materials[0].emissive_flat);
        // A glTF's emissive factor with no texture.
        let dir = crate::gltf_keep::tests::temp("gltf-flat-glow");
        let bin: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        std::fs::write(dir.join("tri.bin"), &bin).unwrap();
        let json = r#"{
          "asset": {"version": "2.0"},
          "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
          "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "material": 0}]}],
          "materials": [{"name": "Lamp", "emissiveFactor": [0.2, 0.4, 1.0]}],
          "buffers": [{"uri": "tri.bin", "byteLength": 36}],
          "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": 36}],
          "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]}]
        }"#;
        std::fs::write(dir.join("tri.gltf"), json).unwrap();
        let mesh = load(&dir.join("tri.gltf")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let m = &mesh.materials[0];
        assert!(m.emissive_flat && m.emissive == [0.2, 0.4, 1.0], "{:?}", m.emissive);
    }

    /// Opens every model in $UMBER_TEST_MODELS (skipped when it isn't set).
    #[test]
    fn opens_every_model_in_a_folder() {
        let Some(dir) = std::env::var_os("UMBER_TEST_MODELS") else { return };
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
                continue;
            }
            let t = std::time::Instant::now();
            match load(&path) {
                Ok(m) => {
                    let (lo, hi) = m.bounds();
                    let textured = m.materials.iter().filter(|m| m.base_color_texture.is_some()).count();
                    let rm: Vec<String> = m.materials.iter().map(|m| format!("{:.2}/{:.2}", m.roughness, m.metallic)).collect();
                    println!("  rough/metal {}", rm.join(" "));
                    println!(
                        "{}: {} tris, {} materials ({textured} textured), uvs {}, size {:.2?}, {:?}",
                        m.name, m.triangle_count(), m.materials.len(), m.has_uvs, (hi - lo).to_array(), t.elapsed()
                    );
                }
                Err(e) => println!("{}: FAILED {e:#}", path.display()),
            }
        }
    }
}


#[cfg(test)]
mod tangent_tests {
    use super::*;

    fn v(pos: [f32; 3], uv: [f32; 2]) -> Vertex {
        Vertex { pos, normal: [0.0, 0.0, 1.0], uv, tangent: [0.0; 4] }
    }

    /// The chest a piece at a time gives the tangents the whole model at once does, in less time.
    /// All but 6 of its 310k corners match to the bit; those 6 sit round one vertex where
    /// MikkTSpace's grouping turns on the order it meets the triangles in, and lean about a
    /// degree apart, which no normal map shows.
    #[test]
    fn tangents_by_pieces_match_the_whole_model() {
        let m = load_with(Path::new("assets/practice/chest.glb"), false).unwrap();
        let t0 = std::time::Instant::now();
        let whole = mikk(&m.vertices, &m.indices).unwrap();
        let one = t0.elapsed();
        let t0 = std::time::Instant::now();
        let pieces = mikk_by_pieces(&m.vertices, &m.indices).unwrap();
        let many = t0.elapsed();
        eprintln!("{} triangles: whole {one:?}, by pieces {many:?}", m.indices.len() / 3);
        assert_eq!(whole.len(), pieces.len());
        let mut differ = 0;
        for (a, b) in whole.iter().zip(&pieces) {
            let (Some(a), Some(b)) = (a, b) else {
                assert_eq!(a.is_some(), b.is_some(), "a tangent on one side only");
                continue;
            };
            if a.tangent() != b.tangent() || a.is_orientation_preserving() != b.is_orientation_preserving() {
                differ += 1;
                assert_eq!(a.is_orientation_preserving(), b.is_orientation_preserving(), "a sign flipped");
                let cos = Vec3::from(a.tangent()).normalize().dot(Vec3::from(b.tangent()).normalize());
                assert!(cos > 0.999, "a tangent turned by more than about 2.5 degrees: cos {cos}");
            }
        }
        assert!(differ * 10_000 <= whole.len(), "{differ} of {} corners differ", whole.len());
    }

    /// Hand-worked MikkTSpace answers on a flat triangle facing +z: the tangent runs the way u
    /// grows, and the sign is -1 exactly when the UVs are mirrored.
    #[test]
    fn known_tangents_on_flat_triangles() {
        let check = |uvs: [[f32; 2]; 3], want: [f32; 4]| {
            let mut verts = vec![v([0.0, 0.0, 0.0], uvs[0]), v([1.0, 0.0, 0.0], uvs[1]), v([0.0, 1.0, 0.0], uvs[2])];
            compute_tangents(&mut verts, &[0, 1, 2]);
            for k in 0..3 {
                for (a, b) in verts[k].tangent.iter().zip(want) {
                    assert!((a - b).abs() < 1e-5, "{uvs:?}: got {:?}, want {want:?}", verts[k].tangent);
                }
            }
        };
        check([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], [1.0, 0.0, 0.0, 1.0]);
        // v running the other way: same tangent, mirrored sign.
        check([[0.0, 0.0], [1.0, 0.0], [0.0, -1.0]], [1.0, 0.0, 0.0, -1.0]);
        // u growing down -y (turned a quarter): the tangent turns with it.
        check([[0.0, 0.0], [0.0, 1.0], [-1.0, 0.0]], [0.0, -1.0, 0.0, 1.0]);
        // Stretched UVs change nothing but the scale, which the tangent doesn't carry.
        check([[0.0, 0.0], [4.0, 0.0], [0.0, 0.25]], [1.0, 0.0, 0.0, 1.0]);
    }

    /// Where UVs are mirrored across a vertex the two sides get different tangents; the split
    /// version copies the vertex so each triangle keeps its own, the plain one keeps one.
    #[test]
    fn a_mirrored_seam_vertex_is_copied() {
        let verts = vec![
            v([0.0, 0.0, 0.0], [0.5, 0.5]),
            v([1.0, 0.0, 0.0], [1.0, 0.5]),
            v([0.0, 1.0, 0.0], [0.5, 1.0]),
            v([-1.0, 0.0, 0.0], [1.0, 0.5]),
            v([0.0, -1.0, 0.0], [0.5, 1.0]),
        ];
        let indices = vec![0, 1, 2, 0, 3, 4];
        let (mut a, mut ia) = (verts.clone(), indices.clone());
        assert_eq!(compute_tangents_split(&mut a, &mut ia), 1, "one copy of the shared corner");
        assert_ne!(ia[0], ia[3]);
        let t = |c: usize| a[ia[c] as usize].tangent;
        assert!((t(0)[0] - 1.0).abs() < 1e-5 && t(0)[3] == 1.0, "{:?}", t(0));
        assert!((t(3)[0] + 1.0).abs() < 1e-5 && t(3)[3] == 1.0, "{:?}", t(3));
        let mut b = verts.clone();
        compute_tangents(&mut b, &indices);
        assert_eq!(b.len(), 5, "the plain one never adds a vertex");
    }

    /// A sphere's tangents are unit, square to the normal and run round the rows of the UV layout.
    #[test]
    fn sphere_tangents_run_along_u() {
        let mut m = sphere(48, 24);
        compute_tangents(&mut m.vertices, &m.indices);
        let mut checked = 0;
        for vert in &m.vertices {
            let (n, t) = (Vec3::from(vert.normal), Vec3::from([vert.tangent[0], vert.tangent[1], vert.tangent[2]]));
            assert!((t.length() - 1.0).abs() < 1e-4 && n.dot(t).abs() < 1e-3, "{vert:?}");
            if n.y.abs() < 0.9 {
                let round = Vec3::new(n.z, 0.0, -n.x).normalize();
                assert!(t.dot(round).abs() > 0.99, "{vert:?}");
                checked += 1;
            }
        }
        assert!(checked > 500);
    }

    /// A model with no UVs still gets tangents that are usable, not NaN.
    #[test]
    fn no_uvs_still_gives_a_usable_tangent() {
        let mut verts = vec![v([0.0; 3], [0.0; 2]), v([1.0, 0.0, 0.0], [0.0; 2]), v([0.0, 1.0, 0.0], [0.0; 2])];
        compute_tangents(&mut verts, &[0, 1, 2]);
        for vert in &verts {
            let t = Vec3::from([vert.tangent[0], vert.tangent[1], vert.tangent[2]]);
            assert!((t.length() - 1.0).abs() < 1e-4 && t.dot(Vec3::Z).abs() < 1e-4, "{vert:?}");
        }
    }
}

#[cfg(test)]
mod imported_map_tests {
    use super::*;

    fn write_png(dir: &Path, name: &str, rgba: [u8; 4]) {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba(rgba));
        img.save(dir.join(name)).unwrap();
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A one-triangle glTF whose material names a map of every kind.
    #[test]
    fn a_gltf_brings_every_map_it_names() {
        let dir = temp_dir("gltf-maps");
        for (name, px) in [("base.png", [200, 30, 30, 128]), ("mr.png", [255, 51, 204, 255]), ("normal.png", [128, 128, 255, 255]), ("glow.png", [255, 200, 0, 255])] {
            write_png(&dir, name, px);
        }
        let mut bin = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(dir.join("tri.bin"), &bin).unwrap();
        let json = r#"{
          "asset": {"version": "2.0"},
          "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": "Lid"}],
          "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 1}, "material": 0}]}],
          "materials": [{"name": "Painted",
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 1}, "roughnessFactor": 1.0, "metallicFactor": 1.0},
            "normalTexture": {"index": 2}, "occlusionTexture": {"index": 1}, "emissiveTexture": {"index": 3}, "emissiveFactor": [1, 1, 1],
            "alphaMode": "MASK", "alphaCutoff": 0.3}],
          "textures": [{"source": 0}, {"source": 1}, {"source": 2}, {"source": 3}],
          "images": [{"uri": "base.png"}, {"uri": "mr.png"}, {"uri": "normal.png"}, {"uri": "glow.png"}],
          "buffers": [{"uri": "tri.bin", "byteLength": 60}],
          "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 24}],
          "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"}]
        }"#;
        std::fs::write(dir.join("tri.gltf"), json).unwrap();
        let mesh = load(&dir.join("tri.gltf")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let m = &mesh.materials[0];
        assert_eq!(m.name, "Painted");
        assert!(m.base_color_texture.is_some() && m.normal_texture.is_some() && m.emissive_texture.is_some());
        let (rough, metal, occ) = (m.roughness_texture.as_ref().unwrap(), m.metallic_texture.as_ref().unwrap(), m.occlusion_texture.as_ref().unwrap());
        assert_eq!((rough.channel, metal.channel, occ.channel), (1, 2, 0), "green, blue and red of the packed map");
        assert!(Arc::ptr_eq(&rough.image, &metal.image) && Arc::ptr_eq(&rough.image, &occ.image), "one image, read three ways");
        assert_eq!(m.alpha_cutoff, Some(0.3));
        assert_eq!(m.opacity_texture.as_ref().unwrap().channel, 3);
        assert_eq!(m.emissive, [1.0; 3]);
    }

    #[test]
    fn an_obj_brings_the_maps_its_mtl_names() {
        let dir = temp_dir("obj-maps");
        for (name, px) in [("c.png", [200, 30, 30, 255]), ("n.png", [128, 128, 255, 255]), ("r.png", [100, 100, 100, 255]), ("bump.png", [60, 60, 60, 255])] {
            write_png(&dir, name, px);
        }
        std::fs::write(dir.join("t.obj"), "mtllib t.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl m\nf 1/1 2/2 3/3\n").unwrap();
        std::fs::write(dir.join("t.mtl"), "newmtl m\nKd 1 1 1\nmap_Kd c.png\nmap_Bump -bm 1.0 n.png\nmap_Pr r.png\ndisp bump.png\n").unwrap();
        let mesh = load(&dir.join("t.obj")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let m = &mesh.materials[0];
        assert!(m.base_color_texture.is_some());
        assert!(m.normal_texture.is_some(), "a bump line holding a normal map is a normal map, options skipped");
        assert_eq!(m.roughness_texture.as_ref().unwrap().channel, 0);
        assert_eq!(m.roughness, 1.0, "the map is the whole roughness");
        assert!(m.height_texture.is_some());
    }

    #[test]
    fn a_bump_line_holding_grey_is_a_height_map() {
        let dir = temp_dir("obj-bump");
        write_png(&dir, "b.png", [90, 90, 90, 255]);
        std::fs::write(dir.join("t.obj"), "mtllib t.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl m\nf 1 2 3\n").unwrap();
        std::fs::write(dir.join("t.mtl"), "newmtl m\nbump b.png\n").unwrap();
        let mesh = load(&dir.join("t.obj")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(mesh.materials[0].normal_texture.is_none());
        assert!(mesh.materials[0].height_texture.is_some());
    }
}
