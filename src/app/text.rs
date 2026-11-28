//! Text as a tool of its own, and text that stays live. Lettering is a decal on a layer of its
//! own (see `smart_decal`); what you do to it afterwards doesn't flatten it:
//!
//! - **Smudge, blur, erase** (and the brush with **Alpha lock** on) work on the text's own
//!   picture, as strokes kept in a list (see [`crate::picture_ops`]) and run again over the
//!   picture whenever it's drawn afresh. Retype it, change its font or colour, and the smudge is
//!   still there, smearing the new letters. Move, turn or scale it and the smudge goes with it.
//! - **Painting over it** (the brush, a fill, a gradient, clone, a path) goes on a layer of its
//!   own just above, marked as paint over the text, so the paint stays where you put it when the
//!   text changes or moves.
//! - **Flatten text** is the only way it stops being text.
//!
//! The strokes live in the picture, not in the model's texture, which is why they can be laid
//! again over different letters: a smudge in the texture would have baked the old letters in.

use super::*;
use crate::fonts::Font;
use crate::picture_ops::{Kind, Op};

/// A stroke on a text layer being worked out in the text's picture.
pub(super) struct TextStroke {
    /// The picture as it was when the stroke began, with the strokes before it.
    base: brush_texture::Pixels,
    op: Op,
}

impl UmberApp {
    /// Make the strokes held with the text these, drawing its picture afresh if they changed.
    pub(super) fn reset_decal_edits(&mut self, to: Vec<Op>) {
        if self.decal_edits != to {
            self.decal_edits = to;
            self.decal_picture = None;
        }
    }

    /// The text on the selected layer, if it's a text layer.
    fn selected_text(&self) -> Option<&decal::Object> {
        let layer = self.sets.get(self.active_set)?.selected_layer()?;
        layer.decal.as_ref().filter(|d| d.is_text() && layer.raster().is_some())
    }

    /// What a tool does to a text layer's picture, if it works on the picture rather than
    /// laying paint over it.
    pub(super) fn text_stroke_kind(&self) -> Option<Kind> {
        if self.mask_mode || self.selected_text().is_none() {
            return None;
        }
        let locked = self.sets.get(self.active_set).and_then(|s| s.selected_layer()).is_some_and(|l| l.alpha_lock);
        match self.tool {
            Tool::Smudge => Some(Kind::Smudge),
            Tool::Blur => Some(Kind::Blur),
            Tool::Eraser => Some(Kind::Erase),
            Tool::Brush if locked => Some(Kind::Recolour),
            _ => None,
        }
    }

    /// A press with a smudge, blur, eraser or locked brush on a text layer: hold the text, and
    /// draw the stroke into its picture. False if it can't.
    pub(super) fn begin_text_stroke(&mut self, pos: Pos2, rect: Rect) -> bool {
        let Some(kind) = self.text_stroke_kind() else { return false };
        if !self.open_decal_edit(true) {
            return false;
        }
        let source = self.brush.decal.clone();
        let Ok(mut base) = decal::pixels(&source) else {
            self.remove_decal();
            return false;
        };
        picture_ops::apply_to_text(&mut base, &self.decal_edits);
        let b = &self.brush;
        let (strength, hardness) = match kind {
            Kind::Smudge => (b.flow, b.hardness),
            Kind::Blur => (b.blur.max(0.3), b.hardness),
            Kind::Erase | Kind::Recolour => (b.opacity, b.hardness),
        };
        let c = self.primary;
        let op = Op::new(kind, 0.0, strength, hardness, [c.r(), c.g(), c.b()]);
        self.text_stroke = Some(TextStroke { base, op });
        let Some(set) = self.decal.as_ref().map(|d| d.set) else { return false };
        // The pointer's stroke, so the viewport goes on handing it the moves and the release.
        self.stroke = Some(StrokeState {
            set,
            mask: false,
            paint: self.paint_values(),
            last: pos,
            next: 0.0,
            pressure: 1.0,
            only: None,
            finding_face: false,
            jitter: brush_tip::Jitter::new(1),
            heading: Vec2::ZERO,
            lazy: pos,
            pointer: pos,
            across: None,
            profile: None,
            siblings: Vec::new(),
        });
        let _ = rect;
        true
    }

