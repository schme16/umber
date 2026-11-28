//! The two colour dots (front and back) can each hold a material as well as a colour. The
//! front dot is the brush as it is; the back dot keeps its colour and, if it has one, its
//! material (the texture and the settings it was set to) until the dots are swapped, when each
//! takes the other's, so a material stays with the dot it was put in. The Brush paints popup
//! edits the front dot in three tabs: Colour, Texture, and Material, where the material's
//! quick adjustments are: how its texture lies (scale, turn, breaking up repeats) and how much
//! of each channel it paints (roughness, metalness, height, glow, alpha and the effects).

use super::*;
use crate::renderer::BallMaps;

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
        // The material as the brush will paint it, beside its name and the way back to its defaults.
        let ball = if self.tool == Tool::Decal { None } else { Some(self.ball_texture(ui)) };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if let Some(ball) = ball {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(BALL_POINTS), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(10), pal().seg_bg);
                // The flat picture until the ball can be drawn (a material still being made).
                match (ball, &self.brush_texture) {
                    (Some(tex), _) => egui::Image::new((tex.id(), rect.size())).paint_at(ui, rect),
                    (None, Some((_, thumb, _))) if textured => egui::Image::new((thumb.id(), rect.size())).corner_radius(10).paint_at(ui, rect),
                    _ => {}
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.add(egui::Label::new(egui::RichText::new(name).color(pal().text_2)).wrap());
                let c = commands::get(Cmd::ResetMaterial);
                if textured && widgets::button_sized(ui, "Reset to defaults", false, ui.available_width(), 26.0).on_hover_text(c.about).clicked() {
                    self.run(Cmd::ResetMaterial);
                }
            });
        });
        ui.add_space(6.0);
        // The sliders scroll in what room the window leaves, so the ball and the way back to
        // the defaults stay in sight and a short window still reaches the last slider.
        // (A popup sizes itself from its last frame, so the room is asked for, not found.)
        let room = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 28.0).max(200.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), room), |ui| {
            egui::ScrollArea::vertical().id_salt("material tab").max_height(room).auto_shrink([false, true]).show(ui, |ui| self.material_sliders(ui, w, textured));
        });
    }

    /// The Material tab's sliders.
    fn material_sliders(&mut self, ui: &mut egui::Ui, w: f32, textured: bool) {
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

// ---------------------------------------------------------------- the Material tab's ball

/// How big the Material tab's ball is, across, in points: big enough to judge a material by.
const BALL_POINTS: f32 = 96.0;
/// While a slider is held, the ball is drawn again at most this often, in seconds.
const BALL_EVERY: f64 = 0.1;
/// The least a ball shows of itself when Alpha cuts it away, so there is something to see.
const BALL_GHOST: f32 = 0.12;

/// Everything the Material tab's ball depends on, so it's drawn again only when one of these
/// changes. A channel that isn't turned on has `None`: its slider does nothing, and the ball
/// shows the material as the shelf does.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct BallKey {
    /// What it wears; `None` for plain colour, which is `colour` (as sRGB bytes) instead.
    source: Option<Source>,
    colour: [u8; 3],
    /// Scale, turn in degrees and break up repeats: how the texture lies.
    scale: f32,
    turn: f32,
    break_up: bool,
    rough: Option<f32>,
    metal: Option<f32>,
    height: Option<f32>,
    glow: Option<f32>,
    alpha: Option<f32>,
    coat: Option<f32>,
    sheen: Option<f32>,
    subsurface: Option<f32>,
    aniso: Option<f32>,
    transmission: Option<f32>,
    /// The light it's drawn under, and the model it may take its picture from.
    light: String,
    generation: u64,
}

