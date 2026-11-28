//! Brush presets: a brush as you set it up (size, tip, spacing, flow, hardness, grain, the
//! picture it paints with, what the pen changes, which channels it paints) kept under a name to
//! pick again, and brush tips brought in from Photoshop's .abr files.
//!
//! A preset keeps the brush's own settings by name rather than as a copy of the whole struct,
//! so a setting added to the brush later comes into presets without a change here (see
//! [`KEPT`]), and an old preset that lacks it leaves it as it is. They live in
//! `brushes/presets.json` in the preferences folder; tips from a .abr file are written beside
//! it as pictures in `brushes/tips/`, which a preset's tip points at.

use std::path::PathBuf;

use serde_json::{Map, Value};

/// The brush settings a preset keeps, by their names in the saved brush. Colours, the pressure
/// curve (that belongs to the pen), mirrors and the selection tools' settings stay as they are.
pub const KEPT: &[&str] = &[
    "size",
    "opacity",
    "flow",
    "hardness",
    "rough",
    "metal",
    "height",
    "pen_size",
    "pen_opacity",
    "pen_tilt",
    "steady",
    "catch_up",
    "paint_colour",
    "paint_rough",
    "paint_metal",
    "paint_height",
    "paint_glow",
    "glow",
    "paint_alpha",
    "alpha",
    "paint_coat",
    "coat",
    "paint_sheen",
    "sheen",
    "paint_subsurface",
    "subsurface",
    "paint_aniso",
    "aniso",
    "paint_transmission",
    "transmission",
    "use_texture",
    "texture",
    "projection",
    "texture_scale",
    "texture_turn",
    "texture_break_up",
    "stroke_reach",
    "edge_angle",
    "tip",
    "dynamics",
];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Preset {
    pub name: String,
    /// The kept settings, as the brush saves them.
    pub settings: Map<String, Value>,
}

impl Preset {
    /// The kept settings of `brush` (the brush as the project file saves it), under `name`.
    pub fn capture(name: impl Into<String>, brush: &Value) -> Self {
        let mut settings = Map::new();
        if let Value::Object(all) = brush {
            for key in KEPT {
                if let Some(v) = all.get(*key) {
                    settings.insert((*key).to_owned(), v.clone());
                }
            }
        }
        Self { name: name.into(), settings }
    }

    /// `brush` with the preset's settings laid over it.
    pub fn apply(&self, brush: &mut Value) {
        if let Value::Object(all) = brush {
            for (k, v) in &self.settings {
                // Only what this version keeps, so a hand-edited file can't set anything else.
                if KEPT.contains(&k.as_str()) {
                    all.insert(k.clone(), v.clone());
                }
            }
        }
    }

    /// The tip's picture, if it's one from a file.
    pub fn tip_file(&self) -> Option<PathBuf> {
        let tip = self.settings.get("tip")?;
        tip.get("File").and_then(Value::as_str).map(PathBuf::from)
    }

    /// A brush size, for the list.
    pub fn size(&self) -> Option<f32> {
        self.settings.get("size").and_then(Value::as_f64).map(|s| s as f32)
    }
}

/// The saved presets, and where.
pub struct Library {
    pub presets: Vec<Preset>,
    dir: Option<PathBuf>,
}

impl Library {
    pub fn load() -> Self {
        Self::in_dir(crate::help::config_dir().map(|d| d.join("brushes")))
    }

    pub fn in_dir(dir: Option<PathBuf>) -> Self {
        let presets = dir.as_ref().and_then(|d| std::fs::read(d.join("presets.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { presets, dir }
    }

    fn save(&self) {
        let Some(dir) = &self.dir else { return };
        let write = || -> anyhow::Result<()> {
            std::fs::create_dir_all(dir)?;
            let path = dir.join("presets.json");
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&self.presets)?)?;
            std::fs::rename(&tmp, path)?;
            Ok(())
        };
        if let Err(e) = write() {
            log::warn!("Couldn't save brush presets to {}: {e:#}", dir.display());
        }
    }

    /// Keep `preset`, in place of one with its name. True if it replaced one.
    pub fn add(&mut self, preset: Preset) -> bool {
        let replaced = if let Some(old) = self.presets.iter_mut().find(|p| p.name == preset.name) {
            *old = preset;
            true
        } else {
            self.presets.push(preset);
            false
        };
        self.save();
        replaced
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.presets.len() {
            let gone = self.presets.remove(i);
            // A tip picture that came from a file and nothing else uses goes with it.
            if let Some(file) = gone.tip_file().filter(|f| f.starts_with(self.tips_dir().unwrap_or_default()) && !self.presets.iter().any(|p| p.tip_file().as_deref() == Some(f.as_path()))) {
                let _ = std::fs::remove_file(file);
            }
            self.save();
        }
    }

    /// Where tips brought in from brush files are kept.
    pub fn tips_dir(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("tips"))
    }

    /// A name no preset has yet: "Brush 3".
    pub fn fresh_name(&self) -> String {
        (1..).map(|n| format!("Brush {n}")).find(|n| !self.presets.iter().any(|p| &p.name == n)).unwrap_or_default()
    }

