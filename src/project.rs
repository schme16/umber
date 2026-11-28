//! Project files: save work and open it again.
//!
//! A `.umber` file is a zip, so any archive tool can look inside:
//!
//! - `project.json`: the layer stacks and their settings, the camera, brush and colours, where
//!   the model came from and where it exports to.
//! - `mesh.bin`: the model as Umber holds it (after any unwrap), so a project opens without its
//!   source file. Vertices then indices, little-endian, counts in `project.json`.
//! - `fonts/<hash>`: a font file the text uses, as it was, once however many pieces of text use
//!   it; `project.json` says which path each stands for. Without it, text would stop being
//!   editable when the file moved or the project went to another computer.
//! - per paint layer `sets/<set>/<layer>/`: `colour.png` (8-bit, sRGB, coverage in alpha),
//!   `material.rgba16f` (raw half floats: roughness, metalness, height; kept exact) and
//!   `coverage.png`, `alpha.png` (alpha and clear coat, each with its coverage) and
//!   `effects.png` (sheen and subsurface, likewise), `anisotropy.png` (how much, its
//!   grain's way as a doubled angle, its coverage) and `transmission.png` (how much light
//!   passes through, its coverage); per mask,
//!   `mask.png` (greyscale).
//!
//! Saving copies every texture into staging buffers on the GPU in one go, which is instant and
//! keeps the snapshot consistent however the brush carries on, then a worker reads them back,
//! compresses and writes. The file is written under a temporary name and renamed into place, so
//! a crash mid-save never leaves half a file.
//!
//! Recovery: while there are unsaved changes, the same writer keeps a copy of the work in the
//! recovery folder, which the welcome card offers back after a crash.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, bail, ensure};
use eframe::egui_wgpu::wgpu;
use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::mesh::{Material, Mesh, Submesh, Vertex};
use crate::texset::{BlendMode, Channels, Compositor, Fill, Layer, LayerKind, Mask, PaintPixels, size, TextureSet};

pub const EXTENSION: &str = "umber";
/// A set's imported occlusion and normal maps, under `sets/<set>/`.
const IMPORTED_AO: &str = "imported_ao.png";
const IMPORTED_NORMAL: &str = "imported_normal.png";
/// Bumped when a change means older Umbers can't read the file.
const FORMAT: u32 = 1;
const MANIFEST: &str = "project.json";
const MESH: &str = "mesh.bin";
/// A glTF model's own structure and data (see [`crate::gltf_keep`]), kept so an export can
/// write its rig and animations back.
const SOURCE: &str = "source.glb";
/// Font files the text uses, as `fonts/<hash of the file>`.
const FONTS: &str = "fonts";

// ---------------------------------------------------------------- manifest

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    /// The Umber that wrote it, for anyone reading the file by hand.
    written_by: String,
    /// Texture size of every set.
    size: u32,
    mesh: MeshInfo,
    sets: Vec<SetInfo>,
    settings: Settings,
    /// The font files the text uses: the path each was chosen from, and the hash that names its
    /// bytes in `fonts/`. Left out when no text uses a font file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fonts: Vec<FontInfo>,
}

#[derive(Serialize, Deserialize)]
struct FontInfo {
    path: PathBuf,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct MeshInfo {
    name: String,
    has_uvs: bool,
    vertices: usize,
    indices: usize,
    submeshes: Vec<SubmeshInfo>,
    materials: Vec<MaterialInfo>,
    /// The nodes the model was made of, with their triangles as opened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<SubmeshInfoNamed>,
}

#[derive(Serialize, Deserialize)]
struct SubmeshInfoNamed {
    name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parents: Vec<String>,
    index_start: u32,
    index_count: u32,
}

#[derive(Serialize, Deserialize)]
struct SubmeshInfo {
    material: usize,
    index_start: u32,
    index_count: u32,
}

#[derive(Serialize, Deserialize)]
struct MaterialInfo {
    name: String,
    base_color: [f32; 4],
    roughness: f32,
    metallic: f32,
}

#[derive(Serialize, Deserialize)]
struct SetInfo {
    name: String,
    /// A UDIM tile whose stack is shared with the material's other tiles (see [`crate::tiles`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    joined: bool,
    /// Texels along each side; the manifest's size when missing (projects from before
    /// materials had sizes of their own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<u32>,
    selected: usize,
    /// How its see-through parts bend light; left out when it's the usual.
    #[serde(default, skip_serializing_if = "is_usual_glass")]
    glass: crate::texset::Glass,
    /// Bottom layer first.
    layers: Vec<LayerInfo>,
}

fn is_usual_glass(g: &crate::texset::Glass) -> bool {
    *g == crate::texset::Glass::default()
}

#[derive(Serialize, Deserialize)]
struct LayerInfo {
    name: String,
    /// `None` for a paint layer.
    fill: Option<FillInfo>,
    blend: String,
    opacity: f32,
    visible: bool,
    /// Thumbnail colour of a paint layer.
    swatch: Option<[u8; 3]>,
    has_mask: bool,
    mask_invert: bool,
    /// A mask following what's painted under it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follows: Option<crate::texset::Follows>,
    /// A mask kept as a recipe from the bakes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    smart: Option<crate::smart_mask::MaskRecipe>,
    #[serde(default)]
    adjust: crate::texset::Adjust,
    /// What filled it and how it was laid, so it can be changed and laid again.
    #[serde(default)]
    placed: Option<PlacedInfo>,
    /// A folder's heading, and whether it's shown closed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    folder: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    collapsed: bool,
    /// One of the layers of the folder heading above it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    in_folder: bool,
    /// A folder that blends as one, with its own blend mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    blends_alone: bool,
    /// Paint lands only where the layer already has some.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    alpha_lock: bool,
    /// A decal or lettering kept on the layer to change later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decal: Option<crate::decal::Object>,
    /// A path drawn with the Path tool, kept on the layer to edit and lay again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<crate::path_tool::PathObject>,
    /// Paint kept over a text on the layer below.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    over_text: bool,
    /// A filter layer's settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter: Option<crate::texset::Filter>,
    /// The materials a paint layer's strokes laid, which the view draws live (see
    /// [`crate::live::LayerIds`]): live.png says which shows at each texel, 1 the first here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    live: Vec<StrokedInfo>,
    /// A fill nothing has painted on, kept as `placed` alone: it has no pixels in the file, and
    /// opens as a fill laid from its settings again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    lazy: bool,
}

/// A material a stroke laid (see [`crate::live::Stroked`]), without its texture (drawn again
/// on opening).
#[derive(Serialize, Deserialize, Clone)]
pub struct StrokedInfo {
    pub source: crate::brush_texture::Source,
    projection: crate::brush_texture::Projection,
    tile: f32,
    rotation: f32,
    offset: [f32; 2],
    break_up: bool,
    height: f32,
}

impl StrokedInfo {
    fn of(s: &crate::live::Stroked) -> Self {
        let t = &s.paint;
        StrokedInfo { source: s.source.clone(), projection: t.projection, tile: t.tile, rotation: t.rotation, offset: t.offset, break_up: t.break_up, height: s.height }
    }

    /// The material, with `texture` standing in for its own until that's drawn again.
    fn stroked(&self, texture: crate::brush_texture::GpuTexture) -> crate::live::Stroked {
        let paint = crate::brush::TexturePaint { projection: self.projection, tile: self.tile, rotation: self.rotation, offset: self.offset, break_up: self.break_up };
        crate::live::Stroked { source: self.source.clone(), texture, paint, height: self.height }
    }
}

/// A layer's [`crate::texset::Placement`], without its texture (drawn again on opening).
#[derive(Serialize, Deserialize, Clone)]
pub struct PlacedInfo {
    pub source: crate::brush_texture::Source,
    colour: [f32; 3],
    material: [f32; 3],
    channels: [bool; 4],
    hardness: f32,
    fill_opacity: f32,
    projection: crate::brush_texture::Projection,
    tile: f32,
    rotation: f32,
    /// Laid in hexagons to hide its repeats (older projects: no).
    #[serde(default)]
    break_up: bool,
    base_tile: f32,
    scale: f32,
    turn: f32,
    offset: [f32; 2],
    view_proj: [f32; 16],
    eye: [f32; 3],
    size: [u32; 2],
    along: Option<[f32; 3]>,
    flat: bool,
    /// What else the fill laid: glow, alpha, coat, sheen, subsurface, anisotropy, transmission
    /// (older projects: none).
    #[serde(default)]
    effects: [Option<f32>; 7],
}

impl PlacedInfo {
    fn of(p: &crate::texset::Placement) -> Option<Self> {
        let t = p.paint.texture?;
        Some(PlacedInfo {
            source: p.source.clone(),
            colour: p.paint.colour,
            material: p.paint.material,
            channels: p.paint.channels,
            hardness: p.paint.hardness,
            fill_opacity: p.paint.fill_opacity,
            projection: t.projection,
            tile: t.tile,
            rotation: t.rotation,
            break_up: t.break_up,
            base_tile: p.base_tile,
            scale: p.scale,
            turn: p.turn,
            offset: p.offset,
            view_proj: p.view.view_proj.to_cols_array(),
            eye: p.view.eye.to_array(),
            size: p.view.size,
            along: p.view.along.map(|a| a.to_array()),
            flat: p.view.flat,
            effects: [p.paint.glow, p.paint.alpha, p.paint.coat, p.paint.sheen, p.paint.subsurface, p.paint.aniso, p.paint.transmission],
        })
    }

