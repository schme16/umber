//! Custom-painted Graphite widgets. Every hit target is at least 30 px tall at 100 %
//! and grows with the UI scale, so pen use stays comfortable on small displays.

use egui::{Align2, Color32, CornerRadius, Response, Sense, Stroke, Ui, Vec2};

use crate::theme::{self, *};

/// Square icon button. `selected` fills it with the accent.
pub fn icon_button(ui: &mut Ui, icon: char, selected: bool, size: f32, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter_at(rect.expand(1.0));
    let (bg, fg) = if selected {
        (pal().accent, pal().on_accent)
    } else if response.hovered() {
        (pal().raised, pal().text)
    } else {
        (Color32::TRANSPARENT, pal().icon)
    };
    painter.rect_filled(rect, CornerRadius::same(10), bg);
    painter.text(rect.center(), Align2::CENTER_CENTER, icon, theme::icon_font(size * 0.46), fg);
    response.on_hover_text(tooltip)
}

/// Plain icon button that greys out when `enabled` is false (and then ignores clicks).
pub fn icon_action(ui: &mut Ui, icon: char, enabled: bool, size: f32, tooltip: &str) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), sense);
    let painter = ui.painter_at(rect.expand(1.0));
    let fg = if !enabled {
        pal().icon_off
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(10), pal().raised);
        pal().text
    } else {
        pal().icon
    };
    painter.text(rect.center(), Align2::CENTER_CENTER, icon, theme::icon_font(size * 0.46), fg);
    response.on_hover_text(tooltip)
}

/// The small turn-back arrow beside a value moved off its default: tapped, it goes back. It
/// keeps its room while hidden, so nothing shifts when it appears.
pub fn reset_dot(ui: &mut Ui, moved: bool, tooltip: &str) -> bool {
    const SIZE: f32 = 24.0;
    if !moved {
        ui.allocate_exact_size(Vec2::splat(SIZE), Sense::hover());
        return false;
    }
    icon_action(ui, crate::icons::RESET, true, SIZE, tooltip).clicked()
}

/// "Reset" for a whole popover or section, beside its close button: greyed out while
/// everything in it is already as Umber starts.
pub fn reset_all(ui: &mut Ui, moved: bool, what: &str) -> bool {
    let tip = if moved { format!("Reset {what}: every setting here back to how Umber starts") } else { "Everything here is as Umber starts".to_owned() };
    icon_action(ui, crate::icons::RESET, moved, 28.0, &tip).clicked()
}

/// Segmented control: one choice out of a few, shown side by side.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], height: f32) -> bool {
    segmented_to(ui, value, options, height, None)
}

/// [`segmented`] stretched across the width left in `ui`, the spare room shared out evenly.
pub fn segmented_fill<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], height: f32) -> bool {
    let width = ui.available_width();
    segmented_to(ui, value, options, height, Some(width))
}

fn segmented_to<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], height: f32, fill: Option<f32>) -> bool {
    let font = theme::medium(13.0);
    let chrome = 6.0 + 2.0 * (options.len() as f32 - 1.0);
    let text: Vec<f32> = options
        .iter()
        .map(|(_, label)| ui.ctx().fonts_mut(|f| f.layout_no_wrap(label.to_string(), font.clone(), pal().text).size().x))
        .collect();
    let pad = match fill {
        // Never tighter than 6 a side, even if that overflows.
        Some(width) => ((width - chrome - text.iter().sum::<f32>()) / (2.0 * options.len() as f32)).max(6.0),
        None => 14.0,
    };
    let widths: Vec<f32> = text.iter().map(|t| t + pad * 2.0).collect();
    let total = widths.iter().sum::<f32>() + chrome;
    let (outer, _) = ui.allocate_exact_size(egui::vec2(total, height), Sense::hover());
    let painter = ui.painter_at(outer.expand(1.0));
    painter.rect(outer, CornerRadius::same(10), pal().seg_bg, Stroke::new(1.0, pal().topbar_line), egui::StrokeKind::Inside);

    let mut changed = false;
    let mut x = outer.left() + 3.0;
    for ((opt, label), w) in options.iter().zip(widths) {
        let r = egui::Rect::from_min_size(egui::pos2(x, outer.top() + 3.0), egui::vec2(w, height - 6.0));
        let resp = ui.interact(r, ui.scope_id().with(("seg", label)), Sense::click());
        let on = *value == *opt;
        if on {
            painter.rect_filled(r, CornerRadius::same(7), pal().seg_on);
        } else if resp.hovered() {
            painter.rect_filled(r, CornerRadius::same(7), pal().hover);
        }
        let color = if on { pal().seg_text_on } else { pal().seg_text };
        painter.text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), color);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *label));
        if resp.clicked() && !on {
            *value = *opt;
            changed = true;
            // This frame already drew the old choice; draw the new one without waiting for input.
            ui.ctx().request_repaint();
        }
        x += w + 2.0;
    }
    changed
}

