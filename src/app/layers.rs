//! What the layer panel does with whole layers: put two together, flatten a folder, lock a
//! layer's transparency, and copy layers between materials. (Moving them about is
//! [`texset::move_to_gap`]; the panel's drag is in `layer_list`.)

use super::*;
use crate::layer_merge;

/// A layer or folder kept to paste, with its own copy of every texture so painting on the
/// original afterwards doesn't change it.
pub struct LayerClip {
    /// A folder's layers, then its heading; or one layer.
    layers: Vec<Layer>,
    /// The material they came from.
    from: String,
}

impl UmberApp {
    /// A layer's textures, copied to `size` (resampled when that isn't theirs) and a mask of its own.
    fn layer_copy(&self, layer: &Layer, size: u32) -> Layer {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let mut copy = if layer.pixels().is_some_and(|p| p.size() != size) {
            let mut c = layer.clone();
            if let Some(px) = layer.pixels() {
                let fresh = texset::PaintPixels::new(device, size);
                if px.extras().is_some() {
                    fresh.ensure_extras_like(device, px);
                }
                for ((from, _), (to, _)) in px.textures().into_iter().zip(fresh.textures()) {
                    texset::resample(device, queue, from, to);
                }
                c.set_pixels(Some(Rc::new(fresh)));
            }
            c
        } else {
            layer.duplicate(device, queue)
        };
        copy.name = layer.name.clone();
        if let Some(m) = &layer.mask {
            let fresh = Mask::blank(device, size);
            texset::resample(device, queue, &m.texture, &fresh.texture);
            copy.mask = Some(Rc::new(fresh));
        }
        copy
    }

    /// Put the selected layer into the one under it.
    pub(super) fn merge_down(&mut self) {
        self.end_stroke();
        self.record_stack_changes();
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(set) = self.sets.get(self.active_set) else { return };
        let i = set.selected;
        let Some(lower) = i.checked_sub(1).and_then(|l| set.layers.get(l)) else { return };
        let Some(upper) = set.layers.get(i) else { return };
        if let Some(why) = layer_merge::blocker(lower, upper) {
            self.toast = Some((why.to_owned(), self.now));
            return;
        }
        let label = format!("Merged {} into {}", upper.name, lower.name);
        // Every tile of a UDIM material merges its own paint, into the layer that stays.
        for tile in tiles::group(&self.sets, self.active_set) {
            let set = &mut self.sets[tile];
            let (Some(lower), Some(upper)) = (set.layers.get(i - 1), set.layers.get(i)) else { continue };
            let mut merged = layer_merge::merge_down(device, queue, set.size, lower, upper);
            merged.uid = lower.uid;
            set.layers[i - 1] = merged;
            set.layers.remove(i);
            set.selected = i - 1;
        }
        self.mask_mode = false;
        self.record_stack_named(label);
    }

    /// Make the selected folder one paint layer.
    pub(super) fn flatten_folder(&mut self) {
        self.end_stroke();
        self.record_stack_changes();
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(set) = self.sets.get(self.active_set) else { return };
        let h = set.selected;
        if let Some(why) = layer_merge::flatten_blocker(&set.layers, h) {
            self.toast = Some((why.to_owned(), self.now));
            return;
        }
        let label = format!("Flattened {}", set.layers[h].name);
        for tile in tiles::group(&self.sets, self.active_set) {
            let set = &mut self.sets[tile];
            if h >= set.layers.len() {
                continue;
            }
            let Some(mut flat) = layer_merge::flatten(device, queue, set.size, &set.layers, h) else { continue };
            flat.uid = set.layers[h].uid;
            let at = texset::folder_members(&set.layers, h).start;
            set.layers.splice(at..=h, [flat]);
            set.selected = at;
        }
        self.mask_mode = false;
        self.record_stack_named(label);
    }

    /// Lock or unlock the selected layer's transparency.
    pub(super) fn toggle_alpha_lock(&mut self) {
        let Some(layer) = self.sets.get_mut(self.active_set).and_then(|s| s.layers.get_mut(s.selected)) else { return };
        layer.alpha_lock = !layer.alpha_lock;
        let msg = if layer.alpha_lock { format!("Alpha lock on {}: paint stays inside what's painted", layer.name) } else { format!("Alpha lock off on {}", layer.name) };
        self.toast = Some((msg, self.now));
    }

    /// Keep the selected layer, or folder with its layers, to paste.
    pub(super) fn copy_layer(&mut self) {
        let Some(set) = self.sets.get(self.active_set) else { return };
        let i = set.selected;
        let Some(layer) = set.layers.get(i) else { return };
        let block = if layer.is_folder() { texset::folder_members(&set.layers, i).start..i + 1 } else { i..i + 1 };
        let layers: Vec<Layer> = set.layers[block].iter().map(|l| self.layer_copy(l, set.size)).collect();
        let what = if layers.len() > 1 { format!("{} and its {} layers", layer.name, layers.len() - 1) } else { layer.name.clone() };
        let clip = LayerClip { layers, from: set.name.clone() };
        self.toast = Some((format!("Copied {what}. Paste layer puts it in any material"), self.now));
        self.layer_clip = Some(clip);
    }

    /// Put the copied layer or folder above the selected layer, in this material or another.
    pub(super) fn paste_layer(&mut self) {
        if self.layer_clip.is_none() {
            return;
        }
        self.end_stroke();
        self.record_stack_changes();
        let Some(clip) = &self.layer_clip else { return };
        let Some(set) = self.sets.get(self.active_set) else { return };
        let (size, sel) = (set.size, set.selected);
        let folder_block = clip.layers.len() > 1 || clip.layers.last().is_some_and(|l| l.is_folder());
        let mut pasted: Vec<Layer> = clip.layers.iter().map(|l| self.layer_copy(l, size)).collect();
        let (from, same_material) = (clip.from.clone(), clip.from == set.name);
        let painted = pasted.iter().any(|l| l.is_paint());
        let set = &mut self.sets[self.active_set];
        let sel = sel.min(set.layers.len().saturating_sub(1));
        let (at, member) = match set.layers.get(sel) {
            None => (0, false),
            Some(_) if folder_block => {
                // Folders don't hold folders: above the one the selection is in.
                let unit = texset::stack_units(&set.layers).into_iter().find(|u| u.contains(&sel));
                (unit.map_or(sel + 1, |u| u.end), false)
            }
            Some(l) => (sel + 1, l.in_folder && !l.is_folder()),
        };
        if !folder_block && let Some(l) = pasted.first_mut() {
            l.in_folder = member;
        }
        let name = pasted.last().map(|l| l.name.clone()).unwrap_or_default();
        let count = pasted.len();
        set.layers.splice(at..at, pasted);
        set.selected = at + count - 1;
        let note = if !same_material && painted { format!(" Paint goes texel for texel, so it fits where {from} and {} share a UV layout", set.name) } else { String::new() };
        self.mask_mode = false;
        self.toast = Some((format!("Pasted {name}.{note}"), self.now));
        self.record_stack_named(format!("Pasted {name}"));
    }
}
