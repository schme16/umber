//! Texture maps on their own, packed and named the way an engine wants them: Godot, Unity
//! (URP or HDRP), Unreal, or every channel in a file of its own. PNG, TGA or EXR.
//!
//! The composited maps are read back once, then each file picks its channels from them, so
//! roughness can go into green for one engine and become smoothness in alpha for another.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result};
use eframe::wgpu;

use crate::texset;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Preset {
    #[default]
    Godot,
    UnityUrp,
    UnityHdrp,
    Unreal,
    Separate,
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::Godot, Preset::UnityUrp, Preset::UnityHdrp, Preset::Unreal, Preset::Separate];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Godot => "Godot",
            Preset::UnityUrp => "Unity URP",
            Preset::UnityHdrp => "Unity HDRP",
            Preset::Unreal => "Unreal",
            Preset::Separate => "Separate maps",
        }
    }

    /// What it packs where, in a sentence.
    pub fn about(self) -> &'static str {
        match self {
            Preset::Godot => "Albedo, ORM (occlusion, roughness, metal in red, green, blue), an OpenGL normal map, height and emission.",
            Preset::UnityUrp => "Base map, metallic in red with smoothness in alpha, an OpenGL normal map, occlusion, height and emission.",
            Preset::UnityHdrp => "Base map, a mask map (metal, occlusion, detail, smoothness), an OpenGL normal map, height and emission.",
            Preset::Unreal => "Base colour, ORM (occlusion, roughness, metal), a DirectX normal map (green flipped), height and emission.",
            Preset::Separate => "Every channel in a file of its own: base colour, roughness, metalness, occlusion, height, an OpenGL normal map and emission, as Blender's Principled shader takes them.",
        }
    }

    pub fn maps(self) -> &'static [MapSpec] {
        use Ch::*;
        // Alpha rides in the colour map's alpha, the way engines read cutouts.
        const COLOUR: &[Ch] = &[R, G, B, Alpha];
        const NORMAL: &[Ch] = &[Nx, Ny, Nz];
        const GLOW: &[Ch] = &[GlowR, GlowG, GlowB];
        match self {
            Preset::Godot => &[
                MapSpec { name: "albedo", channels: COLOUR, srgb: true },
                MapSpec { name: "orm", channels: &[Ao, Rough, Metal], srgb: false },
                MapSpec { name: "normal", channels: NORMAL, srgb: false },
                MapSpec { name: "height", channels: &[Height], srgb: false },
                MapSpec { name: "emission", channels: GLOW, srgb: true },
                MapSpec { name: "clearcoat", channels: &[Coat], srgb: false },
                MapSpec { name: "sheen", channels: &[Sheen], srgb: false },
                MapSpec { name: "subsurface", channels: &[Subsurface], srgb: false },
                MapSpec { name: "transmission", channels: &[Transmission], srgb: false },
                // Godot's anisotropy flowmap: the direction in red and green, how much in alpha.
                MapSpec { name: "anisotropy", channels: &[FlowX, FlowY, Zero, Aniso], srgb: false },
            ],
            Preset::UnityUrp => &[
                MapSpec { name: "BaseMap", channels: COLOUR, srgb: true },
                MapSpec { name: "MetallicSmoothness", channels: &[Metal, Metal, Metal, Smooth], srgb: false },
                MapSpec { name: "Normal", channels: NORMAL, srgb: false },
                MapSpec { name: "Occlusion", channels: &[Ao], srgb: false },
                MapSpec { name: "Height", channels: &[Height], srgb: false },
                MapSpec { name: "Emission", channels: GLOW, srgb: true },
            ],
            Preset::UnityHdrp => &[
                MapSpec { name: "BaseMap", channels: COLOUR, srgb: true },
                MapSpec { name: "MaskMap", channels: &[Metal, Ao, Zero, Smooth], srgb: false },
                MapSpec { name: "Normal", channels: NORMAL, srgb: false },
                MapSpec { name: "Height", channels: &[Height], srgb: false },
                MapSpec { name: "Emissive", channels: GLOW, srgb: true },
            ],
            Preset::Unreal => &[
                MapSpec { name: "BaseColor", channels: COLOUR, srgb: true },
                MapSpec { name: "ORM", channels: &[Ao, Rough, Metal], srgb: false },
                MapSpec { name: "Normal", channels: &[Nx, NyFlipped, Nz], srgb: false },
                MapSpec { name: "Height", channels: &[Height], srgb: false },
                MapSpec { name: "Emissive", channels: GLOW, srgb: true },
                MapSpec { name: "ClearCoat", channels: &[Coat], srgb: false },
                MapSpec { name: "Transmission", channels: &[Transmission], srgb: false },
            ],
            Preset::Separate => &[
                MapSpec { name: "BaseColor", channels: &[R, G, B], srgb: true },
                MapSpec { name: "Opacity", channels: &[Alpha], srgb: false },
                MapSpec { name: "Roughness", channels: &[Rough], srgb: false },
                MapSpec { name: "Metallic", channels: &[Metal], srgb: false },
                MapSpec { name: "AO", channels: &[Ao], srgb: false },
                MapSpec { name: "Height", channels: &[Height], srgb: false },
                MapSpec { name: "Normal", channels: NORMAL, srgb: false },
                MapSpec { name: "Emission", channels: GLOW, srgb: true },
                MapSpec { name: "ClearCoat", channels: &[Coat], srgb: false },
                MapSpec { name: "Sheen", channels: &[Sheen], srgb: false },
                MapSpec { name: "Subsurface", channels: &[Subsurface], srgb: false },
                MapSpec { name: "Transmission", channels: &[Transmission], srgb: false },
                // glTF's layout: the direction in red and green, how much in blue.
                MapSpec { name: "Anisotropy", channels: &[FlowX, FlowY, Aniso], srgb: false },
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Format {
    #[default]
    Png,
    Tga,
    /// 32-bit float, for height and anything else that needs the precision.
    Exr,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Png, Format::Tga, Format::Exr];

    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Tga => "TGA",
            Format::Exr => "EXR",
        }
    }

    fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Tga => "tga",
            Format::Exr => "exr",
        }
    }
}