impl BallKey {
    /// What the ball for the brush `b` depends on. `plain` is the colour it paints when it has
    /// no texture.
    pub(super) fn of(b: &BrushSettings, plain: Color32, light: String, generation: u64) -> Self {
        let source = b.texture.clone().filter(|_| b.use_texture);
        let textured = source.is_some();
        let [r, g, bl, _] = plain.to_srgba_unmultiplied();
        Self {
            colour: if textured { [0; 3] } else { [r, g, bl] },
            scale: if textured { b.texture_scale } else { 1.0 },
            turn: if textured { b.texture_turn } else { 0.0 },
            break_up: textured && b.texture_break_up,
            source,
            rough: b.paint_rough.then_some(b.rough),
            metal: b.paint_metal.then_some(b.metal),
            height: b.paint_height.then_some(b.height),
            glow: b.paint_glow.then_some(b.glow),
            alpha: b.paint_alpha.then_some(b.alpha),
            coat: b.paint_coat.then_some(b.coat),
            sheen: b.paint_sheen.then_some(b.sheen),
            subsurface: b.paint_subsurface.then_some(b.subsurface),
            aniso: b.paint_aniso.then_some(b.aniso),
            transmission: b.paint_transmission.then_some(b.transmission),
            light,
            generation,
        }
    }

    /// How much of the ball shows: all of it, less as Alpha cuts the surface away.
    fn solid(&self) -> f32 {
        self.alpha.map_or(1.0, |a| a.clamp(BALL_GHOST, 1.0))
    }
}

/// A material's maps at 256, which each look of its ball is resampled from.
pub(super) struct BallBase {
    source: Source,
    generation: u64,
    colour: Vec<u8>,
    surface: Vec<u8>,
    fx: Option<Vec<u8>>,
    rough_map: bool,
    metal_map: bool,
    /// Whether the surface's alpha holds a transmission map.
    see_map: bool,
    /// Which of glow, sheen and subsurface the effects map carries.
    fx_maps: [bool; 3],
}

impl BallBase {
    fn new(source: Source, generation: u64, px: &brush_texture::Pixels) -> Self {
        let small = |img: &mesh::Image| brush_texture::shrink(&img.rgba, img.width, img.height, BALL_MAPS, BALL_MAPS);
        let [glow, sheen, subsurface, _] = px.maps_of_effects();
        Self {
            source,
            generation,
            colour: small(&px.colour),
            surface: small(&px.height),
            fx: px.effects.as_ref().map(small),
            rough_map: px.rough_map,
            metal_map: px.metal_map,
            see_map: px.has_transmission(),
            fx_maps: [glow, sheen, subsurface],
        }
    }
}

/// The size of the maps a finished ball is made from, as the shelf's are.
const BALL_MAPS: u32 = 256;

/// The ball on the Material tab and what it was last drawn for.
#[derive(Default)]
pub(super) struct BallPreview {
    base: Option<BallBase>,
    shown: Option<Shown>,
}

struct Shown {
    key: BallKey,
    /// Drawn small and quickly, while a slider was held.
    draft: bool,
    at: f64,
    tex: egui::TextureHandle,
}

