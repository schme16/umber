//! Decals and lettering kept on a layer of their own, to change later: a decal placed with
//! **Own layer** on goes on a new paint layer that remembers what it was laid with (see
//! [`decal::Object`]). Edit decal puts it back in the Decal tool's hands, live, to move, turn,
//! size, retype, or change its picture or font; Flatten decal makes it plain paint. Painting
//! on the layer flattens it.

use super::*;

impl UmberApp {
    /// A new paint layer for the decal about to be placed, above the selected one.
    pub(super) fn add_decal_layer(&mut self) {
        let name = decal::layer_name_of(&self.brush.decal);
        let Some(set) = self.sets.get(self.active_set) else { return };
        let layer = Layer::paint(&self.rs.device, name, set.size);
        self.insert_layer(layer);
    }

    /// The decal set down: keep what it was laid with on its layer.
    pub(super) fn keep_decal_object(&mut self, st: &DecalState) {
        let Painted::Layer(pixels) = &st.target else { return };
        let b = &self.brush;
        let source = self.decal_picture.as_ref().map_or_else(|| b.decal.clone(), |(s, ..)| s.clone());
        let edits = if matches!(source, decal::Source::Text { .. }) { self.decal_edits.clone() } else { Vec::new() };
        let object = decal::Object {
            source,
            at: st.at.at.to_array(),
            normal: st.at.normal.to_array(),
            up: st.at.up.to_array(),
            size: b.decal_size * st.size_k,
            turn: b.decal_turn.to_radians() + st.turn_j,
            opacity: b.decal_opacity,
            channels: b.decal_channels,
            depth: b.decal_depth,
            count: b.decal_count,
            gap: b.decal_gap,
            from_view: b.decal_from_view,
            wrap: b.decal_wrap,
            edits,
        };
        if !object.keeps() {
            return;
        }
        let Some(layer) = self.sets.get_mut(st.set).and_then(|s| s.layers.iter_mut().find(|l| l.raster().is_some_and(|p| Rc::ptr_eq(p, pixels)))) else { return };
        // Named after what it holds, unless it was named by hand.
        let auto = match &layer.decal {
            Some(old) => old.layer_name() == layer.name,
            None => layer.name.starts_with("Decal: ") || layer.name.starts_with("Text"),
        };
        if auto {
            layer.name = object.layer_name();
        }
        layer.decal = Some(object);
    }

    /// Put the selected decal layer's decal back in the Decal tool's hands, to change.
    pub(super) fn edit_decal(&mut self) {
        self.open_decal_edit(false);
    }