    /// The pointer moved: work its path into the text's picture, and lay the text afresh.
    pub(super) fn text_stroke_frame(&mut self, points: &[Pos2], rect: Rect) {
        let Some(st) = self.decal.as_ref() else { return };
        let placed = self.decal_placed(st);
        let (right, up) = placed.axes();
        let h = placed.half();
        let (w, tall) = (2.0 * h.x, 2.0 * h.y);
        let per_unit = self.path_points_per_unit(rect, path_tool::Space::Model, placed.at);
        let radius = self.brush.size * 0.5 / per_unit / w.max(1e-6);
        let mut moved = Vec::new();
        for &p in points {
            if let Some((at, ..)) = self.surface_at(p, rect) {
                let d = at - placed.at;
                // Across the picture, and down it as a share of its width.
                moved.push([d.dot(right) / w + 0.5, (0.5 - d.dot(up) / tall) * tall / w]);
            }
        }
        let Some(ts) = self.text_stroke.as_mut() else { return };
        if moved.is_empty() {
            return;
        }
        ts.op.radius = radius;
        ts.op.points.extend(moved);
        let mut px = ts.base.clone();
        picture_ops::apply_to_text(&mut px, std::slice::from_ref(&ts.op));
        let gpu = brush_texture::GpuTexture::upload(&self.rs.device, &self.rs.queue, &px);
        self.brush_engine.set_decal(&gpu);
        if let Some(st) = self.decal.as_mut() {
            st.painted = None;
        }
        self.repaint_decal();
    }

    /// The pen lifted: keep the stroke with the text, as one undo step with the text's change.
    pub(super) fn end_text_stroke(&mut self) {
        let Some(ts) = self.text_stroke.take() else { return };
        if ts.op.points.is_empty() {
            // It never touched the text: nothing to keep.
            self.remove_decal();
            return;
        }
        // The decal's picture on the graphics card is already this stroke over the rest.
        self.decal_edits.push(ts.op);
        self.set_down_decal();
        if let Some(p) = &mut self.practice {
            p.saw(practice::Done::Stroke);
        }
    }

    /// Painting over a text goes on the layer made for it just above, or a new one: the text
    /// stays live under the paint.
    pub(super) fn redirect_over_text(&mut self) {
        if self.mask_mode || self.selected_text().is_none() {
            return;
        }
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let sel = set.selected;
        let name = set.layers[sel].decal.as_ref().map_or_else(String::new, |d| d.layer_name());
        if set.layers.get(sel + 1).is_some_and(|l| l.over_text && l.is_paint()) {
            set.selected = sel + 1;
            return;
        }
        let layer = Layer::paint(&self.rs.device, format!("Paint over {name}"), set.size);
        let mut layer = layer;
        layer.over_text = true;
        self.insert_layer(layer);
        self.toast = Some(("Painting on a layer above the text, so the text stays live under it. Smudge, blur and erase work on the text itself.".into(), self.now));
    }

    /// Picking the Text tool: lettering is what's placed from now on.
    pub(super) fn enter_text_tool(&mut self) {
        if self.decal_text.trim().is_empty() {
            self.decal_text = "Text".into();
            self.decal_text_style = decal::TextStyle::Plain;
        }
        let c = self.primary;
        self.choose_decal(decal::Source::Text { text: self.decal_text.trim().to_owned(), style: self.decal_text_style, colour: [c.r(), c.g(), c.b()], font: self.decal_font.clone() });
    }

    /// The text being typed, in the font and colour set, as what's placed (or what's in hand).
    fn retype(&mut self) {
        if self.decal_text.trim().is_empty() {
            return;
        }
        let c = self.primary;
        self.choose_decal(decal::Source::Text { text: self.decal_text.trim().to_owned(), style: self.decal_text_style, colour: [c.r(), c.g(), c.b()], font: self.decal_font.clone() });
    }

