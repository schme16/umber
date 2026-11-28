//! An FBX read as the glTF Umber already knows how to keep (see [`crate::gltf_keep`]).
//!
//! FBX has no writer worth leaning on and no structure Umber could patch in place, but its
//! contents (a node tree, skins, animation curves) are the same things a glTF holds. So an FBX
//! is opened by writing out the glTF it describes, in memory: nodes with their local
//! transforms, a mesh per node, skins with their weights and bind matrices, and each take
//! baked to translation, rotation and scale keys. Everything after that (the flat triangle
//! list to paint, the kept source, Export to Godot, the FBX export) is the code glTF models
//! already go through, so an FBX-sourced model can't drift from a glTF-sourced one.
//!
//! The space is Godot's and glTF's (metres, Y up, right handed), which ufbx converts to.
//! A skinned mesh sits at the top of the scene with its vertices where the skeleton's bind pose
//! puts them, and each joint's inverse bind matrix is the inverse of its bind pose in the world;
//! glTF reads a skinned mesh no other way, and it is how Blender and Godot write them too.

use std::collections::HashMap;

use anyhow::{Result, bail};
use glam::{Mat3, Mat4, Quat, Vec3};
use serde_json::{Value, json};

use crate::fbx::srgb_to_linear;

/// Which FBX material a glTF material stands for (`None` for faces that have none, named for
/// the first node that used them), so the caller can read the real material back out.
pub struct MaterialSlot {
    pub element_id: Option<u32>,
    pub name: String,
}

/// The glTF an FBX describes, as its JSON and one binary buffer.
pub struct Converted {
    pub json: Value,
    pub bin: Vec<u8>,
    pub materials: Vec<MaterialSlot>,
}

const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const FLOAT: u32 = 5126;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;

fn mat(m: &ufbx::Matrix) -> Mat4 {
    Mat4::from_cols_array(&[
        m.m00 as f32, m.m10 as f32, m.m20 as f32, 0.0,
        m.m01 as f32, m.m11 as f32, m.m21 as f32, 0.0,
        m.m02 as f32, m.m12 as f32, m.m22 as f32, 0.0,
        m.m03 as f32, m.m13 as f32, m.m23 as f32, 1.0,
    ])
}

fn vec3(v: &ufbx::Vec3) -> Vec3 {
    Vec3::new(v.x as f32, v.y as f32, v.z as f32)
}

fn quat(q: &ufbx::Quat) -> Quat {
    Quat::from_xyzw(q.x as f32, q.y as f32, q.z as f32, q.w as f32).normalize()
}