    /// The placement again, with `texture` drawn from its source.
    pub fn placement(&self, texture: crate::brush_texture::GpuTexture) -> crate::texset::Placement {
        use crate::brush::{Mode, Paint, TexturePaint, View};
        crate::texset::Placement {
            source: self.source.clone(),
            texture,
            paint: Paint {
                mode: Mode::Fill,
                colour: self.colour,
                material: self.material,
                channels: self.channels,
                glow: self.effects[0],
                alpha: self.effects[1],
                coat: self.effects[2],
                sheen: self.effects[3],
                subsurface: self.effects[4],
                aniso: self.effects[5],
                transmission: self.effects[6],
                hardness: self.hardness,
                fill_opacity: self.fill_opacity,
                texture: Some(TexturePaint { projection: self.projection, tile: self.tile, rotation: self.rotation, offset: [0.0; 2], break_up: self.break_up }),
                stamped: false,
                grain: None,
                decal: false,
                square: false,
                source: None,
                smear: false,
                blur: None,
                gradient: None,
                mirror: None,
            },
            view: View {
                view_proj: glam::Mat4::from_cols_array(&self.view_proj),
                eye: glam::Vec3::from(self.eye),
                size: self.size,
                along: self.along.map(glam::Vec3::from),
                flat: self.flat,
            },
            base_tile: self.base_tile,
            scale: self.scale,
            turn: self.turn,
            offset: self.offset,
            origin: [0.0; 2],
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FillInfo {
    /// sRGB.
    colour: [u8; 4],
    rough: f32,
    metal: f32,
    height: f32,
    /// Colour, roughness, metalness, height.
    channels: [bool; 4],
}

/// The app's state that isn't the model or its layers. Every field has a default, so a file
/// from an older Umber (or one edited by hand) still opens.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Settings {
    pub camera: Option<CameraInfo>,
    /// The brush panel's settings, as the app serialises them.
    pub brush: serde_json::Value,
    /// What each material was last painted with (see the app's `MaterialLook`), newest first.
    pub material_looks: Option<serde_json::Value>,
    pub primary: Option<[u8; 4]>,
    pub secondary: Option<[u8; 4]>,
    pub active_set: usize,
    pub view_mode: String,
    pub light_yaw: Option<f32>,
    pub light_preset: Option<crate::renderer::LightPreset>,
    /// An HDR panorama lighting the model, and how it's used.
    pub env_path: Option<PathBuf>,
    pub env_on: Option<bool>,
    pub env_blur: Option<f32>,
    pub env_background: Option<bool>,
    pub shadow: Option<f32>,
    /// It had mesh bakes: they're baked again on opening (in about a second) rather than saved.
    pub baked: Option<bool>,
    /// The high-poly model the bakes came from, and how far its rays reached (a share of the
    /// model's size).
    #[serde(default)]
    pub high_poly: Option<PathBuf>,
    #[serde(default)]
    pub high_reach: Option<f32>,
    /// How its rays were cast (names matched, averaged normals, rays a texel), and the cage
    /// they started from.
    #[serde(default)]
    pub high_rays: Option<crate::highpoly::Rays>,
    #[serde(default)]
    pub high_cage: Option<PathBuf>,
    /// Edges marked as seams, by their ends.
    pub seams: Vec<[[f32; 3]; 2]>,
    /// Triangles whose UV islands are pinned, so repacking leaves them be.
    #[serde(default)]
    pub pinned: Vec<usize>,
    /// Vertices of the UV points pinned, so Relax and Unfold leave them be.
    #[serde(default)]
    pub pinned_points: Vec<u32>,
    /// The material graph being built.
    pub graph: Option<crate::graph::Graph>,
    pub exposure: Option<f32>,
    /// Parts and materials hidden from the view (see [`crate::parts`]); the export has them all.
    #[serde(default)]
    pub hidden_parts: Vec<usize>,
    #[serde(default)]
    pub hidden_materials: Vec<usize>,
    /// The file the model was first opened from.
    pub model_path: Option<PathBuf>,
    pub export_dir: Option<PathBuf>,
    pub export_size: Option<u32>,
    /// Materials with an export size of their own, by name.
    #[serde(default)]
    pub export_sizes: Vec<(String, u32)>,
    /// Texture maps on their own: where they went, how they're packed and named.
    pub maps_dir: Option<PathBuf>,
    pub maps_preset: Option<crate::maps::Preset>,
    /// A preset of the user's own that packs the maps, whole, so the project opens with it anywhere.
    #[serde(default)]
    pub maps_custom: Option<crate::maps::CustomPreset>,
    pub maps_format: Option<crate::maps::Format>,
    /// 16-bit height and normal maps, and the baked mesh maps too, in both exports.
    #[serde(default)]
    pub export_options: Option<crate::export::ExportOptions>,
    pub maps_template: Option<String>,
    /// Only in a recovery file: the project it is unsaved work on, if it was ever saved.
    pub project_path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct CameraInfo {
    pub target: [f32; 3],
    pub distance: f32,
    /// Its yaw and pitch, for files from before free turning (and for reading by eye).
    pub yaw: f32,
    pub pitch: f32,
    /// The camera's whole turn as a quaternion (x, y, z, w), which can include a roll.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rot: Option<[f32; 4]>,
}

// ---------------------------------------------------------------- saving

/// What goes into each texture's file.
#[derive(Clone, Copy)]
enum Encoding {
    /// RGBA8 as an RGBA PNG.
    Rgba8Png,
    /// RGBA8 as a greyscale PNG of its red channel.
    RedPng,
    /// Half floats as they are, deflated.
    Raw,
}

/// A texture copied into a buffer the worker can map. Taken all at once, so the file is the
/// work as it was when saved even if painting carries on; each is let go once it's written.
struct Readback {
    file: String,
    encoding: Encoding,
    /// Left out of the file when it holds nothing but zeros, which is how it loads when absent.
    optional: bool,
    /// The texture in bands of rows, each in its own buffer, with the rows in it.
    bands: Vec<(wgpu::Buffer, u32)>,
    size: u32,
    bpp: u32,
    padded_row: u32,
}

/// A texture's padded row length, and the rows of it a staging band holds: bands are about
/// 8 MB, so making one never holds the GPU up for more than a moment.
fn band_rows(size: u32, bpp: u32) -> (u32, u32) {
    let padded_row = (size * bpp).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    (padded_row, ((8 << 20) / padded_row).clamp(1, size))
}

/// The sizes of a texture's bands, in bytes.
fn band_sizes(size: u32, bpp: u32) -> impl Iterator<Item = u64> {
    let (padded_row, rows) = band_rows(size, bpp);
    (0..size).step_by(rows as usize).map(move |y| padded_row as u64 * rows.min(size - y) as u64)
}

/// Every texture a save reads, in order, with its bytes a texel, file and encoding.
/// Whether a layer is saved as its settings alone: a fill nothing has needed the pixels of,
/// whose texture can be drawn again from what it was filled with (not a file, which may be gone).
fn saves_lazily(layer: &Layer) -> bool {
    layer.lazy_placement().is_some_and(|p| !matches!(p.source, crate::brush_texture::Source::File(_)) && PlacedInfo::of(p).is_some())
}

fn saved_textures(sets: &[TextureSet]) -> Vec<(wgpu::Texture, u32, String, Encoding)> {
    let mut out = Vec::new();
    for (s, set) in sets.iter().enumerate() {
        for (l, layer) in set.layers.iter().enumerate() {
            let dir = format!("sets/{s}/{l}");
            if !saves_lazily(layer)
                && let Some(px) = layer.pixels()
            {
                let names = ["colour.png", "material.rgba16f", "coverage.png", "alpha.png", "effects.png", "anisotropy.png", "transmission.png"];
                for ((tex, bpp), name) in px.textures().into_iter().zip(names) {
                    let encoding = if bpp == 8 { Encoding::Raw } else { Encoding::Rgba8Png };
                    out.push((tex.clone(), bpp, format!("{dir}/{name}"), encoding));
                }
            }
            if let Some(live) = layer.raster().and_then(|p| p.live()) {
                out.push((live.texture.clone(), 1, format!("{dir}/live.png"), Encoding::RedPng));
            }
            if let Some(mask) = &layer.mask {
                out.push((mask.texture.clone(), 1, format!("{dir}/mask.png"), Encoding::RedPng));
            }
        }
    }
    out
}

/// Buffers a save copies its textures into. Making them takes about 0.1 ms a megabyte (a
/// second or so for a big 4K project), so they're made on a worker with [`staging`] and passed
/// to [`Snapshot::take`].
pub struct Staging(Vec<wgpu::Buffer>);

/// The sizes of the buffers a save of `sets` needs.
pub fn staging_sizes(sets: &[TextureSet]) -> Vec<u64> {
    saved_textures(sets).iter().flat_map(|(tex, bpp, ..)| band_sizes(tex.width(), *bpp)).collect()
}

/// Make them, a band at a time, with a pause between each so the frame being drawn gets the
/// GPU's queue in between.
pub fn staging(device: &wgpu::Device, sizes: &[u64]) -> Staging {
    Staging(
        sizes
            .iter()
            .map(|&size| {
                let b = new_staging(device, size);
                std::thread::sleep(std::time::Duration::from_millis(1));
                b
            })
            .collect(),
    )
}

fn new_staging(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("project save"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}

impl Readback {
    /// Buffers for `tex`, a band of rows each (from `staging` where one fits, or new), and the
    /// copy into them, to make soon (see [`crate::texset::defer_copies`]).
    fn start(device: &wgpu::Device, staging: &mut Vec<wgpu::Buffer>, tex: &wgpu::Texture, bpp: u32, file: String, encoding: Encoding) -> (Self, crate::texset::DeferredCopy) {
        let size = tex.width();
        let (padded_row, rows) = band_rows(size, bpp);
        let bands = (0..size)
            .step_by(rows as usize)
            .map(|y| {
                let n = rows.min(size - y);
                let bytes = padded_row as u64 * n as u64;
                let buffer = match staging.iter().position(|b| b.size() == bytes) {
                    Some(i) => staging.swap_remove(i),
                    None => new_staging(device, bytes),
                };
                (buffer, n)
            })
            .collect::<Vec<_>>();
        let copy = {
            let (texture, bands) = (tex.clone(), bands.clone());
            crate::texset::DeferredCopy {
                texture: tex.clone(),
                bytes: padded_row as u64 * size as u64,
                encode: Box::new(move |enc: &mut wgpu::CommandEncoder| {
                    let mut y = 0;
                    for (buffer, n) in &bands {
                        enc.copy_texture_to_buffer(
                            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d { x: 0, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                            wgpu::TexelCopyBufferInfo { buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded_row), rows_per_image: Some(*n) } },
                            wgpu::Extent3d { width: size, height: *n, depth_or_array_layers: 1 },
                        );
                        y += n;
                    }
                }),
            }
        };
        let optional = file.ends_with("/alpha.png") || file.ends_with("/effects.png") || file.ends_with("/anisotropy.png") || file.ends_with("/transmission.png");
        (Self { file, encoding, optional, bands, size, bpp, padded_row }, copy)
    }

    /// Wait for the copy and put its tightly packed rows in `out`, then let the buffers go.
    fn read(&self, device: &wgpu::Device, out: &mut Vec<u8>) -> Result<()> {
        let (send, recv) = std::sync::mpsc::channel();
        for (buffer, _) in &self.bands {
            let send = send.clone();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = send.send(r);
            });
        }
        device.poll(wgpu::PollType::wait_indefinitely()).context("waiting for the GPU")?;
        for _ in &self.bands {
            recv.recv().context("GPU readback dropped")?.context("reading a texture back")?;
        }
        let row = (self.size * self.bpp) as usize;
        out.clear();
        out.reserve(row * self.size as usize);
        for (buffer, rows) in &self.bands {
            {
                let mapped = buffer.slice(..).get_mapped_range().context("reading a texture back")?;
                for y in 0..*rows as usize {
                    let start = y * self.padded_row as usize;
                    out.extend_from_slice(&mapped[start..start + row]);
                }
            }
            buffer.unmap();
            buffer.destroy();
        }
        Ok(())
    }
}

/// A map ready for the zip.
enum Encoded {
    /// Left out: an optional map with nothing in it. The buffer, unused.
    Nothing(Vec<u8>),
    /// Compressed already (a PNG), stored as it is.
    Stored(Vec<u8>),
    /// A zip of one entry, deflated on the worker, copied across without compressing again.
    Zipped(Vec<u8>),
}

impl Readback {
    /// Read the map back into `data` and encode it into `out`, both buffers kept from the
    /// map before: a fresh 64-128 MB buffer a map is mapped, faulted in and unmapped each
    /// time, and every one of those takes the process's memory lock, which the driver on the
    /// UI thread waits on (17-20 ms frames while saving, before).
    fn encode(&self, device: &wgpu::Device, data: &mut Vec<u8>, mut out: Vec<u8>) -> Result<Encoded> {
        self.read(device, data)?;
        if self.optional && data.iter().all(|&b| b == 0) {
            return Ok(Encoded::Nothing(out));
        }
        out.clear();
        match self.encoding {
            Encoding::Rgba8Png => png(&mut out, data, self.size, image::ExtendedColorType::Rgba8)?,
            Encoding::RedPng => {
                if self.bpp == 4 {
                    // The red of each texel, packed in place.
                    let n = data.len() / 4;
                    for i in 0..n {
                        data[i] = data[i * 4];
                    }
                    data.truncate(n);
                }
                png(&mut out, data, self.size, image::ExtendedColorType::L8)?;
            }
            Encoding::Raw => {
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .compression_level(Some(1))
                    .large_file(data.len() as u64 >= u32::MAX as u64);
                let mut one = zip::ZipWriter::new(std::io::Cursor::new(out));
                one.start_file(self.file.as_str(), options)?;
                one.write_all(data)?;
                return Ok(Encoded::Zipped(one.finish()?.into_inner()));
            }
        }
        Ok(Encoded::Stored(out))
    }
}

/// Everything a save needs, taken from the app on the main thread. Send it to a worker and
/// call [`Snapshot::write`] there.
pub struct Snapshot {
    device: wgpu::Device,
    manifest: Manifest,
    mesh: Vec<u8>,
    source: Option<Arc<crate::gltf_keep::ModelSource>>,
    /// The font files the text uses, each once, by hash.
    fonts: Vec<(String, Arc<Vec<u8>>)>,
    textures: Vec<Readback>,
    /// The normal and occlusion maps models came with, by set: written as PNGs, which is slow
    /// enough to leave to the worker.
    imported: Vec<(usize, Arc<crate::texset::ImportedBytes>)>,
}

impl Snapshot {
    /// Copy every layer texture into staging buffers (on the GPU, so this returns at once).
    /// The work as it is now: everything but the textures at once, and the textures copied
    /// into `staging` made earlier for them (see [`staging`]), or new buffers for any it
    /// hasn't got. The copies are made a few a frame by [`crate::texset::copy_deferred`], or
    /// before anything changes them; hand the snapshot to [`save_in_background`] once they're
    /// all made.
    pub fn take(device: &wgpu::Device, queue: &wgpu::Queue, mesh: &Mesh, sets: &[TextureSet], settings: Settings, staging: Option<Staging>) -> Snapshot {
        // Another save's copies still waiting: made now, before these.
        crate::texset::copy_deferred(device, queue, u64::MAX);
        let mut staging = staging.map(|s| s.0).unwrap_or_default();
        let (textures, copies): (Vec<Readback>, Vec<_>) = saved_textures(sets).into_iter().map(|(tex, bpp, file, encoding)| Readback::start(device, &mut staging, &tex, bpp, file, encoding)).unzip();
        crate::texset::defer_copies(copies);
        let set_infos = sets
            .iter()
            .map(|set| SetInfo { name: set.name.clone(), joined: set.joined, size: Some(set.size), selected: set.selected, glass: set.glass, layers: set.layers.iter().map(layer_info).collect() })
            .collect();

        let mut bytes = Vec::with_capacity(mesh.vertices.len() * size_of::<Vertex>() + mesh.indices.len() * 4);
        bytes.extend_from_slice(bytemuck::cast_slice(&mesh.vertices));
        bytes.extend_from_slice(bytemuck::cast_slice(&mesh.indices));
        let mut manifest = Manifest {
            format: FORMAT,
            written_by: format!("Umber {}", env!("CARGO_PKG_VERSION")),
            size: size(),
            mesh: MeshInfo {
                name: mesh.name.clone(),
                has_uvs: mesh.has_uvs,
                vertices: mesh.vertices.len(),
                indices: mesh.indices.len(),
                submeshes: mesh
                    .submeshes
                    .iter()
                    .map(|s| SubmeshInfo { material: s.material, index_start: s.index_start, index_count: s.index_count })
                    .collect(),
                materials: mesh
                    .materials
                    .iter()
                    .map(|m| MaterialInfo { name: m.name.clone(), base_color: m.base_color, roughness: m.roughness, metallic: m.metallic })
                    .collect(),
                parts: mesh.parts.iter().map(|p| SubmeshInfoNamed { name: p.name.clone(), parents: p.parents.clone(), index_start: p.index_start, index_count: p.index_count }).collect(),
            },
            sets: set_infos,
            fonts: Vec::new(),
            settings,
        };
        let (kept, fonts) = crate::fonts::keep(&font_paths(sets, &manifest.settings));
        manifest.fonts = kept.into_iter().map(|k| FontInfo { path: k.path, hash: k.hash }).collect();
        let imported = sets.iter().enumerate().filter_map(|(s, set)| set.imported.as_ref().map(|i| (s, Arc::new(i.snapshot())))).collect();
        Snapshot { device: device.clone(), manifest, mesh: bytes, source: mesh.source.clone(), fonts, textures, imported }
    }

