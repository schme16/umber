//! Undo and redo.
//!
//! Two kinds of step: a change to a layer stack (add, delete, reorder, any setting), kept as
//! the whole stack from before (layers share their textures, so this is cheap), and a change
//! to pixels, kept as tile snapshots. Undoing a step swaps it with the current state, and the
//! swapped-out state becomes the redo step.
//!
//! A third kind, an unwrap or repack, swaps the whole mesh and every set's stack (the old
//! stacks still hold the paint in the old layout).
//!
//! Stack changes are found rather than reported: once no pointer button is held, any
//! difference from the last recorded stack becomes one step. A slider drag is one step, not
//! one per frame, and no panel code has to remember to call the history.

use eframe::egui_wgpu::wgpu;

use crate::mesh::Mesh;
use crate::selection::Selection;
use crate::texset::{same_stack, Layer, TextureSet, TileSnapshot};

/// Oldest steps drop off past this many...
const LIMIT: usize = 200;
/// ...or once the steps hold this much video memory (old stacks kept by an unwrap, selections)...
const GPU_BUDGET: u64 = 1 << 30;

/// ...or once the painted tiles they keep, packed in main memory, pass an eighth of the
/// machine's memory (from 512 MB to 4 GB).
fn ram_budget() -> u64 {
    static BUDGET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        let total = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|m| m.lines().find(|l| l.starts_with("MemTotal:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()))
            .map_or(8 << 30, |kb| kb << 10);
        (total / 8).clamp(512 << 20, 4 << 30)
    })
}

pub enum Change {
    Stack { set: usize, layers: Vec<Layer>, selected: usize },
    Pixels { set: usize, tiles: TileSnapshot },
    /// The selection from before.
    Selection { set: usize, before: Option<Selection> },
    /// How a layer was filled (material, age, wear, size, turn) from before it was laid again.
    Placed { set: usize, layer: usize, placed: Box<Option<crate::texset::Placement>> },
    /// Several steps taken as one, applied in order.
    Group(Vec<Change>),
    /// The mesh and, per set, its stack and selection from before.
    /// `by_hand`: points were moved, turned or scaled, none joined or split apart.
    /// `tail`: the sets after the first `stacks.len()`, as they were (none, before islands
    /// went to a new UDIM tile's set), swapped back in whole.
    Mesh { mesh: Box<Mesh>, stacks: Vec<(Vec<Layer>, usize)>, by_hand: bool, tail: Vec<TextureSet> },
}

impl Change {
    /// Video memory this step keeps alive that nothing else does (roughly).
    fn gpu_bytes(&self) -> u64 {
        match self {
            Change::Pixels { .. } | Change::Stack { .. } | Change::Placed { .. } => 0,
            Change::Selection { before, .. } => before.as_ref().map_or(0, Selection::bytes_used),
            Change::Group(steps) => steps.iter().map(Change::gpu_bytes).sum(),
            Change::Mesh { stacks, tail, .. } => {
                let layer = |l: &Layer| {
                    l.raster().map_or(0, |p| p.bytes()) + l.mask.as_ref().map_or(0, |m| m.size() as u64 * m.size() as u64 * 4)
                };
                stacks.iter().flat_map(|(layers, _)| layers).chain(tail.iter().flat_map(|s| &s.layers)).map(layer).sum::<u64>() + tail.iter().map(TextureSet::map_bytes).sum::<u64>()
            }
        }
    }

    /// Main memory its saved tiles take.
    fn ram_bytes(&self) -> u64 {
        match self {
            Change::Pixels { tiles, .. } => tiles.bytes(),
            Change::Group(steps) => steps.iter().map(Change::ram_bytes).sum(),
            _ => 0,
        }
    }

    /// Move saved tiles along to main memory (see [`TileSnapshot::settle`]).
    fn settle(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        match self {
            Change::Pixels { tiles, .. } => tiles.settle(device, queue),
            Change::Group(steps) => steps.iter_mut().for_each(|c| c.settle(device, queue)),
            _ => {}
        }
    }
}