/// Accessors and the views behind them, growing one binary buffer.
#[derive(Default)]
struct Data {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Data {
    fn add(&mut self, bytes: &[u8], ctype: u32, count: usize, kind: &str, target: Option<u32>, bounds: Option<([f32; 3], [f32; 3])>, input_range: Option<(f32, f32)>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut view = json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        self.bin.extend_from_slice(bytes);
        self.views.push(view);
        let mut a = json!({ "bufferView": self.views.len() - 1, "componentType": ctype, "count": count, "type": kind });
        if let Some((lo, hi)) = bounds {
            a["min"] = json!(lo);
            a["max"] = json!(hi);
        }
        if let Some((lo, hi)) = input_range {
            a["min"] = json!([lo]);
            a["max"] = json!([hi]);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    fn floats(&mut self, v: &[f32], count: usize, kind: &str, target: Option<u32>) -> usize {
        self.add(bytemuck::cast_slice(v), FLOAT, count, kind, target, None, None)
    }
}

/// A primitive's worth of one mesh: the faces of one material, welded.
struct Prim {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    uv: Option<Vec<[f32; 2]>>,
    uv1: Option<Vec<[f32; 2]>>,
    colour: Option<Vec<[f32; 4]>>,
    /// Up to eight a vertex: glTF holds them four to a set (JOINTS_0 and JOINTS_1).
    joints: Option<Vec<[u16; 8]>>,
    weights: Option<Vec<[f32; 8]>>,
    /// Per shape key, where each vertex moves to (position, then normal when the file has one).
    morphs: Vec<(Vec<[f32; 3]>, Option<Vec<[f32; 3]>>)>,
    idx: Vec<u32>,
    material: usize,
}

/// A shape key of a mesh: the offsets it has by vertex, and what it is called. A channel with
/// in-between shapes has one of these for each (a glTF has no in-betweens, so each is a key of its own).
struct Shape<'a> {
    shape: &'a ufbx::BlendShape,
    /// The shape's offset for each vertex of the mesh, where it has one.
    at: HashMap<u32, usize>,
    name: String,
}

/// A blend channel of a mesh as the glTF weighs it: which one it is, where it rests, and the
/// weights at which its shapes are at full strength (one for most, more with in-between shapes).
#[derive(Clone)]
struct Channel {
    element_id: u32,
    full: Vec<f32>,
    rest: f32,
}

/// The shape keys of a mesh, in the order its blend deformers list them, and the channels they belong to.
fn shapes_of(mesh: &ufbx::Mesh) -> (Vec<Shape<'_>>, Vec<Channel>) {
    let (mut out, mut channels) = (Vec::new(), Vec::new());
    for deformer in mesh.blend_deformers.iter() {
        for channel in deformer.channels.iter() {
            // The keyframes run from the weakest shape to the full one; a channel with none has its one shape.
            let mut keys: Vec<(f32, &ufbx::BlendShape)> = channel.keyframes.iter().map(|k| (k.target_weight as f32, &*k.shape)).collect();
            if keys.is_empty() {
                let Some(shape) = channel.target_shape.as_ref() else { continue };
                keys.push((1.0, &**shape));
            }
            keys.sort_by(|a, b| a.0.total_cmp(&b.0));
            let name = channel.element.name.to_string();
            let strongest = keys.iter().map(|k| k.0.abs()).fold(0.0, f32::max);
            let mut full = Vec::new();
            for (at_weight, shape) in keys {
                let at = shape.offset_vertices.iter().enumerate().map(|(i, &v)| (v, i)).collect();
                let label = if at_weight.abs() >= strongest { name.clone() } else { format!("{name}_{}", (at_weight * 100.0).round() as i32) };
                out.push(Shape { shape, at, name: label });
                full.push(at_weight);
            }
            channels.push(Channel { element_id: channel.element.element_id, rest: channel.weight as f32, full });
        }
    }
    (out, channels)
}

/// How much of each of a channel's shapes a weight of the channel asks for: between two in-between
/// shapes a mix of the two (of nothing and the first, below that), and past the last it goes on
/// the same way, as FBX has it.
fn blend(full: &[f32], at_weight: f32) -> Vec<f32> {
    let mut out = vec![0.0; full.len()];
    let sign = if at_weight < 0.0 { -1.0 } else { 1.0 };
    let mut side: Vec<usize> = (0..full.len()).filter(|&i| full[i] * sign > 0.0).collect();
    side.sort_by(|&a, &b| (full[a] * sign).total_cmp(&(full[b] * sign)));
    if side.is_empty() {
        // Nothing lies this way: the shape nearest nothing goes on through it, as FBX has it.
        if let Some(i) = (0..full.len()).filter(|&i| full[i] != 0.0).min_by(|&a, &b| full[a].abs().total_cmp(&full[b].abs())) {
            out[i] = at_weight / full[i];
        }
        return out;
    }
    let mag = at_weight * sign;
    let mut prev: Option<usize> = None;
    for (n, &i) in side.iter().enumerate() {
        let to = full[i] * sign;
        if mag <= to || n + 1 == side.len() {
            let from = prev.map_or(0.0, |p| full[p] * sign);
            let f = if to > from { (mag - from) / (to - from) } else { 0.0 };
            out[i] = f;
            if let Some(p) = prev {
                out[p] = 1.0 - f;
            }
            break;
        }
        prev = Some(i);
    }
    out
}

/// A skin shared by every mesh whose bones overlap: one skeleton, so Godot builds one `Skeleton3D`.
struct Group {
    bones: Vec<u32>,
}

pub fn convert(scene: &ufbx::Scene) -> Result<Converted> {
    if scene.root_node.element.typed_id != 0 || !scene.root_node.is_root {
        bail!("the scene's root isn't its first node");
    }
    let nodes = &scene.nodes;
    let gi = |typed: u32| typed as usize - 1;
    let mut data = Data::default();

    // The nodes, with their local transforms.
    let mut out_nodes: Vec<Value> = Vec::new();
    for node in nodes.iter().skip(1) {
        let t = &node.local_transform;
        let mut n = json!({ "name": node.element.name.to_string() });
        let (tr, ro, sc) = (vec3(&t.translation), quat(&t.rotation), vec3(&t.scale));
        if tr != Vec3::ZERO {
            n["translation"] = json!(tr.to_array());
        }
        if !ro.abs_diff_eq(Quat::IDENTITY, 1e-7) {
            n["rotation"] = json!(ro.to_array());
        }
        if sc != Vec3::ONE {
            n["scale"] = json!(sc.to_array());
        }
        let kids: Vec<usize> = node.children.iter().map(|c| gi(c.element.typed_id)).collect();
        if !kids.is_empty() {
            n["children"] = json!(kids);
        }
        out_nodes.push(n);
    }
    let mut scene_roots: Vec<usize> = scene.root_node.children.iter().map(|c| gi(c.element.typed_id)).collect();
    let root_t = &scene.root_node.local_transform;
    if vec3(&root_t.translation) != Vec3::ZERO || !quat(&root_t.rotation).abs_diff_eq(Quat::IDENTITY, 1e-6) || vec3(&root_t.scale) != Vec3::ONE {
        // A conversion left on the root: hang everything under a node that carries it.
        let mut n = json!({ "name": "Root", "children": scene_roots });
        n["translation"] = json!(vec3(&root_t.translation).to_array());
        n["rotation"] = json!(quat(&root_t.rotation).to_array());
        n["scale"] = json!(vec3(&root_t.scale).to_array());
        out_nodes.push(n);
        scene_roots = vec![out_nodes.len() - 1];
    }

    // Which bones skin which meshes, merged into skeletons where they share a bone.
    let mut groups: Vec<Group> = Vec::new();
    let mut bind: HashMap<u32, Mat4> = HashMap::new();
    fn skinned(node: &ufbx::Node) -> Option<&ufbx::Ref<ufbx::SkinDeformer>> {
        node.mesh.as_ref()?.skin_deformers.iter().find(|d| d.clusters.iter().any(|c| c.bone_node.is_some()))
    }
    for node in nodes.iter().filter(|n| n.visible) {
        let Some(deformer) = skinned(node) else { continue };
        let bones: Vec<u32> = deformer.clusters.iter().filter_map(|c| c.bone_node.as_ref().map(|b| b.element.typed_id)).collect();
        for c in deformer.clusters.iter() {
            if let Some(b) = &c.bone_node {
                bind.entry(b.element.typed_id).or_insert_with(|| mat(&c.bind_to_world));
            }
        }
        let hits: Vec<usize> = (0..groups.len()).filter(|&g| groups[g].bones.iter().any(|b| bones.contains(b))).collect();
        let mut merged = match hits.first() {
            Some(&first) => groups.remove(first).bones,
            None => Vec::new(),
        };
        // Later hits shift down by one for each earlier removal.
        for (k, &h) in hits.iter().enumerate().skip(1) {
            let extra = groups.remove(h - k).bones;
            for b in extra {
                if !merged.contains(&b) {
                    merged.push(b);
                }
            }
        }
        for b in bones {
            if !merged.contains(&b) {
                merged.push(b);
            }
        }
        groups.push(Group { bones: merged });
    }
    let group_of = |bone: u32| groups.iter().position(|g| g.bones.contains(&bone));

    // Materials, shared by element.
    let mut slots: Vec<MaterialSlot> = Vec::new();
    let mut slot_ids: HashMap<Option<u32>, usize> = HashMap::new();
    let mut slot_for = |material: Option<&ufbx::Material>, node: &ufbx::Node| -> usize {
        let key = material.map(|m| m.element.element_id);
        *slot_ids.entry(key).or_insert_with(|| {
            slots.push(MaterialSlot { element_id: key, name: material.map(|m| m.element.name.to_string()).unwrap_or_else(|| node.element.name.to_string()) });
            slots.len() - 1
        })
    };

    // The meshes.
    let mut meshes: Vec<Value> = Vec::new();
    let mut shared: HashMap<Vec<u32>, usize> = HashMap::new();
    let mut tri = Vec::new();
    // The nodes with shape keys, and the blend channels (by element) behind each key.
    let mut morph_nodes: Vec<(usize, Vec<Channel>)> = Vec::new();
    let mut morphs_of_mesh: HashMap<usize, Vec<Channel>> = HashMap::new();
    for node in nodes.iter().filter(|n| n.visible) {
        let Some(fmesh) = &node.mesh else { continue };
        if fmesh.num_triangles == 0 {
            continue;
        }
        let deformer = skinned(node);
        // Where this node's vertices are written: the bind pose's world for a skinned mesh,
        // the node's own space for any other.
        let xf: Mat4 = match &deformer {
            Some(d) => {
                let c = d.clusters.iter().find(|c| c.bone_node.is_some()).expect("a cluster with a bone");
                mat(&c.bind_to_world) * mat(&c.geometry_to_bone)
            }
            None => mat(&node.geometry_to_node),
        };
        // A rigid mesh node's materials can differ from its mesh's, as instances do.
        let material_of = |i: u32| node.materials.get(i as usize).or_else(|| fmesh.materials.get(i as usize)).map(|m| &**m);
        let mut key: Vec<u32> = vec![fmesh.element.element_id];
        key.extend(fmesh.material_parts.iter().map(|p| material_of(p.index).map_or(u32::MAX, |m| m.element.element_id)));
        key.extend(xf.to_cols_array().iter().map(|f| f.to_bits()));
        if deformer.is_none() {
            if let Some(&mi) = shared.get(&key) {
                out_nodes[gi(node.element.typed_id)]["mesh"] = json!(mi);
                // Every node drawing a mesh with shape keys is weighed by the file's channels, not just the first.
                if let Some(channels) = morphs_of_mesh.get(&mi) {
                    morph_nodes.push((gi(node.element.typed_id), channels.clone()));
                }
                continue;
            }
        }
        let joint_of: Option<Vec<u16>> = deformer.as_ref().map(|d| {
            d.clusters
                .iter()
                .map(|c| {
                    let g = c.bone_node.as_ref().and_then(|b| group_of(b.element.typed_id).map(|g| (g, b.element.typed_id)));
                    g.and_then(|(g, b)| groups[g].bones.iter().position(|&x| x == b)).unwrap_or(0) as u16
                })
                .collect()
        });
        let normal_mat = Mat3::from_mat4(xf).inverse().transpose();
        let flip = Mat3::from_mat4(xf).determinant() < 0.0;
        let has_uvs = fmesh.vertex_uv.exists;
        let has_uv1 = fmesh.uv_sets.len() > 1 && fmesh.uv_sets[1].vertex_uv.exists;
        let has_colour = fmesh.vertex_color.exists;
        let (shapes, channels) = shapes_of(fmesh);
        let linear = Mat3::from_mat4(xf);
        let mut prims: Vec<Prim> = Vec::new();
        for part in fmesh.material_parts.iter() {
            if part.num_triangles == 0 {
                continue;
            }
            let material = slot_for(material_of(part.index), node);
            let mut welded: HashMap<[u32; 15], u32> = HashMap::new();
            let mut p = Prim {
                pos: Vec::new(),
                nrm: Vec::new(),
                uv: has_uvs.then(Vec::new),
                uv1: has_uv1.then(Vec::new),
                colour: has_colour.then(Vec::new),
                joints: deformer.as_ref().map(|_| Vec::new()),
                weights: deformer.as_ref().map(|_| Vec::new()),
                morphs: shapes.iter().map(|s| (Vec::new(), (!s.shape.normal_offsets.is_empty()).then(Vec::new))).collect(),
                idx: Vec::new(),
                material,
            };
            for &face in part.face_indices.iter() {
                let face = fmesh.faces[face as usize];
                let n = ufbx::triangulate_face_vec(&mut tri, fmesh, face);
                for t in 0..n as usize {
                    let corners = [tri[t * 3], tri[t * 3 + 1], tri[t * 3 + 2]];
                    let corners = if flip { [corners[0], corners[2], corners[1]] } else { corners };
                    for c in corners {
                        let c = c as usize;
                        let pos = xf.transform_point3(vec3(&fmesh.vertex_position[c]));
                        let nrm = if fmesh.vertex_normal.exists { (normal_mat * vec3(&fmesh.vertex_normal[c])).normalize_or_zero() } else { Vec3::ZERO };
                        // FBX puts v = 0 at the bottom; glTF and Umber put it at the top.
                        let uv = if has_uvs {
                            let t = fmesh.vertex_uv[c];
                            [t.x as f32, 1.0 - t.y as f32]
                        } else {
                            [0.0; 2]
                        };
                        let uv1 = if has_uv1 {
                            let t = fmesh.uv_sets[1].vertex_uv[c];
                            [t.x as f32, 1.0 - t.y as f32]
                        } else {
                            [0.0; 2]
                        };
                        // An FBX holds colours sRGB-encoded (Blender writes and reads them so), glTF linear.
                        let colour = if has_colour {
                            let k = fmesh.vertex_color[c];
                            [srgb_to_linear(k.x as f32), srgb_to_linear(k.y as f32), srgb_to_linear(k.z as f32), k.w as f32]
                        } else {
                            [1.0; 4]
                        };
                        let vertex = fmesh.vertex_indices[c];
                        let welded_key = [pos.x, pos.y, pos.z, nrm.x, nrm.y, nrm.z, uv[0], uv[1], uv1[0], uv1[1], colour[0], colour[1], colour[2], colour[3], f32::from_bits(vertex)].map(f32::to_bits);
                        let next = p.pos.len() as u32;
                        let local = *welded.entry(welded_key).or_insert_with(|| {
                            p.pos.push(pos.to_array());
                            p.nrm.push(nrm.to_array());
                            if let Some(u) = &mut p.uv {
                                u.push(uv);
                            }
                            if let Some(u) = &mut p.uv1 {
                                u.push(uv1);
                            }
                            if let Some(k) = &mut p.colour {
                                k.push(colour);
                            }
                            for (shape, (offsets, normals)) in shapes.iter().zip(&mut p.morphs) {
                                let at = shape.at.get(&vertex).copied();
                                let moved = |list: &ufbx::List<ufbx::Vec3>, by: Mat3| at.map_or(Vec3::ZERO, |i| by * vec3(&list[i]));
                                offsets.push(moved(&shape.shape.position_offsets, linear).to_array());
                                if let Some(n) = normals {
                                    n.push(moved(&shape.shape.normal_offsets, normal_mat).to_array());
                                }
                            }
                            if let (Some(d), Some(joint_of), Some(js), Some(ws)) = (&deformer, &joint_of, &mut p.joints, &mut p.weights) {
                                let sv = d.vertices[vertex as usize];
                                let list: Vec<&ufbx::SkinWeight> = d.weights.iter().skip(sv.weight_begin as usize).take(sv.num_weights as usize).collect();
                                let mut top: Vec<(u16, f32)> = list.iter().map(|w| (joint_of[w.cluster_index as usize], w.weight as f32)).collect();
                                top.sort_by(|a, b| b.1.total_cmp(&a.1));
                                // glTF holds eight a vertex (JOINTS_0 and JOINTS_1); Godot reads all eight.
                                top.truncate(8);
                                let sum: f32 = top.iter().map(|w| w.1).sum();
                                let (mut j, mut w) = ([0u16; 8], [0.0f32; 8]);
                                for (k, (joint, weight)) in top.iter().enumerate() {
                                    j[k] = *joint;
                                    w[k] = if sum > 0.0 { weight / sum } else { 0.0 };
                                }
                                if sum <= 0.0 {
                                    w[0] = 1.0;
                                }
                                js.push(j);
                                ws.push(w);
                            }
                            next
                        });
                        p.idx.push(local);
                    }
                }
            }
            if !fmesh.vertex_normal.exists {
                p.nrm = smooth_normals(&p.pos, &p.idx);
            }
            prims.push(p);
        }
        if prims.is_empty() {
            continue;
        }
        let mut jprims = Vec::new();
        for p in &prims {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in &p.pos {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
            let flat = |v: &Vec<[f32; 3]>| -> Vec<f32> { v.iter().flatten().copied().collect() };
            let position = data.add(bytemuck::cast_slice(&flat(&p.pos)), FLOAT, p.pos.len(), "VEC3", Some(ARRAY_BUFFER), Some((lo, hi)), None);
            let normal = data.floats(&flat(&p.nrm), p.nrm.len(), "VEC3", Some(ARRAY_BUFFER));
            let mut attributes = json!({ "POSITION": position, "NORMAL": normal });
            if let Some(uv) = &p.uv {
                let flat: Vec<f32> = uv.iter().flatten().copied().collect();
                attributes["TEXCOORD_0"] = json!(data.floats(&flat, uv.len(), "VEC2", Some(ARRAY_BUFFER)));
            }
            if let Some(uv) = &p.uv1 {
                let flat: Vec<f32> = uv.iter().flatten().copied().collect();
                attributes["TEXCOORD_1"] = json!(data.floats(&flat, uv.len(), "VEC2", Some(ARRAY_BUFFER)));
            }
            if let Some(colour) = &p.colour {
                let flat: Vec<f32> = colour.iter().flatten().copied().collect();
                attributes["COLOR_0"] = json!(data.floats(&flat, colour.len(), "VEC4", Some(ARRAY_BUFFER)));
            }
            if let (Some(j), Some(w)) = (&p.joints, &p.weights) {
                // The first four of each vertex's weights are the biggest; a second set only where one has more.
                let sets = if w.iter().any(|w| w[4..].iter().any(|&x| x > 0.0)) { 2 } else { 1 };
                for set in 0..sets {
                    let flat: Vec<u16> = j.iter().flat_map(|j| j[set * 4..set * 4 + 4].to_vec()).collect();
                    attributes[format!("JOINTS_{set}")] = json!(data.add(bytemuck::cast_slice(&flat), UNSIGNED_SHORT, j.len(), "VEC4", Some(ARRAY_BUFFER), None, None));
                    let flat: Vec<f32> = w.iter().flat_map(|w| w[set * 4..set * 4 + 4].to_vec()).collect();
                    attributes[format!("WEIGHTS_{set}")] = json!(data.floats(&flat, w.len(), "VEC4", Some(ARRAY_BUFFER)));
                }
            }
            let indices = data.add(bytemuck::cast_slice(&p.idx), UNSIGNED_INT, p.idx.len(), "SCALAR", Some(ELEMENT_ARRAY_BUFFER), None, None);
            let mut prim = json!({ "attributes": attributes, "indices": indices, "material": p.material, "mode": 4 });
            if !p.morphs.is_empty() {
                let mut targets = Vec::new();
                for (offsets, normals) in &p.morphs {
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for v in offsets {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v[k]);
                            hi[k] = hi[k].max(v[k]);
                        }
                    }
                    let mut target = json!({ "POSITION": data.add(bytemuck::cast_slice(&flat(offsets)), FLOAT, offsets.len(), "VEC3", Some(ARRAY_BUFFER), Some((lo, hi)), None) });
                    if let Some(n) = normals {
                        target["NORMAL"] = json!(data.floats(&flat(n), n.len(), "VEC3", Some(ARRAY_BUFFER)));
                    }
                    targets.push(target);
                }
                prim["targets"] = Value::Array(targets);
            }
            jprims.push(prim);
        }
        let mut jmesh = json!({ "name": fmesh.element.name.to_string(), "primitives": jprims });
        if !shapes.is_empty() {
            // The shape keys' names and where they rest, as Godot and Blender read them.
            jmesh["weights"] = json!(channels.iter().flat_map(|c| blend(&c.full, c.rest)).collect::<Vec<f32>>());
            jmesh["extras"] = json!({ "targetNames": shapes.iter().map(|s| s.name.clone()).collect::<Vec<String>>() });
            morph_nodes.push((gi(node.element.typed_id), channels.clone()));
        }
        meshes.push(jmesh);
        let mi = meshes.len() - 1;
        if !shapes.is_empty() && deformer.is_none() {
            morphs_of_mesh.insert(mi, channels);
        }
        if deformer.is_some() {
            // Skinned: the node moves to the top, in the world's space (the skin does the moving).
            let me = gi(node.element.typed_id);
            let first_bone = deformer.as_ref().and_then(|d| d.clusters.iter().find_map(|c| c.bone_node.as_ref().map(|b| b.element.typed_id)));
            out_nodes[me]["mesh"] = json!(mi);
            out_nodes[me]["skin"] = json!(first_bone.and_then(group_of).unwrap_or(0));
            if let Some(o) = out_nodes[me].as_object_mut() {
                for k in ["translation", "rotation", "scale"] {
                    o.remove(k);
                }
            }
            match node.parent.as_ref().filter(|p| !p.is_root) {
                Some(p) => {
                    if let Some(kids) = out_nodes[gi(p.element.typed_id)]["children"].as_array_mut() {
                        kids.retain(|k| k.as_u64() != Some(me as u64));
                    }
                }
                None => scene_roots.retain(|&r| r != me),
            }
            scene_roots.push(me);
        } else {
            out_nodes[gi(node.element.typed_id)]["mesh"] = json!(mi);
            shared.insert(key, mi);
        }
    }

