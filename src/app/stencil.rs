//! The stencil of the View projection: the brush's picture drawn see-through over the view
//! while it's laid on from the view, so you see where it will land, and moved, scaled and
//! turned right there. Hold **N** and drag to move it (Shift scales, Ctrl turns, the wheel
//! scales); tap N to stay in that mode and tap it again to paint; or take the handles on its
//! frame, which need no key: the dot moves it, the corners scale it, the knob turns it. The
//! geometry, shared with what the brush paints, is in [`crate::stencil`].

use super::*;
use crate::stencil::Stencil;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    Move,
    Scale,
    Turn,
}

/// A stencil being moved, scaled or turned: where it started and where the pointer did.
pub struct StencilDrag {
    grab: Grab,
    pointer: Pos2,
    at: [f32; 2],
    scale: f32,
    turn: f32,
    dist: f32,
    angle: f32,
}

/// How near a handle the pointer takes it, in points: roomy, for a pen.
const REACH: f32 = 18.0;

impl UmberApp {
    /// The stencil as the brush has it, on the view as it was last drawn.
    pub(super) fn stencil(&self) -> Stencil {
        Stencil { rect: self.view.0, at: self.brush.stencil_at, scale: self.brush.texture_scale, turn: self.brush.texture_turn }
    }

    /// Whether there's a picture laid on from the view for the stencil to show.
    pub(super) fn stencil_available(&self) -> bool {
        let b = &self.brush;
        b.use_texture && b.projection == Projection::View && self.stencil_tex.as_ref().is_some_and(|(s, _)| Some(s) == b.texture.as_ref())
    }

    /// Whether the stencil is on the view now.
    pub(super) fn stencil_on(&self) -> bool {
        self.stencil_available() && self.workspace == Workspace::Paint && self.flat.is_none() && self.mesh.is_some() && matches!(self.tool, Tool::Brush | Tool::Fill)
    }

    /// Whether a drag moves the stencil rather than painting.
    pub(super) fn stencil_adjusting(&self) -> bool {
        self.stencil_adjust && self.stencil_on()
    }

    /// Why the stencil can't be moved now, or `None`.
    pub(super) fn stencil_unavailable(&self) -> Option<String> {
        if !self.stencil_available() {
            return Some("Paint with a picture laid on from the View first: the brush texture, Lay it on, View".into());
        }
        if !matches!(self.tool, Tool::Brush | Tool::Fill) {
            return Some("The stencil goes with the Brush and Fill tools".into());
        }
        None
    }

    /// The picture for the stencil, drawn once with its edges repeating as the brush's do.
    pub(super) fn make_stencil_texture(&self, source: &Source, small: &mesh::Image) -> (Source, egui::TextureHandle) {
        let image = egui::ColorImage::from_rgba_unmultiplied([small.width as usize, small.height as usize], &small.rgba);
        let options = egui::TextureOptions { magnification: egui::TextureFilter::Linear, minification: egui::TextureFilter::Linear, wrap_mode: egui::TextureWrapMode::Repeat, mipmap_mode: None };
        (source.clone(), self.ctx.load_texture("stencil", image, options))
    }

    /// N pressed: the stencil's mode flips. Let go after holding it (or after dragging), and
    /// the mode flips back, so holding N is a mode for as long as it's held; a tap leaves it.
    pub(super) fn stencil_key(&mut self, ctx: &egui::Context) {
        if let Some((since, dragged)) = self.stencil_key {
            let released = ctx.input(|i| i.key_released(egui::Key::N)) || !ctx.input(|i| i.key_down(egui::Key::N));
            if released {
                if self.now - since > 0.35 || dragged {
                    self.stencil_adjust = !self.stencil_adjust;
                }
                self.stencil_key = None;
            }
        }
    }

    /// Take the wheel while the stencil is being adjusted: it scales it about its middle.
    pub(super) fn stencil_scroll(&mut self, scroll: f32) -> bool {
        if !self.stencil_adjusting() || scroll == 0.0 {
            return false;
        }
        let k = (scroll / 400.0).exp();
        self.brush.texture_scale = (self.brush.texture_scale * k).clamp(0.125, 8.0);
        true
    }

