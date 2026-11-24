//! Umber's layer stack as a Photoshop file, and a Photoshop file as Umber layers.
//!
//! A texture set has several maps painted at once (colour, roughness, metal, height), and a
//! Photoshop layer has one picture, so a file is about one map: **Colour** layers hold the
//! painted colour; **Roughness**, **Metal** and **Height** layers hold that value as grey. In
//! both directions a layer's coverage for that map is its transparency.
//!
//! Going out, each layer keeps its name, blend mode, opacity, visibility and mask, and a
//! folder is a group. Filter layers have no Photoshop twin and are left out (the note says
//! so). Coming in, layers land on top of the stack, groups become folders, and what Umber
//! has no layer for (adjustment layers, nested groups) is left out or flattened, again with
//! a note.

use std::path::Path;
use std::rc::Rc;

use anyhow::{Context, Result};
use eframe::egui_wgpu::wgpu;
use egui::Color32;

use crate::psd::{self, InLayer, OutLayer, Psd, Rect, Section};
use crate::texset::{self, Adjust, BlendMode, LayerKind};

/// Which map a file is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Map {
    Colour,
    Rough,
    Metal,
    Height,
}

impl Map {
    pub fn name(self) -> &'static str {
        match self {
            Map::Colour => "colour",
            Map::Rough => "roughness",
            Map::Metal => "metal",
            Map::Height => "height",
        }
    }

    /// Which of the material's three values it is (colour has none).
    fn value(self) -> usize {
        match self {
            Map::Colour | Map::Rough => 0,
            Map::Metal => 1,
            Map::Height => 2,
        }
    }
}

// ---------------------------------------------------------------- blend modes

/// The Photoshop blend mode that matches one of Umber's.
pub fn blend_key(mode: BlendMode) -> [u8; 4] {
    match mode {
        BlendMode::Normal => *b"norm",
        BlendMode::Multiply => *b"mul ",
        BlendMode::Screen => *b"scrn",
        BlendMode::Overlay => *b"over",
        BlendMode::Add => *b"lddg",
        BlendMode::Subtract => *b"fsub",
        BlendMode::Darken => *b"dark",
        BlendMode::Lighten => *b"lite",
        BlendMode::SoftLight => *b"sLit",
    }
}

/// Umber's blend mode for a Photoshop one, and whether it's the same mode (otherwise it's the
/// nearest, and the name says what it was).
pub fn blend_from(key: [u8; 4]) -> (BlendMode, Option<&'static str>) {
    let exact = |m: BlendMode| (m, None);
    match &key {
        b"norm" | b"pass" => exact(BlendMode::Normal),
        b"mul " => exact(BlendMode::Multiply),
        b"scrn" => exact(BlendMode::Screen),
        b"over" => exact(BlendMode::Overlay),
        b"lddg" => exact(BlendMode::Add),
        b"fsub" => exact(BlendMode::Subtract),
        b"dark" => exact(BlendMode::Darken),
        b"lite" => exact(BlendMode::Lighten),
        b"sLit" => exact(BlendMode::SoftLight),
        b"diss" => (BlendMode::Normal, Some("Dissolve")),
        b"lbrn" => (BlendMode::Multiply, Some("Linear Burn")),
        b"idiv" => (BlendMode::Multiply, Some("Color Burn")),
        b"div " => (BlendMode::Screen, Some("Color Dodge")),
        b"hLit" => (BlendMode::Overlay, Some("Hard Light")),
        b"vLit" => (BlendMode::Overlay, Some("Vivid Light")),
        b"lLit" => (BlendMode::Overlay, Some("Linear Light")),
        b"pLit" => (BlendMode::Overlay, Some("Pin Light")),
        b"hMix" => (BlendMode::Overlay, Some("Hard Mix")),
        b"dkCl" => (BlendMode::Darken, Some("Darker Color")),
        b"lgCl" => (BlendMode::Lighten, Some("Lighter Color")),
        b"diff" => (BlendMode::Normal, Some("Difference")),
        b"smud" => (BlendMode::Normal, Some("Exclusion")),
        b"hue " => (BlendMode::Normal, Some("Hue")),
        b"sat " => (BlendMode::Normal, Some("Saturation")),
        b"colr" => (BlendMode::Normal, Some("Color")),
        b"lum " => (BlendMode::Normal, Some("Luminosity")),
        _ => (BlendMode::Normal, Some("an unknown blend mode")),
    }
}