/// The maps for the ball of `key`, `n` texels square: `base` laid as the brush lays it (its
/// scale, turn and break up repeats) with the channels the brush paints set to the sliders, or
/// a plain colour where there is no `base`.
pub(super) fn ball_maps(key: &BallKey, base: Option<&BallBase>, n: u32) -> BallMaps {
    let nn = n as usize;
    let mut colour = Vec::with_capacity(nn * nn * 4);
    let mut surface = Vec::with_capacity(nn * nn * 4);
    let mut fx = Vec::with_capacity(nn * nn * 4);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let (sin, cos) = key.turn.to_radians().sin_cos();
    let scale = key.scale.max(1e-3);
    for y in 0..nn {
        for x in 0..nn {
            // The sphere has the texture twice round it, so its texels are square at the equator.
            let c = [2.0 * (x as f32 + 0.5) / nn as f32 / scale, (y as f32 + 0.5) / nn as f32 / scale];
            let ink = match base {
                Some(b) if key.break_up => ink_broken(b, c, [cos, sin]),
                Some(b) => ink_one(b, c, [cos, sin]),
                None => Ink { colour: [key.colour[0] as f32, key.colour[1] as f32, key.colour[2] as f32, 255.0], surface: [128.0, 128.0, 0.0, 255.0], fx: [0.0; 4] },
            };
            let (map_rough, map_metal, map_see, [glow_map, sheen_map, sss_map]) = match base {
                Some(b) => (b.rough_map, b.metal_map, b.see_map, b.fx_maps),
                None => (false, false, false, [false; 3]),
            };
            let has_fx = base.is_some_and(|b| b.fx.is_some());
            let s = ink.surface;
            // The height the brush paints: the texture's bumps scaled by how far the slider is
            // from flat; the texture's own where Height isn't painted.
            let height = match key.height {
                Some(h) if base.is_some() => (0.5 + (s[0] / 255.0 - 0.5) * (h - 0.5) * 2.0).clamp(0.0, 1.0),
                _ => s[0] / 255.0,
            };
            let rough = if map_rough { s[1] / 255.0 } else { key.rough.unwrap_or(0.5) };
            let metal = if map_metal { s[2] / 255.0 } else { key.metal.unwrap_or(0.0) };
            let solid = if map_see { s[3] / 255.0 } else { 1.0 - key.transmission.unwrap_or(0.0) };
            // Each effect: the slider, scaled by the texture's own map of it where it has one;
            // the texture's map alone where the slider isn't painted.
            let effect = |slider: Option<f32>, mapped: bool, at: usize| match slider {
                Some(v) => v * if mapped { ink.fx[at] / 255.0 } else { 1.0 },
                None if has_fx => ink.fx[at] / 255.0,
                None => 0.0,
            };
            colour.extend_from_slice(&[byte(ink.colour[0] / 255.0), byte(ink.colour[1] / 255.0), byte(ink.colour[2] / 255.0), byte(ink.colour[3] / 255.0)]);
            surface.extend_from_slice(&[byte(height), byte(rough), byte(metal), byte(solid)]);
            fx.extend_from_slice(&[byte(effect(key.glow, glow_map, 0)), byte(effect(key.sheen, sheen_map, 1)), byte(effect(key.subsurface, sss_map, 2)), 0]);
        }
    }
    BallMaps::build(n, &colour, &surface, Some(&fx), true, true, key.coat.unwrap_or(0.0), key.aniso.unwrap_or(0.0))
}

/// One look-up's worth of a material, in bytes as floats: colour, then surface (height,
/// roughness, metalness, how solid), then effects (glow, sheen, subsurface).
struct Ink {
    colour: [f32; 4],
    surface: [f32; 4],
    fx: [f32; 4],
}

