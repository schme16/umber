//! Texture maps on their own, packed and named the way an engine wants them: Godot, Unity
//! (URP or HDRP), Unreal, or every channel in a file of its own. PNG, TGA or EXR.
//!
//! The composited maps are read back once, then each file picks its channels from them, so
//! roughness can go into green for one engine and become smoothness in alpha for another.
//! Maps nobody painted (glow, coat, sheen, subsurface, anisotropy, see-through, a flat height) are
//! left out, normal and height can go out as 16-bit PNGs, and the baked mesh maps can come too.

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

    /// What it writes: each file's name, and the channels packed into it.
    pub fn maps(self) -> Vec<MapSpec> {
        self.fixed().iter().map(MapSpec::from).collect()
    }

    fn fixed(self) -> &'static [Fixed] {
        use Ch::*;
        // Alpha rides in the colour map's alpha, the way engines read cutouts.
        const COLOUR: &[Ch] = &[R, G, B, Alpha];
        const NORMAL: &[Ch] = &[Nx, Ny, Nz];
        const GLOW: &[Ch] = &[GlowR, GlowG, GlowB];
        match self {
            Preset::Godot => &[
                Fixed { name: "albedo", channels: COLOUR, srgb: true },
                Fixed { name: "orm", channels: &[Ao, Rough, Metal], srgb: false },
                Fixed { name: "normal", channels: NORMAL, srgb: false },
                Fixed { name: "height", channels: &[Height], srgb: false },
                Fixed { name: "emission", channels: GLOW, srgb: true },
                Fixed { name: "clearcoat", channels: &[Coat], srgb: false },
                Fixed { name: "sheen", channels: &[Sheen], srgb: false },
                Fixed { name: "subsurface", channels: &[Subsurface], srgb: false },
                Fixed { name: "transmission", channels: &[Transmission], srgb: false },
                // Godot's anisotropy flowmap: the direction in red and green, how much in alpha.
                Fixed { name: "anisotropy", channels: &[FlowX, FlowY, Zero, Aniso], srgb: false },
            ],
            Preset::UnityUrp => &[
                Fixed { name: "BaseMap", channels: COLOUR, srgb: true },
                Fixed { name: "MetallicSmoothness", channels: &[Metal, Metal, Metal, Smooth], srgb: false },
                Fixed { name: "Normal", channels: NORMAL, srgb: false },
                Fixed { name: "Occlusion", channels: &[Ao], srgb: false },
                Fixed { name: "Height", channels: &[Height], srgb: false },
                Fixed { name: "Emission", channels: GLOW, srgb: true },
            ],
            Preset::UnityHdrp => &[
                Fixed { name: "BaseMap", channels: COLOUR, srgb: true },
                Fixed { name: "MaskMap", channels: &[Metal, Ao, Zero, Smooth], srgb: false },
                Fixed { name: "Normal", channels: NORMAL, srgb: false },
                Fixed { name: "Height", channels: &[Height], srgb: false },
                Fixed { name: "Emissive", channels: GLOW, srgb: true },
            ],
            Preset::Unreal => &[
                Fixed { name: "BaseColor", channels: COLOUR, srgb: true },
                Fixed { name: "ORM", channels: &[Ao, Rough, Metal], srgb: false },
                Fixed { name: "Normal", channels: &[Nx, NyFlipped, Nz], srgb: false },
                Fixed { name: "Height", channels: &[Height], srgb: false },
                Fixed { name: "Emissive", channels: GLOW, srgb: true },
                Fixed { name: "ClearCoat", channels: &[Coat], srgb: false },
                Fixed { name: "Transmission", channels: &[Transmission], srgb: false },
            ],
            Preset::Separate => &[
                Fixed { name: "BaseColor", channels: &[R, G, B], srgb: true },
                Fixed { name: "Opacity", channels: &[Alpha], srgb: false },
                Fixed { name: "Roughness", channels: &[Rough], srgb: false },
                Fixed { name: "Metallic", channels: &[Metal], srgb: false },
                Fixed { name: "AO", channels: &[Ao], srgb: false },
                Fixed { name: "Height", channels: &[Height], srgb: false },
                Fixed { name: "Normal", channels: NORMAL, srgb: false },
                Fixed { name: "Emission", channels: GLOW, srgb: true },
                Fixed { name: "ClearCoat", channels: &[Coat], srgb: false },
                Fixed { name: "Sheen", channels: &[Sheen], srgb: false },
                Fixed { name: "Subsurface", channels: &[Subsurface], srgb: false },
                Fixed { name: "Transmission", channels: &[Transmission], srgb: false },
                // glTF's layout: the direction in red and green, how much in blue.
                Fixed { name: "Anisotropy", channels: &[FlowX, FlowY, Aniso], srgb: false },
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
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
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
    /// Always full: an alpha that is never see-through.
    One,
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

impl Ch {
    /// Every channel a custom preset can pack, in the order the editor lists them.
    pub const ALL: [Ch; 25] = [
        Ch::R, Ch::G, Ch::B, Ch::Alpha, Ch::Rough, Ch::Smooth, Ch::Metal, Ch::Ao, Ch::Height, Ch::Nx, Ch::Ny, Ch::NyFlipped, Ch::Nz,
        Ch::GlowR, Ch::GlowG, Ch::GlowB, Ch::Coat, Ch::Sheen, Ch::Subsurface, Ch::Transmission, Ch::Aniso, Ch::FlowX, Ch::FlowY, Ch::Zero, Ch::One,
    ];

    /// What the editor calls it.
    pub fn label(self) -> &'static str {
        match self {
            Ch::R => "Colour red",
            Ch::G => "Colour green",
            Ch::B => "Colour blue",
            Ch::Alpha => "Opacity",
            Ch::Rough => "Roughness",
            Ch::Smooth => "Smoothness (1 - roughness)",
            Ch::Metal => "Metalness",
            Ch::Ao => "Occlusion",
            Ch::Height => "Height",
            Ch::Nx => "Normal X",
            Ch::Ny => "Normal Y (OpenGL)",
            Ch::NyFlipped => "Normal Y (DirectX)",
            Ch::Nz => "Normal Z",
            Ch::GlowR => "Glow red",
            Ch::GlowG => "Glow green",
            Ch::GlowB => "Glow blue",
            Ch::Coat => "Clear coat",
            Ch::Sheen => "Sheen",
            Ch::Subsurface => "Subsurface",
            Ch::Transmission => "Transmission",
            Ch::Aniso => "Anisotropy",
            Ch::FlowX => "Anisotropy direction X",
            Ch::FlowY => "Anisotropy direction Y",
            Ch::Zero => "Empty (0)",
            Ch::One => "Full (1)",
        }
    }

    /// What this channel reads where nothing was painted into it, for the channels of maps that
    /// are only written when something was; `None` for the ones that always have something.
    fn unpainted(self) -> Option<f32> {
        match self {
            Ch::Height => Some(0.5),
            Ch::Alpha => Some(1.0),
            Ch::Coat | Ch::Transmission | Ch::Sheen | Ch::Subsurface | Ch::Aniso | Ch::GlowR | Ch::GlowG | Ch::GlowB => Some(0.0),
            _ => None,
        }
    }

    /// Whether it says nothing of its own (a flowmap's direction means something only where the
    /// anisotropy is).
    fn neutral(self) -> bool {
        matches!(self, Ch::Zero | Ch::One | Ch::FlowX | Ch::FlowY)
    }

    /// Whether 16 bits help it: it is a slope or a height.
    fn deep(self) -> bool {
        matches!(self, Ch::Nx | Ch::Ny | Ch::NyFlipped | Ch::Nz | Ch::Height)
    }
}

/// One file of a built-in preset, in the table that makes them.
struct Fixed {
    name: &'static str,
    channels: &'static [Ch],
    srgb: bool,
}

/// One file of a preset: its name in the template's `{map}`, and its channels in order.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MapSpec {
    pub name: String,
    /// One, three or four.
    pub channels: Vec<Ch>,
    /// Colour: kept sRGB in PNG and TGA, made linear in EXR.
    #[serde(default)]
    pub srgb: bool,
}