    /// [`Self::edit_decal`], or with `in_place` the decal is held without changing the tool: for
    /// a stroke on a text layer (see `text`), which is one undo step with the text's own change.
    pub(super) fn open_decal_edit(&mut self, in_place: bool) -> bool {
        self.set_down_decal();
        if !in_place {
            self.end_stroke();
        }
        self.record_stack_changes();
        let Some(set) = self.sets.get_mut(self.active_set) else { return false };
        let sel = set.selected;
        let Some(layer) = set.layers.get_mut(sel) else { return false };
        let (Some(object), Some(old)) = (layer.decal.clone(), layer.pixels().cloned()) else { return false };
        // The old picture stays aside, for Remove; the layer is clear for the new one to land on.
        let fresh = Rc::new(texset::PaintPixels::new(&self.rs.device, old.size()));
        layer.set_pixels(Some(fresh.clone()));
        if !in_place {
            layer.alpha_lock = false;
        }
        layer.placed = None;
        let (set_index, document, generation) = (self.active_set, self.document, self.mesh_generation);
        if !in_place {
            self.record_stack_named("Edit a decal".to_owned());
        }

        // Its settings are the brush's now, so the sliders and panel show and change them.
        self.reset_decal_edits(object.edits.clone());
        let b = &mut self.brush;
        b.decal = object.source.clone();
        b.decal_size = object.size;
        b.decal_turn = object.turn.to_degrees();
        b.decal_opacity = object.opacity;
        b.decal_channels = object.channels;
        b.decal_depth = object.depth;
        b.decal_count = object.count;
        b.decal_gap = object.gap;
        b.decal_from_view = object.from_view;
        b.decal_wrap = object.wrap;
        b.decal_size_varies = 0.0;
        b.decal_turn_varies = 0.0;
        if let decal::Source::Text { text, style, font, .. } = &object.source {
            self.decal_text = text.clone();
            self.decal_text_style = *style;
            self.decal_font = font.clone();
        }
        if !in_place {
            self.workspace = Workspace::Paint;
            self.tool = if object.is_text() { Tool::Text } else { Tool::Decal };
            self.mask_mode = false;
            if let decal::Source::Text { colour, .. } = &object.source {
                self.primary = Color32::from_rgb(colour[0], colour[1], colour[2]);
            }
        }
        self.sync_decal_picture();

        // The same layer in the other tiles of the material is cleared for it too.
        let mut olds = Vec::new();
        for s in tiles::group(&self.sets, set_index).into_iter().filter(|&s| s != set_index) {
            let layer = self.sets[s].layers.get_mut(sel);
            olds.push(layer.and_then(|l| {
                let old = l.pixels().cloned()?;
                l.set_pixels(Some(Rc::new(texset::PaintPixels::new(&self.rs.device, old.size()))));
                if !in_place {
                    l.alpha_lock = false;
                }
                l.placed = None;
                Some(old)
            }));
        }
        self.brush_engine.set_selection(self.sets[set_index].selection.as_ref().map(|s| s.mask.view()));
        self.brush_engine.begin(&self.rs.device, &self.rs.queue, brush::Target::Layer(&fresh));
        let is_text = object.is_text();
        let siblings = self.begin_decal_tiles(set_index, false, olds);
        let st = DecalState {
            set: set_index,
            target: Painted::Layer(fresh),
            document,
            generation,
            at: object.placed(),
            size_k: 1.0,
            turn_j: 0.0,
            painted: None,
            grip: None,
            smart: true,
            edit: Some((object, old)),
            siblings,
        };
        self.decal = Some(st);
        if !in_place {
            self.decal_open = !is_text;
            self.toast = Some((if is_text { "Editing the text: retype it, change its font or colour, or drag it, a corner or the knob. Enter sets it down, Esc puts it back as it was." } else { "Editing the decal: drag it, a corner or the knob; retype or change the picture or font in Decal. Enter sets it down, Esc puts it back as it was." }.into(), self.now));
        }
        self.repaint_decal();
        true
    }

    /// Make the selected decal layer plain paint: it can't be moved or retyped after.
    pub(super) fn flatten_decal(&mut self) {
        self.set_down_decal();
        self.record_stack_changes();
        let Some(layer) = self.sets.get_mut(self.active_set).and_then(|s| s.layers.get_mut(s.selected)) else { return };
        if layer.decal.take().is_none() {
            return;
        }
        let name = layer.name.clone();
        self.toast = Some((format!("Flattened {name} into paint. Undo brings the decal back."), self.now));
        self.record_stack_named(format!("Flattened {name}"));
    }

    /// Esc while editing: the decal goes back as it was. Otherwise a decal placed on a layer
    /// made for it takes the empty layer away with it.
    pub(super) fn drop_decal_layer(&mut self, st: DecalState) {
        let Some(set) = self.sets.get_mut(st.set) else { return };
        let Painted::Layer(pixels) = &st.target else { return };
        let Some(at) = set.layers.iter().position(|l| l.raster().is_some_and(|p| Rc::ptr_eq(p, pixels))) else { return };
        match st.edit {
            Some((object, old)) => {
                set.layers[at].set_pixels(Some(old));
                set.layers[at].decal = Some(object);
                // And in the other tiles, the paint their layers held.
                for tile in st.siblings {
                    if let (Some(old), Some(layer)) = (tile.old, self.sets.get_mut(tile.set).and_then(|s| s.layers.get_mut(at))) {
                        layer.set_pixels(Some(old));
                    }
                }
            }
            None if st.smart => {
                set.layers.remove(at);
                set.selected = set.selected.min(set.layers.len().saturating_sub(1));
            }
            None => {}
        }
    }
}
