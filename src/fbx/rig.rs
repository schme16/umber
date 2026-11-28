//! The FBX export of a model that came with a rig: its node tree, skeleton, skin weights and
//! animations written beside the mesh, so a skinned character leaves as one.
//!
//! The model is first patched into the glTF it came from (see [`crate::gltf_keep`], the same
//! file Export to Godot writes: painted UVs, vertices copied where an unwrap cut a seam) and that
//! is what is written out, node for node. A glTF joint's inverse bind matrix takes the mesh's own
//! space to the joint's; the FBX says the same with a cluster for each joint that holds the mesh's
//! world at bind and the joint's, so a reader that works out `inverse(joint) * mesh` gets that matrix.

use std::collections::{BTreeMap, HashMap};

use glam::{EulerRot, Mat4, Quat, Vec3};
use serde_json::json;

use super::*;
use crate::gltf_keep::{Materials, Patch};

/// One FBX time unit is 1/46186158000 of a second.
const KTIME: f64 = 46_186_158_000.0;

/// Angles between keys wider than this are split, so a blend in Euler angles (all FBX has) stays
/// close to the quaternion blend glTF means.
const MAX_STEP: f32 = 15.0 * std::f32::consts::PI / 180.0;

/// The FBX for a model that has a source with structure to keep, or why it can't be (`Err` with
/// the words for the person, or nothing to say when there was nothing to lose).
pub fn encode(mesh: &Mesh, model_name: &str, maps: &[MaterialMaps]) -> Result<std::result::Result<Vec<u8>, Option<String>>> {
    let Some(source) = &mesh.source else { return Ok(Err(None)) };
    // Only the structure and the painted geometry are wanted from the patch; the file's materials
    // are written here the FBX way, so the glTF ones are left as empty stand-ins.
    let mut stand_ins = |_: &mut crate::gltf_keep::Bin| -> Result<Materials> {
        Ok(Materials { materials: vec![json!({}); mesh.materials.len().max(1)], textures: Vec::new(), images: Vec::new(), samplers: Vec::new(), extensions: Vec::new() })
    };
    let kept = match crate::gltf_keep::patch(source, mesh, &mut stand_ins)? {
        Patch::Kept(kept) => kept,
        Patch::Static(why) => {
            log::warn!("Exporting {} as a static FBX: {why}", mesh.name);
            return Ok(Err(crate::gltf_keep::static_note(&mesh.name, source, &why)));
        }
    };
    let (doc, buffers, _) = gltf::import_slice(&kept.glb)?;
    Ok(Ok(write_scene(&doc, &buffers, mesh, model_name, maps)))
}

fn vec3(v: Vec3) -> Vec<Prop> {
    vec![Prop::F64(v.x as f64), Prop::F64(v.y as f64), Prop::F64(v.z as f64)]
}

fn matrix(m: Mat4) -> Prop {
    Prop::F64s(m.to_cols_array().iter().map(|&f| f as f64).collect())
}

/// A property of a model: a name, a vector, animatable.
fn vector_prop(name: &str, v: Vec3) -> Node {
    p(name, name, "", "A", vec3(v))
}

struct Geometry {
    points: Vec<[f32; 3]>,
    /// Per corner of each triangle, three numbers.
    normals: Vec<f64>,
    uvs: Vec<f64>,
    polygon: Vec<i32>,
    uv_index: Vec<i32>,
    tri_material: Vec<i32>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
}

