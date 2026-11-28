//! The FBX export of a model that came with a rig: its node tree, skeleton, skin weights and
//! animations written beside the mesh, so a skinned character leaves as one.
//!
//! The model is first patched into the glTF it came from (see [`crate::gltf_keep`], the same
//! file Export to Godot writes: painted UVs, vertices copied where an unwrap cut a seam) and that
//! is what is written out, node for node. A glTF joint's inverse bind matrix takes the mesh's own
//! space to the joint's; the FBX says the same with a cluster for each joint that holds the mesh's
//! world at bind and the joint's, so a reader that works out `inverse(joint) * mesh` gets that matrix.

use std::collections::{BTreeMap, HashMap};

use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};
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
    // What each mesh's shape keys are called (glTF keeps the names in the mesh's extras).
    let json = crate::gltf_keep::raw_json(&kept.glb)?;
    let names: HashMap<usize, Vec<String>> = json["meshes"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, m)| Some((i, m["extras"]["targetNames"].as_array()?.iter().map(|n| n.as_str().unwrap_or("").to_owned()).collect())))
        .collect();
    Ok(Ok(write_scene(&doc, &buffers, mesh, model_name, maps, &names)))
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

/// A shape key as FBX writes it: what each vertex moves by at full weight.
struct Shape {
    name: String,
    offsets: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    /// Where the key rests, 0 to 1.
    weight: f32,
}

struct Geometry {
    points: Vec<[f32; 3]>,
    /// Per corner of each triangle, three numbers.
    normals: Vec<f64>,
    uvs: Vec<f64>,
    /// The second UV set, one pair a vertex, when the mesh has one.
    uvs1: Option<Vec<f64>>,
    /// Vertex colours, four a vertex, when the mesh has them.
    colours: Option<Vec<f64>>,
    polygon: Vec<i32>,
    uv_index: Vec<i32>,
    tri_material: Vec<i32>,
    /// Up to eight a vertex: glTF's JOINTS_0 and JOINTS_1.
    joints: Vec<[u16; 8]>,
    weights: Vec<[f32; 8]>,
    shapes: Vec<Shape>,
}

