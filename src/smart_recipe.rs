//! Smart materials and smart masks as data: a name and the parts to lay, which can be the
//! built-in ones (see [`crate::smart`]), a folder of your own layers saved for any model, or
//! one shared as a file. Everything in a part can be laid again on any model: what fills the
//! layer, its mask as a recipe, blend, opacity and colour adjustments. Painted pixels can't
//! move to another model's UVs, so they never come along.

use crate::brush_texture::{Projection, Source};
use crate::smart::ALL;
use crate::smart_mask::MaskRecipe;
use crate::texset::{Adjust, BlendMode, Channels, Fill, Follows, Layer, LayerKind};

/// What a smart material or smart mask is.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Recipe {
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub kind: Kind,
    /// Bottom layer first.
    pub parts: Vec<PartData>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    /// Layers in a folder.
    Material,
    /// Just a mask recipe, for the selected layer.
    Mask,
}

/// One layer of a recipe.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct PartData {
    pub name: String,
    /// What it lays: `None` for a mask recipe on its own.
    pub look: Option<Look>,
    pub mask: Option<MaskRecipe>,
    pub invert: bool,
    pub opacity: f32,
    pub blend: String,
    pub visible: bool,
    pub adjust: Adjust,
    pub follows: Option<Follows>,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Look {
    /// A texture or material laid across the layer, and how.
    Material { source: Source, projection: Projection, scale: f32, turn: f32, break_up: bool },
    /// A flat colour fill.
    Colour { colour: [u8; 3], rough: f32, metal: f32, height: f32, channels: [bool; 4] },
}

impl PartData {
    fn plain(name: &str, look: Option<Look>) -> Self {
        PartData { name: name.to_owned(), look, mask: None, invert: false, opacity: 1.0, blend: "Normal".into(), visible: true, adjust: Adjust::default(), follows: None }
    }

    pub fn blend_mode(&self) -> BlendMode {
        BlendMode::ALL.into_iter().find(|b| format!("{b:?}") == self.blend).unwrap_or(BlendMode::Normal)
    }
}

/// A built-in smart material as a recipe.
pub fn builtin(index: usize) -> Option<Recipe> {
    let smart = ALL.get(index)?;
    let parts = smart
        .parts
        .iter()
        .map(|p| {
            let look = Look::Material { source: Source::Material(p.material.into()), projection: Projection::Surface, scale: 1.0, turn: 0.0, break_up: true };
            PartData { mask: p.mask.map(|(from, _)| MaskRecipe::new(from)), invert: p.mask.is_some_and(|(_, i)| i), opacity: p.opacity, ..PartData::plain(p.name, Some(look)) }
        })
        .collect();
    Some(Recipe { name: smart.name.to_owned(), about: smart.about.to_owned(), kind: Kind::Material, parts })
}

/// A layer as a part, if it can be laid on another model: colour fills, and layers filled
/// with a material, pattern or graph (not one made from a file or from the model's own
/// texture, which don't travel). Its mask comes along when it's a smart mask.
fn part_of(l: &Layer) -> Result<PartData, String> {
    let look = match (&l.kind, &l.placed) {
        (LayerKind::Fill(f), _) => Look::Colour { colour: [f.colour.r(), f.colour.g(), f.colour.b()], rough: f.rough, metal: f.metal, height: f.height, channels: [f.channels.colour, f.channels.rough, f.channels.metal, f.channels.height] },
        (LayerKind::Paint, Some(p)) => {
            if matches!(p.source, Source::File(_) | Source::Model(_)) {
                return Err(format!("{} (filled from an image file or the model's own texture)", l.name));
            }
            let Some(t) = p.paint.texture else { return Err(format!("{} (not a laid material)", l.name)) };
            Look::Material { source: p.source.clone(), projection: t.projection, scale: p.scale, turn: p.turn, break_up: t.break_up }
        }
        (LayerKind::Paint, None) => return Err(format!("{} (hand-painted)", l.name)),
        (LayerKind::Folder, _) => return Err(format!("{} (a folder inside)", l.name)),
        (LayerKind::Filter(_), _) => return Err(format!("{} (a filter)", l.name)),
    };
    Ok(PartData {
        name: l.name.clone(),
        look: Some(look),
        mask: l.smart.as_ref().filter(|_| l.mask.is_some()).map(|s| s.recipe),
        invert: l.mask_invert,
        opacity: l.opacity,
        blend: format!("{:?}", l.blend),
        visible: l.visible,
        adjust: l.adjust,
        follows: l.follows,
    })
}