    /// Steps [`Snapshot::write`] counts through: one per texture, plus the mesh and the rename.
    pub fn steps(&self) -> u32 {
        self.textures.len() as u32 + 2
    }

    /// Compress and write the file. Slow: run it on a worker. `done` counts steps.
    pub fn write(self, path: &Path, done: &AtomicU32) -> Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("couldn't make {}", dir.display()))?;
        }
        let tmp = temp_path(path);
        let result = self.write_to(&tmp, done);
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return result;
        }
        std::fs::rename(&tmp, path).with_context(|| format!("couldn't write {}", path.display()))?;
        done.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn write_to(self, tmp: &Path, done: &AtomicU32) -> Result<()> {
        use zip::write::SimpleFileOptions;
        let file = File::create(tmp).with_context(|| format!("couldn't write {}", tmp.display()))?;
        let mut zip = zip::ZipWriter::new(BufWriter::new(file));
        // PNGs are compressed already; everything else is deflated, quickly.
        let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(1));

        zip.start_file(MANIFEST, deflated)?;
        serde_json::to_writer_pretty(&mut zip, &self.manifest)?;
        zip.start_file(MESH, deflated)?;
        zip.write_all(&self.mesh)?;
        if let Some(source) = &self.source {
            zip.start_file(SOURCE, deflated)?;
            zip.write_all(&source.to_glb())?;
        }
        for (hash, bytes) in &self.fonts {
            zip.start_file(format!("{FONTS}/{hash}"), deflated)?;
            zip.write_all(bytes)?;
        }
        done.fetch_add(1, Ordering::Relaxed);
        for (s, maps) in &self.imported {
            if let Some(ao) = &maps.ao {
                zip.start_file(format!("sets/{s}/{IMPORTED_AO}"), stored)?;
                png(&mut zip, ao, maps.size, image::ExtendedColorType::L8)?;
            }
            if let Some(normal) = &maps.normal {
                zip.start_file(format!("sets/{s}/{IMPORTED_NORMAL}"), stored)?;
                png(&mut zip, normal, maps.size, image::ExtendedColorType::Rgba8)?;
            }
        }

        // Several maps at once, read back and encoded by a few workers that keep their buffers
        // from one map to the next, then written in order. A pool of output buffers keeps how
        // much is held in memory bounded: a worker takes one before it takes a map.
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
        let textures = &self.textures;
        let device = &self.device;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (pool_send, pool) = std::sync::mpsc::channel::<Vec<u8>>();
        let pool = std::sync::Mutex::new(pool);
        let spent = std::sync::Mutex::new(Vec::new());
        let written = std::thread::scope(|scope| -> Result<()> {
            // Dropped when the writer stops, which lets the workers go.
            let pool_send = pool_send;
            for _ in 0..workers + 2 {
                let _ = pool_send.send(Vec::new());
            }
            let (results_send, results) = std::sync::mpsc::channel::<(usize, Result<Encoded>)>();
            for _ in 0..workers {
                let (pool, next, spent, results_send) = (&pool, &next, &spent, results_send.clone());
                scope.spawn(move || {
                    let mut data = Vec::new();
                    loop {
                        // Gone once the writer stops, early on an error or at the end.
                        let Ok(out) = pool.lock().map_err(|_| ()).and_then(|p| p.recv().map_err(|_| ())) else { break };
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(t) = textures.get(i) else {
                            spent.lock().map(|mut s| s.push(out)).ok();
                            break;
                        };
                        if results_send.send((i, t.encode(device, &mut data, out))).is_err() {
                            break;
                        }
                    }
                    spent.lock().map(|mut s| s.push(data)).ok();
                });
            }
            drop(results_send);
            let mut waiting = std::collections::BTreeMap::new();
            for want in 0..textures.len() {
                let encoded = loop {
                    if let Some(e) = waiting.remove(&want) {
                        break e;
                    }
                    let (i, e) = results.recv().map_err(|_| anyhow::anyhow!("encoding a map failed"))?;
                    waiting.insert(i, e);
                };
                let t = &textures[want];
                let buffer = match encoded? {
                    Encoded::Nothing(bytes) => bytes,
                    Encoded::Stored(bytes) => {
                        zip.start_file(t.file.as_str(), stored)?;
                        zip.write_all(&bytes)?;
                        bytes
                    }
                    Encoded::Zipped(bytes) => {
                        let mut one = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
                        zip.raw_copy_file(one.by_index_raw(0)?)?;
                        one.into_inner().into_inner()
                    }
                };
                let _ = pool_send.send(buffer);
                done.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        });
        // The buffers, a gigabyte or two, handed back to the system one at a time: all at
        // once holds the UI thread up for 40 ms.
        let mut spare = spent.into_inner().unwrap_or_default();
        spare.extend(pool.into_inner().map(|p| p.try_iter().collect::<Vec<_>>()).unwrap_or_default());
        std::thread::spawn(move || {
            for buffer in spare {
                drop(buffer);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        });
        written?;
        zip.finish()?.flush()?;
        Ok(())
    }
}