    /// Bring in the tips of a Photoshop brush file as presets laid over `base` (the brush as
    /// it is now): each keeps the tip, the spacing and the angle the file gave it, and the
    /// rest as it is. Returns how many came in.
    pub fn import_abr(&mut self, bytes: &[u8], file_stem: &str, base: &Value) -> anyhow::Result<usize> {
        let tips = crate::abr::read(bytes)?;
        let Some(dir) = self.tips_dir() else { anyhow::bail!("there's nowhere to keep them: no preferences folder") };
        std::fs::create_dir_all(&dir)?;
        let stem = safe_word(file_stem);
        let mut count = 0;
        for (i, t) in tips.iter().enumerate() {
            let image = image::GrayImage::from_raw(t.width, t.height, t.grey.clone()).ok_or_else(|| anyhow::anyhow!("a tip's picture is the wrong size"))?;
            let path = dir.join(format!("{stem}-{:03}.png", i + 1));
            image.save(&path)?;
            let name = t.name.as_deref().map(clean_name).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{file_stem} {}", i + 1));
            let mut preset = Preset::capture(name, base);
            preset.settings.insert("tip".into(), serde_json::json!({ "File": path }));
            // Dabs as far apart as the file says, and turned as it says; the other dynamics stay.
            let mut dynamics = preset.settings.get("dynamics").cloned().unwrap_or_else(|| Value::Object(Map::new()));
            if let Value::Object(d) = &mut dynamics {
                d.insert("spacing".into(), t.spacing.map_or(0.2, |s| s.clamp(0.01, 1.5)).into());
                d.insert("angle".into(), t.angle.unwrap_or(0.0).into());
            }
            preset.settings.insert("dynamics".into(), dynamics);
            // A name already used gets the file's number after it, so none is lost.
            if self.presets.iter().any(|p| p.name == preset.name) {
                preset.name = format!("{} {}", preset.name, i + 1);
            }
            self.presets.push(preset);
            count += 1;
        }
        self.save();
        Ok(count)
    }
}

/// A name as a brush file wrote it, without the picture file's ending it often carries.
fn clean_name(name: &str) -> String {
    let name = name.trim();
    let lower = name.to_lowercase();
    let stem = [".png", ".jpg", ".jpeg", ".tif", ".tiff", ".psd", ".bmp", ".gif"].iter().find(|e| lower.ends_with(**e)).map_or(name, |e| &name[..name.len() - e.len()]);
    stem.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn safe_word(name: &str) -> String {
    let w: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '-' }).collect();
    let w = w.trim_matches('-').to_lowercase();
    if w.is_empty() { "brushes".into() } else { w }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn brush() -> Value {
        json!({ "size": 40.0, "opacity": 0.8, "flow": 0.5, "hardness": 0.3, "tip": { "Stamp": "Chalk" }, "dynamics": { "spacing": 0.15, "scatter": 0.04 }, "palette": [[1, 2, 3]], "mirror_axes": 1, "paint_colour": true })
    }

    #[test]
    fn a_preset_keeps_the_brush_and_leaves_the_rest() {
        let p = Preset::capture("Chalk", &brush());
        assert_eq!(p.settings.get("size"), Some(&json!(40.0)));
        assert!(!p.settings.contains_key("palette") && !p.settings.contains_key("mirror_axes"), "colours and mirrors aren't part of a brush");
        let mut other = json!({ "size": 5.0, "opacity": 1.0, "palette": [[9, 9, 9]], "mirror_axes": 0, "somethingNew": 3 });
        p.apply(&mut other);
        assert_eq!(other["size"], json!(40.0));
        assert_eq!(other["tip"], json!({ "Stamp": "Chalk" }));
        assert_eq!(other["palette"], json!([[9, 9, 9]]));
        assert_eq!(other["somethingNew"], json!(3));
        // A hand-edited file can't set what a preset doesn't keep.
        let mut sneaky = p.clone();
        sneaky.settings.insert("mirror_axes".into(), json!(7));
        sneaky.apply(&mut other);
        assert_eq!(other["mirror_axes"], json!(0));
    }

    #[test]
    fn presets_save_replace_and_go() {
        let dir = std::env::temp_dir().join(format!("umber-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut lib = Library::in_dir(Some(dir.clone()));
        assert_eq!(lib.fresh_name(), "Brush 1");
        assert!(!lib.add(Preset::capture("Chalk", &brush())));
        assert_eq!(lib.fresh_name(), "Brush 1");
        let mut bigger = brush();
        bigger["size"] = json!(90.0);
        assert!(lib.add(Preset::capture("Chalk", &bigger)), "the same name replaces");
        assert_eq!(lib.presets.len(), 1);
        let again = Library::in_dir(Some(dir.clone()));
        assert_eq!(again.presets, lib.presets, "kept for next time");
        lib.remove(0);
        assert!(Library::in_dir(Some(dir.clone())).presets.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_brush_file_comes_in_as_presets_with_tips_kept_as_pictures() {
        let dir = std::env::temp_dir().join(format!("umber-abr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut lib = Library::in_dir(Some(dir.clone()));
        let n = lib.import_abr(&crate::abr::tests::sample_file(), "Chalks", &brush()).unwrap();
        assert_eq!(n, 2);
        assert_eq!(lib.presets.len(), 2);
        let first = &lib.presets[0];
        assert_eq!(first.name, "Chalks 1");
        assert_eq!(first.size(), Some(40.0), "the rest of the brush is as it was");
        let file = first.tip_file().expect("a tip from a file");
        assert!(file.exists(), "the picture is kept beside the presets");
        assert!((first.settings["dynamics"]["spacing"].as_f64().unwrap() - 0.2).abs() < 1e-6, "a file with no spacing gets a sensible one");
        // Forgetting one takes its picture; the other's stays.
        lib.remove(0);
        assert!(!file.exists());
        assert!(lib.presets[0].tip_file().unwrap().exists());
        // A file that isn't a brush file says so and adds nothing.
        assert!(lib.import_abr(b"not a brush file", "x", &brush()).is_err());
        assert_eq!(lib.presets.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_lose_a_picture_files_ending() {
        assert_eq!(clean_name("Untitled-Floated_Layer__46.png"), "Untitled-Floated Layer 46");
        assert_eq!(clean_name("Rough chalk"), "Rough chalk");
        assert_eq!(clean_name("Dry brush 2.5"), "Dry brush 2.5");
    }
}