/// The folder (or loose layer) around layer `selected` as a recipe called `name`, and what had
/// to be left out: hand-painted layers, filters, nested folders, masks that are painted
/// rather than recipes. `None` when nothing in it can travel.
pub fn recipe_from_stack(name: &str, layers: &[Layer], selected: usize) -> Option<(Recipe, Vec<String>)> {
    let unit = crate::texset::stack_units(layers).into_iter().find(|u| u.contains(&selected))?;
    let alone = unit.len() == 1;
    let mut parts = Vec::new();
    let mut left_out = Vec::new();
    for l in layers[unit].iter().filter(|l| !l.is_folder() || alone) {
        match part_of(l) {
            Ok(p) => {
                if l.mask.is_some() && l.smart.is_none() {
                    left_out.push(format!("the hand-painted mask of {}", l.name));
                }
                parts.push(p);
            }
            Err(why) => left_out.push(why),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some((Recipe { name: name.to_owned(), about: String::new(), kind: Kind::Material, parts }, left_out))
}

/// A layer's smart mask as a recipe called `name`.
pub fn mask_recipe_of(name: &str, layer: &Layer) -> Option<Recipe> {
    let r = layer.smart.as_ref().filter(|_| layer.mask.is_some())?.recipe;
    let part = PartData { mask: Some(r), invert: layer.mask_invert, ..PartData::plain(name, None) };
    Some(Recipe { name: name.to_owned(), about: String::new(), kind: Kind::Mask, parts: vec![part] })
}

/// The Fill a colour part makes.
pub fn fill_of(colour: [u8; 3], rough: f32, metal: f32, height: f32, channels: [bool; 4]) -> Fill {
    Fill { colour: egui::Color32::from_rgb(colour[0], colour[1], colour[2]), rough, metal, height, channels: Channels { colour: channels[0], rough: channels[1], metal: channels[2], height: channels[3] } }
}

// ---------------------------------------------------------------- your own, on disk

/// A shared file's marker: `.umbersmart`, a small JSON of the recipe.
pub const EXTENSION: &str = "umbersmart";

#[derive(serde::Serialize, serde::Deserialize)]
struct Shared {
    umber_smart: u32,
    #[serde(flatten)]
    recipe: Recipe,
}

/// A recipe as the text of a file to share.
pub fn export_text(r: &Recipe) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(&Shared { umber_smart: 1, recipe: r.clone() })?)
}

/// A recipe from the bytes of a shared file.
pub fn parse(bytes: &[u8]) -> anyhow::Result<Recipe> {
    let file: Shared = serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("it isn't an Umber smart material or mask"))?;
    anyhow::ensure!(!file.recipe.parts.is_empty(), "it has nothing in it");
    anyhow::ensure!(file.recipe.parts.iter().all(|p| p.opacity.is_finite()), "it has a broken layer");
    Ok(file.recipe)
}

fn dir() -> Option<std::path::PathBuf> {
    crate::help::config_dir().map(|d| d.join("smart"))
}

/// A file name for a recipe's name: letters and digits kept, the rest made dashes.
fn file_name(name: &str) -> String {
    let mut s: String = name.trim().chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-');
    format!("{}.{EXTENSION}", if s.is_empty() { "smart" } else { s })
}

/// Everything saved in the settings folder, by name.
pub fn load() -> Vec<Recipe> {
    let Some(dir) = dir() else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut all: Vec<Recipe> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == EXTENSION))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| parse(&b).ok())
        .collect();
    all.sort_by_key(|r| r.name.to_lowercase());
    all
}

/// Keep a recipe in the settings folder, replacing one of the same name.
pub fn save(r: &Recipe) -> anyhow::Result<()> {
    let dir = dir().ok_or_else(|| anyhow::anyhow!("no settings folder"))?;
    save_in(&dir, r)
}

fn save_in(dir: &std::path::Path, r: &Recipe) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file_name(&r.name));
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, export_text(r)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Forget a saved recipe.
pub fn delete(name: &str) {
    if let Some(dir) = dir() {
        let _ = std::fs::remove_file(dir.join(file_name(name)));
    }
}