impl From<&Fixed> for MapSpec {
    fn from(f: &Fixed) -> Self {
        MapSpec { name: f.name.to_owned(), channels: f.channels.to_vec(), srgb: f.srgb }
    }
}

pub const DEFAULT_TEMPLATE: &str = "{model}_{material}_{map}";

/// The baked mesh maps, as they're named in a file name's `{map}`.
pub const BAKED_NAMES: [&str; 5] = ["baked_ao", "baked_curvature", "baked_thickness", "baked_worldnormal", "baked_id"];

impl MapSpec {
    /// Whether the map is one that is only written where something was painted into it.
    fn optional(&self) -> bool {
        self.channels.iter().all(|c| c.unpainted().is_some() || c.neutral()) && self.channels.iter().any(|c| c.unpainted().is_some())
    }

    /// Whether `deep` makes it a 16-bit PNG: all slope or height.
    fn deep(&self) -> bool {
        self.channels.iter().all(|c| c.deep())
    }
}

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
    /// The normal in 16 bits (RGB), when asked for: see [`crate::export::SetMaps::normal16`].
    normal16: Option<Vec<u16>>,
    /// The maps baked from the mesh, when asked for and there are some.
    pub baked: Option<crate::export::BakedMaps>,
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
pub fn read(device: &wgpu::Device, queue: &wgpu::Queue, set: &crate::texset::SetTextures, size: u32, deep: bool) -> Raw {
    let level = (set.size / size.clamp(1, set.size)).trailing_zeros();
    let [color, mat, normal] = &set.outputs;
    let (size, color) = texset::read_level(device, queue, color, level, 4);
    let (_, mat) = texset::read_level(device, queue, mat, level, 8);
    let (_, normal) = texset::read_level(device, queue, normal, level, 4);
    let [extra, effects, aniso] = set.read_extras(device, queue, level);
    let normal16 = deep.then(|| {
        let heights: Vec<f32> = mat.chunks_exact(8).map(|m| texset::f16_to_f32(m[4], m[5])).collect();
        let rgb: Vec<u8> = normal.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        crate::export::normal16_from_height(&heights, size, &rgb)
    });
    Raw { size, color, mat, normal, extra, effects, aniso, normal16, baked: None }
}

