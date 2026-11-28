//! Keeping a glTF model's rig, animations, morph targets, vertex colours, second UVs and
//! node hierarchy through to the export.
//!
//! Umber paints a model as one flat triangle list, so none of that is in the mesh it holds.
//! Instead, a model opened from a glTF keeps its own file (its JSON and the binary data its
//! accessors point at, with the pictures and materials left out): the [`ModelSource`]. On
//! export, [`patch`] writes that file back with only what painting changed swapped in: the
//! materials and their pictures, and each primitive's texture coordinates (and, where an
//! unwrap split a vertex at a seam, the vertex itself, copied with all its joints, weights,
//! colours and morph offsets). Nodes, names, skins and animations go through untouched.
//!
//! Triangles are matched by their place in the list, which unwrapping keeps, and checked by
//! position, so a model that has been edited out of step with its source (a UDIM split, a
//! replaced model) is simply written the plain way instead.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result, bail};
use glam::{Mat3, Mat4, Vec3};
use serde_json::{Value, json};

use crate::mesh::Mesh;

/// One use of a mesh primitive by a node, as the loader laid it into the flat triangle list.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub node: usize,
    pub mesh: usize,
    pub primitive: usize,
    pub world: Mat4,
    /// A mirrored node turns its triangles inside out; the loader flips them back.
    pub flips: bool,
    /// Where its indices start in the flat list, and how many.
    pub index_start: u32,
    pub index_count: u32,
}

/// A glTF's structure and data, without its pictures and materials.
pub struct ModelSource {
    pub json: Value,
    pub bin: Vec<u8>,
    pub instances: Vec<Instance>,
    /// Why the file couldn't be kept, for a model that will leave as one static mesh; the rest
    /// of the source is then empty.
    pub unusable: Option<String>,
    /// What a static export would leave behind (its skeleton, animations, node tree), when it
    /// has any of that.
    pub lost: Option<String>,
}

/// What of a glTF's structure a one-mesh export would drop, in words: `None` for a plain prop.
pub fn loss_of(json: &Value) -> Option<String> {
    let count = |key: &str| json[key].as_array().map_or(0, Vec::len);
    let mut parts: Vec<String> = Vec::new();
    match count("skins") {
        0 => {}
        1 => parts.push("its skeleton".into()),
        n => parts.push(format!("its {n} skeletons")),
    }
    match count("animations") {
        0 => {}
        1 => parts.push("its animation".into()),
        n => parts.push(format!("its {n} animations")),
    }
    let morphs = json["meshes"].as_array().into_iter().flatten().flat_map(|m| m["primitives"].as_array().into_iter().flatten()).any(|p| p["targets"].as_array().is_some_and(|t| !t.is_empty()));
    if morphs {
        parts.push("its shape keys".into());
    }
    let with_mesh = json["nodes"].as_array().into_iter().flatten().filter(|n| n.get("mesh").is_some()).count();
    if count("nodes") > with_mesh.max(1) || with_mesh > 1 {
        parts.push("its node tree".into());
    }
    let last = parts.pop()?;
    Some(if parts.is_empty() { last } else { format!("{} and {last}", parts.join(", ")) })
}

/// The extensions that change how vertices are stored, which copying them can't carry along.
const UNSUPPORTED: [&str; 3] = ["KHR_draco_mesh_compression", "EXT_meshopt_compression", "EXT_mesh_gpu_instancing"];

const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;

// ---------------------------------------------------------------- reading a file

/// The JSON of a .gltf or .glb as it was written, extensions and extras included.
pub fn raw_json(file: &[u8]) -> Result<Value> {
    if file.starts_with(b"glTF") {
        let (json, _) = split_glb(file)?;
        Ok(serde_json::from_slice(json)?)
    } else {
        Ok(serde_json::from_slice(file)?)
    }
}

/// A .glb's JSON chunk and its binary chunk.
fn split_glb(file: &[u8]) -> Result<(&[u8], &[u8])> {
    let word = |at: usize| -> Result<usize> { Ok(u32::from_le_bytes(file.get(at..at + 4).context("short glb")?.try_into()?) as usize) };
    let json_len = word(12)?;
    let json = file.get(20..20 + json_len).context("short glb")?;
    let at = 20 + json_len;
    let bin = if at + 8 <= file.len() {
        let len = word(at)?;
        file.get(at + 8..at + 8 + len).context("short glb")?
    } else {
        &[]
    };
    Ok((json, bin))
}

impl ModelSource {
    /// The model as imported: its JSON, and the buffers `gltf::import` read for it.
    pub fn from_import(mut json: Value, buffers: &[&[u8]], instances: Vec<Instance>) -> Result<Self> {
        let used = json["extensionsUsed"].as_array().cloned().unwrap_or_default();
        if used.iter().filter_map(Value::as_str).any(|e| UNSUPPORTED.contains(&e)) {
            bail!("it stores its vertices in a way Umber doesn't copy");
        }
        for key in ["images", "textures", "samplers", "materials"] {
            json.as_object_mut().map(|o| o.remove(key));
        }
        let mut bin = Vec::new();
        compact(&mut json, &|b| buffers.get(b).copied(), &mut bin)?;
        let lost = loss_of(&json);
        Ok(Self { json, bin, instances, unusable: None, lost })
    }

    /// A file that can't be kept: the project remembers why, so the export can say.
    pub fn unusable(why: impl Into<String>, lost: Option<String>) -> Self {
        Self { json: Value::Null, bin: Vec::new(), instances: Vec::new(), unusable: Some(why.into()), lost }
    }

    /// A .glb of the source, for keeping in a project.
    pub fn to_glb(&self) -> Vec<u8> {
        match &self.unusable {
            Some(why) => glb_bytes(&json!({ "asset": { "version": "2.0" }, "extras": { "umberStatic": why, "umberLost": self.lost } }), &[]),
            None => glb_bytes(&self.json, &self.bin),
        }
    }

    /// The source a project kept.
    pub fn from_glb(file: &[u8]) -> Result<Self> {
        let (json, bin) = split_glb(file)?;
        let json: Value = serde_json::from_slice(json)?;
        if let Some(why) = json["extras"]["umberStatic"].as_str() {
            return Ok(Self::unusable(why, json["extras"]["umberLost"].as_str().map(str::to_owned)));
        }
        let gltf = gltf::Gltf::from_slice_without_validation(file)?;
        let instances = instances_of(&gltf.document);
        let lost = loss_of(&json);
        Ok(Self { json, bin: bin.to_vec(), instances, unusable: None, lost })
    }
}

/// The primitives of the default scene as the loader flattens them (its order: last child
/// first), with the world transform of the node that uses each, and where each one's
/// triangles start in the flat list.
pub fn instances_of(doc: &gltf::Document) -> Vec<Instance> {
    let scene = doc.default_scene().or_else(|| doc.scenes().next());
    let roots: Vec<gltf::Node> = match &scene {
        Some(s) => s.nodes().collect(),
        None => doc.nodes().collect(),
    };
    let mut stack: Vec<(gltf::Node, Mat4)> = roots.into_iter().map(|n| (n, Mat4::IDENTITY)).collect();
    let mut out = Vec::new();
    let mut at = 0u32;
    while let Some((node, parent)) = stack.pop() {
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        for child in node.children() {
            stack.push((child, world));
        }
        let Some(mesh) = node.mesh() else { continue };
        let flips = Mat3::from_mat4(world).determinant() < 0.0;
        for prim in mesh.primitives() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let Some(positions) = prim.get(&gltf::Semantic::Positions) else { continue };
            let count = prim.indices().map_or(positions.count(), |a| a.count()) as u32;
            out.push(Instance { node: node.index(), mesh: mesh.index(), primitive: prim.index(), world, flips, index_start: at, index_count: count });
            at += count;
        }
    }
    out
}

// ---------------------------------------------------------------- accessors

fn component_size(ctype: u64) -> Option<usize> {
    Some(match ctype {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => return None,
    })
}

fn components(kind: &str) -> Option<usize> {
    Some(match kind {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => return None,
    })
}

/// An accessor's elements, tightly packed.
struct Raw {
    ctype: u64,
    kind: String,
    normalized: bool,
    count: usize,
    elem: usize,
    data: Vec<u8>,
}

impl Raw {
    fn element(&self, i: usize) -> &[u8] {
        &self.data[i * self.elem..(i + 1) * self.elem]
    }