    /// A press at `origin` that takes hold of the stencil (a handle, or anywhere while it's
    /// being adjusted) rather than painting. True if it did.
    pub(super) fn stencil_press(&mut self, origin: Pos2, shift: bool, ctrl: bool) -> bool {
        if !self.stencil_on() {
            return false;
        }
        let s = self.stencil();
        let c = s.centre();
        let handle = if !self.brush.stencil_hidden || self.stencil_adjust {
            if origin.distance(s.knob()) <= REACH {
                Some(Grab::Turn)
            } else if s.corners().iter().any(|p| origin.distance(*p) <= REACH) {
                Some(Grab::Scale)
            } else if origin.distance(c) <= REACH {
                Some(Grab::Move)
            } else {
                None
            }
        } else {
            None
        };
        let grab = match (handle, self.stencil_adjust) {
            (Some(g), _) => g,
            (None, true) if ctrl => Grab::Turn,
            (None, true) if shift => Grab::Scale,
            (None, true) => Grab::Move,
            (None, false) => return false,
        };
        let d = origin - c;
        self.stencil_drag = Some(StencilDrag { grab, pointer: origin, at: self.brush.stencil_at, scale: self.brush.texture_scale, turn: self.brush.texture_turn, dist: d.length().max(24.0), angle: d.y.atan2(d.x) });
        true
    }

    /// Carry on a drag of the stencil to `pos`, while the pointer's down.
    pub(super) fn stencil_drag_frame(&mut self, pos: Option<Pos2>, down: bool) {
        let Some(d) = &self.stencil_drag else { return };
        let (grab, from, at0, scale0, turn0, dist0, angle0) = (d.grab, d.pointer, d.at, d.scale, d.turn, d.dist, d.angle);
        if !down {
            self.stencil_drag = None;
            return;
        }
        let Some(pos) = pos else { return };
        let rect = self.view.0;
        let c = Stencil { rect, at: at0, scale: scale0, turn: turn0 }.centre();
        match grab {
            Grab::Move => {
                let by = pos - from;
                self.brush.stencil_at = [(at0[0] + by.x / rect.width().max(1.0)).clamp(0.0, 1.0), (at0[1] + by.y / rect.height().max(1.0)).clamp(0.0, 1.0)];
            }
            Grab::Scale => {
                self.brush.texture_scale = (scale0 * (pos - c).length().max(8.0) / dist0).clamp(0.125, 8.0);
            }
            Grab::Turn => {
                let v = pos - c;
                let swing = (v.y.atan2(v.x) - angle0).to_degrees();
                let mut turn = turn0 - swing;
                while turn > 180.0 {
                    turn -= 360.0;
                }
                while turn < -180.0 {
                    turn += 360.0;
                }
                self.brush.texture_turn = turn;
            }
        }
        if let Some(k) = self.stencil_key.as_mut() {
            k.1 = true;
        }
        self.ctx.request_repaint();
    }

    /// What the pointer would take hold of, for the cursor.
    pub(super) fn stencil_hover(&self, pos: Pos2) -> Option<egui::CursorIcon> {
        if !self.stencil_on() {
            return None;
        }
        if self.stencil_drag.is_some() {
            return Some(egui::CursorIcon::Grabbing);
        }
        let s = self.stencil();
        if !self.brush.stencil_hidden || self.stencil_adjust {
            if pos.distance(s.knob()) <= REACH {
                return Some(egui::CursorIcon::Grab);
            }
            if let Some(i) = s.corners().iter().position(|p| pos.distance(*p) <= REACH) {
                return Some(if i % 2 == 0 { egui::CursorIcon::ResizeNwSe } else { egui::CursorIcon::ResizeNeSw });
            }
            if pos.distance(s.centre()) <= REACH {
                return Some(egui::CursorIcon::Move);
            }
        }
        self.stencil_adjust.then_some(egui::CursorIcon::Move)
    }