/// A texel of `img` (`BALL_MAPS` square, wrapping) at `at`, in repeats, taken between its four
/// nearest.
fn bilinear(img: &[u8], at: [f32; 2]) -> [f32; 4] {
    let n = BALL_MAPS as usize;
    let (fx, fy) = (at[0] * n as f32 - 0.5, at[1] * n as f32 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let wrap = |v: f32| (v as i64).rem_euclid(n as i64) as usize;
    let (xa, xb, ya, yb) = (wrap(x0), wrap(x0 + 1.0), wrap(y0), wrap(y0 + 1.0));
    let p = |x: usize, y: usize| &img[(y * n + x) * 4..(y * n + x) * 4 + 4];
    let (a, b, c, d) = (p(xa, ya), p(xb, ya), p(xa, yb), p(xb, yb));
    std::array::from_fn(|k| (a[k] as f32 * (1.0 - tx) + b[k] as f32 * tx) * (1.0 - ty) + (c[k] as f32 * (1.0 - tx) + d[k] as f32 * tx) * ty)
}

/// `base` at `c`, in repeats, turned by `[sin, cos]` as the brush turns it.
fn ink_one(base: &BallBase, c: [f32; 2], [sin, cos]: [f32; 2]) -> Ink {
    let at = [c[0] * cos - c[1] * sin, c[0] * sin + c[1] * cos];
    Ink {
        colour: bilinear(&base.colour, at),
        surface: bilinear(&base.surface, at),
        fx: base.fx.as_deref().map_or([0.0; 4], |f| bilinear(f, at)),
    }
}

/// Two numbers in 0..1 for a corner of the hexagons' grid (the brush's own hash).
fn hash22(p: [f32; 2]) -> [f32; 2] {
    let (x, y) = ((p[0] as i32 + 4096) as u32, (p[1] as i32 + 4096) as u32);
    let mut h = x.wrapping_mul(1664525).wrapping_add(y.wrapping_mul(1013904223));
    h = (h ^ (h >> 16)).wrapping_mul(2246822519);
    h = (h ^ (h >> 13)).wrapping_mul(3266489917);
    h ^= h >> 16;
    [(h & 0xffff) as f32 / 65536.0, (h >> 16) as f32 / 65536.0]
}

/// [`ink_one`] with the repeats broken up as the brush breaks them: laid in hexagons that each
/// take the texture from a different place, neighbours blending where they meet with the
/// higher and lighter one winning (the same as the brush's, in its shader).
fn ink_broken(base: &BallBase, c: [f32; 2], turn: [f32; 2]) -> Ink {
    let g = [c[0] * 2.0, c[1] * 2.0];
    let skewed = [g[0] - 0.577_350_27 * g[1], 1.154_700_5 * g[1]];
    let b = [skewed[0].floor(), skewed[1].floor()];
    let f = [skewed[0] - b[0], skewed[1] - b[1]];
    let z = 1.0 - f[0] - f[1];
    let (w, v): ([f32; 3], [[f32; 2]; 3]) = if z > 0.0 {
        ([z, f[1], f[0]], [b, [b[0], b[1] + 1.0], [b[0] + 1.0, b[1]]])
    } else {
        ([-z, 1.0 - f[1], 1.0 - f[0]], [[b[0] + 1.0, b[1] + 1.0], [b[0] + 1.0, b[1]], [b[0], b[1] + 1.0]])
    };
    let inks: [Ink; 3] = std::array::from_fn(|i| {
        let h = hash22(v[i]);
        ink_one(base, [c[0] + h[0], c[1] + h[1]], turn)
    });
    let lum = |k: &Ink| (k.surface[0] + 255.0 * (0.2126 * k.colour[0] + 0.7152 * k.colour[1] + 0.0722 * k.colour[2]) / 255.0) / 255.0 * 0.5;
    let mut k3: [f32; 3] = std::array::from_fn(|i| {
        let m = lum(&inks[i]);
        w[i].powi(6) * (1.0 + (m * 2.0 + 0.05 - 1.0) * 0.75)
    });
    let sum = (k3[0] + k3[1] + k3[2]).max(1e-6);
    k3.iter_mut().for_each(|k| *k /= sum);
    let mix = |pick: fn(&Ink) -> [f32; 4]| -> [f32; 4] { std::array::from_fn(|k| (0..3).map(|i| pick(&inks[i])[k] * k3[i]).sum()) };
    Ink { colour: mix(|k| k.colour), surface: mix(|k| k.surface), fx: mix(|k| k.fx) }
}

impl UmberApp {
    /// What the ball for the brush as it is now depends on.
    pub(super) fn ball_key(&mut self) -> BallKey {
        let light = self.lighting();
        let light = format!("{:?} {} {} {} {:?} {:?}", light.preset, light.yaw, light.exposure, light.env, self.env_path, light.tonemap);
        BallKey::of(&self.brush, self.primary, light, self.mesh_generation)
    }

    /// The maps the ball is made from, for `source`: made the first time it's wanted. `false`
    /// while they are still being drawn (the ball shows the flat swatch until they are).
    fn ball_base(&mut self, source: &Source) -> bool {
        let generation = self.mesh_generation;
        if self.ball_preview.base.as_ref().is_some_and(|b| &b.source == source && b.generation == generation) {
            return true;
        }
        match self.ball_pixels(source) {
            Some(px) => {
                self.ball_preview.base = Some(BallBase::new(source.clone(), generation, &px));
                true
            }
            None => {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
                false
            }
        }
    }

    /// The Material tab's ball as the brush will paint: drawn the way the shelf draws its
    /// balls, in the same light. While a slider is held it's drawn again at most every
    /// `BALL_EVERY` seconds, small, and once more full size when it's let go.
    fn ball_texture(&mut self, ui: &egui::Ui) -> Option<egui::TextureHandle> {
        let key = self.ball_key();
        let (now, held) = ui.input(|i| (i.time, i.pointer.any_down()));
        let (stale, was_draft) = match &self.ball_preview.shown {
            Some(s) => (s.key != key, s.draft),
            None => (true, false),
        };
        if stale || (was_draft && !held) {
            let waiting = self.ball_preview.shown.as_ref().map_or(0.0, |s| (s.at + BALL_EVERY - now).max(0.0));
            if held && waiting > 0.0 && self.ball_preview.shown.is_some() {
                self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(waiting));
            } else if self.draw_ball(&key, held, now) && held {
                // Still held: look again once the next draw is due.
                self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(BALL_EVERY));
            }
        }
        self.ball_preview.shown.as_ref().map(|s| s.tex.clone())
    }

    /// Draw the ball for `key` now, small if `draft`. Whether it could be: not while the
    /// material's maps are still being drawn.
    pub(super) fn draw_ball(&mut self, key: &BallKey, draft: bool, now: f64) -> bool {
        if let Some(source) = &key.source
            && !self.ball_base(source)
        {
            return false;
        }
        let began = std::time::Instant::now();
        let base = self.ball_preview.base.take().filter(|b| key.source.as_ref() == Some(&b.source));
        let maps = ball_maps(key, base.as_ref(), if draft { BALL_MAPS / 2 } else { BALL_MAPS });
        let made = began.elapsed();
        if let Some(b) = base {
            self.ball_preview.base = Some(b);
        }
        // Twice the points it's shown at, so it's sharp; a draft at half that.
        let full = ((BALL_POINTS * self.ctx.pixels_per_point() * 2.0 / 16.0).round() * 16.0).clamp(96.0, 256.0) as u32;
        let size = if draft { full / 2 } else { full };
        let light = self.lighting();
        let mut img = self.renderer.render_ball(&self.rs, &maps, &light, size);
        // Alpha cuts the surface away: the less solid it is, the fainter the ball.
        let solid = key.solid();
        if solid < 1.0 {
            for p in &mut img.pixels {
                *p = egui::Color32::from_rgba_premultiplied(
                    (p.r() as f32 * solid) as u8,
                    (p.g() as f32 * solid) as u8,
                    (p.b() as f32 * solid) as u8,
                    (p.a() as f32 * solid) as u8,
                );
            }
        }
        log::debug!("material ball: {} at {size} px, maps {:.1} ms, drawn {:.1} ms", if draft { "draft" } else { "full" }, made.as_secs_f64() * 1e3, began.elapsed().as_secs_f64() * 1e3);
        let tex = match self.ball_preview.shown.take() {
            Some(mut s) => {
                s.tex.set(img, egui::TextureOptions::LINEAR);
                s.tex
            }
            None => self.ctx.load_texture("material ball", img, egui::TextureOptions::LINEAR),
        };
        self.ball_preview.shown = Some(Shown { key: key.clone(), draft, at: now, tex });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_of(b: &BrushSettings) -> BallKey {
        BallKey::of(b, Color32::from_rgb(200, 90, 40), "Studio".into(), 0)
    }

    fn textured() -> BrushSettings {
        BrushSettings { use_texture: true, texture: Some(Source::Pattern(brush_texture::Pattern::ALL[0])), ..BrushSettings::default() }
    }

    /// The ball is drawn again when, and only when, something it shows has changed.
    #[test]
    fn the_balls_key_changes_with_the_settings() {
        let b = textured();
        let key = key_of(&b);
        assert_eq!(key, key_of(&textured()), "the same settings are the same key");
        let mut changes: Vec<(&str, BrushSettings)> = Vec::new();
        let mut with = |what: &'static str, f: &dyn Fn(&mut BrushSettings)| {
            let mut c = textured();
            f(&mut c);
            changes.push((what, c));
        };
        with("scale", &|c| c.texture_scale = 2.0);
        with("turn", &|c| c.texture_turn = 30.0);
        with("break up", &|c| c.texture_break_up = !c.texture_break_up);
        with("texture", &|c| c.texture = Some(Source::Pattern(brush_texture::Pattern::ALL[1])));
        with("plain", &|c| c.use_texture = false);
        // A channel counts once it's turned on, and then by its slider.
        with("rough on", &|c| (c.paint_rough, c.rough) = (true, 0.9));
        with("rough", &|c| (c.paint_rough, c.rough) = (true, 0.1));
        with("metal", &|c| (c.paint_metal, c.metal) = (true, 0.7));
        with("height", &|c| (c.paint_height, c.height) = (true, 0.8));
        with("glow", &|c| (c.paint_glow, c.glow) = (true, 0.6));
        with("alpha", &|c| (c.paint_alpha, c.alpha) = (true, 0.3));
        with("coat", &|c| (c.paint_coat, c.coat) = (true, 0.5));
        with("sheen", &|c| (c.paint_sheen, c.sheen) = (true, 0.5));
        with("subsurface", &|c| (c.paint_subsurface, c.subsurface) = (true, 0.5));
        with("aniso", &|c| (c.paint_aniso, c.aniso) = (true, 0.5));
        with("transmission", &|c| (c.paint_transmission, c.transmission) = (true, 0.5));
        for (what, c) in &changes {
            assert_ne!(key_of(c), key, "{what} should change the key");
        }
        // Each one differs from the others too, so none is mistaken for another.
        for (i, (a, ca)) in changes.iter().enumerate() {
            for (b2, cb) in &changes[i + 1..] {
                assert_ne!(key_of(ca), key_of(cb), "{a} and {b2} should be different keys");
            }
        }
        // Sliders for channels that aren't painted show nothing, so they don't redraw it.
        let mut idle = textured();
        idle.glow = 0.9;
        idle.coat = 0.9;
        idle.alpha = 0.1;
        assert_eq!(key_of(&idle), key);
        // A colour only matters while the brush paints plain colour; the light always does.
        assert_eq!(BallKey::of(&b, Color32::BLUE, "Studio".into(), 0), key);
        assert_ne!(BallKey::of(&b, Color32::BLUE, "Outdoor".into(), 0), key);
        let plain = BrushSettings::default();
        assert_ne!(key_of(&plain), BallKey::of(&plain, Color32::BLUE, "Studio".into(), 0));
    }

    /// Plain colour makes a ball of that colour; a texture, turned and scaled, makes one of it.
    #[test]
    fn the_ball_is_the_colour_or_the_texture_laid_as_set() {
        let plain = BrushSettings::default();
        let maps = ball_maps(&key_of(&plain), None, 16);
        assert_eq!(&maps.colour[..4], &[200, 90, 40, 0], "the plain colour, no glow");
        assert!(maps.colour.chunks_exact(4).all(|p| p[..3] == [200, 90, 40]));
        // A map with a dark half and a light half, so laying it differently shows.
        let n = BALL_MAPS as usize;
        let colour: Vec<u8> = (0..n * n).flat_map(|i| if (i % n) < n / 2 { [20, 20, 20, 255] } else { [230, 230, 230, 255] }).collect();
        let surface: Vec<u8> = (0..n * n).flat_map(|_| [128, 128, 0, 255]).collect();
        let base = BallBase { source: Source::Pattern(brush_texture::Pattern::ALL[0]), generation: 0, colour, surface, fx: None, rough_map: false, metal_map: false, see_map: false, fx_maps: [false; 3] };
        let key = |f: &dyn Fn(&mut BrushSettings)| {
            let mut b = textured();
            b.texture_break_up = false;
            f(&mut b);
            key_of(&b)
        };
        let flat = ball_maps(&key(&|_| {}), Some(&base), 32);
        let turned = ball_maps(&key(&|b| b.texture_turn = 90.0), Some(&base), 32);
        let bigger = ball_maps(&key(&|b| b.texture_scale = 4.0), Some(&base), 32);
        let broken = ball_maps(&key(&|b| b.texture_break_up = true), Some(&base), 32);
        assert_ne!(flat.colour, turned.colour, "turning lays it another way");
        assert_ne!(flat.colour, bigger.colour, "scale changes how many repeats");
        assert_ne!(flat.colour, broken.colour, "breaking up changes where it's taken from");
        // Roughness takes the slider when it's painted, and 0.5 when it isn't.
        let rough = ball_maps(&key(&|b| (b.paint_rough, b.rough) = (true, 0.1)), Some(&base), 8);
        let r = |m: &BallMaps| half::f16::from_le_bytes([m.mat[0], m.mat[1]]).to_f32();
        assert!((r(&rough) - 0.1).abs() < 0.01 && (r(&ball_maps(&key(&|_| {}), Some(&base), 8)) - 0.5).abs() < 0.01);
    }
}