/// Toggle chip: small pill that is either on (amber tint) or off (outlined).
pub fn chip(ui: &mut Ui, label: &str, on: &mut bool) -> Response {
    let font = theme::medium(12.0);
    let text_w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), pal().text).size().x);
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(text_w + 20.0, 28.0), Sense::click());
    let painter = ui.painter_at(rect.expand(1.0));
    let (bg, line, fg) = if *on {
        (pal().accent_soft_bg, pal().accent_soft_line, pal().accent_soft_text)
    } else if response.hovered() {
        (pal().raised, pal().track, pal().text)
    } else {
        (Color32::TRANSPARENT, pal().track, pal().text_2)
    };
    painter.rect(rect, CornerRadius::same(8), bg, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// Width [`button`] will take for `label`, for centring rows of buttons.
pub fn button_width(ctx: &egui::Context, label: &str) -> f32 {
    ctx.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), theme::semibold(13.0), pal().text).size().x) + 32.0
}

/// Plain push button. `primary` uses the accent fill.
pub fn button(ui: &mut Ui, label: &str, primary: bool, height: f32) -> Response {
    let width = button_width(ui.ctx(), label);
    button_sized(ui, label, primary, width, height)
}

/// A push button as wide as the space it's in, for the one action a panel exists for.
pub fn button_full(ui: &mut Ui, label: &str, primary: bool, height: f32) -> Response {
    let width = ui.available_width();
    button_sized(ui, label, primary, width, height)
}

pub fn button_sized(ui: &mut Ui, label: &str, primary: bool, width: f32, height: f32) -> Response {
    let font = theme::semibold(13.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let painter = ui.painter_at(rect.expand(1.0));
    let (bg, fg) = match (primary, response.hovered()) {
        (true, false) => (pal().accent, pal().on_accent),
        (true, true) => (pal().accent_hover, pal().on_accent),
        (false, false) => (pal().raised, pal().text),
        (false, true) => (pal().seg_on, pal().text),
    };
    painter.rect_filled(rect, CornerRadius::same(9), bg);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    response
}

/// Small uppercase section label.
pub fn caps_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).font(theme::medium(11.0)).color(pal().text_3).extra_letter_spacing(0.6));
}

/// Horizontal track slider with a round knob. Drag anywhere on the track.
pub fn track_slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, 24.0), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    if let Some(pos) = response.interact_pointer_pos() {
        if response.dragged() || response.clicked() {
            let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let new = lo + t * (hi - lo);
            if new != *value {
                *value = new;
                response.mark_changed();
            }
        }
    }
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let painter = ui.painter_at(rect.expand(8.0));
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 4.0));
    painter.rect_filled(track, CornerRadius::same(2), pal().track);
    let mut filled = track;
    filled.set_right(track.left() + track.width() * t);
    painter.rect_filled(filled, CornerRadius::same(2), pal().accent);
    let knob = egui::pos2(track.left() + track.width() * t, track.center().y);
    let r = if response.hovered() || response.dragged() { 9.0 } else { 8.0 };
    painter.circle_filled(knob + egui::vec2(0.0, 1.0), r, Color32::from_black_alpha(90));
    painter.circle_filled(knob, r, pal().text);
    response
}

