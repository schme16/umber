//! The brush engine: projection painting into paint layers and layer masks.
//!
//! A stroke starts by copying the layer it paints into `base` and clearing the stroke buffer.
//! Each frame the app turns pointer movement into dabs (screen-space ellipses) and
//! [`BrushEngine::paint`] draws the mesh in UV space so every texel tests itself against them
//! (see `shaders/brush.wgsl`). The shader marks the undo tiles it touches; when the stroke ends,
//! [`BrushEngine::end`] reads those marks back and saves the touched tiles of `base` as one undo
//! step.

use std::ops::Range;

use eframe::egui_wgpu::wgpu;
use glam::{Mat4, Vec3};

use crate::texset::{self, TileSnapshot, TILE};

/// Dabs per draw. A frame with more (a fast stroke with a tiny brush) draws several times.
const DABS_PER_PASS: usize = 512;
/// Tiles in a texture `size` square.
fn tile_count(size: u32) -> usize {
    ((size / TILE).max(1) * (size / TILE).max(1)) as usize
}

/// Tiles the stroke's copy has room for to begin with; it doubles as a stroke reaches more.
const START_SLOTS: u32 = 32;
/// A tile the stroke's copy doesn't hold.
const NO_SLOT: u32 = u32::MAX;

/// What a stroke needs at the size of the texture it paints: each set has its own, so these
/// are made again whenever a stroke starts on a set of another size.
struct Sized {
    size: u32,
    /// Tiles the stroke has painted, then one more: set when it reached a texel in a tile its
    /// copy doesn't hold (which it leaves alone; see [`BrushEngine::missed`]).
    tiles: wgpu::Buffer,
    /// Tiles marked since the compositor last looked (see [`BrushEngine::frame_marks`]).
    frame_tiles: wgpu::Buffer,
    tiles_read: wgpu::Buffer,
    /// Where the copy keeps each tile: its slot, or [`NO_SLOT`]. The GPU's, and ours.
    slots: wgpu::Buffer,
    slot_of: Vec<u32>,
    /// The tile in each slot, in order.
    placed: Vec<u32>,
    copy: TileCopy,
    /// The copy couldn't grow, for want of video memory, this stroke.
    stuck: bool,
}

impl Sized {
    fn new(device: &wgpu::Device, size: u32) -> Self {
        let buffer = |label, len: usize, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: (len * 4) as u64, usage, mapped_at_creation: false });
        let n = tile_count(size);
        let tiles = buffer("stroke tiles", n + 1, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC);
        let frame_tiles = buffer("stroke tiles this frame", n, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let tiles_read = buffer("stroke tiles readback", n + 1, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let slots = buffer("stroke copy slots", n, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        Self { size, tiles, frame_tiles, tiles_read, slots, slot_of: vec![NO_SLOT; n], placed: Vec::new(), copy: TileCopy::new(device, size), stuck: false }
    }

    /// Tiles across.
    fn across(&self) -> u32 {
        (self.size / TILE).max(1)
    }

    /// Where `tile` (an index) is in the layer, in tiles.
    fn tile_at(&self, tile: u32) -> [u32; 2] {
        [tile % self.across(), tile / self.across()]
    }

    /// Forget every tile: a new stroke.
    fn clear(&mut self, queue: &wgpu::Queue) {
        self.slot_of.fill(NO_SLOT);
        self.placed.clear();
        self.stuck = false;
        queue.write_buffer(&self.slots, 0, bytemuck::cast_slice(&self.slot_of));
        queue.write_buffer(&self.tiles, 0, &vec![0u8; (tile_count(self.size) + 1) * 4]);
        queue.write_buffer(&self.frame_tiles, 0, &vec![0u8; tile_count(self.size) * 4]);
    }

    /// Copy the tiles in `tiles` the stroke hasn't reached before from `targets` (`mask`: a
    /// mask's one) into the copy, before anything paints them.
    /// Returns false when there wasn't the video memory to copy them all: the rest are left
    /// unpainted.
    fn take(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, targets: &[(wgpu::Texture, u32)], mask: bool, tiles: impl Iterator<Item = u32>) -> bool {
        let first = self.placed.len();
        let new: Vec<u32> = tiles.filter(|t| self.slot_of[*t as usize] == NO_SLOT).collect();
        if new.is_empty() {
            return true;
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke copy") });
        let need = (first + new.len()) as u32;
        let room = if self.stuck { self.copy.cols * self.copy.rows } else { self.copy.grow(device, queue, &mut enc, need) };
        // Out of room once, the stroke doesn't try again on every frame after.
        self.stuck |= room < need;
        let fits = (room as usize).saturating_sub(first).min(new.len());
        for &t in &new[..fits] {
            self.slot_of[t as usize] = self.placed.len() as u32;
            self.placed.push(t);
        }
        for (slot, &t) in self.placed.iter().enumerate().skip(first) {
            let at = self.tile_at(t);
            for ((tex, _), base) in targets.iter().zip(self.copy.bases(targets, mask)) {
                enc.copy_texture_to_texture(tile_copy(tex, at), tile_copy(base, self.copy.at(slot as u32)), tile_extent());
            }
        }
        queue.write_buffer(&self.slots, 0, bytemuck::cast_slice(&self.slot_of));
        queue.submit([enc.finish()]);
        fits == new.len()
    }

    /// Put every tile the copy holds back into `targets`.
    fn put_back(&self, enc: &mut wgpu::CommandEncoder, targets: &[(wgpu::Texture, u32)], mask: bool) {
        for (slot, &t) in self.placed.iter().enumerate() {
            for ((tex, _), base) in targets.iter().zip(self.copy.bases(targets, mask)) {
                enc.copy_texture_to_texture(tile_copy(base, self.copy.at(slot as u32)), tile_copy(tex, self.tile_at(t)), tile_extent());
            }
        }
    }
}

/// The stroke's copy of the tiles it has reached, as they were when it started, packed into
/// slots `cols` tiles across, row after row; and the stroke's own value for each of their
/// texels, packed the same way.
struct TileCopy {
    cols: u32,
    rows: u32,
    stroke: (wgpu::Texture, wgpu::TextureView),
    /// Colour, material, coverage, alpha, effects, anisotropy and transmission, then which live
    /// material shows (see [`crate::live::LayerIds`]), each made when a stroke first paints a
    /// layer with it.
    base: [Option<(wgpu::Texture, wgpu::TextureView)>; 8],
    /// A mask's, made when a stroke first paints a mask.
    mask: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl TileCopy {
    fn new(device: &wgpu::Device, size: u32) -> Self {
        let cols = (size / TILE).max(1);
        Self::with_rows(device, cols, Self::rows_for(cols, 0))
    }

    fn with_rows(device: &wgpu::Device, cols: u32, rows: u32) -> Self {
        Self { cols, rows, stroke: Self::stroke_texture(device, cols, rows), base: Default::default(), mask: None }
    }

    /// Rows enough for `slots`, and never fewer than [`START_SLOTS`] fill.
    fn rows_for(cols: u32, slots: u32) -> u32 {
        slots.max(START_SLOTS).div_ceil(cols).clamp(1, cols)
    }

    fn texture(device: &wgpu::Device, label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages, cols: u32, rows: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let t = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: cols * TILE, height: rows * TILE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let v = t.create_view(&Default::default());
        (t, v)
    }

    fn stroke_texture(device: &wgpu::Device, cols: u32, rows: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        Self::texture(device, "stroke", wgpu::TextureFormat::R32Float, usage, cols, rows)
    }

    const LABELS: [&str; 8] = ["stroke copy colour", "stroke copy material", "stroke copy coverage", "stroke copy alpha", "stroke copy effects", "stroke copy anisotropy", "stroke copy transmission", "stroke copy live materials"];
    /// Where the live materials' copy is in `base`.
    const IDS: usize = 7;

    fn format(i: usize) -> wgpu::TextureFormat {
        texset::PAINT_FORMATS.get(i).copied().unwrap_or(crate::live::IDS_FORMAT)
    }
    const USAGE: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST).union(wgpu::TextureUsages::COPY_SRC);

    /// Make the copies `n` targets need (a mask's own when `mask`), and the live materials'
    /// when `ids`, if they aren't made yet. False when there wasn't the video memory.
    fn ensure(&mut self, device: &wgpu::Device, n: usize, mask: bool, ids: bool) -> bool {
        let (cols, rows) = (self.cols, self.rows);
        let had = self.base.each_ref().map(Option::is_some);
        let made = in_memory(device, || {
            if mask {
                self.mask.get_or_insert_with(|| Self::texture(device, "stroke copy mask", texset::MASK_FORMAT, Self::USAGE, cols, rows));
                return;
            }
            for (i, b) in self.base.iter_mut().enumerate().take(n.min(Self::IDS)) {
                b.get_or_insert_with(|| Self::texture(device, Self::LABELS[i], Self::format(i), Self::USAGE, cols, rows));
            }
            if ids {
                self.base[Self::IDS].get_or_insert_with(|| Self::texture(device, Self::LABELS[Self::IDS], Self::format(Self::IDS), Self::USAGE, cols, rows));
            }
        });
        if made.is_none() {
            // What was just made isn't to be used: made again next time.
            if mask {
                self.mask = None;
            }
            for (b, was) in self.base.iter_mut().zip(had) {
                if !was {
                    *b = None;
                }
            }
        }
        made.is_some()
    }

    /// The copy of each of `targets` (a mask's own when `mask`): a layer's maps in order, and
    /// its live materials last if it has them.
    fn bases(&self, targets: &[(wgpu::Texture, u32)], mask: bool) -> Vec<&wgpu::Texture> {
        if mask {
            return self.mask.iter().map(|(t, _)| t).collect();
        }
        targets
            .iter()
            .enumerate()
            .filter_map(|(i, (t, _))| self.base[if t.format() == crate::live::IDS_FORMAT { Self::IDS } else { i }].as_ref())
            .map(|(t, _)| t)
            .collect()
    }

    /// Video memory taken.
    fn bytes(&self) -> u64 {
        let texels = (self.cols * self.rows * TILE * TILE) as u64;
        let held = self.base.iter().enumerate().filter(|(_, b)| b.is_some()).map(|(i, _)| Self::format(i).block_copy_size(None).unwrap_or(4) as u64);
        texels * (4 + held.sum::<u64>() + self.mask.is_some() as u64)
    }

    /// Where `slot` is, in tiles.
    fn at(&self, slot: u32) -> [u32; 2] {
        [slot % self.cols, slot / self.cols]
    }

    /// Make room for `slots`, keeping what's held, and say how many there's room for: fewer
    /// when there wasn't the video memory. Room doubles up to half the texture, then goes
    /// straight to the whole of it: a stroke reaching a third of the tiles holds half, not
    /// all, and while it grows the old copy and the new are both held, never more than one
    /// and a half whole copies. When even that doesn't fit, the copy waits in main memory
    /// while the new one is made.
    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, slots: u32) -> u32 {
        let cols = self.cols;
        if slots <= cols * self.rows {
            return cols * self.rows;
        }
        let mut rows = self.rows.max(1);
        while cols * rows < slots && rows < cols {
            rows = if rows * 2 <= cols / 2 { rows * 2 } else { cols };
        }
        // Short of memory, as much room as there is.
        let tries: Vec<u32> = std::iter::successors(Some(rows), |r| Some(r / 2)).take_while(|r| *r > self.rows).collect();
        let Some((made, rows)) = tries.iter().find_map(|&r| self.make(device, r).map(|m| (m, r))) else {
            // A big copy set aside holds up a frame, but a stroke that stopped short would leave
            // the rest of its tiles unpainted.
            return self.grow_through_memory(device, queue, &tries);
        };
        let held = wgpu::Extent3d { width: cols * TILE, height: self.rows * TILE, depth_or_array_layers: 1 };
        for (old, new) in self.textures().into_iter().zip(&made) {
            enc.copy_texture_to_texture(old.as_image_copy(), new.0.as_image_copy(), held);
        }
        self.put(made, rows);
        cols * rows
    }

    /// Every texture held, the stroke's first.
    fn textures(&self) -> Vec<&wgpu::Texture> {
        std::iter::once(&self.stroke).chain(self.base.iter().flatten()).chain(self.mask.iter()).map(|(t, _)| t).collect()
    }

    /// New textures `rows` high for those held, in the same order, or `None` when there
    /// isn't the video memory.
    fn make(&self, device: &wgpu::Device, rows: u32) -> Option<Vec<(wgpu::Texture, wgpu::TextureView)>> {
        let cols = self.cols;
        #[cfg(test)]
        if tests::ROOM_ROWS.get().is_some_and(|room| self.rows + rows > room) {
            return None;
        }
        in_memory(device, || {
            let mut made = vec![Self::stroke_texture(device, cols, rows)];
            for (i, b) in self.base.iter().enumerate() {
                if b.is_some() {
                    made.push(Self::texture(device, Self::LABELS[i], Self::format(i), Self::USAGE, cols, rows));
                }
            }
            if self.mask.is_some() {
                made.push(Self::texture(device, "stroke copy mask", texset::MASK_FORMAT, Self::USAGE, cols, rows));
            }
            made
        })
    }

    /// Hold `made` (from [`Self::make`]) in place of what's held.
    fn put(&mut self, made: Vec<(wgpu::Texture, wgpu::TextureView)>, rows: u32) {
        let mut made = made.into_iter();
        self.stroke = made.next().expect("the stroke's first");
        for b in self.base.iter_mut().filter(|b| b.is_some()) {
            *b = made.next();
        }
        if self.mask.is_some() {
            self.mask = made.next();
        }
        self.rows = rows;
    }

    /// [`Self::grow`] when the old copy and the new don't both fit: read what's held back,
    /// let it go, make the new copy (or the old size again, if that doesn't fit either) and
    /// put it back. Holds up the frame, but only when video memory is that short.
    fn grow_through_memory(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, tries: &[u32]) -> u32 {
        let (cols, old) = (self.cols, self.rows);
        let size = |t: &wgpu::Texture| (t.format().block_copy_size(None).unwrap_or(4), cols * TILE);
        let held = wgpu::Extent3d { width: cols * TILE, height: old * TILE, depth_or_array_layers: 1 };
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke copy aside") });
        let aside: Vec<(wgpu::Buffer, u32)> = self
            .textures()
            .into_iter()
            .map(|t| {
                let (bpp, w) = size(t);
                let row = (w * bpp).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("stroke copy aside"),
                    size: row as u64 * (old * TILE) as u64,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                enc.copy_texture_to_buffer(
                    t.as_image_copy(),
                    wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(old * TILE) } },
                    held,
                );
                (buffer, row)
            })
            .collect();
        queue.submit([enc.finish()]);
        for (b, _) in &aside {
            b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let saved: Vec<(Vec<u8>, u32)> = aside.iter().map(|(b, row)| (b.slice(..).get_mapped_range().map(|m| m.to_vec()).unwrap_or_default(), *row)).collect();
        drop(aside);
        for t in self.textures() {
            t.destroy();
        }
        // Nothing held now.
        self.rows = 0;
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let Some((made, rows)) = tries.iter().chain([&old]).find_map(|&r| self.make(device, r).map(|m| (m, r))) else {
            log::error!("no video memory for the stroke's copy of the layer, even as it was");
            return 0;
        };
        for ((t, _), (bytes, row)) in made.iter().zip(&saved) {
            if !bytes.is_empty() {
                queue.write_texture(t.as_image_copy(), bytes, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(*row), rows_per_image: Some(old * TILE) }, held);
            }
        }
        self.put(made, rows);
        cols * rows
    }
}

/// Run `make`, or `None` when the GPU hadn't the video memory for what it made.
/// (Views of a texture that couldn't be made are invalid too, caught as well.)
fn in_memory<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> Option<T> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let valid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = make();
    let invalid = pollster::block_on(valid.pop());
    match pollster::block_on(memory.pop()).or(invalid) {
        Some(e) => {
            log::warn!("no video memory for the stroke's copy of the layer: {e}");
            None
        }
        None => Some(made),
    }
}

fn tile_copy(tex: &wgpu::Texture, t: [u32; 2]) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: t[0] * TILE, y: t[1] * TILE, z: 0 }, aspect: wgpu::TextureAspect::All }
}

fn tile_extent() -> wgpu::Extent3d {
    wgpu::Extent3d { width: TILE, height: TILE, depth_or_array_layers: 1 }
}

/// Where each tile of a texture lies, for working out before a frame of dabs which tiles they
/// can reach: boxes round the points of the triangles whose UVs reach into the tile, one for
/// each part of the model they're in (a tile often holds small islands from all over it). Made
/// once per mesh, set and size, and for stand-ins.
pub struct TileBoxes {
    size: u32,
    /// Tile, then its box, by part of the model.
    boxes: Vec<(u32, [Vec3; 2])>,
    /// Each part's boxes, and the box round them, to pass over all of them at once.
    parts: Vec<([Vec3; 2], Range<usize>)>,
    /// Tiles some triangle reaches into.
    used: Vec<bool>,
}

/// The model is cut into this many parts along each axis, and each tile gets a box for each
/// part its triangles are in.
const PARTS: f32 = 8.0;