/// Where a file's channel comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ch {
    R,
    G,
    B,
    Rough,
    /// One minus roughness, as Unity wants it.
    Smooth,
    Metal,
    Ao,
    Height,
    Nx,
    Ny,
    /// Green flipped: DirectX normal maps, for Unreal.
    NyFlipped,
    Nz,
    Zero,
    /// How solid: 1, or less where alpha was painted.
    Alpha,
    /// How much clear coat.
    Coat,
    /// How much light passes through: glass, water, frosted plastic.
    Transmission,
    Sheen,
    Subsurface,
    /// Anisotropy: how much; then the way its highlights stretch (across the grain) in tangent
    /// space, X and Y (Y up, as normal maps have it), 0.5 for zero. glTF and Godot both read
    /// the direction this way.
    Aniso,
    FlowX,
    FlowY,
    /// Emission: the colour times its glow, in linear light, sRGB-encoded again.
    GlowR,
    GlowG,
    GlowB,
}

/// One file of a preset: its name in the template's `{map}`, and its channels in order.
#[derive(Clone, Copy, Debug)]
pub struct MapSpec {
    pub name: &'static str,
    pub channels: &'static [Ch],
    /// Colour: kept sRGB in PNG and TGA, made linear in EXR.
    pub srgb: bool,
}

pub const DEFAULT_TEMPLATE: &str = "{model}_{material}_{map}";

/// A texture set's composited maps, read back at the export size.
pub struct Raw {
    pub size: u32,
    /// RGBA8, sRGB colour.
    color: Vec<u8>,
    /// RGBA16 float: roughness, metalness, height, occlusion.
    mat: Vec<u8>,
    /// RGBA8 OpenGL normal.
    normal: Vec<u8>,
    /// RGBA8, alpha in red, clear coat in green, transmission in blue.
    extra: Vec<u8>,
    /// RGBA8, sheen in red, subsurface in green.
    effects: Vec<u8>,
    /// RGBA8, anisotropy in red, its grain's way as a doubled angle in green and blue.
    aniso: Vec<u8>,
}

/// Anisotropy as glTF and Godot read it, from Umber's map (how much, then the grain's way
/// across the texture as a doubled angle): the way its highlights stretch, across the grain,
/// in tangent space with Y up, each 0..1 with 0.5 for zero; then how much.
pub fn aniso_flow(texel: [u8; 3]) -> [f32; 3] {
    let c2 = texel[1] as f32 / 255.0 * 2.0 - 1.0;
    let s2 = texel[2] as f32 / 255.0 * 2.0 - 1.0;
    let half = 0.5 * s2.atan2(c2);
    // The grain runs (cos, sin) in (u, v); across it is (-sin, cos), and v runs down where
    // tangent space's Y runs up: (-sin, -cos), the same line as (sin, cos).
    [half.sin() * 0.5 + 0.5, half.cos() * 0.5 + 0.5, texel[0] as f32 / 255.0]
}