/// Brush size in whole pixels, `lo..=hi`: the track is logarithmic, so small sizes get as much
/// of it as big ones (1 to 10 px is a third of it), and the number beside it drags a pixel at a
/// time (four points of pen travel each) or, tapped, takes a typed size.
pub fn size_slider(ui: &mut Ui, value: &mut f32, lo: f32, hi: f32, width: f32) -> Response {
    let (llo, lhi) = (lo.ln(), hi.ln());
    let mut t = ((value.max(lo).ln() - llo) / (lhi - llo)).clamp(0.0, 1.0);
    let mut response = track_slider(ui, &mut t, 0.0..=1.0, width);
    if response.changed() {
        *value = (llo + t * (lhi - llo)).exp().round().clamp(lo, hi);
    }
    // The number: drag for a pixel at a time, tap to type one.
    let id = response.id.with("size value");
    let editing = ui.data(|d| d.get_temp::<String>(id));
    match editing {
        Some(mut text) => {
            let edit = ui.add_sized(
                [44.0, 22.0],
                egui::TextEdit::singleline(&mut text).font(theme::mono(12.0)).align(egui::Align2::CENTER_CENTER).margin(egui::Margin::symmetric(2, 2)),
            );
            if !edit.has_focus() && !edit.lost_focus() {
                edit.request_focus();
            }
            if edit.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id));
                let enter = ui.input(|i| !i.key_pressed(egui::Key::Escape));
                if let Some(n) = text.trim().trim_end_matches("px").trim().parse::<f32>().ok().filter(|n| n.is_finite() && enter) {
                    *value = n.round().clamp(lo, hi);
                    response.mark_changed();
                }
            } else {
                ui.data_mut(|d| d.insert_temp(id, text));
            }
        }
        None => {
            let (rect, num) = ui.allocate_exact_size(egui::vec2(44.0, 22.0), Sense::click_and_drag());
            let mut acc = ui.data(|d| d.get_temp::<f32>(id.with("drag"))).unwrap_or(0.0);
            if num.drag_started() {
                acc = 0.0;
            }
            if num.dragged() {
                acc += num.drag_delta().x / 4.0;
                let step = acc.trunc();
                if step != 0.0 {
                    acc -= step;
                    let new = (*value + step).round().clamp(lo, hi);
                    if new != *value {
                        *value = new;
                        response.mark_changed();
                    }
                }
                ui.data_mut(|d| d.insert_temp(id.with("drag"), acc));
            }
            if num.hovered() || num.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                ui.painter().rect(rect, CornerRadius::same(5), pal().raised, Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
            }
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, format!("{:.0}px", value), theme::mono(12.0), pal().text);
            if num.clicked() {
                ui.data_mut(|d| d.insert_temp(id, format!("{:.0}", value)));
            }
            num.on_hover_text("Drag for a pixel at a time, or tap to type a size");
        }
    }
    response
}

/// Thin vertical divider for toolbars.
pub fn vdivider(ui: &mut Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, height), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, pal().panel_line);
}

/// Width `segmented` will take for these labels, so callers can centre it.
pub fn segmented_width(ctx: &egui::Context, labels: &[&str]) -> f32 {
    let font = theme::medium(13.0);
    let text: f32 =
        labels.iter().map(|l| ctx.fonts_mut(|f| f.layout_no_wrap(l.to_string(), font.clone(), pal().text).size().x)).sum();
    text + 28.0 * labels.len() as f32 + 6.0 + 2.0 * (labels.len() as f32 - 1.0)
}