impl TileBoxes {
    /// The boxes of `triangles` (three indices each into `vertices`) in a texture `size` square.
    pub fn new(size: u32, vertices: &[crate::mesh::Vertex], triangles: impl Iterator<Item = [u32; 3]> + Clone) -> Self {
        let n = (size / TILE).max(1);
        let corners = |tri: [u32; 3]| -> Option<[&crate::mesh::Vertex; 3]> {
            let v = [vertices.get(tri[0] as usize)?, vertices.get(tri[1] as usize)?, vertices.get(tri[2] as usize)?];
            v.iter().all(|c| Vec3::from(c.pos).is_finite() && glam::Vec2::from(c.uv).is_finite()).then_some(v)
        };
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for v in triangles.clone().filter_map(corners) {
            for c in v {
                (lo, hi) = (lo.min(c.pos.into()), hi.max(c.pos.into()));
            }
        }
        let cell = ((hi - lo) / PARTS).max(Vec3::splat(1e-6));
        let mut found: std::collections::HashMap<(u32, [u32; 3]), [Vec3; 2]> = std::collections::HashMap::new();
        let mut used = vec![false; (n * n) as usize];
        // A texel's grace, so a triangle that only grazes a tile still counts in it.
        let pad = 1.0 / size as f32;
        for v in triangles.filter_map(corners) {
            let (mut ulo, mut uhi) = (glam::Vec2::splat(f32::MAX), glam::Vec2::splat(f32::MIN));
            let (mut tlo, mut thi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for c in v {
                (ulo, uhi) = (ulo.min(c.uv.into()), uhi.max(c.uv.into()));
                (tlo, thi) = (tlo.min(c.pos.into()), thi.max(c.pos.into()));
            }
            let first = ((ulo - pad) * n as f32).floor().max(glam::Vec2::ZERO);
            let last = ((uhi + pad) * n as f32).floor().min(glam::Vec2::splat((n - 1) as f32));
            if first.x > last.x || first.y > last.y {
                continue;
            }
            let one = first == last;
            for ty in first.y as u32..=last.y as u32 {
                for tx in first.x as u32..=last.x as u32 {
                    // A triangle across several tiles counts in each only the part of it there.
                    let [plo, phi] = if one {
                        [tlo, thi]
                    } else {
                        let lo_uv = glam::Vec2::new(tx as f32, ty as f32) / n as f32 - pad;
                        let Some(b) = clipped_box(v.map(|c| (glam::Vec2::from(c.uv), Vec3::from(c.pos))), lo_uv, lo_uv + 1.0 / n as f32 + 2.0 * pad) else { continue };
                        b
                    };
                    let t = ty * n + tx;
                    used[t as usize] = true;
                    let part = (((plo + phi) * 0.5 - lo) / cell).floor().clamp(Vec3::ZERO, Vec3::splat(PARTS - 1.0)).as_uvec3().to_array();
                    found.entry((t, part)).and_modify(|[l, h]| (*l, *h) = (l.min(plo), h.max(phi))).or_insert([plo, phi]);
                }
            }
        }
        let mut found: Vec<((u32, [u32; 3]), [Vec3; 2])> = found.into_iter().collect();
        found.sort_by_key(|((t, p), _)| (*p, *t));
        let mut parts: Vec<([Vec3; 2], Range<usize>)> = Vec::new();
        for (i, ((_, p), [l, h])) in found.iter().enumerate() {
            match parts.last_mut() {
                Some(([pl, ph], r)) if found[r.start].0.1 == *p => {
                    (*pl, *ph) = (pl.min(*l), ph.max(*h));
                    r.end = i + 1;
                }
                _ => parts.push(([*l, *h], i..i + 1)),
            }
        }
        let boxes = found.into_iter().map(|((t, _), b)| (t, b)).collect();
        Self { size, boxes, parts, used }
    }

    /// The boxes of the triangles in `ranges` of `mesh`'s indices.
    pub fn of_mesh(size: u32, mesh: &crate::mesh::Mesh, ranges: &[Range<u32>]) -> Self {
        let tris = ranges.iter().flat_map(|r| (r.start / 3..r.end / 3).map(|t| t as usize)).filter_map(|t| mesh.indices.get(t * 3..t * 3 + 3)).map(|i| [i[0], i[1], i[2]]);
        Self::new(size, &mesh.vertices, tris)
    }

    /// The boxes of whole triangles, three corners each (stand-ins).
    pub fn of_corners(size: u32, corners: &[crate::mesh::Vertex]) -> Self {
        Self::new(size, corners, (0..corners.len() as u32 / 3).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]))
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    fn across(&self) -> u32 {
        (self.size / TILE).max(1)
    }

    /// Tiles some triangle reaches into.
    fn used(&self) -> impl Iterator<Item = u32> + '_ {
        self.used.iter().enumerate().filter(|(_, u)| **u).map(|(i, _)| i as u32)
    }

    /// Tiles a dab in `dabs` (screen rectangles) can reach, added to `into`. `flat`: the view
    /// places UVs, so a tile is its own square. `mirror`: the mirror images reach too.
    /// `hidden`: leave out boxes behind the surfaces under the dab.
    fn reached(&self, view: &View, flat: bool, mirror: Option<(u32, [f32; 3])>, hidden: Option<&Hidden<'_>>, dabs: &[[f32; 4]], into: &mut [bool]) {
        let n = self.across();
        let all = dabs.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, d| [a[0].min(d[0]), a[1].min(d[1]), a[2].max(d[2]), a[3].max(d[3])]);
        let hits = |[lo, hi]: [Vec3; 2]| match screen_rect(view, lo, hi) {
            None => true,
            Some(r) => {
                overlap(r, all)
                    && dabs.iter().any(|d| {
                        let under = [r[0].max(d[0]), r[1].max(d[1]), r[2].min(d[2]), r[3].min(d[3])];
                        overlap(r, *d) && !hidden.is_some_and(|h| h.behind(lo, hi, under))
                    })
            }
        };
        if flat {
            let pad = 1.0 / self.size as f32;
            for t in self.used() {
                let at = glam::Vec2::new((t % n) as f32, (t / n) as f32);
                into[t as usize] = into[t as usize] || hits([((at / n as f32) - pad).extend(0.0), (((at + 1.0) / n as f32) + pad).extend(0.0)]);
            }
            return;
        }
        // The box, or one of its mirror images.
        let any = |[lo, hi]: [Vec3; 2]| {
            hits([lo, hi])
                || mirror.is_some_and(|(mask, c)| {
                    let (axes, radial) = unpack_symmetry(mask);
                    let c = Vec3::from(c);
                    let turns = radial.map_or(1, |(_, n)| n);
                    // Every image but the box itself: the box's corners carried over, and what they span.
                    (0..turns).flat_map(|j| (0u32..8).map(move |k| (j, k))).filter(|&(j, k)| k & axes == k && (j > 0 || k > 0)).any(|(j, k)| {
                        let (mut l, mut h) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                        for corner in 0..8usize {
                            let p = Vec3::new([lo.x, hi.x][corner & 1], [lo.y, hi.y][(corner >> 1) & 1], [lo.z, hi.z][corner >> 2]);
                            let q = symmetric_image(p, c, k, radial, j);
                            (l, h) = (l.min(q), h.max(q));
                        }
                        hits([l, h])
                    })
                })
        };
        for (whole, range) in &self.parts {
            if !any(*whole) {
                continue;
            }
            for &(t, b) in &self.boxes[range.clone()] {
                if !into[t as usize] {
                    into[t as usize] = any(b);
                }
            }
        }
    }
}

/// The box round the points of the part of a triangle (UV and point at each corner) whose UVs
/// lie in the rectangle `lo`..`hi`, or `None` when none do.
fn clipped_box(tri: [(glam::Vec2, Vec3); 3], lo: glam::Vec2, hi: glam::Vec2) -> Option<[Vec3; 2]> {
    let mut poly: Vec<(glam::Vec2, Vec3)> = tri.to_vec();
    // Keep the side of each edge of the rectangle where `inside` is at least zero.
    let sides: [&dyn Fn(glam::Vec2) -> f32; 4] = [&|p| p.x - lo.x, &|p| hi.x - p.x, &|p| p.y - lo.y, &|p| hi.y - p.y];
    for inside in sides {
        let mut out = Vec::with_capacity(poly.len() + 2);
        for (k, &a) in poly.iter().enumerate() {
            let b = poly[(k + 1) % poly.len()];
            let (da, db) = (inside(a.0), inside(b.0));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                out.push((a.0.lerp(b.0, t), a.1.lerp(b.1, t)));
            }
        }
        poly = out;
        if poly.is_empty() {
            return None;
        }
    }
    Some(poly.iter().fold([Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)], |[l, h], (_, p)| [l.min(*p), h.max(*p)]))
}

/// Where the box `lo`..`hi` lands on screen, in viewport pixels, with a little to spare; `None`
/// when part of it is behind the eye, so it could land anywhere.
fn screen_rect(view: &View, lo: Vec3, hi: Vec3) -> Option<[f32; 4]> {
    let spare = (hi - lo) * 1e-4 + Vec3::splat(1e-6);
    let (lo, hi) = (lo - spare, hi + spare);
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let size = [view.size[0].max(1) as f32, view.size[1].max(1) as f32];
    for k in 0..8 {
        let c = Vec3::new(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z });
        let cp = view.view_proj * c.extend(1.0);
        if cp.w <= 1e-6 || !cp.is_finite() {
            return None;
        }
        let (x, y) = ((cp.x / cp.w * 0.5 + 0.5) * size[0], (0.5 - cp.y / cp.w * 0.5) * size[1]);
        r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
    }
    Some(r)
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// The screen rectangle a dab can paint in, with room to spare for the GPU placing texels a
/// little differently from the CPU. A square one (a stamp's, a decal's) reaches past its
/// radius into its corners.
fn dab_rect(d: &Dab, square: bool) -> [f32; 4] {
    let r = d.radius.max(0.5) * d.squash.max(1.0) * if square { std::f32::consts::SQRT_2 } else { 1.0 } + 2.0;
    [d.center[0] - r, d.center[1] - r, d.center[0] + r, d.center[1] + r]
}

const DIST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Dab {
    /// Viewport pixels.
    pub center: [f32; 2],
    /// Unit vector along the ellipse's squashed axis.
    pub axis: [f32; 2],
    /// Pixels.
    pub radius: f32,
    /// 1 is round; smaller flattens the dab along `axis`.
    pub squash: f32,
    /// The most this dab can add to the stroke, 0..1.
    pub strength: f32,
    /// How far each dab moves a texel towards `strength`, 0..1.
    pub flow: f32,
    /// The stamp's turn on screen as cosine and sine (see [`Paint::stamped`]).
    pub turn: [f32; 2],
    pub _pad: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Paint = 0,
    Erase = 1,
    Fill = 2,
    /// A fill that erases: everything the selection allows, at once.
    Clear = 3,
}

/// What a stroke lays down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub mode: Mode,
    /// sRGB colour, 0..1. For masks only red counts (the grey value).
    pub colour: [f32; 3],
    /// Roughness, metalness, height.
    pub material: [f32; 3],
    /// Colour, roughness, metalness, height.
    pub channels: [bool; 4],
    /// Glow: how strongly the paint lays down light of its own colour, 0 to 1, when the brush
    /// paints glow (`None` leaves glow as it is).
    pub glow: Option<f32>,
    /// Alpha: how solid the paint leaves the surface, 0 (see-through) to 1, when the brush
    /// paints alpha (`None` leaves it as it is).
    pub alpha: Option<f32>,
    /// Clear coat: how much glossy varnish the paint lays over the surface, 0 to 1, when the
    /// brush paints coat (`None` leaves it as it is).
    pub coat: Option<f32>,
    /// Sheen: the soft rim cloth and velvet have, 0 to 1 (`None` leaves it as it is).
    pub sheen: Option<f32>,
    /// Subsurface: light passing into the surface and out softened, 0 to 1 (`None` leaves it).
    pub subsurface: Option<f32>,
    /// Anisotropy: highlights stretched across a grain running the way the stroke goes, as in
    /// brushed metal, hair and satin, 0 to 1 (`None` leaves it).
    pub aniso: Option<f32>,
    /// Transmission: how much light passes through the surface instead of stopping at it, as in
    /// glass, water and frosted plastic, 0 to 1 (`None` leaves it).
    pub transmission: Option<f32>,
    pub hardness: f32,
    /// Fill mode only: the coverage the fill lays down.
    pub fill_opacity: f32,
    /// Paint with the brush texture (see [`BrushEngine::set_texture`]) instead of `colour`.
    pub texture: Option<TexturePaint>,
    /// Dabs are the stamp (see [`BrushEngine::set_stamp`]) rather than round.
    pub stamped: bool,
    /// The stroke shows through the grain (see [`BrushEngine::set_grain`]).
    pub grain: Option<GrainPaint>,
    /// One dab lays the decal (see [`BrushEngine::set_decal`]) across its square, in place of
    /// the colour, the texture and the tip.
    pub decal: bool,
    /// Dabs are solid squares (stretched by their squash into rectangles), for selecting.
    pub square: bool,
    /// Paint what the view showed (see [`BrushEngine::set_source`]) this many viewport pixels
    /// away, instead of the brush's colour: cloning and smudging.
    pub source: Option<[f32; 2]>,
    /// Smear the source along `source` rather than copying it from there.
    pub smear: bool,
    /// Soften what the view showed (see [`BrushEngine::set_source`]): the radius, in viewport
    /// pixels, of the blur laid down in place of the brush's colour.
    pub blur: Option<f32>,
    /// A gradient across the view in place of the colour: every texel takes the colour at its
    /// place on screen. Lay with one dab as big as the view.
    pub gradient: Option<Gradient>,
    /// Paint the mirror images too: across each axis in the mask (x 1, y 2, z 4) through the
    /// point given, and every combination of them, so x and z together paint four ways. The
    /// mask also carries a turn round an axis (see [`symmetry_mask`]): that many copies of the
    /// stroke, evenly round it through the same point, and mirrored too if axes are chosen.
    pub mirror: Option<(u32, [f32; 3])>,
}

/// The symmetry as one number for [`Paint::mirror`] and the shader: the mirrored axes in the
/// low three bits (x 1, y 2, z 4), then the axis a turn goes round plus one (0 for no turn) in
/// two bits, then the number of copies, 2 to 31, in five.
pub fn symmetry_mask(axes: u32, radial: Option<(usize, u32)>) -> u32 {
    axes & 7 | radial.filter(|&(a, n)| a < 3 && n >= 2).map_or(0, |(a, n)| ((a as u32 + 1) << 3) | (n.min(31) << 5))
}

/// The mirrored axes and the turn (axis, copies) a [`symmetry_mask`] holds.
fn unpack_symmetry(mask: u32) -> (u32, Option<(usize, u32)>) {
    let axis = (mask >> 3) & 3;
    (mask & 7, (axis > 0).then(|| (axis as usize - 1, (mask >> 5) & 31)))
}

/// Where `p` lands in one image of the symmetry: mirrored across the axes of `k` (a mask),
/// then turned `turn` steps of the way round, both through `centre`.
pub fn symmetric_image(p: Vec3, centre: Vec3, k: u32, radial: Option<(usize, u32)>, turn: u32) -> Vec3 {
    let mut q = p;
    for a in 0..3 {
        if k & (1 << a) != 0 {
            q[a] = 2.0 * centre[a] - q[a];
        }
    }
    if let (Some((axis, n)), true) = (radial, turn > 0) {
        let (s, c) = (std::f32::consts::TAU * turn as f32 / n as f32).sin_cos();
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let (du, dv) = (q[u] - centre[u], q[v] - centre[v]);
        q[u] = centre[u] + du * c - dv * s;
        q[v] = centre[v] + du * s + dv * c;
    }
    q
}

/// A gradient laid across the view, from `from` to `to` (viewport pixels): from the paint's
/// colour to `colour_to`, or out to nothing with `fade`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub from: [f32; 2],
    pub to: [f32; 2],
    /// Rings round `from`, out to `to`, rather than a band across.
    pub radial: bool,
    pub colour_to: [f32; 3],
    /// The far end is see-through rather than `colour_to`.
    pub fade: bool,
}

/// How the grain is laid on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainPaint {
    /// Size of one repeat in model units.
    pub tile: f32,
    /// 0..1: how bare the grain's low points stay.
    pub depth: f32,
}

/// How the brush texture is laid on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexturePaint {
    pub projection: crate::brush_texture::Projection,
    /// Size of one repeat: model units (surface), UV units (UV) or physical pixels (view).
    pub tile: f32,
    /// Radians.
    pub rotation: f32,
    /// Shift across and up, in repeats.
    pub offset: [f32; 2],
    /// Laid in hexagons taken from different places in the texture, so its repeats don't
    /// show as a grid.
    pub break_up: bool,
}

/// Where the camera is, for projecting texels onto the screen.
#[derive(Clone, Copy)]
pub struct View {
    pub view_proj: Mat4,
    pub eye: Vec3,
    /// Viewport size in physical pixels.
    pub size: [u32; 2],
    /// Projecting straight along this direction (towards the eye), as a decal does, rather
    /// than spreading out from the eye.
    pub along: Option<Vec3>,
    /// `view_proj` places UVs rather than the model's points: painting on the texture laid
    /// flat, where nothing hides anything.
    pub flat: bool,
}