/// Read `set`'s maps back at `size` (one of [`crate::export::SIZES`]).
pub fn read(device: &wgpu::Device, queue: &wgpu::Queue, set: &crate::texset::SetTextures, size: u32) -> Raw {
    let level = (set.size / size.clamp(1, set.size)).trailing_zeros();
    let [color, mat, normal] = &set.outputs;
    let (size, color) = texset::read_level(device, queue, color, level, 4);
    let (_, mat) = texset::read_level(device, queue, mat, level, 8);
    let (_, normal) = texset::read_level(device, queue, normal, level, 4);
    let [extra, effects, aniso] = set.read_extras(device, queue, level);
    Raw { size, color, mat, normal, extra, effects, aniso }
}

impl Raw {
    /// Channel `c` of texel `i`, 0..1 (colour still sRGB-encoded).
    fn get(&self, c: Ch, i: usize) -> f32 {
        let f16 = |k: usize| texset::f16_to_f32(self.mat[i * 8 + k * 2], self.mat[i * 8 + k * 2 + 1]);
        let byte = |v: &[u8], k: usize| v[i * 4 + k] as f32 / 255.0;
        match c {
            Ch::R => byte(&self.color, 0),
            Ch::G => byte(&self.color, 1),
            Ch::B => byte(&self.color, 2),
            Ch::Rough => f16(0),
            Ch::Smooth => 1.0 - f16(0),
            Ch::Metal => f16(1),
            Ch::Height => f16(2),
            Ch::Ao => f16(3),
            Ch::Nx => byte(&self.normal, 0),
            Ch::Ny => byte(&self.normal, 1),
            Ch::NyFlipped => 1.0 - byte(&self.normal, 1),
            Ch::Nz => byte(&self.normal, 2),
            Ch::Zero => 0.0,
            Ch::Alpha => byte(&self.extra, 0),
            Ch::Coat => byte(&self.extra, 1),
            Ch::Transmission => byte(&self.extra, 2),
            Ch::Sheen => byte(&self.effects, 0),
            Ch::Subsurface => byte(&self.effects, 1),
            Ch::Aniso | Ch::FlowX | Ch::FlowY => {
                let a = &self.aniso[i * 4..i * 4 + 3];
                let f = aniso_flow([a[0], a[1], a[2]]);
                match c {
                    Ch::FlowX => f[0],
                    Ch::FlowY => f[1],
                    _ => f[2],
                }
            }
            Ch::GlowR | Ch::GlowG | Ch::GlowB => {
                let k = match c {
                    Ch::GlowR => 0,
                    Ch::GlowG => 1,
                    _ => 2,
                };
                let srgb = byte(&self.color, k);
                let lin = if srgb <= 0.04045 { srgb / 12.92 } else { ((srgb + 0.055) / 1.055).powf(2.4) };
                let l = lin * byte(&self.color, 3);
                if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
            }
        }
        .clamp(0.0, 1.0)
    }
}

/// The files one export writes, worked out first so the panel can list them.
#[derive(Clone, Debug)]
pub struct Plan {
    pub dir: PathBuf,
    pub format: Format,
    /// Texture set, which map of the preset, file name.
    pub files: Vec<(usize, MapSpec, String)>,
}

impl Plan {
    pub fn new(dir: &Path, template: &str, model: &str, materials: &[&str], preset: Preset, format: Format) -> Plan {
        let model = Path::new(model).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut files = Vec::new();
        let mut taken = std::collections::HashSet::new();
        for (i, material) in materials.iter().enumerate() {
            // One material needs no name in its files; several each get theirs. With {udim} in
            // the template, a tile's number goes there and comes off its material's name.
            let udim = crate::mesh::udim_of(material).filter(|_| template.contains("{udim}"));
            let base = match udim {
                Some(n) => material.trim_end_matches(&format!(" {n}")).to_owned(),
                None => material.to_string(),
            };
            let one_name = materials.iter().map(|m| crate::mesh::udim_of(m).map_or(m.to_string(), |n| m.trim_end_matches(&format!(" {n}")).to_owned())).collect::<std::collections::HashSet<_>>().len() == 1;
            let material = if materials.len() == 1 || (udim.is_some() && one_name) { "" } else { base.as_str() };
            for spec in preset.maps() {
                let template = template.replace("{udim}", &udim.map_or(String::new(), |n| n.to_string()));
                let mut name = file_name(&template, &model, material, spec.name);
                if name.is_empty() {
                    name = spec.name.to_owned();
                }
                let mut unique = name.clone();
                let mut n = 2;
                while !taken.insert(unique.clone()) {
                    unique = format!("{name}_{n}");
                    n += 1;
                }
                files.push((i, *spec, format!("{unique}.{}", format.ext())));
            }
        }
        Plan { dir: dir.to_owned(), format, files }
    }
}

