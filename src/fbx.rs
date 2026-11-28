//! The model as a binary FBX (version 7.4), for Unity, Unreal and Godot: the mesh with its
//! normals, UVs and a material per texture set, each material pointing at its exported colour
//! and normal maps beside it. Written here rather than through Autodesk's SDK; the layout
//! follows Blender's exporter, which those engines all read.
//!
//! Metres, Y up, as glTF: the file says one unit is 100 cm, so Unreal (centimetres) and Unity
//! (metres) both bring it in at its real size.

use std::path::Path;

use anyhow::Result;

use crate::mesh::Mesh;

mod rig;

/// The maps a material points at, as file names beside the FBX.
#[derive(Clone, Debug, Default)]
pub struct MaterialMaps {
    pub colour: Option<String>,
    pub normal: Option<String>,
    /// Where it glows (the colour times its glow, sRGB); the material then glows by [`crate::export::GLOW_STRENGTH`].
    pub emission: Option<String>,
}

/// An sRGB-encoded channel as linear light. FBX files hold vertex colours the first way (as
/// Blender writes them, and reads them back by default) and glTF the second.
pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light as an sRGB-encoded channel.
pub(crate) fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

enum Prop {
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    Str(Vec<u8>),
    Raw(Vec<u8>),
    I32s(Vec<i32>),
    F64s(Vec<f64>),
    I64s(Vec<i64>),
    F32s(Vec<f32>),
}

struct Node {
    name: &'static str,
    props: Vec<Prop>,
    children: Vec<Node>,
}

fn node(name: &'static str, props: Vec<Prop>, children: Vec<Node>) -> Node {
    Node { name, props, children }
}

fn s(v: &str) -> Prop {
    Prop::Str(v.as_bytes().to_vec())
}

/// An object's name and class, as FBX keeps them: "name\0\1Class".
fn named(name: &str, class: &str) -> Prop {
    let mut b = name.as_bytes().to_vec();
    b.extend_from_slice(b"\x00\x01");
    b.extend_from_slice(class.as_bytes());
    Prop::Str(b)
}

/// A typed property in a Properties70 block.
fn p(name: &str, kind: &str, label: &str, flags: &str, values: Vec<Prop>) -> Node {
    let mut props = vec![s(name), s(kind), s(label), s(flags)];
    props.extend(values);
    node("P", props, vec![])
}