/// One glTF mesh as FBX geometry: its primitives one after another, every vertex a point of its own
/// (a skin's weights belong to the vertex, which a seam may have copied).
/// `resting` is where a node holds the shape keys when it says so itself (that beats its mesh's).
fn geometry_of(mesh: &gltf::Mesh, buffers: &[gltf::buffer::Data], target_names: &[String], resting: Option<&[f32]>) -> Geometry {
    let mut g = Geometry { points: Vec::new(), normals: Vec::new(), uvs: Vec::new(), uvs1: None, colours: None, polygon: Vec::new(), uv_index: Vec::new(), tri_material: Vec::new(), joints: Vec::new(), weights: Vec::new(), shapes: Vec::new() };
    let prims: Vec<gltf::Primitive> = mesh.primitives().filter(|p| p.mode() == gltf::mesh::Mode::Triangles).collect();
    let readers: Vec<_> = prims.iter().map(|p| p.reader(|b| Some(&buffers[b.index()]))).collect();
    // A set is written when any primitive has it; one that doesn't gets zeros (or white).
    let any_uv1 = readers.iter().any(|r| r.read_tex_coords(1).is_some());
    let any_colour = readers.iter().any(|r| r.read_colors(0).is_some());
    let morphs = prims.iter().map(|p| p.morph_targets().len()).max().unwrap_or(0);
    let weights = resting.or(mesh.weights()).unwrap_or(&[]);
    for k in 0..morphs {
        g.shapes.push(Shape { name: target_names.get(k).cloned().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Key {}", k + 1)), offsets: Vec::new(), normals: None, weight: weights.get(k).copied().unwrap_or(0.0) });
    }
    if any_uv1 {
        g.uvs1 = Some(Vec::new());
    }
    if any_colour {
        g.colours = Some(Vec::new());
    }
    for (prim, reader) in prims.iter().zip(&readers) {
        let Some(positions) = reader.read_positions() else { continue };
        let base = g.points.len() as i32;
        let positions: Vec<[f32; 3]> = positions.collect();
        let n = positions.len();
        let normals: Vec<[f32; 3]> = reader.read_normals().map(|v| v.collect()).unwrap_or_else(|| vec![[0.0, 1.0, 0.0]; n]);
        let uvs: Vec<[f32; 2]> = reader.read_tex_coords(0).map(|v| v.into_f32().collect()).unwrap_or_else(|| vec![[0.0; 2]; n]);
        let mut joints: Vec<[u16; 8]> = vec![[0; 8]; n];
        let mut weights: Vec<[f32; 8]> = vec![[0.0; 8]; n];
        for set in 0..2 {
            let (Some(j), Some(w)) = (reader.read_joints(set), reader.read_weights(set)) else { continue };
            let (j, w): (Vec<[u16; 4]>, Vec<[f32; 4]>) = (j.into_u16().collect(), w.into_f32().collect());
            if j.len() == n && w.len() == n {
                for v in 0..n {
                    joints[v][set as usize * 4..set as usize * 4 + 4].copy_from_slice(&j[v]);
                    weights[v][set as usize * 4..set as usize * 4 + 4].copy_from_slice(&w[v]);
                }
            }
        }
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
        if let Some(out) = &mut g.uvs1 {
            match reader.read_tex_coords(1) {
                Some(t) => out.extend(t.into_f32().flat_map(|uv| [uv[0] as f64, 1.0 - uv[1] as f64])),
                None => out.extend(std::iter::repeat_n(0.0, n * 2)),
            }
        }
        if let Some(out) = &mut g.colours {
            match reader.read_colors(0) {
                // glTF colours are linear; an FBX holds them sRGB-encoded (as Blender writes and reads them). Alpha is no colour.
                Some(c) => out.extend(c.into_rgba_f32().flat_map(|c| [super::linear_to_srgb(c[0]), super::linear_to_srgb(c[1]), super::linear_to_srgb(c[2]), c[3]]).map(f64::from)),
                None => out.extend(std::iter::repeat_n(1.0, n * 4)),
            }
        }
        g.joints.extend(joints);
        g.weights.extend(weights);
        // Each shape key moves these same vertices (a primitive with fewer keys leaves the rest still).
        let mut moves = reader.read_morph_targets();
        for shape in &mut g.shapes {
            match moves.next() {
                Some((p, nrm, _)) => {
                    let p: Vec<[f32; 3]> = p.map(|p| p.collect()).unwrap_or_default();
                    shape.offsets.extend((0..n).map(|v| p.get(v).copied().unwrap_or([0.0; 3])));
                    if let Some(nrm) = nrm {
                        let nrm: Vec<[f32; 3]> = nrm.collect();
                        let all = shape.normals.get_or_insert_with(|| vec![[0.0; 3]; base as usize]);
                        all.extend((0..n).map(|v| nrm.get(v).copied().unwrap_or([0.0; 3])));
                    } else if let Some(all) = &mut shape.normals {
                        all.extend(std::iter::repeat_n([0.0; 3], n));
                    }
                }
                None => {
                    shape.offsets.extend(std::iter::repeat_n([0.0; 3], n));
                    if let Some(all) = &mut shape.normals {
                        all.extend(std::iter::repeat_n([0.0; 3], n));
                    }
                }
            }
        }
    }
    g
}

fn geometry_node(id: i64, name: &str, g: &Geometry, several_materials: bool) -> Node {
    let tri_material = if several_materials { g.tri_material.clone() } else { vec![0] };
    let layer_element = |kind: &str, index: i32| node("LayerElement", vec![], vec![node("Type", vec![s(kind)], vec![]), node("TypedIndex", vec![Prop::I32(index)], vec![])]);
    let uv_layer = |index: i32, name: &str, uvs: &[f64]| {
        node(
            "LayerElementUV",
            vec![Prop::I32(index)],
            vec![
                node("Version", vec![Prop::I32(101)], vec![]),
                node("Name", vec![s(name)], vec![]),
                node("MappingInformationType", vec![s("ByPolygonVertex")], vec![]),
                node("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                node("UV", vec![Prop::F64s(uvs.to_vec())], vec![]),
                node("UVIndex", vec![Prop::I32s(g.uv_index.clone())], vec![]),
            ],
        )
    };
    let mut children = vec![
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
        uv_layer(0, "UVMap", &g.uvs),
    ];
    if let Some(uvs1) = &g.uvs1 {
        children.push(uv_layer(1, "UVMap2", uvs1));
    }
    if let Some(colours) = &g.colours {
        children.push(node(
            "LayerElementColor",
            vec![Prop::I32(0)],
            vec![
                node("Version", vec![Prop::I32(101)], vec![]),
                node("Name", vec![s("Col")], vec![]),
                node("MappingInformationType", vec![s("ByPolygonVertex")], vec![]),
                node("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                node("Colors", vec![Prop::F64s(colours.clone())], vec![]),
                node("ColorIndex", vec![Prop::I32s(g.uv_index.clone())], vec![]),
            ],
        ));
    }
    children.push(node(
        "LayerElementMaterial",
        vec![Prop::I32(0)],
        vec![
            node("Version", vec![Prop::I32(101)], vec![]),
            node("Name", vec![s("")], vec![]),
            node("MappingInformationType", vec![s(if several_materials { "ByPolygon" } else { "AllSame" })], vec![]),
            node("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
            node("Materials", vec![Prop::I32s(tri_material)], vec![]),
        ],
    ));
    let mut first = vec![node("Version", vec![Prop::I32(100)], vec![]), layer_element("LayerElementNormal", 0), layer_element("LayerElementUV", 0)];
    if g.colours.is_some() {
        first.push(layer_element("LayerElementColor", 0));
    }
    first.push(layer_element("LayerElementMaterial", 0));
    children.push(node("Layer", vec![Prop::I32(0)], first));
    if g.uvs1.is_some() {
        // A layer holds one of each kind, so the second UV set gets a layer of its own.
        children.push(node("Layer", vec![Prop::I32(1)], vec![node("Version", vec![Prop::I32(100)], vec![]), layer_element("LayerElementUV", 1)]));
    }
    node("Geometry", vec![Prop::I64(id), named(name, "Geometry"), s("Mesh")], children)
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

/// How a curve gets from one key to the next.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Interp {
    Linear,
    /// Each key holds until the next.
    Step,
    /// A cubic spline: the keys carry the slopes that leave and arrive at them.
    Cubic,
}

/// The keys of one curve node: its times, and a value for each axis at each.
struct Keys {
    times: Vec<f32>,
    values: Vec<Vec3>,
    interp: Interp,
    /// For a cubic spline, each key's slope coming in and going out, per second.
    tangents: Option<(Vec<Vec3>, Vec<Vec3>)>,
}

/// FBX's key flags: how a key goes on to the next (constant, linear, or cubic with tangents
/// the file gives, which can break at each key).
const KEY_STEP: i32 = 0x2;
const KEY_LINEAR: i32 = 0x4;
const KEY_CUBIC: i32 = 0x8 | 0x400 | 0x800;

/// One keyed property: a curve node and a curve for each of its axes.
struct Property {
    label: &'static str,
    property: &'static str,
    axes: &'static [&'static str],
    default: Vec3,
}

const TRANSLATION: Property = Property { label: "T", property: "Lcl Translation", axes: &["d|X", "d|Y", "d|Z"], default: Vec3::ZERO };
const ROTATION: Property = Property { label: "R", property: "Lcl Rotation", axes: &["d|X", "d|Y", "d|Z"], default: Vec3::ZERO };
const SCALING: Property = Property { label: "S", property: "Lcl Scaling", axes: &["d|X", "d|Y", "d|Z"], default: Vec3::ONE };
/// A shape key's weight, in percent.
const SHAPE: Property = Property { label: "DeformPercent", property: "DeformPercent", axes: &["d|DeformPercent"], default: Vec3::ZERO };

/// One keyed property of an object, as FBX animation curves: a curve node and its curves.
fn animate(prop: &Property, target: i64, layer: i64, keys: &Keys, id: &mut dyn FnMut() -> i64, objects: &mut Vec<Node>, connections: &mut Vec<Node>, counts: &mut [i32; 2]) {
    let curve_node = id();
    objects.push(node(
        "AnimationCurveNode",
        vec![Prop::I64(curve_node), named(prop.label, "AnimCurveNode"), s("")],
        vec![node("Properties70", vec![], prop.axes.iter().zip(keys.values.first().copied().unwrap_or(prop.default).to_array()).map(|(n, v)| p(n, "Number", "", "A", vec![Prop::F64(v as f64)])).collect())],
    ));
    counts[0] += 1;
    connections.push(node("C", vec![s("OO"), Prop::I64(curve_node), Prop::I64(layer)], vec![]));
    connections.push(node("C", vec![s("OP"), Prop::I64(curve_node), Prop::I64(target), s(prop.property)], vec![]));
    let key_times: Vec<i64> = keys.times.iter().map(|&t| (t as f64 * KTIME).round() as i64).collect();
    let n = key_times.len();
    for (axis, name) in prop.axes.iter().enumerate() {
        let curve = id();
        let column: Vec<f32> = keys.values.iter().map(|v| v[axis]).collect();
        // One setting for every key when there are no tangents to carry; else one for each.
        let (flags, data, refs) = match (keys.interp, &keys.tangents) {
            (Interp::Cubic, Some((into, out))) => {
                let mut data = Vec::with_capacity(n * 4);
                for k in 0..n {
                    // The slope that leaves this key, and the one that arrives at the next.
                    data.extend([out[k][axis], into.get(k + 1).map_or(0.0, |t| t[axis]), 0.0, 0.0]);
                }
                (vec![KEY_CUBIC; n], data, vec![1; n])
            }
            (Interp::Step, _) => (vec![KEY_STEP], vec![0.0; 4], vec![n as i32]),
            _ => (vec![KEY_LINEAR], vec![0.0; 4], vec![n as i32]),
        };
        objects.push(node(
            "AnimationCurve",
            vec![Prop::I64(curve), named("", "AnimCurve"), s("")],
            vec![
                node("Default", vec![Prop::F64(column.first().copied().unwrap_or(0.0) as f64)], vec![]),
                node("KeyVer", vec![Prop::I32(4009)], vec![]),
                node("KeyTime", vec![Prop::I64s(key_times.clone())], vec![]),
                node("KeyValueFloat", vec![Prop::F32s(column)], vec![]),
                node("KeyAttrFlags", vec![Prop::I32s(flags)], vec![]),
                node("KeyAttrDataFloat", vec![Prop::F32s(data)], vec![]),
                node("KeyAttrRefCount", vec![Prop::I32s(refs)], vec![]),
            ],
        ));
        counts[1] += 1;
        connections.push(node("C", vec![s("OP"), Prop::I64(curve), Prop::I64(curve_node), s(name)], vec![]));
    }
}

/// A cubic spline between two keys at `s` (0 to 1 along the way): glTF's Hermite curve, `dt` seconds long.
fn hermite(v0: Vec4, out0: Vec4, v1: Vec4, in1: Vec4, dt: f32, s: f32) -> Vec4 {
    let (s2, s3) = (s * s, s * s * s);
    v0 * (2.0 * s3 - 3.0 * s2 + 1.0) + out0 * (dt * (s3 - 2.0 * s2 + s)) + v1 * (-2.0 * s3 + 3.0 * s2) + in1 * (dt * (s3 - s2))
}

/// Rotation keys as the Euler keys FBX has. Wide turns are split so a blend in Euler angles stays
/// close to the quaternion blend glTF means; a cubic spline is sampled, since its slopes are on the
/// quaternion and FBX's are on each angle; a step keeps its keys as they are (the turn is sudden).
fn rotation_keys(times: &[f32], quats: &[Vec4], tangents: Option<(&[Vec4], &[Vec4])>, interp: Interp) -> Keys {
    let mut t: Vec<f32> = Vec::new();
    let mut q: Vec<Quat> = Vec::new();
    for k in 0..quats.len() {
        if k > 0 && interp != Interp::Step {
            let (a, b) = (quats[k - 1], quats[k]);
            let (qa, qb) = (Quat::from_vec4(a).normalize(), Quat::from_vec4(b).normalize());
            let angle = 2.0 * qa.dot(if qa.dot(qb) < 0.0 { -qb } else { qb }).clamp(-1.0, 1.0).acos();
            let pieces = (angle / MAX_STEP).ceil().max(if interp == Interp::Cubic { 4.0 } else { 1.0 }) as usize;
            for j in 1..pieces {
                let f = j as f32 / pieces as f32;
                t.push(times[k - 1] + (times[k] - times[k - 1]) * f);
                q.push(match tangents {
                    Some((into, out)) => Quat::from_vec4(hermite(a, out[k - 1], b, into[k], times[k] - times[k - 1], f)).normalize(),
                    None => {
                        let b = if qa.dot(qb) < 0.0 { -qb } else { qb };
                        qa.slerp(b, f)
                    }
                });
            }
        }
        t.push(times[k]);
        q.push(Quat::from_vec4(quats[k]).normalize());
    }
    let mut e: Vec<Vec3> = q.iter().map(|&q| euler(q)).collect();
    for k in 1..e.len() {
        for axis in 0..3 {
            let turns = ((e[k - 1][axis] - e[k][axis]) / 360.0).round();
            e[k][axis] += turns * 360.0;
        }
    }
    // What was sampled is a line from key to key.
    Keys { times: t, values: e, interp: if interp == Interp::Step { Interp::Step } else { Interp::Linear }, tangents: None }
}

/// The animations, as stacks of layers of curves on the models and the shape keys.
fn animations(doc: &gltf::Document, buffers: &[gltf::buffer::Data], model_of: &HashMap<usize, i64>, shape_channels: &HashMap<usize, Vec<i64>>, id: &mut dyn FnMut() -> i64, objects: &mut Vec<Node>, connections: &mut Vec<Node>) -> [i32; 4] {
    let mut counts = [0i32; 2];
    let mut stacks = 0;
    for anim in doc.animations() {
        // Per node, property and (for shape keys) key, its keys.
        let mut keyed: BTreeMap<(usize, &'static str, usize), Keys> = BTreeMap::new();
        for ch in anim.channels() {
            let property = ch.target().property();
            let path = match property {
                gltf::animation::Property::Translation => "translation",
                gltf::animation::Property::Rotation => "rotation",
                gltf::animation::Property::Scale => "scale",
                gltf::animation::Property::MorphTargetWeights => "weights",
            };
            let node_index = ch.target().node().index();
            let reader = ch.reader(|b| Some(&buffers[b.index()]));
            let Some(times) = reader.read_inputs().map(|t| t.collect::<Vec<f32>>()) else { continue };
            let Some(outputs) = reader.read_outputs() else { continue };
            if times.is_empty() {
                continue;
            }
            let interp = match ch.sampler().interpolation() {
                gltf::animation::Interpolation::Linear => Interp::Linear,
                gltf::animation::Interpolation::Step => Interp::Step,
                gltf::animation::Interpolation::CubicSpline => Interp::Cubic,
            };
            let flat: Vec<f32> = match outputs {
                gltf::animation::util::ReadOutputs::Translations(v) => v.flatten().collect(),
                gltf::animation::util::ReadOutputs::Scales(v) => v.flatten().collect(),
                gltf::animation::util::ReadOutputs::Rotations(v) => v.into_f32().flatten().collect(),
                gltf::animation::util::ReadOutputs::MorphTargetWeights(v) => v.into_f32().collect(),
            };
            // A cubic spline keeps three of each per key: the slope in, the value, the slope out.
            let spline = if interp == Interp::Cubic { 3 } else { 1 };
            let width = match property {
                gltf::animation::Property::Translation | gltf::animation::Property::Scale => 3,
                gltf::animation::Property::Rotation => 4,
                gltf::animation::Property::MorphTargetWeights => flat.len() / (times.len() * spline),
            };
            if width == 0 || flat.len() != times.len() * spline * width {
                continue;
            }
            let per_key = width * spline;
            let value = |k: usize, j: usize| flat[k * per_key + if spline == 3 { width } else { 0 } + j];
            let slope_in = |k: usize, j: usize| flat[k * per_key + j];
            let slope_out = |k: usize, j: usize| flat[k * per_key + 2 * width + j];
            let n = times.len();
            if path == "rotation" {
                let vec4 = |f: &dyn Fn(usize, usize) -> f32| -> Vec<Vec4> { (0..n).map(|k| Vec4::new(f(k, 0), f(k, 1), f(k, 2), f(k, 3))).collect() };
                let quats = vec4(&value);
                let tangents = (interp == Interp::Cubic).then(|| (vec4(&slope_in), vec4(&slope_out)));
                keyed.insert((node_index, path, 0), rotation_keys(&times, &quats, tangents.as_ref().map(|(a, b)| (&a[..], &b[..])), interp));
            } else if path == "weights" {
                // A weights channel moves every shape key at once; FBX has a curve for each, in percent.
                for j in 0..width {
                    let values: Vec<Vec3> = (0..n).map(|k| Vec3::new(value(k, j) * 100.0, 0.0, 0.0)).collect();
                    let tangents = (interp == Interp::Cubic).then(|| ((0..n).map(|k| Vec3::new(slope_in(k, j) * 100.0, 0.0, 0.0)).collect(), (0..n).map(|k| Vec3::new(slope_out(k, j) * 100.0, 0.0, 0.0)).collect()));
                    keyed.insert((node_index, path, j), Keys { times: times.clone(), values, interp, tangents });
                }
            } else {
                let vec3 = |f: &dyn Fn(usize, usize) -> f32| -> Vec<Vec3> { (0..n).map(|k| Vec3::new(f(k, 0), f(k, 1), f(k, 2))).collect() };
                let tangents = (interp == Interp::Cubic).then(|| (vec3(&slope_in), vec3(&slope_out)));
                keyed.insert((node_index, path, 0), Keys { times, values: vec3(&value), interp, tangents });
            }
        }
        if keyed.is_empty() {
            continue;
        }
        let (start, stop) = keyed.values().fold((f32::MAX, f32::MIN), |(lo, hi), k| (lo.min(k.times[0]), hi.max(k.times[k.times.len() - 1])));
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
        for ((target, path, which), keys) in &keyed {
            let (prop, object) = match *path {
                "translation" => (&TRANSLATION, model_of.get(target)),
                "rotation" => (&ROTATION, model_of.get(target)),
                "scale" => (&SCALING, model_of.get(target)),
                _ => (&SHAPE, shape_channels.get(target).and_then(|c| c.get(*which))),
            };
            let Some(&object) = object else { continue };
            animate(prop, object, layer, keys, id, objects, connections, &mut counts);
        }
    }
    [stacks, stacks, counts[0], counts[1]]
}

fn write_scene(doc: &gltf::Document, buffers: &[gltf::buffer::Data], mesh: &Mesh, model_name: &str, maps: &[MaterialMaps], target_names: &HashMap<usize, Vec<String>>) -> Vec<u8> {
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
    let mut split = 0;
    let several = mesh.materials.len() > 1;
    let mut geometries = 0;
    let mut attributes = 0;
    let mut deformers = 0;
    let mut shared: HashMap<usize, i64> = HashMap::new();
    // The blend channel of each shape key of a geometry, and the nodes that draw it.
    let mut shape_channels: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut channels_of_mesh: HashMap<i64, Vec<i64>> = HashMap::new();

    for n in &nodes {
        let model = model_of[&n.index()];
        let is_joint = joint_nodes.contains(&n.index());
        let kind = if is_joint { "LimbNode" } else if n.mesh().is_some() { "Mesh" } else { "Null" };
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
        // A bone that is itself a mesh: a limb is no mesh in FBX, so the mesh hangs from it as a
        // model of its own (which is how Blender and Godot attach a mesh to a bone too).
        let model = if is_joint {
            let own = id();
            objects.push(node("Model", vec![Prop::I64(own), named(&format!("{} mesh", name_of(n)), "Model"), s("Mesh")], vec![node("Version", vec![Prop::I32(232)], vec![]), node("Properties70", vec![], vec![p("InheritType", "enum", "", "", vec![Prop::I32(1)])])]));
            connections.push(node("C", vec![s("OO"), Prop::I64(own), Prop::I64(model)], vec![]));
            split += 1;
            own
        } else {
            model
        };
        mesh_models.push(model);
        // A rigid mesh is one geometry however many nodes use it; a skinned one is its own, and so is
        // one with shape keys, since each node weighs its keys by itself (a blend channel is the geometry's).
        let morphs = gmesh.primitives().any(|p| p.morph_targets().len() > 0);
        let own = n.skin().is_some() || morphs;
        let geometry_id = match (own, shared.get(&gmesh.index())) {
            (false, Some(&g)) => g,
            _ => {
                let g = geometry_of(&gmesh, buffers, target_names.get(&gmesh.index()).map_or(&[][..], |v| &v[..]), n.weights());
                let gid = id();
                objects.push(geometry_node(gid, gmesh.name().unwrap_or(&name_of(n)), &g, several));
                geometries += 1;
                if !g.shapes.is_empty() {
                    let blend = id();
                    objects.push(node("Deformer", vec![Prop::I64(blend), named(gmesh.name().unwrap_or("Shape keys"), "Deformer"), s("BlendShape")], vec![node("Version", vec![Prop::I32(100)], vec![])]));
                    connections.push(node("C", vec![s("OO"), Prop::I64(blend), Prop::I64(gid)], vec![]));
                    deformers += 1;
                    let mut channels = Vec::new();
                    for shape in &g.shapes {
                        // Only the vertices a key moves are listed, as FBX has them.
                        let moved: Vec<usize> = (0..shape.offsets.len()).filter(|&v| shape.offsets[v] != [0.0; 3] || shape.normals.as_ref().is_some_and(|n| n[v] != [0.0; 3])).collect();
                        let (shape_id, channel) = (id(), id());
                        let mut children = vec![
                            node("Version", vec![Prop::I32(100)], vec![]),
                            node("Indexes", vec![Prop::I32s(moved.iter().map(|&v| v as i32).collect())], vec![]),
                            node("Vertices", vec![Prop::F64s(moved.iter().flat_map(|&v| shape.offsets[v].map(f64::from)).collect())], vec![]),
                        ];
                        if let Some(normals) = &shape.normals {
                            children.push(node("Normals", vec![Prop::F64s(moved.iter().flat_map(|&v| normals[v].map(f64::from)).collect())], vec![]));
                        }
                        objects.push(node("Geometry", vec![Prop::I64(shape_id), named(&shape.name, "Geometry"), s("Shape")], children));
                        objects.push(node(
                            "Deformer",
                            vec![Prop::I64(channel), named(&shape.name, "SubDeformer"), s("BlendShapeChannel")],
                            vec![
                                node("Version", vec![Prop::I32(100)], vec![]),
                                node("Properties70", vec![], vec![p("DeformPercent", "Number", "", "A", vec![Prop::F64(shape.weight as f64 * 100.0)])]),
                                node("FullWeights", vec![Prop::F64s(vec![100.0])], vec![]),
                            ],
                        ));
                        connections.push(node("C", vec![s("OO"), Prop::I64(shape_id), Prop::I64(channel)], vec![]));
                        connections.push(node("C", vec![s("OO"), Prop::I64(channel), Prop::I64(blend)], vec![]));
                        geometries += 1;
                        deformers += 1;
                        channels.push(channel);
                    }
                    channels_of_mesh.insert(gid, channels);
                }
                if !own {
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
                            for k in 0..8 {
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
        if let Some(channels) = channels_of_mesh.get(&geometry_id) {
            shape_channels.insert(n.index(), channels.clone());
        }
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
    let [stacks, layers, curve_nodes, curves] = animations(doc, buffers, &model_of, &shape_channels, &mut id, &mut objects, &mut connections);
    let _ = model_name;

    let kinds: Vec<(&'static str, i32)> = [
        ("Model", nodes.len() as i32 + split),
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