/// One glTF mesh as FBX geometry: its primitives one after another, every vertex a point of its own
/// (a skin's weights belong to the vertex, which a seam may have copied).
fn geometry_of(mesh: &gltf::Mesh, buffers: &[gltf::buffer::Data]) -> Geometry {
    let mut g = Geometry { points: Vec::new(), normals: Vec::new(), uvs: Vec::new(), polygon: Vec::new(), uv_index: Vec::new(), tri_material: Vec::new(), joints: Vec::new(), weights: Vec::new() };
    for prim in mesh.primitives().filter(|p| p.mode() == gltf::mesh::Mode::Triangles) {
        let reader = prim.reader(|b| Some(&buffers[b.index()]));
        let Some(positions) = reader.read_positions() else { continue };
        let base = g.points.len() as i32;
        let positions: Vec<[f32; 3]> = positions.collect();
        let n = positions.len();
        let normals: Vec<[f32; 3]> = reader.read_normals().map(|v| v.collect()).unwrap_or_else(|| vec![[0.0, 1.0, 0.0]; n]);
        let uvs: Vec<[f32; 2]> = reader.read_tex_coords(0).map(|v| v.into_f32().collect()).unwrap_or_else(|| vec![[0.0; 2]; n]);
        let joints: Vec<[u16; 4]> = reader.read_joints(0).map(|j| j.into_u16().collect()).unwrap_or_default();
        let weights: Vec<[f32; 4]> = reader.read_weights(0).map(|w| w.into_f32().collect()).unwrap_or_default();
        let indices: Vec<u32> = reader.read_indices().map(|i| i.into_u32().collect()).unwrap_or_else(|| (0..n as u32).collect());
        let material = prim.material().index().unwrap_or(0) as i32;
        for tri in indices.chunks_exact(3) {
            for (k, &i) in tri.iter().enumerate() {
                let at = base + i as i32;
                // The last corner of each polygon is written as -(index + 1).
                g.polygon.push(if k == 2 { !at } else { at });
                g.normals.extend(Vec3::from(normals[i as usize]).normalize_or(Vec3::Y).to_array().map(f64::from));
                g.uv_index.push(at);
            }
            g.tri_material.push(material);
        }
        g.points.extend(positions);
        // FBX puts v = 0 at the bottom; glTF puts it at the top.
        g.uvs.extend(uvs.iter().flat_map(|uv| [uv[0] as f64, 1.0 - uv[1] as f64]));
        if joints.len() == n && weights.len() == n {
            g.joints.extend(joints);
            g.weights.extend(weights);
        } else {
            g.joints.extend(vec![[0; 4]; n]);
            g.weights.extend(vec![[0.0; 4]; n]);
        }
    }
    g
}

