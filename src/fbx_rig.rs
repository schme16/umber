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
    joints: Option<Vec<[u16; 4]>>,
    weights: Option<Vec<[f32; 4]>>,
    idx: Vec<u32>,
    material: usize,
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
        let mut prims: Vec<Prim> = Vec::new();
        for part in fmesh.material_parts.iter() {
            if part.num_triangles == 0 {
                continue;
            }
            let material = slot_for(material_of(part.index), node);
            let mut welded: HashMap<[u32; 9], u32> = HashMap::new();
            let mut p = Prim { pos: Vec::new(), nrm: Vec::new(), uv: has_uvs.then(Vec::new), joints: deformer.as_ref().map(|_| Vec::new()), weights: deformer.as_ref().map(|_| Vec::new()), idx: Vec::new(), material };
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
                        let vertex = fmesh.vertex_indices[c];
                        let welded_key = [pos.x, pos.y, pos.z, nrm.x, nrm.y, nrm.z, uv[0], uv[1], f32::from_bits(vertex)].map(f32::to_bits);
                        let next = p.pos.len() as u32;
                        let local = *welded.entry(welded_key).or_insert_with(|| {
                            p.pos.push(pos.to_array());
                            p.nrm.push(nrm.to_array());
                            if let Some(u) = &mut p.uv {
                                u.push(uv);
                            }
                            if let (Some(d), Some(joint_of), Some(js), Some(ws)) = (&deformer, &joint_of, &mut p.joints, &mut p.weights) {
                                let sv = d.vertices[vertex as usize];
                                let list: Vec<&ufbx::SkinWeight> = d.weights.iter().skip(sv.weight_begin as usize).take(sv.num_weights as usize).collect();
                                let mut top: Vec<(u16, f32)> = list.iter().map(|w| (joint_of[w.cluster_index as usize], w.weight as f32)).collect();
                                top.sort_by(|a, b| b.1.total_cmp(&a.1));
                                top.truncate(4);
                                let sum: f32 = top.iter().map(|w| w.1).sum();
                                let (mut j, mut w) = ([0u16; 4], [0.0f32; 4]);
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
            if let (Some(j), Some(w)) = (&p.joints, &p.weights) {
                let flat: Vec<u16> = j.iter().flatten().copied().collect();
                attributes["JOINTS_0"] = json!(data.add(bytemuck::cast_slice(&flat), UNSIGNED_SHORT, j.len(), "VEC4", Some(ARRAY_BUFFER), None, None));
                let flat: Vec<f32> = w.iter().flatten().copied().collect();
                attributes["WEIGHTS_0"] = json!(data.floats(&flat, w.len(), "VEC4", Some(ARRAY_BUFFER)));
            }
            let indices = data.add(bytemuck::cast_slice(&p.idx), UNSIGNED_INT, p.idx.len(), "SCALAR", Some(ELEMENT_ARRAY_BUFFER), None, None);
            jprims.push(json!({ "attributes": attributes, "indices": indices, "material": p.material, "mode": 4 }));
        }
        meshes.push(json!({ "name": fmesh.element.name.to_string(), "primitives": jprims }));
        let mi = meshes.len() - 1;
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
                let output = data.floats(&values, times.len(), kind, None);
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
}