impl Raw {
    /// The normal's `k`th channel at texel `i`, 0..1: the 16-bit one where there is one.
    fn normal_at(&self, i: usize, k: usize) -> f32 {
        match &self.normal16 {
            Some(n) => n[i * 3 + k] as f32 / 65535.0,
            None => self.normal[i * 4 + k] as f32 / 255.0,
        }
    }

    /// Whether the whole of `spec` is what an unpainted map reads (so it isn't worth a file).
    fn blank(&self, spec: &MapSpec) -> bool {
        let n = (self.size * self.size) as usize;
        spec.channels.iter().filter_map(|&c| c.unpainted().map(|u| (c, u))).all(|(c, u)| (0..n).all(|i| (self.get(c, i) - u).abs() <= 2.0 / 255.0))
    }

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
            Ch::Nx => self.normal_at(i, 0),
            Ch::Ny => self.normal_at(i, 1),
            Ch::NyFlipped => 1.0 - self.normal_at(i, 1),
            Ch::Nz => self.normal_at(i, 2),
            Ch::Zero => 0.0,
            Ch::One => 1.0,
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
    /// Normal and height as 16-bit PNGs (PNG only: TGA is 8-bit, EXR is float already).
    pub deep: bool,
    /// Also write the baked mesh maps: texture set, which of [`BAKED_NAMES`], file name.
    pub baked: Vec<(usize, usize, String)>,
    pub with_baked: bool,
}

/// What a write did: files written, and maps nobody painted left out (with any an earlier export
/// left removed, so an engine doesn't pick them up as this one's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub files: usize,
    pub skipped: usize,
    pub removed: usize,
}

impl Plan {
    #[cfg(test)]
    pub fn new(dir: &Path, template: &str, model: &str, materials: &[&str], preset: Preset, format: Format) -> Plan {
        Self::with_maps(dir, template, model, materials, &preset.maps(), format)
    }

    /// A plan for any list of maps: a built-in preset's, or a custom one's.
    #[cfg(test)]
    pub fn with_maps(dir: &Path, template: &str, model: &str, materials: &[&str], maps: &[MapSpec], format: Format) -> Plan {
        Self::with_tiles(dir, template, model, materials, maps, format, &[])
    }