fn write_prop(out: &mut Vec<u8>, prop: &Prop) {
    let array = |out: &mut Vec<u8>, code: u8, len: usize, bytes: &[u8]| {
        out.push(code);
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // not compressed
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    };
    match prop {
        Prop::Bool(v) => out.extend_from_slice(&[b'C', *v as u8]),
        Prop::I32(v) => {
            out.push(b'I');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::I64(v) => {
            out.push(b'L');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::F64(v) => {
            out.push(b'D');
            out.extend_from_slice(&v.to_le_bytes());
        }
        Prop::Str(b) | Prop::Raw(b) => {
            out.push(if matches!(prop, Prop::Str(_)) { b'S' } else { b'R' });
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
        Prop::I32s(v) => array(out, b'i', v.len(), &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()),
        Prop::F64s(v) => array(out, b'd', v.len(), &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()),
        Prop::I64s(v) => array(out, b'l', v.len(), &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()),
        Prop::F32s(v) => array(out, b'f', v.len(), &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()),
    }
}

/// A node record: where it ends, how many properties and their length, its name, the
/// properties, then its children closed by an empty record.
fn write_node(out: &mut Vec<u8>, n: &Node) {
    let start = out.len();
    out.extend_from_slice(&[0u8; 12]);
    out.push(n.name.len() as u8);
    out.extend_from_slice(n.name.as_bytes());
    let props_start = out.len();
    for prop in &n.props {
        write_prop(out, prop);
    }
    let props_len = out.len() - props_start;
    if !n.children.is_empty() || n.props.is_empty() {
        for c in &n.children {
            write_node(out, c);
        }
        out.extend_from_slice(&[0u8; 13]);
    }
    let end = out.len() as u32;
    out[start..start + 4].copy_from_slice(&end.to_le_bytes());
    out[start + 4..start + 8].copy_from_slice(&(n.props.len() as u32).to_le_bytes());
    out[start + 8..start + 12].copy_from_slice(&(props_len as u32).to_le_bytes());
}

const VERSION: u32 = 7400;
/// The file id, creation time and footer id Blender writes together: the SDK checks that they
/// agree with each other, not what they are.
const FILE_ID: &[u8] = b"\x28\xb3\x2a\xeb\xb6\x24\xcc\xc2\xbf\xc8\xb0\x2a\xa9\x2b\xfc\xf1";
const CREATION: &str = "1970-01-01 10:00:00:000";
const FOOT_ID: &[u8] = b"\xfa\xbc\xab\x09\xd0\xc8\xd4\x66\xb1\x76\xfb\x83\x1c\xf7\x26\x7e";
const FOOT_MAGIC: &[u8] = b"\xf8\x5a\x8c\x6a\xde\xf5\xd9\x7e\xec\xe9\x0c\xe3\x75\x8f\x29\x0b";

/// The FBX's bytes. `maps` has an entry per material of the mesh.
pub fn encode(mesh: &Mesh, model_name: &str, maps: &[MaterialMaps]) -> Vec<u8> {
    // Corners that share a position are one control point, as modelling tools expect.
    let mut points: Vec<[f32; 3]> = Vec::new();
    let mut point_of = Vec::with_capacity(mesh.vertices.len());
    let mut seen: std::collections::HashMap<[u32; 3], i32> = Default::default();
    for v in &mesh.vertices {
        let key = v.pos.map(f32::to_bits);
        let i = *seen.entry(key).or_insert_with(|| {
            points.push(v.pos);
            points.len() as i32 - 1
        });
        point_of.push(i);
    }
    let mut polygon = Vec::with_capacity(mesh.indices.len());
    let mut normals = Vec::with_capacity(mesh.indices.len() * 3);
    let mut uv_index = Vec::with_capacity(mesh.indices.len());
    for tri in mesh.indices.chunks_exact(3) {
        for (k, &i) in tri.iter().enumerate() {
            let pt = point_of[i as usize];
            // The last corner of each polygon is written as -(index + 1).
            polygon.push(if k == 2 { !pt } else { pt });
            normals.extend(mesh.vertices[i as usize].normal.map(f64::from));
            uv_index.push(i as i32);
        }
    }
    // FBX puts v = 0 at the bottom; Umber uses top-left.
    let uvs: Vec<f64> = mesh.vertices.iter().flat_map(|v| [v.uv[0] as f64, 1.0 - v.uv[1] as f64]).collect();
    let mut tri_material = vec![0i32; mesh.indices.len() / 3];
    let tris = tri_material.len();
    for sub in &mesh.submeshes {
        let (a, b) = (sub.index_start as usize / 3, (sub.index_start + sub.index_count) as usize / 3);
        for m in &mut tri_material[a.min(tris)..b.min(tris)] {
            *m = sub.material as i32;
        }
    }

    // Object ids: anything unique and non-zero (0 is the scene's root).
    let mut next_id = 1_000_000i64;
    let mut id = || {
        next_id += 1;
        next_id
    };
    let (model_id, geometry_id) = (id(), id());
    let name = if model_name.is_empty() { "Model" } else { model_name };

    let geometry = node(
        "Geometry",
        vec![Prop::I64(geometry_id), named(name, "Geometry"), s("Mesh")],
        vec![
            node("Properties70", vec![], vec![]),
            node("GeometryVersion", vec![Prop::I32(124)], vec![]),
            node("Vertices", vec![Prop::F64s(points.iter().flat_map(|p| p.map(f64::from)).collect())], vec![]),
            node("PolygonVertexIndex", vec![Prop::I32s(polygon)], vec![]),
            node(
                "LayerElementNormal",
                vec![Prop::I32(0)],
                vec![
                    node("Version", vec![Prop::I32(101)], vec![]),
                    node("Name", vec![s("")], vec![]),
                    node("MappingInformationType", vec![s("ByPolygonVertex")], vec![]),
                    node("ReferenceInformationType", vec![s("Direct")], vec![]),
                    node("Normals", vec![Prop::F64s(normals)], vec![]),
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
                    node("UV", vec![Prop::F64s(uvs)], vec![]),
                    node("UVIndex", vec![Prop::I32s(uv_index)], vec![]),
                ],
            ),
            node(
                "LayerElementMaterial",
                vec![Prop::I32(0)],
                vec![
                    node("Version", vec![Prop::I32(101)], vec![]),
                    node("Name", vec![s("")], vec![]),
                    node("MappingInformationType", vec![s(if mesh.materials.len() > 1 { "ByPolygon" } else { "AllSame" })], vec![]),
                    node("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                    node("Materials", vec![Prop::I32s(if mesh.materials.len() > 1 { tri_material } else { vec![0] })], vec![]),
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
    );
    let model = node(
        "Model",
        vec![Prop::I64(model_id), named(name, "Model"), s("Mesh")],
        vec![
            node("Version", vec![Prop::I32(232)], vec![]),
            node(
                "Properties70",
                vec![],
                vec![p("InheritType", "enum", "", "", vec![Prop::I32(1)]), p("DefaultAttributeIndex", "int", "Integer", "", vec![Prop::I32(0)])],
            ),
            node("MultiLayer", vec![Prop::I32(0)], vec![]),
            node("MultiTake", vec![Prop::I32(0)], vec![]),
            node("Shading", vec![Prop::Bool(true)], vec![]),
            node("Culling", vec![s("CullingOff")], vec![]),
        ],
    );

    let mut objects = vec![geometry, model];
    let mut connections = vec![
        node("C", vec![s("OO"), Prop::I64(model_id), Prop::I64(0)], vec![]),
        node("C", vec![s("OO"), Prop::I64(geometry_id), Prop::I64(model_id)], vec![]),
    ];
    let made = material_objects(mesh, maps, &[model_id], &mut id);
    objects.extend(made.objects);
    connections.extend(made.connections);
    let materials = mesh.materials.len() as i32;
    file_bytes(objects, connections, &[("Model", 1), ("Geometry", 1), ("Material", materials), ("Texture", made.textures), ("Video", made.videos)], &mut id)
}

/// The materials and the pictures they point at, as objects, and the connections that put each
/// material on every model in `models` (a model numbers its materials in the order they connect).
struct MaterialObjects {
    objects: Vec<Node>,
    connections: Vec<Node>,
    textures: i32,
    videos: i32,
}

fn material_objects(mesh: &Mesh, maps: &[MaterialMaps], models: &[i64], id: &mut dyn FnMut() -> i64) -> MaterialObjects {
    let mut objects = Vec::new();
    let mut connections = Vec::new();
    let (mut textures, mut videos) = (0, 0);
    for (i, material) in mesh.materials.iter().enumerate() {
        let material_id = id();
        let c = material.base_color;
        let mut properties = vec![
            p("DiffuseColor", "Color", "", "A", vec![Prop::F64(c[0] as f64), Prop::F64(c[1] as f64), Prop::F64(c[2] as f64)]),
            p("DiffuseFactor", "Number", "", "A", vec![Prop::F64(1.0)]),
            p("SpecularColor", "Color", "", "A", vec![Prop::F64(0.2), Prop::F64(0.2), Prop::F64(0.2)]),
            p("ShininessExponent", "Number", "", "A", vec![Prop::F64(((1.0 - material.roughness as f64) * 100.0).max(2.0))]),
        ];
        // Glow: a map is the colour and the engines' strength goes in the factor (as the glTF has it);
        // a file's flat glow is its colour, its strength beyond 1 in the factor, as Blender reads them.
        let mapped = maps.get(i).is_some_and(|m| m.emission.is_some());
        if mapped {
            properties.push(p("EmissiveColor", "Color", "", "A", vec![Prop::F64(1.0), Prop::F64(1.0), Prop::F64(1.0)]));
            properties.push(p("EmissiveFactor", "Number", "", "A", vec![Prop::F64(crate::export::GLOW_STRENGTH as f64)]));
        } else if material.emissive_flat {
            let strength = material.emissive.iter().copied().fold(1.0f32, f32::max);
            let e = material.emissive.map(|v| (v / strength) as f64);
            properties.push(p("EmissiveColor", "Color", "", "A", vec![Prop::F64(e[0]), Prop::F64(e[1]), Prop::F64(e[2])]));
            properties.push(p("EmissiveFactor", "Number", "", "A", vec![Prop::F64(strength as f64)]));
        }
        objects.push(node(
            "Material",
            vec![Prop::I64(material_id), named(&material.name, "Material"), s("")],
            vec![
                node("Version", vec![Prop::I32(102)], vec![]),
                node("ShadingModel", vec![s("phong")], vec![]),
                node("MultiLayer", vec![Prop::I32(0)], vec![]),
                node("Properties70", vec![], properties),
            ],
        ));
        for &model_id in models {
            connections.push(node("C", vec![s("OO"), Prop::I64(material_id), Prop::I64(model_id)], vec![]));
        }
        let Some(m) = maps.get(i) else { continue };
        for (file, slot) in [(&m.colour, "DiffuseColor"), (&m.normal, "NormalMap"), (&m.emission, "EmissiveColor")] {
            let Some(file) = file else { continue };
            let (texture_id, video_id) = (id(), id());
            let label = format!("{}_{}", material.name, match slot {
                "NormalMap" => "normal",
                "EmissiveColor" => "emission",
                _ => "colour",
            });
            objects.push(node(
                "Video",
                vec![Prop::I64(video_id), named(&label, "Video"), s("Clip")],
                vec![
                    node("Type", vec![s("Clip")], vec![]),
                    node("Properties70", vec![], vec![p("Path", "KString", "XRefUrl", "", vec![s(file)])]),
                    node("UseMipMap", vec![Prop::I32(0)], vec![]),
                    node("Filename", vec![s(file)], vec![]),
                    node("RelativeFilename", vec![s(file)], vec![]),
                ],
            ));
            objects.push(node(
                "Texture",
                vec![Prop::I64(texture_id), named(&label, "Texture"), s("")],
                vec![
                    node("Type", vec![s("TextureVideoClip")], vec![]),
                    node("Version", vec![Prop::I32(202)], vec![]),
                    node("TextureName", vec![named(&label, "Texture")], vec![]),
                    node("Properties70", vec![], vec![p("UseMaterial", "bool", "", "", vec![Prop::I32(1)])]),
                    node("Media", vec![named(&label, "Video")], vec![]),
                    node("FileName", vec![s(file)], vec![]),
                    node("RelativeFilename", vec![s(file)], vec![]),
                    node("ModelUVTranslation", vec![Prop::F64(0.0), Prop::F64(0.0)], vec![]),
                    node("ModelUVScaling", vec![Prop::F64(1.0), Prop::F64(1.0)], vec![]),
                    node("Texture_Alpha_Source", vec![s("None")], vec![]),
                    node("Cropping", vec![Prop::I32(0), Prop::I32(0), Prop::I32(0), Prop::I32(0)], vec![]),
                ],
            ));
            connections.push(node("C", vec![s("OO"), Prop::I64(video_id), Prop::I64(texture_id)], vec![]));
            connections.push(node("C", vec![s("OP"), Prop::I64(texture_id), Prop::I64(material_id), s(slot)], vec![]));
            textures += 1;
            videos += 1;
        }
    }
    MaterialObjects { objects, connections, textures, videos }
}

/// The whole file around its objects and connections: header, global settings (metres, Y up), the
/// document, the definitions (a count for each kind of object) and the footer.
fn file_bytes(objects: Vec<Node>, connections: Vec<Node>, kinds: &[(&'static str, i32)], id: &mut dyn FnMut() -> i64) -> Vec<u8> {
    let count = |kind: &'static str, n: i32| node("ObjectType", vec![s(kind)], vec![node("Count", vec![Prop::I32(n)], vec![])]);
    let total: i32 = 1 + kinds.iter().map(|k| k.1).sum::<i32>();
    let kind_nodes: Vec<Node> = kinds.iter().map(|&(k, n)| count(k, n)).collect();
    let document_id = id();
    let top = vec![
        node(
            "FBXHeaderExtension",
            vec![],
            vec![
                node("FBXHeaderVersion", vec![Prop::I32(1003)], vec![]),
                node("FBXVersion", vec![Prop::I32(VERSION as i32)], vec![]),
                node("EncryptionType", vec![Prop::I32(0)], vec![]),
                node(
                    "CreationTimeStamp",
                    vec![],
                    vec![
                        node("Version", vec![Prop::I32(1000)], vec![]),
                        node("Year", vec![Prop::I32(1970)], vec![]),
                        node("Month", vec![Prop::I32(1)], vec![]),
                        node("Day", vec![Prop::I32(1)], vec![]),
                        node("Hour", vec![Prop::I32(10)], vec![]),
                        node("Minute", vec![Prop::I32(0)], vec![]),
                        node("Second", vec![Prop::I32(0)], vec![]),
                        node("Millisecond", vec![Prop::I32(0)], vec![]),
                    ],
                ),
                node("Creator", vec![s("Umber")], vec![]),
            ],
        ),
        node("FileId", vec![Prop::Raw(FILE_ID.to_vec())], vec![]),
        node("CreationTime", vec![s(CREATION)], vec![]),
        node("Creator", vec![s("Umber")], vec![]),
        node(
            "GlobalSettings",
            vec![],
            vec![
                node("Version", vec![Prop::I32(1000)], vec![]),
                node(
                    "Properties70",
                    vec![],
                    vec![
                        p("UpAxis", "int", "Integer", "", vec![Prop::I32(1)]),
                        p("UpAxisSign", "int", "Integer", "", vec![Prop::I32(1)]),
                        p("FrontAxis", "int", "Integer", "", vec![Prop::I32(2)]),
                        p("FrontAxisSign", "int", "Integer", "", vec![Prop::I32(1)]),
                        p("CoordAxis", "int", "Integer", "", vec![Prop::I32(0)]),
                        p("CoordAxisSign", "int", "Integer", "", vec![Prop::I32(1)]),
                        p("OriginalUpAxis", "int", "Integer", "", vec![Prop::I32(1)]),
                        p("OriginalUpAxisSign", "int", "Integer", "", vec![Prop::I32(1)]),
                        p("UnitScaleFactor", "double", "Number", "", vec![Prop::F64(100.0)]),
                        p("OriginalUnitScaleFactor", "double", "Number", "", vec![Prop::F64(100.0)]),
                    ],
                ),
            ],
        ),
        node(
            "Documents",
            vec![],
            vec![
                node("Count", vec![Prop::I32(1)], vec![]),
                node(
                    "Document",
                    vec![Prop::I64(document_id), s(""), s("Scene")],
                    vec![
                        node("Properties70", vec![], vec![p("SourceObject", "object", "", "", vec![]), p("ActiveAnimStackName", "KString", "", "", vec![s("")])]),
                        node("RootNode", vec![Prop::I64(0)], vec![]),
                    ],
                ),
            ],
        ),
        node("References", vec![], vec![]),
        node(
            "Definitions",
            vec![],
            [node("Version", vec![Prop::I32(100)], vec![]), node("Count", vec![Prop::I32(total)], vec![]), count("GlobalSettings", 1)].into_iter().chain(kind_nodes).collect(),
        ),
        node("Objects", vec![], objects),
        node("Connections", vec![], connections),
    ];

    let mut out = Vec::new();
    out.extend_from_slice(b"Kaydara FBX Binary  \x00\x1a\x00");
    out.extend_from_slice(&VERSION.to_le_bytes());
    for n in &top {
        write_node(&mut out, n);
    }
    out.extend_from_slice(&[0u8; 13]);
    // The footer: its id, padding to a 16-byte boundary, the version, then the magic.
    out.extend_from_slice(FOOT_ID);
    out.extend_from_slice(&[0u8; 4]);
    let ofs = out.len() & 0x0f;
    let pad = if ofs == 0 { 16 } else { 16 - ofs };
    out.extend(std::iter::repeat_n(0u8, pad));
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&[0u8; 120]);
    out.extend_from_slice(FOOT_MAGIC);
    out
}

pub fn write(path: &Path, mesh: &Mesh, model_name: &str, maps: &[MaterialMaps]) -> Result<Option<String>> {
    // A model that came from a file with a rig leaves with it; any other as the mesh alone.
    let (bytes, note) = match rig::encode(mesh, model_name, maps) {
        Ok(Ok(bytes)) => (bytes, None),
        Ok(Err(note)) => (encode(mesh, model_name, maps), note),
        Err(e) => {
            log::warn!("Couldn't write the rig of {} to the FBX: {e:#}", mesh.name);
            (encode(mesh, model_name, maps), Some(format!("{} went out as a static mesh: Umber couldn't copy its rig ({e:#}).", if mesh.name.is_empty() { "The model" } else { &mesh.name })))
        }
    };
    let tmp = path.with_extension("fbx.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A two-material model goes out and comes back through the FBX reader Umber (and Godot)
    /// use, with its shape, UVs and materials, and its maps named.
    #[test]
    fn round_trips_through_ufbx() {
        // A cube whose first three faces are wood and the rest metal.
        let mut mesh = crate::mesh::cube();
        mesh.name = "crate".into();
        mesh.materials = vec![crate::mesh::Material::named("wood"), crate::mesh::Material::named("metal")];
        mesh.submeshes = vec![
            crate::mesh::Submesh { material: 0, index_start: 0, index_count: 18 },
            crate::mesh::Submesh { material: 1, index_start: 18, index_count: 18 },
        ];
        let maps = vec![
            MaterialMaps { colour: Some("crate_wood_albedo.png".into()), normal: Some("crate_wood_normal.png".into()), emission: Some("crate_wood_emission.png".into()) },
            MaterialMaps { colour: Some("crate_metal_albedo.png".into()), normal: None, emission: None },
        ];
        let bytes = encode(&mesh, "crate", &maps);
        let dir = std::env::temp_dir().join(format!("umber-fbx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crate.fbx");
        std::fs::write(&path, &bytes).unwrap();

        let back = crate::mesh::load(&path).expect("the FBX reads back");
        assert_eq!(back.triangle_count(), mesh.triangle_count());
        assert_eq!(back.materials.len(), 2);
        let (lo, hi) = back.bounds();
        let (lo0, hi0) = mesh.bounds();
        assert!((lo - lo0).length() < 1e-4 && (hi - hi0).length() < 1e-4, "same size and place: {lo:?} {hi:?}");
        assert!(back.has_uvs);
        let uv_sum = |m: &Mesh| m.vertices.iter().map(|v| v.uv[0] + 3.0 * v.uv[1]).sum::<f32>() / m.vertices.len() as f32;
        assert!((uv_sum(&back) - uv_sum(&mesh)).abs() < 1e-3);

        let scene = ufbx::load_file(path.to_str().unwrap(), ufbx::LoadOpts::default()).expect("ufbx reads it");
        let names: Vec<String> = scene.textures.iter().map(|t| t.relative_filename.to_string()).collect();
        assert!(names.contains(&"crate_wood_normal.png".to_string()), "{names:?}");
        assert!(names.contains(&"crate_wood_emission.png".to_string()), "{names:?}");
        assert_eq!(names.len(), 4);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Glow goes out as Blender writes it (the colour, the strength in the factor) and a glow map as
    /// the emission texture, so Blender, Godot and Umber itself read it back as glow.
    #[test]
    fn glow_goes_out_with_the_material() {
        let dir = std::env::temp_dir().join(format!("umber-fbx-glow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut mesh = crate::mesh::cube();
        mesh.name = "lamp".into();
        let mut flat = crate::mesh::Material::named("flat");
        flat.emissive = [3.0, 1.5, 0.0];
        flat.emissive_flat = true;
        let mut dim = crate::mesh::Material::named("dim");
        dim.emissive = [0.5, 0.25, 0.0];
        dim.emissive_flat = true;
        mesh.materials = vec![flat, dim, crate::mesh::Material::named("mapped"), crate::mesh::Material::named("dark")];
        mesh.submeshes = (0..4).map(|k| crate::mesh::Submesh { material: k, index_start: k as u32 * 9, index_count: 9 }).collect();
        // The glow map is a real picture, so Umber reads it back too.
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 120, 0, 255])).save(dir.join("lamp_mapped_emission.png")).unwrap();
        let maps = vec![MaterialMaps::default(), MaterialMaps::default(), MaterialMaps { emission: Some("lamp_mapped_emission.png".into()), ..Default::default() }, MaterialMaps::default()];
        let path = dir.join("lamp.fbx");
        std::fs::write(&path, encode(&mesh, "lamp", &maps)).unwrap();
        let scene = ufbx::load_file(path.to_str().unwrap(), ufbx::LoadOpts::default()).expect("ufbx reads it");
        let by = |name: &str| scene.materials.iter().find(|m| m.element.name.to_string() == name).unwrap();
        let glow = |name: &str| {
            let m = by(name);
            let (c, f) = (&m.fbx.emission_color, &m.fbx.emission_factor);
            (c.has_value.then(|| [c.value_vec4.x as f32, c.value_vec4.y as f32, c.value_vec4.z as f32]), f.has_value.then(|| f.value_vec4.x as f32), c.texture.is_some())
        };
        let (c, f, t) = glow("flat");
        assert_eq!((c, f, t), (Some([1.0, 0.5, 0.0]), Some(3.0), false), "strength beyond 1 goes in the factor");
        let (c, f, t) = glow("dim");
        assert_eq!((c, f, t), (Some([0.5, 0.25, 0.0]), Some(1.0), false));
        let (c, f, t) = glow("mapped");
        assert_eq!((c, f, t), (Some([1.0; 3]), Some(crate::export::GLOW_STRENGTH), true), "a map carries the colour");
        let (c, _, t) = glow("dark");
        assert!(c.is_none_or(|c| c == [0.0; 3]) && !t, "no glow stays dark");
        // Umber reads it back as it would a glow from Blender: flat where it has no map, a map where it has.
        let back = crate::mesh::load(&path).expect("the FBX reads back");
        let find = |name: &str| back.materials.iter().find(|m| m.name == name).unwrap();
        assert!(find("flat").emissive_flat && (find("flat").emissive[0] - 3.0).abs() < 1e-3, "{:?}", find("flat").emissive);
        assert!(find("mapped").emissive_texture.is_some() && !find("mapped").emissive_flat);
        assert!(!find("dark").emissive_flat && find("dark").emissive_texture.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