// ---------------------------------------------------------------- going out

/// What a layer is, with its pixels held as GPU handles a worker can read.
pub enum Body {
    Paint { color: wgpu::Texture, mat: wgpu::Texture, cov: wgpu::Texture },
    /// Colour (sRGB), roughness, metal, height; and which of colour, roughness, metal and
    /// height it sets.
    Fill { colour: [u8; 3], values: [f32; 3], sets: [bool; 4] },
    GroupEnd,
    Group { closed: bool, pass_through: bool },
}

/// A layer ready to write.
pub struct Item {
    pub name: String,
    pub body: Body,
    pub blend: BlendMode,
    pub opacity: f32,
    pub visible: bool,
    /// The mask, and whether it's inverted.
    pub mask: Option<(wgpu::Texture, bool)>,
    pub adjust: Adjust,
}

/// The stack as items, bottom first, and notes on what's left out.
pub fn items(layers: &[texset::Layer]) -> (Vec<Item>, Vec<String>) {
    let mut out = Vec::new();
    let mut filters: Vec<&str> = Vec::new();
    for (i, l) in layers.iter().enumerate() {
        let item = |body| Item {
            name: l.name.clone(),
            body,
            blend: l.blend,
            opacity: l.opacity,
            visible: l.visible,
            mask: l.mask.as_ref().map(|m| (m.texture.clone(), l.mask_invert)),
            adjust: l.adjust,
        };
        // A group opens (in the file, its end marker comes first) before its first layer, or
        // before its heading when it's empty.
        let group_starts = match texset::folder_of(layers, i) {
            Some(h) => texset::folder_members(layers, h).start == i,
            None => l.is_folder() && texset::folder_members(layers, i).is_empty(),
        };
        if group_starts {
            out.push(Item { name: "</Layer group>".into(), body: Body::GroupEnd, blend: BlendMode::Normal, opacity: 1.0, visible: true, mask: None, adjust: Adjust::default() });
        }
        match &l.kind {
            LayerKind::Folder => {
                out.push(item(Body::Group { closed: l.collapsed, pass_through: !l.blends_alone }));
            }
            LayerKind::Filter(f) => filters.push(f.kind.name()),
            LayerKind::Paint => {
                if let Some(p) = &l.pixels {
                    out.push(item(Body::Paint { color: p.color.clone(), mat: p.mat.clone(), cov: p.cov.clone() }));
                }
            }
            LayerKind::Fill(f) => {
                let c = f.colour;
                out.push(item(Body::Fill { colour: [c.r(), c.g(), c.b()], values: [f.rough, f.metal, f.height], sets: [f.channels.colour, f.channels.rough, f.channels.metal, f.channels.height] }));
            }
        }
    }
    let mut notes = Vec::new();
    if !filters.is_empty() {
        let n = filters.len();
        notes.push(format!("Left out {n} filter layer{} ({}): Photoshop has nothing to match {}.", if n == 1 { "" } else { "s" }, filters.join(", "), if n == 1 { "it" } else { "them" }));
    }
    (out, notes)
}

/// A layer's colour adjusted, as the compositor does it (in sRGB, 0..1).
fn adjusted(a: &Adjust, c: [f32; 3]) -> [f32; 3] {
    let mut rgb = c;
    if a.hue != 0.0 {
        // Rodrigues' rotation about (1,1,1).
        let (s, co) = (a.hue * std::f32::consts::TAU).sin_cos();
        let k = 0.57735_f32;
        let cross = [k * rgb[2] - k * rgb[1], k * rgb[0] - k * rgb[2], k * rgb[1] - k * rgb[0]];
        let dot = k * (rgb[0] + rgb[1] + rgb[2]);
        for i in 0..3 {
            rgb[i] = rgb[i] * co + cross[i] * s + k * dot * (1.0 - co);
        }
    }
    let grey = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    for v in &mut rgb {
        *v = grey + (*v - grey) * a.saturation;
        *v = (*v - 0.5) * a.contrast + 0.5 + a.brightness;
        *v = ((*v - a.shadows) / (a.highlights - a.shadows)).clamp(0.0, 1.0).powf(1.0 / a.midtones);
    }
    rgb
}

