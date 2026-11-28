//! Export to Godot. One folder gets a `.glb` with the painted maps inside, and beside it, per
//! texture set, the same maps as PNGs and an `ORMMaterial3D` `.tres` that points at them.
//!
//! The GLB names its images so that Godot's importer, which extracts embedded images to
//! `<glb stem>_<image name>.png`, lands on the PNGs already there and uses them instead of
//! writing second copies. So the model and the `.tres` share one set of textures.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result};
use serde_json::json;

use crate::mesh::Mesh;
use crate::texset;
use eframe::wgpu;

/// Texture sizes on offer, largest first. Smaller ones come from the maps' own mips.
pub const SIZES: [u32; 5] = [8192, 4096, 2048, 1024, 512];

/// The sizes on offer for work whose largest material is `max`: that size and smaller, down
/// to 512.
pub fn sizes_up_to(max: u32) -> Vec<u32> {
    SIZES.into_iter().filter(|&s| s <= max).collect()
}

/// One texture set's maps, read back from the GPU.
pub struct SetMaps {
    pub size: u32,
    /// RGB, sRGB-encoded; RGBA with alpha when `cutout`.
    pub albedo: Vec<u8>,
    /// Parts are painted see-through: the albedo carries alpha, and engines cut away below a
    /// half.
    pub cutout: bool,
    /// RGB clear coat: how much in red, its gloss in green (as Godot reads it); `None` when
    /// nothing is coated.
    pub coat: Option<Vec<u8>>,
    /// RGB sheen: how much in red, Godot's rim tint in green; `None` when there's none.
    pub sheen: Option<Vec<u8>>,
    /// RGB subsurface: how much, in all three; `None` when there's none.
    pub subsurface: Option<Vec<u8>>,
    /// RGB anisotropy as glTF has it: the way highlights stretch in red and green, how much in
    /// blue (see [`crate::maps::aniso_flow`]); `None` when there's none.
    pub aniso: Option<Vec<u8>>,
    /// RGB transmission: how much light passes through, in all three (glTF reads red); `None`
    /// when nothing is see-through.
    pub transmission: Option<Vec<u8>>,
    /// The colour see-through parts pick up, in linear light: the painted colour averaged over
    /// where it's see-through, weighted by how much (white when there's none).
    pub tint: [f32; 3],
    /// How the material bends light and how thick it is.
    pub glass: texset::Glass,
    /// R occlusion, G roughness, B metalness: the order glTF and Godot's ORM textures use.
    pub orm: Vec<u8>,
    /// RGB tangent-space normal, +Y up (the OpenGL convention glTF and Godot both use).
    pub normal: Vec<u8>,
    /// False when nothing is occluded, so materials leave AO off.
    pub uses_ao: bool,
    /// Grey height, 128 level, white up; `None` when the material is flat everywhere.
    pub height: Option<Vec<u8>>,
    /// RGB emission (sRGB): the colour where it glows, scaled by how strongly; `None` when
    /// nothing glows.
    pub emission: Option<Vec<u8>>,
}

/// How bright full glow is, over the surface's colour: the viewport's `GLOW_STRENGTH`, and the
/// emission strength engines are given.
pub const GLOW_STRENGTH: f32 = 2.0;

/// Read a texture set's composited maps back at `size` (one of [`SIZES`]).
/// Read a set's maps back on a worker, from [`TextureSet::maps`].
pub fn read_maps(device: &wgpu::Device, queue: &wgpu::Queue, set: &texset::SetTextures, size: u32) -> SetMaps {
    let level = (set.size / size.clamp(1, set.size)).trailing_zeros();
    let [color, mat, normal] = &set.outputs;
    let (size, color) = texset::read_level(device, queue, color, level, 4);
    let (_, mat) = texset::read_level(device, queue, mat, level, 8);
    let (_, normal) = texset::read_level(device, queue, normal, level, 4);
    let [extra, effects, aniso_raw] = set.read_extras(device, queue, level);
    let cutout = extra.chunks_exact(4).any(|p| p[0] < 250);
    // See-through: how much in blue of the extra map. Its tint is the colour under it.
    let transmissive = extra.chunks_exact(4).any(|p| p[2] > 2);
    let transmission = transmissive.then(|| extra.chunks_exact(4).flat_map(|p| [p[2]; 3]).collect());
    let tint = if transmissive {
        let lin = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
        for (c, x) in color.chunks_exact(4).zip(extra.chunks_exact(4)) {
            let w = x[2] as f32 / 255.0;
            for k in 0..3 {
                sum[k] += lin(c[k]) * w;
            }
            weight += w;
        }
        sum.map(|v| v / weight.max(1e-6))
    } else {
        [1.0; 3]
    };
    let coat = extra.chunks_exact(4).any(|p| p[1] > 2).then(|| extra.chunks_exact(4).flat_map(|p| [p[1], 242, 0]).collect());
    let sheen = effects.chunks_exact(4).any(|p| p[0] > 2).then(|| effects.chunks_exact(4).flat_map(|p| [p[0], 128, 0]).collect());
    let subsurface = effects.chunks_exact(4).any(|p| p[1] > 2).then(|| effects.chunks_exact(4).flat_map(|p| [p[1]; 3]).collect());
    let aniso = aniso_raw.chunks_exact(4).any(|p| p[0] > 2).then(|| {
        aniso_raw
            .chunks_exact(4)
            .flat_map(|p| crate::maps::aniso_flow([p[0], p[1], p[2]]).map(|v| (v * 255.0).round() as u8))
            .collect()
    });
    let unit = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut uses_ao = false;
    let height: Vec<u8> = mat.chunks_exact(8).map(|m| unit(texset::f16_to_f32(m[4], m[5]))).collect();
    let height = height.iter().any(|&h| h.abs_diff(128) > 2).then_some(height);
    // Emission: the colour, in linear light, times the glow in alpha, back to sRGB.
    let emission = color.chunks_exact(4).any(|p| p[3] > 2).then(|| {
        let to_lin = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let to_srgb = |l: f32| {
            let s = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
            unit(s)
        };
        color.chunks_exact(4).flat_map(|p| {
            let g = p[3] as f32 / 255.0;
            [to_srgb(to_lin(p[0]) * g), to_srgb(to_lin(p[1]) * g), to_srgb(to_lin(p[2]) * g)]
        }).collect()
    });
    let orm = mat
        .chunks_exact(8)
        .flat_map(|m| {
            let rough = texset::f16_to_f32(m[0], m[1]);
            let metal = texset::f16_to_f32(m[2], m[3]);
            let ao = texset::f16_to_f32(m[6], m[7]);
            uses_ao |= ao < 0.99;
            [unit(ao), unit(rough), unit(metal)]
        })
        .collect();
    SetMaps {
        size,
        albedo: if cutout {
            color.chunks_exact(4).zip(extra.chunks_exact(4)).flat_map(|(p, x)| [p[0], p[1], p[2], x[0]]).collect()
        } else if transmissive {
            // Godot shows the surface over what's behind by the alpha: how much it doesn't let
            // through. glTF leaves alpha be (the material stays opaque).
            color.chunks_exact(4).zip(extra.chunks_exact(4)).flat_map(|(p, x)| [p[0], p[1], p[2], 255 - x[2]]).collect()
        } else {
            color.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
        },
        cutout,
        transmission,
        tint,
        glass: set.glass,
        coat,
        sheen,
        subsurface,
        aniso,
        orm,
        normal: normal.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
        uses_ao,
        height,
        emission,
    }
}