/// What an undo or redo touched.
pub struct Applied {
    /// The texture set to show.
    pub set: usize,
    /// The mesh was swapped, so its GPU buffers and island maps need rebuilding.
    pub mesh: bool,
    /// The swap only changed the UVs: the model's shape is the same.
    pub same_shape: bool,
    /// And it was a hand edit, which moves whole points: the layout's points and edges hold.
    pub by_hand: bool,
    /// The vertices both meshes have are numbered alike.
    pub keeps_vertices: bool,
}

/// Every step carries an id, so the state the work is in has a name: the id of the step on
/// top of the undo stack. Saving remembers it, and undoing back to it reads as saved again.
#[derive(Default)]
pub struct History {
    undo: Vec<(u64, Change, String)>,
    redo: Vec<(u64, Change, String)>,
    /// The state with nothing left to undo.
    base: u64,
    next_id: u64,
    /// The oldest steps were let go to stay within the limits.
    dropped: bool,
}

impl History {
    /// Forget every step (a new model or project), handing back the steps let go, for the
    /// caller to drop a few at a time: letting go of a long history's textures and buffers at
    /// once takes a while.
    pub fn clear_keeping(&mut self) -> Vec<Change> {
        let steps = self.undo.drain(..).chain(self.redo.drain(..)).map(|(_, c, _)| c).collect();
        self.dropped = false;
        self.base = self.fresh_id();
        steps
    }

    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Names the work as it is now. Equal states mean equal work.
    pub fn state(&self) -> u64 {
        self.undo.last().map_or(self.base, |(id, ..)| *id)
    }

    /// Video memory the undo and redo steps keep alive, roughly.
    pub fn gpu_bytes(&self) -> u64 {
        self.undo.iter().chain(&self.redo).map(|(_, c, _)| c.gpu_bytes()).sum()
    }

    /// Main memory their saved tiles take.
    pub fn ram_bytes(&self) -> u64 {
        self.undo.iter().chain(&self.redo).map(|(_, c, _)| c.ram_bytes()).sum()
    }

