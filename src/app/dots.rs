//! The two colour dots (front and back) can each hold a material as well as a colour. The
//! front dot is the brush as it is; the back dot keeps its colour and, if it has one, its
//! material (the texture and the settings it was set to) until the dots are swapped, when each
//! takes the other's, so a material stays with the dot it was put in. The Brush paints popup
//! edits the front dot in three tabs: Colour, Texture, and Material, where the material's
//! quick adjustments are: how its texture lies (scale, turn, breaking up repeats) and how much
//! of each channel it paints (roughness, metalness, height, glow, alpha and the effects).

use super::*;

/// The popup's tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PaintsTab {
    #[default]
    Colour,
    Texture,
    Material,
}

impl DotMaterial {
    /// What the brush is painting with now, as a dot would keep it: `None` for plain colour.
    pub(super) fn of(b: &BrushSettings) -> Option<Self> {
        let source = b.texture.clone().filter(|_| b.use_texture)?;
        Some(Self { source, look: MaterialLook::of(b) })
    }

    /// Paint with this material from now on: its texture, and its settings as it was left.
    pub(super) fn put_on(&self, b: &mut BrushSettings) {
        b.use_texture = true;
        b.texture = Some(self.source.clone());
        self.look.apply(b);
    }
}

/// The tab for a dot: Material for a material (starter, graph, library or photo material),
/// Texture for a pattern or the model's own picture, Colour when it paints plain colour.
pub(super) fn opening_tab(use_texture: bool, texture: Option<&Source>) -> PaintsTab {
    match texture.filter(|_| use_texture) {
        None => PaintsTab::Colour,
        Some(Source::Pattern(_) | Source::Model(_)) => PaintsTab::Texture,
        Some(_) => PaintsTab::Material,
    }
}

/// What the dots hold, swapped: the front's colour and material go to the back, and the back's
/// come to the front. Pure, so it can be checked without a window.
pub(super) fn swapped(front: (Color32, Option<DotMaterial>), back: (Color32, Option<DotMaterial>)) -> ((Color32, Option<DotMaterial>), (Color32, Option<DotMaterial>)) {
    (back, front)
}

impl UmberApp {
    /// Swap the dots: colours and materials together.
    pub(super) fn swap_dots(&mut self) {
        // What's being left keeps the settings it has now.
        self.sync_look();
        let front = (self.primary, DotMaterial::of(&self.brush));
        let front_thumb = self.brush_texture.as_ref().filter(|(s, ..)| self.brush.texture.as_ref() == Some(s)).map(|(s, t, _)| (s.clone(), t.clone())).filter(|_| front.1.is_some());
        let back = (self.secondary, self.brush.back_material.take());
        let back_thumb = self.back_thumb.take();
        let ((primary, material), (secondary, behind)) = swapped(front, back);
        self.primary = primary;
        self.secondary = secondary;
        self.brush.back_material = behind;
        self.back_thumb = front_thumb;
        match material {
            Some(m) => {
                // Loaded if it isn't yet (it brings back its own remembered settings when it
                // is), then the settings this dot had.
                self.pending_look = Some(m.look.clone());
                m.put_on(&mut self.brush);
                self.sync_brush_texture();
                m.look.apply(&mut self.brush);
                self.pending_look = None;
                if let Some((s, t)) = back_thumb.filter(|(s, _)| *s == m.source) {
                    self.brush_texture = self.brush_texture.take().map(|(src, thumb, g)| if src == s { (src, t, g) } else { (src, thumb, g) });
                }
            }
            None => self.brush.use_texture = false,
        }
        self.paints_tab = self.opening_tab();
    }

    /// The tab the popup opens on for the front dot: Material when it holds a material (its
    /// quick adjustments are what you're after), Texture for a plain picture, else Colour.
    pub(super) fn opening_tab(&self) -> PaintsTab {
        opening_tab(self.brush.use_texture, self.brush.texture.as_ref())
    }

