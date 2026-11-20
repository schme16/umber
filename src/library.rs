//! Your own materials: graphs saved by name in the settings folder, so they're on the
//! Materials shelf in every project, beside the starters.

use std::path::PathBuf;

use crate::graph::Graph;

#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    pub name: String,
    pub graph: Graph,
    /// Words to find it by ("metal", "worn"), as you gave them.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The folder it's shown in under Yours; empty for none.
    #[serde(default)]
    pub folder: String,
}

fn dir() -> Option<PathBuf> {
    crate::help::config_dir().map(|d| d.join("materials"))
}

/// A file name for a material's name: letters and digits kept, the rest made dashes.
fn file_name(name: &str) -> String {
    let mut s: String = name.trim().chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-');
    format!("{}.json", if s.is_empty() { "material" } else { s })
}

/// Every saved material, by name.
pub fn load() -> Vec<Saved> {
    let Some(dir) = dir() else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut all: Vec<Saved> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Saved>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|s| s.graph.output().is_some())
        .collect();
    all.sort_by_key(|s| s.name.to_lowercase());
    all
}

/// Save under a name, replacing one of the same name.
pub fn save(saved: &Saved) -> anyhow::Result<()> {
    let dir = dir().ok_or_else(|| anyhow::anyhow!("no settings folder"))?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file_name(&saved.name));
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(saved)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// A shared material's file: `.umbermat`, a small JSON of its name and graph.
pub const EXTENSION: &str = "umbermat";

#[derive(serde::Serialize, serde::Deserialize)]
struct Shared {
    /// Says what the file is, and which version of it.
    umber_material: u32,
    name: String,
    graph: Graph,
    #[serde(default)]
    tags: Vec<String>,
}

pub fn is_material_file(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Write a material to share.
pub fn export(saved: &Saved, path: &std::path::Path) -> anyhow::Result<()> {
    let file = Shared { umber_material: 1, name: saved.name.clone(), graph: saved.graph.clone(), tags: saved.tags.clone() };
    std::fs::write(path, serde_json::to_vec_pretty(&file)?)?;
    Ok(())
}

/// Read a shared material.
pub fn read_file(path: &std::path::Path) -> anyhow::Result<Saved> {
    let bytes = std::fs::read(path)?;
    let file: Shared = serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("it isn't an Umber material"))?;
    anyhow::ensure!(file.graph.output().is_some(), "it has no material output");
    Ok(Saved { name: file.name, graph: file.graph, tags: file.tags, folder: String::new() })
}

/// `name`, or "name 2", "name 3"... whichever isn't taken by one of `mine`.
pub fn free_name(name: &str, mine: &[Saved]) -> String {
    let taken = |n: &str| mine.iter().any(|m| file_name(&m.name) == file_name(n));
    if !taken(name) {
        return name.to_owned();
    }
    (2..).map(|k| format!("{name} {k}")).find(|n| !taken(n)).expect("some number is free")
}

/// Favourites on the shelf, by key ("starter:Steel", "mine:Worn brass"), kept in the settings
/// folder beside the materials.
fn shelf_file() -> Option<PathBuf> {
    crate::help::config_dir().map(|d| d.join("shelf.json"))
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Shelf {
    favourites: Vec<String>,
}

pub fn favourites() -> std::collections::HashSet<String> {
    shelf_file()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Shelf>(&b).ok())
        .map(|s| s.favourites.into_iter().collect())
        .unwrap_or_default()
}

pub fn set_favourites(all: &std::collections::HashSet<String>) -> anyhow::Result<()> {
    let path = shelf_file().ok_or_else(|| anyhow::anyhow!("no settings folder"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut favourites: Vec<String> = all.iter().cloned().collect();
    favourites.sort();
    std::fs::write(path, serde_json::to_vec_pretty(&Shelf { favourites })?)?;
    Ok(())
}

/// Tags typed as "metal, worn , Rusty" kept as ["metal", "worn", "rusty"].
pub fn parse_tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in text.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

pub fn remove(name: &str) -> anyhow::Result<()> {
    let dir = dir().ok_or_else(|| anyhow::anyhow!("no settings folder"))?;
    std::fs::remove_file(dir.join(file_name(name)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_round_trip() {
        let dir = std::env::temp_dir().join(format!("umber-mat-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let saved = Saved { name: "Worn brass".into(), graph: Graph::default(), tags: vec!["metal".into()], ..Default::default() };
        let path = dir.join("worn-brass.umbermat");
        export(&saved, &path).unwrap();
        assert!(is_material_file(&path));
        assert_eq!(read_file(&path).unwrap(), saved);
        std::fs::write(dir.join("junk.umbermat"), b"{}").unwrap();
        assert!(read_file(&dir.join("junk.umbermat")).is_err());
        assert_eq!(free_name("Worn brass", &[saved.clone()]), "Worn brass 2");
        assert_eq!(free_name("Steel", &[saved]), "Steel");
        assert_eq!(parse_tags("metal, worn , Rusty,,metal"), ["metal", "worn", "rusty"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_names_are_tidy() {
        assert_eq!(file_name("Worn brass"), "worn-brass.json");
        assert_eq!(file_name("  rust / grime!! "), "rust-grime.json");
        assert_eq!(file_name("///"), "material.json");
    }
}