    /// Move painted tiles on their way out of video memory along, and let the oldest steps go
    /// once they're packed and still over the budget. Call once a frame.
    pub fn settle(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        for (_, c, _) in self.undo.iter_mut().chain(&mut self.redo) {
            c.settle(device, queue);
        }
        self.trim();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Keep a step, named by what kind of change it is.
    pub fn push(&mut self, change: Change) {
        let label = default_label(&change);
        self.push_as(label, change);
    }

    /// Keep a step under a name of its own ("Brush on Rust"), for the history list.
    pub fn push_as(&mut self, label: impl Into<String>, change: Change) {
        let id = self.fresh_id();
        self.undo.push((id, change, label.into()));
        self.redo.clear();
        self.trim();
    }

    /// Let the oldest steps go while there are too many or they keep too much.
    fn trim(&mut self) {
        let mut gpu: u64 = self.undo.iter().map(|(_, c, _)| c.gpu_bytes()).sum();
        let mut ram: u64 = self.undo.iter().map(|(_, c, _)| c.ram_bytes()).sum();
        while self.undo.len() > 1 && (self.undo.len() > LIMIT || gpu > GPU_BUDGET || ram > ram_budget()) {
            let (id, dropped, _) = self.undo.remove(0);
            self.dropped = true;
            gpu -= dropped.gpu_bytes();
            ram -= dropped.ram_bytes();
            self.base = id;
        }
    }

    /// Record any stack that changed since the last call. Call once a frame, only while no
    /// pointer button is held.
    pub fn record_stack_changes(&mut self, sets: &mut [TextureSet]) {
        self.record_stacks(sets, None);
    }

    /// Like [`Self::record_stack_changes`], under a name of its own for the step.
    pub fn record_stack_named(&mut self, sets: &mut [TextureSet], label: String) {
        self.record_stacks(sets, Some(label));
    }

    /// Every stack that differs from the last recorded one, as one step: the tiles of a UDIM
    /// material change together, and so undo together.
    fn record_stacks(&mut self, sets: &mut [TextureSet], label: Option<String>) {
        let mut steps = Vec::new();
        let mut first_label = None;
        for (i, set) in sets.iter_mut().enumerate() {
            if !same_stack(&set.layers, &set.committed) {
                let before = std::mem::replace(&mut set.committed, set.layers.clone());
                first_label.get_or_insert_with(|| describe_stack(&before, &set.layers));
                steps.push(Change::Stack { set: i, layers: before, selected: set.selected });
            }
        }
        let label = label.or(first_label).unwrap_or_default();
        match steps.len() {
            0 => {}
            1 => self.push_as(label, steps.pop().expect("one step")),
            _ => self.push_as(label, Change::Group(steps)),
        }
    }

    /// Returns the texture set the step touched, so the caller can show it.
    pub fn undo(&mut self, sets: &mut Vec<TextureSet>, mesh: &mut Mesh, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Applied> {
        let (id, change, label) = self.undo.pop()?;
        let (applied, back) = apply(change, sets, mesh, device, queue);
        self.redo.push((id, back, label));
        Some(applied)
    }

    pub fn redo(&mut self, sets: &mut Vec<TextureSet>, mesh: &mut Mesh, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Applied> {
        let (id, change, label) = self.redo.pop()?;
        let (applied, back) = apply(change, sets, mesh, device, queue);
        self.undo.push((id, back, label));
        Some(applied)
    }
}

impl History {
    /// The steps that can be undone, oldest first, and those that can be redone, next first:
    /// each with its state id and name.
    pub fn steps(&self) -> (Vec<(u64, &str)>, Vec<(u64, &str)>) {
        let done = self.undo.iter().map(|(id, _, l)| (*id, l.as_str())).collect();
        let undone = self.redo.iter().rev().map(|(id, _, l)| (*id, l.as_str())).collect();
        (done, undone)
    }

    /// Steps that can be undone, for [`History::merge_since`].
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Make the steps kept since there were `from` into one, under `label`, so one undo takes
    /// them all back.
    pub fn merge_since(&mut self, from: usize, label: impl Into<String>) {
        if self.undo.len() <= from + 1 {
            if self.undo.len() == from + 1
                && let Some(last) = self.undo.last_mut()
            {
                last.2 = label.into();
            }
            return;
        }
        let steps: Vec<(u64, Change, String)> = self.undo.drain(from..).collect();
        let id = steps.last().map(|s| s.0).unwrap_or_default();
        self.undo.push((id, Change::Group(steps.into_iter().map(|s| s.1).collect()), label.into()));
    }

    /// The state with nothing left to undo: the work as opened, or as it was when the oldest
    /// steps were let go.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// Whether the oldest step kept is the first one, so the bottom of the list is the work
    /// as opened rather than as it was some steps in.
    pub fn trimmed(&self) -> bool {
        self.dropped
    }
}

/// A name for a step nobody named.
fn default_label(change: &Change) -> String {
    match change {
        Change::Stack { .. } | Change::Placed { .. } => "Layers".into(),
        Change::Pixels { .. } => "Painting".into(),
        Change::Selection { .. } => "Selection".into(),
        Change::Group(steps) if steps.iter().all(|c| matches!(c, Change::Selection { .. })) => "Selection".into(),
        Change::Group(steps) => steps.first().map_or_else(|| "Several changes".into(), default_label),
        Change::Mesh { .. } => "New UV layout".into(),
    }
}

/// What changed between two layer stacks, in a few words: "Added Rust", "Opacity of Rust".
pub fn describe_stack(before: &[Layer], after: &[Layer]) -> String {
    use std::cmp::Ordering;
    match after.len().cmp(&before.len()) {
        Ordering::Greater => {
            let new = after.iter().find(|a| !before.iter().any(|b| b.name == a.name)).or(after.last());
            return new.map_or_else(|| "Added a layer".into(), |l| format!("Added {}", l.name));
        }
        Ordering::Less => {
            let gone = before.iter().find(|b| !after.iter().any(|a| a.name == b.name)).or(before.last());
            return gone.map_or_else(|| "Deleted a layer".into(), |l| format!("Deleted {}", l.name));
        }
        Ordering::Equal => {}
    }
    let mut names_b: Vec<&str> = before.iter().map(|l| l.name.as_str()).collect();
    let mut names_a: Vec<&str> = after.iter().map(|l| l.name.as_str()).collect();
    let reordered = names_b != names_a && {
        names_b.sort();
        names_a.sort();
        names_a == names_b
    };
    if reordered {
        let moved = before.iter().zip(after).find(|(b, a)| b.name != a.name).map(|(_, a)| a.name.as_str()).unwrap_or("a layer");
        return format!("Moved {moved}");
    }
    let Some((b, a)) = before.iter().zip(after).find(|(b, a)| !b.same(a)) else { return "Layers".into() };
    let n = &a.name;
    if b.name != a.name {
        format!("Renamed {} to {}", b.name, a.name)
    } else if b.in_folder != a.in_folder {
        format!("Moved {n} {}", if a.in_folder { "into a folder" } else { "out of its folder" })
    } else if b.visible != a.visible {
        format!("{} {n}", if a.visible { "Showed" } else { "Hid" })
    } else if b.opacity != a.opacity {
        format!("Opacity of {n}")
    } else if b.blend != a.blend || b.blends_alone != a.blends_alone {
        format!("Blend of {n}")
    } else if b.decal.is_some() != a.decal.is_some() {
        format!("{} {n}", if a.decal.is_some() { "Made a decal of" } else { "Flattened" })
    } else if b.decal != a.decal {
        format!("Edited the decal {n}")
    } else if b.path.is_some() != a.path.is_some() {
        format!("{} {n}", if a.path.is_some() { "Made a path of" } else { "Flattened" })
    } else if b.path != a.path {
        format!("Edited the path {n}")
    } else if b.alpha_lock != a.alpha_lock {
        format!("{} alpha lock on {n}", if a.alpha_lock { "Turned on" } else { "Turned off" })
    } else if b.mask.is_some() != a.mask.is_some() {
        format!("{} mask on {n}", if a.mask.is_some() { "Added a" } else { "Took the" })
    } else if b.smart.as_ref().map(|s| s.recipe) != a.smart.as_ref().map(|s| s.recipe) {
        format!("Smart mask of {n}")
    } else if b.mask_invert != a.mask_invert || b.follows != a.follows || !same_opt_rc(&b.mask, &a.mask) {
        format!("Mask of {n}")
    } else if b.adjust != a.adjust {
        format!("Adjusted colour of {n}")
    } else if b.awaits_pixels() && a.awaits_pixels() {
        // A fill laid from its settings, laid again with others.
        format!("Placed {n}")
    } else if let (Some(fb), Some(fa)) = (b.filter_settings(), a.filter_settings()) {
        if fb.kind != fa.kind { format!("Made {n} a {} filter", fa.kind.name().to_lowercase()) } else { format!("{} settings", fa.kind.name()) }
    } else {
        format!("Changed {n}")
    }
}

fn same_opt_rc<T>(a: &Option<std::rc::Rc<T>>, b: &Option<std::rc::Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::rc::Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn apply(change: Change, sets: &mut Vec<TextureSet>, mesh: &mut Mesh, device: &wgpu::Device, queue: &wgpu::Queue) -> (Applied, Change) {
    let (set, back) = apply_to_sets(change, sets, mesh, device, queue);
    let (swapped, same_shape, by_hand, keeps_vertices) = match &back {
        Change::Mesh { mesh: before, by_hand, .. } => (true, before.same_shape(mesh), *by_hand, before.keeps_vertices(mesh)),
        _ => (false, false, false, false),
    };
    (Applied { set, mesh: swapped, same_shape, by_hand, keeps_vertices }, back)
}

fn apply_to_sets(change: Change, sets: &mut Vec<TextureSet>, mesh: &mut Mesh, device: &wgpu::Device, queue: &wgpu::Queue) -> (usize, Change) {
    match change {
        Change::Mesh { mesh: before, stacks, by_hand, tail } => {
            let current_mesh = std::mem::replace(mesh, *before);
            let current_tail = sets.split_off(stacks.len().min(sets.len()));
            sets.extend(tail);
            // A set is named after its material, and a material can be renamed with its layout
            // ("Body" becomes "Body 1001" when some of it goes to tile 1002).
            for (s, m) in sets.iter_mut().zip(&mesh.materials) {
                if s.name != m.name {
                    s.name.clone_from(&m.name);
                }
            }
            let current = sets
                .iter_mut()
                .zip(stacks)
                .map(|(s, (layers, selected))| {
                    let back = (std::mem::replace(&mut s.layers, layers), s.selected);
                    s.selected = selected.min(s.layers.len().saturating_sub(1));
                    s.committed = s.layers.clone();
                    s.touch();
                    // A selection is drawn in a UV layout, so it can't follow a new one.
                    s.selection = None;
                    s.bakes = None;
                    back
                })
                .collect();
            (0, Change::Mesh { mesh: Box::new(current_mesh), stacks: current, by_hand, tail: current_tail })
        }
        Change::Stack { set, layers, selected } => {
            let s = &mut sets[set];
            let current = std::mem::replace(&mut s.layers, layers);
            let current_selected = s.selected;
            s.selected = selected.min(s.layers.len().saturating_sub(1));
            s.committed = s.layers.clone();
            (set, Change::Stack { set, layers: current, selected: current_selected })
        }
        Change::Placed { set, layer, placed } => {
            let Some(l) = sets.get_mut(set).and_then(|s| s.layers.get_mut(layer)) else { return (set, Change::Group(Vec::new())) };
            let current = std::mem::replace(&mut l.placed, *placed);
            (set, Change::Placed { set, layer, placed: Box::new(current) })
        }
        Change::Pixels { set, tiles } => {
            let back = tiles.restore(device, queue);
            sets[set].touch();
            (set, Change::Pixels { set, tiles: back })
        }
        Change::Selection { set, before } => {
            let current = std::mem::replace(&mut sets[set].selection, before);
            (set, Change::Selection { set, before: current })
        }
        Change::Group(steps) => {
            // Undone back to front; what comes back is the reverse, ready to redo front to back.
            let mut set = 0;
            let mut back = Vec::with_capacity(steps.len());
            for step in steps.into_iter().rev() {
                let (s, b) = apply_to_sets(step, sets, mesh, device, queue);
                set = s;
                back.push(b);
            }
            (set, Change::Group(back))
        }
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;
    use crate::texset::{Channels, Fill};

    fn layer(name: &str) -> Layer {
        Layer::fill(name, Fill { colour: egui::Color32::WHITE, rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL })
    }

    #[test]
    fn stack_changes_are_named() {
        let (a, b) = (layer("Base"), layer("Rust"));
        let two = vec![a.clone(), b.clone()];
        assert_eq!(describe_stack(&[a.clone()], &two), "Added Rust");
        assert_eq!(describe_stack(&two, &[a.clone()]), "Deleted Rust");
        assert_eq!(describe_stack(&two, &[b.clone(), a.clone()]), "Moved Rust");
        let mut faded = b.clone();
        faded.opacity = 0.5;
        assert_eq!(describe_stack(&two, &[a.clone(), faded]), "Opacity of Rust");
        let mut hidden = b.clone();
        hidden.visible = false;
        assert_eq!(describe_stack(&two, &[a.clone(), hidden]), "Hid Rust");
        let mut renamed = b.clone();
        renamed.name = "Grime".into();
        assert_eq!(describe_stack(&two, &[a.clone(), renamed]), "Renamed Rust to Grime");
        let mut inside = b.clone();
        inside.in_folder = true;
        assert_eq!(describe_stack(&two, &[a, inside]), "Moved Rust into a folder");
    }
}