/// `name`, or "name 2", "name 3"... whichever isn't taken among `mine`.
pub fn free_name(name: &str, mine: &[Recipe]) -> String {
    let taken = |n: &str| mine.iter().any(|m| file_name(&m.name) == file_name(n));
    if !taken(name) {
        return name.to_owned();
    }
    (2..).map(|k| format!("{name} {k}")).find(|n| !taken(n)).expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::MaskFrom;
    use crate::texset::tests::gpu;
    use egui::Color32;

    fn fill(name: &str, c: Color32) -> Layer {
        Layer::fill(name, Fill { colour: c, rough: 0.3, metal: 1.0, height: 0.5, channels: Channels::ALL })
    }

    fn recipe_mask(amount: f32) -> crate::smart_mask::SmartMask {
        crate::smart_mask::SmartMask { recipe: MaskRecipe { amount, ..MaskRecipe::new(MaskFrom::Edges) }, last: None }
    }

    #[test]
    fn a_folder_becomes_a_recipe_and_says_what_it_left_out() {
        let (device, queue) = gpu();
        let mask = || Some(std::rc::Rc::new(crate::texset::Mask::white(&device, &queue, 8)));
        let member = |mut l: Layer| {
            l.in_folder = true;
            l
        };
        let mut steel = member(fill("Steel", Color32::GRAY));
        steel.opacity = 0.8;
        let mut paint = member(fill("Paint", Color32::BLUE));
        paint.mask = mask();
        paint.smart = Some(recipe_mask(0.3));
        paint.mask_invert = true;
        let mut by_hand = member(fill("Scratches", Color32::WHITE));
        by_hand.mask = mask();
        let layers = vec![fill("Base", Color32::BLACK), steel, paint, by_hand, Layer::folder("Weathered steel")];
        let (recipe, out) = recipe_from_stack("My steel", &layers, 4).expect("a folder");
        assert_eq!(recipe.kind, Kind::Material);
        assert_eq!(recipe.parts.len(), 3, "the three in the folder, not the base under it");
        assert_eq!(recipe.parts[0].opacity, 0.8);
        assert_eq!(recipe.parts[1].mask.map(|m| m.amount), Some(0.3));
        assert!(recipe.parts[1].invert);
        assert_eq!(out, vec!["the hand-painted mask of Scratches".to_string()]);
        // Selecting a member finds the same folder.
        assert_eq!(recipe_from_stack("x", &layers, 2).map(|r| r.0.parts.len()), Some(3));
        // And it survives its own file.
        let text = export_text(&recipe).unwrap();
        assert_eq!(parse(text.as_bytes()).unwrap(), recipe);
    }

    #[test]
    fn hand_painted_layers_are_named_not_taken() {
        let (device, _queue) = gpu();
        let mut painted = Layer::paint(&device, "Dirt", 8);
        painted.in_folder = true;
        let layers = vec![painted, Layer::folder("Dirty")];
        assert!(recipe_from_stack("x", &layers, 1).is_none(), "nothing in it can travel");
        let mut with_one = vec![fill("Steel", Color32::GRAY), Layer::paint(&device, "Dirt", 8), Layer::folder("Dirty")];
        with_one[0].in_folder = true;
        with_one[1].in_folder = true;
        let (r, out) = recipe_from_stack("x", &with_one, 2).unwrap();
        assert_eq!((r.parts.len(), out), (1, vec!["Dirt (hand-painted)".to_string()]));
    }

    #[test]
    fn built_in_smart_materials_are_recipes_too() {
        let r = builtin(0).unwrap();
        assert_eq!(r.name, "Worn painted metal");
        assert_eq!(r.parts.len(), 3);
        assert!(r.parts[1].invert && r.parts[1].mask.map(|m| m.from) == Some(MaskFrom::Edges));
        assert!(builtin(99).is_none());
    }

    #[test]
    fn a_mask_recipe_needs_a_smart_mask() {
        let (device, queue) = gpu();
        let mut l = fill("L", Color32::RED);
        assert!(mask_recipe_of("Edges", &l).is_none());
        l.mask = Some(std::rc::Rc::new(crate::texset::Mask::white(&device, &queue, 8)));
        assert!(mask_recipe_of("Edges", &l).is_none(), "a painted mask isn't a recipe");
        l.smart = Some(recipe_mask(0.1));
        let r = mask_recipe_of("Grime", &l).unwrap();
        assert_eq!(r.kind, Kind::Mask);
        assert_eq!(r.parts[0].mask.map(|m| m.amount), Some(0.1));
    }

    #[test]
    fn files_round_trip_and_junk_is_refused() {
        let r = builtin(1).unwrap();
        let dir = std::env::temp_dir().join(format!("umber-smart-{}", std::process::id()));
        save_in(&dir, &r).unwrap();
        let back = parse(&std::fs::read(dir.join(file_name(&r.name))).unwrap()).unwrap();
        assert_eq!(back, r);
        assert!(parse(b"{}").is_err());
        assert!(parse(b"not json").is_err());
        let empty = Recipe { parts: Vec::new(), ..r.clone() };
        assert!(parse(export_text(&empty).unwrap().as_bytes()).is_err(), "nothing in it");
        assert_eq!(free_name("Rusty iron", &[r.clone()]), "Rusty iron 2");
        assert_eq!(free_name("Other", &[r]), "Other");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