fn png(out: &mut impl Write, data: &[u8], size: u32, colour: image::ExtendedColorType) -> Result<()> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    PngEncoder::new_with_quality(out, CompressionType::Fast, FilterType::Adaptive).write_image(data, size, size, colour)?;
    Ok(())
}

/// Beside the target, so the rename stays on one filesystem.
fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// The font files the text on any layer, and the brush's text, is set in.
fn font_paths(sets: &[TextureSet], settings: &Settings) -> std::collections::BTreeSet<PathBuf> {
    let mut paths = std::collections::BTreeSet::new();
    for layer in sets.iter().flat_map(|s| &s.layers) {
        let decals = layer.decal.iter().chain(layer.path.iter().filter_map(|p| p.decal.as_ref()));
        paths.extend(decals.filter_map(|d| d.source.font_path()).map(Path::to_owned));
    }
    // The brush settings are the app's own, so the font is found by its name in them.
    fn walk(v: &serde_json::Value, out: &mut std::collections::BTreeSet<PathBuf>) {
        match v {
            serde_json::Value::Object(o) => {
                if let Some(path) = o.get("font").and_then(|f| f.get("File")).and_then(|p| p.as_str()) {
                    out.insert(PathBuf::from(path));
                }
                o.values().for_each(|v| walk(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    walk(&settings.brush, &mut paths);
    paths
}

fn layer_info(layer: &Layer) -> LayerInfo {
    let fill = match &layer.kind {
        LayerKind::Paint | LayerKind::Folder | LayerKind::Filter(_) => None,
        LayerKind::Fill(f) => Some(FillInfo {
            colour: f.colour.to_array(),
            rough: f.rough,
            metal: f.metal,
            height: f.height,
            channels: [f.channels.colour, f.channels.rough, f.channels.metal, f.channels.height],
        }),
    };
    LayerInfo {
        name: layer.name.clone(),
        fill,
        blend: format!("{:?}", layer.blend),
        opacity: layer.opacity,
        visible: layer.visible,
        swatch: layer.swatch.map(|c| [c.r(), c.g(), c.b()]),
        has_mask: layer.mask.is_some(),
        mask_invert: layer.mask_invert,
        follows: layer.follows,
        smart: layer.smart.as_ref().map(|s| s.recipe),
        adjust: layer.adjust,
        placed: layer.placed.as_ref().and_then(PlacedInfo::of),
        folder: layer.is_folder(),
        collapsed: layer.collapsed,
        in_folder: layer.in_folder,
        blends_alone: layer.blends_alone,
        alpha_lock: layer.alpha_lock,
        decal: layer.decal.clone().filter(|d| d.keeps()),
        path: layer.path.clone().filter(|p| p.keeps()),
        over_text: layer.over_text,
        filter: layer.filter_settings().copied(),
        live: layer.raster().and_then(|p| p.live()).map_or_else(Vec::new, |l| l.table.borrow().iter().map(StrokedInfo::of).collect()),
        lazy: saves_lazily(layer),
    }
}

/// Start a save on a worker. The returned counter goes up to `steps` as it writes.
pub fn save_in_background(snapshot: Snapshot, path: PathBuf) -> (Arc<AtomicU32>, u32, std::sync::mpsc::Receiver<Result<()>>) {
    let done = Arc::new(AtomicU32::new(0));
    let steps = snapshot.steps();
    let (send, recv) = std::sync::mpsc::channel();
    let counter = done.clone();
    std::thread::spawn(move || {
        let _ = send.send(snapshot.write(&path, &counter));
    });
    (done, steps, recv)
}

// ---------------------------------------------------------------- opening

/// A project file read into memory, before any of it is on the GPU.
pub struct Loaded {
    pub mesh: Mesh,
    pub settings: Settings,
    sets: Vec<LoadedSet>,
    /// The texture size it was made at, for the caller to set before [`Loaded::into_sets`].
    pub size: u32,
}

struct LoadedSet {
    name: String,
    joined: bool,
    size: u32,
    selected: usize,
    glass: crate::texset::Glass,
    layers: Vec<LoadedLayer>,
    /// Imported occlusion (a byte a texel) and normal map (RGBA8).
    imported: (Option<Vec<u8>>, Option<Vec<u8>>),
}

struct LoadedLayer {
    info: LayerInfo,
    /// Colour, material, coverage, alpha, effects, anisotropy, transmission.
    pixels: Option<[Vec<u8>; 7]>,
    /// RGBA8, the mask in red.
    mask: Option<Vec<u8>>,
    /// Which live material each texel shows, a byte each.
    live: Option<Vec<u8>>,
}

pub fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Read and decode a project file. Pure CPU work, so it can run on another thread;
/// [`Loaded::into_sets`] puts it on the GPU, and the caller sets the texture size to
/// [`Loaded::size`] first. The layers are read and decoded side by side, a zip reader each,
/// and `progress` counts up to 1000 as they finish.
pub fn read(path: &Path, progress: &AtomicU32) -> Result<Loaded> {
    let open = || -> Result<zip::ZipArchive<BufReader<File>>> {
        let file = File::open(path).with_context(|| format!("couldn't open {}", path.display()))?;
        zip::ZipArchive::new(BufReader::new(file)).with_context(|| format!("{} isn't an Umber project", display_name(path)))
    };
    let mut zip = open()?;
    let manifest: Manifest = {
        let entry = zip.by_name(MANIFEST).with_context(|| format!("{} isn't an Umber project", display_name(path)))?;
        serde_json::from_reader(entry).context("project.json is damaged")?
    };
    if manifest.format > FORMAT {
        bail!("{} was saved by a newer Umber; update Umber to open it", display_name(path));
    }
    ensure!(crate::texset::SIZES.contains(&manifest.size), "{} uses {}px textures, which this Umber doesn't know", display_name(path), manifest.size);

    let m = &manifest.mesh;
    let bytes = entry_bytes(&mut zip, MESH)?;
    let vsize = m.vertices * size_of::<Vertex>();
    ensure!(bytes.len() == vsize + m.indices * 4, "the model in {} is damaged", display_name(path));
    let vertices: Vec<Vertex> = bytemuck::pod_collect_to_vec(&bytes[..vsize]);
    let indices: Vec<u32> = bytemuck::pod_collect_to_vec(&bytes[vsize..]);
    ensure!(indices.iter().all(|&i| (i as usize) < vertices.len()), "the model in {} is damaged", display_name(path));
    let mesh = Mesh {
        name: m.name.clone(),
        vertices,
        indices,
        submeshes: m
            .submeshes
            .iter()
            .map(|s| Submesh { material: s.material, index_start: s.index_start, index_count: s.index_count })
            .collect(),
        has_uvs: m.has_uvs,
        materials: m
            .materials
            .iter()
            .map(|mi| Material { base_color: mi.base_color, roughness: mi.roughness, metallic: mi.metallic, ..Material::named(mi.name.clone()) })
            .collect(),
        parts: m.parts.iter().map(|p| crate::mesh::Part { name: p.name.clone(), parents: p.parents.clone(), index_start: p.index_start, index_count: p.index_count }).collect(),
        // A model whose file can't be read again just exports as one static mesh.
        source: entry_bytes(&mut zip, SOURCE).ok().and_then(|b| crate::gltf_keep::ModelSource::from_glb(&b).ok()).map(Arc::new),
    };
    ensure!(manifest.sets.len() == mesh.materials.len(), "{} has a texture set missing", display_name(path));
    // The fonts the text was set in, which stand in for the files they came from.
    let fonts = manifest.fonts.iter().filter_map(|f| Some((crate::fonts::Kept { path: f.path.clone(), hash: f.hash.clone() }, entry_bytes(&mut zip, &format!("{FONTS}/{}", f.hash)).ok()?))).collect();
    crate::fonts::restore(fonts);

    // Every layer, as (set, layer, its size), for the workers to share out.
    let mut jobs = Vec::new();
    for (s, set) in manifest.sets.iter().enumerate() {
        let set_size = set.size.unwrap_or(manifest.size);
        ensure!(crate::texset::SIZES.contains(&set_size), "{} uses {}px textures, which this Umber doesn't know", display_name(path), set_size);
        jobs.extend((0..set.layers.len()).map(|l| (s, l, set_size)));
    }
    let total = jobs.len().max(1) as u32;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let finished = AtomicU32::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(jobs.len()).max(1);
    let sets_info = &manifest.sets;
    type Decoded = (usize, usize, Option<[Vec<u8>; 7]>, Option<Vec<u8>>, Option<Vec<u8>>);
    let decoded: Vec<Result<Vec<Decoded>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| -> Result<Vec<Decoded>> {
                    let mut zip = open()?;
                    let mut out = Vec::new();
                    while let Some(&(s, l, size)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let (pixels, mask, live) = read_layer(&mut zip, path, s, l, &sets_info[s].layers[l], size)?;
                        out.push((s, l, pixels, mask, live));
                        let n = finished.fetch_add(1, Ordering::Relaxed) + 1;
                        progress.store(n * 1000 / total, Ordering::Relaxed);
                    }
                    Ok(out)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| bail!("reading {} went wrong", display_name(path)))).collect()
    });
    #[allow(clippy::type_complexity)]
    let mut pixels: std::collections::HashMap<(usize, usize), (Option<[Vec<u8>; 7]>, Option<Vec<u8>>, Option<Vec<u8>>)> = std::collections::HashMap::new();
    for part in decoded {
        for (s, l, p, mask, live) in part? {
            pixels.insert((s, l), (p, mask, live));
        }
    }

    let mut sets = Vec::new();
    for (s, set) in manifest.sets.into_iter().enumerate() {
        let set_size = set.size.unwrap_or(manifest.size);
        let layers = set
            .layers
            .into_iter()
            .enumerate()
            .map(|(l, info)| {
                let (pixels, mask, live) = pixels.remove(&(s, l)).unwrap_or((None, None, None));
                LoadedLayer { info, pixels, mask, live }
            })
            .collect();
        let ao = png_entry(&mut zip, &format!("sets/{s}/{IMPORTED_AO}"), true, set_size).ok().map(|px| px.chunks_exact(4).map(|p| p[0]).collect());
        let normal = png_entry(&mut zip, &format!("sets/{s}/{IMPORTED_NORMAL}"), false, set_size).ok();
        sets.push(LoadedSet { name: set.name, joined: set.joined, size: set_size, selected: set.selected, glass: set.glass, layers, imported: (ao, normal) });
    }
    progress.store(1000, Ordering::Relaxed);
    Ok(Loaded { mesh, settings: manifest.settings, sets, size: manifest.size })
}

/// One layer's maps and mask, decoded.
#[allow(clippy::type_complexity)]
fn read_layer<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    path: &Path,
    s: usize,
    l: usize,
    info: &LayerInfo,
    size: u32,
) -> Result<(Option<[Vec<u8>; 7]>, Option<Vec<u8>>, Option<Vec<u8>>)> {
    let dir = format!("sets/{s}/{l}");
    let texels = (size * size) as usize;
    let pixels = if info.fill.is_none() && !info.folder && info.filter.is_none() && !info.lazy {
        let colour = png_entry(zip, &format!("{dir}/colour.png"), false, size)?;
        let material = entry_bytes(zip, &format!("{dir}/material.rgba16f"))?;
        let coverage = png_entry(zip, &format!("{dir}/coverage.png"), false, size)?;
        ensure!(material.len() == texels * 8, "layer {} in {} is damaged", info.name, display_name(path));
        // Alpha, effects and anisotropy came later, and are left out when nothing is painted
        // in them: none there is none painted. One that's all clear comes back empty, which
        // the upload skips, so the UI thread never looks through it.
        let mut optional = |name: &str| -> Result<Vec<u8>> {
            let entry = format!("{dir}/{name}.png");
            if zip.by_name(&entry).is_err() {
                return Ok(Vec::new());
            }
            let px = png_entry(zip, &entry, false, size)?;
            Ok(if px.iter().all(|&b| b == 0) { Vec::new() } else { px })
        };
        let alpha = optional("alpha")?;
        let effects = optional("effects")?;
        let aniso = optional("anisotropy")?;
        let trans = optional("transmission")?;
        Some([colour, material, coverage, alpha, effects, aniso, trans])
    } else {
        None
    };
    let mask = if info.has_mask { Some(png_entry(zip, &format!("{dir}/mask.png"), true, size)?) } else { None };
    // Live materials are only shown sharper, so a project without them, or with them
    // damaged, opens with its strokes drawn as their texels.
    let live = match (&pixels, info.live.is_empty()) {
        (Some(_), false) => png_entry(zip, &format!("{dir}/live.png"), true, size).ok().map(|px| px.chunks_exact(4).map(|p| p[0]).collect()),
        _ => None,
    };
    Ok((pixels, mask, live))
}

/// A read project going onto the GPU a map at a time, so no one frame stalls on all of it
/// (a 4K project with 8 paint layers is about 2 GB of writes).
pub struct Uploading {
    loaded: Loaded,
    /// Paint layers made so far, by (set, layer).
    made: std::collections::HashMap<(usize, usize), PaintPixels>,
    /// Masks made so far, by (set, layer), once every paint layer's maps are in.
    masks: std::collections::HashMap<(usize, usize), Mask>,
    /// The next (set, layer, map) to write, and the row of it to go on from.
    next: (usize, usize, usize),
    row: u32,
    /// How much of a map to write at once.
    band_bytes: u32,
    /// The next (set, layer) whose mask to write.
    next_mask: (usize, usize),
    writes: (usize, usize),
}

impl Uploading {
    /// Write maps until `budget` has gone (always at least one). True once all are in.
    pub fn step(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, budget: std::time::Duration) -> bool {
        let started = std::time::Instant::now();
        loop {
            let (s, l, i) = self.next;
            let Some(set) = self.loaded.sets.get_mut(s) else { break };
            let Some(layer) = set.layers.get_mut(l) else {
                self.next = (s + 1, 0, 0);
                continue;
            };
            let Some(maps) = layer.pixels.as_mut() else {
                self.next = (s, l + 1, 0);
                continue;
            };
            let size = set.size;
            let pixels = self.made.entry((s, l)).or_insert_with(|| {
                let p = PaintPixels::new(device, size);
                if maps[3..].iter().any(|m| !m.is_empty()) {
                    p.ensure_extras(device);
                }
                p
            });
            if i >= pixels.textures().len() {
                layer.pixels = None;
                self.next = (s, l + 1, 0);
                continue;
            }
            // A band of rows at a time, about 16 MB: a 4K map in one write is 64 to 128 MB,
            // which holds a frame up for 10 to 20 ms.
            if !maps[i].is_empty() {
                let bpp = pixels.map_bpp(i).unwrap_or(4);
                let band = (self.band_bytes / (size * bpp)).max(1);
                let rows = self.row..(self.row + band).min(size);
                pixels.write_map_rows(queue, i, &maps[i], rows.clone());
                if rows.end < size {
                    self.row = rows.end;
                    if started.elapsed() >= budget {
                        return false;
                    }
                    continue;
                }
                // Let go of, so its memory goes as soon as it's written.
                maps[i] = Vec::new();
                // Transmission came with the layer: the view draws what's behind it.
                if i == 6
                    && let Some(x) = pixels.extras()
                {
                    x.trans_used.set(true);
                }
            }
            self.row = 0;
            self.writes.0 += 1;
            self.next = (s, l, i + 1);
            if started.elapsed() >= budget {
                return false;
            }
        }
        // Then the masks: a 4K one is about 10 ms to write.
        loop {
            let (s, l) = self.next_mask;
            let Some(set) = self.loaded.sets.get_mut(s) else { return true };
            let Some(layer) = set.layers.get_mut(l) else {
                self.next_mask = (s + 1, 0);
                continue;
            };
            self.next_mask = (s, l + 1);
            let Some(rgba) = layer.mask.take() else { continue };
            self.masks.insert((s, l), Mask::upload(device, queue, set.size, &rgba));
            self.writes.0 += 1;
            if started.elapsed() >= budget {
                return false;
            }
        }
    }

    /// The textures its fills and live materials are drawn from, each once.
    pub fn sources(&self) -> Vec<crate::brush_texture::Source> {
        let mut out = Vec::new();
        for info in self.loaded.sets.iter().flat_map(|s| &s.layers).map(|l| &l.info) {
            for source in info.placed.iter().map(|p| &p.source).chain(info.live.iter().map(|s| &s.source)) {
                if !out.contains(source) {
                    out.push(source.clone());
                }
            }
        }
        out
    }

    /// How far along, 0 to 1.
    pub fn fraction(&self) -> f32 {
        self.writes.0 as f32 / self.writes.1.max(1) as f32
    }

    /// Build the texture sets from the layers now on the GPU.
    pub fn into_sets(mut self, device: &wgpu::Device, queue: &wgpu::Queue, compositor: &Compositor) -> (Mesh, Settings, Vec<TextureSet>, Vec<(usize, usize, PlacedInfo)>) {
        while !self.step(device, queue, std::time::Duration::MAX) {}
        let (made, masks) = (std::mem::take(&mut self.made), std::mem::take(&mut self.masks));
        self.loaded.build(device, queue, compositor, made, masks)
    }
}

impl Loaded {
    /// Start putting it on the GPU a map at a time, with [`Uploading::step`].
    pub fn start_upload(self) -> Uploading {
        let layers = || self.sets.iter().flat_map(|s| &s.layers);
        let maps: usize = layers().filter_map(|l| l.pixels.as_ref()).map(|m| 3 + if m[3..].iter().any(|x| !x.is_empty()) { 4 } else { 0 }).sum();
        let writes = maps + layers().filter(|l| l.mask.is_some()).count();
        Uploading { loaded: self, made: Default::default(), masks: Default::default(), next: (0, 0, 0), row: 0, band_bytes: 16 << 20, next_mask: (0, 0), writes: (0, writes) }
    }

    /// Upload every layer and build the texture sets, one per material, all at once.
    /// Also returns each layer's placement (set, layer, placement), for the caller to draw its
    /// texture again.
    #[cfg(test)]
    pub fn into_sets(self, device: &wgpu::Device, queue: &wgpu::Queue, compositor: &Compositor) -> (Mesh, Settings, Vec<TextureSet>, Vec<(usize, usize, PlacedInfo)>) {
        self.start_upload().into_sets(device, queue, compositor)
    }

    /// The texture sets, with the paint layers `made` already uploaded.
    fn build(
        self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        compositor: &Compositor,
        mut made: std::collections::HashMap<(usize, usize), PaintPixels>,
        mut masks: std::collections::HashMap<(usize, usize), Mask>,
    ) -> (Mesh, Settings, Vec<TextureSet>, Vec<(usize, usize, PlacedInfo)>) {
        let mut placed = Vec::new();
        let sets = self
            .sets
            .into_iter()
            .enumerate()
            .map(|(si, set)| {
                for (li, l) in set.layers.iter().enumerate() {
                    if let Some(p) = &l.info.placed {
                        placed.push((si, li, p.clone()));
                    }
                }
                let surface = std::rc::Rc::new(crate::texset::SurfaceSlot::default());
                let layers: Vec<Layer> = set.layers.into_iter().enumerate().map(|(li, l)| restore_layer(device, queue, compositor, l, made.remove(&(si, li)), masks.remove(&(si, li)), set.size, &surface)).collect();
                let mut made = compositor.set_with(device, set.name, layers, set.selected, set.size);
                made.surface = surface;
                made.glass = set.glass;
                made.joined = set.joined;
                if set.imported.0.is_some() || set.imported.1.is_some() {
                    made.imported = Some(std::rc::Rc::new(crate::texset::Imported::new(device, queue, set.size, set.imported.0, set.imported.1)));
                }
                made
            })
            .collect();
        (self.mesh, self.settings, sets, placed)
    }
}

fn restore_layer(device: &wgpu::Device, queue: &wgpu::Queue, compositor: &Compositor, l: LoadedLayer, made: Option<PaintPixels>, mask: Option<Mask>, size: u32, surface: &std::rc::Rc<crate::texset::SurfaceSlot>) -> Layer {
    let info = l.info;
    let mut layer = match (info.fill, made) {
        _ if info.folder => Layer::folder(info.name),
        _ if let Some(filter) = info.filter => Layer { name: info.name, ..Layer::filter(filter) },
        (Some(f), _) => Layer::fill(
            info.name,
            Fill {
                colour: Color32::from_rgba_premultiplied(f.colour[0], f.colour[1], f.colour[2], f.colour[3]),
                rough: f.rough,
                metal: f.metal,
                height: f.height,
                channels: Channels { colour: f.channels[0], rough: f.channels[1], metal: f.channels[2], height: f.channels[3] },
            },
        ),
        (None, Some(pixels)) => Layer::paint_from(info.name, pixels),
        // Laid from its settings again once the app has drawn its texture (it sets `placed`).
        (None, None) if info.lazy => Layer::paint_lazy(info.name, compositor.lazy_fill(size, surface)),
        (None, None) => Layer::paint(device, info.name, size),
    };
    layer.blend = BlendMode::ALL.into_iter().find(|b| format!("{b:?}") == info.blend).unwrap_or(BlendMode::Normal);
    layer.opacity = info.opacity.clamp(0.0, 1.0);
    layer.visible = info.visible;
    layer.swatch = info.swatch.map(|[r, g, b]| Color32::from_rgb(r, g, b));
    layer.mask = mask.or_else(|| l.mask.map(|rgba| Mask::upload(device, queue, size, &rgba))).map(std::rc::Rc::new);
    layer.mask_invert = info.mask_invert;
    layer.follows = info.follows;
    // Worked out again once the bakes are back (see the app's refresh of smart masks).
    layer.smart = info.smart.filter(|_| layer.mask.is_some()).map(|recipe| crate::smart_mask::SmartMask { recipe, last: None });
    layer.adjust = info.adjust;
    layer.in_folder = info.in_folder;
    layer.collapsed = info.collapsed;
    layer.blends_alone = info.blends_alone;
    layer.alpha_lock = info.alpha_lock;
    layer.decal = info.decal.clone();
    layer.path = info.path.clone();
    layer.over_text = info.over_text;
    // The live materials' textures are drawn again by the app (see crate::live::LayerIds::
    // redraw); a plain one stands in until then, which adds no detail.
    if let (Some(ids), Some(px)) = (l.live, layer.raster()) {
        let plain = crate::brush_texture::GpuTexture::upload(device, queue, &crate::brush_texture::Pixels::from_image(crate::mesh::Image { width: 1, height: 1, rgba: vec![255; 4] }));
        let live = px.ensure_live(device);
        live.upload(queue, &ids);
        *live.table.borrow_mut() = info.live.iter().map(|s| s.stroked(plain.clone())).collect();
    }
    layer
}

fn entry_bytes<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip.by_name(name).with_context(|| format!("{name} is missing from the project"))?;
    let mut out = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut out).with_context(|| format!("{name} is damaged"))?;
    Ok(out)
}