/// The mesh to draw: shared buffers and the index ranges of the texture set being painted.
pub struct MeshDraw<'a> {
    pub vertices: &'a wgpu::Buffer,
    pub indices: &'a wgpu::Buffer,
    pub ranges: Vec<Range<u32>>,
    /// Paint only these triangles (an index buffer and its index count). The whole mesh still
    /// hides what's behind it.
    pub only: Option<(&'a wgpu::Buffer, u32)>,
    /// The model is longer front to back than across, so a surface texture's rows on its top
    /// and bottom run front to back too and carry on from its long sides.
    pub long_z: bool,
    /// Stand-ins, drawn after the rest (a vertex buffer of whole triangles and its vertex
    /// count): each paints its own texels (its UVs) but is placed on screen by its positions,
    /// unhidden and always facing the brush. A decal wrapping over a rounded edge unfolds the
    /// faces past it into its plane; in the flat view, the faces across a seam sit beside it.
    pub stand_ins: Option<(&'a wgpu::Buffer, u32)>,
    /// Where each tile of the texture lies on the model (see [`TileBoxes::of_mesh`]), so a
    /// stroke copies only the tiles its dabs can reach. `None` copies every tile.
    pub reach: Option<&'a TileBoxes>,
    /// The same for the stand-ins; `None` while there are stand-ins copies every tile.
    pub stand_in_reach: Option<&'a TileBoxes>,
    /// The index ranges that hide what's behind them from the brush; `None`: the whole mesh
    /// does. With parts hidden, only what's shown does.
    pub occluders: Option<Vec<Range<u32>>>,
}

/// What a stroke paints into.
pub enum Target<'a> {
    Layer(&'a texset::PaintPixels),
    Mask(&'a texset::Mask),
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    target: [f32; 4],
    colour: [f32; 4],
    material: [f32; 4],
    channels: [f32; 4],
    shape: [f32; 4],
    tex: [f32; 4],
    tip: [f32; 4],
    along: [f32; 4],
    /// The texture's shift, in repeats; then 1 when the brush paints glow, and alpha.
    shift: [f32; 4],
    /// The mirror's centre, then its axes as a mask (0 for none).
    mirror: [f32; 4],
    /// 1 when the brush paints clear coat, then how much; then the sheen and the subsurface
    /// it paints, -1 for none.
    coat: [f32; 4],
    /// The anisotropy it paints (-1 for none), then the stroke's way on screen (zero: along U).
    aniso: [f32; 4],
    /// 1 while drawing [`MeshDraw::stand_ins`].
    stand_in: [f32; 4],
    /// The texture's tiles across, the copy's tiles across, and where in the tile marks the
    /// missed flag is.
    copy: [f32; 4],
    /// A gradient's two ends in viewport pixels, and its far colour.
    gradient: [f32; 4],
    gradient_to: [f32; 4],
    /// The live material the stroke lays (see [`BrushEngine::set_live`]).
    live: [u32; 4],
    /// The brush texture's grain: 0 none, 1 along U, 2 along V.
    grain: [f32; 4],
}

struct Active {
    mask: bool,
    /// The painted layer's alpha, effects and anisotropy, which the stroke makes if it paints
    /// them and the layer has none yet.
    extras: Option<texset::ExtrasCell>,
    /// The textures being painted, with bytes per texel: the live materials last if `ids`.
    targets: Vec<(wgpu::Texture, u32)>,
    views: Vec<wgpu::TextureView>,
    /// The layer says which live material each texel shows (see [`crate::live::LayerIds`]).
    ids: bool,
}

struct DistTarget {
    size: [u32; 2],
    view_proj: [f32; 16],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// The farthest distance in each block, worked out from `color` to read back.
    far: wgpu::Texture,
    far_bg: wgpu::BindGroup,
    /// The distances on their way back, for working out which tiles are hidden (with how many
    /// bytes a row and whether they've arrived), then what's made of them.
    readback: Option<(wgpu::Buffer, u32, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    farthest: Option<Farthest>,
}

/// The farthest surface the brush's distance buffer has in each block of the view, for blocks
/// of 4 pixels and every doubling of that: a box nearer than none of them can't be painted.
struct Farthest {
    size: [u32; 2],
    levels: Vec<([u32; 2], Vec<f32>)>,
}

/// Pixels along the side of the smallest block, as a power of two.
const FAR_BLOCK: u32 = 2;

/// The farthest surface in each 4 x 4 block of the brush's distance buffer.
const FAR_SHADER: &str = "
@group(0) @binding(0) var dist: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(dist)) - vec2<i32>(1);
    let base = vec2<i32>(floor(at.xy)) * 4;
    var far = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            far = max(far, textureLoad(dist, min(base + vec2<i32>(x, y), last), 0).r);
        }
    }
    return vec4<f32>(far, 0.0, 0.0, 0.0);
}
";

impl Farthest {
    /// Blocks across and down a view `size` pixels.
    fn blocks(size: [u32; 2]) -> [u32; 2] {
        [size[0].div_ceil(1 << FAR_BLOCK), size[1].div_ceil(1 << FAR_BLOCK)]
    }

    /// From the farthest surface in each smallest block of a view `size` pixels, as the GPU
    /// worked them out (see `FAR_SHADER`): rows `row` bytes apart.
    fn new(size: [u32; 2], bytes: &[u8], row: u32) -> Self {
        let first = Self::blocks(size);
        let mut base = Vec::with_capacity((first[0] * first[1]) as usize);
        for y in 0..first[1] {
            base.extend_from_slice(bytemuck::cast_slice::<u8, f32>(&bytes[(y * row) as usize..(y * row + first[0] * 4) as usize]));
        }
        let mut levels = vec![(first, base)];
        while let Some(([lw, lh], last)) = levels.last().filter(|([lw, lh], _)| *lw > 1 || *lh > 1) {
            let next = [lw.div_ceil(2), lh.div_ceil(2)];
            let mut v = vec![0f32; (next[0] * next[1]) as usize];
            for y in 0..*lh {
                for x in 0..*lw {
                    let o = &mut v[((y / 2) * next[0] + x / 2) as usize];
                    *o = o.max(last[(y * lw + x) as usize]);
                }
            }
            levels.push((next, v));
        }
        Self { size, levels }
    }

    /// The farthest surface in a rectangle of the view (pixels), counting the pixels around it
    /// the brush looks at too.
    fn within(&self, r: [f32; 4]) -> f32 {
        let [w, h] = self.size;
        let x0 = (r[0] - 2.0).floor().clamp(0.0, (w - 1) as f32) as u32;
        let y0 = (r[1] - 2.0).floor().clamp(0.0, (h - 1) as f32) as u32;
        let x1 = (r[2] + 2.0).ceil().clamp(0.0, (w - 1) as f32) as u32;
        let y1 = (r[3] + 2.0).ceil().clamp(0.0, (h - 1) as f32) as u32;
        // The finest level where the rectangle spans no more than two blocks each way.
        for (k, ([lw, _], v)) in self.levels.iter().enumerate() {
            let shift = FAR_BLOCK + k as u32;
            let (cx0, cx1, cy0, cy1) = (x0 >> shift, x1 >> shift, y0 >> shift, y1 >> shift);
            if cx1 - cx0 <= 1 && cy1 - cy0 <= 1 {
                let mut far = 0f32;
                for cy in cy0..=cy1 {
                    for cx in cx0..=cx1 {
                        far = far.max(v[(cy * lw + cx) as usize]);
                    }
                }
                return far;
            }
        }
        f32::MAX
    }
}

/// What hides what from the brush, for leaving out tiles it can't reach.
struct Hidden<'a> {
    farthest: &'a Farthest,
    eye: Vec3,
    /// A decal's direction towards the eye: distances are along it.
    along: Option<Vec3>,
}

impl Hidden<'_> {
    /// Whether all of the box `lo`..`hi` lies behind the surfaces in the rectangle `r` of the
    /// view, by more than the brush's own allowance (see `visible` in brush.wgsl).
    fn behind(&self, lo: Vec3, hi: Vec3, r: [f32; 4]) -> bool {
        let near = match self.along {
            Some(a) => (0..8).map(|k| a.dot(self.eye - Vec3::new([lo.x, hi.x][k & 1], [lo.y, hi.y][(k >> 1) & 1], [lo.z, hi.z][k >> 2]))).fold(f32::MAX, f32::min),
            None => self.eye.distance(self.eye.clamp(lo, hi)),
        };
        near * 0.99 - 1e-4 > self.farthest.within(r)
    }
}

/// How much strokes have copied, for the benchmark.
#[derive(Clone, Copy, Debug, Default)]
pub struct CopyCounts {
    pub strokes: u32,
    /// Tiles copied and painted, over all strokes, and the most one stroke copied.
    pub copied: u64,
    pub painted: u64,
    pub most_copied: u32,
    /// Tiles in the texture the last stroke painted.
    pub of: u32,
    /// Strokes that reached a tile they hadn't copied.
    pub missed: u32,
    /// The most video memory the copy has taken, with the stroke's own values.
    pub most_bytes: u64,
}

/// A stroke's state on one target (see [`BrushEngine::swap_slot`]): a stroke over the border
/// between UDIM tiles paints each tile's texture, each in a slot of its own, the engine
/// working on whichever is swapped in.
pub struct StrokeSlot {
    sized: Sized,
    active: Option<Active>,
    whole_next: bool,
    missed: bool,
    stroke_way: [f32; 2],
    stroke_from: Option<[f32; 2]>,
    live_id: u32,
    locked: bool,
    selection: Option<wgpu::TextureView>,
}

impl StrokeSlot {
    pub fn new(device: &wgpu::Device) -> Self {
        Self { sized: Sized::new(device, texset::size()), active: None, whole_next: true, missed: false, stroke_way: [0.0; 2], stroke_from: None, live_id: 0, locked: false, selection: None }
    }
}

pub struct BrushEngine {
    /// What strokes have copied since this was last reset.
    pub counts: CopyCounts,
    /// A stroke couldn't copy all it reached, for want of video memory, so left some of it
    /// unpainted. For the app to say so (it clears it).
    pub short_of_memory: bool,
    layout: wgpu::BindGroupLayout,
    layer_pipeline: wgpu::RenderPipeline,
    /// For layers with only colour, material and coverage.
    layer3_pipeline: wgpu::RenderPipeline,
    /// The same two, for layers that say which live material each texel shows.
    layer_ids_pipeline: wgpu::RenderPipeline,
    layer3_ids_pipeline: wgpu::RenderPipeline,
    /// The live material this stroke lays (see [`BrushEngine::set_live`]).
    live_id: u32,
    /// This stroke only paints where the layer already has paint (see [`BrushEngine::set_locked`]).
    locked: bool,
    /// Stands in for the live materials' copy while a layer has none.
    no_ids: wgpu::TextureView,
    mask_pipeline: wgpu::RenderPipeline,
    dist_pipeline: wgpu::RenderPipeline,
    far_pipeline: wgpu::RenderPipeline,
    far_layout: wgpu::BindGroupLayout,
    dist_bg: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    dabs: wgpu::Buffer,
    sized: Sized,
    dist: Option<DistTarget>,
    no_dist: wgpu::TextureView,
    /// The brush texture's colour and surface (height, roughness, metalness).
    texture: (wgpu::TextureView, wgpu::TextureView),
    /// Whether the texture's roughness and metalness replace the brush's own.
    texture_maps: [bool; 2],
    /// Whether the brush texture's and the decal's surface alpha is their transmission.
    texture_trans: bool,
    texture_opaque: bool,
    texture_grain: crate::brush_texture::Grain,
    decal_trans: bool,
    /// The brush texture's and the decal's glow, sheen and subsurface, and which of them they
    /// have (see [`crate::brush_texture::Pixels::maps_of_effects`]).
    texture_fx: (wgpu::TextureView, [bool; 4]),
    decal_fx: (wgpu::TextureView, [bool; 4]),
    /// The decal's colour and surface, and whether its roughness and metalness maps paint.
    decal: (wgpu::TextureView, wgpu::TextureView),
    decal_maps: [bool; 2],
    /// The tip's stamp and the grain; a white texel while they're unused.
    stamp: wgpu::TextureView,
    grain: wgpu::TextureView,
    white: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// Clamped at the edges, for decals.
    edge_sampler: wgpu::Sampler,
    active: Option<Active>,
    /// The next composite should cover the whole set (a stroke just started, or was put back).
    whole_next: bool,
    /// The last stroke reached a texel in a tile it hadn't copied (see [`BrushEngine::missed`]).
    missed: bool,
    /// Where strokes can reach (see [`BrushEngine::set_selection`]).
    selection: Option<wgpu::TextureView>,
    /// The picture cloning and smudging paint from.
    source: Option<wgpu::TextureView>,
    /// Which way the stroke runs on screen (unit), for anisotropy's grain; zero until it moves.
    stroke_way: [f32; 2],
    /// Where the stroke's way was last measured from.
    stroke_from: Option<[f32; 2]>,
}

fn whole_layer(mode: Mode) -> bool {
    matches!(mode, Mode::Fill | Mode::Clear)
}