    fn floats(&self) -> Option<Vec<f32>> {
        (self.ctype == FLOAT as u64).then(|| self.data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }

    fn indices(&self) -> Option<Vec<u32>> {
        Some(match self.ctype {
            5121 => self.data.iter().map(|&b| b as u32).collect(),
            5123 => self.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect(),
            5125 => self.data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
            _ => return None,
        })
    }
}

/// The glTF being worked on: its JSON, and its binary data.
struct Doc {
    json: Value,
    bin: Vec<u8>,
}

impl Doc {
    /// Accessor `i`'s elements (a sparse one made whole), or `None` for one this doesn't read.
    fn read(&self, i: usize) -> Option<Raw> {
        let a = self.json["accessors"].get(i)?;
        let ctype = a["componentType"].as_u64()?;
        let kind = a["type"].as_str()?.to_owned();
        let elem = component_size(ctype)? * components(&kind)?;
        let count = a["count"].as_u64()? as usize;
        let mut data = vec![0u8; count * elem];
        // Without a view the elements start as zeros (as every sparse accessor's own do).
        if let Some(v) = a["bufferView"].as_u64() {
            let view = self.json["bufferViews"].get(v as usize)?;
            let stride = view["byteStride"].as_u64().map_or(elem, |s| s as usize);
            let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
            for k in 0..count {
                let at = start + k * stride;
                data[k * elem..(k + 1) * elem].copy_from_slice(self.bin.get(at..at + elem)?);
            }
        }
        if let Some(sparse) = a.get("sparse") {
            let n = sparse["count"].as_u64()? as usize;
            let bytes = |part: &Value, size: usize| -> Option<Vec<u8>> {
                let view = self.json["bufferViews"].get(part["bufferView"].as_u64()? as usize)?;
                let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + part["byteOffset"].as_u64().unwrap_or(0) as usize;
                Some(self.bin.get(start..start + n * size)?.to_vec())
            };
            let isize = component_size(sparse["indices"]["componentType"].as_u64()?)?;
            let idx = bytes(&sparse["indices"], isize)?;
            let vals = bytes(&sparse["values"], elem)?;
            for k in 0..n {
                let at = match isize {
                    1 => idx[k] as usize,
                    2 => u16::from_le_bytes([idx[k * 2], idx[k * 2 + 1]]) as usize,
                    _ => u32::from_le_bytes([idx[k * 4], idx[k * 4 + 1], idx[k * 4 + 2], idx[k * 4 + 3]]) as usize,
                };
                data.get_mut(at * elem..(at + 1) * elem)?.copy_from_slice(&vals[k * elem..(k + 1) * elem]);
            }
        }
        Some(Raw { ctype, kind, normalized: a["normalized"].as_bool().unwrap_or(false), count, elem, data })
    }

    /// Add `data` as a buffer view and an accessor over it, as a vertex attribute or indices.
    fn push(&mut self, raw: &Raw, target: u32, bounds: Option<([f32; 3], [f32; 3])>) -> usize {
        // Vertex elements start on four bytes: a three-byte colour is padded to four.
        let stride = if target == ARRAY_BUFFER { raw.elem.next_multiple_of(4) } else { raw.elem };
        let mut bytes = Vec::with_capacity(raw.count * stride);
        for i in 0..raw.count {
            bytes.extend_from_slice(raw.element(i));
            bytes.resize((i + 1) * stride, 0);
        }
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut view = json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len(), "target": target });
        if target == ARRAY_BUFFER && stride != raw.elem {
            view["byteStride"] = json!(stride);
        }
        self.bin.extend_from_slice(&bytes);
        let views = self.json["bufferViews"].as_array_mut().expect("views");
        views.push(view);
        let view = views.len() - 1;
        let mut acc = json!({ "bufferView": view, "componentType": raw.ctype, "count": raw.count, "type": raw.kind });
        if raw.normalized {
            acc["normalized"] = json!(true);
        }
        if let Some((lo, hi)) = bounds {
            acc["min"] = json!(lo);
            acc["max"] = json!(hi);
        }
        let accessors = self.json["accessors"].as_array_mut().expect("accessors");
        accessors.push(acc);
        accessors.len() - 1
    }
}

/// `raw`'s elements `rows`, in that order.
fn gather(raw: &Raw, rows: &[u32]) -> Raw {
    let mut data = Vec::with_capacity(rows.len() * raw.elem);
    for &r in rows {
        data.extend_from_slice(raw.element(r as usize));
    }
    Raw { ctype: raw.ctype, kind: raw.kind.clone(), normalized: raw.normalized, count: rows.len(), elem: raw.elem, data }
}

// ---------------------------------------------------------------- compacting

/// Every accessor the document's meshes, skins and animations use.
fn live_accessors(json: &Value) -> BTreeSet<usize> {
    let mut live = BTreeSet::new();
    let mut take = |v: &Value| {
        if let Some(i) = v.as_u64() {
            live.insert(i as usize);
        }
    };
    for mesh in json["meshes"].as_array().into_iter().flatten() {
        for prim in mesh["primitives"].as_array().into_iter().flatten() {
            prim["attributes"].as_object().into_iter().flatten().for_each(|(_, v)| take(v));
            take(&prim["indices"]);
            for target in prim["targets"].as_array().into_iter().flatten() {
                target.as_object().into_iter().flatten().for_each(|(_, v)| take(v));
            }
        }
    }
    for skin in json["skins"].as_array().into_iter().flatten() {
        take(&skin["inverseBindMatrices"]);
    }
    for anim in json["animations"].as_array().into_iter().flatten() {
        for s in anim["samplers"].as_array().into_iter().flatten() {
            take(&s["input"]);
            take(&s["output"]);
        }
    }
    live
}

/// Rewrite every accessor number the document holds through `map`.
fn remap_accessors(json: &mut Value, map: &HashMap<usize, usize>) {
    let fix = |v: &mut Value| {
        if let Some(i) = v.as_u64() {
            *v = json!(map[&(i as usize)]);
        }
    };
    if let Some(meshes) = json.get_mut("meshes").and_then(Value::as_array_mut) {
        for mesh in meshes {
            for prim in mesh.get_mut("primitives").and_then(Value::as_array_mut).into_iter().flatten() {
                prim.get_mut("attributes").and_then(Value::as_object_mut).into_iter().flatten().for_each(|(_, v)| fix(v));
                if prim.get("indices").is_some() {
                    fix(&mut prim["indices"]);
                }
                for target in prim.get_mut("targets").and_then(Value::as_array_mut).into_iter().flatten() {
                    target.as_object_mut().into_iter().flatten().for_each(|(_, v)| fix(v));
                }
            }
        }
    }
    for skin in json.get_mut("skins").and_then(Value::as_array_mut).into_iter().flatten() {
        if skin.get("inverseBindMatrices").is_some() {
            fix(&mut skin["inverseBindMatrices"]);
        }
    }
    for anim in json.get_mut("animations").and_then(Value::as_array_mut).into_iter().flatten() {
        for s in anim.get_mut("samplers").and_then(Value::as_array_mut).into_iter().flatten() {
            fix(&mut s["input"]);
            fix(&mut s["output"]);
        }
    }
}

/// Keep only the accessors something uses, and the buffer views they read, copied into one
/// buffer (`out`). The buffers' data comes from `buffer`.
fn compact<'a>(json: &mut Value, buffer: &dyn Fn(usize) -> Option<&'a [u8]>, out: &mut Vec<u8>) -> Result<()> {
    let live = live_accessors(json);
    let accessors = json["accessors"].as_array().cloned().unwrap_or_default();
    let views = json["bufferViews"].as_array().cloned().unwrap_or_default();
    let mut view_map: HashMap<usize, usize> = HashMap::new();
    let mut new_views: Vec<Value> = Vec::new();
    let mut take_view = |old: usize, new_views: &mut Vec<Value>, out: &mut Vec<u8>| -> Result<usize> {
        if let Some(&n) = view_map.get(&old) {
            return Ok(n);
        }
        let v = views.get(old).context("an accessor reads a view that isn't there")?;
        let data = buffer(v["buffer"].as_u64().unwrap_or(0) as usize).context("a view reads a buffer that isn't there")?;
        let start = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = v["byteLength"].as_u64().context("a view has no length")? as usize;
        let bytes = data.get(start..start + len).context("a view reaches past its buffer")?;
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let mut nv = v.clone();
        nv["buffer"] = json!(0);
        nv["byteOffset"] = json!(out.len());
        out.extend_from_slice(bytes);
        new_views.push(nv);
        view_map.insert(old, new_views.len() - 1);
        Ok(new_views.len() - 1)
    };
    let mut acc_map = HashMap::new();
    let mut new_accessors = Vec::new();
    for &old in &live {
        let mut a = accessors.get(old).cloned().context("a primitive reads an accessor that isn't there")?;
        if let Some(v) = a.get("bufferView").and_then(Value::as_u64) {
            a["bufferView"] = json!(take_view(v as usize, &mut new_views, out)?);
        }
        for part in ["indices", "values"] {
            if let Some(v) = a["sparse"][part].get("bufferView").and_then(Value::as_u64) {
                a["sparse"][part]["bufferView"] = json!(take_view(v as usize, &mut new_views, out)?);
            }
        }
        new_accessors.push(a);
        acc_map.insert(old, new_accessors.len() - 1);
    }
    remap_accessors(json, &acc_map);
    json["accessors"] = Value::Array(new_accessors);
    json["bufferViews"] = Value::Array(new_views);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    json["buffers"] = json!([{ "byteLength": out.len() }]);
    Ok(())
}

