//! Selections: which part of a texture set painting can reach.
//!
//! A selection is a grey map in the set's UV layout, white where it's selected, with soft
//! edges where it's feathered. The brush, eraser, fill and decals all multiply what they lay
//! down by it. It lives on the GPU (for painting through and for showing its outline) and as
//! bytes in memory, which is where it's combined with new shapes: a new selection, added to
//! the old one or taken out of it.

use std::collections::VecDeque;
use std::rc::Rc;

use eframe::egui_wgpu::wgpu;

use crate::texset::Mask;

/// What a new shape does to the selection already there.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Combine {
    /// Replaces it.
    #[default]
    New,
    Add,
    Remove,
}

/// How the Select tool picks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    #[default]
    Rectangle,
    Ellipse,
    /// Click a colour: everything joined to it (or anywhere, with Contiguous off) that's alike.
    Wand,
    /// Paint over part of an area and the selection grows out to its edges.
    Quick,
}

/// A selection: the map on the GPU and the same grey values in memory, one byte a texel.
#[derive(Clone)]
pub struct Selection {
    pub mask: Rc<Mask>,
    pub bytes: Rc<Vec<u8>>,
}

impl Selection {
    /// A selection from one grey byte a texel, square (the set's size).
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, bytes: Vec<u8>) -> Self {
        let size = (bytes.len() as f64).sqrt() as u32;
        let rgba: Vec<u8> = bytes.iter().flat_map(|&v| [v, v, v, 255]).collect();
        Self { mask: Rc::new(Mask::upload(device, queue, size, &rgba)), bytes: Rc::new(bytes) }
    }

    /// GPU and CPU memory it takes.
    pub fn bytes_used(&self) -> u64 {
        self.bytes.len() as u64 * 5
    }

    /// Whether anything at all is selected.
    pub fn is_empty(&self) -> bool {
        self.bytes.iter().all(|&v| v < 8)
    }
}

/// `shape` laid onto `base` (no selection when `None`).
pub fn combine(base: Option<&[u8]>, shape: &[u8], how: Combine) -> Vec<u8> {
    match (how, base) {
        (Combine::New, _) | (Combine::Add, None) => shape.to_vec(),
        (Combine::Add, Some(b)) => b.iter().zip(shape).map(|(&a, &s)| a.max(s)).collect(),
        // Taking a shape out of no selection leaves everything else selected.
        (Combine::Remove, None) => shape.iter().map(|&s| 255 - s).collect(),
        (Combine::Remove, Some(b)) => b.iter().zip(shape).map(|(&a, &s)| ((a as u32 * (255 - s as u32) + 127) / 255) as u8).collect(),
    }
}

/// Soften edges by about `radius` texels: three box blurs, which together look like a
/// Gaussian.
pub fn feather(bytes: &mut [u8], size: usize, radius: f32) {
    let r = (radius / 1.7).round() as usize;
    if r == 0 {
        return;
    }
    let mut buf: Vec<u32> = bytes.iter().map(|&v| v as u32).collect();
    let mut tmp = vec![0u32; buf.len()];
    for _ in 0..3 {
        box_pass(&buf, &mut tmp, size, r, true);
        box_pass(&tmp, &mut buf, size, r, false);
    }
    for (b, v) in bytes.iter_mut().zip(buf) {
        *b = v.min(255) as u8;
    }
}

/// One box blur along rows (or columns), edges clamped.
fn box_pass(src: &[u32], dst: &mut [u32], size: usize, r: usize, rows: bool) {
    let width = 2 * r as u32 + 1;
    for line in 0..size {
        let at = |i: usize| if rows { line * size + i } else { i * size + line };
        let get = |i: isize| src[at(i.clamp(0, size as isize - 1) as usize)];
        let mut sum: u32 = (-(r as isize)..=r as isize).map(get).sum();
        for i in 0..size {
            dst[at(i)] = (sum + width / 2) / width;
            sum += get(i as isize + r as isize + 1);
            sum -= get(i as isize - r as isize);
        }
    }
}

/// How alike two colours are, 0 (opposites) to 1 (the same): the largest channel difference.
fn alike(a: &[u8], b: [u8; 3]) -> f32 {
    let d = (0..3).map(|i| (a[i] as i32 - b[i] as i32).unsigned_abs()).max().unwrap_or(0);
    1.0 - d as f32 / 255.0
}

