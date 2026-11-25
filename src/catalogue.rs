//! The material library that comes with Umber: graphs beyond the starters (woods by species
//! and cut, glass, skin tones, fabrics, foods...), shipped as `.umbermat` files in
//! `assets/library` and shown on the shelf in sections of their own. Each is the same kind of
//! thing as one of your own: open it in the graph, change it, save your own from it.

use std::sync::OnceLock;

use crate::library::Saved;

#[path = "catalogue_files.rs"]
mod files;

/// Every library material, in shelf order.
pub fn all() -> &'static [Saved] {
    static ALL: OnceLock<Vec<Saved>> = OnceLock::new();
    ALL.get_or_init(|| {
        files::FILES
            .iter()
            .map(|(group, text)| {
                let m = crate::library::parse(text.as_bytes()).unwrap_or_else(|e| panic!("a library material: {e:#}"));
                // Its section on the shelf rides in the folder, as yours do.
                crate::library::Saved { folder: group.to_string(), ..m }
            })
            .collect()
    })
}

/// The library's sections, in shelf order.
pub fn groups() -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    for m in all() {
        if !out.contains(&m.folder.as_str()) {
            out.push(&m.folder);
        }
    }
    out
}

/// The library material made by this graph, if it is one.
pub fn named(g: &crate::graph::Graph) -> Option<&'static Saved> {
    all().iter().find(|m| m.graph == *g)
}