    // The skins.
    let mut skins = Vec::new();
    for g in &groups {
        let joints: Vec<usize> = g.bones.iter().map(|&b| gi(b)).collect();
        let ibm: Vec<f32> = g.bones.iter().flat_map(|b| bind.get(b).copied().unwrap_or(Mat4::IDENTITY).inverse().to_cols_array()).collect();
        let accessor = data.floats(&ibm, g.bones.len(), "MAT4", None);
        skins.push(json!({ "joints": joints, "inverseBindMatrices": accessor }));
    }

    // The takes, each baked to keys on the nodes it moves.
    let mut animations = Vec::new();
    for stack in scene.anim_stacks.iter() {
        let opts = ufbx::BakeOpts { trim_start_time: true, resample_rate: 30.0, key_reduction_enabled: true, ..Default::default() };
        let baked = match ufbx::bake_anim(scene, &stack.anim, opts) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("Couldn't bake the take {}: {}", stack.element.name.to_string(), e.description.as_ref() as &str);
                continue;
            }
        };
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        for b in baked.nodes.iter() {
            if b.typed_id == 0 {
                continue;
            }
            let target = gi(b.typed_id);
            let mut channel = |path: &str, times: Vec<f32>, values: Vec<f32>, kind: &str| {
                if times.is_empty() {
                    return;
                }
                let range = (times[0], times[times.len() - 1]);
                let input = data.add(bytemuck::cast_slice(&times), FLOAT, times.len(), "SCALAR", None, None, Some(range));
                let per = match kind {
                    "VEC3" => 3,
                    "VEC4" => 4,
                    _ => 1,
                };
                let output = data.floats(&values, values.len() / per, kind, None);
                samplers.push(json!({ "input": input, "output": output, "interpolation": "LINEAR" }));
                channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": target, "path": path } }));
            };
            if !b.constant_translation {
                channel("translation", b.translation_keys.iter().map(|k| k.time as f32).collect(), b.translation_keys.iter().flat_map(|k| vec3(&k.value).to_array()).collect(), "VEC3");
            }
            if !b.constant_rotation {
                // Neighbouring keys on the same side of the sphere, so no blend takes the long way.
                let mut prev: Option<Quat> = None;
                let rotations: Vec<f32> = b
                    .rotation_keys
                    .iter()
                    .flat_map(|k| {
                        let mut q = quat(&k.value);
                        if prev.is_some_and(|p| p.dot(q) < 0.0) {
                            q = -q;
                        }
                        prev = Some(q);
                        q.to_array()
                    })
                    .collect();
                channel("rotation", b.rotation_keys.iter().map(|k| k.time as f32).collect(), rotations, "VEC4");
            }
            if !b.constant_scale {
                channel("scale", b.scale_keys.iter().map(|k| k.time as f32).collect(), b.scale_keys.iter().flat_map(|k| vec3(&k.value).to_array()).collect(), "VEC3");
            }
        }
        // Shape keys: each blend channel's weight (FBX counts it in percent) as the mesh node's weights.
        for (node, morphs) in &morph_nodes {
            let curves: Vec<Option<&ufbx::BakedProp>> = morphs
                .iter()
                .map(|m| baked.elements.iter().find(|e| e.element_id == m.element_id).and_then(|e| e.props.iter().find(|p| p.name.as_ref() as &str == "DeformPercent")).filter(|p| !p.keys.is_empty()))
                .collect();
            if curves.iter().flatten().all(|c| c.constant_value) {
                continue;
            }
            let mut times: Vec<f64> = curves.iter().flatten().flat_map(|c| c.keys.iter().map(|k| k.time)).collect();
            // A channel with in-between shapes changes which two it mixes where it passes each, so
            // those moments are keys too, or the straight line between two keys would cut the corner.
            for (curve, m) in curves.iter().zip(morphs) {
                let Some(curve) = curve else { continue };
                for pair in curve.keys.windows(2) {
                    let (va, vb) = (pair[0].value.x as f32 / 100.0, pair[1].value.x as f32 / 100.0);
                    for &full in m.full.iter().filter(|_| m.full.len() > 1) {
                        if (va < full && full < vb) || (vb < full && full < va) {
                            times.push(pair[0].time + (pair[1].time - pair[0].time) * ((full - va) / (vb - va)) as f64);
                        }
                    }
                }
            }
            times.sort_by(f64::total_cmp);
            times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            let at = |curve: &ufbx::BakedProp, t: f64| -> f32 {
                let keys: &[ufbx::BakedVec3] = &curve.keys;
                let next = keys.partition_point(|k| k.time <= t);
                let v = if next == 0 {
                    keys[0].value.x
                } else if next == keys.len() {
                    keys[next - 1].value.x
                } else {
                    let (a, b) = (&keys[next - 1], &keys[next]);
                    a.value.x + (b.value.x - a.value.x) * ((t - a.time) / (b.time - a.time).max(1e-9))
                };
                v as f32 / 100.0
            };
            let mut values = Vec::new();
            for &t in &times {
                for (curve, m) in curves.iter().zip(morphs) {
                    values.extend(blend(&m.full, curve.map_or(m.rest, |c| at(c, t))));
                }
            }
            let times: Vec<f32> = times.iter().map(|&t| t as f32).collect();
            let range = (times[0], times[times.len() - 1]);
            let input = data.add(bytemuck::cast_slice(&times), FLOAT, times.len(), "SCALAR", None, None, Some(range));
            let output = data.floats(&values, values.len(), "SCALAR", None);
            samplers.push(json!({ "input": input, "output": output, "interpolation": "LINEAR" }));
            channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": node, "path": "weights" } }));
        }
        if !channels.is_empty() {
            animations.push(json!({ "name": stack.element.name.to_string(), "samplers": samplers, "channels": channels }));
        }
    }

    let materials: Vec<Value> = slots.iter().map(|s| json!({ "name": s.name })).collect();
    while !data.bin.len().is_multiple_of(4) {
        data.bin.push(0);
    }
    let mut doc = json!({
        "asset": { "version": "2.0", "generator": "Umber (read from an FBX)" },
        "scene": 0,
        "scenes": [{ "nodes": scene_roots }],
        "nodes": out_nodes,
        "buffers": [{ "byteLength": data.bin.len() }],
        "bufferViews": data.views,
        "accessors": data.accessors,
    });
    if !meshes.is_empty() {
        doc["meshes"] = Value::Array(meshes);
        doc["materials"] = Value::Array(materials);
    }
    if !skins.is_empty() {
        doc["skins"] = Value::Array(skins);
    }
    if !animations.is_empty() {
        doc["animations"] = Value::Array(animations);
    }
    Ok(Converted { json: doc, bin: data.bin, materials: slots })
}