    /// The Text tool's row of the brush bar: the words, their style and font, size, turn and
    /// opacity; the colour is the front colour.
    pub(super) fn text_controls(&mut self, ui: &mut egui::Ui, one_row: bool) {
        // The colour follows the front colour, so recolouring is picking another.
        if matches!(&self.brush.decal, decal::Source::Text { colour, .. } if *colour != [self.primary.r(), self.primary.g(), self.primary.b()]) {
            self.retype();
        }
        let r = ui.add(egui::TextEdit::singleline(&mut self.decal_text).hint_text("A-113, DANGER, 07, 🔥…").desired_width(140.0).min_size(egui::vec2(0.0, 28.0)));
        if r.changed() {
            self.retype();
        }
        let before = self.decal_text_style;
        widgets::segmented(ui, &mut self.decal_text_style, &decal::TextStyle::ALL.map(|s| (s, s.name())), 28.0);
        if before != self.decal_text_style {
            self.retype();
        }
        let font = self.decal_font.name();
        let button = widgets::button(ui, &format!("{font}…"), false, 28.0).on_hover_text("The font: Umber's own, any installed on this computer, or a font file. Emoji come in colour");
        if widgets::tapped(&button) {
            self.text_open = !self.text_open;
            if self.text_open && self.font_families.is_none() {
                self.font_families = Some(fonts::families());
            }
        }
        if self.text_open {
            self.text_popover(ui.ctx(), button.rect);
        }
        let b = &mut self.brush;
        let mut doublings = b.decal_size.max(0.002).log2();
        slider_with_value(ui, "Size", &mut doublings, BrushSettings::default().decal_size.log2(), -8.0..=0.0, 84.0, |v| pct(v.exp2()), "Across its longer side, as a share of the model's size. Drag a corner to size it on the model");
        b.decal_size = doublings.exp2();
        slider_with_value(ui, "Turn", &mut b.decal_turn, 0.0, -180.0..=180.0, 60.0, |v| format!("{v:.0}°"), "Drag the knob above it to turn it on the model; Shift keeps to steps of 15°");
        slider_with_value(ui, "Opacity", &mut b.decal_opacity, 1.0, 0.0..=1.0, 56.0, pct, "");
        if one_row {
            widgets::vdivider(ui, 24.0);
            self.text_actions(ui);
        }
    }

    /// Setting down or removing the text in hand, or taking the selected one back in hand.
    pub(super) fn text_actions(&mut self, ui: &mut egui::Ui) {
        if self.decal.is_some() {
            let set_down = commands::get(Cmd::SetDownDecal);
            if widgets::button(ui, "Set down", true, 28.0).on_hover_text(format!("{}\n{}", commands::tip(Cmd::SetDownDecal), set_down.about)).clicked() {
                self.run(Cmd::SetDownDecal);
            }
            let remove = commands::get(Cmd::RemoveDecal);
            if widgets::button(ui, "Remove", false, 28.0).on_hover_text(format!("{}\n{}", commands::tip(Cmd::RemoveDecal), remove.about)).clicked() {
                self.run(Cmd::RemoveDecal);
            }
            hint(ui, "Type to change it, drag it, a corner or the knob. Tap to stamp another");
        } else if self.selected_text().is_some() {
            if widgets::button(ui, "Edit text", true, 28.0).on_hover_text(commands::tip(Cmd::EditText)).clicked() {
                self.run(Cmd::EditText);
            }
            hint(ui, "Retype or move the selected text; its smudges and paint stay");
            if let Some(path) = self.selected_text().and_then(|d| d.source.font_path()).filter(|p| fonts::kept_without_file(p)) {
                hint(ui, &format!("{} isn't on this computer, so the text uses the copy kept in the project", Font::File(path.to_owned()).name()));
            }
        } else {
            hint(ui, "Click the model to put the text there");
        }
    }

    fn text_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let w = 280.0;
        let popover = egui::Area::new(egui::Id::unique("text_popover")).order(Order::Foreground).fixed_pos(button.left_bottom() + egui::vec2(-14.0, 18.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Font");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                            self.text_open = false;
                        }
                    });
                });
                if self.font_row(ui, w) {
                    self.retype();
                }
            });
        });
        let press = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.text_open = false;
        }
    }
}