fn geometry_node(id: i64, name: &str, g: &Geometry, several_materials: bool) -> Node {
    let tri_material = if several_materials { g.tri_material.clone() } else { vec![0] };
    node(
        "Geometry",
        vec![Prop::I64(id), named(name, "Geometry"), s("Mesh")],
        vec![
            node("Properties70", vec![], vec![]),
            node("GeometryVersion", vec![Prop::I32(124)], vec![]),
            node("Vertices", vec![Prop::F64s(g.points.iter().flat_map(|p| p.map(f64::from)).collect())], vec![]),
            node("PolygonVertexIndex", vec![Prop::I32s(g.polygon.clone())], vec![]),
            node(
                "LayerElementNormal",
                vec![Prop::I32(0)],
                vec![
                    node("Version", vec![Prop::I32(101)], vec![]),
                    node("Name", vec![s("")], vec![]),
                    node("MappingInformationType", vec![s("ByPolygonVertex")], vec![]),
                    node("ReferenceInformationType", vec![s("Direct")], vec![]),
                    node("Normals", vec![Prop::F64s(g.normals.clone())], vec![]),
                ],
            ),
            node(
                "LayerElementUV",
                vec![Prop::I32(0)],
                vec![
                    node("Version", vec![Prop::I32(101)], vec![]),
                    node("Name", vec![s("UVMap")], vec![]),
                    node("MappingInformationType", vec![s("ByPolygonVertex")], vec![]),
                    node("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                    node("UV", vec![Prop::F64s(g.uvs.clone())], vec![]),
                    node("UVIndex", vec![Prop::I32s(g.uv_index.clone())], vec![]),
                ],
            ),
            node(
                "LayerElementMaterial",
                vec![Prop::I32(0)],
                vec![
                    node("Version", vec![Prop::I32(101)], vec![]),
                    node("Name", vec![s("")], vec![]),
                    node("MappingInformationType", vec![s(if several_materials { "ByPolygon" } else { "AllSame" })], vec![]),
                    node("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                    node("Materials", vec![Prop::I32s(tri_material)], vec![]),
                ],
            ),
            node(
                "Layer",
                vec![Prop::I32(0)],
                vec![
                    node("Version", vec![Prop::I32(100)], vec![]),
                    node("LayerElement", vec![], vec![node("Type", vec![s("LayerElementNormal")], vec![]), node("TypedIndex", vec![Prop::I32(0)], vec![])]),
                    node("LayerElement", vec![], vec![node("Type", vec![s("LayerElementUV")], vec![]), node("TypedIndex", vec![Prop::I32(0)], vec![])]),
                    node("LayerElement", vec![], vec![node("Type", vec![s("LayerElementMaterial")], vec![]), node("TypedIndex", vec![Prop::I32(0)], vec![])]),
                ],
            ),
        ],
    )
}

/// A node's world transform at rest.
fn world_of(doc: &gltf::Document) -> HashMap<usize, Mat4> {
    fn walk(node: gltf::Node, parent: Mat4, out: &mut HashMap<usize, Mat4>) {
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        out.insert(node.index(), world);
        for c in node.children() {
            walk(c, world, out);
        }
    }
    let mut out = HashMap::new();
    for scene in doc.scenes().take(1) {
        for n in scene.nodes() {
            walk(n, Mat4::IDENTITY, &mut out);
        }
    }
    out
}

/// A rotation as the Euler angles (degrees, XYZ order) FBX keeps.
fn euler(q: Quat) -> Vec3 {
    let (z, y, x) = q.normalize().to_euler(EulerRot::ZYX);
    Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI)
}

/// One keyed property of a node, as FBX animation curves: a curve node and its three curves.
fn animate(path: &str, target: i64, layer: i64, times: &[f32], values: &[Vec3], id: &mut dyn FnMut() -> i64, objects: &mut Vec<Node>, connections: &mut Vec<Node>, counts: &mut [i32; 2]) {
    let (label, property, default) = match path {
        "translation" => ("T", "Lcl Translation", Vec3::ZERO),
        "rotation" => ("R", "Lcl Rotation", Vec3::ZERO),
        _ => ("S", "Lcl Scaling", Vec3::ONE),
    };
    let curve_node = id();
    objects.push(node(
        "AnimationCurveNode",
        vec![Prop::I64(curve_node), named(label, "AnimCurveNode"), s("")],
        vec![node("Properties70", vec![], ["d|X", "d|Y", "d|Z"].iter().zip(values.first().copied().unwrap_or(default).to_array()).map(|(n, v)| p(n, "Number", "", "A", vec![Prop::F64(v as f64)])).collect())],
    ));
    counts[0] += 1;
    connections.push(node("C", vec![s("OO"), Prop::I64(curve_node), Prop::I64(layer)], vec![]));
    connections.push(node("C", vec![s("OP"), Prop::I64(curve_node), Prop::I64(target), s(property)], vec![]));
    let key_times: Vec<i64> = times.iter().map(|&t| (t as f64 * KTIME).round() as i64).collect();
    for (axis, name) in ["d|X", "d|Y", "d|Z"].iter().enumerate() {
        let curve = id();
        let column: Vec<f32> = values.iter().map(|v| v[axis]).collect();
        objects.push(node(
            "AnimationCurve",
            vec![Prop::I64(curve), named("", "AnimCurve"), s("")],
            vec![
                node("Default", vec![Prop::F64(column.first().copied().unwrap_or(0.0) as f64)], vec![]),
                node("KeyVer", vec![Prop::I32(4009)], vec![]),
                node("KeyTime", vec![Prop::I64s(key_times.clone())], vec![]),
                node("KeyValueFloat", vec![Prop::F32s(column)], vec![]),
                // One setting for every key: linear, with no tangents to carry.
                node("KeyAttrFlags", vec![Prop::I32s(vec![4])], vec![]),
                node("KeyAttrDataFloat", vec![Prop::F32s(vec![0.0; 4])], vec![]),
                node("KeyAttrRefCount", vec![Prop::I32s(vec![key_times.len() as i32])], vec![]),
            ],
        ));
        counts[1] += 1;
        connections.push(node("C", vec![s("OP"), Prop::I64(curve), Prop::I64(curve_node), s(name)], vec![]));
    }
}

/// The animations, as stacks of layers of curves on the models.
fn animations(doc: &gltf::Document, buffers: &[gltf::buffer::Data], model_of: &HashMap<usize, i64>, id: &mut dyn FnMut() -> i64, objects: &mut Vec<Node>, connections: &mut Vec<Node>) -> [i32; 4] {
    let mut counts = [0i32; 2];
    let mut stacks = 0;
    for anim in doc.animations() {
        // Per node and property, its keys.
        let mut keyed: BTreeMap<(usize, &'static str), (Vec<f32>, Vec<Vec3>)> = BTreeMap::new();
        for ch in anim.channels() {
            let path = match ch.target().property() {
                gltf::animation::Property::Translation => "translation",
                gltf::animation::Property::Rotation => "rotation",
                gltf::animation::Property::Scale => "scale",
                gltf::animation::Property::MorphTargetWeights => continue,
            };
            let reader = ch.reader(|b| Some(&buffers[b.index()]));
            let Some(times) = reader.read_inputs().map(|t| t.collect::<Vec<f32>>()) else { continue };
            let Some(outputs) = reader.read_outputs() else { continue };
            // A cubic spline stores its tangents around each value; the value is the middle one.
            let cubic = ch.sampler().interpolation() == gltf::animation::Interpolation::CubicSpline;
            let pick = |len: usize| -> Box<dyn Fn(usize) -> usize> { if cubic && len == times.len() * 3 { Box::new(|k| k * 3 + 1) } else { Box::new(|k| k) } };
            let values: Vec<Vec3> = match outputs {
                gltf::animation::util::ReadOutputs::Translations(v) => {
                    let all: Vec<[f32; 3]> = v.collect();
                    let at = pick(all.len());
                    (0..times.len()).filter_map(|k| all.get(at(k)).map(|&v| Vec3::from(v))).collect()
                }
                gltf::animation::util::ReadOutputs::Scales(v) => {
                    let all: Vec<[f32; 3]> = v.collect();
                    let at = pick(all.len());
                    (0..times.len()).filter_map(|k| all.get(at(k)).map(|&v| Vec3::from(v))).collect()
                }
                gltf::animation::util::ReadOutputs::MorphTargetWeights(_) => continue,
                gltf::animation::util::ReadOutputs::Rotations(v) => {
                    let all: Vec<[f32; 4]> = v.into_f32().collect();
                    let at = pick(all.len());
                    let quats: Vec<Quat> = (0..times.len()).filter_map(|k| all.get(at(k)).map(|&q| Quat::from_array(q).normalize())).collect();
                    if quats.len() != times.len() {
                        continue;
                    }
                    // Split wide turns, then take the Euler angles key by key, each the one nearest the last.
                    let mut t: Vec<f32> = Vec::new();
                    let mut q: Vec<Quat> = Vec::new();
                    for k in 0..quats.len() {
                        if k > 0 {
                            let (a, mut b) = (quats[k - 1], quats[k]);
                            if a.dot(b) < 0.0 {
                                b = -b;
                            }
                            let angle = 2.0 * a.dot(b).clamp(-1.0, 1.0).acos();
                            let pieces = (angle / MAX_STEP).ceil().max(1.0) as usize;
                            for j in 1..pieces {
                                let f = j as f32 / pieces as f32;
                                t.push(times[k - 1] + (times[k] - times[k - 1]) * f);
                                q.push(a.slerp(b, f));
                            }
                        }
                        t.push(times[k]);
                        q.push(quats[k]);
                    }
                    let mut e: Vec<Vec3> = q.iter().map(|&q| euler(q)).collect();
                    for k in 1..e.len() {
                        for axis in 0..3 {
                            let turns = ((e[k - 1][axis] - e[k][axis]) / 360.0).round();
                            e[k][axis] += turns * 360.0;
                        }
                    }
                    keyed.insert((ch.target().node().index(), path), (t, e));
                    continue;
                }
            };
            if values.len() == times.len() && !times.is_empty() {
                keyed.insert((ch.target().node().index(), path), (times, values));
            }
        }
        if keyed.is_empty() {
            continue;
        }
        let (start, stop) = keyed.values().fold((f32::MAX, f32::MIN), |(lo, hi), (t, _)| (lo.min(t[0]), hi.max(t[t.len() - 1])));
        let (stack, layer) = (id(), id());
        let range = |name: &str, t: f32| p(name, "KTime", "Time", "", vec![Prop::I64((t as f64 * KTIME).round() as i64)]);
        objects.push(node(
            "AnimationStack",
            vec![Prop::I64(stack), named(anim.name().unwrap_or("Take"), "AnimStack"), s("")],
            vec![node("Properties70", vec![], vec![range("LocalStart", start), range("LocalStop", stop), range("ReferenceStart", start), range("ReferenceStop", stop)])],
        ));
        objects.push(node("AnimationLayer", vec![Prop::I64(layer), named("BaseLayer", "AnimLayer"), s("")], vec![]));
        connections.push(node("C", vec![s("OO"), Prop::I64(layer), Prop::I64(stack)], vec![]));
        stacks += 1;
        for ((target, path), (times, values)) in &keyed {
            let Some(&model) = model_of.get(target) else { continue };
            animate(path, model, layer, times, values, id, objects, connections, &mut counts);
        }
    }
    [stacks, stacks, counts[0], counts[1]]
}

fn write_scene(doc: &gltf::Document, buffers: &[gltf::buffer::Data], mesh: &Mesh, model_name: &str, maps: &[MaterialMaps]) -> Vec<u8> {
    let mut next_id = 1_000_000i64;
    let mut id = move || {
        next_id += 1;
        next_id
    };
    let world = world_of(doc);
    let skinned = |n: &gltf::Node| n.mesh().is_some() && n.skin().is_some();
    let joint_nodes: Vec<usize> = doc.skins().flat_map(|s| s.joints().map(|j| j.index()).collect::<Vec<_>>()).collect();

    let nodes: Vec<gltf::Node> = doc.nodes().filter(|n| world.contains_key(&n.index())).collect();
    let model_of: HashMap<usize, i64> = nodes.iter().map(|n| (n.index(), id())).collect();
    let parent_of: HashMap<usize, usize> = nodes.iter().flat_map(|n| n.children().map(|c| (c.index(), n.index())).collect::<Vec<_>>()).collect();
    let name_of = |n: &gltf::Node| n.name().map(str::to_owned).unwrap_or_else(|| format!("Node {}", n.index()));

    let mut objects: Vec<Node> = Vec::new();
    let mut connections: Vec<Node> = Vec::new();
    let mut mesh_models: Vec<i64> = Vec::new();
    let several = mesh.materials.len() > 1;
    let mut geometries = 0;
    let mut attributes = 0;
    let mut deformers = 0;
    let mut shared: HashMap<usize, i64> = HashMap::new();

    for n in &nodes {
        let model = model_of[&n.index()];
        let is_joint = joint_nodes.contains(&n.index());
        let kind = if n.mesh().is_some() { "Mesh" } else if is_joint { "LimbNode" } else { "Null" };
        let (sc, r, t) = Mat4::from_cols_array_2d(&n.transform().matrix()).to_scale_rotation_translation();
        let mut props = vec![p("InheritType", "enum", "", "", vec![Prop::I32(1)]), p("DefaultAttributeIndex", "int", "Integer", "", vec![Prop::I32(0)])];
        props.push(vector_prop("Lcl Translation", t));
        props.push(vector_prop("Lcl Rotation", euler(r)));
        props.push(vector_prop("Lcl Scaling", sc));
        objects.push(node(
            "Model",
            vec![Prop::I64(model), named(&name_of(n), "Model"), s(kind)],
            vec![
                node("Version", vec![Prop::I32(232)], vec![]),
                node("Properties70", vec![], props),
                node("MultiLayer", vec![Prop::I32(0)], vec![]),
                node("MultiTake", vec![Prop::I32(0)], vec![]),
                node("Shading", vec![Prop::Bool(true)], vec![]),
                node("Culling", vec![s("CullingOff")], vec![]),
            ],
        ));
        let parent = parent_of.get(&n.index()).map_or(0, |p| model_of[p]);
        connections.push(node("C", vec![s("OO"), Prop::I64(model), Prop::I64(parent)], vec![]));
        if is_joint {
            let attr = id();
            objects.push(node(
                "NodeAttribute",
                vec![Prop::I64(attr), named(&name_of(n), "NodeAttribute"), s("LimbNode")],
                vec![node("TypeFlags", vec![s("Skeleton")], vec![]), node("Properties70", vec![], vec![p("Size", "double", "Number", "", vec![Prop::F64(1.0)])])],
            ));
            connections.push(node("C", vec![s("OO"), Prop::I64(attr), Prop::I64(model)], vec![]));
            attributes += 1;
        }
        let Some(gmesh) = n.mesh() else { continue };
        mesh_models.push(model);
        // A rigid mesh is one geometry however many nodes use it; a skinned one is its own.
        let geometry_id = match (n.skin().is_some(), shared.get(&gmesh.index())) {
            (false, Some(&g)) => g,
            _ => {
                let g = geometry_of(&gmesh, buffers);
                let gid = id();
                objects.push(geometry_node(gid, gmesh.name().unwrap_or(&name_of(n)), &g, several));
                geometries += 1;
                if n.skin().is_none() {
                    shared.insert(gmesh.index(), gid);
                }
                if let Some(skin) = n.skin() {
                    let reader_skin = skin.reader(|b| Some(&buffers[b.index()]));
                    let inverse_binds: Vec<Mat4> = reader_skin.read_inverse_bind_matrices().map(|m| m.map(|m| Mat4::from_cols_array_2d(&m)).collect()).unwrap_or_default();
                    let skin_id = id();
                    objects.push(node("Deformer", vec![Prop::I64(skin_id), named(skin.name().unwrap_or("Skin"), "Deformer"), s("Skin")], vec![node("Version", vec![Prop::I32(101)], vec![]), node("Link_DeformAcuracy", vec![Prop::F64(50.0)], vec![])]));
                    connections.push(node("C", vec![s("OO"), Prop::I64(skin_id), Prop::I64(gid)], vec![]));
                    deformers += 1;
                    for (j, joint) in skin.joints().enumerate() {
                        let (mut indexes, mut weights) = (Vec::new(), Vec::new());
                        for (v, (js, ws)) in g.joints.iter().zip(&g.weights).enumerate() {
                            for k in 0..4 {
                                if js[k] as usize == j && ws[k] > 0.0 {
                                    indexes.push(v as i32);
                                    weights.push(ws[k] as f64);
                                }
                            }
                        }
                        // glTF's inverse bind matrix takes the mesh's own space to the joint's. FBX
                        // files hold it as the cluster's Transform (as Blender writes it, and ufbx,
                        // Godot and Unity read it), beside where the joint sat at bind (its world).
                        let at_bind = world.get(&n.index()).copied().unwrap_or(Mat4::IDENTITY);
                        let to_joint = inverse_binds.get(j).copied().unwrap_or(Mat4::IDENTITY);
                        let bind = at_bind * to_joint.inverse();
                        let cluster = id();
                        objects.push(node(
                            "Deformer",
                            vec![Prop::I64(cluster), named(&name_of(&joint), "SubDeformer"), s("Cluster")],
                            vec![
                                node("Version", vec![Prop::I32(100)], vec![]),
                                node("UserData", vec![s(""), s("")], vec![]),
                                node("Indexes", vec![Prop::I32s(indexes)], vec![]),
                                node("Weights", vec![Prop::F64s(weights)], vec![]),
                                node("Transform", vec![matrix(to_joint)], vec![]),
                                node("TransformLink", vec![matrix(bind)], vec![]),
                            ],
                        ));
                        connections.push(node("C", vec![s("OO"), Prop::I64(cluster), Prop::I64(skin_id)], vec![]));
                        connections.push(node("C", vec![s("OO"), Prop::I64(model_of[&joint.index()]), Prop::I64(cluster)], vec![]));
                        deformers += 1;
                    }
                }
                gid
            }
        };
        connections.push(node("C", vec![s("OO"), Prop::I64(geometry_id), Prop::I64(model)], vec![]));
    }

    // Where each joint was bound, for the importers that read a pose.
    let mut pose_nodes: Vec<(i64, Mat4)> = Vec::new();
    for n in nodes.iter().filter(|n| skinned(n)) {
        let Some(skin) = n.skin() else { continue };
        let at_bind = world.get(&n.index()).copied().unwrap_or(Mat4::IDENTITY);
        let inverse_binds: Vec<Mat4> = skin.reader(|b| Some(&buffers[b.index()])).read_inverse_bind_matrices().map(|m| m.map(|m| Mat4::from_cols_array_2d(&m)).collect()).unwrap_or_default();
        pose_nodes.push((model_of[&n.index()], at_bind));
        for (j, joint) in skin.joints().enumerate() {
            let model = model_of[&joint.index()];
            if !pose_nodes.iter().any(|p| p.0 == model) {
                pose_nodes.push((model, at_bind * inverse_binds.get(j).copied().unwrap_or(Mat4::IDENTITY).inverse()));
            }
        }
    }
    let mut poses = 0;
    if !pose_nodes.is_empty() {
        let pose = id();
        let mut children = vec![node("Type", vec![s("BindPose")], vec![]), node("Version", vec![Prop::I32(100)], vec![]), node("NbPoseNodes", vec![Prop::I32(pose_nodes.len() as i32)], vec![])];
        for (model, m) in pose_nodes {
            children.push(node("PoseNode", vec![], vec![node("Node", vec![Prop::I64(model)], vec![]), node("Matrix", vec![matrix(m)], vec![])]));
        }
        objects.push(node("Pose", vec![Prop::I64(pose), named("Pose", "Pose"), s("BindPose")], children));
        poses = 1;
    }

    let made = material_objects(mesh, maps, &mesh_models, &mut id);
    objects.extend(made.objects);
    connections.extend(made.connections);
    let [stacks, layers, curve_nodes, curves] = animations(doc, buffers, &model_of, &mut id, &mut objects, &mut connections);
    let _ = model_name;

    let kinds: Vec<(&'static str, i32)> = [
        ("Model", nodes.len() as i32),
        ("NodeAttribute", attributes),
        ("Geometry", geometries),
        ("Material", mesh.materials.len() as i32),
        ("Texture", made.textures),
        ("Video", made.videos),
        ("Deformer", deformers),
        ("Pose", poses),
        ("AnimationStack", stacks),
        ("AnimationLayer", layers),
        ("AnimationCurveNode", curve_nodes),
        ("AnimationCurve", curves),
    ]
    .into_iter()
    .filter(|k| k.1 > 0)
    .collect();
    file_bytes(objects, connections, &kinds, &mut id)
}
