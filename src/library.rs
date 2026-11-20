//! Your own materials: graphs saved by name in the settings folder, so they're on the
//! Materials shelf in every project, beside the starters.

use std::path::PathBuf;

use crate::graph::Graph;

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    pub name: String,
    pub graph: Graph,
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

pub fn remove(name: &str) -> anyhow::Result<()> {
    let dir = dir().ok_or_else(|| anyhow::anyhow!("no settings folder"))?;
    std::fs::remove_file(dir.join(file_name(name)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_tidy() {
        assert_eq!(file_name("Worn brass"), "worn-brass.json");
        assert_eq!(file_name("  rust / grime!! "), "rust-grime.json");
        assert_eq!(file_name("///"), "material.json");
    }
}
