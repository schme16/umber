//! STL and PLY: the formats scans and 3D-printing models come in. Both are plain lists of
//! triangles (PLY may have UVs); neither carries materials, so the model gets one.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::mesh::{Material, Mesh, Submesh, Vertex};

/// A mesh from positions (welded where they're the same point, so it unwraps as one surface),
/// optional UVs per vertex, and triangles.
fn build(positions: Vec<[f32; 3]>, uvs: Option<Vec<[f32; 2]>>, triangles: Vec<[u32; 3]>, weld: bool) -> Mesh {
    let (positions, uvs, triangles) = if weld && uvs.is_none() {
        let mut map: HashMap<[u32; 3], u32> = HashMap::new();
        let mut kept = Vec::new();
        let remap: Vec<u32> = positions
            .iter()
            .map(|p| {
                let key = p.map(f32::to_bits);
                *map.entry(key).or_insert_with(|| {
                    kept.push(*p);
                    kept.len() as u32 - 1
                })
            })
            .collect();
        let tris = triangles.iter().map(|t| t.map(|i| remap[i as usize])).collect();
        (kept, None, tris)
    } else {
        (positions, uvs, triangles)
    };
    let has_uvs = uvs.is_some();
    let mut vertices: Vec<Vertex> = positions
        .iter()
        .enumerate()
        .map(|(i, p)| Vertex { pos: *p, normal: [0.0; 3], uv: uvs.as_ref().map_or([0.0; 2], |u| u[i]), tangent: [0.0; 4] })
        .collect();
    let indices: Vec<u32> = triangles.into_iter().filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).flatten().collect();
    crate::mesh::compute_normals(&mut vertices, &indices);
    Mesh {
        name: String::new(),
        submeshes: vec![Submesh { material: 0, index_start: 0, index_count: indices.len() as u32 }],
        vertices,
        indices,
        has_uvs,
        materials: vec![Material::named("Material")],
        parts: Vec::new(),
        source: None,
    }
}

// ---------------------------------------------------------------- STL

pub fn load_stl(path: &Path) -> Result<Mesh> {
    let bytes = std::fs::read(path)?;
    stl(&bytes)
}

fn stl(bytes: &[u8]) -> Result<Mesh> {
    // Binary files have an 80-byte header and a count that says exactly how long they are;
    // text ones start "solid" (and some binary ones do too, so the length decides).
    let binary = bytes.len() >= 84 && {
        let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        84 + n * 50 == bytes.len()
    };
    let mut positions = Vec::new();
    if binary {
        let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        for t in 0..n {
            let at = 84 + t * 50 + 12;
            for k in 0..3 {
                let f = |o: usize| f32::from_le_bytes(bytes[at + k * 12 + o..at + k * 12 + o + 4].try_into().unwrap());
                positions.push([f(0), f(4), f(8)]);
            }
        }
    } else {
        let text = std::str::from_utf8(bytes).context("not a text or binary STL")?;
        for line in text.lines() {
            let mut w = line.split_whitespace();
            if w.next() == Some("vertex") {
                let v: Vec<f32> = w.take(3).map(|s| s.parse().unwrap_or(0.0)).collect();
                if v.len() == 3 {
                    positions.push([v[0], v[1], v[2]]);
                }
            }
        }
    }
    if positions.len() < 3 {
        bail!("no triangles in it");
    }
    let triangles = (0..positions.len() as u32 / 3).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    Ok(build(positions, None, triangles, true))
}

// ---------------------------------------------------------------- PLY

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn parse(s: &str) -> Option<Scalar> {
        Some(match s {
            "char" | "int8" => Scalar::I8,
            "uchar" | "uint8" => Scalar::U8,
            "short" | "int16" => Scalar::I16,
            "ushort" | "uint16" => Scalar::U16,
            "int" | "int32" => Scalar::I32,
            "uint" | "uint32" => Scalar::U32,
            "float" | "float32" => Scalar::F32,
            "double" | "float64" => Scalar::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Scalar::I8 | Scalar::U8 => 1,
            Scalar::I16 | Scalar::U16 => 2,
            Scalar::I32 | Scalar::U32 | Scalar::F32 => 4,
            Scalar::F64 => 8,
        }
    }
}

#[derive(Debug)]
enum Property {
    One(String, Scalar),
    List(String, Scalar, Scalar),
}

struct Element {
    name: String,
    count: usize,
    props: Vec<Property>,
}

/// Reads values one at a time from text or binary.
enum Values<'a> {
    Text(std::str::SplitWhitespace<'a>),
    Binary { bytes: &'a [u8], at: usize, big: bool },
}

impl Values<'_> {
    fn next(&mut self, s: Scalar) -> Result<f64> {
        match self {
            Values::Text(words) => Ok(words.next().context("the file ends early")?.parse::<f64>()?),
            Values::Binary { bytes, at, big } => {
                let n = s.size();
                let raw = bytes.get(*at..*at + n).context("the file ends early")?;
                *at += n;
                let mut b = [0u8; 8];
                b[..n].copy_from_slice(raw);
                if *big {
                    b[..n].reverse();
                }
                Ok(match s {
                    Scalar::I8 => b[0] as i8 as f64,
                    Scalar::U8 => b[0] as f64,
                    Scalar::I16 => i16::from_le_bytes([b[0], b[1]]) as f64,
                    Scalar::U16 => u16::from_le_bytes([b[0], b[1]]) as f64,
                    Scalar::I32 => i32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
                    Scalar::U32 => u32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
                    Scalar::F32 => f32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
                    Scalar::F64 => f64::from_le_bytes(b),
                })
            }
        }
    }
}

