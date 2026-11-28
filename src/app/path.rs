//! The Path tool: click points on the model (or in the flat texture view), drag out their
//! handles to bend the curve, and the brush (or a decal, repeated) is laid along it, live, for
//! stitches, welds, panel lines and piping. The curve is [`crate::path_tool::Path`]; the paint
//! goes down the brush's own stroke and dab path with the pressure and taper the path says, so
//! it looks exactly like drawing the same line by hand, only clean. With **Keep editable** on
//! (the default) it goes on a layer of its own and stays a curve there: **Edit path** brings it
//! back to move, bend and change, and it's laid again. Painting on the layer flattens it.

use super::*;
use crate::path_tool::{Anchor, PathObject, Profile, Space};

/// How near a point or handle the pointer takes it, in points: roomy, for a pen.
const GRAB: f32 = 14.0;
/// How near the curve a press inserts a point on it, in points.
const ON_CURVE: f32 = 9.0;
/// Decals along a path, at most, so a tiny one on a long curve can't stall the frame.
const MAX_ALONG: usize = 1500;

/// What the pointer has hold of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Grip {
    /// A point, moving over the surface.
    Anchor(usize),
    /// A handle, by the point it belongs to.
    Fwd(usize),
    Back(usize),
    /// A point just put down: pulling away from where it went down drags its handles out.
    Pull(usize, Pos2),
}

/// A path being drawn or edited.
pub(super) struct PathState {
    set: usize,
    mask: bool,
    /// The layer (or mask) it paints, to notice when another is chosen.
    target: Painted,
    /// The work and the mesh it was drawn on.
    document: u64,
    generation: u64,
    curve: path_tool::Path,
    /// Varies each stroke's scatter and jitter; kept so laying it again is the same.
    seed: u32,
    selected: Option<usize>,
    pub(super) grip: Option<Grip>,
    /// It's on a layer of its own that keeps it to edit.
    smart: bool,
    /// Being edited: what it was, and the paint the layer held, to put back on Remove.
    edit: Option<(PathObject, Rc<texset::PaintPixels>)>,
    /// Being edited on a joined UDIM material: the paint the layer held in each other tile.
    edit_tiles: Vec<(usize, Option<Rc<texset::PaintPixels>>)>,
    /// The brush's stroke, kept to lay along the curve again and again.
    stroke: Option<StrokeState>,
    /// What it was last laid as, to lay it afresh only when something changed.
    laid: Option<u64>,
}

impl UmberApp {
    /// Where the pointer is in the world the path lives in: the view being drawn on.
    fn path_space(&self) -> Space {
        if self.flat.is_some() { Space::Uv } else { Space::Model }
    }

    /// A point of `space` on screen, in points.
    fn path_screen(&self, rect: Rect, space: Space) -> Box<dyn Fn(Vec3) -> Option<Pos2>> {
        match (space, self.flat) {
            (Space::Uv, Some((offset, across))) => Box::new(move |w: Vec3| Some(rect.min + offset + Vec2::new(w.x, w.y) * across)),
            (Space::Uv, None) => Box::new(|_| None),
            (Space::Model, _) => Box::new(self.to_screen(rect)),
        }
    }

    /// Where `pos` lands on the model, or on the texture laid flat.
    fn path_point(&self, pos: Pos2, rect: Rect, space: Space) -> Option<Vec3> {
        match (space, self.flat) {
            (Space::Uv, Some((offset, across))) => {
                let uv = (pos - rect.min - offset) / across;
                Some(Vec3::new(uv.x, uv.y, 0.0))
            }
            (Space::Model, None) => self.surface_at(pos, rect).map(|(p, ..)| p),
            _ => None,
        }
    }

    /// Where `pos` points at, in the plane through `through` that faces the viewer: for
    /// handles, which float over the surface rather than lie on it.
    fn path_plane_point(&self, pos: Pos2, rect: Rect, space: Space, through: Vec3) -> Vec3 {
        if space == Space::Uv {
            return self.path_point(pos, rect, space).map_or(through, |p| Vec3::new(p.x, p.y, through.z));
        }
        let (origin, dir) = self.ray(pos, rect);
        let n = self.camera.forward();
        let denom = dir.dot(n);
        if denom.abs() < 1e-6 {
            return through;
        }
        origin + dir * ((through - origin).dot(n) / denom).max(0.0)
    }

    /// How many points on screen a model (or texture) unit spans near `at`.
    pub(super) fn path_points_per_unit(&self, rect: Rect, space: Space, at: Vec3) -> f32 {
        match (space, self.flat) {
            (Space::Uv, Some((_, across))) => across,
            _ => {
                let unit = self.model_size().max(1e-4) * 0.01;
                let sc = self.to_screen(rect);
                match (sc(at), sc(at + self.camera.rot * Vec3::X * unit)) {
                    (Some(a), Some(b)) => (a.distance(b) / unit).max(1e-3),
                    _ => 1.0,
                }
            }
        }
    }