/// Pressure curve graph: pen pressure across, brush strength up. `live` puts a dot on the
/// curve at the pen's current pressure. Clickable, so it can open the curve settings.
pub fn pressure_curve(ui: &mut Ui, size: egui::Vec2, curve: &crate::pen::PressureCurve, live: Option<f32>) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter_at(rect.expand(2.0));
    let bg = if response.hovered() { pal().seg_on } else { pal().raised };
    painter.rect(rect, CornerRadius::same(6), bg, Stroke::new(1.0, pal().track), egui::StrokeKind::Inside);
    let inner = rect.shrink((size.y * 0.16).max(4.0));
    let at = |p: f32| egui::pos2(inner.left() + inner.width() * p, inner.bottom() - inner.height() * curve.apply(p));
    painter.line_segment([inner.left_bottom(), inner.right_top()], Stroke::new(1.0, pal().track));
    let points: Vec<_> = (0..=32).map(|i| at(i as f32 / 32.0)).collect();
    painter.add(egui::Shape::line(points, Stroke::new(if size.y > 40.0 { 2.0 } else { 1.5 }, pal().accent)));
    if let Some(p) = live {
        painter.circle_filled(at(p), if size.y > 40.0 { 5.0 } else { 3.0 }, pal().text);
    }
    response
}

/// True once per tap, on the press rather than the release: a pen tap often slides more than
/// egui allows for a click, and this still lands. The release that ends the tap doesn't count
/// again, so toggles (like swapping colours) don't undo themselves; keyboard activation does.
pub fn tapped(response: &Response) -> bool {
    let pressed = response.is_pointer_button_down_on() && response.ctx.input(|i| i.pointer.primary_pressed());
    let tapped = pressed || (response.clicked() && !response.ctx.input(|i| i.pointer.any_released()));
    if tapped {
        // What was tapped changes after this frame drew it, so draw another.
        response.ctx.request_repaint();
    }
    tapped
}