/// Normals smoothed over the faces that meet at each vertex, for a mesh the file gave none.
fn smooth_normals(pos: &[[f32; 3]], idx: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![Vec3::ZERO; pos.len()];
    for t in idx.chunks_exact(3) {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let n = (Vec3::from(pos[b]) - Vec3::from(pos[a])).cross(Vec3::from(pos[c]) - Vec3::from(pos[a]));
        acc[a] += n;
        acc[b] += n;
        acc[c] += n;
    }
    acc.into_iter().map(|n| n.normalize_or(Vec3::Y).to_array()).collect()
}


#[cfg(test)]
mod tests {
    use crate::fbx::MaterialMaps;
    use crate::gltf_keep::tests::{temp, write_rigged_quad};
    use crate::mesh::load;

    fn reread(dir: &std::path::Path) -> (crate::mesh::Mesh, gltf::Document, Vec<u8>) {
        write_rigged_quad(dir);
        reread_written(dir)
    }

    /// The quad already written in `dir`, out to an FBX and back.
    fn reread_written(dir: &std::path::Path) -> (crate::mesh::Mesh, gltf::Document, Vec<u8>) {
        let mesh = load(&dir.join("rig.gltf")).unwrap();
        let path = dir.join("rig.fbx");
        let note = crate::fbx::write(&path, &mesh, "rig", &vec![MaterialMaps::default(); mesh.materials.len()]).unwrap();
        assert_eq!(note, None, "a rigged model keeps its rig in an FBX");
        let again = load(&path).unwrap();
        let source = again.source.clone().expect("an FBX is opened as a glTF it can keep");
        let glb = source.to_glb();
        let doc = gltf::Gltf::from_slice_without_validation(&glb).unwrap().document;
        (again, doc, source.bin.clone())
    }