    /// The curve on screen, in points: enough along each piece to look smooth.
    fn path_polyline(&self, curve: &path_tool::Path, rect: Rect) -> Vec<Pos2> {
        let sc = self.path_screen(rect, curve.space);
        let world = curve.sample(|s| {
            let on: Vec<Pos2> = s.iter().filter_map(|&w| sc(w)).collect();
            let len: f32 = on.windows(2).map(|w| w[0].distance(w[1])).sum();
            (len / 6.0).ceil().clamp(6.0, 160.0) as usize
        });
        world.into_iter().filter_map(|w| sc(w)).collect()
    }

    fn path_profile(&self) -> Profile {
        let b = &self.brush;
        Profile { taper_in: b.path_taper_in, taper_out: b.path_taper_out, press_in: b.path_press_in, press_out: b.path_press_out }
    }

    /// What the path lays, before the tool's mode: the brush's paint, as grey on a mask.
    fn path_paint(&self, mask: bool) -> brush::Paint {
        let base = self.paint_values();
        if mask {
            let grey = 0.2126 * base.colour[0] + 0.7152 * base.colour[1] + 0.0722 * base.colour[2];
            brush::Paint { colour: [grey; 3], ..base }
        } else {
            base
        }
    }

    /// A number for everything the laid path depends on, so it's laid again when (and only
    /// when) the curve, the brush or the decal changed.
    fn path_key(&self, st: &PathState) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        st.curve.closed.hash(&mut h);
        st.seed.hash(&mut h);
        for a in &st.curve.anchors {
            for v in a.at.iter().chain(&a.back).chain(&a.fwd) {
                v.to_bits().hash(&mut h);
            }
        }
        serde_json::to_string(&self.brush).unwrap_or_default().hash(&mut h);
        (self.primary, self.mask_mode, format!("{:?}", self.brush_stamp.as_ref().map(|(t, _)| t))).hash(&mut h);
        self.decal_picture.as_ref().map(|(s, ..)| s.clone()).map(|s| format!("{s:?}")).hash(&mut h);
        h.finish()
    }

    // ------------------------------------------------------------ starting and finishing

    /// A new paint layer for the path about to be drawn, above the selected one.
    fn add_path_layer(&mut self) {
        let Some(set) = self.sets.get(self.active_set) else { return };
        let layer = Layer::paint(&self.rs.device, "Path", set.size);
        self.insert_layer(layer);
    }

    /// Start a path at `pos`: its layer (if it keeps one), and the brush's stroke on it, held
    /// open so the path can be laid again as it changes. False when there's nowhere to paint.
    fn path_begin(&mut self, pos: Pos2, rect: Rect, space: Space) -> bool {
        if self.sets.len() > 1 {
            self.activate_set_at(pos, rect);
        }
        self.record_stack_changes();
        let own = self.brush.path_keep && !self.mask_mode;
        if own {
            self.add_path_layer();
        }
        if !self.begin_stroke(pos, rect) {
            return false;
        }
        let Some(stroke) = self.stroke.take() else { return false };
        let (set, mask) = (stroke.set, stroke.mask);
        let Some(target) = self.sets[set].selected_layer().and_then(|l| Painted::of(l, mask)) else { return false };
        let seed = (self.now * 1000.0) as u32 ^ pos.x.to_bits();
        self.path = Some(PathState {
            set,
            mask,
            target,
            document: self.document,
            generation: self.mesh_generation,
            curve: path_tool::Path::new(space),
            seed,
            selected: None,
            grip: None,
            smart: own,
            edit: None,
            edit_tiles: Vec::new(),
            stroke: Some(stroke),
            laid: None,
        });
        true
    }

    /// Keep what the path was laid with on its layer.
    fn keep_path_object(&mut self, st: &PathState) {
        let Painted::Layer(pixels) = &st.target else { return };
        let object = self.path_object(st);
        if !object.keeps() {
            return;
        }
        let Some(layer) = self.sets.get_mut(st.set).and_then(|s| s.layers.iter_mut().find(|l| l.raster().is_some_and(|p| Rc::ptr_eq(p, pixels)))) else { return };
        let auto = match &layer.path {
            Some(old) => old.layer_name() == layer.name,
            None => layer.name == "Path" || layer.name.starts_with("Path: "),
        };
        if auto {
            layer.name = object.layer_name();
        }
        layer.path = Some(object);
    }

    /// What the path is, as its layer keeps it.
    fn path_object(&self, st: &PathState) -> PathObject {
        let b = &self.brush;
        let c = self.primary;
        let at = st.curve.anchors.first().map_or(Vec3::ZERO, |a| a.at());
        let per_unit = self.path_points_per_unit(self.view.0, st.curve.space, at);
        let brush = match serde_json::to_value(b) {
            Ok(v) => crate::brush_preset::Preset::capture("", &v).settings,
            Err(_) => Default::default(),
        };
        let decal = (b.path_decal && st.curve.space == Space::Model).then(|| decal::Object {
            source: self.decal_picture.as_ref().map_or_else(|| b.decal.clone(), |(s, ..)| s.clone()),
            at: [0.0; 3],
            normal: [0.0; 3],
            up: [0.0; 3],
            size: b.decal_size,
            turn: b.decal_turn.to_radians(),
            opacity: b.decal_opacity,
            channels: b.decal_channels,
            depth: b.decal_depth,
            count: 1,
            gap: b.decal_gap,
            from_view: b.decal_from_view,
            wrap: b.decal_wrap,
            edits: Vec::new(),
        });
        PathObject { path: st.curve.clone(), profile: self.path_profile(), seed: st.seed, brush, colour: [c.r(), c.g(), c.b()], width: b.size / per_unit, decal }
    }

    /// Keep the path as it is now, as one undo step. One with fewer than two points paints
    /// nothing, so it's taken away.
    pub(super) fn set_down_path(&mut self) {
        let Some(mut st) = self.path.take() else { return };
        if st.curve.anchors.len() < 2 {
            self.drop_path(st);
            return;
        }
        // The other tiles of a joined UDIM material took the stroke too: each is a step of the one.
        let siblings = st.stroke.as_mut().map(|s| std::mem::take(&mut s.siblings)).unwrap_or_default();
        let laid = self.brush_engine.end(&self.rs.device, &self.rs.queue);
        let mut steps: Vec<Change> = laid.into_iter().map(|tiles| Change::Pixels { set: st.set, tiles }).collect();
        steps.extend(self.end_siblings(siblings, false));
        let painted = !steps.is_empty();
        let from = self.history.undo_len();
        let label = self.step_label("Path", st.set, st.mask);
        match steps.len() {
            0 => {}
            1 => self.history.push_as(label.clone(), steps.pop().expect("one step")),
            _ => self.history.push_as(label.clone(), Change::Group(steps)),
        }
        if let Some(p) = &mut self.practice {
            p.saw(practice::Done::Stroke);
        }
        if let Some(s) = self.sets.get_mut(st.set) {
            s.touch();
        }
        if st.smart && (painted || st.edit.is_some()) {
            self.keep_path_object(&st);
            self.record_stack_changes();
            self.history.merge_since(from, label);
        }
    }

    /// Take away the path being drawn, leaving the layer as it was.
    pub(super) fn remove_path(&mut self) {
        let Some(st) = self.path.take() else { return };
        self.drop_path(st);
    }

    /// Esc: the path goes, and the layer made for it, or the one being edited goes back as it
    /// was.
    fn drop_path(&mut self, mut st: PathState) {
        self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
        let siblings = st.stroke.as_mut().map(|s| std::mem::take(&mut s.siblings)).unwrap_or_default();
        self.end_siblings(siblings, true);
        let mut twins = None;
        if let Some(set) = self.sets.get_mut(st.set) {
            set.touch();
            if let Painted::Layer(pixels) = &st.target
                && let Some(at) = set.layers.iter().position(|l| l.raster().is_some_and(|p| Rc::ptr_eq(p, pixels)))
            {
                match st.edit {
                    Some((object, old)) => {
                        set.layers[at].set_pixels(Some(old));
                        set.layers[at].path = Some(object.clone());
                        twins = Some((set.layers[at].uid, object));
                    }
                    None if st.smart => {
                        set.layers.remove(at);
                        set.selected = set.selected.min(set.layers.len().saturating_sub(1));
                    }
                    None => {}
                }
            }
        }
        // And in the other tiles, the paint their layers held.
        if let Some((uid, object)) = twins {
            tiles::restore_twins(&mut self.sets, std::mem::take(&mut st.edit_tiles), uid, Some(&object));
        }
    }

    /// The path goes once something else happens: another tool, workspace, layer, material or
    /// view, or new work. On work that's gone, it's simply dropped.
    pub(super) fn settle_path(&mut self) {
        let Some(st) = self.path.as_ref() else { return };
        if st.document != self.document || st.generation != self.mesh_generation {
            self.path = None;
            self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
            return;
        }
        let same_layer = self.active_set == st.set && self.sets.get(st.set).and_then(|s| s.selected_layer()).is_some_and(|l| st.target.is(l, self.mask_mode));
        let same_view = (st.curve.space == Space::Uv) == self.flat.is_some();
        if self.tool != Tool::Path || self.workspace != Workspace::Paint || !same_layer || !same_view || self.unwrap_job.is_some() {
            self.set_down_path();
        }
    }

    /// Put the selected path layer's curve back in the Path tool's hands, to change.
    pub(super) fn edit_path(&mut self) {
        self.set_down_decal();
        self.set_down_path();
        self.end_stroke();
        self.record_stack_changes();
        let Some(layer) = self.sets.get(self.active_set).and_then(|s| s.selected_layer()) else { return };
        let Some(object) = layer.path.clone() else { return };
        if (object.path.space == Space::Uv) != self.flat.is_some() {
            let way = if object.path.space == Space::Uv { "It was drawn flat on the texture: turn the Texture view on (Tab) to edit it." } else { "It was drawn on the model: stand it back up (Tab) to edit it." };
            self.toast = Some((way.into(), self.now));
            return;
        }
        let Some(layer) = self.sets.get(self.active_set).and_then(|s| s.selected_layer()) else { return };
        let Some(old) = layer.pixels().cloned() else { return };
        let fresh = Rc::new(texset::PaintPixels::new(&self.rs.device, old.size()));
        let set_index = self.active_set;
        let selected = self.sets[set_index].selected;
        if let Some(layer) = self.sets[set_index].layers.get_mut(selected) {
            layer.set_pixels(Some(fresh.clone()));
            layer.alpha_lock = false;
            layer.placed = None;
            layer.path = None;
        }
        // The same layer in the other tiles of a joined material is cleared for it too.
        let uid = self.sets[set_index].layers.get(selected).map_or(0, |l| l.uid);
        let edit_tiles = tiles::clear_twins(&mut self.sets, set_index, uid, &self.rs.device, true, true);
        self.record_stack_named("Edit a path".to_owned());

        // Its brush is the brush now, so the bar and the tip popover show and change it.
        if let Ok(mut now) = serde_json::to_value(&self.brush) {
            crate::brush_preset::Preset { name: String::new(), settings: object.brush.clone() }.apply(&mut now);
            if let Ok(mut brush) = serde_json::from_value::<BrushSettings>(now) {
                brush.curve = self.brush.curve;
                brush.mirror = self.brush.mirror;
                self.brush = brush;
                self.sync_brush_tip();
                self.sync_brush_texture();
            }
        }
        self.primary = Color32::from_rgb(object.colour[0], object.colour[1], object.colour[2]);
        let b = &mut self.brush;
        (b.path_taper_in, b.path_taper_out, b.path_press_in, b.path_press_out) = (object.profile.taper_in, object.profile.taper_out, object.profile.press_in, object.profile.press_out);
        b.path_decal = object.decal.is_some();
        if let Some(d) = &object.decal {
            b.decal = d.source.clone();
            b.decal_size = d.size;
            b.decal_turn = d.turn.to_degrees();
            b.decal_opacity = d.opacity;
            b.decal_channels = d.channels;
            b.decal_depth = d.depth;
            b.decal_gap = d.gap;
            b.decal_from_view = d.from_view;
            b.decal_wrap = d.wrap;
            self.sync_decal_picture();
        }
        self.workspace = Workspace::Paint;
        self.tool = Tool::Path;
        self.mask_mode = false;
        // Wide as it was, whatever the zoom is now.
        let rect = self.view.0;
        let at = object.path.anchors.first().map_or(Vec3::ZERO, |a| a.at());
        self.brush.size = (object.width * self.path_points_per_unit(rect, object.path.space, at)).clamp(1.0, 1000.0);

        let first = self.path_screen(rect, object.path.space)(at).unwrap_or(rect.center());
        if !self.begin_stroke(first, rect) {
            return;
        }
        let Some(stroke) = self.stroke.take() else { return };
        let Some(target) = self.sets[set_index].selected_layer().and_then(|l| Painted::of(l, false)) else { return };
        self.path = Some(PathState {
            set: set_index,
            mask: false,
            target,
            document: self.document,
            generation: self.mesh_generation,
            curve: object.path.clone(),
            seed: object.seed,
            selected: None,
            grip: None,
            smart: true,
            edit: Some((object, old)),
            edit_tiles,
            stroke: Some(stroke),
            laid: None,
        });
        self.toast = Some(("Editing the path: drag its points and handles, click the curve to add a point. Enter sets it down, Esc puts it back as it was.".into(), self.now));
    }

    /// Make the selected path layer plain paint: it can't be edited after.
    pub(super) fn flatten_path(&mut self) {
        self.set_down_path();
        self.record_stack_changes();
        let Some(layer) = self.sets.get_mut(self.active_set).and_then(|s| s.layers.get_mut(s.selected)) else { return };
        if layer.path.take().is_none() {
            return;
        }
        let name = layer.name.clone();
        self.toast = Some((format!("Flattened {name} into paint. Undo brings the path back."), self.now));
        self.record_stack_named(format!("Flattened {name}"));
    }

    // ------------------------------------------------------------ the pointer

    /// A press with the Path tool: take hold of a handle, a point or the curve, or put down a
    /// new point (starting the path if there isn't one). Ctrl on a point swaps a sharp corner
    /// for a smooth bend.
    pub(super) fn path_press(&mut self, pos: Pos2, rect: Rect, ctrl: bool) {
        let space = self.path_space();
        if self.path.as_ref().is_some_and(|p| p.curve.space != space) {
            self.set_down_path();
        }
        if let Some(st) = self.path.as_ref() {
            let sc = self.path_screen(rect, space);
            let dist = |w: Vec3| sc(w).map_or(f32::MAX, |p| p.distance(pos));
            // The handles of the selected point first, before the points under them.
            let handle = st.selected.and_then(|i| st.curve.anchors.get(i).filter(|a| a.has_handles()).map(|a| (i, *a))).and_then(|(i, a)| {
                if dist(a.at() + a.fwd()) <= GRAB {
                    Some(Grip::Fwd(i))
                } else if dist(a.at() + a.back()) <= GRAB {
                    Some(Grip::Back(i))
                } else {
                    None
                }
            });
            let anchor = st.curve.anchors.iter().enumerate().filter(|(_, a)| dist(a.at()) <= GRAB).min_by(|(_, a), (_, b)| dist(a.at()).total_cmp(&dist(b.at()))).map(|(i, _)| i);
            let n = st.curve.anchors.len();
            let closing = anchor == Some(0) && n >= 3 && !st.curve.closed && st.selected == Some(n - 1);
            let on_curve = st.curve.nearest(|w| sc(w).map(|p| glam::Vec2::new(p.x, p.y)), glam::Vec2::new(pos.x, pos.y)).filter(|&(.., d)| d <= ON_CURVE);
            let Some(st) = self.path.as_mut() else { return };
            if let Some(grip) = handle {
                st.grip = Some(grip);
                return;
            }
            if closing {
                st.curve.closed = true;
                st.selected = Some(0);
                return;
            }
            if let Some(i) = anchor {
                st.selected = Some(i);
                if ctrl {
                    if st.curve.anchors[i].has_handles() { st.curve.sharpen(i) } else { st.curve.round(i) }
                } else {
                    st.grip = Some(Grip::Anchor(i));
                }
                return;
            }
            if let Some((piece, t, _)) = on_curve {
                let i = st.curve.insert(piece, t);
                st.selected = Some(i);
                st.grip = Some(Grip::Anchor(i));
                return;
            }
        }
        let Some(point) = self.path_point(pos, rect, space) else {
            let there = if space == Space::Uv { "the texture" } else { "the model" };
            self.toast = Some((format!("Click on {there} to put a point down."), self.now));
            return;
        };
        if self.path.is_none() && !self.path_begin(pos, rect, space) {
            return;
        }
        let Some(st) = self.path.as_mut() else { return };
        if st.curve.closed {
            return;
        }
        st.curve.anchors.push(Anchor::corner(point));
        let i = st.curve.anchors.len() - 1;
        st.selected = Some(i);
        st.grip = Some(Grip::Pull(i, pos));
    }

    /// Each frame with a path: follow a drag on a point or handle, take points away on
    /// Backspace or Delete, and lay the path again when it or its brush changed.
    pub(super) fn path_frame(&mut self, hover: Option<Pos2>, down: bool, rect: Rect, ppp: f32, cam: &brush::View) {
        let Some(st) = self.path.as_ref() else { return };
        let space = st.curve.space;
        if let Some(grip) = st.grip {
            if !down {
                if let Some(st) = self.path.as_mut() {
                    st.grip = None;
                }
            } else if let Some(pos) = hover {
                let at_of = |i: usize| st.curve.anchors.get(i).map(|a| a.at());
                let moved = match grip {
                    Grip::Anchor(i) => self.path_point(pos, rect, space).map(|p| (i, Grip::Anchor(i), p)),
                    Grip::Fwd(i) | Grip::Back(i) => at_of(i).map(|a| (i, grip, self.path_plane_point(pos, rect, space, a) - a)),
                    Grip::Pull(i, from) if pos.distance(from) > 4.0 => at_of(i).map(|a| (i, grip, self.path_plane_point(pos, rect, space, a) - a)),
                    Grip::Pull(..) => None,
                };
                if let (Some((i, how, to)), Some(st)) = (moved, self.path.as_mut())
                    && let Some(a) = st.curve.anchors.get_mut(i)
                {
                    match how {
                        Grip::Anchor(_) => a.at = to.to_array(),
                        Grip::Back(_) => a.set_back(to),
                        // Pulling out a new point's handles makes it smooth.
                        Grip::Pull(..) => {
                            a.smooth = true;
                            a.fwd = to.to_array();
                            a.back = (-to).to_array();
                        }
                        Grip::Fwd(_) => a.set_fwd(to),
                    }
                }
            }
        }
        // Backspace or Delete takes the point away: the one picked, or the last.
        if !self.ctx.egui_wants_keyboard_input() && self.ctx.input(|i| i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete))
            && let Some(st) = self.path.as_mut()
            && !st.curve.anchors.is_empty()
        {
            let i = st.selected.filter(|&i| i < st.curve.anchors.len()).unwrap_or(st.curve.anchors.len() - 1);
            st.curve.remove(i);
            st.selected = st.curve.anchors.len().checked_sub(1).map(|n| i.min(n));
            st.grip = None;
        }
        let Some(st) = self.path.as_ref() else { return };
        let key = self.path_key(st);
        if st.laid != Some(key) {
            self.lay_path(rect, ppp, cam);
            if let Some(st) = self.path.as_mut() {
                st.laid = Some(key);
            }
        }
    }

    // ------------------------------------------------------------ laying it

    /// Lay the path afresh over the layer as it was when it began.
    fn lay_path(&mut self, rect: Rect, ppp: f32, cam: &brush::View) {
        self.brush_engine.restart(&self.rs.device, &self.rs.queue);
        // And the same on the other tiles of a joined material.
        let mut siblings = self.path.as_mut().and_then(|p| p.stroke.as_mut()).map(|s| std::mem::take(&mut s.siblings)).unwrap_or_default();
        for sib in &mut siblings {
            self.brush_engine.swap_slot(&mut sib.slot);
            self.brush_engine.restart(&self.rs.device, &self.rs.queue);
            self.brush_engine.swap_slot(&mut sib.slot);
        }
        if let Some(s) = self.path.as_mut().and_then(|p| p.stroke.as_mut()) {
            s.siblings = siblings;
        }
        let Some(st) = self.path.as_ref() else { return };
        let (set, mask, space) = (st.set, st.mask, st.curve.space);
        if st.curve.anchors.len() < 2 {
            self.sets[set].touch();
            return;
        }
        if self.brush.path_decal && space == Space::Model && !mask {
            self.lay_path_decals(rect);
            return;
        }
        let points = self.path_polyline(&st.curve, rect);
        let (Some(&first), Some(rest)) = (points.first(), points.get(1..)) else { return };
        let paint = self.path_paint(mask);
        let profile = self.path_profile();
        let Some(st) = self.path.as_mut() else { return };
        let (seed, Some(mut stroke)) = (st.seed, st.stroke.take()) else { return };
        // The stroke starts over at the first point, the same way every time.
        stroke.paint = paint;
        stroke.last = first;
        stroke.lazy = first;
        stroke.pointer = first;
        stroke.next = 0.0;
        stroke.pressure = 1.0;
        stroke.heading = Vec2::ZERO;
        stroke.jitter = brush_tip::Jitter::new(seed);
        stroke.finding_face = false;
        stroke.profile = Some(profile);
        self.stroke = Some(stroke);
        self.stroke_frame(rest, rect, ppp, cam);
        let stroke = self.stroke.take();
        if let Some(st) = self.path.as_mut() {
            st.stroke = stroke;
        }
    }

    /// Lay copies of the Decal tool's picture along the curve, one every width and gap, each
    /// turned to run along it and set down on the surface under where it would sit.
    fn lay_path_decals(&mut self, rect: Rect) {
        self.sync_decal_picture();
        let Some(st) = self.path.as_ref() else { return };
        let set = st.set;
        let sc = self.path_screen(rect, Space::Model);
        // The curve in the world, finely, with how far along each point is.
        let world = st.curve.sample(|s| {
            let on: Vec<Pos2> = s.iter().filter_map(|&w| sc(w)).collect();
            let len: f32 = on.windows(2).map(|w| w[0].distance(w[1])).sum();
            (len / 4.0).ceil().clamp(8.0, 400.0) as usize
        });
        let b = &self.brush;
        let aspect = self.decal_picture.as_ref().map_or(1.0, |(_, _, a, _)| *a);
        let size = self.model_size() * b.decal_size;
        let width = if aspect >= 1.0 { size } else { size * aspect };
        let step = (width * (1.0 + b.decal_gap.max(0.0))).max(self.model_size() * 1e-3);
        let turn = b.decal_turn.to_radians();
        let mut copies = Vec::new();
        let mut next = 0.0;
        let mut walked = 0.0;
        for pair in world.windows(2) {
            let (a, z) = (pair[0], pair[1]);
            let len = a.distance(z);
            let along = (z - a).normalize_or_zero();
            while next <= walked + len && copies.len() < MAX_ALONG {
                let p = a + along * (next - walked);
                if let Some(screen) = sc(p)
                    && let Some((point, normal, _)) = self.surface_at(screen, rect)
                {
                    let normal = self.decal_facing(screen, rect, normal);
                    // Its right runs along the curve: its top is the way across it.
                    copies.push(decal::Placed::new(point, normal, normal.cross(along), size, turn, aspect));
                }
                next += step;
            }
            walked += len;
        }
        let paint = self.decal_paint();
        let strength = self.brush.decal_opacity.clamp(0.0, 1.0);
        self.lay_decals(set, copies, paint, strength);
    }

    // ------------------------------------------------------------ what you see

    /// The curve, its points and the handles of the one picked.
    pub(super) fn path_overlay(&self, p: &egui::Painter, rect: Rect, hover: Option<Pos2>) {
        let Some(st) = self.path.as_ref() else { return };
        let sc = self.path_screen(rect, st.curve.space);
        let light = Color32::from_rgb(0xf4, 0xf2, 0xee);
        let halo = Stroke::new(3.5, Color32::from_black_alpha(130));
        let curve = self.path_polyline(&st.curve, rect);
        if curve.len() > 1 {
            p.add(egui::Shape::line(curve.clone(), halo));
            p.add(egui::Shape::line(curve, Stroke::new(1.25, light)));
        }
        if let Some(a) = st.selected.and_then(|i| st.curve.anchors.get(i)).filter(|a| a.has_handles()) {
            let at = sc(a.at());
            for end in [a.at() + a.back(), a.at() + a.fwd()] {
                if let (Some(from), Some(to)) = (at, sc(end)) {
                    p.line_segment([from, to], halo);
                    p.line_segment([from, to], Stroke::new(1.0, light));
                    p.circle_filled(to, 5.5, Color32::from_black_alpha(150));
                    p.circle_filled(to, 4.0, pal().accent);
                }
            }
        }
        // The first point shows it can be clicked to close the path, once the last is picked.
        let n = st.curve.anchors.len();
        let closable = n >= 3 && !st.curve.closed && st.selected == Some(n - 1);
        for (i, a) in st.curve.anchors.iter().enumerate() {
            let Some(at) = sc(a.at()) else { continue };
            let picked = st.selected == Some(i);
            let ready = closable && i == 0 && hover.is_some_and(|h| h.distance(at) <= GRAB);
            p.circle_filled(at, if picked { 8.0 } else { 7.0 }, Color32::from_black_alpha(150));
            p.circle_filled(at, if picked { 6.5 } else { 5.5 }, if ready { pal().accent } else { light });
            if picked {
                p.circle_filled(at, 3.5, pal().accent);
            } else if a.has_handles() {
                p.circle_filled(at, 2.0, Color32::from_black_alpha(160));
            }
        }
    }

    /// The Path tool's row of the brush bar: the brush's tip, size and opacity, how the stroke
    /// shapes along the curve, a decal in place of the brush, and setting it down.
    pub(super) fn path_controls(&mut self, ui: &mut egui::Ui, one_row: bool) {
        self.tip_button(ui);
        self.presets_button(ui);
        widgets::caps_label(ui, "Size");
        widgets::size_slider(ui, &mut self.brush.size, 1.0, 500.0, 110.0);
        slider_with_value(ui, "Opacity", &mut self.brush.opacity, BrushSettings::default().opacity, 0.0..=1.0, 80.0, pct, "");
        self.path_shape_button(ui);
        widgets::vdivider(ui, 24.0);
        widgets::chip(ui, "Decal", &mut self.brush.path_decal).on_hover_text("Lay the Decal tool's picture along the curve, a copy after another, turned to run along it, in place of the brush: a row of rivets, a chain, a stitch picture. Not on the texture view");
        if self.brush.path_decal {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
            ui.painter().rect_filled(rect, CornerRadius::same(8), pal().raised);
            if let Some((_, thumb, _, _)) = &self.decal_picture {
                let inner = rect.shrink(3.0);
                egui::Image::new((thumb.id(), inner.size())).paint_at(ui, inner);
            }
            let line = if self.decal_open { Stroke::new(2.0, pal().accent) } else { Stroke::new(1.0, pal().panel_line) };
            ui.painter().rect_stroke(rect, CornerRadius::same(8), line, egui::StrokeKind::Inside);
            if widgets::tapped(&resp.on_hover_text(format!("Decal: {}\nPick the picture, and how its size, turn and gap are laid", self.brush.decal.name()))) {
                self.decal_open = !self.decal_open;
            }
            if self.decal_open {
                self.decal_popover(ui.ctx(), rect);
            }
        }
        widgets::chip(ui, "Keep editable", &mut self.brush.path_keep).on_hover_text("The path goes on a layer of its own and stays a curve there: Edit path brings it back to move and bend, and it's laid again. Off sets it down as paint on the selected layer");
        if one_row {
            widgets::vdivider(ui, 24.0);
            self.path_actions(ui);
        }
    }

    /// Setting down or removing the path, and what to do next.
    pub(super) fn path_actions(&mut self, ui: &mut egui::Ui) {
        if self.path.is_some() {
            let set_down = commands::get(Cmd::SetDownDecal);
            if widgets::button(ui, "Set down", true, 28.0).on_hover_text(format!("{}\n{}", commands::tip(Cmd::SetDownDecal), set_down.about)).clicked() {
                self.run(Cmd::SetDownDecal);
            }
            let remove = commands::get(Cmd::RemoveDecal);
            if widgets::button(ui, "Remove", false, 28.0).on_hover_text(format!("{}\n{}", commands::tip(Cmd::RemoveDecal), remove.about)).clicked() {
                self.run(Cmd::RemoveDecal);
            }
            hint(ui, "Drag from a new point to bend it; Ctrl+click a point to round or sharpen it; click the curve to add one; Backspace takes one away");
        } else {
            let flat = self.flat.is_some();
            hint(ui, if flat { "Click points on the texture, dragging to bend; the curve is laid as you go" } else { "Click points on the model, dragging to bend; the curve is laid as you go" });
        }
    }

    /// The button that opens how the stroke changes along the curve.
    fn path_shape_button(&mut self, ui: &mut egui::Ui) {
        let b = &self.brush;
        let d = BrushSettings::default();
        let moved = (b.path_taper_in, b.path_taper_out, b.path_press_in, b.path_press_out) != (d.path_taper_in, d.path_taper_out, d.path_press_in, d.path_press_out);
        let on = self.path_open || moved;
        let resp = widgets::chip(ui, "Taper", &mut { on }).on_hover_text("How the stroke swells and shrinks along the curve: its ends taper to a point, and the pressure rises or falls from one end to the other");
        if widgets::tapped(&resp) {
            self.path_open = !self.path_open;
        }
        if self.path_open {
            self.path_popover(ui.ctx(), resp.rect);
        }
    }

    fn path_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let w = 280.0;
        let popover = egui::Area::new(egui::Id::unique("path_popover")).order(Order::Foreground).fixed_pos(button.left_bottom() + egui::vec2(-14.0, 18.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Along the curve");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                            self.path_open = false;
                        }
                        let b = &mut self.brush;
                        let d = BrushSettings::default();
                        let now = (b.path_taper_in, b.path_taper_out, b.path_press_in, b.path_press_out);
                        let start = (d.path_taper_in, d.path_taper_out, d.path_press_in, d.path_press_out);
                        if widgets::reset_all(ui, now != start, "the taper and pressure") {
                            (b.path_taper_in, b.path_taper_out, b.path_press_in, b.path_press_out) = start;
                        }
                    });
                });
                let b = &mut self.brush;
                let d = BrushSettings::default();
                widgets::caps_label(ui, "Taper");
                ui.add_space(2.0);
                row_slider(ui, "Start", &mut b.path_taper_in, d.path_taper_in, 0.0..=0.5, w, pct).on_hover_text("How much of the length the stroke takes to swell from a point to full width");
                row_slider(ui, "End", &mut b.path_taper_out, d.path_taper_out, 0.0..=0.5, w, pct).on_hover_text("How much of the length it takes to shrink to a point at the far end");
                ui.add_space(4.0);
                widgets::caps_label(ui, "Pressure");
                ui.add_space(2.0);
                row_slider(ui, "Start", &mut b.path_press_in, d.path_press_in, 0.05..=1.0, w, pct).on_hover_text("The pen pressure at the start. Where the brush follows pressure (size, opacity), this is what it follows");
                row_slider(ui, "End", &mut b.path_press_out, d.path_press_out, 0.05..=1.0, w, pct).on_hover_text("The pressure at the end; it changes steadily between the two");
                ui.add_space(4.0);
                widgets::caps_label(ui, "Spacing");
                ui.add_space(2.0);
                let s = brush_tip::Dynamics::default().spacing;
                row_slider(ui, "Spacing", &mut b.dynamics.spacing, s, MIN_SPACING..=1.5, w, pct).on_hover_text("The gap between dabs, as a share of the brush's width: wide for stitches, tight for a solid line");
                hint(ui, "The brush's tip, flow and what it paints (height too) are the brush's own: set them as you would to draw by hand");
            });
        });
        let press = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.path_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grips_compare() {
        assert_eq!(Grip::Anchor(2), Grip::Anchor(2));
        assert_ne!(Grip::Fwd(1), Grip::Back(1));
    }
}