    /// The small picture for the back dot's material, made the first time it's wanted.
    pub(super) fn back_dot_thumb(&mut self) -> Option<egui::TextureHandle> {
        let source = self.brush.back_material.as_ref()?.source.clone();
        if let Some((s, t)) = &self.back_thumb
            && *s == source
        {
            return Some(t.clone());
        }
        match self.texture_chosen(&source) {
            Ok(px) => {
                let t = self.ctx.load_texture("back dot", brush_texture::thumbnail(&px.small, 64), egui::TextureOptions::LINEAR);
                self.back_thumb = Some((source, t.clone()));
                Some(t)
            }
            Err(_) => {
                // A material that can't be drawn any more (its file went) leaves the dot plain.
                self.brush.back_material = None;
                None
            }
        }
    }

    /// The Material tab: how the front dot's texture lies, and how much of each channel the
    /// brush paints with it.
    pub(super) fn material_tab(&mut self, ui: &mut egui::Ui, w: f32) {
        let textured = self.brush.use_texture && self.texture_paint().is_some();
        let name = match (&self.brush.texture, self.brush.use_texture) {
            (Some(s), true) => s.name(self.mesh.as_ref().map_or(&[], |m| &m.materials)),
            _ => "Plain colour".to_owned(),
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(name).color(pal().text_2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let c = commands::get(Cmd::ResetMaterial);
                if textured && widgets::button(ui, "Reset to defaults", false, 26.0).on_hover_text(c.about).clicked() {
                    self.run(Cmd::ResetMaterial);
                }
            });
        });
        if !textured {
            hint(ui, "Pick a material in Texture to lay a pattern: its scale, turn and repeats are set here");
        }
        ui.add_enabled_ui(textured, |ui| {
            // Scale moves in doublings, so small and large are equally easy to reach.
            let mut doublings = self.brush.texture_scale.max(1e-3).log2();
            labelled_slider(ui, "Scale", &mut doublings, 0.0, -3.0..=3.0, w, |v| format!("×{:.2}", v.exp2()));
            self.brush.texture_scale = doublings.exp2();
            labelled_slider(ui, "Turn", &mut self.brush.texture_turn, 0.0, -180.0..=180.0, w, |v| format!("{v:.0}°"));
            widgets::chip(ui, "Break up repeats", &mut self.brush.texture_break_up)
                .on_hover_text("Lays it in patches taken from different places, so it doesn't show as a grid of the same square. Picking a material sets it: on for stone, rust and the like, off for bricks, tiles, wood planks and the like");
        });
        ui.add_space(6.0);
        let height_tip = if self.brush.use_texture {
            "How deep the texture's bumps go; 0.50 is flat. Turn on Height in the brush bar to paint it"
        } else {
            "Turn on Height in the brush bar to paint it"
        };

        let decal = self.tool == Tool::Decal;
        let maps = if decal {
            self.brush_engine.decal_maps()
        } else if self.texture_paint().is_some() {
            self.brush_engine.texture_maps()
        } else {
            [false; 2]
        };
        let height_tip = if decal { "How deep the decal's bumps go; 0.50 is flat. Turn on Height in the brush bar to paint them" } else { height_tip };
        let b = &mut self.brush;
        let on = if decal { b.decal_channels } else { [b.paint_colour, b.paint_rough, b.paint_metal, b.paint_height] };
        let bd = BrushSettings::default();
        for (on, map, label, value, default, tip) in [
            (on[1], maps[0], "Roughness", &mut b.rough, bd.rough, "Turn on Rough in the brush bar to paint it"),
            (on[2], maps[1], "Metalness", &mut b.metal, bd.metal, "Turn on Metal in the brush bar to paint it"),
            (on[3], decal, "Height", &mut b.height, bd.height, height_tip),
        ] {
            if map {
                // The texture's own map paints this; the slider has nothing to say.
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(label).color(pal().text_2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let text = match (on, decal) {
                            (true, true) => "From the decal",
                            (true, false) => "From the texture",
                            // Short, so it fits beside the label on a narrow panel.
                            (false, _) => "Off",
                        };
                        let r = ui.label(egui::RichText::new(text).color(pal().text_3));
                        if !on {
                            r.on_hover_text(tip);
                        }
                    });
                });
                continue;
            }
            ui.add_enabled_ui(on, |ui| {
                let r = labelled_slider(ui, label, value, default, 0.0..=1.0, w, |v| format!("{v:.2}"));
                r.on_disabled_hover_text(tip);
            });
        }
        // Glow: light of the paint's own colour, for lamps, screens, lava and runes.
        // Alpha: how solid the surface stays, for cutting out leaves, fences, holes.
        if !decal {
            let b = &mut self.brush;
            let bd = BrushSettings::default();
            ui.add_enabled_ui(b.paint_glow, |ui| {
                labelled_slider(ui, "Glow", &mut b.glow, bd.glow, 0.0..=1.0, w, |v| format!("{v:.2}"))
                    .on_hover_text("How brightly the paint gives off light of its own colour")
                    .on_disabled_hover_text("Turn on Glow under Effects in the brush bar to paint it");
            });
            ui.add_enabled_ui(b.paint_alpha, |ui| {
                labelled_slider(ui, "Alpha", &mut b.alpha, bd.alpha, 0.0..=1.0, w, |v| match v {
                    v if v < 0.5 => format!("{v:.2} cut away"),
                    v => format!("{v:.2} solid"),
                })
                .on_hover_text("How solid the paint leaves the surface: below a half it's cut away, for leaves, fences, grilles and holes")
                .on_disabled_hover_text("Turn on Alpha under Effects in the brush bar to paint it");
            });
            ui.add_enabled_ui(b.paint_coat, |ui| {
                labelled_slider(ui, "Coat", &mut b.coat, bd.coat, 0.0..=1.0, w, |v| format!("{v:.2}"))
                    .on_hover_text("How much glossy varnish lies over the surface: car paint, lacquered wood, wet plastic")
                    .on_disabled_hover_text("Turn on Coat under Effects in the brush bar to paint it");
            });
            ui.add_enabled_ui(b.paint_sheen, |ui| {
                labelled_slider(ui, "Sheen", &mut b.sheen, bd.sheen, 0.0..=1.0, w, |v| format!("{v:.2}"))
                    .on_hover_text("The soft light along the edges of cloth and velvet")
                    .on_disabled_hover_text("Turn on Sheen under Effects in the brush bar to paint it");
            });
            ui.add_enabled_ui(b.paint_subsurface, |ui| {
                labelled_slider(ui, "Subsurface", &mut b.subsurface, bd.subsurface, 0.0..=1.0, w, |v| format!("{v:.2}"))
                    .on_hover_text("Light passing into the surface and out softened and warmed: skin, wax, leaves, marble")
                    .on_disabled_hover_text("Turn on Subsurface under Effects in the brush bar to paint it");
            });
            ui.add_enabled_ui(b.paint_aniso, |ui| {
                labelled_slider(ui, "Anisotropy", &mut b.aniso, bd.aniso, 0.0..=1.0, w, |v| format!("{v:.2}"))
                    .on_hover_text("Highlights stretched across a grain that runs the way you stroke: brushed metal, hair, satin. Needs some roughness to show.")
                    .on_disabled_hover_text("Turn on Anisotropy under Effects in the brush bar to paint it");
            });
            ui.add_enabled_ui(b.paint_transmission, |ui| {
                labelled_slider(ui, "Transmission", &mut b.transmission, bd.transmission, 0.0..=1.0, w, |v| match v {
                    v if v < 0.05 => "0.00 opaque".to_owned(),
                    v if v > 0.95 => format!("{v:.2} clear"),
                    v => format!("{v:.2}"),
                })
                .on_hover_text("How much light gets through: glass, water, ice and frosted plastic. The colour you paint is the tint, and Rough makes it frosted or murky.")
                .on_disabled_hover_text("Turn on Transmission under Effects in the brush bar to paint it");
            });
        }
}
}