/// The template with its `{model}`, `{material}` and `{map}` filled in. An empty one takes its
/// separator with it, so `{model}_{material}_{map}` with no material is `crate_albedo`.
pub fn file_name(template: &str, model: &str, material: &str, map: &str) -> String {
    let filled = template.replace("{model}", model).replace("{material}", material).replace("{map}", map);
    let mut out = String::new();
    for c in filled.trim().chars() {
        let c = if c.is_alphanumeric() || c == '-' || c == '.' { c } else { '_' };
        if c == '_' && (out.is_empty() || out.ends_with('_')) {
            continue;
        }
        out.push(c);
    }
    out.trim_end_matches(['_', '.']).to_owned()
}

/// Encode and write every file of `plan`, counting each one in `done`.
pub fn write(plan: &Plan, raws: &[Raw], done: &AtomicU32) -> Result<()> {
    std::fs::create_dir_all(&plan.dir).with_context(|| format!("Couldn't make {}", plan.dir.display()))?;
    for (set, spec, file) in &plan.files {
        let raw = raws.get(*set).context("a texture set went missing")?;
        let path = plan.dir.join(file);
        let n = (raw.size * raw.size) as usize;
        let chans = spec.channels;
        let w = raw.size;
        let result = match plan.format {
            Format::Exr => {
                let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
                let value = |c: Ch, i: usize| {
                    let v = raw.get(c, i);
                    if spec.srgb && matches!(c, Ch::R | Ch::G | Ch::B) { linear(v) } else { v }
                };
                if chans.len() == 4 {
                    let data: Vec<f32> = (0..n).flat_map(|i| chans.iter().map(move |&c| value(c, i))).collect();
                    image::Rgba32FImage::from_raw(w, w, data).context("sized to match")?.save(&path)
                } else {
                    // EXR has no one-channel images here, so a single channel is written grey.
                    let data: Vec<f32> = (0..n).flat_map(|i| (0..3).map(move |k| value(chans[k.min(chans.len() - 1)], i))).collect();
                    image::Rgb32FImage::from_raw(w, w, data).context("sized to match")?.save(&path)
                }
            }
            Format::Png | Format::Tga => {
                let byte = |c: Ch, i: usize| (raw.get(c, i) * 255.0).round() as u8;
                let data: Vec<u8> = (0..n).flat_map(|i| chans.iter().map(move |&c| byte(c, i))).collect();
                match chans.len() {
                    1 => image::GrayImage::from_raw(w, w, data).context("sized to match")?.save(&path),
                    3 => image::RgbImage::from_raw(w, w, data).context("sized to match")?.save(&path),
                    _ => image::RgbaImage::from_raw(w, w, data).context("sized to match")?.save(&path),
                }
            }
        };
        result.with_context(|| format!("Couldn't write {}", path.display()))?;
        done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anisotropy_stretches_across_the_grain() {
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
        // Grain along U (doubled angle 0): highlights stretch along tangent-space Y.
        assert!(near(aniso_flow([255, 255, 128]), [0.5, 1.0, 1.0]));
        // Grain along V (doubled angle 180 degrees): they stretch along X.
        assert!(near(aniso_flow([128, 0, 128]), [1.0, 0.5, 128.0 / 255.0]));
    }

    #[test]
    fn names_drop_what_is_empty() {
        assert_eq!(file_name(DEFAULT_TEMPLATE, "crate", "", "albedo"), "crate_albedo");
        assert_eq!(file_name(DEFAULT_TEMPLATE, "crate", "Iron Trim", "ORM"), "crate_Iron_Trim_ORM");
        assert_eq!(file_name("T_{model}_{map}", "crate", "x", "BaseColor"), "T_crate_BaseColor");
        // UDIM tiles: the number where {udim} is, off the material's name.
        let plan = Plan::new(Path::new("/x"), "{model}_{material}_{map}.{udim}", "hero.fbx", &["Body 1001", "Body 1002"], Preset::Godot, Format::Png);
        assert_eq!(plan.files[0].2, "hero_albedo.1001.png");
        assert_eq!(plan.files[10].2, "hero_albedo.1002.png");
        assert_eq!(file_name("{material}/{map}", "", "", "N"), "N", "no folders sneak in");
    }

    #[test]
    fn several_materials_get_their_own_files() {
        let plan = Plan::new(Path::new("/tmp/x"), DEFAULT_TEMPLATE, "crate.glb", &["wood", "iron"], Preset::Unreal, Format::Tga);
        let names: Vec<&str> = plan.files.iter().map(|(_, _, f)| f.as_str()).collect();
        assert_eq!(names.len(), 14);
        assert_eq!(names[0], "crate_wood_BaseColor.tga");
        assert_eq!(names[8], "crate_iron_ORM.tga");
        // A template without {material} still gives every file its own name.
        let plan = Plan::new(Path::new("/tmp/x"), "{map}", "crate.glb", &["wood", "iron"], Preset::Godot, Format::Png);
        let unique: std::collections::HashSet<_> = plan.files.iter().map(|(_, _, f)| f.clone()).collect();
        assert_eq!(unique.len(), plan.files.len());
    }

    #[test]
    fn channels_are_packed_where_each_engine_wants_them() {
        // One texel: colour (200, 100, 50), roughness 0.25, metal 1, height 0.5, AO 0.75, normal up.
        let f = |v: f32| half_bytes(v);
        let mat: Vec<u8> = [f(0.25), f(1.0), f(0.5), f(0.75)].concat();
        let raw = Raw { size: 1, color: vec![200, 100, 50, 255], mat, normal: vec![128, 200, 255, 255], extra: vec![255, 0, 0, 255], effects: vec![0, 0, 0, 255], aniso: vec![0, 128, 128, 255] };
        assert!((raw.get(Ch::Smooth, 0) - 0.75).abs() < 1e-3);
        assert!((raw.get(Ch::Ao, 0) - 0.75).abs() < 1e-3);
        assert!((raw.get(Ch::NyFlipped, 0) - (1.0 - 200.0 / 255.0)).abs() < 1e-3);
        // Transmission rides in the extra map's blue.
        let see_through = Raw { extra: vec![255, 0, 128, 255], ..Raw { size: 1, color: vec![0; 4], mat: vec![0; 8], normal: vec![0; 4], extra: vec![], effects: vec![0; 4], aniso: vec![0; 4] } };
        assert!((see_through.get(Ch::Transmission, 0) - 128.0 / 255.0).abs() < 1e-3);
        assert!(Preset::Godot.maps().iter().any(|m| m.channels == [Ch::Transmission]), "Godot gets a transmission map");
        let hdrp = Preset::UnityHdrp.maps()[1];
        assert_eq!(hdrp.channels, &[Ch::Metal, Ch::Ao, Ch::Zero, Ch::Smooth]);
    }

    #[test]
    fn every_format_writes_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("umber-maps-{}", std::process::id()));
        let mat: Vec<u8> = [half_bytes(0.25), half_bytes(1.0), half_bytes(0.5), half_bytes(0.75)].concat().repeat(4);
        let raw = Raw { size: 2, color: [200, 100, 50, 255].repeat(4), mat, normal: [128, 200, 255, 255].repeat(4), extra: [255, 0, 0, 255].repeat(4), effects: [0, 0, 0, 255].repeat(4), aniso: [0, 128, 128, 255].repeat(4) };
        for format in Format::ALL {
            for preset in Preset::ALL {
                let plan = Plan::new(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], preset, format);
                write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
                for (_, spec, file) in &plan.files {
                    let img = image::open(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
                    assert_eq!(img.width(), 2, "{file}");
                    if spec.name == "MaskMap" && format != Format::Exr {
                        let px = img.to_rgba8().get_pixel(0, 0).0;
                        assert_eq!(px, [255, 191, 0, 191], "metal, occlusion, no detail, smoothness");
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    fn half_bytes(v: f32) -> Vec<u8> {
        // f16 for 0, 0.25, 0.5, 0.75, 1 by hand: sign 0, exponent, mantissa.
        let bits: u16 = match v {
            x if x == 0.25 => 0x3400,
            x if x == 0.5 => 0x3800,
            x if x == 0.75 => 0x3a00,
            x if x == 1.0 => 0x3c00,
            _ => 0,
        };
        bits.to_le_bytes().to_vec()
    }
}