    /// [`Plan::with_maps`] where `joined` says which materials are UDIM tiles that share a stack:
    /// each tile's maps are numbered as Mari and Substance number them, `<name>.1001.png`,
    /// whether or not the template has `{udim}` in it.
    pub fn with_tiles(dir: &Path, template: &str, model: &str, materials: &[&str], maps: &[MapSpec], format: Format, joined: &[bool]) -> Plan {
        let model = Path::new(model).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut files = Vec::new();
        let mut baked = Vec::new();
        let mut taken = std::collections::HashSet::new();
        for (i, material) in materials.iter().enumerate() {
            // One material needs no name in its files; several each get theirs. With {udim} in
            // the template, a tile's number goes there and comes off its material's name.
            let tiled = joined.get(i).copied().unwrap_or(false);
            let udim = crate::mesh::udim_of(material).filter(|_| tiled || template.contains("{udim}"));
            let numbered = if tiled && !template.contains("{udim}") { format!("{template}.{{udim}}") } else { template.to_owned() };
            let template = numbered.as_str();
            let base = match udim {
                Some(n) => material.trim_end_matches(&format!(" {n}")).to_owned(),
                None => material.to_string(),
            };
            let one_name = materials.iter().map(|m| crate::mesh::udim_of(m).map_or(m.to_string(), |n| m.trim_end_matches(&format!(" {n}")).to_owned())).collect::<std::collections::HashSet<_>>().len() == 1;
            let material = if materials.len() == 1 || (udim.is_some() && one_name) { "" } else { base.as_str() };
            for spec in maps {
                let template = template.replace("{udim}", &udim.map_or(String::new(), |n| n.to_string()));
                let mut name = file_name(&template, &model, material, &spec.name);
                if name.is_empty() {
                    name = spec.name.clone();
                }
                let mut unique = name.clone();
                let mut n = 2;
                while !taken.insert(unique.clone()) {
                    unique = format!("{name}_{n}");
                    n += 1;
                }
                files.push((i, spec.clone(), format!("{unique}.{}", format.ext())));
            }
            for (k, map) in BAKED_NAMES.iter().enumerate() {
                let template = template.replace("{udim}", &udim.map_or(String::new(), |n| n.to_string()));
                let mut unique = file_name(&template, &model, material, map);
                let name = unique.clone();
                let mut n = 2;
                while !taken.insert(unique.clone()) {
                    unique = format!("{name}_{n}");
                    n += 1;
                }
                baked.push((i, k, format!("{unique}.{}", format.ext())));
            }
        }
        Plan { dir: dir.to_owned(), format, files, deep: false, baked, with_baked: false }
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

/// Take away `path` if an earlier export left one there: it would be picked up as if it were this one's.
fn remove_stale(path: &Path, written: &mut Written) -> Result<()> {
    written.skipped += 1;
    if path.is_file() {
        std::fs::remove_file(path).with_context(|| format!("Couldn't remove {}", path.display()))?;
        written.removed += 1;
    }
    Ok(())
}

/// Encode and write every file of `plan` that has something in it, counting each one in `done`
/// (a map nobody painted is counted, and not written).
pub fn write(plan: &Plan, raws: &[Raw], done: &AtomicU32) -> Result<Written> {
    std::fs::create_dir_all(&plan.dir).with_context(|| format!("Couldn't make {}", plan.dir.display()))?;
    let mut written = Written::default();
    for (set, spec, file) in &plan.files {
        let raw = raws.get(*set).context("a texture set went missing")?;
        let path = plan.dir.join(file);
        if spec.optional() && raw.blank(spec) {
            remove_stale(&path, &mut written)?;
            done.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let n = (raw.size * raw.size) as usize;
        let chans = &spec.channels[..];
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
            Format::Png if plan.deep && spec.deep() && matches!(chans.len(), 1 | 3) => {
                let sample = |c: Ch, i: usize| (raw.get(c, i) * 65535.0).round() as u16;
                let data: Vec<u16> = (0..n).flat_map(|i| chans.iter().map(move |&c| sample(c, i))).collect();
                match chans.len() {
                    1 => image::ImageBuffer::<image::Luma<u16>, _>::from_raw(w, w, data).context("sized to match")?.save(&path),
                    _ => image::ImageBuffer::<image::Rgb<u16>, _>::from_raw(w, w, data).context("sized to match")?.save(&path),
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
        written.files += 1;
        done.fetch_add(1, Ordering::Relaxed);
    }
    if plan.with_baked {
        for (set, which, file) in &plan.baked {
            let Some(baked) = raws.get(*set).and_then(|r| r.baked.as_ref()) else { continue };
            let path = plan.dir.join(file);
            // A colour ID of nothing (no high-poly, no parts to tell apart) is no use.
            if *which == 4 && !baked.has_ids {
                remove_stale(&path, &mut written)?;
                continue;
            }
            let (data, channels) = match which {
                0 => (&baked.ao, 1),
                1 => (&baked.curvature, 1),
                2 => (&baked.thickness, 1),
                3 => (&baked.world_normal, 3),
                _ => (&baked.colour_id, 3),
            };
            let w = baked.size;
            let result = match (plan.format, channels) {
                (Format::Exr, _) => {
                    let floats: Vec<f32> = if channels == 1 { data.iter().flat_map(|&v| [v as f32 / 255.0; 3]).collect() } else { data.iter().map(|&v| v as f32 / 255.0).collect() };
                    image::Rgb32FImage::from_raw(w, w, floats).context("sized to match")?.save(&path)
                }
                (_, 1) => image::GrayImage::from_raw(w, w, data.clone()).context("sized to match")?.save(&path),
                _ => image::RgbImage::from_raw(w, w, data.clone()).context("sized to match")?.save(&path),
            };
            result.with_context(|| format!("Couldn't write {}", path.display()))?;
            written.files += 1;
        }
    }
    Ok(written)
}

// ---------------------------------------------------------------- your own presets

/// A preset of your own: the files named and packed as you like. Kept as JSON, one file each,
/// in the `export-presets` folder of Umber's settings, so it can be shared or edited by hand.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomPreset {
    pub name: String,
    pub maps: Vec<MapSpec>,
}

impl CustomPreset {
    /// Why it can't be saved, if it can't.
    pub fn problem(&self) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some("Give it a name.".into());
        }
        if Preset::ALL.iter().any(|p| p.name().eq_ignore_ascii_case(self.name.trim())) {
            return Some("That's the name of a built-in preset; pick another.".into());
        }
        if self.maps.is_empty() {
            return Some("Add at least one map.".into());
        }
        for m in &self.maps {
            if file_name("{map}", "", "", &m.name).is_empty() {
                return Some("Every map needs a name for its file.".into());
            }
            if !matches!(m.channels.len(), 1 | 3 | 4) {
                return Some(format!("{} packs {} channels; a file holds one, three or four.", m.name, m.channels.len()));
            }
        }
        None
    }

    /// What it packs, in a sentence.
    pub fn about(&self) -> String {
        let files: Vec<String> = self.maps.iter().map(|m| format!("{} ({})", m.name, m.channels.iter().map(|c| c.short()).collect::<Vec<_>>().join(""))).collect();
        files.join(", ")
    }

    fn file_stem(&self) -> String {
        let stem = file_name("{map}", "", "", self.name.trim());
        if stem.is_empty() { "preset".into() } else { stem }
    }
}

impl Ch {
    /// One or two letters for it, to read a packing at a glance: RGBA, ORM.
    pub fn short(self) -> &'static str {
        match self {
            Ch::R => "R",
            Ch::G => "G",
            Ch::B => "B",
            Ch::Alpha => "A",
            Ch::Rough => "Ro",
            Ch::Smooth => "Sm",
            Ch::Metal => "M",
            Ch::Ao => "O",
            Ch::Height => "H",
            Ch::Nx => "Nx",
            Ch::Ny | Ch::NyFlipped => "Ny",
            Ch::Nz => "Nz",
            Ch::GlowR | Ch::GlowG | Ch::GlowB => "E",
            Ch::Coat => "C",
            Ch::Sheen => "Sh",
            Ch::Subsurface => "Ss",
            Ch::Transmission => "T",
            Ch::Aniso => "An",
            Ch::FlowX | Ch::FlowY => "Fl",
            Ch::Zero => "0",
            Ch::One => "1",
        }
    }
}

/// Starting points for a preset of your own, besides the built-in ones.
pub fn examples() -> Vec<CustomPreset> {
    let colour = MapSpec { name: "albedo".into(), channels: vec![Ch::R, Ch::G, Ch::B, Ch::Alpha], srgb: true };
    let normal = MapSpec { name: "normal".into(), channels: vec![Ch::Nx, Ch::Ny, Ch::Nz], srgb: false };
    vec![
        CustomPreset {
            name: "RMA".into(),
            maps: vec![colour.clone(), MapSpec { name: "rma".into(), channels: vec![Ch::Rough, Ch::Metal, Ch::Ao], srgb: false }, normal.clone()],
        },
        CustomPreset {
            name: "ORM with height".into(),
            maps: vec![colour, MapSpec { name: "orm".into(), channels: vec![Ch::Ao, Ch::Rough, Ch::Metal, Ch::Height], srgb: false }, normal],
        },
    ]
}

/// Where the presets are kept.
pub fn presets_dir() -> Option<PathBuf> {
    crate::help::config_dir().map(|d| d.join("export-presets"))
}

/// Every preset saved, by name. A file that isn't one is left alone and skipped.
pub fn load_custom() -> Vec<CustomPreset> {
    presets_dir().map(|d| load_from(&d)).unwrap_or_default()
}

fn load_from(dir: &Path) -> Vec<CustomPreset> {
    let mut out: Vec<CustomPreset> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .filter_map(|p| match std::fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|t| Ok(serde_json::from_str::<CustomPreset>(&t)?)) {
            Ok(preset) if preset.problem().is_none() => Some(preset),
            Ok(preset) => {
                log::warn!("Skipping the export preset {}: {}", p.display(), preset.problem().unwrap_or_default());
                None
            }
            Err(e) => {
                log::warn!("Skipping the export preset {}: {e:#}", p.display());
                None
            }
        })
        .collect();
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Save a preset, replacing the one it was called before (`was`), if it was renamed.
pub fn save_custom(preset: &CustomPreset, was: Option<&str>) -> Result<()> {
    let dir = presets_dir().context("there's nowhere to keep presets")?;
    save_custom_in(&dir, preset, was)
}

fn save_custom_in(dir: &Path, preset: &CustomPreset, was: Option<&str>) -> Result<()> {
    if let Some(problem) = preset.problem() {
        anyhow::bail!(problem);
    }
    std::fs::create_dir_all(dir).with_context(|| format!("Couldn't make {}", dir.display()))?;
    if let Some(old) = was.filter(|w| *w != preset.name) {
        let _ = std::fs::remove_file(dir.join(format!("{}.json", CustomPreset { name: old.into(), maps: Vec::new() }.file_stem())));
    }
    let path = dir.join(format!("{}.json", preset.file_stem()));
    std::fs::write(&path, serde_json::to_string_pretty(preset)?).with_context(|| format!("Couldn't write {}", path.display()))
}

pub fn delete_custom(preset: &CustomPreset) {
    if let Some(dir) = presets_dir() {
        let _ = std::fs::remove_file(dir.join(format!("{}.json", preset.file_stem())));
    }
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

    /// Tiles that share a stack write their maps numbered as the VFX tools number UDIMs, with the
    /// template's {udim} or without it; other materials are named as ever.
    #[test]
    fn joined_tiles_write_numbered_maps() {
        let names = ["Body 1001", "Body 1002", "Eyes"];
        let preset = Preset::Godot.maps();
        let joined = [true, true, false];
        let plan = Plan::with_tiles(Path::new("/x"), DEFAULT_TEMPLATE, "hero.fbx", &names, &preset, Format::Png, &joined);
        let of = |set: usize| -> Vec<&str> { plan.files.iter().filter(|(s, ..)| *s == set).map(|(.., f)| f.as_str()).collect() };
        assert!(of(0).iter().all(|f| f.starts_with("hero_Body_") && f.ends_with(".1001.png")), "{:?}", of(0));
        assert!(of(1).iter().all(|f| f.ends_with(".1002.png")), "{:?}", of(1));
        assert!(of(2).iter().all(|f| f.starts_with("hero_Eyes_") && !f.contains(".10")), "{:?}", of(2));
        // With {udim} where the person put it, it goes there once.
        let plan = Plan::with_tiles(Path::new("/x"), "{model}_{map}.{udim}", "hero.fbx", &names[..2], &preset, Format::Png, &[true, true]);
        assert!(plan.files.iter().any(|(.., f)| f.ends_with(".1002.png") && !f.contains("1002.1002")));
        // Not joined: tiles are materials of their own, numbered only if the template says so.
        let plan = Plan::with_tiles(Path::new("/x"), DEFAULT_TEMPLATE, "hero.fbx", &names[..2], &preset, Format::Png, &[false, false]);
        assert!(plan.files.iter().all(|(.., f)| f.contains("Body_1001") || f.contains("Body_1002")), "split tiles keep the name they have");
    }

    #[test]
    fn channels_are_packed_where_each_engine_wants_them() {
        // One texel: colour (200, 100, 50), roughness 0.25, metal 1, height 0.5, AO 0.75, normal up.
        let f = |v: f32| half_bytes(v);
        let mat: Vec<u8> = [f(0.25), f(1.0), f(0.5), f(0.75)].concat();
        let raw = Raw { size: 1, color: vec![200, 100, 50, 255], mat, normal: vec![128, 200, 255, 255], extra: vec![255, 0, 0, 255], effects: vec![0, 0, 0, 255], aniso: vec![0, 128, 128, 255], normal16: None, baked: None };
        assert!((raw.get(Ch::Smooth, 0) - 0.75).abs() < 1e-3);
        assert!((raw.get(Ch::Ao, 0) - 0.75).abs() < 1e-3);
        assert!((raw.get(Ch::NyFlipped, 0) - (1.0 - 200.0 / 255.0)).abs() < 1e-3);
        // Transmission rides in the extra map's blue.
        let see_through = Raw { extra: vec![255, 0, 128, 255], ..Raw { size: 1, color: vec![0; 4], mat: vec![0; 8], normal: vec![0; 4], extra: vec![], effects: vec![0; 4], aniso: vec![0; 4], normal16: None, baked: None } };
        assert!((see_through.get(Ch::Transmission, 0) - 128.0 / 255.0).abs() < 1e-3);
        assert!(Preset::Godot.maps().iter().any(|m| m.channels == [Ch::Transmission]), "Godot gets a transmission map");
        let hdrp = Preset::UnityHdrp.maps()[1].clone();
        assert_eq!(hdrp.channels, &[Ch::Metal, Ch::Ao, Ch::Zero, Ch::Smooth]);
    }

    #[test]
    fn every_format_writes_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("umber-maps-{}", std::process::id()));
        let mat: Vec<u8> = [half_bytes(0.25), half_bytes(1.0), half_bytes(0.5), half_bytes(0.75)].concat().repeat(4);
        let raw = Raw { size: 2, color: [200, 100, 50, 255].repeat(4), mat, normal: [128, 200, 255, 255].repeat(4), extra: [255, 0, 0, 255].repeat(4), effects: [0, 0, 0, 255].repeat(4), aniso: [0, 128, 128, 255].repeat(4), normal16: None, baked: None };
        for format in Format::ALL {
            for preset in Preset::ALL {
                let plan = Plan::new(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], preset, format);
                write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
                for (_, spec, file) in &plan.files {
                    // Nothing painted into this one: left out.
                    if spec.optional() && !dir.join(file).exists() {
                        continue;
                    }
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

    #[test]
    fn your_own_preset_names_and_packs_its_files() {
        let dir = scratch("custom-plan");
        let rma = &examples()[0];
        assert_eq!(rma.problem(), None);
        let plan = Plan::with_maps(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], &rma.maps, Format::Png);
        let names: Vec<&str> = plan.files.iter().map(|f| f.2.as_str()).collect();
        assert_eq!(names, ["crate_albedo.png", "crate_rma.png", "crate_normal.png"]);
        let mut raw = plain_raw(4);
        raw.mat = [half_bytes(0.25), half_bytes(0.75), half_bytes(0.5), half_bytes(0.5)].concat().repeat(16);
        write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
        let px = image::open(dir.join("crate_rma.png")).unwrap().to_rgb8().get_pixel(1, 1).0;
        assert_eq!(px, [64, 191, 128], "roughness, metalness, occlusion in red, green, blue");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn height_can_ride_in_the_alpha_of_a_packed_map() {
        let dir = scratch("custom-alpha");
        let preset = &examples()[1];
        let plan = Plan::with_maps(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], &preset.maps, Format::Png);
        let mut raw = plain_raw(4);
        // Height 0.75 in every texel (a flat 0.5 would be no height).
        raw.mat = [half_bytes(0.25), half_bytes(0.75), half_bytes(0.75), half_bytes(0.5)].concat().repeat(16);
        write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
        let img = image::open(dir.join("crate_orm.png")).unwrap();
        assert_eq!(img.color(), image::ColorType::Rgba8);
        assert_eq!(img.to_rgba8().get_pixel(0, 0).0, [128, 64, 191, 191]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn presets_are_saved_as_json_and_found_again() {
        let dir = scratch("custom-store");
        let mut mine = examples()[0].clone();
        mine.name = "Indie shader".into();
        save_custom_in(&dir, &mine, None).unwrap();
        save_custom_in(&dir, &examples()[1], None).unwrap();
        std::fs::write(dir.join("broken.json"), "not json").unwrap();
        let found = load_from(&dir);
        assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Indie shader", "ORM with height"]);
        assert_eq!(found[0], mine);
        let text = std::fs::read_to_string(dir.join("Indie_shader.json")).unwrap();
        assert!(text.contains("\"Rough\""), "readable by hand: {text}");
        // Renamed: the old file goes.
        let mut renamed = mine.clone();
        renamed.name = "Studio shader".into();
        save_custom_in(&dir, &renamed, Some("Indie shader")).unwrap();
        assert!(!dir.join("Indie_shader.json").exists());
        assert_eq!(load_from(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_preset_that_cant_be_used_says_why() {
        let mut p = examples()[0].clone();
        p.name = "godot".into();
        assert!(p.problem().unwrap().contains("built-in"));
        p.name = "Mine".into();
        p.maps[1].channels = vec![Ch::Rough, Ch::Metal];
        assert!(p.problem().unwrap().contains("one, three or four"));
        p.maps.clear();
        assert!(p.problem().unwrap().contains("at least one map"));
        p.name = "  ".into();
        assert!(p.problem().unwrap().contains("name"));
    }

    /// A raw one-colour set, `size` across, with nothing painted but what the caller changes.
    fn plain_raw(size: u32) -> Raw {
        let n = (size * size) as usize;
        let mat: Vec<u8> = [half_bytes(0.5), half_bytes(0.0), half_bytes(0.5), half_bytes(1.0)].concat().repeat(n);
        Raw { size, color: [200, 100, 50, 0].repeat(n), mat, normal: [128, 128, 255, 255].repeat(n), extra: [255, 0, 0, 255].repeat(n), effects: [0, 0, 0, 255].repeat(n), aniso: [0, 128, 128, 255].repeat(n), normal16: None, baked: None }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-maps-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Maps nobody painted aren't written, and one an earlier export left is taken away; painted ones stay.
    #[test]
    fn blank_maps_are_left_out_and_stale_ones_removed() {
        let dir = scratch("blank");
        let plan = Plan::new(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], Preset::Godot, Format::Png);
        let mut raw = plain_raw(4);
        std::fs::create_dir_all(&dir).unwrap();
        // A glow left from before, where nothing glows now.
        std::fs::write(dir.join("crate_emission.png"), b"old").unwrap();
        let w = write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
        let written: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        for name in ["crate_albedo.png", "crate_orm.png", "crate_normal.png"] {
            assert!(written.iter().any(|f| f == name), "{name} in {written:?}");
        }
        for name in ["crate_height.png", "crate_emission.png", "crate_clearcoat.png", "crate_sheen.png", "crate_subsurface.png", "crate_transmission.png", "crate_anisotropy.png"] {
            assert!(!written.iter().any(|f| f == name), "{name} left out of {written:?}");
        }
        assert_eq!((w.files, w.skipped, w.removed), (3, 7, 1));
        // Paint glow, coat and a bumpy height: those three come back.
        for t in raw.color.chunks_exact_mut(4).take(3) {
            t[3] = 200;
        }
        raw.extra[1] = 200;
        raw.mat[4..6].copy_from_slice(&half_bytes(0.75));
        let w = write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
        assert_eq!((w.files, w.skipped), (6, 4));
        for name in ["crate_height.png", "crate_emission.png", "crate_clearcoat.png"] {
            assert!(dir.join(name).is_file(), "{name}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 16-bit PNGs carry a height f16 can tell apart where 8 bits can't; TGA stays 8-bit.
    #[test]
    fn deep_maps_are_16_bit_pngs() {
        let dir = scratch("deep");
        let mut raw = plain_raw(8);
        // A gentle slope: 64 f16 steps (a 2048th each) over about 3% of the range, where 8 bits make 8 levels.
        for (i, m) in raw.mat.chunks_exact_mut(8).enumerate() {
            m[4..6].copy_from_slice(&(0x3800 + i as u16).to_le_bytes());
        }
        let mut plan = Plan::new(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], Preset::Godot, Format::Png);
        plan.deep = true;
        write(&plan, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
        let height = image::open(dir.join("crate_height.png")).unwrap();
        assert_eq!(height.color(), image::ColorType::L16);
        let distinct: std::collections::HashSet<u16> = height.to_luma16().pixels().map(|p| p.0[0]).collect();
        assert!(distinct.len() >= 60, "{} levels", distinct.len());
        assert_eq!(image::open(dir.join("crate_normal.png")).unwrap().color(), image::ColorType::Rgb16);
        assert_eq!(image::open(dir.join("crate_orm.png")).unwrap().color(), image::ColorType::Rgb8, "the rest stay 8-bit");
        // TGA has no 16-bit.
        let mut tga = Plan::new(&dir, DEFAULT_TEMPLATE, "crate.glb", &["only"], Preset::Godot, Format::Tga);
        tga.deep = true;
        write(&tga, std::slice::from_ref(&raw), &AtomicU32::new(0)).unwrap();
        assert_eq!(image::open(dir.join("crate_normal.tga")).unwrap().color().bits_per_pixel(), 24);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The baked maps come out beside the rest when asked for, one set per texture set.
    #[test]
    fn baked_maps_are_written_when_asked_for() {
        let dir = scratch("baked");
        let mut plan = Plan::new(&dir, DEFAULT_TEMPLATE, "crate.glb", &["wood", "iron"], Preset::Godot, Format::Png);
        let mut raws = [plain_raw(4), plain_raw(4)];
        let baked = |ids: bool| crate::export::BakedMaps { size: 4, ao: vec![200; 16], curvature: vec![128; 16], thickness: vec![10; 16], world_normal: [128, 255, 128].repeat(16), colour_id: [200, 30, 30].repeat(16), has_ids: ids };
        raws[0].baked = Some(baked(true));
        raws[1].baked = Some(baked(false));
        write(&plan, &raws, &AtomicU32::new(0)).unwrap();
        assert!(!dir.join("crate_wood_baked_ao.png").exists(), "not asked for");
        plan.with_baked = true;
        let w = write(&plan, &raws, &AtomicU32::new(0)).unwrap();
        for name in ["baked_ao", "baked_curvature", "baked_thickness", "baked_worldnormal", "baked_id"] {
            assert!(dir.join(format!("crate_wood_{name}.png")).is_file(), "{name}");
        }
        assert!(dir.join("crate_iron_baked_ao.png").is_file());
        assert!(!dir.join("crate_iron_baked_id.png").exists(), "a colour ID of nothing is no use");
        assert!(w.skipped >= 1);
        assert_eq!(image::open(dir.join("crate_wood_baked_ao.png")).unwrap().to_luma8().get_pixel(0, 0).0[0], 200);
        assert_eq!(image::open(dir.join("crate_wood_baked_id.png")).unwrap().to_rgb8().get_pixel(0, 0).0, [200, 30, 30]);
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