/// A PNG `size` square as RGBA8 texels. A greyscale one (a mask) goes into red, the rest white.
fn png_entry<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str, grey: bool, size: u32) -> Result<Vec<u8>> {
    let bytes = entry_bytes(zip, name)?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).with_context(|| format!("{name} is damaged"))?;
    ensure!(img.width() == size && img.height() == size, "{name} is the wrong size");
    Ok(if grey {
        img.into_luma8().into_raw().into_iter().flat_map(|v| [v, 255, 255, 255]).collect()
    } else {
        img.into_rgba8().into_raw()
    })
}

pub fn display_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

// ---------------------------------------------------------------- recovery

/// Where unsaved work is kept: `$XDG_STATE_HOME/umber/recovery`, or the scripted-capture override.
pub fn recovery_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("UMBER_RECOVERY_DIR") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Umber/recovery"));
    }
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/Umber/recovery"));
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("umber/recovery"))
}

/// A fresh recovery file name for a model called `name`.
pub fn new_recovery_path(name: &str) -> Option<PathBuf> {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(40).collect();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    Some(recovery_dir()?.join(format!("{safe}-{stamp}.{EXTENSION}")))
}

/// Clear out half-written files an Umber left when it was killed mid-save (an hour old, so a
/// second Umber still writing one is left alone).
pub fn sweep_recovery_dir() {
    let Some(dir) = recovery_dir() else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for path in entries.filter_map(|e| e.ok()).map(|e| e.path()) {
        let stale = path.extension().is_some_and(|e| e == "tmp")
            && path.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 3600);
        if stale {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Unsaved work left behind by an Umber that closed without saving (or crashed).
pub struct Recoverable {
    pub path: PathBuf,
    /// The model's name.
    pub name: String,
    pub modified: std::time::SystemTime,
}

/// Recovery files, newest first. Reads only each file's small manifest.
pub fn recoverable() -> Vec<Recoverable> {
    let Some(dir) = recovery_dir() else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut found: Vec<Recoverable> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| is_project(p))
        .filter_map(|path| {
            let modified = path.metadata().and_then(|m| m.modified()).ok()?;
            let name = manifest_name(&path).unwrap_or_else(|| display_name(&path));
            Some(Recoverable { path, name, modified })
        })
        .collect();
    found.sort_by(|a, b| b.modified.cmp(&a.modified));
    found
}

fn manifest_name(path: &Path) -> Option<String> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path).ok()?)).ok()?;
    let entry = zip.by_name(MANIFEST).ok()?;
    let manifest: serde_json::Value = serde_json::from_reader(entry).ok()?;
    let saved = manifest["settings"]["project_path"].as_str().map(|p| display_name(Path::new(p)));
    saved.or_else(|| manifest["mesh"]["name"].as_str().map(str::to_owned))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texset::{f16_to_f32, read_level, tests::gpu};

    /// The normal and occlusion maps a model came with are saved with the set and come back.
    #[test]
    fn imported_maps_round_trip() {
        let (device, queue) = gpu();
        let compositor = Compositor::new(&device, &queue);
        let mut mesh = crate::mesh::cube();
        let n = 512;
        let pic = |rgba: [u8; 4]| std::sync::Arc::new(crate::mesh::Image { width: 4, height: 4, rgba: rgba.iter().copied().cycle().take(64).collect() });
        mesh.materials[0].occlusion_texture = Some(crate::mesh::ChannelMap { image: pic([90, 0, 0, 255]), channel: 0 });
        mesh.materials[0].normal_texture = Some(pic([200, 120, 210, 255]));
        let set = compositor.new_set(&device, &queue, &mesh.materials[0], n);
        let before = set.imported.clone().expect("the maps came in");
        let dir = std::env::temp_dir().join(format!("umber-test-imported-{}", std::process::id()));
        let path = dir.join("pot.umber");
        let snapshot = Snapshot::take(&device, &queue, &mesh, std::slice::from_ref(&set), Settings::default(), None);
        assert_eq!(crate::texset::copy_deferred(&device, &queue, u64::MAX), 0);
        snapshot.write(&path, &AtomicU32::new(0)).unwrap();
        let (_, _, sets, _) = read(&path, &AtomicU32::new(0)).unwrap().into_sets(&device, &queue, &compositor);
        std::fs::remove_dir_all(&dir).unwrap();
        let after = sets[0].imported.as_ref().expect("and came back");
        assert_eq!(after.size, n);
        assert!(after.ao == before.ao, "occlusion changed");
        assert!(after.normal == before.normal, "normal map changed");
        assert_eq!(after.ao.as_ref().unwrap()[7], 90);
    }

    /// A project saved with its UDIM tiles as separate materials (every project before tiles could
    /// share a stack) opens as it was, and offers to join them; joined, the tiles come back joined.
    #[test]
    fn udim_tiles_open_as_they_were_saved() {
        let (device, queue) = gpu();
        let compositor = Compositor::new(&device, &queue);
        let mut mesh = crate::mesh::cube();
        let second = crate::mesh::Material { name: "Body 1002".into(), ..mesh.materials[0].clone() };
        mesh.materials[0].name = "Body 1001".into();
        mesh.materials.push(second);
        let n = 512;
        let sets: Vec<TextureSet> = mesh.materials.iter().map(|m| compositor.new_set(&device, &queue, m, n)).collect();
        let dir = std::env::temp_dir().join(format!("umber-test-tiles-{}", std::process::id()));
        let save_and_read = |sets: &[TextureSet], name: &str| {
            let path = dir.join(name);
            let snapshot = Snapshot::take(&device, &queue, &mesh, sets, Settings::default(), None);
            assert_eq!(crate::texset::copy_deferred(&device, &queue, u64::MAX), 0);
            snapshot.write(&path, &AtomicU32::new(0)).unwrap();
            read(&path, &AtomicU32::new(0)).unwrap().into_sets(&device, &queue, &compositor).2
        };
        // As an old Umber wrote it: nothing says the tiles share anything.
        let old = save_and_read(&sets, "old.umber");
        assert!(old.iter().all(|s| !s.joined), "an old project's tiles open apart, as they were");
        assert_eq!(crate::tiles::joinable(&old), vec![vec![0, 1]], "and are offered for joining");
        assert!(crate::tiles::groups(&old).is_empty());
        assert_eq!(old[1].layers.len(), sets[1].layers.len());
        // Joined, they stay joined.
        let mut joined = old;
        let both = [0, 1];
        assert!(crate::tiles::stacks_match(&joined, &both));
        joined.iter_mut().for_each(|s| s.joined = true);
        crate::tiles::relink(&mut joined, &both);
        let back = save_and_read(&joined, "joined.umber");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(back.iter().all(|s| s.joined));
        assert_eq!(crate::tiles::groups(&back), vec![vec![0, 1]]);
        assert!(crate::tiles::joinable(&back).is_empty(), "nothing is left to offer");
    }

    /// Paint, a mask, a fill and every setting survive a save and reopen exactly.
    #[test]
    fn round_trip() {
        let (device, queue) = gpu();
        let compositor = Compositor::new(&device, &queue);
        let mut mesh = crate::mesh::cube();
        mesh.materials[0].name = "Crate".into();
        // A size of its own, not the project's, which comes back as it was.
        let n = 512;
        let mut set = compositor.new_set(&device, &queue, &mesh.materials[0], n);

        let texels = (n * n) as usize;
        let colour: Vec<u8> = (0..texels * 4).map(|i| (i * 7 % 251) as u8).collect();
        let material: Vec<u8> = (0..texels).flat_map(|i| {
            let h = half::f16::from_f32((i % 1000) as f32 / 999.0).to_le_bytes();
            [h[0], h[1], h[0], h[1], 0, 0x3c, 0, 0x3c]
        }).collect();
        let coverage: Vec<u8> = (0..texels * 4).map(|i| (i * 13 % 256) as u8).collect();
        let alpha: Vec<u8> = (0..texels * 4).map(|i| (i * 11 % 253) as u8).collect();
        let mask: Vec<u8> = (0..texels).flat_map(|i| [(i % 256) as u8, 255, 255, 255]).collect();
        let mut paint = Layer::paint(&device, "Rust", n);
        paint.set_pixels(Some(std::rc::Rc::new(PaintPixels::upload(&device, &queue, n, [&colour, &material, &coverage, &alpha, &alpha, &alpha, &alpha]))));
        paint.mask = Some(std::rc::Rc::new(Mask::upload(&device, &queue, n, &mask)));
        paint.mask_invert = true;
        paint.blend = BlendMode::Overlay;
        paint.opacity = 0.4;
        paint.swatch = Some(Color32::from_rgb(1, 2, 3));
        // Kept as a decal, with alpha lock on.
        let object = crate::decal::Object {
            source: crate::decal::Source::Text { text: "A-113".into(), style: crate::decal::TextStyle::Plain, colour: [9, 8, 7], font: crate::fonts::Font::Default },
            at: [0.1, 0.2, 0.3],
            normal: [0.0, 0.0, 1.0],
            up: [0.0, 1.0, 0.0],
            size: 0.06,
            turn: 1.0,
            opacity: 0.9,
            channels: [true, true, false, false],
            depth: 1.0,
            count: 2,
            gap: 0.5,
            from_view: false,
            wrap: true,
            edits: vec![crate::picture_ops::Op { points: vec![[0.1, 0.2], [0.3, 0.2]], ..crate::picture_ops::Op::new(crate::picture_ops::Kind::Smudge, 0.05, 0.8, 0.5, [0; 3]) }],
        };
        paint.decal = Some(object.clone());
        // And as a path, with the brush it was laid with.
        let mut brush = serde_json::Map::new();
        brush.insert("size".into(), serde_json::json!(31.0));
        let curve = {
            let mut c = crate::path_tool::Path::new(crate::path_tool::Space::Model);
            c.anchors.push(crate::path_tool::Anchor { at: [0.0, 0.1, 0.2], back: [0.0; 3], fwd: [0.1, 0.0, 0.0], smooth: true });
            c.anchors.push(crate::path_tool::Anchor::corner(glam::Vec3::new(1.0, 0.5, 0.0)));
            c
        };
        let kept = crate::path_tool::PathObject { path: curve, profile: crate::path_tool::Profile { taper_in: 0.1, ..Default::default() }, seed: 5, brush, colour: [4, 5, 6], width: 0.01, decal: None };
        paint.path = Some(kept.clone());
        paint.alpha_lock = true;
        paint.over_text = true;
        // Strokes of two materials, live in the view.
        let ids: Vec<u8> = (0..texels).map(|i| (i % 3) as u8).collect();
        {
            let live = paint.pixels().unwrap().ensure_live(&device);
            let plain = crate::brush_texture::GpuTexture::upload(&device, &queue, &crate::brush_texture::Pixels::from_image(crate::mesh::Image { width: 1, height: 1, rgba: vec![9; 4] }));
            for (k, source) in [crate::brush_texture::Source::Model(0), crate::brush_texture::Source::Model(1)].into_iter().enumerate() {
                let paint = crate::brush::TexturePaint { projection: crate::brush_texture::Projection::Surface, tile: 0.5 + k as f32, rotation: 0.3, offset: [0.1, 0.2], break_up: true };
                live.id_of(crate::live::Stroked { source, texture: plain.clone(), paint, height: 0.7 });
            }
            live.upload(&queue, &ids);
        }
        set.layers.push(paint);
        set.selected = 1;
        if let LayerKind::Fill(f) = &mut set.layers[0].kind {
            f.rough = 0.25;
            f.channels.metal = false;
        }
        set.layers[0].visible = false;
        // Rust goes in a closed folder at half opacity.
        set.layers[1].in_folder = true;
        let mut folder = Layer::folder("Wear");
        folder.opacity = 0.5;
        folder.collapsed = true;
        folder.blends_alone = true;
        folder.blend = BlendMode::Multiply;
        set.layers.push(folder);
        let mut warp = crate::texset::Filter::new(crate::texset::FilterKind::Warp);
        (warp.amount, warp.seed, warp.by_height, warp.channels.metal) = (40.0, 7, true, false);
        let mut filter = Layer::filter(warp);
        filter.name = "Wobble".into();
        filter.opacity = 0.75;
        set.layers.push(filter);

        let settings = Settings { active_set: 0, export_size: Some(1024), view_mode: "Normals".into(), ..Default::default() };
        let dir = std::env::temp_dir().join(format!("umber-test-{}", std::process::id()));
        let path = dir.join("crate.umber");
        let snapshot = Snapshot::take(&device, &queue, &mesh, std::slice::from_ref(&set), settings, None);
        assert_eq!(crate::texset::copy_deferred(&device, &queue, u64::MAX), 0);
        let done = AtomicU32::new(0);
        let steps = snapshot.steps();
        snapshot.write(&path, &done).unwrap();
        assert_eq!(done.load(Ordering::Relaxed), steps);

        // Written in bands of a few rows, as a big map is.
        let mut up = read(&path, &AtomicU32::new(0)).unwrap().start_upload();
        up.band_bytes = n * 8 * 3;
        let (mesh2, settings2, sets2, _) = up.into_sets(&device, &queue, &compositor);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(mesh2.indices, mesh.indices);
        assert_eq!(bytemuck::cast_slice::<Vertex, u8>(&mesh2.vertices), bytemuck::cast_slice::<Vertex, u8>(&mesh.vertices));
        assert_eq!(mesh2.materials[0].name, "Crate");
        assert_eq!(settings2.export_size, Some(1024));
        assert_eq!(settings2.view_mode, "Normals");

        let set2 = &sets2[0];
        assert_eq!(set2.size, n);
        assert_eq!(set2.selected, 1);
        assert_eq!(set2.layers.len(), 4);
        let w = &set2.layers[3];
        assert_eq!((w.name.as_str(), w.opacity, w.filter_settings()), ("Wobble", 0.75, Some(&warp)), "the filter and its settings came back");
        assert!(!w.is_paint());
        let f = &set2.layers[2];
        assert!(f.is_folder() && f.collapsed && f.opacity == 0.5 && !f.is_paint(), "folder came back");
        assert!(f.blends_alone && f.blend == BlendMode::Multiply, "the folder's own blend came back");
        assert!(set2.layers[1].in_folder && !set2.layers[0].in_folder);
        assert!(!set2.layers[0].visible);
        assert_eq!(set2.layers[0].kind, set.layers[0].kind);
        let l = &set2.layers[1];
        assert_eq!((l.name.as_str(), l.blend, l.opacity, l.mask_invert, l.swatch), ("Rust", BlendMode::Overlay, 0.4, true, Some(Color32::from_rgb(1, 2, 3))));
        assert_eq!(l.decal.as_ref(), Some(&object), "the decal kept on the layer came back");
        assert_eq!(l.path.as_ref(), Some(&kept), "the path kept on the layer came back");
        assert!(l.over_text, "paint kept over a text stays marked as over it");
        assert!(l.decal.as_ref().is_some_and(|d| d.is_text() && d.edits.len() == 1), "the text came back live, with its smudge");
        assert!(l.alpha_lock, "and its alpha lock");
        let px = l.pixels().unwrap();
        assert!(read_level(&device, &queue, &px.color, 0, 4).1 == colour, "colour changed");
        let mat_back = read_level(&device, &queue, &px.mat, 0, 8).1;
        assert!(mat_back == material, "material changed");
        assert_eq!(f16_to_f32(mat_back[8 * 500], mat_back[8 * 500 + 1]), half::f16::from_f32(500.0 / 999.0).to_f32());
        assert!(read_level(&device, &queue, &px.cov, 0, 4).1 == coverage, "coverage changed");
        let red: Vec<u8> = mask.chunks_exact(4).map(|p| p[0]).collect();
        assert!(read_level(&device, &queue, &l.mask.as_ref().unwrap().texture, 0, 1).1 == red, "mask changed");
        let live = px.live().expect("live materials came back");
        assert!(read_level(&device, &queue, &live.texture, 0, 1).1 == ids, "which material shows where changed");
        let table = live.table.borrow();
        assert_eq!(table.len(), 2);
        assert_eq!(table[1].source, crate::brush_texture::Source::Model(1));
        assert_eq!((table[1].paint.tile, table[1].paint.offset, table[1].paint.break_up, table[1].height), (1.5, [0.1, 0.2], true, 0.7));
        assert!(read_level(&device, &queue, &px.extras().expect("alpha was painted").extra, 0, 4).1 == alpha, "alpha changed");
        let mask_back = l.mask.as_ref().unwrap().read_rgba(&device, &queue).1;
        assert!(mask_back.chunks_exact(4).zip(mask.chunks_exact(4)).all(|(a, b)| a[0] == b[0]), "mask changed");
    }

    #[test]
    fn not_a_project() {
        let path = std::env::temp_dir().join(format!("umber-not-a-project-{}.umber", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let err = read(&path, &AtomicU32::new(0)).err().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(format!("{err:#}").contains("isn't an Umber project"), "{err:#}");
    }

    /// Text set in a font file stays editable after the file moves: the project keeps the font,
    /// once however many pieces of text use it, and an older project's font is kept on its next save.
    #[test]
    fn a_font_file_is_kept_in_the_project() {
        use crate::decal::{Object, Source, TextStyle};
        let (device, queue) = gpu();
        let compositor = Compositor::new(&device, &queue);
        let mesh = crate::mesh::cube();
        let n = 512;
        let dir = std::env::temp_dir().join(format!("umber-test-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let font_file = dir.join("Lettering Face.woff2");
        let woff2 = ttf2woff2::encode(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"), ttf2woff2::BrotliQuality::default()).unwrap();
        std::fs::write(&font_file, &woff2).unwrap();
        let font = crate::fonts::Font::File(font_file.clone());
        let text = |font: &crate::fonts::Font, words: &str| Object {
            source: Source::Text { text: words.into(), style: TextStyle::Plain, colour: [200, 40, 30], font: font.clone() },
            at: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            size: 0.1,
            turn: 0.0,
            opacity: 1.0,
            channels: [true, false, false, false],
            depth: 1.0,
            count: 1,
            gap: 0.0,
            from_view: false,
            wrap: false,
            edits: Vec::new(),
        };
        // Three layers, with lettering on none, one or all of them.
        let save = |lettered: usize, name: &str| -> PathBuf {
            let mut set = compositor.new_set(&device, &queue, &mesh.materials[0], n);
            set.layers.clear();
            for i in 0..3 {
                let mut layer = Layer::paint(&device, format!("Layer {i}"), n);
                if i < lettered {
                    layer.decal = Some(text(&font, &format!("A-{i}")));
                }
                set.layers.push(layer);
            }
            let path = dir.join(name);
            let snapshot = Snapshot::take(&device, &queue, &mesh, std::slice::from_ref(&set), Settings::default(), None);
            assert_eq!(crate::texset::copy_deferred(&device, &queue, u64::MAX), 0);
            snapshot.write(&path, &AtomicU32::new(0)).unwrap();
            path
        };
        let (none, one, three) = (save(0, "none.umber"), save(1, "one.umber"), save(3, "three.umber"));
        let size = |p: &PathBuf| std::fs::metadata(p).unwrap().len() as i64;
        let (grew, then) = (size(&one) - size(&none), size(&three) - size(&one));
        assert!(grew >= woff2.len() as i64 * 9 / 10, "the first piece of text brings the font in: {grew} for {} bytes", woff2.len());
        assert!(then < 3000, "two more pieces of text with the same font add no more of it: {then}");
        let entries = |p: &PathBuf| {
            let zip = zip::ZipArchive::new(BufReader::new(File::open(p).unwrap())).unwrap();
            zip.file_names().filter(|n| n.as_ref().is_ok_and(|n| n.starts_with("fonts/"))).count()
        };
        assert_eq!((entries(&none), entries(&one), entries(&three)), (0, 1, 1));

        // The file moves away; the project still draws the letters.
        crate::fonts::forget_all();
        std::fs::remove_file(&font_file).unwrap();
        assert!(crate::fonts::render("Gg", &font, 96.0).is_err(), "nothing but the project has the font now");
        let back = read(&three, &AtomicU32::new(0)).unwrap().into_sets(&device, &queue, &compositor).2;
        let kept = back[0].layers.iter().filter_map(|l| l.decal.as_ref()).filter_map(|d| d.source.font_path()).count();
        assert_eq!(kept, 3);
        let letters = crate::fonts::render("Gg", &font, 96.0).unwrap();
        assert!(letters.cover.iter().filter(|&&a| a > 128).count() > 100, "the letters draw from the project's copy");
        assert!(crate::fonts::kept_without_file(&font_file));

        // An older project has only the path. Saved again while the file is there, it keeps the
        // font; saved after the file has gone, there's nothing to keep and it still saves.
        std::fs::write(&font_file, &woff2).unwrap();
        crate::fonts::forget_all();
        let again = save(1, "again.umber");
        assert_eq!(entries(&again), 1, "the font was read from its file and kept");
        crate::fonts::forget_all();
        std::fs::remove_file(&font_file).unwrap();
        let gone = save(1, "gone.umber");
        assert_eq!(entries(&gone), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