fn adjust_texels(a: &Adjust, rgba: &mut [u8]) {
    if a.is_identity() {
        return;
    }
    for p in rgba.chunks_exact_mut(4) {
        let out = adjusted(a, [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]);
        for i in 0..3 {
            p[i] = (out[i].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
}

fn unit(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A mask at the set's size: Umber's masks can be smaller than the set, and a file's can't.
fn mask_bytes(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, invert: bool, size: u32) -> Vec<u8> {
    let (n, mut grey) = texset::read_level(device, queue, tex, 0, 1);
    if n != size {
        grey = (0..size as usize * size as usize)
            .map(|i| {
                let (x, y) = (i % size as usize, i / size as usize);
                grey[(y * n as usize / size as usize) * n as usize + x * n as usize / size as usize]
            })
            .collect();
    }
    if invert {
        grey.iter_mut().for_each(|g| *g = 255 - *g);
    }
    grey
}

/// The map's pixels of a paint layer as RGBA over the whole canvas.
fn paint_rgba(device: &wgpu::Device, queue: &wgpu::Queue, map: Map, color: &wgpu::Texture, mat: &wgpu::Texture, cov: &wgpu::Texture, adjust: &Adjust) -> Vec<u8> {
    if map == Map::Colour {
        let (_, mut rgba) = texset::read_level(device, queue, color, 0, 4);
        adjust_texels(adjust, &mut rgba);
        return rgba;
    }
    let v = map.value();
    let (_, mat) = texset::read_level(device, queue, mat, 0, 8);
    let (_, cov) = texset::read_level(device, queue, cov, 0, 4);
    mat.chunks_exact(8)
        .zip(cov.chunks_exact(4))
        .flat_map(|(m, c)| {
            let g = unit(texset::f16_to_f32(m[v * 2], m[v * 2 + 1]));
            [g, g, g, c[v]]
        })
        .collect()
}

/// The smallest box holding every texel with some alpha, and the pixels in it.
fn crop(rgba: &[u8], size: u32) -> Option<(Rect, Vec<u8>)> {
    let n = size as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (n, n, 0, 0);
    for y in 0..n {
        let row = &rgba[y * n * 4..(y + 1) * n * 4];
        let Some(first) = row.chunks_exact(4).position(|p| p[3] != 0) else { continue };
        let last = row.chunks_exact(4).rposition(|p| p[3] != 0).unwrap_or(first);
        x0 = x0.min(first);
        x1 = x1.max(last + 1);
        y0 = y0.min(y);
        y1 = y1.max(y + 1);
    }
    if x0 >= x1 {
        return None;
    }
    if (x0, y0, x1, y1) == (0, 0, n, n) {
        return Some((Rect::of_size(size, size), rgba.to_vec()));
    }
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&rgba[(y * n + x0) * 4..(y * n + x1) * 4]);
    }
    Some((Rect { top: y0 as i32, left: x0 as i32, bottom: y1 as i32, right: x1 as i32 }, out))
}

/// The set's finished map, for the picture programs without layers show.
pub fn flatten(device: &wgpu::Device, queue: &wgpu::Queue, set: &texset::SetTextures, map: Map) -> Vec<u8> {
    let [color, mat, _] = &set.outputs;
    if map == Map::Colour {
        let (_, rgba) = texset::read_level(device, queue, color, 0, 4);
        return rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    }
    let v = map.value();
    let (_, mat) = texset::read_level(device, queue, mat, 0, 8);
    mat.chunks_exact(8).flat_map(|m| [unit(texset::f16_to_f32(m[v * 2], m[v * 2 + 1])); 3]).collect()
}

/// Write the file. Read each layer back from the GPU, pack it, and go on to the next, so a
/// stack of 4K layers never sits in memory whole. `flat` is [`flatten`]'s picture.
pub fn write_file(device: &wgpu::Device, queue: &wgpu::Queue, path: &Path, size: u32, map: Map, items: &[Item], flat: &[u8]) -> Result<()> {
    let canvas = Rect::of_size(size, size);
    let mut layers = Vec::with_capacity(items.len());
    for it in items {
        let mut l = match &it.body {
            Body::GroupEnd => OutLayer::group_end(),
            Body::Group { closed, .. } => OutLayer::group(&it.name, *closed),
            Body::Paint { color, mat, cov } => {
                let rgba = paint_rgba(device, queue, map, color, mat, cov, &it.adjust);
                match crop(&rgba, size) {
                    Some((rect, px)) => OutLayer::raster(&it.name, rect, &px),
                    None => OutLayer::empty(&it.name),
                }
            }
            Body::Fill { colour, values, sets } => {
                let on = sets[match map {
                    Map::Colour => 0,
                    Map::Rough => 1,
                    Map::Metal => 2,
                    Map::Height => 3,
                }];
                let rgb = match map {
                    Map::Colour => {
                        let c = adjusted(&it.adjust, colour.map(|v| v as f32 / 255.0));
                        c.map(unit)
                    }
                    _ => [unit(values[map.value()]); 3],
                };
                if on { OutLayer::solid(&it.name, canvas, [rgb[0], rgb[1], rgb[2], 255]) } else { OutLayer::empty(&it.name) }
            }
        };
        if let Some((tex, invert)) = &it.mask {
            l = l.with_mask(canvas, 255, &mask_bytes(device, queue, tex, *invert, size));
        }
        l.opacity = unit(it.opacity);
        l.visible = it.visible;
        l.blend = match &it.body {
            Body::Group { pass_through: true, .. } => psd::PASS_THROUGH,
            Body::GroupEnd => psd::NORMAL,
            _ => blend_key(it.blend),
        };
        layers.push(l);
    }
    let tmp = path.with_extension("psd.part");
    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&tmp).with_context(|| format!("Couldn't write {}", path.display()))?;
        let mut out = std::io::BufWriter::new(file);
        psd::write(&mut out, size, size, &layers, flat)?;
        std::io::Write::flush(&mut out)?;
        std::fs::rename(&tmp, path).with_context(|| format!("Couldn't write {}", path.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------- coming in

/// A layer made from a file, with its textures made and filled on a worker.
pub struct Prepared {
    name: String,
    body: PreparedBody,
    blend: BlendMode,
    opacity: f32,
    visible: bool,
    /// The mask, `size` square.
    mask: Option<Vec<u8>>,
    swatch: Option<[u8; 3]>,
    in_folder: bool,
    collapsed: bool,
    blends_alone: bool,
}

enum PreparedBody {
    Paint([wgpu::Texture; 3]),
    Folder,
}

impl Prepared {
    pub fn is_folder(&self) -> bool {
        matches!(self.body, PreparedBody::Folder)
    }

    /// The layer, on the main thread: its textures are all there, only the mask is left to make.
    pub fn into_layer(self, device: &wgpu::Device, queue: &wgpu::Queue, size: u32) -> texset::Layer {
        let mut l = match self.body {
            PreparedBody::Paint(tex) => texset::Layer::paint_from(self.name, texset::PaintPixels::from_textures(tex)),
            PreparedBody::Folder => texset::Layer::folder(self.name),
        };
        l.blend = self.blend;
        l.opacity = self.opacity;
        l.visible = self.visible;
        l.swatch = self.swatch.map(|[r, g, b]| Color32::from_rgb(r, g, b));
        l.in_folder = self.in_folder;
        l.collapsed = self.collapsed;
        l.blends_alone = self.blends_alone;
        l.mask = self.mask.map(|grey| Rc::new(texset::Mask::upload_grey(device, queue, size, &grey)));
        l
    }
}

/// A file's layer put on a canvas of its own size (nothing outside the layer's box).
fn on_canvas(px: &psd::Pixels, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    let (lw, lh) = (px.rect.width(), px.rect.height());
    for y in 0..lh {
        let cy = px.rect.top + y as i32;
        if cy < 0 || cy >= h as i32 {
            continue;
        }
        // The columns of this row that fall on the canvas.
        let x0 = (-px.rect.left).max(0) as usize;
        let x1 = lw.min((w as i32 - px.rect.left).max(0) as usize);
        if x0 >= x1 {
            continue;
        }
        let at = (cy as usize * w + (px.rect.left + x0 as i32) as usize) * 4;
        out[at..at + (x1 - x0) * 4].copy_from_slice(&px.rgba[(y * lw + x0) * 4..(y * lw + x1) * 4]);
    }
    out
}

/// RGBA at `size` square, from a canvas of any shape: squashed to fit, premultiplied while it
/// is so the edges don't grow dark halos.
fn fit(rgba: Vec<u8>, w: usize, h: usize, size: usize) -> Vec<u8> {
    if w == size && h == size {
        return rgba;
    }
    let mut pre = rgba;
    for p in pre.chunks_exact_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    let img = image::RgbaImage::from_raw(w as u32, h as u32, pre).expect("canvas fills its size");
    let mut out = image::imageops::resize(&img, size as u32, size as u32, image::imageops::FilterType::Triangle).into_raw();
    for p in out.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

fn fit_grey(grey: Vec<u8>, w: usize, h: usize, size: usize) -> Vec<u8> {
    if w == size && h == size {
        return grey;
    }
    (0..size * size).map(|i| grey[(i / size * h / size) * w + (i % size) * w / size]).collect()
}

fn write_texture(queue: &wgpu::Queue, tex: &wgpu::Texture, data: &[u8], bpp: u32) {
    let size = tex.size();
    queue.write_texture(
        tex.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * bpp), rows_per_image: Some(size.height) },
        size,
    );
}

/// The layer's mask over the canvas.
fn mask_layer(psd: &Psd, i: usize, size: usize) -> Result<Option<Vec<u8>>> {
    let Some((rect, default, grey)) = psd.mask(i)? else { return Ok(None) };
    let (w, h) = (psd.width as usize, psd.height as usize);
    let mut full = vec![default; w * h];
    let mw = rect.width();
    for y in 0..rect.height() {
        let cy = rect.top + y as i32;
        if cy < 0 || cy >= h as i32 || grey.is_empty() {
            continue;
        }
        let x0 = (-rect.left).max(0) as usize;
        let x1 = mw.min((w as i32 - rect.left).max(0) as usize);
        if x0 < x1 {
            let at = cy as usize * w + (rect.left + x0 as i32) as usize;
            full[at..at + (x1 - x0)].copy_from_slice(&grey[y * mw + x0..y * mw + x1]);
        }
    }
    // A mask that shows everything is no mask.
    if full.iter().all(|&g| g == 255) {
        return Ok(None);
    }
    Ok(Some(fit_grey(full, w, h, size)))
}

/// The average colour of the texels a layer covers, for its thumbnail.
fn swatch_of(rgba: &[u8], map: Map) -> Option<[u8; 3]> {
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for p in rgba.chunks_exact(4).step_by(7).filter(|p| p[3] > 0) {
        for c in 0..3 {
            sum[c] += p[c] as u64;
        }
        n += 1;
    }
    if n == 0 {
        return None;
    }
    let avg = [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8];
    Some(if map == Map::Colour { avg } else { [avg[0]; 3] })
}

fn paint_textures(device: &wgpu::Device, queue: &wgpu::Queue, map: Map, rgba: &[u8], size: u32) -> ([wgpu::Texture; 3], Option<[u8; 3]>) {
    let tex = texset::PaintPixels::textures_for(device, size);
    if map == Map::Colour {
        write_texture(queue, &tex[0], rgba, 4);
    } else {
        let v = map.value();
        // Roughness, metal and height are half floats; coverage is the file's transparency.
        let lut: Vec<[u8; 2]> = (0..=255u32).map(|g| half::f16::from_f32(g as f32 / 255.0).to_le_bytes()).collect();
        let mut mat = vec![0u8; rgba.len() * 2];
        let mut cov = vec![0u8; rgba.len()];
        for (i, p) in rgba.chunks_exact(4).enumerate() {
            // Luma, so a colour picture brought in as roughness still reads as grey.
            let g = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).round() as usize;
            mat[i * 8 + v * 2..i * 8 + v * 2 + 2].copy_from_slice(&lut[g.min(255)]);
            cov[i * 4 + v] = p[3];
        }
        write_texture(queue, &tex[1], &mat, 8);
        write_texture(queue, &tex[2], &cov, 4);
    }
    (tex, swatch_of(rgba, map))
}

struct Group {
    /// Where its layers start in the output.
    from: usize,
}

/// Turn a file's layers into Umber's, on a worker: textures made and filled, in stack order
/// (bottom first). `size` is the texture set's.
pub fn prepare(device: &wgpu::Device, queue: &wgpu::Queue, psd: &Psd, map: Map, size: u32) -> Result<(Vec<Prepared>, Vec<String>)> {
    let (w, h, s) = (psd.width as usize, psd.height as usize, size as usize);
    let mut out: Vec<Prepared> = Vec::new();
    let mut notes = Vec::new();
    let mut inexact: Vec<&str> = Vec::new();
    let (mut live, mut nested, mut strays) = (0usize, 0usize, 0usize);
    if (w, h) != (s, s) {
        notes.push(format!("The file is {w} by {h} and this material {s} by {s}, so the layers were stretched to fit."));
    }
    let note_blend = |key: [u8; 4], inexact: &mut Vec<&'static str>| {
        let (mode, was) = blend_from(key);
        if let Some(was) = was.filter(|w| !inexact.contains(w)) {
            inexact.push(was);
        }
        mode
    };

    if psd.layers.is_empty() {
        // A flat picture: one layer.
        let px = psd.flattened()?;
        let rgba = fit(px.rgba, w, h, s);
        let (tex, swatch) = paint_textures(device, queue, map, &rgba, size);
        out.push(Prepared { name: "Picture".into(), body: PreparedBody::Paint(tex), blend: BlendMode::Normal, opacity: 1.0, visible: true, mask: None, swatch, in_folder: false, collapsed: false, blends_alone: false });
        notes.push("The file has no layers, so its picture came in as one.".into());
        return Ok((out, notes));
    }

    let mut groups: Vec<Group> = Vec::new();
    for (i, l) in psd.layers.iter().enumerate() {
        match l.section {
            Section::End => {
                groups.push(Group { from: out.len() });
                continue;
            }
            Section::Open | Section::Closed => {
                let Some(g) = groups.pop() else {
                    strays += 1;
                    continue;
                };
                let (mode, pass) = group_blend(l);
                if !pass {
                    let m = note_blend(l.blend, &mut inexact);
                    debug_assert_eq!(m, mode);
                }
                if groups.is_empty() {
                    for m in &mut out[g.from..] {
                        m.in_folder = true;
                    }
                    let mask = mask_layer(psd, i, s)?;
                    out.push(Prepared {
                        name: l.name.clone(),
                        body: PreparedBody::Folder,
                        blend: mode,
                        opacity: l.opacity as f32 / 255.0,
                        visible: l.visible,
                        mask,
                        swatch: None,
                        in_folder: false,
                        collapsed: l.section == Section::Closed,
                        blends_alone: !pass,
                    });
                } else {
                    // Umber's folders hold layers, not folders: the group's layers join the
                    // one around it, carrying what the group did to them.
                    nested += 1;
                    for m in &mut out[g.from..] {
                        m.visible &= l.visible;
                        m.opacity *= l.opacity as f32 / 255.0;
                    }
                }
                continue;
            }
            Section::None => {}
        }
        if l.rect.is_empty() && l.live {
            live += 1;
            continue;
        }
        let px = psd.pixels(i)?;
        let rgba = fit(on_canvas(&px, w, h), w, h, s);
        drop(px);
        let (tex, swatch) = paint_textures(device, queue, map, &rgba, size);
        let mode = note_blend(l.blend, &mut inexact);
        out.push(Prepared {
            name: l.name.clone(),
            body: PreparedBody::Paint(tex),
            blend: mode,
            opacity: l.opacity as f32 / 255.0,
            visible: l.visible,
            mask: mask_layer(psd, i, s)?,
            swatch,
            in_folder: false,
            collapsed: false,
            blends_alone: false,
        });
    }
    // Groups the file never closed: their layers stay loose, as they are.
    if live > 0 {
        notes.push(format!("Left out {live} adjustment or fill layer{}: they change what's under them rather than hold paint, and Umber has no layer for them.", if live == 1 { "" } else { "s" }));
    }
    if nested > 0 {
        notes.push(format!("Folders inside folders came in as one folder ({nested} flattened): Umber's folders hold layers, not folders."));
    }
    if strays > 0 {
        notes.push("A group in the file had no start; it was left out.".into());
    }
    if !inexact.is_empty() {
        notes.push(format!("Umber has no {} blend mode; those layers use the nearest one.", inexact.join(" or ")));
    }
    Ok((out, notes))
}

/// A group's blend mode, and whether it passes through (blends layer by layer with what's
/// under it) rather than blending as one.
fn group_blend(l: &InLayer) -> (BlendMode, bool) {
    if l.blend == psd::PASS_THROUGH {
        return (BlendMode::Normal, true);
    }
    (blend_from(l.blend).0, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texset::tests::{gpu, read_texel};
    use crate::texset::{Channels, Fill, Layer, PaintPixels};

    #[test]
    fn blend_modes_match_both_ways() {
        for mode in BlendMode::ALL {
            let (back, was) = blend_from(blend_key(mode));
            assert_eq!(back, mode);
            assert_eq!(was, None, "{mode:?} comes back as itself");
        }
        assert_eq!(blend_from(*b"hLit"), (BlendMode::Overlay, Some("Hard Light")));
        assert_eq!(blend_from(*b"pass").0, BlendMode::Normal);
    }

    #[test]
    fn crop_finds_the_painted_box() {
        let n = 16;
        let mut px = vec![0u8; n * n * 4];
        for (x, y) in [(3, 5), (9, 11)] {
            px[(y * n + x) * 4..(y * n + x) * 4 + 4].copy_from_slice(&[1, 2, 3, 255]);
        }
        let (rect, got) = crop(&px, n as u32).expect("something painted");
        assert_eq!(rect, Rect { top: 5, left: 3, bottom: 12, right: 10 });
        assert_eq!(got.len(), 7 * 7 * 4);
        assert_eq!(got[..4], [1, 2, 3, 255]);
        assert!(crop(&vec![0u8; n * n * 4], n as u32).is_none());
    }

    #[test]
    fn identity_adjustment_changes_nothing() {
        let c = adjusted(&Adjust::default(), [0.2, 0.5, 0.9]);
        for (a, b) in c.iter().zip([0.2, 0.5, 0.9]) {
            assert!((a - b).abs() < 1e-5);
        }
        let dark = adjusted(&Adjust { brightness: -1.0, ..Default::default() }, [0.5; 3]);
        assert_eq!(dark, [0.0; 3]);
    }

    fn read_all(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, bpp: u32) -> Vec<u8> {
        texset::read_level(device, queue, tex, 0, bpp).1
    }

    /// A 64 texel stack through a file and back: a painted layer with a mask in a folder, a
    /// fill, and a filter that has to be left out.
    #[test]
    fn a_stack_round_trips_through_a_file() {
        let (device, queue) = gpu();
        // UMBER_PSD_SIZE and UMBER_PSD_KEEP make the files at another size and keep them, for
        // opening in Krita.
        let n = std::env::var("UMBER_PSD_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(64u32);
        let count = (n * n) as usize;
        // Painted: a colour gradient covering the middle, roughness 0.25 over the left half.
        let colour: Vec<u8> = (0..count).flat_map(|i| {
            let (x, y) = (i as u32 % n, i as u32 / n);
            if (16..48).contains(&x) && (8..40).contains(&y) { [(x * 4) as u8, (y * 4) as u8, 90, 255] } else { [0; 4] }
        }).collect();
        let rough = half::f16::from_f32(0.25).to_le_bytes();
        let material: Vec<u8> = (0..count).flat_map(|_| [rough[0], rough[1], 0, 0, 0, 0, 0, 0]).collect();
        let coverage: Vec<u8> = (0..count).flat_map(|i| [if (i as u32 % n) < 32 { 255 } else { 0 }, 0, 0, 0]).collect();
        let none = vec![0u8; count * 4];
        let mut paint = Layer::paint_from("Rust", PaintPixels::upload(&device, &queue, n, [&colour, &material, &coverage, &none, &none, &none, &none]));
        paint.blend = BlendMode::Multiply;
        paint.opacity = 0.5;
        paint.in_folder = true;
        let mask: Vec<u8> = (0..count).map(|i| (i % 256) as u8).collect();
        paint.mask = Some(Rc::new(texset::Mask::upload_grey(&device, &queue, n, &mask)));
        let mut folder = Layer::folder("Wear");
        folder.blends_alone = true;
        folder.blend = BlendMode::Screen;
        folder.visible = false;
        let fill = Layer::fill("Base", Fill { colour: Color32::from_rgb(10, 200, 30), rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL });
        let blur = Layer::filter(texset::Filter::new(texset::FilterKind::Blur));
        // A second folder that passes through, closed, around a layer with nothing on it.
        let mut dust = Layer::paint(&device, "Dust", n);
        dust.in_folder = true;
        let mut pass = Layer::folder("Pass");
        pass.collapsed = true;
        let stack = vec![fill, paint, folder, blur, dust, pass];

        let (items, notes) = items(&stack);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("Blur"), "{notes:?}");
        let keep = std::env::var_os("UMBER_PSD_KEEP").map(std::path::PathBuf::from);
        let dir = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("umber-psd-test-{}", std::process::id())));
        std::fs::create_dir_all(&dir).expect("temp folder");

        for map in [Map::Colour, Map::Rough] {
            let path = dir.join(format!("{}.psd", map.name()));
            let flat = vec![128u8; count * 3];
            let t = std::time::Instant::now();
            write_file(&device, &queue, &path, n, map, &items, &flat).expect("writes");
            eprintln!("wrote {} at {n} in {:?}", path.display(), t.elapsed());
            let psd = psd::read(std::fs::read(&path).expect("file")).expect("reads");
            let names: Vec<&str> = psd.layers.iter().map(|l| l.name.as_str()).collect();
            assert_eq!(names, ["Base", "</Layer group>", "Rust", "Wear", "</Layer group>", "Dust", "Pass"], "{map:?}");
            assert_eq!(psd.layers[2].blend, *b"mul ");
            assert_eq!(psd.layers[2].opacity, 128);
            assert_eq!(psd.layers[3].blend, *b"scrn");
            assert!(!psd.layers[3].visible);
            assert_eq!(psd.layers[3].section, Section::Open);

            let (layers, notes) = prepare(&device, &queue, &psd, map, n).expect("prepares");
            assert!(notes.is_empty(), "{notes:?}");
            let made: Vec<texset::Layer> = layers.into_iter().map(|p| p.into_layer(&device, &queue, n)).collect();
            assert_eq!(made.len(), 5);
            assert!(made[3].in_folder && made[4].is_folder() && !made[4].blends_alone && made[4].collapsed);
            assert!(made[3].swatch.is_none(), "an empty layer has no swatch");
            assert_eq!(made[0].name, "Base");
            assert!(made[1].in_folder && made[2].is_folder() && made[2].blends_alone && !made[2].visible);
            assert_eq!(made[1].blend, BlendMode::Multiply);
            assert!((made[1].opacity - 0.5).abs() < 0.01);
            // The mask came back as it went.
            let got_mask = read_all(&device, &queue, &made[1].mask.as_ref().expect("mask").texture, 1);
            assert_eq!(got_mask, mask);
            let p = made[1].pixels.as_ref().expect("paint");
            let at = |x: u32, y: u32| ((y * n + x) as usize, read_texel(&device, &queue, &p.color, x, y, 4));
            if map == Map::Colour {
                assert_eq!(at(20, 10).1, [80, 40, 90, 255]);
                assert_eq!(at(2, 2).1[3], 0, "outside the paint stays clear");
                // The fill came back as a layer of its own colour.
                let f = made[0].pixels.as_ref().expect("fill as paint");
                assert_eq!(read_texel(&device, &queue, &f.color, 5, 5, 4), [10, 200, 30, 255]);
            } else {
                let mat = read_texel(&device, &queue, &p.mat, 5, 5, 8);
                let r = texset::f16_to_f32(mat[0], mat[1]);
                assert!((r - 0.25).abs() < 0.01, "roughness {r}");
                assert_eq!(read_texel(&device, &queue, &p.cov, 5, 5, 4)[0], 255);
                assert_eq!(read_texel(&device, &queue, &p.cov, 50, 5, 4)[0], 0, "right half isn't covered");
                assert_eq!(read_texel(&device, &queue, &p.color, 20, 10, 4)[3], 0, "colour isn't covered by a roughness file");
            }
        }
        if keep.is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
