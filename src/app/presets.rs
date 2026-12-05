//! The brush presets popover: pick a saved brush, keep the one you've set up, bring in
//! Photoshop brushes. The presets themselves are in [`crate::brush_preset`].
//!
//! `UMBER_BRUSH_IMPORT` (a .abr file) presets the import dialog, which would otherwise open
//! on the real desktop during captures and tests.

use super::*;
use crate::brush_preset::Preset;

impl UmberApp {
    /// The button beside the brush tip that opens the presets.
    pub(super) fn presets_button(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), pal().raised);
        let line = if self.presets_open { Stroke::new(2.0, pal().accent) } else if resp.hovered() { Stroke::new(1.0, pal().text_3) } else { Stroke::new(1.0, pal().panel_line) };
        p.text(rect.center(), Align2::CENTER_CENTER, icons::BOOKMARK, theme::icon_font(16.0), if self.presets_open { pal().accent } else { pal().icon });
        p.rect_stroke(rect, CornerRadius::same(8), line, egui::StrokeKind::Inside);
        if widgets::tapped(&resp.on_hover_text(commands::tip(Cmd::BrushPresets))) {
            self.presets_open = !self.presets_open;
        }
        if self.presets_open {
            self.presets_popover(ui.ctx(), rect);
        }
    }

    /// Lay saved preset `i` over the brush: its tip, spacing, grain, size, flow, picture and
    /// the channels it paints. Colours, the pen's curve and mirrors stay as they are.
    pub(super) fn apply_preset(&mut self, i: usize) {
        let Some(preset) = self.presets.presets.get(i).cloned() else { return };
        let Ok(mut now) = serde_json::to_value(&self.brush) else { return };
        preset.apply(&mut now);
        match serde_json::from_value::<BrushSettings>(now) {
            Ok(mut brush) => {
                brush.curve = self.brush.curve;
                brush.mirror = self.brush.mirror;
                self.brush = brush;
                self.workspace = Workspace::Paint;
                if !self.tool.strokes() {
                    self.tool = Tool::Brush;
                }
                self.sync_brush_tip();
                self.sync_brush_texture();
                self.toast = Some((format!("Brush: {}", preset.name), self.now));
            }
            Err(e) => self.toast = Some((format!("Couldn't use {}: {e}", preset.name), self.now)),
        }
    }

    /// Keep the brush as it is now, under `name`.
    pub(super) fn save_preset(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let Ok(now) = serde_json::to_value(&self.brush) else { return };
        let replaced = self.presets.add(Preset::capture(name, &now));
        let said = if replaced { format!("Brush {name} updated") } else { format!("Brush {name} kept: find it under Brush presets") };
        self.toast = Some((said, self.now));
    }

    /// Bring in the tips of one or more Photoshop brush files, as presets.
    pub(super) fn import_brushes(&mut self) {
        let files: Vec<PathBuf> = match std::env::var_os("UMBER_BRUSH_IMPORT") {
            Some(f) => vec![PathBuf::from(f)],
            None => self.dialog().set_title("Import Photoshop brushes").add_filter("Photoshop brushes", &["abr"]).pick_files().unwrap_or_default(),
        };
        let Some(first) = files.first() else { return };
        self.tips.remember_folder(first);
        self.workspace = Workspace::Paint;
        if !self.tool.strokes() {
            self.tool = Tool::Brush;
        }
        let Ok(base) = serde_json::to_value(&self.brush) else { return };
        let (mut brought, mut problems) = (0, Vec::new());
        for file in &files {
            let stem = file.file_stem().map_or_else(|| "brushes".to_owned(), |s| s.to_string_lossy().into_owned());
            let result = std::fs::read(file).map_err(anyhow::Error::from).and_then(|bytes| self.presets.import_abr(&bytes, &stem, &base));
            match result {
                Ok(n) => brought += n,
                Err(e) => problems.push(format!("{}: {e}", file.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()))),
            }
        }
        let mut said = match brought {
            0 => String::new(),
            1 => "Brought in 1 brush: find it under Brush presets".to_owned(),
            n => format!("Brought in {n} brushes: find them under Brush presets"),
        };
        if !problems.is_empty() {
            if !said.is_empty() {
                said.push_str(". ");
            }
            said.push_str(&format!("Couldn't read {}", problems.join("; ")));
        }
        self.toast = Some((said, self.now));
        self.presets_open = true;
    }

    fn preset_thumb(&mut self, preset: &Preset) -> Option<egui::TextureHandle> {
        let tip: brush_tip::Tip = preset.settings.get("tip").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
        self.tip_thumb(&tip)
    }

    fn presets_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let w = 296.0;
        let mut apply = None;
        let mut remove = None;
        let mut save = None;
        let mut import = false;
        let popover = egui::Area::new(egui::Id::unique("presets_popover")).order(Order::Foreground).fixed_pos(button.left_bottom() + egui::vec2(-14.0, 18.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Brush presets");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                            self.presets_open = false;
                        }
                    });
                });
                ui.add_space(4.0);
                // Keep the brush as it is: tip, size, spacing, flow, hardness, grain, picture.
                ui.horizontal(|ui| {
                    let te = ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text(self.presets.fresh_name()).desired_width(w - 76.0).margin(egui::vec2(6.0, 5.0)));
                    let typed = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let clicked = widgets::button(ui, "Keep", true, 28.0).on_hover_text("Keep this brush as it is now: its tip, size, spacing, flow, hardness, grain and what it paints").clicked();
                    if typed || clicked {
                        let name = if self.preset_name.trim().is_empty() { self.presets.fresh_name() } else { self.preset_name.clone() };
                        save = Some(name);
                    }
                });
                ui.add_space(6.0);
                if self.presets.presets.is_empty() {
                    hint(ui, "Set a brush up, then name it and press Keep. It comes back with one tap, with the colour you're painting with.");
                } else {
                    egui::ScrollArea::vertical().id_salt("presets_list").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for i in 0..self.presets.presets.len() {
                            let preset = self.presets.presets[i].clone();
                            let thumb = self.preset_thumb(&preset);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 40.0), Sense::click());
                            let p = ui.painter_at(rect.expand(1.0));
                            if resp.hovered() {
                                p.rect_filled(rect, CornerRadius::same(8), pal().hover);
                            }
                            let tile = Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), Vec2::splat(32.0));
                            p.rect_filled(tile, CornerRadius::same(6), pal().raised);
                            match thumb {
                                Some(t) => {
                                    let inner = tile.shrink(3.0);
                                    egui::Image::new((t.id(), inner.size())).paint_at(ui, inner);
                                }
                                // The round tip is drawn by the shader, so here it's a soft dot.
                                None => {
                                    p.circle_filled(tile.center(), 9.0, pal().text_2);
                                }
                            }
                            let size = preset.size().map_or_else(String::new, |s| format!(" · {s:.0}px"));
                            let tip: brush_tip::Tip = preset.settings.get("tip").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
                            p.text(egui::pos2(tile.right() + 10.0, rect.top() + 14.0), Align2::LEFT_CENTER, &preset.name, theme::medium(13.0), pal().text);
                            p.text(egui::pos2(tile.right() + 10.0, rect.top() + 29.0), Align2::LEFT_CENTER, format!("{}{size}", match &tip { brush_tip::Tip::File(_) => "Image tip".to_owned(), t => t.name() }), egui::FontId::proportional(11.0), pal().text_3);
                            if resp.hovered() {
                                let x = Rect::from_center_size(egui::pos2(rect.right() - 16.0, rect.center().y), Vec2::splat(24.0));
                                let hit = ui.interact(x, ui.scope_id().with(("preset_x", i)), Sense::click());
                                p.text(x.center(), Align2::CENTER_CENTER, icons::TRASH, theme::icon_font(14.0), if hit.hovered() { pal().text } else { pal().icon });
                                if hit.on_hover_text("Forget this brush").clicked() {
                                    remove = Some(i);
                                    continue;
                                }
                            }
                            if widgets::tapped(&resp.on_hover_text("Use this brush")) {
                                apply = Some(i);
                            }
                        }
                    });
                }
                ui.add_space(8.0);
                let c = commands::get(Cmd::ImportBrushes);
                if widgets::button_full(ui, "Import Photoshop brushes…", false, 30.0).on_hover_text(c.about).clicked() {
                    import = true;
                }
            });
        });
        // A tap anywhere else closes it, as the tip popover does.
        let outside = ctx.input(|i| i.pointer.primary_pressed()) && ctx.pointer_interact_pos().is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p));
        if outside {
            self.presets_open = false;
        }
        if let Some(i) = remove {
            self.presets.remove(i);
        }
        if let Some(i) = apply {
            self.apply_preset(i);
            self.presets_open = false;
        }
        if let Some(name) = save {
            self.save_preset(&name);
            self.preset_name.clear();
        }
        if import {
            self.import_brushes();
        }
    }
}