    /// The stencil over the view: its repeats faint, the one on the middle fuller, a frame with
    /// handles, and a line of words while it's being adjusted.
    pub(super) fn stencil_overlay(&self, ui: &mut egui::Ui, rect: Rect) {
        if !self.stencil_on() || (self.brush.stencil_hidden && !self.stencil_adjust) {
            return;
        }
        let Some((_, tex)) = &self.stencil_tex else { return };
        let s = self.stencil();
        let p = ui.painter_at(rect);
        let opacity = self.brush.stencil_opacity.clamp(0.0, 1.0);
        let quad = |corners: [Pos2; 4], alpha: f32| {
            let colour = Color32::from_white_alpha((alpha * 255.0).round() as u8);
            let mut mesh = egui::Mesh::with_texture(tex.id());
            for c in corners {
                let uv = s.uv_at(c);
                mesh.vertices.push(egui::epaint::Vertex { pos: c, uv: Pos2::new(uv.x, uv.y), color: colour });
            }
            mesh.indices.extend([0, 1, 2, 0, 2, 3]);
            egui::Shape::mesh(mesh)
        };
        // Where the brush would paint the picture again, beside the one you're placing.
        p.add(quad([rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()], opacity * 0.3));
        let corners = s.corners();
        p.add(quad(corners, opacity * 0.7));
        let outline = |w: f32, c: Color32| p.add(egui::Shape::closed_line(corners.to_vec(), Stroke::new(w, c)));
        outline(3.0, Color32::from_black_alpha(90));
        outline(1.5, pal().accent);
        let knob = s.knob();
        let top = s.point_at(egui::vec2(0.5, 0.0));
        p.line_segment([top, knob], Stroke::new(3.0, Color32::from_black_alpha(90)));
        p.line_segment([top, knob], Stroke::new(1.5, pal().accent));
        let dot = |at: Pos2, r: f32, filled: bool| {
            p.circle(at, r + 1.5, Color32::from_black_alpha(110), Stroke::NONE);
            p.circle(at, r, if filled { pal().accent } else { pal().panel }, Stroke::new(1.5, pal().accent));
        };
        for c in corners {
            dot(c, 6.0, false);
        }
        dot(knob, 8.0, false);
        p.text(knob, Align2::CENTER_CENTER, icons::ROTATE_3D, theme::icon_font(11.0), pal().accent);
        dot(s.centre(), 6.0, true);
        if self.stencil_adjust {
            let say = "Moving the stencil: drag it, Shift scales, Ctrl turns, or turn the wheel. N paints again";
            let galley = p.layout_no_wrap(say.to_owned(), theme::medium(12.0), pal().text);
            let r = Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 28.0), galley.size() + egui::vec2(24.0, 12.0));
            p.rect(r, CornerRadius::same(10), pal().panel, Stroke::new(1.0, pal().accent), egui::StrokeKind::Inside);
            p.galley(r.min + egui::vec2(12.0, 6.0), galley, pal().text);
        }
    }

    /// The stencil's controls, in the brush texture's popover while it's laid on from the view.
    pub(super) fn stencil_controls(&mut self, ui: &mut egui::Ui, w: f32) {
        ui.add_space(6.0);
        widgets::caps_label(ui, "Stencil");
        ui.horizontal(|ui| {
            let mut shown = !self.brush.stencil_hidden;
            if widgets::chip(ui, "Show it", &mut shown).on_hover_text(self.tip(Cmd::StencilShow)).clicked() {
                self.run(Cmd::StencilShow);
            }
            let mut moving = self.stencil_adjust;
            let tip = self.tip(Cmd::StencilAdjust);
            if widgets::chip(ui, "Move it", &mut moving).on_hover_text(tip).clicked() {
                self.run(Cmd::StencilAdjust);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_action(ui, icons::RESET, self.brush.stencil_at != [0.5, 0.5], 28.0, "Put the stencil back in the middle of the view").clicked() {
                    self.brush.stencil_at = [0.5, 0.5];
                }
            });
        });
        labelled_slider(ui, "Opacity", &mut self.brush.stencil_opacity, BrushSettings::default().stencil_opacity, 0.05..=1.0, w, pct);
        hint(ui, "Hold N and drag to place it, or take the dot, corners and knob on its frame");
    }
}
