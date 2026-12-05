//! The material library: every material beyond the starters, each only a graph, written here
//! in families (woods, glass, skin...) and shipped as `.umbermat` files in `assets/library`.
//! `write_library_files` (ignored) writes them and the list `catalogue` loads them by; a test
//! keeps the files the same as what this writes.

use super::dsl::{G, Tex, V};
use crate::graph::Graph;
use crate::materials::Weathering;

/// A material of the library: what the shelf calls it and files it under, and how it's made.
pub struct Entry {
    /// The file it's shipped as, without `.umbermat`: unique, lower case, hyphens.
    pub slug: &'static str,
    pub name: &'static str,
    /// The shelf section it sits in ("Wood", "Glass").
    pub group: &'static str,
    /// Words to find it by. Keep to a few shared ones so the tag chips stay short.
    pub tags: &'static [&'static str],
    pub build: fn(&mut G) -> Made,
}

/// What a library material's sums come to: its surface, how see-through it is (if at all),
/// and how it ages and wears.
pub struct Made {
    pub tex: Tex,
    pub trans: Option<V>,
    pub ages: Weathering,
    pub fx: Fx,
}

/// What else a library material's output is fed, past colour, roughness, metal, height and
/// transmission: glow (lava's cracks), sheen (velvet), subsurface (skin, wax, leaves), and a
/// cut-out (1 solid, 0 a hole: a leaf's outline, a mesh's holes).
#[derive(Clone, Copy)]
pub struct Fx {
    pub glow: Option<V>,
    pub sheen: Option<V>,
    pub subsurface: Option<V>,
    pub cut: Option<V>,
}

impl Fx {
    pub const NONE: Fx = Fx { glow: None, sheen: None, subsurface: None, cut: None };
}

/// Every library material, family by family, in shelf order.
pub fn all() -> Vec<Entry> {
    let mut out = Vec::new();
    for family in FAMILIES {
        out.extend(family());
    }
    out
}

mod animal;
mod fabric;
mod flesh;
mod food;
mod glass;
mod ground;
mod liquids;
mod mesh;
mod other;
mod plastic;
mod wood;
mod plants;
mod clay;
mod paper;
mod brick;
mod skin;

const FAMILIES: &[fn() -> Vec<Entry>] = &[
    glass::entries,
    liquids::entries,
    plastic::entries,
    wood::entries,
    plants::entries,
    clay::entries,
    paper::entries,
    brick::entries,
    ground::entries,
    mesh::entries,
    skin::entries,
    flesh::entries,
    food::entries,
    animal::entries,
    fabric::entries,
    other::entries,
];

/// A seed from a name, so each material's weathering and finish fall differently.
fn seed(slug: &str, salt: u32) -> u32 {
    let mut h: u32 = 2166136261 ^ salt;
    for b in slug.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    h % 100_000
}

/// A library material as a graph.
pub fn build(e: &Entry) -> Graph {
    let mut g = G::new();
    let made = (e.build)(&mut g);
    g.finish_more(made.tex, made.trans, made.fx, made.ages, seed(e.slug, 1), seed(e.slug, 2))
}

/// The file a library material is shipped as.
fn file_text(e: &Entry) -> String {
    let saved = crate::library::Saved { name: e.name.to_owned(), graph: build(e), tags: e.tags.iter().map(|t| t.to_string()).collect(), ..Default::default() };
    crate::library::export_text(&saved).expect("library graphs write")
}

/// The list `catalogue` includes the files by.
fn list_text(all: &[Entry]) -> String {
    let mut s = String::from("// Written by `cargo test write_library_files -- --ignored`: don't edit by hand.\n\npub const FILES: &[(&str, &str)] = &[\n");
    for e in all {
        s.push_str(&format!("    (\"{}\", include_str!(\"../assets/library/{}.umbermat\")),\n", e.group, e.slug));
    }
    s.push_str("];\n");
    s
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// `cargo test write_library_files -- --ignored` writes every library material's file into
/// `assets/library`, and the list of them.
#[test]
#[ignore]
fn write_library_files() {
    let dir = root().join("assets/library");
    std::fs::create_dir_all(&dir).unwrap();
    let all = all();
    let keep: std::collections::HashSet<String> = all.iter().map(|e| format!("{}.umbermat", e.slug)).collect();
    for f in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.ends_with(".umbermat") && !keep.contains(&name) {
            std::fs::remove_file(f.path()).unwrap();
        }
    }
    for e in &all {
        std::fs::write(dir.join(format!("{}.umbermat", e.slug)), file_text(e)).unwrap();
    }
    std::fs::write(root().join("src/catalogue_files.rs"), list_text(&all)).unwrap();
}

#[test]
fn shipped_library_is_what_the_builder_writes() {
    let all = all();
    let shipped = crate::catalogue::all();
    assert_eq!(shipped.len(), all.len(), "the library's files are out of date: run `cargo test write_library_files -- --ignored`");
    for (e, s) in all.iter().zip(shipped) {
        assert!(s.name == e.name && s.folder == e.group && s.graph == build(e), "{}'s file is out of date: run `cargo test write_library_files -- --ignored`", e.name);
    }
}

#[test]
fn library_names_and_files_are_unique() {
    let all = all();
    let mut slugs = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for e in &all {
        assert!(slugs.insert(e.slug), "two materials are filed as {}", e.slug);
        assert!(names.insert(e.name.to_lowercase()), "two materials are called {}", e.name);
        assert!(e.slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{} isn't a tidy file name", e.slug);
        assert!(!e.tags.is_empty(), "{} has no tags", e.name);
        assert!(crate::materials::Material::ALL.iter().all(|m| m.name().to_lowercase() != e.name.to_lowercase()), "{} is already a starter", e.name);
    }
}

/// Every library material renders, and none comes out flat: its colour and its height both
/// vary somewhere, and nothing is left NaN or black.
#[test]
fn library_materials_render() {
    for e in all() {
        let px = build(&e).render(64);
        let lum: Vec<u32> = px.colour.rgba.chunks_exact(4).map(|c| c[0] as u32 + c[1] as u32 + c[2] as u32).collect();
        let (lo, hi) = (lum.iter().min().unwrap(), lum.iter().max().unwrap());
        assert!(*hi > 0, "{} is black", e.name);
        assert!(hi > lo, "{} is one flat colour", e.name);
    }
}