pub fn load_ply(path: &Path) -> Result<Mesh> {
    let bytes = std::fs::read(path)?;
    ply(&bytes)
}

fn ply(bytes: &[u8]) -> Result<Mesh> {
    let end = bytes.windows(10).position(|w| w == b"end_header").context("no PLY header")?;
    let body_start = end + bytes[end..].iter().position(|&b| b == b'\n').context("no PLY header")? + 1;
    let header = std::str::from_utf8(&bytes[..end])?;
    let mut format = "";
    let mut elements: Vec<Element> = Vec::new();
    for line in header.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => format = f,
            ["element", name, count] => elements.push(Element { name: name.to_string(), count: count.parse()?, props: Vec::new() }),
            ["property", "list", c, t, name] => {
                if let (Some(e), Some(c), Some(t)) = (elements.last_mut(), Scalar::parse(c), Scalar::parse(t)) {
                    e.props.push(Property::List(name.to_string(), c, t));
                }
            }
            ["property", t, name] => {
                if let (Some(e), Some(t)) = (elements.last_mut(), Scalar::parse(t)) {
                    e.props.push(Property::One(name.to_string(), t));
                }
            }
            _ => {}
        }
    }
    let body = &bytes[body_start..];
    let mut values = match format {
        "ascii" => Values::Text(std::str::from_utf8(body)?.split_whitespace()),
        "binary_little_endian" => Values::Binary { bytes: body, at: 0, big: false },
        "binary_big_endian" => Values::Binary { bytes: body, at: 0, big: true },
        other => bail!("unknown PLY format {other:?}"),
    };
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut triangles = Vec::new();
    for e in &elements {
        for _ in 0..e.count {
            let (mut p, mut uv, mut has_uv) = ([0f32; 3], [0f32; 2], false);
            for prop in &e.props {
                match prop {
                    Property::One(name, t) => {
                        let v = values.next(*t)? as f32;
                        match name.as_str() {
                            "x" => p[0] = v,
                            "y" => p[1] = v,
                            "z" => p[2] = v,
                            "s" | "u" | "texture_u" | "texture_s" => (uv[0], has_uv) = (v, true),
                            // PLY's v runs up, like OBJ's; Umber's runs down.
                            "t" | "v" | "texture_v" | "texture_t" => (uv[1], has_uv) = (1.0 - v, true),
                            _ => {}
                        }
                    }
                    Property::List(name, c, t) => {
                        let n = values.next(*c)? as usize;
                        let list: Vec<u32> = (0..n).map(|_| values.next(*t).map(|v| v as u32)).collect::<Result<_>>()?;
                        if e.name == "face" && (name == "vertex_indices" || name == "vertex_index") {
                            // A fan for anything bigger than a triangle.
                            for k in 1..list.len().saturating_sub(1) {
                                triangles.push([list[0], list[k], list[k + 1]]);
                            }
                        }
                    }
                }
            }
            if e.name == "vertex" {
                positions.push(p);
                if has_uv {
                    uvs.push(uv);
                }
            }
        }
    }
    if triangles.is_empty() {
        bail!("no faces in it (a point cloud can't be painted)");
    }
    let n = positions.len() as u32;
    if triangles.iter().flatten().any(|&i| i >= n) {
        bail!("a face points at a vertex that isn't there");
    }
    let uvs = (uvs.len() == positions.len()).then_some(uvs);
    Ok(build(positions, uvs, triangles, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TETRA: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    const FACES: [[usize; 3]; 4] = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];

    #[test]
    fn stl_text_and_binary_weld_into_one_surface() {
        let mut text = String::from("solid t\n");
        let mut bin = vec![0u8; 80];
        bin.extend_from_slice(&(FACES.len() as u32).to_le_bytes());
        for f in FACES {
            text.push_str("facet normal 0 0 0\nouter loop\n");
            bin.extend_from_slice(&[0u8; 12]);
            for i in f {
                let p = TETRA[i];
                text.push_str(&format!("vertex {} {} {}\n", p[0], p[1], p[2]));
                for c in p {
                    bin.extend_from_slice(&c.to_le_bytes());
                }
            }
            text.push_str("endloop\nendfacet\n");
            bin.extend_from_slice(&[0u8; 2]);
        }
        text.push_str("endsolid t\n");
        for m in [stl(text.as_bytes()).unwrap(), stl(&bin).unwrap()] {
            assert_eq!(m.vertices.len(), 4, "corners shared by faces are one vertex");
            assert_eq!(m.triangle_count(), 4);
            assert!(!m.has_uvs);
        }
    }

    #[test]
    fn ply_text_with_uvs_and_a_quad() {
        let src = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\nproperty float s\nproperty float t\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 0 0\n1 0 0 1 0\n1 1 0 1 1\n0 1 0 0 1\n4 0 1 2 3\n";
        let m = ply(src.as_bytes()).unwrap();
        assert_eq!(m.triangle_count(), 2, "the quad is split in two");
        assert!(m.has_uvs);
        assert_eq!(m.vertices[2].uv, [1.0, 0.0], "v flipped to run down");
    }

    #[test]
    fn ply_binary() {
        let mut b = b"ply\nformat binary_little_endian 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar uint vertex_indices\nend_header\n".to_vec();
        for p in [[0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                b.extend_from_slice(&c.to_le_bytes());
            }
        }
        b.push(3);
        for i in [0u32, 1, 2] {
            b.extend_from_slice(&i.to_le_bytes());
        }
        let m = ply(&b).unwrap();
        assert_eq!(m.triangle_count(), 1);
        assert!(!m.has_uvs);
    }
}