/// A Godot project the export folder sits inside.
#[derive(Clone, Debug)]
pub struct GodotProject {
    pub root: PathBuf,
    pub name: String,
}

/// The nearest `project.godot` at or above `dir`.
pub fn godot_project(dir: &Path) -> Option<GodotProject> {
    let root = dir.ancestors().find(|d| d.join("project.godot").is_file())?;
    let text = std::fs::read_to_string(root.join("project.godot")).unwrap_or_default();
    let name = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("config/name=").map(|v| v.trim().trim_matches('"').to_owned()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    Some(GodotProject { root: root.to_owned(), name })
}

/// The files written for one material.
#[derive(Clone, Debug)]
pub struct MaterialFiles {
    /// The material's own name, kept as Godot's resource name.
    pub name: String,
    /// What the GLB calls its images: `<glb stem>_<image>.png` is the PNG beside it.
    pub images: [String; 3],
    /// Albedo, ORM, normal PNGs.
    pub maps: [String; 3],
    /// The grey height map PNG (flat where there's no relief).
    pub height: String,
    /// The emission map PNG (black where nothing glows), and what the GLB calls it.
    pub emission: String,
    pub emission_image: String,
    /// The clear coat map PNG (none where nothing's coated), and what the GLB calls it.
    pub coat: String,
    pub coat_image: String,
    /// The sheen and subsurface map PNGs (none where there's none), and the sheen's GLB name.
    pub sheen: String,
    pub sheen_image: String,
    pub subsurface: String,
    /// Godot's anisotropy flowmap PNG, and the GLB's anisotropy image name.
    pub aniso: String,
    pub aniso_image: String,
    /// The transmission map PNG (none where nothing is see-through), and the GLB's name for it.
    pub transmission: String,
    pub transmission_image: String,
    pub tres: String,
}

/// Where everything goes and what it is called, worked out before anything is written so the
/// Export panel can show it.
#[derive(Clone, Debug)]
pub struct Plan {
    pub dir: PathBuf,
    pub glb: String,
    /// A Godot scene of the model with each surface wearing its `.tres`: drop it in a level.
    pub scene: String,
    pub materials: Vec<MaterialFiles>,
    pub godot: Option<GodotProject>,
}

const MAP_SUFFIXES: [&str; 3] = ["albedo", "orm", "normal"];

impl Plan {
    pub fn new(dir: &Path, model_name: &str, material_names: &[&str]) -> Plan {
        let stem = Path::new(model_name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = file_safe(&stem, "model");
        // One material needs no name in its files; several get theirs, kept unique.
        let mut taken = std::collections::HashSet::new();
        let materials = material_names
            .iter()
            .enumerate()
            .map(|(i, &name)| {
                let tag = if material_names.len() == 1 {
                    String::new()
                } else {
                    let base = file_safe(name, &format!("material_{}", i + 1));
                    let mut tag = base.clone();
                    let mut n = 2;
                    while !taken.insert(tag.clone()) {
                        tag = format!("{base}_{n}");
                        n += 1;
                    }
                    tag
                };
                let joined = |suffix: &str| if tag.is_empty() { suffix.to_owned() } else { format!("{tag}_{suffix}") };
                MaterialFiles {
                    name: name.to_owned(),
                    images: MAP_SUFFIXES.map(joined),
                    maps: MAP_SUFFIXES.map(|s| format!("{stem}_{}.png", joined(s))),
                    height: format!("{stem}_{}.png", joined("height")),
                    emission: format!("{stem}_{}.png", joined("emission")),
                    emission_image: joined("emission"),
                    coat: format!("{stem}_{}.png", joined("clearcoat")),
                    coat_image: joined("clearcoat"),
                    sheen: format!("{stem}_{}.png", joined("sheen")),
                    sheen_image: joined("sheen"),
                    subsurface: format!("{stem}_{}.png", joined("subsurface")),
                    aniso: format!("{stem}_{}.png", joined("anisotropy")),
                    aniso_image: joined("anisotropy"),
                    transmission: format!("{stem}_{}.png", joined("transmission")),
                    transmission_image: joined("transmission"),
                    tres: if tag.is_empty() { format!("{stem}.tres") } else { format!("{stem}_{tag}.tres") },
                }
            })
            .collect();
        Plan { dir: dir.to_owned(), glb: format!("{stem}.glb"), scene: format!("{stem}.tscn"), materials, godot: godot_project(dir) }
    }

    /// Every file name, the scene and model first (height maps only when written).
    pub fn files(&self) -> Vec<&str> {
        let mut out = vec![self.scene.as_str(), self.glb.as_str()];
        for m in &self.materials {
            out.push(&m.tres);
            out.extend(m.maps.iter().map(String::as_str));
            out.push(&m.height);
            out.push(&m.emission);
            out.push(&m.coat);
            out.push(&m.sheen);
            out.push(&m.subsurface);
            out.push(&m.aniso);
            out.push(&m.transmission);
        }
        out
    }

    /// How a `.tres` names a file beside it: `res://` inside a Godot project, else a bare name
    /// (Godot reads paths in `.tres` files relative to the file).
    fn resource_path(&self, file: &str) -> String {
        match self.res_dir() {
            Some(dir) if dir.ends_with('/') => format!("{dir}{file}"),
            Some(dir) => format!("{dir}/{file}"),
            None => file.to_owned(),
        }
    }

    /// The export folder as Godot sees it, when it's inside a project.
    pub fn res_dir(&self) -> Option<String> {
        let rel = self.dir.strip_prefix(&self.godot.as_ref()?.root).ok()?;
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        Some(format!("res://{}", parts.join("/")))
    }
}

/// Lowercase letters, digits and underscores, so names survive every filesystem and engine.
fn file_safe(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_owned();
    if out.is_empty() { fallback.to_owned() } else { out }
}

/// Steps done so far, for a progress bar: one per map encoded, one for the model.
pub fn total_steps(plan: &Plan) -> u32 {
    plan.materials.len() as u32 * 3 + 1
}

/// Encode and write everything in the plan. `maps` runs parallel to `plan.materials` (and to
/// the mesh's materials). Each file is written beside its final name and renamed into place,
/// so Godot, watching the folder, never imports half a file.
pub fn write(plan: &Plan, mesh: &Mesh, maps: &[SetMaps], done: &AtomicU32) -> Result<()> {
    write_with_relief(plan, mesh, maps, done, relief_scale(mesh))
}

/// How deep Godot's parallax should run for this model, as its `heightmap_scale` (a hundredth
/// of the texture across per unit): the height range Umber shows (4% of the model's size)
/// over the model's own texels per unit, so the depth in Godot matches Umber's view.
pub fn relief_scale(mesh: &Mesh) -> f32 {
    let (lo, hi) = mesh.bounds();
    let relief = (hi - lo).length() * 0.04;
    let (mut world, mut uv) = (0.0f64, 0.0f64);
    for t in mesh.indices.chunks_exact(3) {
        let v = [0, 1, 2].map(|k| &mesh.vertices[t[k] as usize]);
        let p = v.map(|v| glam::Vec3::from(v.pos));
        let q = v.map(|v| glam::Vec2::from(v.uv));
        world += (p[1] - p[0]).cross(p[2] - p[0]).length() as f64;
        uv += (q[1] - q[0]).perp_dot(q[2] - q[0]).abs() as f64;
    }
    if uv <= 1e-12 {
        return 0.0;
    }
    let world_per_uv = (world / uv).sqrt() as f32;
    (100.0 * relief / world_per_uv.max(1e-6)).clamp(0.0, 16.0)
}

fn write_with_relief(plan: &Plan, mesh: &Mesh, maps: &[SetMaps], done: &AtomicU32, relief: f32) -> Result<()> {
    std::fs::create_dir_all(&plan.dir).with_context(|| format!("Couldn't create {}", plan.dir.display()))?;

    // Encode every PNG at once; this is most of the time an export takes.
    let jobs: Vec<(&[u8], u32)> =
        maps.iter().flat_map(|m| [(&m.albedo[..], m.size), (&m.orm[..], m.size), (&m.normal[..], m.size)]).collect();
    let pngs: Vec<Result<Vec<u8>>> = std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|&(rgb, size)| {
                s.spawn(move || {
                    let png = encode_png(rgb, size);
                    done.fetch_add(1, Ordering::Relaxed);
                    png
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("PNG encoder panicked")).collect()
    });
    let pngs = pngs.into_iter().collect::<Result<Vec<_>>>()?;

    for (i, files) in plan.materials.iter().enumerate() {
        for (k, name) in files.maps.iter().enumerate() {
            write_file(&plan.dir.join(name), &pngs[i * 3 + k])?;
        }
        // Always written, so the files are always the same set; parallax is only switched on
        // where the material has some relief.
        let flat;
        let grey = match &maps[i].height {
            Some(h) => h,
            None => {
                flat = vec![128u8; (maps[i].size * maps[i].size) as usize];
                &flat
            }
        };
        write_file(&plan.dir.join(&files.height), &encode_grey_png(grey, maps[i].size)?)?;
        let height = maps[i].height.is_some();
        let black;
        let emission = match &maps[i].emission {
            Some(e) => e,
            None => {
                black = vec![0u8; (maps[i].size * maps[i].size * 3) as usize];
                &black
            }
        };
        write_file(&plan.dir.join(&files.emission), &encode_png(emission, maps[i].size)?)?;
        let no_coat;
        let coat = match &maps[i].coat {
            Some(c) => c,
            None => {
                no_coat = [0u8, 242, 0].repeat((maps[i].size * maps[i].size) as usize);
                &no_coat
            }
        };
        write_file(&plan.dir.join(&files.coat), &encode_png(coat, maps[i].size)?)?;
        let blank = [0u8, 128, 0].repeat((maps[i].size * maps[i].size) as usize);
        write_file(&plan.dir.join(&files.sheen), &encode_png(maps[i].sheen.as_deref().unwrap_or(&blank), maps[i].size)?)?;
        let none = vec![0u8; (maps[i].size * maps[i].size * 3) as usize];
        write_file(&plan.dir.join(&files.subsurface), &encode_png(maps[i].subsurface.as_deref().unwrap_or(&none), maps[i].size)?)?;
        // Godot's flowmap: the direction in red and green, how much in alpha.
        let flow: Vec<u8> = match &maps[i].aniso {
            Some(a) => a.chunks_exact(3).flat_map(|p| [p[0], p[1], 0, p[2]]).collect(),
            None => [128u8, 255, 0, 0].repeat((maps[i].size * maps[i].size) as usize),
        };
        write_file(&plan.dir.join(&files.aniso), &encode_png(&flow, maps[i].size)?)?;
        write_file(&plan.dir.join(&files.transmission), &encode_png(maps[i].transmission.as_deref().unwrap_or(&none), maps[i].size)?)?;
        let mut tres = godot_material(plan, files, maps[i].uses_ao, height.then_some(relief), maps[i].emission.is_some(), maps[i].coat.is_some());
        tres = godot_effects(plan, files, tres, maps[i].sheen.is_some(), maps[i].subsurface.is_some(), maps[i].aniso.is_some());
        if maps[i].cutout {
            // Cut away below a half, both sides drawn so holes show what's behind.
            tres += "transparency = 2\nalpha_scissor_threshold = 0.5\ncull_mode = 2\n";
        }
        tres += &godot_see_through(&maps[i]);
        write_file(&plan.dir.join(&files.tres), tres.as_bytes())?;
    }
    let glb = glb(plan, mesh, maps, &pngs)?;
    write_file(&plan.dir.join(&plan.glb), &glb)?;
    write_file(&plan.dir.join(&plan.scene), godot_scene(plan, mesh.materials.len()).as_bytes())?;
    done.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Just the model: a `.glb` with its maps inside (glTF's metal-roughness material, which
/// Unreal, Unity's glTF importer and Blender all read), named after the model, in `dir`.
pub fn write_glb(dir: &Path, model_name: &str, mesh: &Mesh, maps: &[SetMaps]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("Couldn't create {}", dir.display()))?;
    let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
    let plan = Plan::new(dir, model_name, &names);
    let pngs = maps
        .iter()
        .flat_map(|m| [(&m.albedo[..], m.size), (&m.orm[..], m.size), (&m.normal[..], m.size)])
        .map(|(rgb, size)| encode_png(rgb, size))
        .collect::<Result<Vec<_>>>()?;
    let path = dir.join(&plan.glb);
    write_file(&path, &glb(&plan, mesh, maps, &pngs)?)?;
    Ok(path)
}

fn encode_grey_png(grey: &[u8], size: u32) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(grey, size, size, image::ExtendedColorType::L8)?;
    Ok(out)
}

/// A scene of the model, every surface wearing its material's `.tres` (with its height map,
/// which glTF can't carry), so dragging it into a level shows it as painted.
fn godot_scene(plan: &Plan, surfaces: usize) -> String {
    let quoted = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let node = plan.glb.trim_end_matches(".glb");
    let mut out = format!("[gd_scene load_steps={} format=3]\n\n", plan.materials.len() + 2);
    out += &format!("[ext_resource type=\"PackedScene\" path=\"{}\" id=\"1_model\"]\n", quoted(&plan.resource_path(&plan.glb)));
    for (i, m) in plan.materials.iter().enumerate() {
        out += &format!("[ext_resource type=\"Material\" path=\"{}\" id=\"{}_material\"]\n", quoted(&plan.resource_path(&m.tres)), i + 2);
    }
    out += &format!("\n[node name=\"{}\" instance=ExtResource(\"1_model\")]\n", quoted(node));
    // The glTF's one mesh node, by the name Umber gave it.
    out += &format!("\n[node name=\"{}\" parent=\".\" index=\"0\"]\n", quoted(node));
    for i in 0..surfaces.min(plan.materials.len()) {
        out += &format!("surface_material_override/{i} = ExtResource(\"{}_material\")\n", i + 2);
    }
    out
}

/// RGB, or RGBA when there are four bytes a texel.
fn encode_png(rgb: &[u8], size: u32) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let kind = if rgb.len() == (size * size * 4) as usize { image::ExtendedColorType::Rgba8 } else { image::ExtendedColorType::Rgb8 };
    image::codecs::png::PngEncoder::new(&mut out).write_image(rgb, size, size, kind)?;
    Ok(out)
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.umber-tmp"));
    std::fs::write(&tmp, bytes).with_context(|| format!("Couldn't write {}", path.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("Couldn't write {}", path.display()))?;
    Ok(())
}

/// Sheen (as Godot's rim: amount in red, tint in green) and subsurface scattering, added to a
/// material when they were painted.
fn godot_effects(plan: &Plan, files: &MaterialFiles, mut tres: String, sheen: bool, subsurface: bool, aniso: bool) -> String {
    let quoted = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut refs = String::new();
    let mut extra = 0;
    if sheen {
        refs += &format!("[ext_resource type=\"Texture2D\" path=\"{}\" id=\"7_sheen\"]\n", quoted(&plan.resource_path(&files.sheen)));
        tres += "rim_enabled = true\nrim = 1.0\nrim_tint = 0.5\nrim_texture = ExtResource(\"7_sheen\")\n";
        extra += 1;
    }
    if subsurface {
        refs += &format!("[ext_resource type=\"Texture2D\" path=\"{}\" id=\"8_subsurface\"]\n", quoted(&plan.resource_path(&files.subsurface)));
        tres += "subsurf_scatter_enabled = true\nsubsurf_scatter_strength = 1.0\nsubsurf_scatter_texture = ExtResource(\"8_subsurface\")\n";
        extra += 1;
    }
    if aniso {
        refs += &format!("[ext_resource type=\"Texture2D\" path=\"{}\" id=\"9_aniso\"]\n", quoted(&plan.resource_path(&files.aniso)));
        tres += "anisotropy_enabled = true\nanisotropy = 1.0\nanisotropy_flowmap = ExtResource(\"9_aniso\")\n";
        extra += 1;
    }
    if extra > 0 {
        tres = tres.replacen("\n[resource]", &format!("{refs}\n[resource]"), 1);
        // load_steps counts the resources; add these.
        if let Some(at) = tres.find("load_steps=") {
            let rest = &tres[at + 11..];
            let end = rest.find(' ').unwrap_or(0);
            if let Ok(n) = rest[..end].parse::<usize>() {
                tres.replace_range(at + 11..at + 11 + end, &(n + extra).to_string());
            }
        }
    }
    tres
}

/// An `ORMMaterial3D`: Godot's StandardMaterial3D that reads occlusion, roughness and
/// metalness from one packed texture.
fn godot_material(plan: &Plan, files: &MaterialFiles, uses_ao: bool, relief: Option<f32>, glows: bool, coated: bool) -> String {
    let quoted = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let steps = 4 + relief.is_some() as usize + glows as usize + coated as usize;
    let mut out = format!("[gd_resource type=\"ORMMaterial3D\" load_steps={steps} format=3]\n\n");
    for (k, map) in files.maps.iter().enumerate() {
        out += &format!(
            "[ext_resource type=\"Texture2D\" path=\"{}\" id=\"{}_{}\"]\n",
            quoted(&plan.resource_path(map)),
            k + 1,
            MAP_SUFFIXES[k]
        );
    }
    if relief.is_some() {
        out += &format!("[ext_resource type=\"Texture2D\" path=\"{}\" id=\"4_height\"]\n", quoted(&plan.resource_path(&files.height)));
    }
    if glows {
        out += &format!("[ext_resource type=\"Texture2D\" path=\"{}\" id=\"5_emission\"]\n", quoted(&plan.resource_path(&files.emission)));
    }
    if coated {
        out += &format!("[ext_resource type=\"Texture2D\" path=\"{}\" id=\"6_coat\"]\n", quoted(&plan.resource_path(&files.coat)));
    }
    out += "\n[resource]\n";
    out += &format!("resource_name = \"{}\"\n", quoted(&files.name));
    out += "albedo_texture = ExtResource(\"1_albedo\")\n";
    out += "orm_texture = ExtResource(\"2_orm\")\n";
    if uses_ao {
        out += "ao_enabled = true\n";
    }
    out += "normal_enabled = true\n";
    out += "normal_texture = ExtResource(\"3_normal\")\n";
    if let Some(scale) = relief {
        // Parallax from the height map, as Umber shows it: white is up.
        out += "heightmap_enabled = true\n";
        out += "heightmap_deep_parallax = true\n";
        out += &format!("heightmap_scale = {scale:.3}\n");
        out += "heightmap_texture = ExtResource(\"4_height\")\n";
    }
    if glows {
        // Light of its own colour where it was painted to glow.
        out += "emission_enabled = true\n";
        // Godot adds the colour to the texture (its default operator): black leaves just the
        // painted glow.
        out += "emission = Color(0, 0, 0, 1)\n";
        out += &format!("emission_energy_multiplier = {GLOW_STRENGTH:.1}\n");
        out += "emission_texture = ExtResource(\"5_emission\")\n";
    }
    if coated {
        // A glossy varnish where it was painted: amount in red, gloss in green.
        out += "clearcoat_enabled = true\nclearcoat = 1.0\nclearcoat_roughness = 0.05\nclearcoat_texture = ExtResource(\"6_coat\")\n";
    }
    out
}

/// What Godot is told of a see-through material: the albedo's alpha lets what's behind show
/// (how much it doesn't let through), and refraction bends it by the index of refraction. Godot
/// blurs the refracted picture by the roughness. Nothing for a material with none.
fn godot_see_through(maps: &SetMaps) -> String {
    if maps.transmission.is_none() {
        return String::new();
    }
    let mut out = String::new();
    // A cut-out material keeps its scissor; the rest blends by alpha.
    if !maps.cutout {
        out += "transparency = 1\n";
    }
    // Godot's refraction scale is a fraction of the screen: water bends a little, glass more.
    let scale = ((maps.glass.ior - 1.0) * 0.1 * (0.5 + maps.glass.depth * 4.0)).clamp(0.0, 1.0);
    out += &format!("refraction_enabled = true\nrefraction_scale = {scale:.3}\n");
    out
}

/// A binary glTF of the whole model: one mesh, one primitive per material, its maps embedded.
/// No tangents: glTF readers (Godot included) generate MikkTSpace ones, which is what the spec
/// asks for when a file has none. Umber's own are MikkTSpace too, run on this same vertex list
/// (`mesh::compute_tangents_split`), so a bake made here reads flat there.
fn glb(plan: &Plan, mesh: &Mesh, maps: &[SetMaps], pngs: &[Vec<u8>]) -> Result<Vec<u8>> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut push_view = |bin: &mut Vec<u8>, bytes: &[u8], target: Option<u32>| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let mut view = json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        bin.extend_from_slice(bytes);
        views.push(view);
        views.len() - 1
    };
    const ARRAY_BUFFER: u32 = 34962;
    const ELEMENT_ARRAY_BUFFER: u32 = 34963;
    const FLOAT: u32 = 5126;
    const UNSIGNED_INT: u32 = 5125;

    let mut primitives = Vec::new();
    for material in 0..plan.materials.len() {
        // This material's triangles, with their vertices gathered into a buffer of their own.
        let mut remap = std::collections::HashMap::new();
        let mut verts = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        for sub in mesh.submeshes.iter().filter(|s| s.material == material) {
            let range = sub.index_start as usize..(sub.index_start + sub.index_count) as usize;
            for &i in &mesh.indices[range] {
                let local = *remap.entry(i).or_insert_with(|| {
                    verts.push(mesh.vertices[i as usize]);
                    verts.len() as u32 - 1
                });
                indices.push(local);
            }
        }
        if indices.is_empty() {
            continue;
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &verts {
            for k in 0..3 {
                lo[k] = lo[k].min(v.pos[k]);
                hi[k] = hi[k].max(v.pos[k]);
            }
        }
        let positions: Vec<[f32; 3]> = verts.iter().map(|v| v.pos).collect();
        let normals: Vec<[f32; 3]> =
            verts.iter().map(|v| glam::Vec3::from(v.normal).normalize_or(glam::Vec3::Y).to_array()).collect();
        let uvs: Vec<[f32; 2]> = verts.iter().map(|v| v.uv).collect();
        let n = verts.len();

        let mut attr = |bin: &mut Vec<u8>, bytes: &[u8], kind: &str, extra: Option<(serde_json::Value, serde_json::Value)>| {
            let view = push_view(bin, bytes, Some(ARRAY_BUFFER));
            let mut a = json!({ "bufferView": view, "componentType": FLOAT, "count": n, "type": kind });
            if let Some((min, max)) = extra {
                a["min"] = min;
                a["max"] = max;
            }
            accessors.push(a);
            accessors.len() - 1
        };
        let pos = attr(&mut bin, bytemuck::cast_slice(&positions), "VEC3", Some((json!(lo), json!(hi))));
        let nrm = attr(&mut bin, bytemuck::cast_slice(&normals), "VEC3", None);
        let uv = attr(&mut bin, bytemuck::cast_slice(&uvs), "VEC2", None);
        let view = push_view(&mut bin, bytemuck::cast_slice(&indices), Some(ELEMENT_ARRAY_BUFFER));
        accessors.push(json!({ "bufferView": view, "componentType": UNSIGNED_INT, "count": indices.len(), "type": "SCALAR" }));
        primitives.push(json!({
            "attributes": { "POSITION": pos, "NORMAL": nrm, "TEXCOORD_0": uv },
            "indices": accessors.len() - 1,
            "material": material,
        }));
    }

    let mut images = Vec::new();
    for (i, files) in plan.materials.iter().enumerate() {
        for k in 0..3 {
            let view = push_view(&mut bin, &pngs[i * 3 + k], None);
            images.push(json!({ "name": files.images[k], "bufferView": view, "mimeType": "image/png" }));
        }
    }
    // Emission maps go in after the rest, only for materials that glow.
    let mut emission_index = vec![None; plan.materials.len()];
    for (i, files) in plan.materials.iter().enumerate() {
        if let Some(e) = &maps[i].emission {
            let png = encode_png(e, maps[i].size)?;
            let view = push_view(&mut bin, &png, None);
            images.push(json!({ "name": files.emission_image, "bufferView": view, "mimeType": "image/png" }));
            emission_index[i] = Some(images.len() - 1);
        }
    }
    let mut coat_index = vec![None; plan.materials.len()];
    for (i, files) in plan.materials.iter().enumerate() {
        if let Some(c) = &maps[i].coat {
            let png = encode_png(c, maps[i].size)?;
            let view = push_view(&mut bin, &png, None);
            images.push(json!({ "name": files.coat_image, "bufferView": view, "mimeType": "image/png" }));
            coat_index[i] = Some(images.len() - 1);
        }
    }
    let mut aniso_index = vec![None; plan.materials.len()];
    for (i, files) in plan.materials.iter().enumerate() {
        if let Some(a) = &maps[i].aniso {
            let png = encode_png(a, maps[i].size)?;
            let view = push_view(&mut bin, &png, None);
            images.push(json!({ "name": files.aniso_image, "bufferView": view, "mimeType": "image/png" }));
            aniso_index[i] = Some(images.len() - 1);
        }
    }
    let mut transmission_index = vec![None; plan.materials.len()];
    for (i, files) in plan.materials.iter().enumerate() {
        if let Some(t) = &maps[i].transmission {
            let png = encode_png(t, maps[i].size)?;
            let view = push_view(&mut bin, &png, None);
            images.push(json!({ "name": files.transmission_image, "bufferView": view, "mimeType": "image/png" }));
            transmission_index[i] = Some(images.len() - 1);
        }
    }
    let mut sheen_index = vec![None; plan.materials.len()];
    for (i, files) in plan.materials.iter().enumerate() {
        if let Some(sh) = &maps[i].sheen {
            // glTF's sheen colour: the amount, grey.
            let grey: Vec<u8> = sh.chunks_exact(3).flat_map(|p| [p[0]; 3]).collect();
            let png = encode_png(&grey, maps[i].size)?;
            let view = push_view(&mut bin, &png, None);
            images.push(json!({ "name": files.sheen_image, "bufferView": view, "mimeType": "image/png" }));
            sheen_index[i] = Some(images.len() - 1);
        }
    }
    let size_of_model = {
        let (lo, hi) = mesh.bounds();
        (hi - lo).length()
    };
    let textures: Vec<_> = (0..images.len()).map(|i| json!({ "sampler": 0, "source": i })).collect();
    let materials: Vec<_> = plan
        .materials
        .iter()
        .enumerate()
        .map(|(i, files)| {
            let t = i * 3;
            let mut m = json!({
                "name": files.name,
                "pbrMetallicRoughness": {
                    "baseColorTexture": { "index": t },
                    "metallicRoughnessTexture": { "index": t + 1 },
                },
                "normalTexture": { "index": t + 2 },
            });
            if maps[i].uses_ao {
                m["occlusionTexture"] = json!({ "index": t + 1 });
            }
            if maps[i].cutout {
                m["alphaMode"] = json!("MASK");
                m["alphaCutoff"] = json!(0.5);
                m["doubleSided"] = json!(true);
            }
            let mut ext = serde_json::Map::new();
            if let Some(e) = emission_index[i] {
                m["emissiveTexture"] = json!({ "index": e });
                m["emissiveFactor"] = json!([1.0, 1.0, 1.0]);
                ext.insert("KHR_materials_emissive_strength".into(), json!({ "emissiveStrength": GLOW_STRENGTH }));
            }
            if let Some(c) = coat_index[i] {
                ext.insert("KHR_materials_clearcoat".into(), json!({ "clearcoatFactor": 1.0, "clearcoatTexture": { "index": c }, "clearcoatRoughnessFactor": 0.05 }));
            }
            if let Some(an) = aniso_index[i] {
                ext.insert("KHR_materials_anisotropy".into(), json!({ "anisotropyStrength": 1.0, "anisotropyTexture": { "index": an } }));
            }
            if let Some(t) = transmission_index[i] {
                // Light passing through, tinted by the base colour; the index of refraction;
                // and, for anything with some thickness, the volume it travels through, which
                // takes up the painted colour over its depth.
                ext.insert("KHR_materials_transmission".into(), json!({ "transmissionFactor": 1.0, "transmissionTexture": { "index": t } }));
                ext.insert("KHR_materials_ior".into(), json!({ "ior": maps[i].glass.ior }));
                let thickness = maps[i].glass.depth * size_of_model;
                if thickness > 0.0 {
                    let tint = maps[i].tint.map(|c| c.clamp(0.0, 1.0));
                    let srgb = |l: f32| if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
                    ext.insert(
                        "KHR_materials_volume".into(),
                        json!({ "thicknessFactor": thickness, "attenuationDistance": thickness, "attenuationColor": tint.map(srgb).map(|c| c.clamp(0.0, 1.0)) }),
                    );
                }
            }
            if let Some(sh) = sheen_index[i] {
                ext.insert("KHR_materials_sheen".into(), json!({ "sheenColorFactor": [1.0, 1.0, 1.0], "sheenColorTexture": { "index": sh }, "sheenRoughnessFactor": 0.5 }));
            }
            if !ext.is_empty() {
                m["extensions"] = serde_json::Value::Object(ext);
            }
            m
        })
        .collect();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }

    let name = plan.glb.trim_end_matches(".glb");
    let doc = json!({
        "asset": { "version": "2.0", "generator": concat!("Umber ", env!("CARGO_PKG_VERSION")) },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": name, "mesh": 0 }],
        "meshes": [{ "name": name, "primitives": primitives }],
        "materials": materials,
        "textures": textures,
        "images": images,
        // Linear, trilinear mips, repeat.
        "samplers": [{ "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497 }],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    let mut doc = doc;
    let mut used = Vec::new();
    if emission_index.iter().any(Option::is_some) {
        used.push("KHR_materials_emissive_strength");
    }
    if coat_index.iter().any(Option::is_some) {
        used.push("KHR_materials_clearcoat");
    }
    if sheen_index.iter().any(Option::is_some) {
        used.push("KHR_materials_sheen");
    }
    if transmission_index.iter().any(Option::is_some) {
        used.push("KHR_materials_transmission");
        used.push("KHR_materials_ior");
        if maps.iter().zip(&transmission_index).any(|(m, t)| t.is_some() && m.glass.depth > 0.0) {
            used.push("KHR_materials_volume");
        }
    }
    if aniso_index.iter().any(Option::is_some) {
        used.push("KHR_materials_anisotropy");
    }
    if !used.is_empty() {
        doc["extensionsUsed"] = json!(used);
    }
    let mut json = serde_json::to_vec(&doc)?;
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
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
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_maps(size: u32, albedo: [u8; 3], rough: u8, metal: u8) -> SetMaps {
        let n = (size * size) as usize;
        SetMaps {
            size,
            albedo: albedo.repeat(n),
            orm: [255, rough, metal].repeat(n),
            normal: [128, 128, 255].repeat(n),
            uses_ao: false,
            height: None,
            emission: None,
            cutout: false,
            transmission: None,
            tint: [1.0; 3],
            glass: texset::Glass::default(),
            coat: None,
            sheen: None,
            subsurface: None,
            aniso: None,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-export-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn names_are_safe_and_unique() {
        let plan = Plan::new(Path::new("/x"), "My Crate (v2).glb", &["Wood", "wood", "Métal!"]);
        assert_eq!(plan.glb, "my_crate_v2.glb");
        assert_eq!(plan.materials[0].tres, "my_crate_v2_wood.tres");
        assert_eq!(plan.materials[1].tres, "my_crate_v2_wood_2.tres");
        assert_eq!(plan.materials[2].maps[1], "my_crate_v2_m_tal_orm.png");
        // Godot extracts each GLB image to <glb stem>_<image>.png; that must be the PNG beside it.
        for m in &plan.materials {
            for k in 0..3 {
                assert_eq!(format!("my_crate_v2_{}.png", m.images[k]), m.maps[k]);
            }
        }
        let single = Plan::new(Path::new("/x"), "crate.obj", &["Anything"]);
        assert_eq!(single.files(), ["crate.tscn", "crate.glb", "crate.tres", "crate_albedo.png", "crate_orm.png", "crate_normal.png", "crate_height.png", "crate_emission.png", "crate_clearcoat.png", "crate_sheen.png", "crate_subsurface.png", "crate_anisotropy.png", "crate_transmission.png"]);
    }

    #[test]
    fn godot_paths_inside_a_project() {
        let root = scratch("godot");
        let dir = root.join("models").join("props");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("project.godot"), "[application]\n\nconfig/name=\"Sewer Shift\"\n").unwrap();
        let plan = Plan::new(&dir, "crate.glb", &["Wood"]);
        assert_eq!(plan.godot.as_ref().unwrap().name, "Sewer Shift");
        assert_eq!(plan.res_dir().as_deref(), Some("res://models/props"));
        let tres = godot_material(&plan, &plan.materials[0], false, None, false, false);
        assert!(tres.contains("path=\"res://models/props/crate_albedo.png\""), "{tres}");
        assert!(!tres.contains("ao_enabled"));

        let at_root = Plan::new(&root, "crate.glb", &["Wood"]);
        assert_eq!(at_root.res_dir().as_deref(), Some("res://"));
        assert!(godot_material(&at_root, &at_root.materials[0], true, None, false, false).contains("path=\"res://crate_orm.png\""));

        let outside = Plan::new(&std::env::temp_dir(), "crate.glb", &["Wood"]);
        if outside.godot.is_none() {
            assert!(godot_material(&outside, &outside.materials[0], false, None, false, false).contains("path=\"crate_normal.png\""));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The maps read back from a real texture set, at full size and from a mip.
    #[test]
    fn the_model_alone_writes_a_glb_that_reads_back() {
        let (device, queue) = crate::texset::tests::gpu();
        let mut compositor = crate::texset::Compositor::new(&device, &queue);
        let mut mesh = crate::mesh::cube();
        mesh.name = "crate.glb".into();
        let mut set = compositor.new_set(&device, &queue, &mesh.materials[0], crate::texset::size());
        compositor.update(&device, &queue, &mut set);
        let maps = [read_maps(&device, &queue, &set.maps(), 512)];
        let dir = std::env::temp_dir().join(format!("umber-glb-{}", std::process::id()));
        let path = write_glb(&dir, &mesh.name, &mesh, &maps).unwrap();
        assert_eq!(path.file_name().unwrap(), "crate.glb");
        let (doc, _, images) = gltf::import(&path).unwrap();
        assert_eq!(doc.meshes().count(), 1);
        assert_eq!(images.len(), 3, "albedo, ORM and normal inside");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_maps_back_from_the_gpu() {
        let (device, queue) = crate::texset::tests::gpu();
        let mut compositor = crate::texset::Compositor::new(&device, &queue);
        let mut material = crate::mesh::Material::named("Copper");
        material.base_color = [0.5, 0.25, 0.1, 1.0];
        material.roughness = 0.3;
        material.metallic = 1.0;
        let mut set = compositor.new_set(&device, &queue, &material, crate::texset::size());
        compositor.update(&device, &queue, &mut set);
        for size in [2048, 1024] {
            let maps = read_maps(&device, &queue, &set.maps(), size);
            assert_eq!(maps.size, size);
            assert_eq!(maps.albedo.len(), (size * size * 3) as usize);
            let mid = ((size / 2 * size + size / 2) * 3) as usize;
            let want = [0.5f32, 0.25, 0.1].map(texset::linear_to_srgb8);
            for k in 0..3 {
                assert!(maps.albedo[mid + k].abs_diff(want[k]) <= 2, "{size}: albedo {:?} vs {want:?}", &maps.albedo[mid..mid + 3]);
            }
            assert_eq!(maps.orm[mid], 255, "nothing occluded");
            assert!(maps.orm[mid + 1].abs_diff(77) <= 1, "roughness {}", maps.orm[mid + 1]);
            assert_eq!(maps.orm[mid + 2], 255, "metal");
            // 0.5 lands on 127 or 128 depending on the GPU's rounding; both read as flat.
            let n = &maps.normal[mid..mid + 3];
            assert!(n[0].abs_diff(128) <= 1 && n[1].abs_diff(128) <= 1 && n[2] == 255, "flat {n:?}");
            assert!(!maps.uses_ao);
        }
    }

    /// See-through materials say so in both engines' words: glTF's transmission, index of
    /// refraction and volume (with the tint taking the painted colour over its depth), Godot's
    /// alpha blend and refraction; a material that isn't see-through says nothing of it.
    #[test]
    fn see_through_materials_export_for_gltf_and_godot() {
        let cube = crate::mesh::cube();
        let dir = scratch("see-through");
        let plan = Plan::new(&dir, "Cube", &["Water"]);
        let mut maps = [flat_maps(8, [200, 230, 240], 10, 0)];
        let n = 8 * 8;
        maps[0].transmission = Some([255u8; 3].repeat(n));
        maps[0].tint = [0.4, 0.7, 0.9];
        maps[0].glass = texset::Glass { ior: 1.33, depth: 0.2 };
        write(&plan, &cube, &maps, &AtomicU32::new(0)).unwrap();

        let bytes = std::fs::read(dir.join("cube.glb")).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        let ext = &doc["materials"][0]["extensions"];
        assert_eq!(ext["KHR_materials_transmission"]["transmissionFactor"], 1.0);
        assert!(ext["KHR_materials_transmission"]["transmissionTexture"]["index"].is_number());
        assert!((ext["KHR_materials_ior"]["ior"].as_f64().unwrap() - 1.33).abs() < 1e-6);
        let volume = &ext["KHR_materials_volume"];
        let model = {
            let (lo, hi) = cube.bounds();
            (hi - lo).length() as f64
        };
        assert!((volume["thicknessFactor"].as_f64().unwrap() - 0.2 * model).abs() < 1e-4, "a fifth of the model's size");
        assert!(volume["attenuationColor"][2].as_f64().unwrap() > volume["attenuationColor"][0].as_f64().unwrap(), "bluer than it is red");
        let used: Vec<&str> = doc["extensionsUsed"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        for name in ["KHR_materials_transmission", "KHR_materials_ior", "KHR_materials_volume"] {
            assert!(used.contains(&name), "{name} in {used:?}");
        }
        assert!(dir.join("cube_transmission.png").is_file());
        let tres = std::fs::read_to_string(dir.join("cube.tres")).unwrap();
        assert!(tres.contains("transparency = 1") && tres.contains("refraction_enabled = true"), "{tres}");

        // A thin pane has no volume; a plain material says nothing.
        maps[0].glass.depth = 0.0;
        write(&plan, &cube, &maps, &AtomicU32::new(0)).unwrap();
        let bytes = std::fs::read(dir.join("cube.glb")).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        assert!(doc["materials"][0]["extensions"]["KHR_materials_volume"].is_null(), "no volume for a thin pane");
        maps[0].transmission = None;
        write(&plan, &cube, &maps, &AtomicU32::new(0)).unwrap();
        let tres = std::fs::read_to_string(dir.join("cube.tres")).unwrap();
        assert!(!tres.contains("refraction") && !tres.contains("transparency"), "{tres}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Write a two-material cube and read it back with Umber's own glTF importer.
    #[test]
    fn glb_round_trips() {
        let mut cube = crate::mesh::cube();
        // Second material on the last two faces.
        let split = cube.indices.len() as u32 - 12;
        cube.submeshes = vec![
            crate::mesh::Submesh { material: 0, index_start: 0, index_count: split },
            crate::mesh::Submesh { material: 1, index_start: split, index_count: 12 },
        ];
        cube.materials.push(crate::mesh::Material::named("Brass"));
        let dir = scratch("glb");
        let plan = Plan::new(&dir, "Cube", &["Default", "Brass"]);
        let maps = [flat_maps(8, [200, 100, 50], 64, 0), flat_maps(8, [30, 60, 90], 32, 255)];
        let done = AtomicU32::new(0);
        write(&plan, &cube, &maps, &done).unwrap();
        assert_eq!(done.load(Ordering::Relaxed), total_steps(&plan));
        for f in plan.files() {
            assert!(dir.join(f).is_file(), "{f} missing");
        }
        assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with("umber-tmp")));

        let back = crate::mesh::load(&dir.join("cube.glb")).unwrap();
        assert_eq!(back.triangle_count(), cube.triangle_count());
        assert_eq!(back.materials.len(), 2);
        assert_eq!(back.materials[1].name, "Brass");
        let tex = back.materials[0].base_color_texture.as_ref().unwrap();
        assert_eq!((tex.width, &tex.rgba[..4]), (8, &[200, 100, 50, 255][..]));
        let (lo, hi) = back.bounds();
        assert!((lo - glam::Vec3::splat(-0.8)).length() < 1e-5 && (hi - glam::Vec3::splat(0.8)).length() < 1e-5);
        // UVs keep the top-left origin both sides use.
        let uv_sum = |m: &Mesh| m.vertices.iter().map(|v| v.uv[0] + 3.0 * v.uv[1]).sum::<f32>();
        assert!((uv_sum(&back) - uv_sum(&cube)).abs() < 1e-3);

        let (doc, _, _) = gltf::import(dir.join("cube.glb")).unwrap();
        let brass = doc.materials().nth(1).unwrap();
        assert!(brass.pbr_metallic_roughness().metallic_roughness_texture().is_some());
        assert!(brass.normal_texture().is_some() && brass.occlusion_texture().is_none());
        let names: Vec<_> = doc.images().map(|i| i.name().unwrap().to_owned()).collect();
        assert_eq!(names, ["default_albedo", "default_orm", "default_normal", "brass_albedo", "brass_orm", "brass_normal"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