/// A .glb of `json` and `bin`.
pub fn glb_bytes(json: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(json).expect("json serialises");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut bin = bin.to_vec();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

// ---------------------------------------------------------------- patching

/// Where to put what the export makes for the materials: its pictures into the binary data,
/// then the materials, textures, images and samplers (and the extensions they use) to set.
pub struct Materials {
    pub materials: Vec<Value>,
    pub textures: Vec<Value>,
    pub images: Vec<Value>,
    pub samplers: Vec<Value>,
    pub extensions: Vec<&'static str>,
}

/// A view and bytes to add to the binary data, returning the view's number.
pub struct Bin<'a> {
    doc: &'a mut Doc,
}

impl Bin<'_> {
    pub fn push_view(&mut self, bytes: &[u8]) -> usize {
        while !self.doc.bin.len().is_multiple_of(4) {
            self.doc.bin.push(0);
        }
        let view = json!({ "buffer": 0, "byteOffset": self.doc.bin.len(), "byteLength": bytes.len() });
        self.doc.bin.extend_from_slice(bytes);
        let views = self.doc.json["bufferViews"].as_array_mut().expect("views");
        views.push(view);
        views.len() - 1
    }
}

/// A mesh node in the scene Godot imports from the file, and the Umber material each of its
/// surfaces wears, for the scene to override them with Umber's `.tres` materials.
#[derive(Debug, PartialEq)]
pub struct SceneNode {
    /// The path to its parent from the scene's root: `.` for the root itself.
    pub parent: String,
    pub name: String,
    /// One per surface, in order; `None` where the file's primitive had no Umber material.
    pub materials: Vec<Option<usize>>,
}

/// A name Godot keeps as it is when it builds a node from it.
fn godot_safe(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '+'))
}

/// The joints of every skin.
fn joint_set(json: &Value) -> BTreeSet<usize> {
    json["skins"].as_array().into_iter().flatten().flat_map(|s| s["joints"].as_array().into_iter().flatten()).filter_map(Value::as_u64).map(|j| j as usize).collect()
}

/// Gives every node that Godot will make a node of a name it keeps and no other node has, so
/// the scene can name each by its path. A glTF node may have no name, or the same as another,
/// or a character Godot swaps (the `.` of Blender's "Cube.001"), and Godot would then pick a
/// name of its own that the scene can't know. Animations point at nodes by number, so this
/// changes nothing for them; joints are bones, not nodes, so theirs are left as they are.
fn name_nodes(json: &mut Value) {
    let joints = joint_set(json);
    let mut taken: BTreeSet<String> = BTreeSet::from(["Skeleton3D".to_owned()]);
    let Some(nodes) = json["nodes"].as_array_mut() else { return };
    // Names already fine keep theirs, in node order; the rest are worked out around them.
    for (i, n) in nodes.iter().enumerate() {
        let name = n["name"].as_str().unwrap_or("");
        if !joints.contains(&i) && godot_safe(name) {
            taken.insert(name.to_owned());
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (i, n) in nodes.iter_mut().enumerate() {
        if joints.contains(&i) {
            continue;
        }
        let name = n["name"].as_str().unwrap_or("").to_owned();
        if godot_safe(&name) && name != "Skeleton3D" && seen.insert(name.clone()) {
            continue;
        }
        let cleaned: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '+') { c } else { '_' }).collect();
        let base = if cleaned.trim().is_empty() { format!("Node {i}") } else { cleaned };
        let mut fresh = base.clone();
        let mut k = 2;
        while taken.contains(&fresh) || seen.contains(&fresh) {
            fresh = format!("{base}_{k}");
            k += 1;
        }
        seen.insert(fresh.clone());
        taken.insert(fresh.clone());
        n["name"] = json!(fresh);
    }
}

/// Where Godot puts each mesh node of `json` (with `surfaces` the materials of each mesh's
/// primitives): a plain mesh node keeps its place in the tree, a skinned one goes under the
/// `Skeleton3D` Godot makes at the top of its joints. A node it can't be sure of is left out,
/// and so keeps the material the file gives it.
fn scene_nodes(json: &Value, surfaces: &HashMap<usize, Vec<Option<usize>>>) -> Vec<SceneNode> {
    let nodes = json["nodes"].as_array().cloned().unwrap_or_default();
    let mut parent: HashMap<usize, usize> = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        for c in n["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            parent.insert(c as usize, i);
        }
    }
    let name = |i: usize| nodes[i]["name"].as_str().unwrap_or("").to_owned();
    let joints = joint_set(json);
    let skins = json["skins"].as_array().map_or(0, Vec::len);
    let path_to = |mut at: usize| -> Vec<String> {
        let mut path = vec![name(at)];
        while let Some(&p) = parent.get(&at) {
            path.push(name(p));
            at = p;
        }
        path.reverse();
        path
    };
    // The skeleton sits at the parent of the joints' common top; with more than one skin there
    // would be several, which Godot numbers in an order not worth guessing.
    let skeleton_path = |skin: usize| -> Option<Vec<String>> {
        if skins != 1 {
            return None;
        }
        let joints: Vec<usize> = json["skins"][skin]["joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|j| j as usize).collect();
        let is_joint: BTreeSet<usize> = joints.iter().copied().collect();
        let tops: BTreeSet<usize> = joints.iter().copied().filter(|j| parent.get(j).is_none_or(|p| !is_joint.contains(p))).collect();
        if tops.len() != 1 {
            return None;
        }
        let top = *tops.iter().next().expect("one top");
        let mut path = match parent.get(&top) {
            Some(&p) => path_to(p),
            None => Vec::new(),
        };
        path.push("Skeleton3D".to_owned());
        Some(path)
    };
    let mut out = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        let Some(mesh) = n["mesh"].as_u64() else { continue };
        let Some(materials) = surfaces.get(&(mesh as usize)) else { continue };
        let (parent_path, name) = match n["skin"].as_u64() {
            None => {
                // A bone that is itself a mesh: Godot hangs it off the attachment named for the bone,
                // under the skeleton, and gives it the bone's own name.
                if joints.contains(&i) {
                    let owner = json["skins"].as_array().into_iter().flatten().position(|s| s["joints"].as_array().into_iter().flatten().any(|j| j.as_u64() == Some(i as u64)));
                    let Some(mut path) = owner.and_then(skeleton_path) else { continue };
                    if !godot_safe(&name(i)) {
                        continue;
                    }
                    path.push(name(i));
                    out.push(SceneNode { parent: path.join("/"), name: name(i), materials: materials.clone() });
                    continue;
                }
                // Under a bone Godot hangs the node off an attachment named for the bone (shared by
                // everything that hangs from that bone); nodes lower down keep their places under it.
                let mut between = Vec::new();
                let mut up = i;
                let mut bone = None;
                while let Some(&p) = parent.get(&up) {
                    if joints.contains(&p) {
                        bone = Some(p);
                        break;
                    }
                    between.push(p);
                    up = p;
                }
                match bone {
                    None => {
                        let mut path = path_to(i);
                        let own = path.pop().expect("a path has a node");
                        (path, own)
                    }
                    Some(bone) => {
                        let owner = json["skins"].as_array().into_iter().flatten().position(|s| s["joints"].as_array().into_iter().flatten().any(|j| j.as_u64() == Some(bone as u64)));
                        let Some(mut path) = owner.and_then(skeleton_path) else { continue };
                        if !godot_safe(&name(bone)) {
                            continue;
                        }
                        path.push(name(bone));
                        path.extend(between.iter().rev().map(|&c| name(c)));
                        (path, name(i))
                    }
                }
            }
            Some(skin) => match skeleton_path(skin as usize) {
                Some(path) => (path, name(i)),
                None => continue,
            },
        };
        out.push(SceneNode { parent: if parent_path.is_empty() { ".".into() } else { parent_path.join("/") }, name, materials: materials.clone() });
    }
    out
}