    /// The rig goes out to an FBX and comes back: skeleton, skin weights, animation and node tree.
    #[test]
    fn a_rigged_model_leaves_as_a_rigged_fbx() {
        let dir = temp("fbx-rig");
        let (again, doc, bin) = reread(&dir);
        let name = |n: gltf::Node| n.name().unwrap_or("").to_owned();
        let names: Vec<String> = doc.nodes().map(name).collect();
        for want in ["Body", "Hip", "Knee"] {
            assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
        }
        let knee = doc.nodes().find(|n| n.name() == Some("Knee")).unwrap();
        let hip = doc.nodes().find(|n| n.name() == Some("Hip")).unwrap();
        assert!(hip.children().any(|c| c.index() == knee.index()), "Knee still hangs under Hip");
        assert_eq!(knee.transform().decomposed().0, [0.0, 1.0, 0.0], "where Knee rests");
        let skin = doc.skins().next().expect("the skin");
        let joints: Vec<String> = skin.joints().map(name).collect();
        assert_eq!(joints.len(), 2);
        assert!(joints.contains(&"Hip".to_owned()) && joints.contains(&"Knee".to_owned()));
        // The painted-over mesh is still a skinned one, its weights following the vertices.
        let body = doc.nodes().find(|n| n.skin().is_some()).expect("the skinned mesh node");
        let prim = body.mesh().unwrap().primitives().next().unwrap();
        let r = prim.reader(|_| Some(&bin[..]));
        let joints_of = r.read_joints(0).expect("joints").into_u16().collect::<Vec<_>>();
        let weights: Vec<[f32; 4]> = r.read_weights(0).expect("weights").into_f32().collect();
        assert_eq!(weights.len(), 4);
        for w in &weights {
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-4, "weights sum to one: {w:?}");
        }
        // Vertex 1 was shared half and half by the two joints.
        let half = weights.iter().position(|w| (w[0] - 0.5).abs() < 1e-4 && (w[1] - 0.5).abs() < 1e-4).expect("a half and half vertex");
        let mut pair = [joints_of[half][0], joints_of[half][1]];
        pair.sort();
        assert_eq!(pair, [0, 1]);
        // The take, with Knee's slide up.
        assert_eq!(doc.animations().count(), 1);
        let anim = doc.animations().next().unwrap();
        let slide = anim.channels().find(|c| c.target().node().index() == knee.index() && c.target().property() == gltf::animation::Property::Translation).expect("Knee moves");
        let out: Vec<f32> = match slide.reader(|_| Some(&bin[..])).read_outputs().unwrap() {
            gltf::animation::util::ReadOutputs::Translations(t) => t.flatten().collect(),
            _ => unreachable!(),
        };
        assert!(out.len() >= 6);
        assert!(out[..3].iter().all(|v| v.abs() < 1e-4), "starts where it rested minus nothing: {out:?}");
        assert!((out[out.len() - 2] - 1.0).abs() < 1e-4, "ends one up: {out:?}");
        assert_eq!(again.parts.len(), 1, "one mesh to paint");
        assert_eq!(again.indices.len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What a joint's inverse bind matrix says survives the FBX: the cluster holds it the way
    /// Blender, ufbx and Godot read it, so a model written by Umber doesn't come out twisted.
    #[test]
    fn a_joints_bind_pose_survives_an_fbx() {
        let dir = temp("fbx-bind");
        let path = write_rigged_quad(&dir);
        // Knee rests a metre up, so binding it there makes its inverse bind matrix a metre down.
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let ibm = doc["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize;
        let at = doc["bufferViews"][doc["accessors"][ibm]["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
        let mut bin = std::fs::read(dir.join("rig.bin")).unwrap();
        let down = glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.0, 0.0)).to_cols_array();
        for (k, f) in down.iter().enumerate() {
            bin[at + 64 + k * 4..at + 64 + k * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
        std::fs::write(dir.join("rig.bin"), bin).unwrap();
        let (_, doc, bin) = reread_written(&dir);
        let skin = doc.skins().next().unwrap();
        let binds: Vec<glam::Mat4> = skin.reader(|_| Some(&bin[..])).read_inverse_bind_matrices().unwrap().map(|m| glam::Mat4::from_cols_array_2d(&m)).collect();
        for (joint, bind) in skin.joints().zip(binds) {
            let want = if joint.name() == Some("Knee") { glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.0, 0.0)) } else { glam::Mat4::IDENTITY };
            assert!(bind.abs_diff_eq(want, 1e-4), "{:?}: {bind:?}", joint.name());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An FBX opens as a model whose export goes back out as a glTF with the rig (Godot's way in).
    #[test]
    fn an_fbx_rig_survives_export_to_godot() {
        let dir = temp("fbx-godot");
        let (again, _, _) = reread(&dir);
        let maps = crate::gltf_keep::tests::flat_maps(&again);
        let (path, note) = crate::export::write_glb_noted(&dir.join("out"), "rig", &again, &maps).unwrap();
        assert_eq!(note, None);
        let (doc, _, _) = gltf::import(&path).unwrap();
        assert_eq!((doc.skins().count(), doc.animations().count()), (1, 1));
        assert!(doc.nodes().any(|n| n.name() == Some("Knee")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An edit that puts the triangles out of step with the file leaves as a static FBX, and says why.
    #[test]
    fn an_fbx_that_cannot_keep_its_rig_says_so() {
        let dir = temp("fbx-static");
        let mut mesh = load(&write_rigged_quad(&dir)).unwrap();
        mesh.vertices[0].pos[0] += 5.0;
        let path = dir.join("static.fbx");
        let note = crate::fbx::write(&path, &mesh, "rig", &vec![MaterialMaps::default(); mesh.materials.len()]).unwrap();
        let note = note.expect("a note");
        assert!(note.contains("static mesh") && note.contains("skeleton"), "{note}");
        let again = load(&path).unwrap();
        assert!(again.source.as_ref().is_none_or(|s| s.lost.is_none()), "and the file is a plain mesh");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Adds an accessor holding `bytes` to the glTF written in `dir` (the quad's), and says which.
    fn add_accessor(dir: &std::path::Path, bytes: &[u8], ctype: u32, count: usize, kind: &str, edit: impl FnOnce(&mut serde_json::Value, usize)) {
        let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("rig.gltf")).unwrap()).unwrap();
        let mut bin = std::fs::read(dir.join("rig.bin")).unwrap();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let view = doc["bufferViews"].as_array().unwrap().len();
        doc["bufferViews"].as_array_mut().unwrap().push(serde_json::json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
        bin.extend_from_slice(bytes);
        let accessor = doc["accessors"].as_array().unwrap().len();
        doc["accessors"].as_array_mut().unwrap().push(serde_json::json!({ "bufferView": view, "componentType": ctype, "count": count, "type": kind }));
        edit(&mut doc, accessor);
        doc["buffers"][0]["byteLength"] = serde_json::json!(bin.len());
        std::fs::write(dir.join("rig.bin"), bin).unwrap();
        std::fs::write(dir.join("rig.gltf"), doc.to_string()).unwrap();
    }

    fn f32s(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// Shape keys, vertex colours and a second UV set go out to an FBX and come back as the glTF
    /// a model of that kind holds, and from there out to Godot.
    #[test]
    fn shape_keys_colours_and_a_second_uv_set_survive_an_fbx() {
        let dir = temp("fbx-extras");
        write_rigged_quad(&dir);
        // A second key (named), and the first named, with the mesh's keys resting half way.
        add_accessor(&dir, &f32s(&[0.0, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.0]), 5126, 4, "VEC3", |doc, a| {
            doc["meshes"][0]["primitives"][0]["targets"].as_array_mut().unwrap().push(serde_json::json!({ "POSITION": a }));
            doc["meshes"][0]["weights"] = serde_json::json!([0.0, 0.5]);
            doc["meshes"][0]["extras"] = serde_json::json!({ "targetNames": ["Smile", "Squash"] });
        });
        let (again, doc, bin) = reread_written(&dir);
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|_| Some(&bin[..]));
        let positions: Vec<[f32; 3]> = r.read_positions().unwrap().collect();
        assert_eq!(positions.len(), 4);
        let at = |p: [f32; 3]| positions.iter().position(|q| (0..3).all(|k| (q[k] - p[k]).abs() < 1e-5)).expect("the corner");
        // The second UV set.
        let uv1: Vec<[f32; 2]> = r.read_tex_coords(1).expect("TEXCOORD_1").into_f32().collect();
        assert_eq!(uv1[at([1.0, 0.0, 0.0])], [0.75, 0.25]);
        assert_eq!(uv1[at([0.0, 1.0, 0.0])], [0.25, 0.75]);
        // Vertex colours: red, green and blue corners as the file gave them.
        let colours: Vec<[f32; 4]> = r.read_colors(0).expect("COLOR_0").into_rgba_f32().collect();
        assert!((colours[at([0.0, 0.0, 0.0])][0] - 1.0).abs() < 1e-3 && colours[at([0.0, 0.0, 0.0])][1] < 1e-3, "red at the origin: {colours:?}");
        assert!((colours[at([1.0, 0.0, 0.0])][1] - 1.0).abs() < 1e-3, "green next to it");
        assert!((colours[at([1.0, 1.0, 0.0])][2] - 1.0).abs() < 1e-3, "blue after that");
        // The shape keys, with their names and where they rest.
        let moves: Vec<Vec<[f32; 3]>> = r.read_morph_targets().map(|(p, _, _)| p.unwrap().collect()).collect();
        assert_eq!(moves.len(), 2, "both keys");
        assert_eq!(moves[0][at([0.0, 1.0, 0.0])], [0.0, 0.0, 1.0], "Smile moves the corner a metre out");
        assert_eq!(moves[1][at([1.0, 1.0, 0.0])], [0.0, 0.5, 0.0], "Squash lifts it");
        assert_eq!(doc.meshes().next().unwrap().weights(), Some(&[0.0f32, 0.5][..]));
        let json = again.source.as_ref().unwrap().json.clone();
        assert_eq!(json["meshes"][0]["extras"]["targetNames"], serde_json::json!(["Smile", "Squash"]));
        // And on to Godot, where the keys and colours are still there.
        let maps = crate::gltf_keep::tests::flat_maps(&again);
        let (path, note) = crate::export::write_glb_noted(&dir.join("out"), "rig", &again, &maps).unwrap();
        assert_eq!(note, None);
        let (doc, buffers, _) = gltf::import(&path).unwrap();
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|b| Some(&buffers[b.index()]));
        assert_eq!(r.read_morph_targets().count(), 2);
        assert!(r.read_colors(0).is_some() && r.read_tex_coords(1).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A vertex with six bones keeps all six (JOINTS_1 and WEIGHTS_1) through the FBX, not the top four.
    #[test]
    fn six_weights_a_vertex_are_kept_through_an_fbx() {
        let dir = temp("fbx-six");
        write_rigged_quad(&dir);
        // Four more joints under Hip; the skin names six, all at rest.
        let ident: Vec<f32> = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0].repeat(6);
        add_accessor(&dir, &f32s(&ident), 5126, 6, "MAT4", |doc, a| {
            for name in ["Hip2", "Hip3", "Hip4", "Hip5"] {
                doc["nodes"].as_array_mut().unwrap().push(serde_json::json!({ "name": name }));
            }
            doc["nodes"][1]["children"] = serde_json::json!([2, 3, 4, 5, 6]);
            doc["skins"][0] = serde_json::json!({ "joints": [1, 2, 3, 4, 5, 6], "inverseBindMatrices": a });
        });
        // Vertex 1 is shared by all six, a bit different each; the others hold to one or two.
        let first = [[0u8, 0, 0, 0], [0, 1, 2, 3], [0, 0, 0, 0], [1, 1, 0, 0]].concat();
        add_accessor(&dir, &first, 5121, 4, "VEC4", |doc, a| doc["meshes"][0]["primitives"][0]["attributes"]["JOINTS_0"] = serde_json::json!(a));
        let w0 = [1.0, 0.0, 0.0, 0.0, 0.3, 0.2, 0.1, 0.05, 1.0, 0.0, 0.0, 0.0, 0.25, 0.75, 0.0, 0.0];
        add_accessor(&dir, &f32s(&w0), 5126, 4, "VEC4", |doc, a| doc["meshes"][0]["primitives"][0]["attributes"]["WEIGHTS_0"] = serde_json::json!(a));
        let second = [[0u8, 0, 0, 0], [4, 5, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]].concat();
        add_accessor(&dir, &second, 5121, 4, "VEC4", |doc, a| doc["meshes"][0]["primitives"][0]["attributes"]["JOINTS_1"] = serde_json::json!(a));
        let w1 = [0.0, 0.0, 0.0, 0.0, 0.25, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        add_accessor(&dir, &f32s(&w1), 5126, 4, "VEC4", |doc, a| doc["meshes"][0]["primitives"][0]["attributes"]["WEIGHTS_1"] = serde_json::json!(a));
        let (again, doc, bin) = reread_written(&dir);
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|_| Some(&bin[..]));
        let positions: Vec<[f32; 3]> = r.read_positions().unwrap().collect();
        let v = positions.iter().position(|p| *p == [1.0, 0.0, 0.0]).unwrap();
        let (j0, j1): (Vec<[u16; 4]>, Vec<[u16; 4]>) = (r.read_joints(0).unwrap().into_u16().collect(), r.read_joints(1).expect("JOINTS_1").into_u16().collect());
        let (w0, w1): (Vec<[f32; 4]>, Vec<[f32; 4]>) = (r.read_weights(0).unwrap().into_f32().collect(), r.read_weights(1).expect("WEIGHTS_1").into_f32().collect());
        // Each joint with its weight, by the FBX's own order of the six joints (matched by name below).
        let skin = doc.skins().next().unwrap();
        let names: Vec<String> = skin.joints().map(|j| j.name().unwrap_or("").to_owned()).collect();
        let mut got: Vec<(String, f32)> = (0..4).map(|k| (names[j0[v][k] as usize].clone(), w0[v][k])).chain((0..4).map(|k| (names[j1[v][k] as usize].clone(), w1[v][k]))).filter(|g| g.1 > 0.0).collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        let want = [("Hip", 0.25), ("Hip2", 0.2), ("Hip3", 0.1), ("Hip4", 0.05), ("Hip5", 0.2), ("Knee", 0.2)];
        // The weights (1.0 in all, as written: .25 .2 .3 .2 .1 .05 is 1.1 before it is divided by its sum).
        let total: f32 = 0.3 + 0.2 + 0.1 + 0.05 + 0.25 + 0.2;
        let _ = want;
        assert_eq!(got.len(), 6, "all six bones: {got:?}");
        let by = |n: &str| got.iter().find(|g| g.0 == n).unwrap().1;
        // File order of the skin was Hip, Knee, Hip2 .. Hip5, so slots 0 to 5 are those.
        assert!((by("Hip") - 0.3 / total).abs() < 1e-3 && (by("Knee") - 0.2 / total).abs() < 1e-3 && (by("Hip2") - 0.1 / total).abs() < 1e-3);
        assert!((by("Hip3") - 0.05 / total).abs() < 1e-3 && (by("Hip4") - 0.25 / total).abs() < 1e-3 && (by("Hip5") - 0.2 / total).abs() < 1e-3);
        // And out to Godot with both sets.
        let maps = crate::gltf_keep::tests::flat_maps(&again);
        let (path, _) = crate::export::write_glb_noted(&dir.join("out"), "rig", &again, &maps).unwrap();
        let (doc, buffers, _) = gltf::import(&path).unwrap();
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|b| Some(&buffers[b.index()]));
        assert!(r.read_joints(1).is_some() && r.read_weights(1).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Step and cubic curves keep how they go from key to key in the FBX (the keys' own flags and
    /// slopes), and a shape key's weight is animated as a blend channel.
    #[test]
    fn step_and_cubic_curves_keep_their_interpolation_in_an_fbx() {
        let dir = temp("fbx-curves");
        write_rigged_quad(&dir);
        // Body (node 0) steps up at the second key; Hip (node 1) eases with a cubic spline whose first
        // key leaves at 3 a second; the shape key rises from 0 to 1.
        add_accessor(&dir, &f32s(&[0.0, 0.0, 0.0, 0.0, 2.0, 0.0]), 5126, 2, "VEC3", |doc, a| {
            let times = doc["animations"][0]["samplers"][0]["input"].clone();
            doc["animations"][0]["samplers"].as_array_mut().unwrap().push(serde_json::json!({ "input": times, "output": a, "interpolation": "STEP" }));
        });
        let cubic = [0.0, 0.0, 0.0, /**/ 0.0, 0.0, 0.0, /**/ 0.0, 3.0, 0.0, /**/ 0.0, 3.0, 0.0, /**/ 0.0, 1.0, 0.0, /**/ 0.0, 0.0, 0.0];
        add_accessor(&dir, &f32s(&cubic), 5126, 6, "VEC3", |doc, a| {
            let times = doc["animations"][0]["samplers"][0]["input"].clone();
            doc["animations"][0]["samplers"].as_array_mut().unwrap().push(serde_json::json!({ "input": times, "output": a, "interpolation": "CUBICSPLINE" }));
        });
        add_accessor(&dir, &f32s(&[0.0, 1.0]), 5126, 2, "SCALAR", |doc, a| {
            let times = doc["animations"][0]["samplers"][0]["input"].clone();
            doc["animations"][0]["samplers"].as_array_mut().unwrap().push(serde_json::json!({ "input": times, "output": a, "interpolation": "LINEAR" }));
            let channels = doc["animations"][0]["channels"].as_array_mut().unwrap();
            channels.push(serde_json::json!({ "sampler": 1, "target": { "node": 0, "path": "translation" } }));
            channels.push(serde_json::json!({ "sampler": 2, "target": { "node": 1, "path": "translation" } }));
            channels.push(serde_json::json!({ "sampler": 3, "target": { "node": 0, "path": "weights" } }));
        });
        let mesh = load(&dir.join("rig.gltf")).unwrap();
        let path = dir.join("rig.fbx");
        assert_eq!(crate::fbx::write(&path, &mesh, "rig", &vec![MaterialMaps::default(); mesh.materials.len()]).unwrap(), None);
        // What the file says, read with ufbx as it is (no baking): each curve's first key's way on, its values, and its slope.
        let scene = ufbx::load_file(&path.to_string_lossy(), crate::mesh::fbx_options(true)).unwrap();
        let curves: Vec<(ufbx::Interpolation, Vec<f32>, f32)> = scene
            .anim_curves
            .iter()
            .map(|c| (c.keyframes[0].interpolation, c.keyframes.iter().map(|k| k.value as f32).collect(), c.keyframes[0].right.dy / c.keyframes[0].right.dx.max(1e-9)))
            .collect();
        let find = |way: ufbx::Interpolation, values: &[f32]| curves.iter().find(|c| c.0 == way && c.1.iter().zip(values).all(|(a, b)| (a - b).abs() < 1e-4) && c.1.len() == values.len());
        assert!(find(ufbx::Interpolation::ConstantPrev, &[0.0, 2.0]).is_some(), "Body's step holds: {curves:?}");
        let cubic = find(ufbx::Interpolation::Cubic, &[0.0, 1.0]).unwrap_or_else(|| panic!("Hip's cubic spline: {curves:?}"));
        assert!((cubic.2 - 3.0).abs() < 1e-3, "and leaves at 3 a second: {}", cubic.2);
        assert!(find(ufbx::Interpolation::Linear, &[0.0, 1.0]).is_some(), "Knee's stays linear");
        assert!(find(ufbx::Interpolation::Linear, &[0.0, 100.0]).is_some(), "the shape key's weight, in percent");
        // The shape key's channel exists and the file opens with it moving.
        assert_eq!(scene.blend_channels.len(), 1);
        let again = load(&path).unwrap();
        let json = &again.source.as_ref().unwrap().json;
        let weights = json["animations"][0]["channels"].as_array().unwrap().iter().filter(|c| c["target"]["path"] == "weights").count();
        assert_eq!(weights, 1, "a weights channel comes back");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An ASCII FBX (Y up, metres) of `objects` and `connections`, for what Blender can't make.
    fn ascii_fbx(objects: &str, connections: &str) -> String {
        format!(
            "; FBX 7.4.0 project file\nFBXHeaderExtension:  {{\n\tFBXHeaderVersion: 1003\n\tFBXVersion: 7400\n}}\nGlobalSettings:  {{\n\tVersion: 1000\n\tProperties70:  {{\n\t\tP: \"UpAxis\", \"int\", \"Integer\", \"\",1\n\t\tP: \"UpAxisSign\", \"int\", \"Integer\", \"\",1\n\t\tP: \"FrontAxis\", \"int\", \"Integer\", \"\",2\n\t\tP: \"FrontAxisSign\", \"int\", \"Integer\", \"\",1\n\t\tP: \"CoordAxis\", \"int\", \"Integer\", \"\",0\n\t\tP: \"CoordAxisSign\", \"int\", \"Integer\", \"\",1\n\t\tP: \"UnitScaleFactor\", \"double\", \"Number\", \"\",100\n\t}}\n}}\nObjects:  {{\n{objects}}}\nConnections:  {{\n{connections}}}\n"
        )
    }

    fn numbers(v: &[f32]) -> String {
        v.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")
    }

    /// A polygon geometry from corner positions and a face list (the last corner of a face is -(index + 1)).
    fn ascii_geometry(id: i64, name: &str, positions: &[[f32; 3]], polygon: &[i32], extra: &str) -> String {
        let flat: Vec<f32> = positions.iter().flatten().copied().collect();
        let faces: Vec<String> = polygon.iter().map(|i| i.to_string()).collect();
        format!("\tGeometry: {id}, \"Geometry::{name}\", \"Mesh\" {{\n\t\tVertices: *{} {{\n\t\t\ta: {}\n\t\t}}\n\t\tPolygonVertexIndex: *{} {{\n\t\t\ta: {}\n\t\t}}\n{extra}\t}}\n", flat.len(), numbers(&flat), faces.len(), faces.join(","))
    }

    /// A node (`kind` is its subtype: Mesh, LimbNode or Null), where it sits under its parent.
    fn ascii_model(id: i64, name: &str, kind: &str, at: [f32; 3]) -> String {
        format!("\tModel: {id}, \"Model::{name}\", \"{kind}\" {{\n\t\tVersion: 232\n\t\tProperties70:  {{\n\t\t\tP: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",{},{},{}\n\t\t}}\n\t}}\n", at[0], at[1], at[2])
    }

    /// A skin cluster of the vertices `indexes` at `weights`, the bone bound at `at` in the world.
    fn ascii_cluster(id: i64, name: &str, indexes: &[i32], weights: &[f32], at: [f32; 3]) -> String {
        let ids: Vec<String> = indexes.iter().map(|v| v.to_string()).collect();
        let matrix = |at: [f32; 3]| numbers(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, at[0], at[1], at[2], 1.0]);
        format!(
            "\tDeformer: {id}, \"SubDeformer::{name}\", \"Cluster\" {{\n\t\tVersion: 100\n\t\tIndexes: *{} {{\n\t\t\ta: {}\n\t\t}}\n\t\tWeights: *{} {{\n\t\t\ta: {}\n\t\t}}\n\t\tTransform: *16 {{\n\t\t\ta: {}\n\t\t}}\n\t\tTransformLink: *16 {{\n\t\t\ta: {}\n\t\t}}\n\t}}\n",
            ids.len(),
            ids.join(","),
            weights.len(),
            numbers(weights),
            matrix([0.0; 3]),
            matrix(at)
        )
    }

    /// A rig whose Hip is itself a mesh (a little cube of a pelvis) with a Knee limb under it, and a
    /// Skin quad that follows the two.
    fn bone_mesh_fbx() -> String {
        let tri = [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 0.5, 0.0]];
        let quad = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let objects = [
            ascii_geometry(100, "HipShape", &tri, &[0, 1, -3], ""),
            ascii_geometry(101, "SkinShape", &quad, &[0, 1, 2, -4], ""),
            ascii_model(200, "Hip", "Mesh", [0.0, 0.0, 0.0]),
            ascii_model(201, "Knee", "LimbNode", [0.0, 1.0, 0.0]),
            "\tNodeAttribute: 300, \"NodeAttribute::Knee\", \"LimbNode\" {\n\t\tTypeFlags: \"Skeleton\"\n\t}\n".to_owned(),
            ascii_model(202, "Skin", "Mesh", [0.0, 0.0, 0.0]),
            "\tDeformer: 400, \"Deformer::Skin\", \"Skin\" {\n\t\tVersion: 101\n\t}\n".to_owned(),
            ascii_cluster(401, "Hip", &[0, 1], &[1.0, 1.0], [0.0, 0.0, 0.0]),
            ascii_cluster(402, "Knee", &[2, 3], &[1.0, 1.0], [0.0, 1.0, 0.0]),
        ]
        .concat();
        let connections = "\tC: \"OO\",200,0\n\tC: \"OO\",201,200\n\tC: \"OO\",202,0\n\tC: \"OO\",100,200\n\tC: \"OO\",101,202\n\tC: \"OO\",300,201\n\tC: \"OO\",400,101\n\tC: \"OO\",401,400\n\tC: \"OO\",402,400\n\tC: \"OO\",200,401\n\tC: \"OO\",201,402\n";
        ascii_fbx(&objects, connections)
    }

    /// A triangle with one blend channel, Smile, whose shapes sit at 50 % and 100 % (the 50 % one an
    /// in-between that is not half the full one), drawn by `nodes` models that share its geometry. Its
    /// weight rises from 0 to 100 over a second on the channel (which is the geometry's, so every
    /// model that shares it follows).
    fn blend_fbx(nodes: usize) -> String {
        let tri = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let shape = |id: i64, name: &str, up: f32| format!("\tGeometry: {id}, \"Geometry::{name}\", \"Shape\" {{\n\t\tVersion: 100\n\t\tIndexes: *1 {{\n\t\t\ta: 2\n\t\t}}\n\t\tVertices: *3 {{\n\t\t\ta: 0,{up},0\n\t\t}}\n\t}}\n");
        let mut objects = vec![
            ascii_geometry(100, "Tri", &tri, &[0, 1, -3], ""),
            shape(600, "Half", 0.2),
            shape(601, "Full", 1.0),
            "\tDeformer: 500, \"Deformer::Shapes\", \"BlendShape\" {\n\t\tVersion: 100\n\t}\n".to_owned(),
            "\tDeformer: 501, \"SubDeformer::Smile\", \"BlendShapeChannel\" {\n\t\tVersion: 100\n\t\tDeformPercent: 0\n\t\tProperties70:  {\n\t\t\tP: \"DeformPercent\", \"Number\", \"\", \"A\",0\n\t\t}\n\t\tFullWeights: *2 {\n\t\t\ta: 50,100\n\t\t}\n\t}\n".to_owned(),
            "\tAnimationStack: 700, \"AnimStack::Smiling\", \"\" {\n\t}\n\tAnimationLayer: 701, \"AnimLayer::BaseLayer\", \"\" {\n\t}\n\tAnimationCurveNode: 702, \"AnimCurveNode::DeformPercent\", \"\" {\n\t\tProperties70:  {\n\t\t\tP: \"d|DeformPercent\", \"Number\", \"\", \"A\",0\n\t\t}\n\t}\n\tAnimationCurve: 703, \"AnimCurve::\", \"\" {\n\t\tDefault: 0\n\t\tKeyVer: 4008\n\t\tKeyTime: *2 {\n\t\t\ta: 0,46186158000\n\t\t}\n\t\tKeyValueFloat: *2 {\n\t\t\ta: 0,100\n\t\t}\n\t\tKeyAttrFlags: *1 {\n\t\t\ta: 24836\n\t\t}\n\t\tKeyAttrDataFloat: *4 {\n\t\t\ta: 0,0,0,0\n\t\t}\n\t\tKeyAttrRefCount: *1 {\n\t\t\ta: 2\n\t\t}\n\t}\n".to_owned(),
        ];
        let mut connections = String::from("\tC: \"OO\",600,501\n\tC: \"OO\",601,501\n\tC: \"OO\",501,500\n\tC: \"OO\",500,100\n\tC: \"OO\",701,700\n\tC: \"OP\",702,501,\"DeformPercent\"\n\tC: \"OP\",703,702,\"d|DeformPercent\"\n\tC: \"OO\",702,701\n");
        for n in 0..nodes {
            objects.push(ascii_model(200 + n as i64, &format!("Copy{n}"), "Mesh", [n as f32 * 2.0, 0.0, 0.0]));
            connections += &format!("\tC: \"OO\",{},0\n\tC: \"OO\",100,{}\n", 200 + n, 200 + n);
        }
        ascii_fbx(&objects.concat(), &connections)
    }

    /// The glTF weights channels of a loaded FBX, by node name: each key's time and its weights.
    fn weight_keys(json: &serde_json::Value, bin: &[u8]) -> Vec<(String, Vec<(f32, Vec<f32>)>)> {
        let read = |accessor: usize| -> Vec<f32> {
            let a = &json["accessors"][accessor];
            let v = &json["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
            let at = v["byteOffset"].as_u64().unwrap() as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
            let n = a["count"].as_u64().unwrap() as usize;
            let width = match a["type"].as_str().unwrap() {
                "SCALAR" => 1,
                "VEC3" => 3,
                _ => 4,
            };
            (0..n * width).map(|k| f32::from_le_bytes(bin[at + k * 4..at + k * 4 + 4].try_into().unwrap())).collect()
        };
        let mut out = Vec::new();
        for anim in json["animations"].as_array().into_iter().flatten() {
            for c in anim["channels"].as_array().unwrap() {
                if c["target"]["path"] != "weights" {
                    continue;
                }
                let sampler = &anim["samplers"][c["sampler"].as_u64().unwrap() as usize];
                let times = read(sampler["input"].as_u64().unwrap() as usize);
                let values = read(sampler["output"].as_u64().unwrap() as usize);
                let per = values.len() / times.len();
                let node = json["nodes"][c["target"]["node"].as_u64().unwrap() as usize]["name"].as_str().unwrap().to_owned();
                out.push((node, times.iter().enumerate().map(|(k, &t)| (t, values[k * per..(k + 1) * per].to_vec())).collect()));
            }
        }
        out
    }

    /// A bone that is itself a mesh comes in as the bone with its mesh, goes out as an FBX where the
    /// mesh hangs from the limb (an FBX limb is no mesh), and reads again the same, and on to Godot.
    #[test]
    fn a_bone_that_is_a_mesh_keeps_both() {
        let dir = temp("fbx-bone-mesh");
        let path = dir.join("bones.fbx");
        std::fs::write(&path, bone_mesh_fbx()).unwrap();
        let mesh = load(&path).unwrap();
        assert_eq!(mesh.triangle_count(), 3, "the pelvis and the skin");
        let json = &mesh.source.as_ref().unwrap().json;
        let hip = json["nodes"].as_array().unwrap().iter().position(|n| n["name"] == "Hip").unwrap();
        assert!(json["nodes"][hip]["mesh"].is_u64(), "Hip still draws its mesh");
        assert!(json["skins"][0]["joints"].as_array().unwrap().iter().any(|j| j.as_u64() == Some(hip as u64)), "and is still a joint of the skin");
        // Out to an FBX: Hip is a limb, its mesh a model of its own under it.
        let out = dir.join("again.fbx");
        assert_eq!(crate::fbx::write(&out, &mesh, "bones", &vec![MaterialMaps::default(); mesh.materials.len()]).unwrap(), None);
        let scene = ufbx::load_file(&out.to_string_lossy(), crate::mesh::fbx_options(true)).unwrap();
        let find = |name: &str| scene.nodes.iter().find(|n| n.element.name.to_string() == name).unwrap_or_else(|| panic!("{name} in the FBX"));
        let (limb, drawn) = (find("Hip"), find("Hip mesh"));
        assert!(limb.bone.is_some() && limb.mesh.is_none(), "the limb is a bone only");
        assert!(drawn.mesh.is_some() && drawn.parent.as_ref().is_some_and(|p| p.element.name.to_string() == "Hip"), "its mesh hangs from it");
        let skinned = find("Skin");
        let bones: Vec<String> = skinned.mesh.as_ref().unwrap().skin_deformers[0].clusters.iter().filter_map(|c| c.bone_node.as_ref().map(|b| b.element.name.to_string())).collect();
        assert!(bones.contains(&"Hip".to_owned()) && bones.contains(&"Knee".to_owned()), "{bones:?}");
        // And back in: the same two meshes and the same two bones.
        let again = load(&out).unwrap();
        assert_eq!(again.triangle_count(), 3);
        assert_eq!(again.source.as_ref().unwrap().json["skins"][0]["joints"].as_array().unwrap().len(), 2);
        // And on to Godot, where the pelvis is still a mesh on a bone.
        let maps = crate::gltf_keep::tests::flat_maps(&mesh);
        let (glb, note) = crate::export::write_glb_noted(&dir.join("glb"), "bones", &mesh, &maps).unwrap();
        assert_eq!(note, None);
        let (doc, _, _) = gltf::import(&glb).unwrap();
        let joints: Vec<usize> = doc.skins().next().unwrap().joints().map(|j| j.index()).collect();
        assert!(doc.nodes().any(|n| n.name() == Some("Hip") && n.mesh().is_some() && joints.contains(&n.index())));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Vertex colours are sRGB in an FBX (as Blender writes and reads them) and linear in a glTF, so a
    /// colour keeps its look through both.
    #[test]
    fn vertex_colours_change_space_between_gltf_and_fbx() {
        let dir = temp("fbx-colour-space");
        write_rigged_quad(&dir);
        // Mid colours in linear light: 0.214 is half in sRGB; the last corner is half grey at half alpha.
        add_accessor(&dir, &f32s(&[0.214041, 0.0, 0.0, 1.0, 0.0, 0.214041, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.5, 0.5, 0.5, 0.5]), 5126, 4, "VEC4", |doc, a| doc["meshes"][0]["primitives"][0]["attributes"]["COLOR_0"] = serde_json::json!(a));
        let mesh = load(&dir.join("rig.gltf")).unwrap();
        let path = dir.join("rig.fbx");
        assert_eq!(crate::fbx::write(&path, &mesh, "rig", &vec![MaterialMaps::default(); mesh.materials.len()]).unwrap(), None);
        // What the file holds, as the format has it: sRGB, the alpha as it is.
        let scene = ufbx::load_file(&path.to_string_lossy(), crate::mesh::fbx_options(true)).unwrap();
        let held: Vec<[f32; 4]> = scene.meshes[0].vertex_color.values.iter().map(|c| [c.x as f32, c.y as f32, c.z as f32, c.w as f32]).collect();
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 2e-3);
        assert!(held.iter().any(|&c| near(c, [0.5, 0.0, 0.0, 1.0])), "red at half, sRGB: {held:?}");
        assert!(held.iter().any(|&c| near(c, [0.7354, 0.7354, 0.7354, 0.5])), "half grey in linear is 0.735 sRGB, alpha untouched: {held:?}");
        // Read back, they are the linear colours again.
        let again = load(&path).unwrap();
        let source = again.source.as_ref().unwrap();
        let doc = gltf::Gltf::from_slice_without_validation(&source.to_glb()).unwrap().document;
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let colours: Vec<[f32; 4]> = prim.reader(|_| Some(&source.bin[..])).read_colors(0).unwrap().into_rgba_f32().collect();
        assert!(colours.iter().any(|&c| near(c, [0.214041, 0.0, 0.0, 1.0])), "{colours:?}");
        assert!(colours.iter().any(|&c| near(c, [0.5, 0.5, 0.5, 0.5])), "{colours:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every model that draws a morphing mesh follows the file's weights, not just the first, and goes
    /// out as an FBX with blend channels of its own to animate.
    #[test]
    fn every_copy_of_a_morphing_mesh_gets_its_weights() {
        let dir = temp("fbx-morph-copies");
        let path = dir.join("copies.fbx");
        std::fs::write(&path, blend_fbx(3)).unwrap();
        let mesh = load(&path).unwrap();
        let source = mesh.source.as_ref().unwrap();
        assert_eq!(source.json["meshes"].as_array().unwrap().len(), 1, "one mesh shared by the three");
        let weighed = weight_keys(&source.json, &source.bin);
        let mut names: Vec<&str> = weighed.iter().map(|w| w.0.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Copy0", "Copy1", "Copy2"], "each is weighed");
        // Out to an FBX, where each has its own geometry and channels, and in again with all three moving.
        let out = dir.join("again.fbx");
        assert_eq!(crate::fbx::write(&out, &mesh, "copies", &vec![MaterialMaps::default(); mesh.materials.len()]).unwrap(), None);
        let scene = ufbx::load_file(&out.to_string_lossy(), crate::mesh::fbx_options(true)).unwrap();
        assert_eq!(scene.blend_channels.len(), 6, "two keys on each of three");
        let again = load(&out).unwrap();
        let source = again.source.as_ref().unwrap();
        assert_eq!(weight_keys(&source.json, &source.bin).len(), 3, "all three move after the round trip");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A channel with an in-between shape keeps it as a key of its own, and the channel's weight is
    /// mixed over the two, so the shape at 50 % is the file's in-between and not half of the full one.
    #[test]
    fn an_in_between_shape_is_kept() {
        let dir = temp("fbx-in-between");
        let path = dir.join("smile.fbx");
        std::fs::write(&path, blend_fbx(1)).unwrap();
        let mesh = load(&path).unwrap();
        let source = mesh.source.as_ref().unwrap();
        assert_eq!(source.json["meshes"][0]["extras"]["targetNames"], serde_json::json!(["Smile_50", "Smile"]), "the in-between and the full shape");
        assert_eq!(source.json["meshes"][0]["weights"], serde_json::json!([0.0, 0.0]));
        // Each key's own offsets: the in-between lifts the corner 0.2, the full shape 1.
        let doc = gltf::Gltf::from_slice_without_validation(&source.to_glb()).unwrap().document;
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|_| Some(&source.bin[..]));
        let positions: Vec<[f32; 3]> = r.read_positions().unwrap().collect();
        let corner = positions.iter().position(|p| *p == [0.0, 1.0, 0.0]).unwrap();
        let lift: Vec<f32> = r.read_morph_targets().map(|(p, _, _)| p.unwrap().nth(corner).unwrap()[1]).collect();
        assert_eq!(lift, [0.2, 1.0]);
        // The weights over the take: the in-between at full strength half way (where the channel is at its 50 %), the full shape at the end.
        let keys = &weight_keys(&source.json, &source.bin)[0].1;
        let at = |t: f32| keys.iter().find(|k| (k.0 - t).abs() < 1e-4).unwrap_or_else(|| panic!("a key at {t}: {keys:?}")).1.clone();
        assert_eq!(at(0.0), [0.0, 0.0]);
        assert_eq!(at(0.5), [1.0, 0.0]);
        assert_eq!(at(1.0), [0.0, 1.0]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// How a channel's weight splits over its shapes: nothing to the first, then the two it sits between.
    #[test]
    fn a_blend_channel_mixes_the_two_shapes_it_sits_between() {
        let full = [0.5, 1.0];
        assert_eq!(super::blend(&full, 0.0), [0.0, 0.0]);
        assert_eq!(super::blend(&full, 0.25), [0.5, 0.0]);
        assert_eq!(super::blend(&full, 0.5), [1.0, 0.0]);
        assert_eq!(super::blend(&full, 0.75), [0.5, 0.5]);
        assert_eq!(super::blend(&full, 1.0), [0.0, 1.0]);
        // A channel of one shape is the weight itself, past either end as well.
        assert_eq!(super::blend(&[1.0], 0.3), [0.3]);
        assert_eq!(super::blend(&[1.0], 2.0), [2.0]);
        assert_eq!(super::blend(&[1.0], -0.5), [-0.5]);
        // Shapes on the other side of nothing are the negative weights'.
        assert_eq!(super::blend(&[-1.0, 1.0], -1.0), [1.0, 0.0]);
    }
}