/// Umber's colour picker: a saturation/brightness square, a hue bar and a hex field. Every
/// part has a fixed size and the handles stay inside the space they're given, so the panel
/// never changes size as the colour changes. Returns true when the colour changed.
pub fn colour_picker(ui: &mut Ui, colour: &mut Color32, width: f32) -> bool {
    use egui::ecolor::HsvaGamma;
    let id = egui::Id::unique("umber colour picker");
    // Hue and saturation are remembered across frames: black or grey alone would lose them.
    let remembered = ui.data(|d| d.get_temp::<(Color32, [f32; 3])>(id));
    let mut hsv = match remembered {
        Some((c, hsv)) if c == *colour => hsv,
        _ => {
            let h = HsvaGamma::from(*colour);
            [h.h, h.s, h.v]
        }
    };
    let before = hsv;
    let to_colour = |h: f32, s: f32, v: f32| Color32::from(HsvaGamma { h, s, v, a: 1.0 });
    let handle = 8.0;

    // Saturation across, brightness up. Room for the handle above and below.
    let square_h = (width * 0.62).round();
    let (outer, resp) = ui.allocate_exact_size(egui::vec2(width, square_h + handle * 2.0), Sense::click_and_drag());
    let square = outer.shrink2(egui::vec2(0.0, handle));
    if let Some(p) = resp.interact_pointer_pos() {
        hsv[1] = ((p.x - square.left()) / square.width()).clamp(0.0, 1.0);
        hsv[2] = ((square.bottom() - p.y) / square.height()).clamp(0.0, 1.0);
    }
    let n = 16;
    let mut mesh = egui::Mesh::default();
    for j in 0..=n {
        for i in 0..=n {
            let (s, v) = (i as f32 / n as f32, 1.0 - j as f32 / n as f32);
            let pos = egui::pos2(square.left() + square.width() * s, square.top() + square.height() * (1.0 - v));
            mesh.colored_vertex(pos, to_colour(hsv[0], s, v));
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            mesh.add_triangle(a, a + 1, a + n + 2);
            mesh.add_triangle(a, a + n + 2, a + n + 1);
        }
    }
    let p = ui.painter();
    p.add(mesh);
    p.rect_stroke(square, CornerRadius::ZERO, Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Outside);
    let at = egui::pos2(square.left() + square.width() * hsv[1], square.bottom() - square.height() * hsv[2]);
    let picked = to_colour(hsv[0], hsv[1], hsv[2]);
    p.circle(at, handle - 1.5, picked, Stroke::new(2.0, Color32::WHITE));
    p.circle_stroke(at, handle, Stroke::new(1.0, Color32::from_black_alpha(160)));

    ui.add_space(4.0);
    let bar_h = 16.0;
    let (outer, resp) = ui.allocate_exact_size(egui::vec2(width, bar_h + 6.0), Sense::click_and_drag());
    let bar = outer.shrink2(egui::vec2(0.0, 3.0));
    if let Some(p) = resp.interact_pointer_pos() {
        hsv[0] = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
    }
    let mut mesh = egui::Mesh::default();
    let steps = 36;
    for i in 0..=steps {
        let h = i as f32 / steps as f32;
        let x = bar.left() + bar.width() * h;
        let c = to_colour(h, 1.0, 1.0);
        mesh.colored_vertex(egui::pos2(x, bar.top()), c);
        mesh.colored_vertex(egui::pos2(x, bar.bottom()), c);
        if i > 0 {
            let a = (i * 2) as u32;
            mesh.add_triangle(a - 2, a - 1, a + 1);
            mesh.add_triangle(a - 2, a + 1, a);
        }
    }
    let p = ui.painter();
    p.add(mesh);
    let x = bar.left() + bar.width() * hsv[0];
    let marker = egui::Rect::from_center_size(egui::pos2(x, bar.center().y), egui::vec2(6.0, bar_h + 6.0));
    p.rect(marker, CornerRadius::same(3), to_colour(hsv[0], 1.0, 1.0), Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Inside);

    // The colour and its hex value, both fixed width.
    ui.add_space(6.0);
    let mut changed = hsv != before;
    if changed {
        *colour = to_colour(hsv[0], hsv[1], hsv[2]);
    }
    ui.horizontal(|ui| {
        let (swatch, _) = ui.allocate_exact_size(egui::vec2(32.0, 28.0), Sense::hover());
        ui.painter().rect(swatch, CornerRadius::same(6), *colour, Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
        let hex_id = id.with("hex");
        let mut text = ui.data(|d| d.get_temp::<String>(hex_id)).unwrap_or_default();
        let shown = format!("#{:02X}{:02X}{:02X}", colour.r(), colour.g(), colour.b());
        if !ui.memory(|m| m.has_focus(hex_id)) {
            text = shown;
        }
        let edit = egui::TextEdit::singleline(&mut text).id(hex_id).font(theme::mono(13.0)).desired_width(width - 32.0 - 8.0).char_limit(7);
        let r = ui.add(edit);
        if r.changed() {
            let hex = text.trim_start_matches('#');
            if let (6, Ok(v)) = (hex.len(), u32::from_str_radix(hex, 16)) {
                *colour = Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
                let h = HsvaGamma::from(*colour);
                hsv = [h.h, h.s, h.v];
                changed = true;
            }
        }
        ui.data_mut(|d| d.insert_temp(hex_id, text));
    });
    ui.data_mut(|d| d.insert_temp(id, (*colour, hsv)));
    if changed {
        ui.ctx().request_repaint();
    }
    changed
}

/// A colour swatch that opens [`colour_picker`] beside it. Returns true when the colour changed.
pub fn colour_button(ui: &mut Ui, colour: &mut Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(48.0, 30.0), Sense::click());
    let line = if resp.hovered() { pal().text_3 } else { pal().panel_line };
    ui.painter().rect(rect, CornerRadius::same(8), *colour, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let mut changed = false;
    egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(theme::panel_frame().inner_margin(egui::Margin::same(12)))
        .show(|ui| {
            ui.set_width(220.0);
            changed = colour_picker(ui, colour, 220.0);
        });
    changed
}