/// Texels whose colour is at least `similarity` alike `reference`: every one joined to a seed
/// through others like it, or with `contiguous` off, every one anywhere. `colours` is RGBA8,
/// `size` across.
pub fn similar(colours: &[u8], size: usize, seeds: &[usize], reference: [u8; 3], similarity: f32, contiguous: bool) -> Vec<u8> {
    let ok = |i: usize| alike(&colours[i * 4..i * 4 + 3], reference) >= similarity;
    let mut out = vec![0u8; size * size];
    if !contiguous {
        for (i, o) in out.iter_mut().enumerate() {
            if ok(i) {
                *o = 255;
            }
        }
        for &s in seeds {
            out[s] = 255;
        }
        return out;
    }
    let mut queue: VecDeque<usize> = VecDeque::new();
    for &s in seeds {
        if out[s] == 0 {
            out[s] = 255;
            queue.push_back(s);
        }
    }
    while let Some(i) = queue.pop_front() {
        let (x, y) = (i % size, i / size);
        let mut visit = |j: usize| {
            if out[j] == 0 && ok(j) {
                out[j] = 255;
                queue.push_back(j);
            }
        };
        if x > 0 {
            visit(i - 1);
        }
        if x + 1 < size {
            visit(i + 1);
        }
        if y > 0 {
            visit(i - size);
        }
        if y + 1 < size {
            visit(i + size);
        }
    }
    out
}

/// Carry the selection past UV island edges the way the maps are padded: each texel outside
/// an island takes the value of the nearest one inside (`padding`, packed x | y << 16). Then
/// the edge of an island never shows as an edge of the selection.
pub fn pad(bytes: &mut [u8], padding: &[u32], size: usize) {
    for (t, &p) in padding.iter().enumerate() {
        if p == u32::MAX {
            continue;
        }
        let from = (p >> 16) as usize * size + (p & 0xffff) as usize;
        if from != t && from < bytes.len() {
            bytes[t] = bytes[from];
        }
    }
}

/// The average colour of the texels at `at`.
pub fn average(colours: &[u8], at: &[usize]) -> [u8; 3] {
    if at.is_empty() {
        return [0; 3];
    }
    let mut sum = [0u64; 3];
    for &i in at {
        for c in 0..3 {
            sum[c] += colours[i * 4 + c] as u64;
        }
    }
    sum.map(|s| (s / at.len() as u64) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_and_removing_shapes() {
        let base = [0u8, 255, 255, 0];
        let shape = [255u8, 255, 0, 0];
        assert_eq!(combine(Some(&base), &shape, Combine::New), shape.to_vec());
        assert_eq!(combine(Some(&base), &shape, Combine::Add), vec![255, 255, 255, 0]);
        assert_eq!(combine(Some(&base), &shape, Combine::Remove), vec![0, 0, 255, 0]);
        assert_eq!(combine(None, &shape, Combine::Remove), vec![0, 0, 255, 255], "taken out of everything");
    }

    #[test]
    fn feathering_softens_an_edge_and_keeps_the_middle() {
        let size = 64;
        let mut b: Vec<u8> = (0..size * size).map(|i| if i % size < 32 { 255 } else { 0 }).collect();
        feather(&mut b, size, 6.0);
        let row = &b[10 * size..11 * size];
        assert_eq!(row[0], 255, "far inside stays selected");
        assert_eq!(row[63], 0, "far outside stays clear");
        assert!(row[31] > 100 && row[31] < 255 && row[32] > 0 && row[32] < 160, "edge is soft: {} {}", row[31], row[32]);
        assert!(row.windows(2).all(|w| w[0] >= w[1]), "falls off evenly");
    }

    #[test]
    fn padding_copies_the_nearest_island_texel() {
        // A 2x2 map: texel 0 is an island, 1 and 2 are padding pointing at it, 3 is far off.
        let mut b = vec![200u8, 0, 0, 7];
        pad(&mut b, &[0, 0, 0, u32::MAX], 2);
        assert_eq!(b, vec![200, 200, 200, 7]);
    }

    #[test]
    fn the_wand_stays_inside_what_is_joined_up() {
        // Two red squares with blue between: contiguous takes one, not both.
        let size = 8;
        let mut colours = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                let c: [u8; 4] = if x < 3 || x > 4 { [200, 10, 10, 255] } else { [10, 10, 200, 255] };
                colours[(y * size + x) * 4..(y * size + x) * 4 + 4].copy_from_slice(&c);
            }
        }
        let seed = 0;
        let joined = similar(&colours, size, &[seed], [200, 10, 10], 0.9, true);
        assert_eq!(joined.iter().filter(|&&v| v == 255).count(), 3 * size);
        let anywhere = similar(&colours, size, &[seed], [200, 10, 10], 0.9, false);
        assert_eq!(anywhere.iter().filter(|&&v| v == 255).count(), 6 * size);
        assert_eq!(average(&colours, &[0, 3]), [105, 10, 105]);
    }
}