impl BrushEngine {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brush"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/brush.wgsl").into()),
        });

        let frag = wgpu::ShaderStages::FRAGMENT;
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let filterable = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let storage_buffer = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: frag,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("brush layout"),
            entries: &[
                uniform_entry,
                storage_buffer(1, true),
                tex(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: frag,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::ReadWrite,
                        format: wgpu::TextureFormat::R32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                tex(4),
                tex(5),
                tex(6),
                storage_buffer(7, false),
                storage_buffer(19, false),
                storage_buffer(20, true),
                filterable(8),
                filterable(9),
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: frag,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                filterable(11),
                filterable(12),
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: frag,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                filterable(14),
                filterable(15),
                tex(16),
                tex(17),
                tex(18),
                tex(21),
                filterable(22),
                wgpu::BindGroupLayoutEntry {
                    binding: 23,
                    visibility: frag,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        // The distance pass renders into the texture the paint pass reads, so it gets a layout
        // of its own with just the camera.
        let dist_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("brush distance layout"),
            entries: &[uniform_entry],
        });

        let vertex_layout = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<crate::mesh::Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
        })];
        let pipeline = |label, layout: &wgpu::BindGroupLayout, vs, fs, targets: &[Option<wgpu::ColorTargetState>], depth: bool| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                ..Default::default()
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &vertex_layout,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: depth.then(|| wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let out = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let [cf, mf, vf, xf, ef, af, tf] = texset::PAINT_FORMATS;
        let layer_pipeline = pipeline("brush layer", &layout, "vs_uv", "fs_layer", &[out(cf), out(mf), out(vf), out(xf), out(ef), out(af), out(tf)], false);
        let layer3_pipeline = pipeline("brush layer", &layout, "vs_uv", "fs_layer3", &[out(cf), out(mf), out(vf)], false);
        let idf = crate::live::IDS_FORMAT;
        let layer_ids_pipeline = pipeline("brush layer", &layout, "vs_uv", "fs_layer_ids", &[out(cf), out(mf), out(vf), out(xf), out(ef), out(af), out(tf), out(idf)], false);
        let layer3_ids_pipeline = pipeline("brush layer", &layout, "vs_uv", "fs_layer3_ids", &[out(cf), out(mf), out(vf), out(idf)], false);
        let mask_pipeline = pipeline("brush mask", &layout, "vs_uv", "fs_mask", &[out(texset::MASK_FORMAT)], false);
        let dist_pipeline = pipeline("brush distance", &dist_layout, "vs_dist", "fs_dist", &[out(DIST_FORMAT)], true);
        let far_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("brush farthest layout"), entries: &[tex(0)] });
        let far_pipeline = {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("brush farthest"), source: wgpu::ShaderSource::Wgsl(FAR_SHADER.into()) });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("brush farthest"), bind_group_layouts: &[Some(&far_layout)], ..Default::default() });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("brush farthest"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[out(DIST_FORMAT)] }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brush uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dist_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brush distance"),
            layout: &dist_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let dabs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dabs"),
            size: (DABS_PER_PASS * size_of::<Dab>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };

        let white = crate::mesh::Image { width: 1, height: 1, rgba: vec![255; 4] };
        let white_view = crate::brush_texture::upload(device, queue, "white", &white);
        let plain = crate::brush_texture::GpuTexture::upload(device, queue, &crate::brush_texture::Pixels::from_image(white));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("brush texture"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let edge_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("decal"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });

        Self {
            layout,
            layer_pipeline,
            layer3_pipeline,
            layer_ids_pipeline,
            layer3_ids_pipeline,
            live_id: 0,
            locked: false,
            no_ids: texture("no live materials", crate::live::IDS_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default()),
            mask_pipeline,
            dist_pipeline,
            far_pipeline,
            far_layout,
            dist_bg,
            uniforms,
            dabs,
            sized: Sized::new(device, texset::size()),
            dist: None,
            no_dist: texture("no distance", DIST_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default()),
            decal: (plain.colour.clone(), plain.height.clone()),
            decal_maps: [false; 2],
            texture_fx: (plain.effects.clone(), [false; 4]),
            decal_fx: (plain.effects.clone(), [false; 4]),
            texture: (plain.colour, plain.height),
            texture_maps: [false; 2],
            texture_trans: false,
            texture_opaque: true,
            texture_grain: Default::default(),
            decal_trans: false,
            stamp: white_view.clone(),
            grain: white_view.clone(),
            white: white_view,
            selection: None,
            source: None,
            sampler,
            edge_sampler,
            counts: CopyCounts::default(),
            short_of_memory: false,
            active: None,
            missed: false,
            whole_next: true,
            stroke_way: [0.0; 2],
            stroke_from: None,
        }
    }

    /// Swap the stroke state the engine works on with `other`'s: begin, paint and end a stroke on
    /// the target of each slot in turn, as many at once as there are tiles to paint.
    pub fn swap_slot(&mut self, other: &mut StrokeSlot) {
        std::mem::swap(&mut self.sized, &mut other.sized);
        std::mem::swap(&mut self.active, &mut other.active);
        std::mem::swap(&mut self.whole_next, &mut other.whole_next);
        std::mem::swap(&mut self.missed, &mut other.missed);
        std::mem::swap(&mut self.stroke_way, &mut other.stroke_way);
        std::mem::swap(&mut self.stroke_from, &mut other.stroke_from);
        std::mem::swap(&mut self.live_id, &mut other.live_id);
        std::mem::swap(&mut self.locked, &mut other.locked);
        std::mem::swap(&mut self.selection, &mut other.selection);
    }

    /// The texture strokes paint with when [`Paint::texture`] is set.
    /// Keep what strokes lay down inside a selection (white reaches, black doesn't), or let
    /// them reach everywhere.
    pub fn set_selection(&mut self, selection: Option<&wgpu::TextureView>) {
        self.selection = selection.cloned();
    }

    /// What the view shows, unlit, for clone and smudge to paint from.
    pub fn set_source(&mut self, source: Option<&wgpu::TextureView>) {
        self.source = source.cloned();
    }

    /// The brush texture as it is now, to put back after painting with another.
    pub fn texture(&self) -> crate::brush_texture::GpuTexture {
        crate::brush_texture::GpuTexture {
            colour: self.texture.0.clone(),
            height: self.texture.1.clone(),
            maps: self.texture_maps,
            trans: self.texture_trans,
            effects: self.texture_fx.0.clone(),
            fx: self.texture_fx.1,
            opaque: self.texture_opaque,
            grain: self.texture_grain,
        }
    }

    pub fn set_texture(&mut self, texture: &crate::brush_texture::GpuTexture) {
        self.texture = (texture.colour.clone(), texture.height.clone());
        self.texture_maps = texture.maps;
        self.texture_trans = texture.trans;
        self.texture_opaque = texture.opaque;
        self.texture_grain = texture.grain;
        self.texture_fx = (texture.effects.clone(), texture.fx);
    }

    /// The picture a decal lays down when [`Paint::decal`] is set.
    pub fn set_decal(&mut self, decal: &crate::brush_texture::GpuTexture) {
        self.decal = (decal.colour.clone(), decal.height.clone());
        self.decal_maps = decal.maps;
        self.decal_trans = decal.trans;
        self.decal_fx = (decal.effects.clone(), decal.fx);
    }

    /// Whether the decal's roughness and metalness replace the brush's own.
    pub fn decal_maps(&self) -> [bool; 2] {
        self.decal_maps
    }

    /// The stamp dabs lay down when [`Paint::stamped`] is set: greyscale, white paints.
    pub fn set_stamp(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, stamp: Option<&crate::mesh::Image>) {
        self.stamp = stamp.map_or_else(|| self.white.clone(), |img| crate::brush_texture::upload(device, queue, "brush stamp", img));
    }

    /// The grain strokes show through when [`Paint::grain`] is set: greyscale, tiling.
    pub fn set_grain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, grain: Option<&crate::mesh::Image>) {
        self.grain = grain.map_or_else(|| self.white.clone(), |img| crate::brush_texture::upload(device, queue, "brush grain", img));
    }

    /// The live material the stroke lays where its colour shows more than what was under it:
    /// its id in the layer (see [`crate::live::LayerIds::id_of`]), 0 for plain colour. Set
    /// after [`Self::begin`], which sets it back to 0.
    pub fn set_live(&mut self, id: u32) {
        self.live_id = id;
    }

    /// Alpha lock: the stroke paints only where the layer already has paint, and leaves how
    /// solid that is as it was. Set after [`Self::begin`], which sets it back to off.
    pub fn set_locked(&mut self, on: bool) {
        self.locked = on;
    }

    fn pipeline_for(&self, active: &Active) -> &wgpu::RenderPipeline {
        match (active.mask, active.targets.len() - active.ids as usize > 3, active.ids) {
            (true, ..) => &self.mask_pipeline,
            (_, true, false) => &self.layer_pipeline,
            (_, false, false) => &self.layer3_pipeline,
            (_, true, true) => &self.layer_ids_pipeline,
            (_, false, true) => &self.layer3_ids_pipeline,
        }
    }

    /// Whether the brush texture's roughness and metalness replace the brush's own.
    pub fn texture_maps(&self) -> [bool; 2] {
        self.texture_maps
    }

    /// Start a stroke on `target`. It keeps a copy of each tile of it as it was, taken as the
    /// stroke first reaches the tile.
    pub fn begin(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: Target<'_>) {
        let (mask, mut targets, extras) = match target {
            Target::Layer(p) => (false, p.targets(), Some(p.extras_cell())),
            Target::Mask(m) => (true, vec![(m.texture.clone(), 1)], None),
        };
        // Which live material each texel shows, last (see crate::live::LayerIds).
        let live = match target {
            Target::Layer(p) => p.live().map(|l| l.texture.clone()),
            Target::Mask(_) => None,
        };
        let ids = live.is_some();
        targets.extend(live.map(|t| (t, 1)));
        self.live_id = 0;
        self.locked = false;
        texset::before_write(device, queue, &targets.iter().map(|(t, _)| t).collect::<Vec<_>>());
        let size = targets[0].0.width();
        if self.sized.size != size {
            self.sized = Sized::new(device, size);
        }
        if !self.sized.copy.ensure(device, targets.len() - ids as usize, mask, ids) {
            // No room even to start: the stroke paints nothing.
            self.short_of_memory = true;
            self.active = None;
            return;
        }
        self.sized.clear(queue);
        self.clear_stroke(device, queue);
        self.whole_next = true;
        let views = targets.iter().map(|(t, _)| t.create_view(&Default::default())).collect();
        self.active = Some(Active { mask, extras, targets, views, ids });
        self.stroke_way = [0.0; 2];
        self.stroke_from = None;
    }

    fn clear_stroke(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("clear stroke") });
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear stroke"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.sized.copy.stroke.1,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        queue.submit([enc.finish()]);
    }

    /// Put the target back as it was when the stroke started and clear the stroke, keeping it
    /// open: a decal being moved is painted afresh each time. Undo still covers everywhere it
    /// has been.
    pub fn restart(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(active) = &self.active else { return };
        // Everywhere it had painted changes back, not just this frame's tiles.
        self.whole_next = true;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke restart") });
        self.sized.put_back(&mut enc, &active.targets, active.mask);
        queue.submit([enc.finish()]);
        self.clear_stroke(device, queue);
    }

    /// Drop the stroke and put the target back as it was, leaving no undo step.
    pub fn cancel(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.restart(device, queue);
        self.active = None;
        self.shrink(device);
    }

    /// Once a stroke is over, let go of a copy grown well past what it needed, keeping room
    /// for a stroke half as big again: growing in the middle of a stroke holds up a frame.
    fn shrink(&mut self, device: &wgpu::Device) {
        let copy = &self.sized.copy;
        self.counts.most_bytes = self.counts.most_bytes.max(copy.bytes());
        let used = self.sized.placed.len() as u32;
        let fit = TileCopy::rows_for(copy.cols, used + used / 2);
        if copy.rows > fit * 2 {
            self.sized.copy = TileCopy::with_rows(device, copy.cols, fit);
        }
    }

    /// Whether the last stroke to end reached a texel in a tile it hadn't copied, so left it
    /// unpainted. Never, unless the tiles worked out for its dabs missed one.
    #[cfg(test)]
    pub fn missed(&self) -> bool {
        self.missed
    }

    /// Give the layer being painted its alpha, effects and anisotropy textures, if it hasn't
    /// got them, and paint them from here on.
    fn add_extras(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(active) = &mut self.active else { return };
        if active.mask || active.targets.len() - active.ids as usize > 3 {
            return;
        }
        let Some(cell) = &active.extras else { return };
        let size = active.targets[0].0.width();
        let extras = cell.get_or_init(|| texset::Extras::new(device, size));
        if !self.sized.copy.ensure(device, 7, false, active.ids) {
            self.short_of_memory = true;
            return;
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke extras") });
        let sized = &self.sized;
        for ((tex, bpp), (base, _)) in extras.textures().into_iter().zip(sized.copy.base[3..].iter().flatten()) {
            // New, so empty: that's how the layer was before the stroke, in the tiles it has
            // reached so far.
            for (slot, &t) in sized.placed.iter().enumerate() {
                enc.copy_texture_to_texture(tile_copy(tex, sized.tile_at(t)), tile_copy(base, sized.copy.at(slot as u32)), tile_extent());
            }
            // Before the live materials, which stay last.
            let at = active.targets.len() - active.ids as usize;
            active.targets.insert(at, (tex.clone(), bpp));
            active.views.insert(at, tex.create_view(&Default::default()));
        }
        queue.submit([enc.finish()]);
    }

    /// Lay `dabs` (or, in fill mode, the whole of `mesh`) into the active stroke.
    pub fn paint(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshDraw<'_>, view: &View, paint: &Paint, dabs: &[Dab]) {
        if self.active.is_none() {
            return;
        }
        // Painting alpha, coat, sheen, subsurface or anisotropy for the first time on this
        // layer: make its textures for them now, empty, and the stroke's copy of them.
        let paints_extras = paint.alpha.is_some() || paint.coat.is_some() || paint.sheen.is_some() || paint.subsurface.is_some() || paint.aniso.is_some() || paint.transmission.is_some();
        if paints_extras && !matches!(paint.mode, Mode::Erase | Mode::Clear) {
            self.add_extras(device, queue);
            // The view draws what's behind see-through surfaces from now on.
            if paint.transmission.is_some()
                && let Some(x) = self.active.as_ref().and_then(|a| a.extras.as_ref()).and_then(|c| c.get())
            {
                x.trans_used.set(true);
            }
        }
        let whole = whole_layer(paint.mode);
        let size = [view.size[0].max(1), view.size[1].max(1)];
        let mut u = Uniforms {
            view_proj: view.view_proj.to_cols_array_2d(),
            eye: view.eye.extend(0.0).to_array(),
            target: [size[0] as f32, size[1] as f32, 0.0, paint.mode as u32 as f32],
            colour: [paint.colour[0], paint.colour[1], paint.colour[2], paint.alpha.unwrap_or(1.0)],
            material: [paint.material[0], paint.material[1], paint.material[2], paint.glow.unwrap_or(0.0)],
            channels: paint.channels.map(|c| if c { 1.0 } else { 0.0 }),
            shape: {
                let maps = if paint.decal {
                    self.decal_maps
                } else if paint.texture.is_some() {
                    self.texture_maps
                } else {
                    [false; 2]
                };
                [paint.hardness, paint.fill_opacity, maps[0] as u32 as f32, maps[1] as u32 as f32]
            },
            tex: match paint.texture {
                _ if paint.gradient.is_some() => {
                    let g = paint.gradient.unwrap_or_else(|| unreachable!());
                    [8.0, 1.0, g.radial as u32 as f32, g.fade as u32 as f32]
                }
                _ if paint.blur.is_some() && paint.source.is_some() => [7.0, 1.0, paint.blur.unwrap_or(1.0), 0.0],
                _ if paint.source.is_some() => {
                    let [x, y] = paint.source.unwrap_or_default();
                    [if paint.smear { 6.0 } else { 5.0 }, 1.0, x, y]
                }
                _ if paint.decal => [4.0, 1.0, 1.0, 0.0],
                Some(t) => [t.projection.code() as f32, 1.0 / t.tile.max(1e-6), t.rotation.cos(), t.rotation.sin()],
                None => [0.0, 1.0, 1.0, 0.0],
            },
            tip: {
                let (repeat, depth) = paint.grain.map_or((1.0, 0.0), |g| (1.0 / g.tile.max(1e-6), g.depth.clamp(0.0, 1.0)));
                let tip = if paint.decal || paint.square { 2.0 } else { paint.stamped as u32 as f32 };
                [tip, crate::brush_tip::TIP as f32, repeat, depth]
            },
            // The texture's shift, then whether the brush paints glow.
            shift: {
                let [x, y] = paint.texture.map_or([0.0; 2], |t| t.offset);
                [x, y, paint.glow.is_some() as u32 as f32, paint.alpha.is_some() as u32 as f32]
            },
            mirror: paint.mirror.map_or([0.0; 4], |(mask, c)| [c[0], c[1], c[2], mask as f32]),
            // Coat on and how much; then sheen and subsurface, each -1 when not painted.
            coat: [paint.coat.is_some() as u32 as f32, paint.coat.unwrap_or(0.0), paint.sheen.unwrap_or(-1.0), paint.subsurface.unwrap_or(-1.0)],
            aniso: {
                // The way the stroke is going: from where it was a few pixels back to its newest
                // dab (a batch often holds just one), or as it last went.
                if let Some(b) = dabs.last() {
                    let from = self.stroke_from.or(dabs.first().map(|a| a.center)).unwrap_or(b.center);
                    let d = [b.center[0] - from[0], b.center[1] - from[1]];
                    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                    if len > 3.0 {
                        self.stroke_way = [d[0] / len, d[1] / len];
                        self.stroke_from = Some(b.center);
                    } else if self.stroke_from.is_none() {
                        self.stroke_from = Some(from);
                    }
                }
                let way = if whole_layer(paint.mode) { [0.0; 2] } else { self.stroke_way };
                [paint.aniso.unwrap_or(-1.0), way[0], way[1], paint.transmission.unwrap_or(-1.0)]
            },
            along: if view.flat { [0.0, 0.0, 0.0, 2.0] } else { view.along.map_or([0.0; 4], |d| d.normalize_or(Vec3::Z).extend(1.0).to_array()) },
            // Whether the texture's surface alpha is how much light passes through; then whether
            // the top's rows run front to back.
            // Then which of glow, sheen, subsurface and cut-out the texture brings, as a mask
            // (1, 2, 4, 8).
            stand_in: [0.0, (if paint.decal { self.decal_trans } else { paint.texture.is_some() && self.texture_trans }) as u32 as f32, mesh.long_z as u32 as f32, {
                let fx = if paint.decal {
                    self.decal_fx.1
                } else if paint.texture.is_some() {
                    self.texture_fx.1
                } else {
                    [false; 4]
                };
                fx.iter().enumerate().map(|(k, &on)| (on as u32) << k).sum::<u32>() as f32
            }],
            copy: [self.sized.across() as f32, self.sized.copy.cols as f32, tile_count(self.sized.size) as f32, paint.texture.is_some_and(|t| t.break_up) as u32 as f32],
            gradient: paint.gradient.map_or([0.0; 4], |g| [g.from[0], g.from[1], g.to[0], g.to[1]]),
            gradient_to: paint.gradient.map_or([0.0; 4], |g| [g.colour_to[0], g.colour_to[1], g.colour_to[2], 0.0]),
            live: [self.live_id, self.locked as u32, 0, 0],
            grain: [if paint.texture.is_some() && !paint.decal { self.texture_grain.code() as f32 } else { 0.0 }, 0.0, 0.0, 0.0],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        if !whole && !view.flat {
            self.ensure_distance(device, queue, mesh, view, size);
        }
        self.take_reached(device, queue, mesh, view, paint, dabs, whole);

        // A fill never reads the distance buffer, but the bind group still needs a texture there.
        let dist = self.dist.as_ref().map(|d| &d.color).unwrap_or(&self.no_dist);
        let active = self.active.as_ref().expect("checked above");
        let copy = &self.sized.copy;
        let base = |i: usize| copy.base[i].as_ref().map_or(&self.white, |b| &b.1);
        let ink = if paint.decal { (&self.decal.0, &self.decal.1, &self.decal_fx.0) } else { (&self.texture.0, &self.texture.1, &self.texture_fx.0) };
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brush"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.dabs.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(dist) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&copy.stroke.1) },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(match (&copy.mask, active.mask) {
                        (Some((_, v)), true) => v,
                        _ => base(0),
                    }),
                },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(base(1)) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(base(2)) },
                wgpu::BindGroupEntry { binding: 16, resource: wgpu::BindingResource::TextureView(base(3)) },
                wgpu::BindGroupEntry { binding: 17, resource: wgpu::BindingResource::TextureView(base(4)) },
                wgpu::BindGroupEntry { binding: 18, resource: wgpu::BindingResource::TextureView(base(5)) },
                wgpu::BindGroupEntry { binding: 21, resource: wgpu::BindingResource::TextureView(base(6)) },
                wgpu::BindGroupEntry { binding: 23, resource: wgpu::BindingResource::TextureView(copy.base[TileCopy::IDS].as_ref().map_or(&self.no_ids, |b| &b.1)) },
                wgpu::BindGroupEntry { binding: 20, resource: self.sized.slots.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: self.sized.tiles.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 19, resource: self.sized.frame_tiles.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(ink.0) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(ink.1) },
                wgpu::BindGroupEntry { binding: 22, resource: wgpu::BindingResource::TextureView(ink.2) },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 11, resource: wgpu::BindingResource::TextureView(&self.stamp) },
                wgpu::BindGroupEntry { binding: 12, resource: wgpu::BindingResource::TextureView(&self.grain) },
                wgpu::BindGroupEntry { binding: 13, resource: wgpu::BindingResource::Sampler(&self.edge_sampler) },
                wgpu::BindGroupEntry { binding: 14, resource: wgpu::BindingResource::TextureView(self.selection.as_ref().unwrap_or(&self.white)) },
                wgpu::BindGroupEntry { binding: 15, resource: wgpu::BindingResource::TextureView(self.source.as_ref().unwrap_or(&self.white)) },
            ],
        });

        let chunks: Vec<&[Dab]> = if whole { vec![&[]] } else { dabs.chunks(DABS_PER_PASS).collect() };
        for chunk in chunks {
            u.target[2] = chunk.len() as f32;
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
            if !chunk.is_empty() {
                queue.write_buffer(&self.dabs, 0, bytemuck::cast_slice(chunk));
            }
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("brush") });
            let timer = crate::stats::timestamps(if whole { "Fill" } else { "Brush dabs" });
            {
                let attachments: Vec<_> = active
                    .views
                    .iter()
                    .map(|view| {
                        Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                        })
                    })
                    .collect();
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("brush"),
                    color_attachments: &attachments,
                    timestamp_writes: timer.as_ref().map(crate::stats::Slot::render),
                    ..Default::default()
                });
                pass.set_pipeline(self.pipeline_for(active));
                pass.set_bind_group(0, &bg, &[]);
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                match mesh.only {
                    Some((only, count)) => {
                        pass.set_index_buffer(only.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..count, 0, 0..1);
                    }
                    None => {
                        pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                        for range in &mesh.ranges {
                            pass.draw_indexed(range.clone(), 0, 0..1);
                        }
                    }
                }
            }
            queue.submit([enc.finish()]);
            // Stand-ins in a pass of their own after, so they never race the real faces for a
            // texel: each takes the stroke as the real faces left it.
            if let Some((buffer, count)) = mesh.stand_ins.filter(|(_, n)| *n > 0 && !whole) {
                u.stand_in[0] = 1.0;
                queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
                u.stand_in[0] = 0.0;
                let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("brush stand-ins") });
                {
                    let attachments: Vec<_> = active
                        .views
                        .iter()
                        .map(|view| {
                            Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                            })
                        })
                        .collect();
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("brush stand-ins"), color_attachments: &attachments, ..Default::default() });
                    pass.set_pipeline(self.pipeline_for(active));
                    pass.set_bind_group(0, &bg, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..count, 0..1);
                }
                queue.submit([enc.finish()]);
            }
        }
    }

    /// While a stroke is painting: the size of what it paints and the tiles it has marked since
    /// this was last asked, for the compositor to work on only those (it clears them). `None`
    /// when the whole set needs compositing.
    pub fn frame_marks(&mut self) -> Option<(u32, wgpu::Buffer)> {
        self.active.as_ref()?;
        if std::mem::take(&mut self.whole_next) {
            return None;
        }
        Some((self.sized.size, self.sized.frame_tiles.clone()))
    }

    /// Finish the stroke. Returns the undo step for it, or `None` when it changed nothing.
    pub fn end(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<TileSnapshot> {
        let active = self.active.take()?;
        let snap = self.undo_step(device, queue, active);
        self.shrink(device);
        snap
    }

    fn undo_step(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, active: Active) -> Option<TileSnapshot> {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stroke tiles") });
        let sized = &self.sized;
        let count = tile_count(sized.size);
        enc.copy_buffer_to_buffer(&sized.tiles, 0, &sized.tiles_read, 0, ((count + 1) * 4) as u64);
        queue.submit([enc.finish()]);
        sized.tiles_read.slice(..).map_async(wgpu::MapMode::Read, |r| {
            if let Err(e) = r {
                log::error!("reading stroke tiles failed: {e}");
            }
        });
        if let Err(e) = device.poll(wgpu::PollType::wait_indefinitely()) {
            log::error!("waiting for stroke tiles failed: {e}");
            return None;
        }
        let flags: Vec<u32> = {
            let Ok(mapped) = sized.tiles_read.slice(..).get_mapped_range() else { return None };
            bytemuck::cast_slice(&mapped).to_vec()
        };
        sized.tiles_read.unmap();
        self.missed = flags[count] != 0;
        if self.missed {
            log::warn!("a stroke reached tiles it hadn't copied, and left them unpainted");
        }
        // A tile is painted only through its copy, so every painted tile has a slot.
        let (touched, from): (Vec<[u32; 2]>, Vec<[u32; 2]>) = flags[..count]
            .iter()
            .enumerate()
            .filter(|(i, f)| **f != 0 && sized.slot_of[*i] != NO_SLOT)
            .map(|(i, _)| (sized.tile_at(i as u32), sized.copy.at(sized.slot_of[i])))
            .unzip();
        let c = &mut self.counts;
        c.strokes += 1;
        c.copied += sized.placed.len() as u64;
        c.painted += touched.len() as u64;
        c.most_copied = c.most_copied.max(sized.placed.len() as u32);
        c.of = count as u32;
        c.missed += self.missed as u32;
        if touched.is_empty() {
            return None;
        }
        let sources = sized.copy.bases(&active.targets, active.mask);
        Some(TileSnapshot::capture_from(device, queue, &sources, active.targets, touched, &from))
    }

    /// Copy the tiles this frame can paint that the stroke hasn't reached before: the tiles
    /// whose boxes land under a dab (or their mirror images do), or every tile a fill covers.
    #[allow(clippy::too_many_arguments)]
    fn take_reached(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshDraw<'_>, view: &View, paint: &Paint, dabs: &[Dab], whole: bool) {
        let Some(active) = &self.active else { return };
        let (targets, mask) = (active.targets.clone(), active.mask);
        let (size, count) = (self.sized.size, tile_count(self.sized.size));
        // Tiles already copied needn't be looked at again.
        let mut reached: Vec<bool> = self.sized.slot_of.iter().map(|s| *s != NO_SLOT).collect();
        let fits = |b: &TileBoxes| b.size() == size;
        let hidden = if whole || view.flat { None } else { self.hidden(device, view) };
        let every = if whole {
            match mesh.reach.filter(|b| fits(b)) {
                Some(b) => {
                    b.used().for_each(|t| reached[t as usize] = true);
                    false
                }
                None => true,
            }
        } else if dabs.is_empty() {
            false
        } else {
            let square = paint.stamped || paint.decal || paint.square;
            let rects: Vec<[f32; 4]> = dabs.iter().map(|d| dab_rect(d, square)).collect();
            let stand_ins = mesh.stand_ins.is_some_and(|(_, n)| n > 0);
            let real = !mesh.ranges.is_empty() || mesh.only.is_some();
            let mut every = false;
            if real {
                match mesh.reach.filter(|b| fits(b)) {
                    Some(b) => b.reached(view, view.flat, if view.flat { None } else { paint.mirror }, hidden.as_ref(), &rects, &mut reached),
                    None => every = true,
                }
            }
            if stand_ins {
                match mesh.stand_in_reach.filter(|b| fits(b)) {
                    Some(b) => b.reached(view, false, None, None, &rects, &mut reached),
                    None => every = true,
                }
            }
            every
        };
        let tiles: Vec<u32> = if every { (0..count as u32).collect() } else { (0..count as u32).filter(|&t| reached[t as usize]).collect() };
        if !self.sized.take(device, queue, &targets, mask, tiles.into_iter()) {
            self.short_of_memory = true;
        }
    }

    /// Render the camera's distance to the nearest surface, unless the camera hasn't moved.
    fn ensure_distance(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshDraw<'_>, view: &View, size: [u32; 2]) {
        let key = view.view_proj.to_cols_array();
        if self.dist.as_ref().is_some_and(|d| d.size == size && d.view_proj == key) {
            return;
        }
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let make = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let mut target = match self.dist.take() {
            Some(d) if d.size == size => DistTarget { view_proj: key, readback: None, farthest: None, ..d },
            _ => {
                let color = make("brush distance", DIST_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
                let [bw, bh] = Farthest::blocks(size);
                let far = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("brush farthest"),
                    size: wgpu::Extent3d { width: bw, height: bh, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: DIST_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let far_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("brush farthest"),
                    layout: &self.far_layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&color) }],
                });
                DistTarget {
                    size,
                    view_proj: key,
                    color,
                    depth: make("brush depth", DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default()),
                    far,
                    far_bg,
                    readback: None,
                    farthest: None,
                }
            }
        };
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("brush distance") });
        let timer = crate::stats::timestamps("Brush depth");
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("brush distance"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 1e30, g: 0.0, b: 0.0, a: 0.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer.as_ref().map(crate::stats::Slot::render),
                ..Default::default()
            });
            pass.set_pipeline(&self.dist_pipeline);
            pass.set_bind_group(0, &self.dist_bg, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            // Every material occludes, not just the one being painted; what's hidden doesn't.
            match &mesh.occluders {
                Some(ranges) => {
                    for r in ranges {
                        pass.draw_indexed(r.clone(), 0, 0..1);
                    }
                }
                None => pass.draw_indexed(0..(mesh.indices.size() / 4) as u32, 0, 0..1),
            }
        }
        // The farthest of each block, back to the CPU without waiting, to leave out tiles
        // behind the nearest surfaces from the frames after this.
        {
            let view = target.far.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("brush farthest"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.far_pipeline);
            pass.set_bind_group(0, &target.far_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        let [bw, bh] = Farthest::blocks(size);
        let row = (bw * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brush farthest readback"),
            size: row as u64 * bh as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            target.far.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(bh) } },
            wgpu::Extent3d { width: bw, height: bh, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let arrived = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = arrived.clone();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| flag.store(r.is_ok(), std::sync::atomic::Ordering::Release));
        target.readback = Some((buffer, row, arrived));
        self.dist = Some(target);
    }

    /// What hides what for `view`, once the distances for it are back.
    fn hidden(&mut self, device: &wgpu::Device, view: &View) -> Option<Hidden<'_>> {
        let d = self.dist.as_mut()?;
        if d.view_proj != view.view_proj.to_cols_array() || d.size != [view.size[0].max(1), view.size[1].max(1)] {
            return None;
        }
        if d.farthest.is_none() {
            let _ = device.poll(wgpu::PollType::Poll);
            let (buffer, row, arrived) = d.readback.as_ref()?;
            if !arrived.load(std::sync::atomic::Ordering::Acquire) {
                return None;
            }
            let far = buffer.slice(..).get_mapped_range().ok().map(|bytes| Farthest::new(d.size, &bytes, *row));
            buffer.unmap();
            d.readback = None;
            d.farthest = Some(far?);
        }
        let along = view.along.filter(|_| !view.flat).map(|a| a.normalize_or(Vec3::Z));
        Some(Hidden { farthest: d.farthest.as_ref()?, eye: view.eye, along })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetry_masks_round_trip() {
        for (axes, radial) in [(0, None), (1, None), (5, Some((1, 6))), (0, Some((2, 12))), (7, Some((0, 31)))] {
            assert_eq!(unpack_symmetry(symmetry_mask(axes, radial)), (axes, radial));
        }
        // One copy is no turn at all.
        assert_eq!(symmetry_mask(0, Some((1, 1))), 0);
    }

    #[test]
    fn radial_copies_go_evenly_round_the_axis_through_the_centre() {
        let centre = Vec3::new(1.0, 2.0, 3.0);
        let p = Vec3::new(2.0, 2.5, 3.0);
        for axis in 0..3 {
            let radial = Some((axis, 8));
            let mut seen = Vec::new();
            for j in 0..8 {
                let q = symmetric_image(p, centre, 0, radial, j);
                // The same distance from the axis and the same height along it.
                assert!(((q - centre).length() - (p - centre).length()).abs() < 1e-5);
                assert!((q[axis] - p[axis]).abs() < 1e-5);
                seen.push(q);
            }
            // A full turn of eight steps comes back to where it began, and no two copies are on one spot.
            assert!((symmetric_image(p, centre, 0, radial, 8) - p).length() < 1e-4);
            for a in 0..8 {
                for b in a + 1..8 {
                    assert!((seen[a] - seen[b]).length() > 0.05);
                }
            }
        }
        // A quarter turn round Y takes +X to -Z, and a mirror across x goes first.
        let q = symmetric_image(Vec3::X, Vec3::ZERO, 0, Some((1, 4)), 1);
        assert!((q - Vec3::NEG_Z).length() < 1e-5 || (q - Vec3::Z).length() < 1e-5);
        assert!((symmetric_image(Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO, 1, None, 0) - Vec3::NEG_X).length() < 1e-6);
    }
    use crate::mesh::Vertex;
    use crate::texset::tests::{gpu, read_texel};
    use crate::texset::size;
    use eframe::egui_wgpu::wgpu::util::DeviceExt;

    /// A 2 x 2 square facing +Z with UVs over the whole texture, seen from +Z.
    fn quad(device: &wgpu::Device) -> (wgpu::Buffer, wgpu::Buffer, View) {
        let v = |x: f32, y: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)];
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view_proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        (vb, ib, View { view_proj, eye, size: [256, 256], along: None, flat: false })
    }

    fn paint() -> Paint {
        Paint { mode: Mode::Paint, colour: [1.0, 0.0, 0.0], material: [0.2, 1.0, 0.5], channels: [true, true, false, false], glow: None, alpha: None, coat: None, sheen: None, subsurface: None, aniso: None, transmission: None, hardness: 0.8, fill_opacity: 1.0, texture: None, stamped: false, grain: None, decal: false, square: false, source: None, smear: false, blur: None, gradient: None, mirror: None }
    }

    #[test]
    fn strokes_mark_the_live_material_they_lay_and_undo_takes_it_back() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let img = crate::mesh::Image { width: 4, height: 4, rgba: [200, 120, 40, 255].repeat(16) };
        let tex = crate::brush_texture::GpuTexture::upload(&device, &queue, &crate::brush_texture::Pixels::from_image(img));
        let pixels = texset::PaintPixels::new(&device, size());
        let ids = &pixels.ensure_live(&device).texture;
        let mut brush = BrushEngine::new(&device, &queue);
        brush.set_texture(&tex);
        let rust = Paint { texture: Some(TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 1.0, rotation: 0.0, offset: [0.0; 2], break_up: false }), ..paint() };
        let dab = |radius| Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        let (mid, ring, corner) = (size() / 2, size() / 2 + size() / 8, 10);
        let id_at = |x, y| read_texel(&device, &queue, ids, x, y, 1)[0];

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.set_live(1);
        brush.paint(&device, &queue, &mesh, &view, &rust, &[dab(60.0)]);
        brush.end(&device, &queue).expect("painted");
        assert_eq!((id_at(mid, mid), id_at(ring, mid), id_at(corner, corner)), (1, 1, 0), "the material where it was laid");

        // Plain colour over the middle takes it there, and only there.
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab(10.0)]);
        let undo = brush.end(&device, &queue).expect("painted");
        assert_eq!((id_at(mid, mid), id_at(ring, mid)), (0, 1), "plain colour shows no material");
        undo.restore(&device, &queue);
        assert_eq!(id_at(mid, mid), 1, "undo brings the material back");

        // A stroke that gives the layer its alpha on the way keeps the materials last.
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.set_live(2);
        brush.paint(&device, &queue, &mesh, &view, &Paint { alpha: Some(0.5), ..rust }, &[dab(10.0)]);
        brush.end(&device, &queue).expect("painted");
        assert!(pixels.extras().is_some(), "alpha made");
        assert_eq!((id_at(mid, mid), id_at(ring, mid)), (2, 1), "the second material in the middle");
        assert_eq!(read_texel(&device, &queue, &pixels.extras().unwrap().extra, mid, mid, 4)[1], 255, "alpha painted too");
    }

    #[test]
    fn a_stand_in_paints_its_own_texels_where_it_stands() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        // A triangle whose texels are in the texture's top-left corner, standing in the middle
        // of the screen where the dab is.
        let v = |x: f32, y: f32, u: f32, w: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], tangent: [1.0, 0.0, 0.0, 1.0] };
        let stand = [v(-0.5, -0.5, 0.0, 0.0), v(0.5, -0.5, 0.1, 0.0), v(0.0, 0.5, 0.0, 0.1)];
        let sb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&stand), usage: wgpu::BufferUsages::VERTEX });
        let corner = (size() as f32 * 0.04) as u32;
        for (with, painted) in [(false, false), (true, true)] {
            let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: with.then_some((&sb, 3)), reach: None, stand_in_reach: None, occluders: None, long_z: false };
            let pixels = texset::PaintPixels::new(&device, size());
            let mut brush = BrushEngine::new(&device, &queue);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
            brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
            let mid = size() / 2;
            assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 255, "the real face under the dab painted");
            assert_eq!(read_texel(&device, &queue, &pixels.color, corner, corner, 4)[3] > 0, painted, "corner painted only through the stand-in ({with})");
        }
    }

    /// A dab as big as the view, as the Gradient tool lays.
    fn whole_view() -> Dab {
        Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 400.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() }
    }

    #[test]
    fn a_gradient_runs_from_one_colour_to_the_other_across_the_view() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let n = size();
        let at = |u: f32| (n as f32 * u) as u32;
        let band = Gradient { from: [27.0, 128.0], to: [229.0, 128.0], radial: false, colour_to: [0.0, 0.0, 1.0], fade: false };
        for radial in [false, true] {
            let pixels = texset::PaintPixels::new(&device, n);
            let mut brush = BrushEngine::new(&device, &queue);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let gradient = if radial { Gradient { from: [128.0, 128.0], to: [229.0, 128.0], radial, ..band } } else { band };
            brush.paint(&device, &queue, &mesh, &view, &Paint { gradient: Some(gradient), channels: [true, false, false, false], ..paint() }, &[whole_view()]);
            let left = read_texel(&device, &queue, &pixels.color, at(0.1), at(0.5), 4);
            let middle = read_texel(&device, &queue, &pixels.color, at(0.5), at(0.5), 4);
            let right = read_texel(&device, &queue, &pixels.color, at(0.9), at(0.5), 4);
            assert!(left[3] == 255 && middle[3] == 255 && right[3] == 255, "it paints everything in view");
            if radial {
                // Rings round the middle: the middle is the near colour, the far side the far one.
                assert!(middle[0] > 240 && middle[2] < 15, "red at the centre, got {middle:?}");
                assert!(right[2] > 150 && right[0] < 100, "blue by the edge, got {right:?}");
            } else {
                assert!(left[0] > 200 && left[2] < 60, "red at the near end, got {left:?}");
                assert!(right[2] > 200 && right[0] < 60, "blue at the far end, got {right:?}");
                assert!(middle[0] > 90 && middle[0] < 170 && middle[2] > 90 && middle[2] < 170, "halfway between, got {middle:?}");
            }
        }
    }

    #[test]
    fn a_gradient_that_fades_ends_in_nothing() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let n = size();
        let pixels = texset::PaintPixels::new(&device, n);
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let fade = Gradient { from: [27.0, 128.0], to: [229.0, 128.0], radial: false, colour_to: [0.0; 3], fade: true };
        brush.paint(&device, &queue, &mesh, &view, &Paint { gradient: Some(fade), channels: [true, false, false, false], ..paint() }, &[whole_view()]);
        let near = read_texel(&device, &queue, &pixels.color, (n as f32 * 0.1) as u32, n / 2, 4);
        let far = read_texel(&device, &queue, &pixels.color, (n as f32 * 0.9) as u32, n / 2, 4);
        assert!(near[3] > 200, "solid at the near end, got {near:?}");
        assert!(far[3] < 55, "nearly gone at the far end, got {far:?}");
    }

    #[test]
    fn blur_softens_an_edge_and_leaves_what_is_far_from_it() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        // What the view shows: red to the left of the middle, black to the right.
        let mut rgba = Vec::new();
        for _ in 0..256 {
            for x in 0..256 {
                rgba.extend_from_slice(if x < 128 { &[255, 0, 0, 255] } else { &[0, 0, 0, 255] });
            }
        }
        let picture = crate::brush_texture::upload(&device, &queue, "edge", &crate::mesh::Image { width: 256, height: 256, rgba });
        let n = size();
        let at = |u: f32| (n as f32 * u) as u32;
        let pixels = texset::PaintPixels::new(&device, n);
        let mut brush = BrushEngine::new(&device, &queue);
        brush.set_source(Some(&picture));
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let blur = Paint { source: Some([0.0, 0.0]), blur: Some(12.0), channels: [true, false, false, false], ..paint() };
        brush.paint(&device, &queue, &mesh, &view, &blur, &[whole_view()]);
        let on_edge = read_texel(&device, &queue, &pixels.color, at(0.5), at(0.5), 4);
        let far_red = read_texel(&device, &queue, &pixels.color, at(0.15), at(0.5), 4);
        let far_black = read_texel(&device, &queue, &pixels.color, at(0.85), at(0.5), 4);
        assert!(on_edge[0] > 80 && on_edge[0] < 190, "the edge is half way, got {on_edge:?}");
        assert!(far_red[0] > 240, "well inside the red nothing changes, got {far_red:?}");
        assert!(far_black[0] < 15, "nor does the black, got {far_black:?}");
    }

    #[test]
    fn dab_paints_where_the_camera_looks_and_undo_restores() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);

        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255], "centre painted red");
        assert_eq!(read_texel(&device, &queue, &pixels.color, 10, 10, 4)[3], 0, "corner untouched");
        let cov = read_texel(&device, &queue, &pixels.cov, mid, mid, 4);
        assert_eq!((cov[0], cov[1]), (255, 0), "roughness covered, metalness not");

        let undo = brush.end(&device, &queue).expect("the stroke changed something");
        assert!(undo.bytes() > 0);
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "undo clears the dab");
    }

    /// One dab off the middle of the quad, with four copies turned round the axis the quad faces
    /// along: the other three land a quarter turn apart, and nowhere else.
    #[test]
    fn radial_symmetry_paints_the_copies_round_the_axis() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let n = size() as f32;
        // Where a point of the quad lands on the texture.
        let at = |x: f32, y: f32| (((x + 1.0) * 0.5 * n) as u32, ((1.0 - y) * 0.5 * n) as u32);
        // Half a unit right of the middle: 100.9 px a unit at this distance.
        let dab = Dab { center: [128.0 + 50.0, 128.0], axis: [1.0, 0.0], radius: 14.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        for (radial, painted) in [(None, [true, false, false, false]), (Some((2usize, 4u32)), [true, true, true, true])] {
            let pixels = texset::PaintPixels::new(&device, size());
            let mut brush = BrushEngine::new(&device, &queue);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let p = Paint { mirror: radial.map(|r| (symmetry_mask(0, Some(r)), [0.0; 3])), ..paint() };
            brush.paint(&device, &queue, &mesh, &view, &p, &[dab]);
            for ((x, y), want) in [(0.5, 0.0), (0.0, 0.5), (-0.5, 0.0), (0.0, -0.5)].map(|(x, y)| at(x, y)).into_iter().zip(painted) {
                let px = read_texel(&device, &queue, &pixels.color, x, y, 4);
                assert_eq!(px[3] == 255, want, "({x}, {y}) with {radial:?}: {px:?}");
            }
            // A corner between two copies stays clean.
            let (x, y) = at(0.55, 0.55);
            assert_eq!(read_texel(&device, &queue, &pixels.color, x, y, 4)[3], 0);
            brush.end(&device, &queue);
        }
    }

    /// A layer has no alpha, effects or anisotropy textures until a stroke paints one; the
    /// stroke that makes them paints them, and undo leaves them empty again.
    #[test]
    fn alpha_textures_are_made_when_first_painted() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        let mid = size() / 2;

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        brush.end(&device, &queue).expect("painted");
        assert!(pixels.extras().is_none(), "colour alone makes no alpha texture");
        assert_eq!(pixels.textures().len(), 3);

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &Paint { alpha: Some(0.25), ..paint() }, &[dab]);
        let extras = pixels.extras().expect("painting alpha makes the textures");
        let alpha = read_texel(&device, &queue, &extras.extra, mid, mid, 4);
        assert_eq!((alpha[0], alpha[1]), (64, 255), "alpha a quarter, fully covered");
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255], "colour kept");
        let undo = brush.end(&device, &queue).expect("painted");
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &extras.extra, mid, mid, 4)[1], 0, "undo takes the alpha away");
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255], "and leaves the colour from before");
    }

    /// Alpha lock: a stroke across a shape recolours what's there and leaves how solid it is,
    /// and what's beyond the shape, alone; erasing does nothing.
    #[test]
    fn alpha_lock_paints_inside_what_is_there_and_nothing_else() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let n = size();
        // A shape: a small blue disc, half solid, in the middle of the layer.
        let small = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 12.0, squash: 1.0, strength: 0.5, flow: 1.0, ..Default::default() };
        let big = Dab { radius: 60.0, strength: 1.0, ..small };
        let blue = Paint { colour: [0.0, 0.0, 1.0], channels: [true, false, false, false], hardness: 1.0, ..paint() };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &blue, &[small]);
        brush.end(&device, &queue).expect("painted");
        let mid = n / 2;
        let before = read_texel(&device, &queue, &pixels.color, mid, mid, 4);
        assert_eq!(before[2], 255);
        assert!(before[3] > 100 && before[3] < 160, "half solid: {before:?}");
        let outside = n / 2 + n / 6;
        assert_eq!(read_texel(&device, &queue, &pixels.color, outside, mid, 4)[3], 0);

        // A big red stroke, locked: red inside the disc, with the same coverage, nothing outside.
        let red = Paint { colour: [1.0, 0.0, 0.0], channels: [true, false, false, false], hardness: 1.0, ..paint() };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.set_locked(true);
        brush.paint(&device, &queue, &mesh, &view, &red, &[big]);
        brush.end(&device, &queue).expect("painted");
        let inside = read_texel(&device, &queue, &pixels.color, mid, mid, 4);
        assert_eq!((inside[0], inside[2]), (255, 0), "recoloured: {inside:?}");
        assert_eq!(inside[3], before[3], "how solid it was is left alone");
        assert_eq!(read_texel(&device, &queue, &pixels.color, outside, mid, 4)[3], 0, "nothing lands outside the shape");

        // Erasing is blocked too, and unlocked the stroke spreads again.
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.set_locked(true);
        brush.paint(&device, &queue, &mesh, &view, &Paint { mode: Mode::Erase, ..red }, &[big]);
        brush.end(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], before[3], "the eraser can't thin it");
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &red, &[big]);
        brush.end(&device, &queue).expect("painted");
        assert_eq!(read_texel(&device, &queue, &pixels.color, outside, mid, 4), vec![255, 0, 0, 255], "unlocked, it paints wherever it reaches");
    }

    /// Transmission is its own texture: a stroke lays its amount and coverage, leaves alpha and
    /// the rest alone, marks the layer as see-through, and undo takes it away.
    #[test]
    fn paints_transmission_and_undo_takes_it_away() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        let mid = size() / 2;

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &Paint { transmission: Some(0.5), ..paint() }, &[dab]);
        let extras = pixels.extras().expect("painting transmission makes the textures");
        assert!(extras.trans_used.get(), "the layer is marked see-through");
        let t = read_texel(&device, &queue, &extras.trans, mid, mid, 4);
        assert!((t[0] as i32 - 128).abs() <= 1 && t[1] == 255, "half through, fully covered: {t:?}");
        assert_eq!(read_texel(&device, &queue, &extras.extra, mid, mid, 4)[1], 0, "alpha untouched");
        let undo = brush.end(&device, &queue).expect("painted");
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &extras.trans, mid, mid, 4)[1], 0, "undo takes it away");

        // Erasing it again leaves the colour, and a stroke of less over more mixes.
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &Paint { transmission: Some(1.0), ..paint() }, &[dab]);
        brush.paint(&device, &queue, &mesh, &view, &Paint { transmission: Some(0.0), ..paint() }, &[dab]);
        brush.end(&device, &queue).expect("painted");
        let t = read_texel(&device, &queue, &extras.trans, mid, mid, 4);
        assert_eq!(t[1], 255, "still covered after a second stroke over it: {t:?}");
    }

    /// A stroke of transmission on a layer comes out of the compositor in the set's extra map
    /// (blue), at every mip level the viewport reads.
    #[test]
    fn painted_transmission_reaches_the_sets_maps() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let mut comp = texset::Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("Test"), size());
        let layer = texset::Layer::paint(&device, "p", size());
        let pixels = layer.pixels().unwrap().clone();
        set.layers = vec![layer];
        comp.update(&device, &queue, &mut set);
        let mut brush = BrushEngine::new(&device, &queue);
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &Paint { transmission: Some(1.0), ..paint() }, &[dab]);
        brush.end(&device, &queue).expect("painted");
        set.touch();
        comp.update(&device, &queue, &mut set);
        assert!(set.transmissive);
        let mid = (size() / 2) as usize;
        let at = |level: u32| {
            let n = (size() >> level) as usize;
            let extra = set.maps().read_extras(&device, &queue, level)[0].clone();
            extra[((n / 2) * n + n / 2) * 4 + 2]
        };
        let _ = mid;
        assert!(at(0) > 250, "level 0: {}", at(0));
        assert!(at(2) > 250, "level 2: {}", at(2));
    }

    /// Masks are one channel: painting black hides, undo shows again, and painting a layer
    /// after a mask (one stroke copy each) still works.
    #[test]
    fn paints_masks_and_undo_restores_them() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let mask = texset::Mask::white(&device, &queue, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        let mid = size() / 2;
        brush.begin(&device, &queue, Target::Mask(&mask));
        brush.paint(&device, &queue, &mesh, &view, &Paint { colour: [0.0; 3], ..paint() }, &[dab]);
        assert_eq!(read_texel(&device, &queue, &mask.texture, mid, mid, 1)[0], 0, "painted black");
        assert_eq!(read_texel(&device, &queue, &mask.texture, 10, 10, 1)[0], 255, "corner still white");
        let undo = brush.end(&device, &queue).expect("painted");
        undo.restore(&device, &queue);
        assert_eq!(read_texel(&device, &queue, &mask.texture, mid, mid, 1)[0], 255, "undo shows it again");

        let pixels = texset::PaintPixels::new(&device, size());
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4), vec![255, 0, 0, 255]);
        brush.end(&device, &queue);
    }

    /// One engine paints layers of different sizes in turn (materials with sizes of their
    /// own), the dab landing in the same place on each and undo covering it.
    #[test]
    fn paints_layers_of_any_size() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let mut brush = BrushEngine::new(&device, &queue);
        for n in [512, 2048, 512] {
            let pixels = texset::PaintPixels::new(&device, n);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
            brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
            assert_eq!(read_texel(&device, &queue, &pixels.color, n / 2, n / 2, 4), vec![255, 0, 0, 255], "centre painted at {n}");
            assert_eq!(read_texel(&device, &queue, &pixels.color, n / 20, n / 20, 4)[3], 0, "corner untouched at {n}");
            let undo = brush.end(&device, &queue).expect("the stroke changed something");
            undo.restore(&device, &queue);
            assert_eq!(read_texel(&device, &queue, &pixels.color, n / 2, n / 2, 4)[3], 0, "undo clears the dab at {n}");
        }
    }

    #[test]
    fn stamped_dabs_paint_the_stamp_turned_to_their_angle() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // White on the left half, black on the right.
        let n = 64u32;
        let rgba = (0..n * n).flat_map(|i| if i % n < n / 2 { [255u8; 4] } else { [0, 0, 0, 255] }).collect();
        brush.set_stamp(&device, &queue, Some(&crate::mesh::Image { width: n, height: n, rgba }));
        let stamped = Paint { stamped: true, ..paint() };
        let mid = size() / 2;
        // About ten texels to a screen pixel, so 100 texels is well inside a 20 px dab.
        let (left, right) = (mid - 100, mid + 100);
        for (turn, painted, bare) in [([1.0, 0.0], left, right), ([-1.0, 0.0], right, left)] {
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, turn, ..Default::default() };
            brush.paint(&device, &queue, &mesh, &view, &stamped, &[dab]);
            assert_eq!(read_texel(&device, &queue, &pixels.color, painted, mid, 4)[3], 255, "turn {turn:?}: the white half paints");
            assert_eq!(read_texel(&device, &queue, &pixels.color, bare, mid, 4)[3], 0, "turn {turn:?}: the black half doesn't");
            brush.end(&device, &queue).expect("painted").restore(&device, &queue);
        }
    }

    #[test]
    fn a_decal_lands_its_picture_and_moving_it_leaves_nothing_behind() {
        let (device, queue) = gpu();
        let (vb, ib, _) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // 8 x 8: the left half opaque red, the right half see-through.
        let rgba = (0..64).flat_map(|i| if i % 8 < 4 { [255, 0, 0, 255] } else { [0, 0, 255, 0] }).collect();
        let px = crate::brush_texture::Pixels::from_image(crate::mesh::Image { width: 8, height: 8, rgba });
        brush.set_decal(&crate::brush_texture::GpuTexture::upload(&device, &queue, &px));
        let decal = Paint { decal: true, colour: [0.0, 1.0, 0.0], ..paint() };
        // A texel of the square at a point on it (the quad's UVs run x right, y down).
        let texel = |x: f32, y: f32| (((x + 1.0) * 0.5 * size() as f32) as u32, ((1.0 - y) * 0.5 * size() as f32) as u32);
        let alpha = |x: f32, y: f32| {
            let (u, v) = texel(x, y);
            read_texel(&device, &queue, &pixels.color, u, v, 4)
        };

        brush.begin(&device, &queue, Target::Layer(&pixels));
        let at = crate::decal::Placed::new(Vec3::ZERO, Vec3::Z, Vec3::Y, 1.0, 0.0, 1.0);
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        assert_eq!(alpha(-0.25, 0.0), vec![255, 0, 0, 255], "the picture's red, not the brush colour");
        assert_eq!(alpha(0.25, 0.0)[3], 0, "its see-through half lays nothing");
        assert_eq!(alpha(-0.75, 0.0)[3], 0, "nothing outside it");

        // Slid right: painted afresh, and the old spot is clean again.
        brush.restart(&device, &queue);
        let moved = at.moved_to(Vec3::new(0.5, 0.0, 0.0), Vec3::Z);
        brush.paint(&device, &queue, &mesh, &moved.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        assert_eq!(alpha(-0.25, 0.0)[3], 0, "the old spot is clean");
        assert_eq!(alpha(0.25, 0.0)[3], 255, "the new spot is painted");

        let undo = brush.end(&device, &queue).expect("it painted");
        undo.restore(&device, &queue);
        assert_eq!(alpha(0.25, 0.0)[3], 0, "one undo takes it all back");

        // Removing one leaves the layer as it was.
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        brush.cancel(&device, &queue);
        assert_eq!(alpha(-0.25, 0.0)[3], 0, "removed");
    }

    /// Lettering that has been smudged lands as the smudged picture, and moving it (or retyping
    /// it, which draws a different picture) leaves no copy of the old lettering where it was:
    /// no texel of the old spot keeps any paint.
    #[test]
    fn a_smudged_lettering_moved_or_retyped_leaves_no_copy_behind() {
        use crate::picture_ops::{apply_to_text, Kind, Op};
        let (device, queue) = gpu();
        let (vb, ib, _) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // A bar of letters, with the smudge run over it.
        let picture = |bar_rows: std::ops::Range<usize>| {
            let rgba = (0..32 * 32).flat_map(|i| if bar_rows.contains(&(i / 32)) && (4..28).contains(&(i % 32)) { [200, 20, 20, 255] } else { [200, 20, 20, 0] }).collect();
            let mut px = crate::brush_texture::Pixels::from_image(crate::mesh::Image { width: 32, height: 32, rgba });
            px.height = crate::mesh::Image { width: 32, height: 32, rgba: vec![128; 32 * 32 * 4] };
            let mut smudge = Op::new(Kind::Smudge, 0.1, 0.8, 0.6, [0; 3]);
            smudge.points = vec![[0.5, 0.5], [0.5, 0.2]];
            apply_to_text(&mut px, &[smudge]);
            px
        };
        let decal = Paint { decal: true, colour: [0.0, 1.0, 0.0], ..paint() };
        let texel = |x: f32, y: f32| (((x + 1.0) * 0.5 * size() as f32) as u32, ((1.0 - y) * 0.5 * size() as f32) as u32);
        let alpha_at = |x: f32, y: f32| {
            let (u, v) = texel(x, y);
            read_texel(&device, &queue, &pixels.color, u, v, 4)[3]
        };
        let old_spot = || -> u32 { (0..9).flat_map(|i| (0..9).map(move |j| (-0.18 + 0.045 * i as f32, -0.18 + 0.045 * j as f32))).map(|(x, y)| alpha_at(x, y) as u32).sum() };

        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.set_decal(&crate::brush_texture::GpuTexture::upload(&device, &queue, &picture(14..18)));
        let at = crate::decal::Placed::new(Vec3::ZERO, Vec3::Z, Vec3::Y, 0.4, 0.0, 1.0);
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        assert!(old_spot() > 0, "the smudged lettering is there");

        // Retyped (a different picture, the same smudge over it) and moved: the old spot is clean.
        brush.restart(&device, &queue);
        brush.set_decal(&crate::brush_texture::GpuTexture::upload(&device, &queue, &picture(10..22)));
        let moved = at.moved_to(Vec3::new(0.6, 0.0, 0.0), Vec3::Z);
        brush.paint(&device, &queue, &mesh, &moved.view(4.0), &decal, &[crate::decal::Placed::dab(1.0)]);
        assert_eq!(old_spot(), 0, "nothing of the old lettering is left where it was");
        assert!(alpha_at(0.6, 0.0) > 0, "and it's painted where it went");
        brush.cancel(&device, &queue);
    }

    #[test]
    fn grain_keeps_paint_off_its_low_points_until_pushed() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        // All low point.
        brush.set_grain(&device, &queue, Some(&crate::mesh::Image { width: 4, height: 4, rgba: [0, 0, 0, 255].repeat(16) }));
        let mid = size() / 2;
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        for (depth, alpha) in [(1.0, 0), (0.5, 255)] {
            brush.begin(&device, &queue, Target::Layer(&pixels));
            let grained = Paint { grain: Some(GrainPaint { tile: 0.5, depth }), ..paint() };
            brush.paint(&device, &queue, &mesh, &view, &grained, &[dab]);
            assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], alpha, "depth {depth}");
            if let Some(undo) = brush.end(&device, &queue) {
                undo.restore(&device, &queue);
            }
        }
    }

    #[test]
    fn opacity_caps_overlapping_dabs_and_erase_removes() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        let mid = size() / 2;
        let half = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 20.0, squash: 1.0, strength: 0.5, flow: 1.0, ..Default::default() };

        brush.begin(&device, &queue, Target::Layer(&pixels));
        for _ in 0..5 {
            brush.paint(&device, &queue, &mesh, &view, &paint(), &[half, half]);
        }
        let a = read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3];
        assert!((a as i32 - 128).abs() <= 1, "one stroke at 50% stays at 50%, got {a}");
        brush.end(&device, &queue);

        let erase = Paint { mode: Mode::Erase, ..paint() };
        let full = Dab { strength: 1.0, ..half };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &erase, &[full]);
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "erased");
        brush.end(&device, &queue);
    }

    #[test]
    fn texture_paints_its_colours_and_skips_see_through_parts() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        // 8 x 8: the left half opaque red, the right half see-through blue.
        let mut rgba = Vec::new();
        for _ in 0..8 {
            for x in 0..8 {
                rgba.extend_from_slice(if x < 4 { &[255, 0, 0, 255] } else { &[0, 0, 255, 0] });
            }
        }
        let img = crate::mesh::Image { width: 8, height: 8, rgba };
        let tex = crate::brush_texture::GpuTexture::upload(&device, &queue, &crate::brush_texture::Pixels::from_image(img));
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.set_texture(&tex);
        let textured = Paint {
            mode: Mode::Fill,
            colour: [0.0, 1.0, 0.0],
            texture: Some(TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 1.0, rotation: 0.0, offset: [0.0; 2], break_up: false }),
            ..paint()
        };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &textured, &[]);
        let left = read_texel(&device, &queue, &pixels.color, size() / 4, size() / 2, 4);
        assert_eq!(left, vec![255, 0, 0, 255], "the texture's red, not the brush colour");
        let right = read_texel(&device, &queue, &pixels.color, size() * 3 / 4, size() / 2, 4);
        assert_eq!(right[3], 0, "nothing lands where the texture is see-through");
        brush.end(&device, &queue);
    }

    /// A texture with an effects map paints its own glow, sheen and subsurface, per texel,
    /// scaling the sliders; and with alpha painted, a cut-out lands everywhere, its holes
    /// painted as the layer's alpha rather than left unpainted.
    #[test]
    fn texture_paints_its_own_glow_and_cut_out() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        // 8 x 8: the left half solid and glowing, the right half a hole with no glow; sheen and
        // subsurface a half everywhere.
        let (mut rgba, mut surface, mut fx) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..8 {
            for x in 0..8 {
                let left = x < 4;
                rgba.extend_from_slice(&[200, 200, 200, if left { 255 } else { 0 }]);
                surface.extend_from_slice(&[128, 128, 0, 255]);
                fx.extend_from_slice(&[if left { 255 } else { 0 }, 128, 128, 255]);
            }
        }
        let image = |rgba| crate::mesh::Image { width: 8, height: 8, rgba };
        let px = crate::brush_texture::Pixels {
            colour: image(rgba),
            height: image(surface),
            effects: Some(image(fx)),
            rough_map: true,
            metal_map: false,
            found: vec!["colour", "glow", "sheen", "subsurface", "cut-out"],
        };
        let tex = crate::brush_texture::GpuTexture::upload(&device, &queue, &px);
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.set_texture(&tex);
        let textured = Paint {
            mode: Mode::Fill,
            texture: Some(TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 1.0, rotation: 0.0, offset: [0.0; 2], break_up: false }),
            glow: Some(1.0),
            alpha: Some(1.0),
            sheen: Some(1.0),
            subsurface: Some(0.5),
            ..paint()
        };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &textured, &[]);
        let (l, r) = (size() / 4, size() * 3 / 4);
        let mid = size() / 2;
        let glow = |x| half::f16::from_le_bytes(read_texel(&device, &queue, &pixels.mat, x, mid, 8)[6..8].try_into().unwrap()).to_f32();
        assert!((glow(l) - 1.0).abs() < 0.02 && glow(r).abs() < 0.02, "glow where the map glows: {} {}", glow(l), glow(r));
        assert_eq!(read_texel(&device, &queue, &pixels.color, r, mid, 4)[3], 255, "a cut-out's colour lands in its holes too");
        let extras = pixels.extras().expect("alpha makes the textures");
        let (al, ar) = (read_texel(&device, &queue, &extras.extra, l, mid, 4), read_texel(&device, &queue, &extras.extra, r, mid, 4));
        assert_eq!((al[0], al[1], ar[0], ar[1]), (255, 255, 0, 255), "solid on the left, a hole on the right, both painted");
        let e = read_texel(&device, &queue, &extras.effects, l, mid, 4);
        assert!(e[0].abs_diff(128) <= 2 && e[2].abs_diff(64) <= 2, "sheen and subsurface are the map's times the slider's: {e:?}");
        brush.end(&device, &queue);
    }

    /// A texture whose surface alpha is how solid it is (a graph's Transmission output) paints
    /// that much transmission, per texel, in place of the slider.
    #[test]
    fn texture_paints_its_own_transmission() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        // 8 x 8: the left half solid, the right half a quarter solid (three quarters through).
        let (mut rgba, mut surface) = (Vec::new(), Vec::new());
        for _ in 0..8 {
            for x in 0..8 {
                rgba.extend_from_slice(&[200, 200, 200, 255]);
                surface.extend_from_slice(&[128, 128, 0, if x < 4 { 255 } else { 64 }]);
            }
        }
        let image = |rgba| crate::mesh::Image { width: 8, height: 8, rgba };
        let px = crate::brush_texture::Pixels { colour: image(rgba), height: image(surface), effects: None, rough_map: true, metal_map: false, found: vec!["colour", "transmission"] };
        assert!(px.has_transmission());
        let tex = crate::brush_texture::GpuTexture::upload(&device, &queue, &px);
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.set_texture(&tex);
        let textured = Paint {
            mode: Mode::Fill,
            texture: Some(TexturePaint { projection: crate::brush_texture::Projection::Uv, tile: 1.0, rotation: 0.0, offset: [0.0; 2], break_up: false }),
            transmission: Some(0.0),
            ..paint()
        };
        brush.begin(&device, &queue, Target::Layer(&pixels));
        brush.paint(&device, &queue, &mesh, &view, &textured, &[]);
        let trans = &pixels.extras().expect("transmission makes the textures").trans;
        let left = read_texel(&device, &queue, trans, size() / 4, size() / 2, 4);
        let right = read_texel(&device, &queue, trans, size() * 3 / 4, size() / 2, 4);
        assert_eq!((left[0], left[1]), (0, 255), "solid where the texture is solid");
        assert!(right[0].abs_diff(191) <= 2 && right[1] == 255, "three quarters through where it's a quarter solid: {right:?}");
        brush.end(&device, &queue);
    }

    #[test]
    fn only_the_chosen_triangles_are_painted() {
        let (device, queue) = gpu();
        let (vb, ib, view) = quad(&device);
        // The first of the quad's two triangles: below the diagonal from (-1,-1) to (1,1).
        let first = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[0u32, 1, 2]),
            usage: wgpu::BufferUsages::INDEX,
        });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: Some((&first, 3)), stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 400.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        assert_eq!(read_texel(&device, &queue, &pixels.color, size() * 3 / 4, size() * 3 / 4, 4)[3], 255, "chosen triangle painted");
        assert_eq!(read_texel(&device, &queue, &pixels.color, size() / 4, size() / 4, 4)[3], 0, "the other one left alone");
        brush.end(&device, &queue);
    }

    #[test]
    fn hidden_surfaces_are_not_painted() {
        let (device, queue) = gpu();
        let (_, _, view) = quad(&device);
        // The painted square at z = 0, and a smaller square in front of its middle (another
        // material, not painted) that hides it from the camera.
        let v = |x: f32, y: f32, z: f32| Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0, 0.0), v(1.0, -1.0, 0.0), v(1.0, 1.0, 0.0), v(-1.0, 1.0, 0.0), v(-0.3, -0.3, 1.0), v(0.3, -0.3, 1.0), v(0.3, 0.3, 1.0), v(-0.3, 0.3, 1.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        // Covers the whole view.
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 400.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "hidden middle stays clean");
        assert_eq!(read_texel(&device, &queue, &pixels.color, 40, 40, 4)[3], 255, "visible corner painted");
        brush.end(&device, &queue);
    }

    /// With the square in front hidden, it no longer hides what's behind it: the middle takes paint.
    #[test]
    fn a_hidden_surface_no_longer_hides_what_is_behind_it() {
        let (device, queue) = gpu();
        let (_, _, view) = quad(&device);
        let v = |x: f32, y: f32, z: f32| Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0, 0.0), v(1.0, -1.0, 0.0), v(1.0, 1.0, 0.0), v(-1.0, 1.0, 0.0), v(-0.3, -0.3, 1.0), v(0.3, -0.3, 1.0), v(0.3, 0.3, 1.0), v(-0.3, 0.3, 1.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: Some(vec![0..6]), long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let dab = Dab { center: [128.0, 128.0], axis: [1.0, 0.0], radius: 400.0, squash: 1.0, strength: 1.0, flow: 1.0, ..Default::default() };
        brush.paint(&device, &queue, &mesh, &view, &paint(), &[dab]);
        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 255, "the part in front is hidden, so the middle behind it is painted");
        brush.end(&device, &queue);
    }

    #[test]
    fn a_decal_stops_at_the_first_surface_it_meets() {
        let (device, queue) = gpu();
        // The painted square at z = 0, and a smaller one (not painted) just in front of its middle.
        let v = |x: f32, y: f32, z: f32| Vertex { pos: [x, y, z], normal: [0.0, 0.0, 1.0], uv: [(x + 1.0) * 0.5, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-1.0, -1.0, 0.0), v(1.0, -1.0, 0.0), v(1.0, 1.0, 0.0), v(-1.0, 1.0, 0.0), v(-0.3, -0.3, 0.5), v(0.3, -0.3, 0.5), v(0.3, 0.3, 0.5), v(-0.3, 0.3, 0.5)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mesh = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![0..6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let pixels = texset::PaintPixels::new(&device, size());
        let mut brush = BrushEngine::new(&device, &queue);
        brush.begin(&device, &queue, Target::Layer(&pixels));
        let at = crate::decal::Placed::new(Vec3::ZERO, Vec3::Z, Vec3::Y, 1.6, 0.0, 1.0);
        brush.paint(&device, &queue, &mesh, &at.view(4.0), &Paint { decal: true, ..paint() }, &[crate::decal::Placed::dab(1.0)]);
        let mid = size() / 2;
        assert_eq!(read_texel(&device, &queue, &pixels.color, mid, mid, 4)[3], 0, "hidden middle stays clean");
        let edge = (size() as f32 * 0.25) as u32;
        assert_eq!(read_texel(&device, &queue, &pixels.color, edge, mid, 4)[3], 255, "the rest of it lands");
        brush.end(&device, &queue);
    }

    #[test]
    fn maps_are_padded_past_island_edges() {
        let (device, queue) = gpu();
        // One triangle covering the left half of the UV square only.
        let v = |u: f32, w: f32| Vertex { pos: [u, w, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(0.0, 0.0), v(0.5, 0.0), v(0.5, 1.0), v(0.0, 1.0)];
        let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let mut comp = texset::Compositor::new(&device, &queue);
        let mut set = comp.new_set(&device, &queue, &crate::mesh::Material::named("Test"), size());
        // Green inside the island, blue outside it: the blue must never show.
        let layer = texset::Layer::paint(&device, "p", size());
        let mut rgba = Vec::with_capacity((size() * size() * 4) as usize);
        for _ in 0..size() {
            for x in 0..size() {
                rgba.extend_from_slice(if x < size() / 2 { &[10, 200, 30, 255] } else { &[0, 0, 255, 255] });
            }
        }
        queue.write_texture(
            layer.pixels().unwrap().color.as_image_copy(),
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size() * 4), rows_per_image: Some(size()) },
            wgpu::Extent3d { width: size(), height: size(), depth_or_array_layers: 1 },
        );
        set.layers = vec![layer];
        comp.update(&device, &queue, &mut set);
        let color = set.output_textures()[0].clone();
        assert_eq!(read_texel(&device, &queue, &color, size() * 3 / 4, size() / 2, 4), vec![0, 0, 255, 0], "unpadded first");
        let ids = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[1u32; 6]), usage: wgpu::BufferUsages::VERTEX });
        comp.set_islands(&device, &queue, &mut set, &vb, &ids, &ib, &[0..6], false);
        comp.update(&device, &queue, &mut set);
        let px = read_texel(&device, &queue, &color, size() * 3 / 4, size() / 2, 4);
        assert_eq!(px, vec![10, 200, 30, 0], "outside the island takes the nearest island colour");
    }

    /// A unit sphere, its UVs spread over the whole texture: rows of latitude down, columns of
    /// longitude across.
    fn sphere() -> (Vec<Vertex>, Vec<u32>) {
        let (rows, cols) = (16u32, 32u32);
        let mut verts = Vec::new();
        for i in 0..=rows {
            for j in 0..=cols {
                let (th, ph) = (std::f32::consts::PI * i as f32 / rows as f32, std::f32::consts::TAU * j as f32 / cols as f32);
                let p = [th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin()];
                verts.push(Vertex { pos: p, normal: p, uv: [j as f32 / cols as f32, i as f32 / rows as f32], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut idx = Vec::new();
        for i in 0..rows {
            for j in 0..cols {
                let a = i * (cols + 1) + j;
                let b = a + cols + 1;
                idx.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        (verts, idx)
    }

    /// Paints `frames` of dabs twice, copying every tile and then only the tiles the boxes say
    /// the dabs reach, and checks the layers come out the same and nothing was missed. Returns
    /// how many tiles the second stroke copied, out of how many.
    fn same_with_boxes(verts: &[Vertex], idx: &[u32], stand_ins: Option<&[Vertex]>, view: &View, paint: &Paint, frames: &[Vec<Dab>]) -> (usize, usize) {
        let (device, queue) = gpu();
        let size = 2048;
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(idx), usage: wgpu::BufferUsages::INDEX });
        let sb = stand_ins.map(|s| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(s), usage: wgpu::BufferUsages::VERTEX }));
        #[allow(clippy::single_range_in_vec_init)] // One range, in a list of them.
        let ranges = vec![0..idx.len() as u32];
        let boxes = TileBoxes::new(size, verts, idx.chunks(3).map(|t| [t[0], t[1], t[2]]));
        let stand_boxes = stand_ins.map(|s| TileBoxes::of_corners(size, s));
        let mut out = Vec::new();
        let mut copied = (0, 0);
        for with in [false, true] {
            let mesh = MeshDraw {
                vertices: &vb,
                indices: &ib,
                ranges: ranges.clone(),
                only: None,
                stand_ins: sb.as_ref().zip(stand_ins).map(|(b, s)| (b, s.len() as u32)),
                reach: with.then_some(&boxes),
                stand_in_reach: if with { stand_boxes.as_ref() } else { None },
                occluders: None,
                long_z: false,
            };
            let pixels = texset::PaintPixels::new(&device, size);
            let mut brush = BrushEngine::new(&device, &queue);
            brush.begin(&device, &queue, Target::Layer(&pixels));
            for dabs in frames {
                brush.paint(&device, &queue, &mesh, view, paint, dabs);
            }
            copied = (brush.sized.placed.len(), tile_count(size));
            brush.end(&device, &queue).expect("the stroke painted");
            assert!(!brush.missed(), "a dab reached a tile the stroke hadn't copied ({with})");
            out.push([&pixels.color, &pixels.cov].map(|t| texset::read_level(&device, &queue, t, 0, 4).1));
        }
        assert!(out[0] == out[1], "copying only the reached tiles paints the same");
        copied
    }

    fn dab_at(x: f32, y: f32, radius: f32) -> Dab {
        Dab { center: [x, y], axis: [0.6, 0.8], radius, squash: 0.4, strength: 1.0, flow: 1.0, turn: [0.8, 0.6], _pad: [0.0; 2] }
    }

    #[test]
    fn a_stroke_copies_only_the_tiles_it_reaches_and_misses_none() {
        let (verts, idx) = sphere();
        // Round the side of the sphere seen at a slant, mirrored across x: the mirror images
        // land round the other side, in tiles of their own.
        let eye = Vec3::new(1.2, 0.8, 2.6);
        let view = View { view_proj: Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), eye, size: [256, 256], along: None, flat: false };
        let frames: Vec<Vec<Dab>> = (0..6).map(|k| (0..8).map(|d| dab_at(70.0 + (k * 8 + d) as f32 * 2.5, 90.0 + (k * 8 + d) as f32 * 1.2, 9.0)).collect()).collect();
        let mirrored = Paint { mirror: Some((1, [0.0; 3])), ..paint() };
        let (copied, of) = same_with_boxes(&verts, &idx, None, &view, &mirrored, &frames);
        assert!(copied > 0 && copied < of, "copied {copied} of {of} tiles");
        // Turned round the up axis in six, with a mirror across x as well: the copies' tiles are found too.
        let radial = Paint { mirror: Some((symmetry_mask(1, Some((1, 6))), [0.0; 3])), ..paint() };
        let (copied, of) = same_with_boxes(&verts, &idx, None, &view, &radial, &frames);
        assert!(copied > 0 && copied <= of, "copied {copied} of {of} tiles");
        // A short stroke copies a few tiles.
        let (copied, of) = same_with_boxes(&verts, &idx, None, &view, &paint(), &frames[..1]);
        assert!(copied > 0 && copied <= of / 4, "copied {copied} of {of} tiles");
        // Stamps reach past the radius into their corners.
        let stamped = Paint { stamped: true, ..paint() };
        same_with_boxes(&verts, &idx, None, &view, &stamped, &frames);
        // A decal, straight along its direction.
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let decal_view = View { view_proj: Mat4::orthographic_rh(-1.2, 1.2, -1.2, 1.2, 0.1, 10.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), eye, size: [256, 256], along: Some(Vec3::Z), flat: false };
        let decal = Paint { decal: true, ..paint() };
        let (copied, of) = same_with_boxes(&verts, &idx, None, &decal_view, &decal, &[vec![Dab { center: [100.0, 140.0], axis: [1.0, 0.0], radius: 40.0, squash: 1.0, strength: 1.0, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] }]]);
        assert!(copied < of / 2, "copied {copied} of {of} tiles");
    }

    #[test]
    fn the_flat_view_and_stand_ins_copy_the_tiles_they_reach() {
        let (verts, idx) = sphere();
        // The texture laid flat across the view.
        let flat = View { view_proj: Mat4::orthographic_rh(0.0, 1.0, 1.0, 0.0, -1.0, 1.0), eye: Vec3::Z, size: [256, 256], along: None, flat: true };
        let frames = vec![vec![dab_at(60.0, 60.0, 12.0), dab_at(200.0, 180.0, 20.0)], vec![dab_at(255.0, 10.0, 8.0)]];
        let (copied, of) = same_with_boxes(&verts, &idx, None, &flat, &paint(), &frames);
        assert!(copied < of / 4, "copied {copied} of {of} tiles");
        // A stand-in standing where the dab is, painting texels in the far corner.
        let v = |x: f32, y: f32, u: f32, w: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], tangent: [1.0, 0.0, 0.0, 1.0] };
        let stand = [v(0.2, 0.2, 0.9, 0.9), v(0.3, 0.2, 0.99, 0.9), v(0.2, 0.3, 0.9, 0.99)];
        let (copied, of) = same_with_boxes(&verts, &idx, Some(&stand), &flat, &paint(), &[vec![dab_at(64.0, 64.0, 20.0)]]);
        assert!(copied < of / 4, "copied {copied} of {of} tiles");
    }

    #[test]
    fn a_fill_copies_the_tiles_its_triangles_cover() {
        let (verts, _) = sphere();
        // The top cap only: its UVs are the texture's first rows.
        let idx: Vec<u32> = sphere().1[..32 * 6].to_vec();
        let (copied, of) = same_with_boxes(&verts, &idx, None, &View { flat: true, ..quad(&gpu().0).2 }, &Paint { mode: Mode::Fill, ..paint() }, &[vec![]]);
        assert!(copied <= of / 8, "copied {copied} of {of} tiles");
    }

    thread_local! {
        /// Rows of copy the video memory has room for, old and new together, when set.
        pub static ROOM_ROWS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn a_big_copy_with_no_room_beside_it_still_grows() {
        // 8K's copy stopped at half the texture when the whole one didn't fit beside it, and
        // the stroke left the rest of its tiles unpainted.
        let (device, queue) = gpu();
        let mut copy = TileCopy::new(&device, 4096);
        assert!(copy.ensure(&device, 1, false, false));
        let all = copy.cols * copy.cols;
        let mut enc = device.create_command_encoder(&Default::default());
        assert_eq!(copy.grow(&device, &queue, &mut enc, all / 2), all / 2);
        queue.submit([enc.finish()]);
        ROOM_ROWS.set(Some(copy.cols));
        let mut enc = device.create_command_encoder(&Default::default());
        let room = copy.grow(&device, &queue, &mut enc, all / 2 + 1);
        queue.submit([enc.finish()]);
        ROOM_ROWS.set(None);
        assert_eq!(room, all, "the copy holds every tile");
    }

    #[test]
    fn a_copy_grown_through_main_memory_keeps_what_it_held() {
        let (device, queue) = gpu();
        let mut copy = TileCopy::new(&device, 2048);
        assert!(copy.ensure(&device, 3, false, false));
        let rows = copy.rows;
        let colour = &copy.base[0].as_ref().expect("made").0;
        let texel = [10u8, 20, 30, 40];
        let at = |x: u32, y: u32| wgpu::TexelCopyTextureInfo { texture: colour, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All };
        let one = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
        queue.write_texture(at(300, rows * TILE - 1), &texel, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None }, one);
        let room = copy.grow_through_memory(&device, &queue, &[rows * 2]);
        assert_eq!(room, copy.cols * rows * 2);
        assert_eq!(copy.rows, rows * 2);
        let colour = &copy.base[0].as_ref().expect("made again").0;
        assert_eq!(colour.height(), rows * 2 * TILE);
        assert_eq!(read_texel(&device, &queue, colour, 300, rows * TILE - 1, 4), texel.to_vec(), "the held texel came back");
    }

    /// Two tiles side by side, as UDIM tiles 1001 and 1002 lie, each with its own texture: a dab on
    /// the line between them paints both, each the same distance from the line, so the stroke
    /// carries on over the border with no seam.
    #[test]
    fn a_dab_over_a_tile_border_paints_both_tiles_alike() {
        const N: u32 = 512;
        let (device, queue) = gpu();
        let v = |x: f32, y: f32, u: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        // Tile 1001 is the left half of the strip and 1002 the right, each with UVs in its own square.
        let verts = [v(-2.0, -1.0, 0.0), v(0.0, -1.0, 1.0), v(0.0, 1.0, 1.0), v(-2.0, 1.0, 0.0), v(0.0, -1.0, 0.0), v(2.0, -1.0, 1.0), v(2.0, 1.0, 1.0), v(0.0, 1.0, 0.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view = View { view_proj: Mat4::orthographic_rh(-2.0, 2.0, -1.0, 1.0, 0.1, 10.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), eye, size: [512, 256], along: None, flat: false };
        let draw = |range: std::ops::Range<u32>| MeshDraw { vertices: &vb, indices: &ib, ranges: vec![range], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let (left, right) = (texset::PaintPixels::new(&device, N), texset::PaintPixels::new(&device, N));
        let mut engine = BrushEngine::new(&device, &queue);
        let mut slot = StrokeSlot::new(&device);
        engine.begin(&device, &queue, Target::Layer(&left));
        engine.swap_slot(&mut slot);
        engine.begin(&device, &queue, Target::Layer(&right));
        engine.swap_slot(&mut slot);
        // Three dabs along the line: one on it, one either side.
        let dabs: Vec<Dab> = [200.0, 256.0, 312.0].iter().map(|&x| Dab { center: [x, 128.0], axis: [1.0, 0.0], radius: 40.0, squash: 1.0, strength: 1.0, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] }).collect();
        engine.paint(&device, &queue, &draw(0..6), &view, &paint(), &dabs);
        engine.swap_slot(&mut slot);
        engine.paint(&device, &queue, &draw(6..12), &view, &paint(), &dabs);
        engine.swap_slot(&mut slot);
        let first = engine.end(&device, &queue);
        engine.swap_slot(&mut slot);
        let second = engine.end(&device, &queue);
        engine.swap_slot(&mut slot);
        assert!(first.is_some() && second.is_some(), "each tile has its own undo step");
        let red = |p: &texset::PaintPixels, x: u32, y: u32| read_texel(&device, &queue, &p.color, x, y, 4)[0];
        let mid = N / 2;
        // Beside the line on each side, as strong as each other and as strong as a dab's middle.
        for k in [0, 5, 20, 60] {
            let (a, b) = (red(&left, N - 1 - k, mid), red(&right, k, mid));
            assert!(a > 200 && a.abs_diff(b) <= 2, "{k} texels either side of the border: {a} and {b}");
        }
        // The dabs reach 40 + 56 pixels (about 100 texels) from the line, and no further.
        assert_eq!(red(&left, N - 1 - 200, mid), 0);
        assert_eq!(red(&right, 200, mid), 0);
        // Down the line the same: the rows either side match.
        for y in [mid - 30, mid + 30] {
            assert!(red(&left, N - 1, y).abs_diff(red(&right, 0, y)) <= 2);
        }
    }

    /// A fill over a UDIM material's tiles covers all of each: laid once for the material, every
    /// tile's own texture is filled to its edges.
    #[test]
    fn a_fill_covers_every_tile_of_a_material() {
        const N: u32 = 256;
        let (device, queue) = gpu();
        let v = |x: f32, y: f32, u: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-2.0, -1.0, 0.0), v(0.0, -1.0, 1.0), v(0.0, 1.0, 1.0), v(-2.0, 1.0, 0.0), v(0.0, -1.0, 0.0), v(2.0, -1.0, 1.0), v(2.0, 1.0, 1.0), v(0.0, 1.0, 0.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view = View { view_proj: Mat4::orthographic_rh(-2.0, 2.0, -1.0, 1.0, 0.1, 10.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), eye, size: [512, 256], along: None, flat: false };
        let tiles = [texset::PaintPixels::new(&device, N), texset::PaintPixels::new(&device, N)];
        let mut engine = BrushEngine::new(&device, &queue);
        for (k, pixels) in tiles.iter().enumerate() {
            let draw = MeshDraw { vertices: &vb, indices: &ib, ranges: vec![k as u32 * 6..k as u32 * 6 + 6], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
            engine.begin(&device, &queue, Target::Layer(pixels));
            engine.paint(&device, &queue, &draw, &view, &Paint { mode: Mode::Fill, ..paint() }, &[]);
            assert!(engine.end(&device, &queue).is_some());
        }
        for (k, pixels) in tiles.iter().enumerate() {
            let (_, bytes) = texset::read_level(&device, &queue, &pixels.color, 0, 4);
            let missing = bytes.chunks_exact(4).filter(|t| t[0] < 250).count();
            assert_eq!(missing, 0, "tile {k}: {missing} texels of {} unfilled", N * N);
        }
    }

    /// What a stroke over a tile border costs next to one in a tile (run with --ignored --nocapture):
    /// each frame paints the other tile too, which is the most it can cost.
    #[test]
    #[ignore]
    fn a_stroke_over_a_border_costs_about_two() {
        const N: u32 = 2048;
        let (device, queue) = gpu();
        let v = |x: f32, y: f32, u: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, (1.0 - y) * 0.5], tangent: [1.0, 0.0, 0.0, 1.0] };
        let verts = [v(-2.0, -1.0, 0.0), v(0.0, -1.0, 1.0), v(0.0, 1.0, 1.0), v(-2.0, 1.0, 0.0), v(0.0, -1.0, 0.0), v(2.0, -1.0, 1.0), v(2.0, 1.0, 1.0), v(0.0, 1.0, 0.0)];
        let idx: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let view = View { view_proj: Mat4::orthographic_rh(-2.0, 2.0, -1.0, 1.0, 0.1, 10.0) * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), eye, size: [1600, 800], along: None, flat: false };
        let draw = |range: std::ops::Range<u32>| MeshDraw { vertices: &vb, indices: &ib, ranges: vec![range], only: None, stand_ins: None, reach: None, stand_in_reach: None, occluders: None, long_z: false };
        let frames = 120;
        let dabs = |k: usize| -> Vec<Dab> { (0..6).map(|d| Dab { center: [300.0 + (k * 6 + d) as f32 * 3.0, 400.0], axis: [1.0, 0.0], radius: 40.0, squash: 1.0, strength: 1.0, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] }).collect() };
        let (a, b) = (texset::PaintPixels::new(&device, N), texset::PaintPixels::new(&device, N));
        let mut engine = BrushEngine::new(&device, &queue);
        let mut slot = StrokeSlot::new(&device);
        let wait = || device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mut run = |both: bool| {
            engine.begin(&device, &queue, Target::Layer(&a));
            if both {
                engine.swap_slot(&mut slot);
                engine.begin(&device, &queue, Target::Layer(&b));
                engine.swap_slot(&mut slot);
            }
            wait();
            let start = std::time::Instant::now();
            for k in 0..frames {
                engine.paint(&device, &queue, &draw(0..6), &view, &paint(), &dabs(k));
                if both {
                    engine.swap_slot(&mut slot);
                    engine.paint(&device, &queue, &draw(6..12), &view, &paint(), &dabs(k));
                    engine.swap_slot(&mut slot);
                }
            }
            wait();
            let took = start.elapsed();
            engine.end(&device, &queue);
            if both {
                engine.swap_slot(&mut slot);
                engine.end(&device, &queue);
                engine.swap_slot(&mut slot);
            }
            took
        };
        run(false);
        let (one, two) = (run(false), run(true));
        eprintln!("{frames} frames at {N} texels: one tile {one:.1?}, over a border {two:.1?} ({:.2}x)", two.as_secs_f32() / one.as_secs_f32());
        assert!(two.as_secs_f32() < one.as_secs_f32() * 2.6, "a stroke over a border cost {two:?} against {one:?}");
    }
}