/// The painted model as a .glb, and where its mesh nodes land in Godot's scene.
pub struct Patched {
    pub glb: Vec<u8>,
    pub nodes: Vec<SceneNode>,
}

/// What [`patch`] made of a model.
pub enum Patch {
    Kept(Patched),
    /// The model can't be written from its source; why, in words for the person exporting.
    Static(String),
}

/// What to tell the person when a model goes out as one static mesh while its file had more to
/// it: what was left out and why. `None` for a file with nothing to lose.
pub fn static_note(model: &str, source: &ModelSource, why: &str) -> Option<String> {
    let lost = source.lost.as_ref()?;
    Some(format!("{} went out as one static mesh, without {lost}, because {why}.", if model.is_empty() { "The model" } else { model }))
}

const MOVED: &str ="its vertices no longer sit where the file's do (the shape was edited after it was opened)";
const ODD: &str = "the file stores its vertices in a way Umber doesn't copy";

/// The source with the painted model's UVs and `materials` in it, as a .glb; [`Patch::Static`]
/// when the model no longer matches its source (so the caller writes it the plain way).
pub fn patch(source: &ModelSource, mesh: &Mesh, materials: &mut dyn FnMut(&mut Bin) -> Result<Materials>) -> Result<Patch> {
    if let Some(why) = &source.unusable {
        return Ok(Patch::Static(why.clone()));
    }
    let mut doc = Doc { json: source.json.clone(), bin: source.bin.clone() };
    let total: u32 = source.instances.iter().map(|i| i.index_count).sum();
    if source.instances.is_empty() {
        return Ok(Patch::Static("the file it came from has no triangles to match".into()));
    }
    if total as usize != mesh.indices.len() {
        return Ok(Patch::Static("its triangles no longer match the file it came from (it was joined, rebuilt or swapped for another model)".into()));
    }
    // Which material each triangle is painted with, once.
    let mut tri_material = vec![0usize; mesh.indices.len() / 3];
    for sub in &mesh.submeshes {
        tri_material[sub.index_start as usize / 3..(sub.index_start + sub.index_count) as usize / 3].fill(sub.material);
    }
    let (lo, hi) = mesh.bounds();
    let eps = ((hi - lo).length() * 1e-4).max(1e-6);

    // What each use of a primitive becomes, and a signature of it: two nodes that share a mesh
    // share its new primitives too when painting gave them the same result.
    let mut built: Vec<(Vec<Value>, Vec<u32>)> = Vec::new();
    for inst in &source.instances {
        let prim = doc.json["meshes"][inst.mesh]["primitives"][inst.primitive].clone();
        let Some(attributes) = prim["attributes"].as_object() else { return Ok(Patch::Static(ODD.into())) };
        let Some(pos) = prim["attributes"]["POSITION"].as_u64().and_then(|a| doc.read(a as usize)) else { return Ok(Patch::Static(ODD.into())) };
        let Some(positions) = pos.floats().filter(|_| pos.kind == "VEC3") else { return Ok(Patch::Static(ODD.into())) };
        let source_index: Vec<u32> = match prim.get("indices").and_then(Value::as_u64) {
            Some(a) => match doc.read(a as usize).and_then(|r| r.indices()) {
                Some(i) => i,
                None => return Ok(Patch::Static(ODD.into())),
            },
            None => (0..pos.count as u32).collect(),
        };
        if source_index.len() != inst.index_count as usize || source_index.iter().any(|&i| i as usize >= pos.count) {
            return Ok(Patch::Static(ODD.into()));
        }
        let first = inst.index_start as usize / 3;
        let corner = |j: usize| if inst.flips { [0, 2, 1][j] } else { j };
        // Each source corner's vertex, and the painted model's vertex there; new vertices are
        // the distinct pairs, so a seam the unwrap cut gets a vertex on each side.
        let mut by_material: Vec<(usize, Vec<u32>)> = Vec::new();
        let mut new_of: HashMap<(u32, u32), u32> = HashMap::new();
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for t in 0..inst.index_count as usize / 3 {
            let material = tri_material[first + t];
            let at = match by_material.iter().position(|(m, _)| *m == material) {
                Some(k) => k,
                None => {
                    by_material.push((material, Vec::new()));
                    by_material.len() - 1
                }
            };
            for j in 0..3 {
                let s = source_index[t * 3 + j];
                let u = mesh.indices[(first + t) * 3 + corner(j)];
                let p = Vec3::from_slice(&positions[s as usize * 3..s as usize * 3 + 3]);
                if (inst.world.transform_point3(p) - Vec3::from(mesh.vertices[u as usize].pos)).length() > eps {
                    return Ok(Patch::Static(MOVED.into()));
                }
                let key = (s, u);
                let n = *new_of.entry(key).or_insert_with(|| {
                    pairs.push(key);
                    pairs.len() as u32 - 1
                });
                by_material[at].1.push(n);
            }
        }
        // Every vertex the primitive has, in the order the pairs were found.
        let rows: Vec<u32> = pairs.iter().map(|p| p.0).collect();
        let mut new_attributes = serde_json::Map::new();
        for (name, value) in attributes {
            let Some(acc) = value.as_u64() else { return Ok(Patch::Static(ODD.into())) };
            match name.as_str() {
                // The painted UVs, in glTF's top-left convention as Umber holds them.
                "TEXCOORD_0" => {
                    let uv: Vec<f32> = pairs.iter().flat_map(|p| mesh.vertices[p.1 as usize].uv).collect();
                    let raw = Raw { ctype: FLOAT as u64, kind: "VEC2".into(), normalized: false, count: pairs.len(), elem: 8, data: bytemuck::cast_slice(&uv).to_vec() };
                    new_attributes.insert(name.clone(), json!(doc.push(&raw, ARRAY_BUFFER, None)));
                }
                // Written again below from the new UVs.
                "TANGENT" => {}
                _ => {
                    let Some(raw) = doc.read(acc as usize) else { return Ok(Patch::Static(ODD.into())) };
                    let g = gather(&raw, &rows);
                    let bounds = (name == "POSITION").then(|| g.floats()).flatten().map(|f| {
                        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                        for p in f.chunks_exact(3) {
                            for k in 0..3 {
                                lo[k] = lo[k].min(p[k]);
                                hi[k] = hi[k].max(p[k]);
                            }
                        }
                        (lo, hi)
                    });
                    new_attributes.insert(name.clone(), json!(doc.push(&g, ARRAY_BUFFER, bounds)));
                }
            }
        }
        // Umber's own tangents (MikkTSpace, which the normal map was made against), taken back
        // from the node's space to the mesh's. A mirrored node would need its handedness
        // turned, which is left for the engine to work out.
        if !inst.flips {
            let back = Mat3::from_mat4(inst.world).inverse();
            let tangents: Vec<f32> = pairs
                .iter()
                .flat_map(|p| {
                    let t = mesh.vertices[p.1 as usize].tangent;
                    let v = (back * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
                    [v.x, v.y, v.z, t[3]]
                })
                .collect();
            let raw = Raw { ctype: FLOAT as u64, kind: "VEC4".into(), normalized: false, count: pairs.len(), elem: 16, data: bytemuck::cast_slice(&tangents).to_vec() };
            new_attributes.insert("TANGENT".into(), json!(doc.push(&raw, ARRAY_BUFFER, None)));
        }
        if !attributes.contains_key("TEXCOORD_0") {
            let uv: Vec<f32> = pairs.iter().flat_map(|p| mesh.vertices[p.1 as usize].uv).collect();
            let raw = Raw { ctype: FLOAT as u64, kind: "VEC2".into(), normalized: false, count: pairs.len(), elem: 8, data: bytemuck::cast_slice(&uv).to_vec() };
            new_attributes.insert("TEXCOORD_0".into(), json!(doc.push(&raw, ARRAY_BUFFER, None)));
        }
        // Morph targets move the same vertices.
        let mut new_targets = Vec::new();
        for target in prim["targets"].as_array().into_iter().flatten() {
            let mut t = serde_json::Map::new();
            for (name, value) in target.as_object().into_iter().flatten() {
                if name == "TANGENT" {
                    continue;
                }
                let Some(raw) = value.as_u64().and_then(|a| doc.read(a as usize)) else { return Ok(Patch::Static(ODD.into())) };
                t.insert(name.clone(), json!(doc.push(&gather(&raw, &rows), ARRAY_BUFFER, None)));
            }
            new_targets.push(Value::Object(t));
        }
        let mut sig: Vec<u32> = vec![inst.flips as u32];
        for p in &pairs {
            let uv = mesh.vertices[p.1 as usize].uv;
            sig.extend([p.0, uv[0].to_bits(), uv[1].to_bits()]);
        }
        for (material, indices) in &by_material {
            sig.push(*material as u32);
            sig.push(indices.len() as u32);
            sig.extend(indices);
        }
        let mut out = Vec::new();
        for (material, indices) in by_material {
            let raw = Raw { ctype: UNSIGNED_INT as u64, kind: "SCALAR".into(), normalized: false, count: indices.len(), elem: 4, data: bytemuck::cast_slice(&indices).to_vec() };
            let mut p = prim.clone();
            p["attributes"] = Value::Object(new_attributes.clone());
            p["indices"] = json!(doc.push(&raw, ELEMENT_ARRAY_BUFFER, None));
            p["material"] = json!(material);
            p["mode"] = json!(4);
            if !new_targets.is_empty() {
                p["targets"] = Value::Array(new_targets.clone());
            }
            if let Some(ext) = p.get_mut("extensions").and_then(Value::as_object_mut) {
                ext.remove("KHR_materials_variants");
            }
            out.push(p);
        }
        built.push((out, sig));
    }

    // Each node that draws a mesh gets the primitives its own instances came to. A mesh that
    // two nodes share stays one mesh while they came to the same; where they differ (one was
    // unwrapped apart, or painted a different material), the second node gets a copy of its own.
    let mut replaced: HashMap<(usize, usize), Vec<Value>> = HashMap::new();
    let mut variants: HashMap<usize, Vec<(Vec<(usize, &Vec<u32>)>, usize)>> = HashMap::new();
    let mut done_nodes = BTreeSet::new();
    for (k, inst) in source.instances.iter().enumerate() {
        if !done_nodes.insert(inst.node) {
            continue;
        }
        let uses: Vec<usize> = (k..source.instances.len()).filter(|&j| source.instances[j].node == inst.node).collect();
        let key: Vec<(usize, &Vec<u32>)> = uses.iter().map(|&j| (source.instances[j].primitive, &built[j].1)).collect();
        let list = variants.entry(inst.mesh).or_default();
        let target = match list.iter().find(|(k, _)| *k == key) {
            Some((_, m)) => *m,
            None => {
                let m = if list.is_empty() {
                    inst.mesh
                } else {
                    let copy = doc.json["meshes"][inst.mesh].clone();
                    let meshes = doc.json["meshes"].as_array_mut().expect("meshes");
                    meshes.push(copy);
                    meshes.len() - 1
                };
                for &j in &uses {
                    replaced.insert((m, source.instances[j].primitive), built[j].0.clone());
                }
                list.push((key, m));
                m
            }
        };
        if target != inst.mesh {
            doc.json["nodes"][inst.node]["mesh"] = json!(target);
        }
    }

    // The meshes with their new primitives; any a node didn't draw keep their shape but lose
    // their materials, which are Umber's now.
    let mut surfaces: HashMap<usize, Vec<Option<usize>>> = HashMap::new();
    for (mi, mesh_json) in doc.json["meshes"].as_array_mut().into_iter().flatten().enumerate() {
        let old = mesh_json["primitives"].as_array().cloned().unwrap_or_default();
        let mut prims = Vec::new();
        for (pi, mut p) in old.into_iter().enumerate() {
            match replaced.remove(&(mi, pi)) {
                Some(new) => prims.extend(new),
                None => {
                    p.as_object_mut().map(|o| o.remove("material"));
                    prims.push(p);
                }
            }
        }
        surfaces.insert(mi, prims.iter().map(|p| p["material"].as_u64().map(|m| m as usize)).collect());
        mesh_json["primitives"] = Value::Array(prims);
    }
    name_nodes(&mut doc.json);
    let nodes = scene_nodes(&doc.json, &surfaces);

    // What the cut-away accessors held goes, then the materials' pictures come in.
    let mut compacted = Vec::new();
    let bin = std::mem::take(&mut doc.bin);
    compact(&mut doc.json, &|_| Some(&bin[..]), &mut compacted)?;
    doc.bin = compacted;
    let parts = materials(&mut Bin { doc: &mut doc })?;
    doc.json["materials"] = Value::Array(parts.materials);
    doc.json["textures"] = Value::Array(parts.textures);
    doc.json["images"] = Value::Array(parts.images);
    doc.json["samplers"] = Value::Array(parts.samplers);
    let mut used: Vec<String> = doc.json["extensionsUsed"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    for e in parts.extensions {
        if !used.iter().any(|u| u == e) {
            used.push(e.to_owned());
        }
    }
    if !used.is_empty() {
        doc.json["extensionsUsed"] = json!(used);
    }
    doc.json["asset"]["generator"] = json!(concat!("Umber ", env!("CARGO_PKG_VERSION")));
    while !doc.bin.len().is_multiple_of(4) {
        doc.bin.push(0);
    }
    doc.json["buffers"] = json!([{ "byteLength": doc.bin.len() }]);
    Ok(Patch::Kept(Patched { glb: glb_bytes(&doc.json, &doc.bin), nodes }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mesh::{Vertex, load};

    /// A quad of two triangles, skinned to two joints, with vertex colours, a second UV set, a
    /// morph target, an animation, and a child node: everything an export has to carry.
    pub(crate) fn write_rigged_quad(dir: &std::path::Path) -> std::path::PathBuf {
        let mut bin: Vec<u8> = Vec::new();
        let mut views = Vec::new();
        let mut accessors = Vec::new();
        let mut add = |bin: &mut Vec<u8>, bytes: &[u8], ctype: u32, count: usize, kind: &str, normalized: bool, bounds: Option<(Value, Value)>| {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
            bin.extend_from_slice(bytes);
            let mut a = json!({ "bufferView": views.len() - 1, "componentType": ctype, "count": count, "type": kind });
            if normalized {
                a["normalized"] = json!(true);
            }
            if let Some((lo, hi)) = bounds {
                a["min"] = lo;
                a["max"] = hi;
            }
            accessors.push(a);
            accessors.len() - 1
        };
        let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|f| f.to_le_bytes()).collect() };
        let positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0];
        let pos = add(&mut bin, &f32s(&positions), 5126, 4, "VEC3", false, Some((json!([0, 0, 0]), json!([1, 1, 0]))));
        let uv0 = add(&mut bin, &f32s(&[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]), 5126, 4, "VEC2", false, None);
        let uv1 = add(&mut bin, &f32s(&[0.25, 0.25, 0.75, 0.25, 0.75, 0.75, 0.25, 0.75]), 5126, 4, "VEC2", false, None);
        let colour = add(&mut bin, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9], 5121, 4, "VEC3", true, None);
        let joints = add(&mut bin, &[0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0], 5121, 4, "VEC4", false, None);
        let weights = add(&mut bin, &f32s(&[1.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.25, 0.75, 0.0, 0.0]), 5126, 4, "VEC4", false, None);
        let morph = add(&mut bin, &f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]), 5126, 4, "VEC3", false, None);
        let indices = add(&mut bin, &[0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(), 5123, 6, "SCALAR", false, None);
        let ident: Vec<f32> = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0].repeat(2);
        let ibm = add(&mut bin, &f32s(&ident), 5126, 2, "MAT4", false, None);
        let times = add(&mut bin, &f32s(&[0.0, 1.0]), 5126, 2, "SCALAR", false, Some((json!([0]), json!([1]))));
        let moves = add(&mut bin, &f32s(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0]), 5126, 2, "VEC3", false, None);
        std::fs::write(dir.join("rig.bin"), &bin).unwrap();
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": [
                { "name": "Body", "mesh": 0, "skin": 0, "extras": { "keep": "me" } },
                { "name": "Hip", "children": [2] },
                { "name": "Knee", "translation": [0, 1, 0] },
            ],
            "meshes": [{ "name": "BodyMesh", "weights": [0.0], "primitives": [{
                "attributes": { "POSITION": pos, "TEXCOORD_0": uv0, "TEXCOORD_1": uv1, "COLOR_0": colour, "JOINTS_0": joints, "WEIGHTS_0": weights },
                "targets": [{ "POSITION": morph }], "indices": indices, "material": 0 }] }],
            "skins": [{ "joints": [1, 2], "inverseBindMatrices": ibm }],
            "animations": [{ "name": "Bend", "samplers": [{ "input": times, "output": moves }], "channels": [{ "sampler": 0, "target": { "node": 2, "path": "translation" } }] }],
            "materials": [{ "name": "Skin" }],
            "buffers": [{ "uri": "rig.bin", "byteLength": bin.len() }],
            "bufferViews": views,
            "accessors": accessors,
        });
        let path = dir.join("rig.gltf");
        std::fs::write(&path, doc.to_string()).unwrap();
        path
    }

    pub(crate) fn temp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-keep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn flat_maps(mesh: &Mesh) -> Vec<crate::export::SetMaps> {
        let n = 16usize;
        mesh.materials
            .iter()
            .map(|_| crate::export::SetMaps {
                size: 4,
                albedo: [200, 100, 50].repeat(n),
                orm: [255, 128, 0].repeat(n),
                normal: [128, 128, 255].repeat(n),
                uses_ao: false,
                height: None,
                emission: None,
                cutout: false,
                transmission: None,
                tint: [1.0; 3],
                glass: crate::texset::Glass::default(),
                coat: None,
                sheen: None,
                subsurface: None,
                aniso: None,
                normal16: None,
                height16: None,
                baked: None,
            })
            .collect()
    }

    #[test]
    fn a_rigged_model_keeps_its_rig_through_an_export() {
        let dir = temp("rig");
        let mesh = load(&write_rigged_quad(&dir)).unwrap();
        assert_eq!(mesh.parts.len(), 1);
        assert_eq!(mesh.parts[0].name, "Body", "the node's name is kept");
        assert!(mesh.source.is_some());
        let out = dir.join("out");
        let glb = crate::export::write_glb(&out, "quad", &mesh, &flat_maps(&mesh)).unwrap();
        let (doc, buffers, images) = gltf::import(&glb).unwrap();
        assert_eq!(doc.skins().count(), 1, "the skin");
        assert_eq!(doc.animations().count(), 1, "the animation");
        assert_eq!(doc.animations().next().unwrap().name(), Some("Bend"));
        let names: Vec<_> = doc.nodes().filter_map(|n| n.name().map(str::to_owned)).collect();
        assert_eq!(names, ["Body", "Hip", "Knee"], "the node tree and its names");
        assert_eq!(doc.nodes().nth(1).unwrap().children().count(), 1, "Hip still has Knee under it");
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|b| Some(&buffers[b.index()]));
        assert_eq!(r.read_positions().unwrap().count(), 4, "no vertex was cut, so none was added");
        assert!(r.read_joints(0).is_some() && r.read_weights(0).is_some(), "joints and weights");
        assert_eq!(r.read_colors(0).unwrap().into_rgb_f32().count(), 4, "vertex colours");
        assert_eq!(r.read_tex_coords(1).unwrap().into_f32().next(), Some([0.25, 0.25]), "the second UV set");
        assert_eq!(r.read_morph_targets().count(), 1, "the morph target");
        assert_eq!(doc.meshes().next().unwrap().weights(), Some(&[0.0f32][..]));
        assert_eq!(doc.materials().next().unwrap().name(), Some("Skin"));
        assert_eq!(images.len(), 3, "Umber's maps replace the file's pictures");
        assert!(doc.materials().next().unwrap().pbr_metallic_roughness().base_color_texture().is_some());
        // The animation's data came through the compacting.
        let anim = doc.animations().next().unwrap();
        let ch = anim.channels().next().unwrap();
        let moved: Vec<f32> = match ch.reader(|b| Some(&buffers[b.index()])).read_outputs().unwrap() {
            gltf::animation::util::ReadOutputs::Translations(t) => t.flatten().collect(),
            _ => panic!("translations"),
        };
        assert_eq!(moved, [0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A rigged model whose UVs reach into tile 1002 keeps its rig whether it leaves with a material
    /// to each tile (for Godot) or in UDIM space as one (for Blender and Unreal): the split keeps the
    /// triangles in their order, so the file's own is what the export is made from.
    #[test]
    fn a_rigged_udim_model_keeps_its_rig_either_way() {
        let dir = temp("udim");
        let mut mesh = load(&write_rigged_quad(&dir)).unwrap();
        assert_eq!(mesh.materials.len(), 1);
        // The quad's second triangle goes a tile along: its corners are made again where the first shares them.
        let two = mesh.indices[3..6].to_vec();
        let mut fresh = std::collections::HashMap::new();
        for k in 0..3 {
            let v = two[k];
            let n = *fresh.entry(v).or_insert_with(|| {
                let mut c = mesh.vertices[v as usize];
                c.uv[0] += 1.0;
                mesh.vertices.push(c);
                mesh.vertices.len() as u32 - 1
            });
            mesh.indices[3 + k] = n;
        }
        assert_eq!(crate::mesh::split_udim_tiles(&mut mesh), 2);
        let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Skin 1001", "Skin 1002"]);
        assert_eq!(mesh.parts.len(), 1, "the nodes' triangles are still where they were");
        // One material to each tile, as for Godot.
        let split = crate::export::write_glb(&dir.join("split"), "quad", &mesh, &flat_maps(&mesh)).unwrap();
        let (doc, buffers, _) = gltf::import(&split).unwrap();
        assert_eq!((doc.skins().count(), doc.animations().count()), (1, 1), "the rig survives a split");
        assert_eq!(doc.materials().count(), 2);
        let mut top = 0.0f32;
        for p in doc.meshes().flat_map(|m| m.primitives()) {
            top = top.max(p.reader(|b| Some(&buffers[b.index()])).read_tex_coords(0).unwrap().into_f32().map(|uv| uv[0]).fold(0.0, f32::max));
        }
        assert!(top <= 1.0, "each tile's UVs are in its own square");
        // One material, UVs 1 to 2 for 1002, as for the tools that read UDIMs.
        let (whole, stand_for) = crate::tiles::true_udims(&mesh, &[true, true]);
        let maps: Vec<_> = flat_maps(&mesh).into_iter().enumerate().filter(|(i, _)| stand_for.contains(i)).map(|(_, m)| m).collect();
        let udim = crate::export::write_glb(&dir.join("udim"), "quad", &whole, &maps).unwrap();
        let (doc, buffers, _) = gltf::import(&udim).unwrap();
        assert_eq!((doc.skins().count(), doc.animations().count()), (1, 1), "the rig survives UDIM UVs");
        assert_eq!(doc.materials().count(), 1);
        assert_eq!(doc.materials().next().unwrap().name(), Some("Skin"));
        let mut top = 0.0f32;
        let mut joints = 0;
        for p in doc.meshes().flat_map(|m| m.primitives()) {
            let r = p.reader(|b| Some(&buffers[b.index()]));
            top = top.max(r.read_tex_coords(0).unwrap().into_f32().map(|uv| uv[0]).fold(0.0, f32::max));
            joints += r.read_joints(0).map_or(0, |j| j.into_u16().count());
        }
        assert!(top > 1.5, "1002's UVs are 1 to 2, not {top}");
        assert!(joints >= 4, "with their weights");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cut_seam_copies_the_vertex_with_its_weights() {
        let dir = temp("seam");
        let mut mesh = load(&write_rigged_quad(&dir)).unwrap();
        // An unwrap that gave each triangle its own corners: six vertices, new UVs.
        let corners: Vec<u32> = mesh.indices.clone();
        let mut vertices: Vec<Vertex> = Vec::new();
        for (k, &i) in corners.iter().enumerate() {
            let mut v = mesh.vertices[i as usize];
            v.uv = [k as f32 / 10.0, 0.5];
            vertices.push(v);
        }
        mesh.vertices = vertices;
        mesh.indices = (0..6).collect();
        let glb = crate::export::write_glb(&dir.join("out"), "quad", &mesh, &flat_maps(&mesh)).unwrap();
        let (doc, buffers, _) = gltf::import(&glb).unwrap();
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|b| Some(&buffers[b.index()]));
        assert_eq!(r.read_positions().unwrap().count(), 6);
        let uvs: Vec<[f32; 2]> = r.read_tex_coords(0).unwrap().into_f32().collect();
        assert_eq!(uvs[4], [0.4, 0.5], "the painted UVs");
        // Corner 2 is source vertex 2, with weights (1, 0); corner 1 is vertex 1, (0.5, 0.5).
        let w: Vec<[f32; 4]> = r.read_weights(0).unwrap().into_f32().collect();
        assert_eq!(w[2], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(w[1], [0.5, 0.5, 0.0, 0.0]);
        assert_eq!(r.read_tex_coords(1).unwrap().into_f32().count(), 6, "the second UVs follow");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Blender writes shape keys as sparse accessors: they come through whole.
    #[test]
    fn a_sparse_morph_target_comes_through_whole() {
        let dir = temp("sparse");
        let path = write_rigged_quad(&dir);
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut bin = std::fs::read(dir.join("rig.bin")).unwrap();
        // The morph target moves only vertex 2, by (0, 0, 1).
        let (at_idx, at_val) = (bin.len(), bin.len() + 4);
        bin.extend_from_slice(&2u16.to_le_bytes());
        bin.extend_from_slice(&[0, 0]);
        bin.extend(0.0f32.to_le_bytes());
        bin.extend(0.0f32.to_le_bytes());
        bin.extend(1.0f32.to_le_bytes());
        let views = doc["bufferViews"].as_array_mut().unwrap();
        views.push(json!({ "buffer": 0, "byteOffset": at_idx, "byteLength": 2 }));
        views.push(json!({ "buffer": 0, "byteOffset": at_val, "byteLength": 12 }));
        let (vi, vv) = (views.len() - 2, views.len() - 1);
        let morph = doc["meshes"][0]["primitives"][0]["targets"][0]["POSITION"].as_u64().unwrap() as usize;
        doc["accessors"][morph] = json!({ "componentType": 5126, "count": 4, "type": "VEC3",
            "sparse": { "count": 1, "indices": { "bufferView": vi, "componentType": 5123 }, "values": { "bufferView": vv } } });
        doc["buffers"][0]["byteLength"] = json!(bin.len());
        std::fs::write(dir.join("rig.bin"), &bin).unwrap();
        std::fs::write(&path, doc.to_string()).unwrap();
        let mesh = load(&path).unwrap();
        let glb = crate::export::write_glb(&dir.join("out"), "quad", &mesh, &flat_maps(&mesh)).unwrap();
        let (doc, buffers, _) = gltf::import(&glb).unwrap();
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|b| Some(&buffers[b.index()]));
        let (moves, _, _) = r.read_morph_targets().next().unwrap();
        assert_eq!(moves.unwrap().collect::<Vec<_>>(), [[0.0; 3], [0.0; 3], [0.0, 0.0, 1.0], [0.0; 3]]);
        assert_eq!(doc.skins().count(), 1, "and the rig is still there");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_model_that_has_changed_shape_exports_the_plain_way() {
        let dir = temp("plain");
        let mut mesh = load(&write_rigged_quad(&dir)).unwrap();
        mesh.vertices[0].pos[0] += 5.0;
        let (glb, note) = crate::export::write_glb_noted(&dir.join("out"), "quad", &mesh, &flat_maps(&mesh)).unwrap();
        let (doc, _, _) = gltf::import(&glb).unwrap();
        assert_eq!(doc.skins().count(), 0, "one static mesh");
        // And the app says so, with what was left out and why.
        let note = note.expect("a rigged model that went out static says why");
        assert!(note.contains("static mesh") && note.contains("skeleton") && note.contains("animation") && note.contains("sit where"), "{note}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_plain_prop_that_goes_out_static_has_nothing_to_report() {
        let dir = temp("prop");
        let mut mesh = load(&write_instanced(&dir, [Some("Left"), Some("Right")])).unwrap();
        mesh.vertices[0].pos[0] += 5.0;
        // Two nodes is a node tree to lose, so it says; one bare mesh wouldn't.
        let (_, note) = crate::export::write_glb_noted(&dir.join("out"), "pair", &mesh, &flat_maps(&mesh)).unwrap();
        assert!(note.is_some_and(|n| n.contains("node tree")));
        let mut one: Value = serde_json::from_slice(&std::fs::read(dir.join("pair.gltf")).unwrap()).unwrap();
        one["nodes"] = json!([{ "name": "Only", "mesh": 0 }]);
        one["scenes"] = json!([{ "nodes": [0] }]);
        std::fs::write(dir.join("one.gltf"), one.to_string()).unwrap();
        let mut mesh = load(&dir.join("one.gltf")).unwrap();
        mesh.vertices[0].pos[0] += 5.0;
        let (_, note) = crate::export::write_glb_noted(&dir.join("out"), "one", &mesh, &flat_maps(&mesh)).unwrap();
        assert_eq!(note, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two nodes (the names given, `None` for none) drawing one triangle pair mesh, the second moved over.
    fn write_instanced(dir: &std::path::Path, names: [Option<&str>; 2]) -> std::path::PathBuf {
        let mut bin: Vec<u8> = Vec::new();
        let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|f| f.to_le_bytes()).collect() };
        bin.extend(f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]));
        bin.extend(f32s(&[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]));
        bin.extend([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()));
        std::fs::write(dir.join("pair.bin"), &bin).unwrap();
        let node = |name: Option<&str>, x: f32| {
            let mut n = json!({ "mesh": 0, "translation": [x, 0.0, 0.0] });
            if let Some(name) = name {
                n["name"] = json!(name);
            }
            n
        };
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": [node(names[0], 0.0), node(names[1], 3.0)],
            "meshes": [{ "name": "Tile", "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "indices": 2, "material": 0 }] }],
            "materials": [{ "name": "Stone" }],
            "buffers": [{ "uri": "pair.bin", "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 48 },
                { "buffer": 0, "byteOffset": 48, "byteLength": 32 },
                { "buffer": 0, "byteOffset": 80, "byteLength": 12 },
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] },
                { "bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC2" },
                { "bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR" },
            ],
        });
        let path = dir.join("pair.gltf");
        std::fs::write(&path, doc.to_string()).unwrap();
        path
    }

    #[test]
    fn a_mesh_two_nodes_share_exports_both_instances() {
        let dir = temp("inst");
        let mesh = load(&write_instanced(&dir, [Some("Left"), Some("Right")])).unwrap();
        assert_eq!(mesh.indices.len(), 12, "the loader laid each instance its own");
        assert!(mesh.source.is_some());
        let (path, note) = crate::export::write_glb_noted(&dir.join("out"), "pair", &mesh, &flat_maps(&mesh)).unwrap();
        assert_eq!(note, None, "nothing was lost");
        let (doc, buffers, _) = gltf::import(&path).unwrap();
        let names: Vec<_> = doc.nodes().filter_map(|n| n.name().map(str::to_owned)).collect();
        assert_eq!(names, ["Left", "Right"], "both nodes are there");
        assert_eq!(doc.meshes().count(), 1, "sharing the one mesh, as the file did");
        assert_eq!(doc.nodes().nth(1).unwrap().transform().decomposed().0, [3.0, 0.0, 0.0], "where the second sits");
        let prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let r = prim.reader(|b| Some(&buffers[b.index()]));
        assert_eq!(r.read_positions().unwrap().count(), 4, "in the mesh's own space, once");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Painting that gave the two nodes different UVs gives each its own mesh; the same UVs keep one.
    #[test]
    fn instances_that_were_unwrapped_apart_get_a_mesh_each() {
        let dir = temp("inst-apart");
        let mut mesh = load(&write_instanced(&dir, [Some("Left"), Some("Right")])).unwrap();
        // The first node's four vertices (the loader lays the last node first) go somewhere else on the sheet.
        for v in &mut mesh.vertices[4..8] {
            v.uv[0] = v.uv[0] * 0.5 + 0.5;
        }
        let path = crate::export::write_glb(&dir.join("out"), "pair", &mesh, &flat_maps(&mesh)).unwrap();
        let (doc, buffers, _) = gltf::import(&path).unwrap();
        assert_eq!(doc.meshes().count(), 2, "one each");
        let tops: Vec<f32> = doc.nodes().map(|n| {
            let mesh = n.mesh().unwrap();
            let prim = mesh.primitives().next().unwrap();
            let r = prim.reader(|b| Some(&buffers[b.index()]));
            r.read_tex_coords(0).unwrap().into_f32().map(|uv| uv[0]).fold(f32::MAX, f32::min)
        }).collect();
        assert_eq!(tops, [0.5, 0.0], "each node wears its own unwrap");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Godot gives a nameless node a name of its own that the scene can't know, so Umber names it.
    #[test]
    fn a_node_with_no_name_is_found_by_the_scene() {
        let dir = temp("nameless");
        let mesh = load(&write_instanced(&dir, [None, Some("Same.Name")])).unwrap();
        let names: Vec<&str> = mesh.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Same.Name", "Tile"], "the part is named for its mesh when the node has no name (last node first, as the loader lays them)");
        let plan = crate::export::Plan::new(&dir.join("out"), "pair", &["Stone"]);
        crate::export::write(&plan, &mesh, &flat_maps(&mesh), &std::sync::atomic::AtomicU32::new(0)).unwrap();
        let scene = std::fs::read_to_string(dir.join("out").join(&plan.scene)).unwrap();
        // The glb carries the names the scene uses: a given one, with Godot's unsafe character swapped.
        let (doc, _, _) = gltf::import(dir.join("out").join(&plan.glb)).unwrap();
        let names: Vec<_> = doc.nodes().map(|n| n.name().unwrap_or("").to_owned()).collect();
        assert_eq!(names, ["Node 0", "Same_Name"]);
        for name in &names {
            assert!(scene.contains(&format!("[node name=\"{name}\" parent=\".\" index=\"0\"]")), "{name} in {scene}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A mesh hung under a bone is a child of the bone attachment Godot makes, and gets its material in the scene like any other.
    #[test]
    fn a_mesh_under_a_bone_gets_its_material_in_the_scene() {
        let dir = temp("under-bone");
        let path = write_rigged_quad(&dir);
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let attributes = json!({ "POSITION": doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"], "TEXCOORD_0": doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] });
        let indices = doc["meshes"][0]["primitives"][0]["indices"].clone();
        doc["meshes"].as_array_mut().unwrap().push(json!({ "name": "CapMesh", "primitives": [{ "attributes": attributes, "indices": indices, "material": 0 }] }));
        // Cap hangs from Knee, a bone; Brim from a plain node under Cap.
        doc["nodes"].as_array_mut().unwrap().push(json!({ "name": "Cap", "mesh": 1, "children": [4] }));
        doc["nodes"].as_array_mut().unwrap().push(json!({ "name": "Brim", "mesh": 1 }));
        doc["nodes"][2]["children"] = json!([3]);
        std::fs::write(&path, doc.to_string()).unwrap();
        let mesh = load(&path).unwrap();
        let plan = crate::export::Plan::new(&dir.join("out"), "rig", &["Skin"]);
        crate::export::write(&plan, &mesh, &flat_maps(&mesh), &std::sync::atomic::AtomicU32::new(0)).unwrap();
        let scene = std::fs::read_to_string(dir.join("out").join(&plan.scene)).unwrap();
        assert!(scene.contains("[node name=\"Cap\" parent=\"Skeleton3D/Knee\" index=\"0\"]"), "{scene}");
        assert!(scene.contains("[node name=\"Brim\" parent=\"Skeleton3D/Knee/Cap\" index=\"0\"]"), "{scene}");
        assert!(scene.contains("[node name=\"Body\" parent=\"Skeleton3D\" index=\"0\"]"), "{scene}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A bone that is itself a mesh: Godot hangs the mesh off the bone's attachment, and the scene gives it its material there.
    #[test]
    fn a_bone_that_is_a_mesh_gets_its_material_in_the_scene() {
        let dir = temp("bone-mesh");
        let path = write_rigged_quad(&dir);
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let attributes = json!({ "POSITION": doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"], "TEXCOORD_0": doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] });
        let indices = doc["meshes"][0]["primitives"][0]["indices"].clone();
        doc["meshes"].as_array_mut().unwrap().push(json!({ "name": "PelvisMesh", "primitives": [{ "attributes": attributes, "indices": indices, "material": 0 }] }));
        // Hip is a bone of the skin and draws a mesh itself.
        doc["nodes"][1]["mesh"] = json!(1);
        std::fs::write(&path, doc.to_string()).unwrap();
        let mesh = load(&path).unwrap();
        assert_eq!(mesh.parts.len(), 2, "the bone's mesh is painted with the rest");
        let plan = crate::export::Plan::new(&dir.join("out"), "rig", &["Skin"]);
        crate::export::write(&plan, &mesh, &flat_maps(&mesh), &std::sync::atomic::AtomicU32::new(0)).unwrap();
        let scene = std::fs::read_to_string(dir.join("out").join(&plan.scene)).unwrap();
        assert!(scene.contains("[node name=\"Hip\" parent=\"Skeleton3D/Hip\" index=\"0\"]"), "{scene}");
        assert!(scene.contains("[node name=\"Body\" parent=\"Skeleton3D\" index=\"0\"]"), "{scene}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file Umber couldn't keep still tells its export why, after the project is saved and opened again.
    #[test]
    fn a_file_that_could_not_be_kept_remembers_why_in_a_project() {
        let source = ModelSource::unusable("it is squeezed", Some("its skeleton and its 2 animations".into()));
        let again = ModelSource::from_glb(&source.to_glb()).unwrap();
        assert_eq!(again.unusable.as_deref(), Some("it is squeezed"));
        assert_eq!(static_note("Fox", &again, "it is squeezed").unwrap(), "Fox went out as one static mesh, without its skeleton and its 2 animations, because it is squeezed.");
    }

    #[test]
    fn the_source_survives_a_project_file() {
        let dir = temp("src");
        let mesh = load(&write_rigged_quad(&dir)).unwrap();
        let source = mesh.source.unwrap();
        let again = ModelSource::from_glb(&source.to_glb()).unwrap();
        assert_eq!(again.instances, source.instances);
        assert_eq!(again.json["nodes"], source.json["nodes"]);
        assert_eq!(again.bin, source.bin);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `UMBER_SAMPLE=model.glb UMBER_SAMPLE_OUT=dir cargo test --release export_sample -- --ignored`:
    /// a real model exported as it would be with its colour left plain, to look at in Godot.
    #[test]
    #[ignore = "needs a model; run by hand"]
    fn export_sample() {
        let (Some(path), Some(out)) = (std::env::var_os("UMBER_SAMPLE"), std::env::var_os("UMBER_SAMPLE_OUT")) else { return };
        let mut mesh = load(std::path::Path::new(&path)).unwrap();
        if std::env::var_os("UMBER_SAMPLE_PLAIN").is_some() {
            mesh.source = None;
        }
        eprintln!("{} parts, source kept: {}", mesh.parts.len(), mesh.source.is_some());
        // Through the real pipeline: each material seeded from the file, a stripe of red paint
        // on top, composited and read back.
        let (device, queue) = crate::texset::tests::gpu();
        let mut comp = crate::texset::Compositor::new(&device, &queue);
        let n = 1024u32;
        let maps: Vec<crate::export::SetMaps> = mesh
            .materials
            .iter()
            .map(|m| {
                let mut set = comp.new_set(&device, &queue, m, n);
                let paint = crate::texset::Layer::paint(&device, "Stripe", n);
                let px = paint.pixels().unwrap().clone();
                let stripe: Vec<u8> = (0..n * n).flat_map(|i| if (i / n) / 64 % 2 == 0 { [220, 30, 30, 255] } else { [0; 4] }).collect();
                px.write_map(&queue, 0, &stripe);
                set.layers.push(paint);
                set.touch();
                comp.update(&device, &queue, &mut set);
                crate::export::read_maps(&device, &queue, &set.maps(), n, false)
            })
            .collect();
        let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
        let plan = crate::export::Plan::new(std::path::Path::new(&out), "sample", &names);
        crate::export::write(&plan, &mesh, &maps, &std::sync::atomic::AtomicU32::new(0)).unwrap();
        // And the FBX, which points at the maps beside it.
        let fbx_maps: Vec<crate::fbx::MaterialMaps> = plan.materials.iter().map(|m| crate::fbx::MaterialMaps { colour: Some(m.maps[0].clone()), normal: Some(m.maps[2].clone()), emission: None }).collect();
        let note = crate::fbx::write(&std::path::Path::new(&out).join("sample.fbx"), &mesh, "sample", &fbx_maps).unwrap();
        eprintln!("wrote {} (fbx note: {note:?})", out.to_string_lossy());
    }
}
