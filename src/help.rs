//! Finding things: the command palette, the shortcut sheet, and tips that show once.
//! All of it reads from [`crate::commands`], so nothing here can name a key that doesn't work.

use std::path::PathBuf;

use egui::{Align, Align2, Color32, CornerRadius, Layout, Margin, Sense, Stroke, Vec2};

use crate::app::Tool;
use crate::commands::{self, Cmd, Group, COMMANDS};
use crate::theme::{self, *};
use crate::widgets;

/// What the palette needs to know about a command right now.
pub struct CmdState {
    /// Why it can't run, if it can't.
    pub reason: Option<String>,
    /// For commands that pick a tool, view or setting: whether it's the current one.
    pub on: Option<bool>,
}

// ---------------------------------------------------------------- palette

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    query: String,
    selected: usize,
    /// Most recent first; this session only.
    recent: Vec<Cmd>,
    /// Scroll the selected row into view on the next frame.
    reveal: bool,
}

impl Palette {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.query.clear();
        self.selected = 0;
    }

    fn rows(&self) -> Vec<(Option<&'static str>, Cmd)> {
        if !self.query.trim().is_empty() {
            return commands::search(&self.query).into_iter().map(|c| (None, c)).collect();
        }
        let mut rows: Vec<(Option<&'static str>, Cmd)> = Vec::new();
        for (i, c) in self.recent.iter().enumerate() {
            rows.push(((i == 0).then_some("Recent"), *c));
        }
        for group in Group::ALL {
            let mut first = true;
            for c in COMMANDS.iter().filter(|c| c.group == group) {
                rows.push((first.then_some(group.name()), c.cmd));
                first = false;
            }
        }
        rows
    }

    /// Draw it if open. Returns a command to run.
    pub fn show(&mut self, ctx: &egui::Context, state: &dyn Fn(Cmd) -> CmdState) -> Option<Cmd> {
        if !self.open {
            return None;
        }
        let rows = self.rows();
        let (up, down, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            )
        });
        if !rows.is_empty() {
            if up {
                self.selected = (self.selected + rows.len() - 1) % rows.len();
                self.reveal = true;
            }
            if down {
                self.selected = (self.selected + 1) % rows.len();
                self.reveal = true;
            }
        }
        self.selected = self.selected.min(rows.len().saturating_sub(1));

        let mut chosen = None;
        let id = egui::Id::unique("command palette");
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, egui::vec2(0.0, 84.0));
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::from_black_alpha(90))
            .frame(theme::panel_frame().inner_margin(Margin::same(10)))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                let edit = egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Type what you want to do…")
                    .font(theme::medium(15.0))
                    .frame(egui::Frame::new().fill(pal().seg_bg).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(12, 10)))
                    .desired_width(f32::INFINITY);
                let resp = ui.add(edit);
                resp.request_focus();
                if resp.changed() {
                    self.selected = 0;
                    self.reveal = true;
                }
                ui.add_space(6.0);
                if rows.is_empty() {
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new("Nothing by that name yet.").color(pal().text_2));
                        let sheet = commands::key_label(Cmd::Shortcuts).unwrap_or_default();
                        ui.label(egui::RichText::new(format!("Try another word, or {sheet} for every key.")).color(pal().text_3).size(12.0));
                    });
                    ui.add_space(12.0);
                    return;
                }
                egui::ScrollArea::vertical().max_height(440.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, (header, cmd)) in rows.iter().enumerate() {
                        if let Some(h) = header {
                            ui.add_space(if i == 0 { 2.0 } else { 8.0 });
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                widgets::caps_label(ui, h);
                            });
                            ui.add_space(2.0);
                        }
                        let st = state(*cmd);
                        let resp = palette_row(ui, *cmd, &st, i == self.selected);
                        if i == self.selected && self.reveal {
                            resp.scroll_to_me(None);
                        }
                        if resp.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                            self.selected = i;
                        }
                        if resp.clicked() && st.reason.is_none() {
                            chosen = Some(*cmd);
                        }
                    }
                });
                self.reveal = false;
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    let note = "↑↓ to choose · Enter to run · Esc to close";
                    ui.label(egui::RichText::new(note).color(pal().text_3).size(11.5));
                });
            });
        if enter {
            if let Some((_, cmd)) = rows.get(self.selected) {
                if state(*cmd).reason.is_none() {
                    chosen = Some(*cmd);
                }
            }
        }
        if modal.should_close() || chosen.is_some() {
            self.open = false;
            self.query.clear();
        }
        if let Some(cmd) = chosen {
            self.recent.retain(|c| *c != cmd);
            self.recent.insert(0, cmd);
            self.recent.truncate(4);
        }
        chosen
    }
}

/// One command: its name and what it does (or why it can't), with its keys on the right.
fn palette_row(ui: &mut egui::Ui, cmd: Cmd, st: &CmdState, selected: bool) -> egui::Response {
    let c = commands::get(cmd);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(8), pal().raised);
    }
    let off = st.reason.is_some();
    let x = rect.left() + 12.0;
    let mut name_x = x;
    if let Some(on) = st.on {
        let dot = egui::pos2(x + 4.0, rect.top() + 15.0);
        if on {
            p.circle_filled(dot, 4.0, pal().accent);
        } else {
            p.circle_stroke(dot, 3.5, Stroke::new(1.0, pal().text_3));
        }
        name_x += 16.0;
    }
    p.text(egui::pos2(name_x, rect.top() + 15.0), Align2::LEFT_CENTER, c.name, theme::medium(14.0), if off { pal().text_3 } else { pal().text });
    let (detail, colour) = match &st.reason {
        Some(r) => (r.as_str(), pal().accent_soft_text),
        None => (c.about, pal().text_3),
    };
    let current = commands::keys(c.cmd);
    let keys_w = current.first().map_or(0.0, |k| keycaps_width(ui, *k)) + 12.0;
    let room = rect.width() - (name_x - rect.left()) - keys_w - 8.0;
    // One line only; a long sentence ends in an ellipsis.
    let mut job = egui::text::LayoutJob::simple_singleline(detail.to_owned(), egui::FontId::proportional(12.0), colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(80.0));
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(egui::pos2(name_x, rect.top() + 25.0), galley, colour);
    if let Some(k) = current.first() {
        let w = keycaps_width(ui, *k);
        keycaps(ui, egui::pos2(rect.right() - 12.0 - w, rect.center().y), *k, !off);
    }
    resp
}

fn capture_id() -> egui::Id {
    egui::Id::unique("umber rebinding")
}

/// A key is being chosen for a command in the shortcut sheet, so key presses shouldn't run
/// anything.
pub fn capturing_key(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Cmd>(capture_id())).is_some()
}

const CAP_FONT: f32 = 11.5;

fn cap_width(ui: &egui::Ui, text: &str) -> f32 {
    let w = ui.painter().layout_no_wrap(text.to_owned(), theme::mono(CAP_FONT), pal().text).size().x;
    (w + 12.0).max(22.0)
}

fn keycaps_width(ui: &egui::Ui, k: commands::Shortcut) -> f32 {
    let caps = k.caps();
    caps.iter().map(|c| cap_width(ui, c)).sum::<f32>() + 4.0 * (caps.len() as f32 - 1.0)
}

/// Draw a shortcut as keycaps, left edge at `at.x`, centred on `at.y`.
fn keycaps(ui: &egui::Ui, at: egui::Pos2, k: commands::Shortcut, bright: bool) {
    let p = ui.painter();
    let mut x = at.x;
    for cap in k.caps() {
        let w = cap_width(ui, &cap);
        let r = egui::Rect::from_min_size(egui::pos2(x, at.y - 11.0), egui::vec2(w, 22.0));
        p.rect_filled(r, CornerRadius::same(5), pal().seg_bg);
        p.rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
        p.text(r.center(), Align2::CENTER_CENTER, cap, theme::mono(CAP_FONT), if bright { pal().text_2 } else { pal().text_3 });
        x += w + 4.0;
    }
}

// ---------------------------------------------------------------- shortcut sheet

/// Mouse and pen moves, which aren't commands but belong on the sheet.
const GESTURES: &[(&str, &str)] = &[
    ("Turn the model", "Right-drag, or hold Space or Alt and drag; it turns about the point you grab"),
    ("Move the model", "Shift+right-drag, or hold Ctrl+Z and drag (a Huion pen's undo button); a tap still undoes"),
    ("Zoom", "Scroll"),
    ("Set a slider back", "Double-click it, or tap the turn-back arrow beside its value"),
    ("Fill the whole material", "Shift+click with Fill"),
    ("Lay a gradient", "Drag with Gradient, on the model or the flat texture: front colour at the start, back colour at the end; lift the pen and it's one step to undo"),
    ("Use a kept colour", "Tap a swatch in Your colours under the brush bar; Shift+tap makes it the back colour, right-click drops it"),
    ("Straight line", "Shift+click with the brush, eraser, smudge or clone: carries on from where the last stroke ended"),
    ("Hide a part", "Press J, then tap the part (or hold J and tap): it's hidden, so you can paint what's behind or inside it. Shift+J shows only the part you tap; Ctrl+J brings everything back. With only a pen, open Parts in the view bar: an eye hides, Solo shows only that one, and Tap to hide picks from the model. Hiding is only the view; the export has every part"),
];

/// Every command that has a key, by group (or every command, to give one a key). Returns a
/// command if one was clicked, and whether any key was changed (so it can be saved).
pub fn shortcut_sheet(ctx: &egui::Context, open: &mut bool) -> (Option<Cmd>, bool) {
    if !*open {
        ctx.data_mut(|d| d.remove::<Cmd>(capture_id()));
        return (None, false);
    }
    let mut chosen = None;
    let mut changed = false;
    // A key being chosen: the next press is it; Esc leaves it, Backspace takes the key away.
    let capturing = ctx.data(|d| d.get_temp::<Cmd>(capture_id()));
    if let Some(cmd) = capturing {
        let press = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        if let Some((key, m)) = press {
            match key {
                egui::Key::Escape => {}
                egui::Key::Backspace | egui::Key::Delete => {
                    commands::bind(cmd, None);
                    changed = true;
                }
                k => {
                    commands::bind(cmd, Some(commands::Shortcut { ctrl: m.command, shift: m.shift, key: k }));
                    changed = true;
                }
            }
            ctx.data_mut(|d| d.remove::<Cmd>(capture_id()));
        }
    }
    let every = egui::Id::unique("umber sheet every");
    let mut show_all = ctx.data(|d| d.get_temp::<bool>(every)).unwrap_or(false);
    let id = egui::Id::unique("shortcut sheet");
    let modal = egui::Modal::new(id)
        .backdrop_color(Color32::from_black_alpha(90))
        .frame(theme::panel_frame().inner_margin(Margin::same(24)))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Keyboard shortcuts").font(theme::semibold(17.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, crate::icons::X, false, 30.0, "Close (Esc)").clicked() {
                        *open = false;
                    }
                    if widgets::button(ui, "Reset keys", false, 28.0).on_hover_text("Every key back as Umber comes").clicked() {
                        commands::reset_bindings();
                        changed = true;
                    }
                    widgets::chip(ui, "Every command", &mut show_all).on_hover_text("List the commands without a key too, to give one a key");
                });
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Click a key to change it, then press the new one: Backspace takes it away, Esc leaves it. Express keys and pen buttons that send keys work the same way.").color(pal().text_3).size(12.0));
            ui.add_space(14.0);
            let col_w = 290.0;
            let gap = 28.0;
            let listed = |c: &&commands::Command| show_all || !commands::keys(c.cmd).is_empty();
            let groups: Vec<Group> = Group::ALL.into_iter().filter(|g| COMMANDS.iter().filter(listed).any(|c| c.group == *g)).collect();
            // As many columns as the window has room for (three at most), groups flowing down
            // each in turn, and a scroll when they're still taller than the window.
            let screen = ctx.content_rect();
            let ncols = (((screen.width() - 96.0 + gap) / (col_w + gap)).floor() as usize).clamp(1, 3);
            let columns: Vec<&[Group]> = {
                let mut out = Vec::new();
                let mut rest = &groups[..];
                for left in (1..=ncols).rev() {
                    let (a, b) = rest.split_at(rest.len().div_ceil(left));
                    out.push(a);
                    rest = b;
                }
                out
            };
            let last = ncols - 1;
            egui::ScrollArea::vertical().max_height((screen.height() - 230.0).max(160.0)).auto_shrink([true, true]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (ci, col) in columns.iter().enumerate() {
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        for g in col.iter() {
                            widgets::caps_label(ui, g.name());
                            ui.add_space(4.0);
                            for c in COMMANDS.iter().filter(listed).filter(|c| c.group == *g) {
                                let keys = commands::keys(c.cmd);
                                let (row, resp) = ui.allocate_exact_size(egui::vec2(col_w, 28.0), Sense::click());
                                // The key end of the row is a button that changes the key; the rest
                                // runs the command.
                                let choosing = capturing == Some(c.cmd);
                                let inner_w = if choosing { 84.0 } else { keys.first().map_or(52.0, |k| keycaps_width(ui, *k)) };
                                let caps = egui::Rect::from_min_max(egui::pos2(row.right() - inner_w - 34.0, row.top() + 1.0), egui::pos2(row.right(), row.bottom() - 1.0));
                                let caps_resp = ui.interact(caps, ui.scope_id().with(("rebind", c.name)), Sense::click());
                                if resp.hovered() && !caps_resp.hovered() {
                                    ui.painter().rect_filled(row, CornerRadius::same(6), pal().raised);
                                }
                                ui.painter().text(egui::pos2(row.left() + 6.0, row.center().y), Align2::LEFT_CENTER, c.name, egui::FontId::proportional(13.0), pal().text_2);
                                let (bg, line, pen) = if choosing || caps_resp.hovered() {
                                    (pal().accent_soft_bg, pal().accent_soft_line, pal().accent_soft_text)
                                } else {
                                    (Color32::TRANSPARENT, pal().panel_line, pal().text_3)
                                };
                                ui.painter().rect(caps, CornerRadius::same(6), bg, Stroke::new(1.0, line), egui::StrokeKind::Inside);
                                ui.painter().text(egui::pos2(caps.left() + 13.0, row.center().y), Align2::CENTER_CENTER, crate::icons::PENCIL, theme::icon_font(12.0), pen);
                                let at = egui::pos2(caps.right() - 4.0 - inner_w, row.center().y);
                                if choosing {
                                    ui.painter().text(egui::pos2(caps.right() - 6.0, row.center().y), Align2::RIGHT_CENTER, "press a key", egui::FontId::proportional(12.0), pal().accent_soft_text);
                                } else if let Some(k) = keys.first() {
                                    keycaps(ui, at, *k, true);
                                } else {
                                    ui.painter().text(egui::pos2(caps.right() - 6.0, row.center().y), Align2::RIGHT_CENTER, "set key", egui::FontId::proportional(12.0), pen);
                                }
                                if caps_resp.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if caps_resp.on_hover_text("Change this key").clicked() {
                                    ctx.data_mut(|d| d.insert_temp(capture_id(), c.cmd));
                                    continue;
                                }
                                let mut tip = c.about.to_owned();
                                if keys.len() > 1 {
                                    let more: Vec<String> = keys[1..].iter().map(|k| k.label()).collect();
                                    tip.push_str(&format!("\nAlso {}", more.join(", ")));
                                }
                                if resp.on_hover_text(tip).clicked() {
                                    chosen = Some(c.cmd);
                                }
                            }
                            ui.add_space(12.0);
                        }
                        if ci == last {
                            widgets::caps_label(ui, "Mouse and pen");
                            ui.add_space(4.0);
                            for (what, how) in GESTURES {
                                ui.horizontal(|ui| {
                                    ui.add_space(6.0);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(egui::RichText::new(*what).color(pal().text_2));
                                        ui.label(egui::RichText::new(*how).color(pal().text_3).size(12.0));
                                    });
                                });
                                ui.add_space(6.0);
                            }
                        }
                    });
                }
                // Room for the scroll bar, clear of the keys.
                ui.add_space(14.0 - gap);
            });
            });
            ui.add_space(6.0);
            let palette = commands::key_label(Cmd::Palette).unwrap_or_default();
            ui.label(egui::RichText::new(format!("Commands without a key are in the command palette: {palette}, then type what you want.")).color(pal().text_3).size(12.0));
        });
    ctx.data_mut(|d| d.insert_temp(every, show_all));
    // Esc while choosing a key only stops choosing.
    if (modal.should_close() && capturing.is_none()) || chosen.is_some() {
        *open = false;
    }
    (chosen, changed)
}

// ---------------------------------------------------------------- topics

/// A help topic's blocks: a plain paragraph, or a bold lead-in and what follows it.
pub enum Block {
    Para(&'static str),
    Lead(&'static str, &'static str),
}

/// How UDIM tiles work, in the order a person needs it.
pub const UDIM_TOPIC: &[Block] = &[
    Block::Para("A **UDIM** model spreads its texture over several squares, numbered 1001, 1002 and on: a hero's body in one, the head in the next, each at full resolution. The tiles of one material (Body 1001, Body 1002) are joined in Umber, so they share one list of layers and what you do reaches all of them."),
    Block::Lead("Paint over the border:", "brush, eraser, fill, gradient, decal and picture fill carry on from one tile into the next, as one undo step. Turn on the flat view and the tiles lie side by side, each with its number."),
    Block::Lead("Select over the border:", "a marquee, lasso, object pick, magic wand or quick select reaches every tile it touches. Strokes, fills and decals stay inside the selection in all of them."),
    Block::Lead("Masks:", "a new mask starts the same in every tile. A mask from a selection, a colour ID or a bake is made in each tile from that tile's own part, and each tile keeps the paint on its own mask."),
    Block::Lead("Arrange the layout:", "in the UV workspace the tiles lie side by side as 1001, 1002 and on. Pick, move, scale, turn and relax islands in any of them together. Dragging an island over a tile's edge doesn't hand it to the next tile's texture: use **Move islands to a new UDIM tile** for that."),
    Block::Lead("Edit later:", "**Edit path**, **Edit decal** and **Flatten** work on all the tiles at once, as one undo step."),
    Block::Lead("Old projects:", "a project saved before tiles were joined opens with each tile apart. **Join UDIM tiles into one material** (Ctrl+K, then type join) puts them together, even when their layers differ: layers they share become one, a tile that lacks a layer gets an empty one, and every tile keeps its paint."),
    Block::Para("**Good to know:** Export writes true UDIM UVs and numbered maps (name.1001.png) for Blender and Unreal, and **Export to Godot** keeps a material per tile. Tiles that aren't joined stay separate materials, with a stack each."),
];

/// The words of a topic, for the length check.
#[cfg(test)]
fn topic_words(blocks: &[Block]) -> usize {
    blocks.iter().map(|b| match b {
        Block::Para(t) => t.split_whitespace().count(),
        Block::Lead(a, b) => a.split_whitespace().count() + b.split_whitespace().count(),
    }).sum()
}

/// `text` with the words between `**` marks in bold.
fn rich(text: &str, size: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (i, part) in text.split("**").enumerate() {
        let (font, colour) = if i % 2 == 1 { (theme::semibold(size), pal().text) } else { (egui::FontId::proportional(size), pal().text_2) };
        job.append(part, 0.0, egui::text::TextFormat { font_id: font, color: colour, ..Default::default() });
    }
    job
}

/// A help topic in a window of its own, closed with Esc, the X or a click outside it.
pub fn topic_window(ctx: &egui::Context, title: &str, blocks: &[Block], open: &mut bool) {
    if !*open {
        return;
    }
    let modal = egui::Modal::new(egui::Id::unique("umber help topic"))
        .backdrop_color(Color32::from_black_alpha(90))
        .frame(theme::panel_frame().inner_margin(Margin::same(24)))
        .show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).font(theme::semibold(17.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, crate::icons::X, false, 30.0, "Close (Esc)").clicked() {
                        *open = false;
                    }
                });
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().min_scrolled_height((ctx.content_rect().height() - 170.0).clamp(200.0, 560.0)).max_height((ctx.content_rect().height() - 170.0).clamp(200.0, 620.0)).auto_shrink([false, true]).show(ui, |ui| {
                for block in blocks {
                    let text = match block {
                        Block::Para(t) => (*t).to_owned(),
                        Block::Lead(lead, t) => format!("**{lead}** {t}"),
                    };
                    let mut job = rich(&text, 13.5);
                    job.wrap.max_width = ui.available_width();
                    ui.label(job);
                    ui.add_space(8.0);
                }
            });
        });
    if modal.should_close() {
        *open = false;
    }
}

// ---------------------------------------------------------------- tips

/// Something worth saying the first time a person meets it, and never again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tip {
    /// A model is open in the Paint workspace for the first time.
    Start,
    /// The eraser, picked up with a fill layer selected.
    EraseFill,
    Mask,
    Select,
    /// The Path tool, picked up for the first time.
    Path,
    /// The Text tool, picked up for the first time.
    Text,
    /// A picture laid on from the View, with the stencil showing.
    Stencil,
    /// The Parts panel, opened for the first time.
    Parts,
    Uv,
    Export,
}

impl Tip {
    #[cfg(test)]
    pub const ALL: [Tip; 10] = [Tip::Start, Tip::EraseFill, Tip::Mask, Tip::Select, Tip::Path, Tip::Text, Tip::Stencil, Tip::Parts, Tip::Uv, Tip::Export];

    fn id(self) -> &'static str {
        match self {
            Tip::Start => "start",
            Tip::EraseFill => "erase-fill",
            Tip::Mask => "mask",
            Tip::Select => "select",
            Tip::Path => "path",
            Tip::Text => "text",
            Tip::Stencil => "stencil",
            Tip::Parts => "parts",
            Tip::Uv => "uv",
            Tip::Export => "export",
        }
    }

    pub fn text(self) -> String {
        let key = |c| commands::key_label(c).unwrap_or_default();
        match self {
            Tip::Start => format!(
                "Paint with the pen or the left button. Right-drag turns the model, Shift+right-drag moves it, scrolling zooms; with only a pen, hold Space or Alt and drag. Press {} to find any command, or {} for every key.",
                key(Cmd::Palette),
                key(Cmd::Shortcuts)
            ),
            Tip::EraseFill => format!(
                "A fill layer covers everything, so the eraser paints its mask instead: where you erase, the fill stops showing. Mask mode ({}) paints it back.",
                key(Cmd::MaskMode)
            ),
            Tip::Mask => format!(
                "Every tool paints the mask now: dark hides this layer, light shows it again, and red on the model marks what's hidden. The eraser hides, {} swaps your two colours, and {} goes back to painting the layer.",
                key(Cmd::SwapColours),
                key(Cmd::MaskMode)
            ),
            Tip::Select => format!(
                "Painting, fills and decals only land inside the selection; the dashed line marks its edge and the rest goes darker. Shift adds, Ctrl takes away, {} lets go, and {} swaps what's in and out.",
                key(Cmd::Deselect),
                key(Cmd::InvertSelection)
            ),
            Tip::Path => "Click points where the line should go, dragging as you click to bend it. The brush or a decal is laid along the curve as you go. Click a point to move it, the curve to add one; Enter sets it down.".to_owned(),
            Tip::Text => format!(
                "Click the model and type; Enter sets it down. Smudge, blur or paint over it and it stays text you can retype, move and restyle. Edit text and Flatten text are in the palette ({}); {} brings this tool back.",
                key(Cmd::Palette),
                key(Cmd::Tool(Tool::Text))
            ),
            Tip::Stencil => format!(
                "The picture shows see-through over the model so you can see where it lands. Hold {} and drag to move it, Shift scales, Ctrl turns; let go and the brush paints through it as before.",
                key(Cmd::StencilAdjust)
            ),
            Tip::Parts => format!(
                "Hide a part with its eye, or Solo it to show only that one, to reach what's in the way. Hiding is only the view: the export keeps every part, and {} closes this list.",
                key(Cmd::PartsPanel)
            ),
            Tip::Uv => "The square is the model's texture, unrolled: brass is where paint can go, red is where two parts share the same spot. Unwrap lays it out again, and your paint moves with it.".to_owned(),
            Tip::Export => format!(
                "Pick a folder inside your Godot project and the material finds its maps by res:// path. After the first export, {} exports again in one press.",
                key(Cmd::Export)
            ),
        }
    }
}

/// How many models and projects the welcome card lists.
pub const RECENT_WORK: usize = 8;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Prefs {
    tips_seen: Vec<String>,
    tips_off: bool,
    /// Image files the brush has painted with, newest first.
    recent_textures: Vec<PathBuf>,
    /// Image files used as brush tips, newest first.
    recent_stamps: Vec<PathBuf>,
    /// Image files placed as decals, newest first.
    recent_decals: Vec<PathBuf>,
    /// The F3 stats overlay was open when Umber last closed.
    stats_open: bool,
    /// How the camera turns, pans and zooms.
    camera: crate::camera::CameraPrefs,
    /// The folder of the last file picked or saved in any file dialog, where the next one
    /// starts.
    last_folder: Option<PathBuf>,
    /// Models and projects opened or saved, newest first, for the welcome card.
    recent_work: Vec<PathBuf>,
    /// The brush bar's settings as they were last left, as the app serialises them, and the pen
    /// pressure curve, so a new session picks up where the last one stopped.
    brush: Option<serde_json::Value>,
    pen_curve: Option<crate::pen::PressureCurve>,
    /// What each material was last painted with (scale, turn, height, glow and the rest), as the
    /// app serialises them, so picking one again brings them back in any project.
    material_looks: Option<serde_json::Value>,
    /// The shelf materials used last, newest first, by their keys on the shelf.
    recent_materials: Vec<String>,
    /// Keys the person changed, by command name.
    bindings: Vec<(String, Vec<String>)>,
    /// How big the interface is drawn (1 is normal), for small tablets and big monitors.
    ui_scale: Option<f32>,
    /// The side panels are folded away.
    panels_hidden: bool,
    /// The light Parchment palette rather than the dark one.
    light_theme: bool,
    /// How tall the list in the Layers panel was dragged, in points; none shares the height out
    /// by itself.
    layer_list_height: Option<f32>,
    /// The model and its UV layout are shown side by side.
    side_by_side: bool,
    /// Where the line between the model and the layout was dragged to, as a share of the
    /// view's width; none puts it in the middle.
    split_at: Option<f32>,
}

/// Remembers which tips have been seen, in `$XDG_CONFIG_HOME/umber/prefs.json`.
pub struct Tips {
    prefs: Prefs,
    path: Option<PathBuf>,
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("UMBER_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    // Windows keeps settings in AppData, macOS in Application Support, Linux in ~/.config.
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Umber"));
    }
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/Umber"));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("umber"))
}

impl Tips {
    pub fn load() -> Self {
        let path = config_dir().map(|d| d.join("prefs.json"));
        let prefs = path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { prefs, path }
    }

    fn write(&self) {
        let Some(path) = &self.path else { return };
        let write = || -> anyhow::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&self.prefs)?)?;
            std::fs::rename(&tmp, path)?;
            Ok(())
        };
        if let Err(e) = write() {
            log::warn!("Couldn't save preferences to {}: {e:#}", path.display());
        }
    }

    pub fn wants(&self, tip: Tip) -> bool {
        !self.prefs.tips_off && !self.prefs.tips_seen.iter().any(|s| s == tip.id())
    }

    pub fn seen(&mut self, tip: Tip) {
        if self.wants(tip) {
            self.prefs.tips_seen.push(tip.id().to_owned());
            self.write();
        }
    }

    /// Some tip has been seen or switched off, so Show tips again has something to do.
    pub fn any_hidden(&self) -> bool {
        self.prefs.tips_off || !self.prefs.tips_seen.is_empty()
    }

    pub fn all_off(&mut self) {
        self.prefs.tips_off = true;
        self.write();
    }

    pub fn reset(&mut self) {
        self.prefs = Prefs {
            recent_textures: std::mem::take(&mut self.prefs.recent_textures),
            recent_stamps: std::mem::take(&mut self.prefs.recent_stamps),
            recent_decals: std::mem::take(&mut self.prefs.recent_decals),
            stats_open: self.prefs.stats_open,
            camera: self.prefs.camera,
            last_folder: self.prefs.last_folder.take(),
            recent_work: std::mem::take(&mut self.prefs.recent_work),
            brush: self.prefs.brush.take(),
            pen_curve: self.prefs.pen_curve,
            material_looks: self.prefs.material_looks.take(),
            recent_materials: std::mem::take(&mut self.prefs.recent_materials),
            bindings: std::mem::take(&mut self.prefs.bindings),
            ui_scale: self.prefs.ui_scale,
            panels_hidden: self.prefs.panels_hidden,
            light_theme: self.prefs.light_theme,
            layer_list_height: self.prefs.layer_list_height,
            side_by_side: self.prefs.side_by_side,
            split_at: self.prefs.split_at,
            ..Prefs::default()
        };
        self.write();
    }

    pub fn stats_open(&self) -> bool {
        self.prefs.stats_open
    }

    pub fn bindings(&self) -> &[(String, Vec<String>)] {
        &self.prefs.bindings
    }

    pub fn set_bindings(&mut self, b: Vec<(String, Vec<String>)>) {
        self.prefs.bindings = b;
        self.write();
    }

    pub fn ui_scale(&self) -> f32 {
        self.prefs.ui_scale.unwrap_or(1.0).clamp(0.6, 2.0)
    }

    pub fn set_ui_scale(&mut self, scale: f32) {
        self.prefs.ui_scale = Some(scale);
        self.write();
    }

    pub fn light_theme(&self) -> bool {
        self.prefs.light_theme
    }

    pub fn set_light_theme(&mut self, light: bool) {
        self.prefs.light_theme = light;
        self.write();
    }

    pub fn layer_list_height(&self) -> Option<f32> {
        self.prefs.layer_list_height
    }

    /// Kept only in memory while a drag is under way, and written when it ends.
    pub fn set_layer_list_height(&mut self, height: Option<f32>, save: bool) {
        self.prefs.layer_list_height = height;
        if save {
            self.write();
        }
    }

    pub fn side_by_side(&self) -> bool {
        self.prefs.side_by_side
    }

    pub fn set_side_by_side(&mut self, on: bool) {
        self.prefs.side_by_side = on;
        self.write();
    }

    pub fn split_at(&self) -> Option<f32> {
        self.prefs.split_at
    }

    /// Kept only in memory while a drag is under way, and written when it ends.
    pub fn set_split_at(&mut self, at: Option<f32>, save: bool) {
        self.prefs.split_at = at;
        if save {
            self.write();
        }
    }

    pub fn panels_hidden(&self) -> bool {
        self.prefs.panels_hidden
    }

    pub fn set_panels_hidden(&mut self, hidden: bool) {
        self.prefs.panels_hidden = hidden;
        self.write();
    }

    pub fn set_stats_open(&mut self, open: bool) {
        self.prefs.stats_open = open;
        self.write();
    }

    /// The brush settings and pressure curve last left, if any were.
    pub fn brush(&self) -> (Option<&serde_json::Value>, Option<crate::pen::PressureCurve>) {
        (self.prefs.brush.as_ref(), self.prefs.pen_curve)
    }

    /// Each material's own settings, as last kept.
    pub fn material_looks(&self) -> Option<&serde_json::Value> {
        self.prefs.material_looks.as_ref()
    }

    pub fn set_material_looks(&mut self, looks: &serde_json::Value) {
        if self.prefs.material_looks.as_ref() != Some(looks) {
            self.prefs.material_looks = Some(looks.clone());
            self.write();
        }
    }

    /// The shelf materials used last, newest first.
    pub fn recent_materials(&self) -> &[String] {
        &self.prefs.recent_materials
    }

    /// Put a shelf material first among the recent ones, keeping the last `keep`.
    pub fn remember_material(&mut self, key: &str, keep: usize) {
        if self.prefs.recent_materials.first().is_some_and(|k| k == key) {
            return;
        }
        self.prefs.recent_materials.retain(|k| k != key);
        self.prefs.recent_materials.insert(0, key.to_owned());
        self.prefs.recent_materials.truncate(keep);
        self.write();
    }

    pub fn set_brush(&mut self, brush: &serde_json::Value, curve: crate::pen::PressureCurve) {
        if self.prefs.brush.as_ref() != Some(brush) || self.prefs.pen_curve != Some(curve) {
            self.prefs.brush = Some(brush.clone());
            self.prefs.pen_curve = Some(curve);
            self.write();
        }
    }

    pub fn camera(&self) -> crate::camera::CameraPrefs {
        self.prefs.camera
    }

    pub fn set_camera(&mut self, camera: crate::camera::CameraPrefs) {
        if self.prefs.camera != camera {
            self.prefs.camera = camera;
            self.write();
        }
    }

    pub fn last_folder(&self) -> Option<&std::path::Path> {
        self.prefs.last_folder.as_deref().filter(|d| d.is_dir())
    }

    /// File dialogs start in the folder `file` is in, from now on.
    pub fn remember_folder(&mut self, file: &std::path::Path) {
        if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            self.remember_dir(dir);
        }
    }

    /// File dialogs start in `dir`, a folder that was picked, from now on.
    pub fn remember_dir(&mut self, dir: &std::path::Path) {
        if self.prefs.last_folder.as_deref() != Some(dir) {
            self.prefs.last_folder = Some(dir.to_owned());
            self.write();
        }
    }

    /// The models and projects worked on last, newest first, leaving out any since moved or
    /// deleted.
    pub fn recent_work(&self) -> impl Iterator<Item = &std::path::Path> {
        self.prefs.recent_work.iter().map(PathBuf::as_path).filter(|p| p.is_file())
    }

    /// Put a model or project first among the recent ones, or take it off (`keep` false) when
    /// it couldn't be opened.
    pub fn remember_work(&mut self, path: &std::path::Path, keep: bool) {
        if !keep && !self.prefs.recent_work.iter().any(|p| p == path) || keep && self.prefs.recent_work.first().is_some_and(|p| p == path) {
            return;
        }
        self.prefs.recent_work.retain(|p| p != path);
        if keep {
            self.prefs.recent_work.insert(0, path.to_owned());
            self.prefs.recent_work.truncate(RECENT_WORK);
        }
        self.write();
    }

    pub fn recent_textures(&self) -> &[PathBuf] {
        &self.prefs.recent_textures
    }

    /// Put `path` at the front of the recent brush textures (or take it off, when it's gone).
    pub fn recent_stamps(&self) -> &[PathBuf] {
        &self.prefs.recent_stamps
    }

    /// Put an image used as a brush tip first among the recent ones, or drop it (`keep` false)
    /// when it couldn't be read.
    pub fn remember_stamp(&mut self, path: &std::path::Path, keep: bool) {
        self.prefs.recent_stamps.retain(|p| p != path);
        if keep {
            self.prefs.recent_stamps.insert(0, path.to_owned());
            self.prefs.recent_stamps.truncate(8);
        }
        self.write();
    }

    pub fn recent_decals(&self) -> &[PathBuf] {
        &self.prefs.recent_decals
    }

    /// Put an image placed as a decal first among the recent ones, or drop it (`keep` false)
    /// when it couldn't be read.
    pub fn remember_decal(&mut self, path: &std::path::Path, keep: bool) {
        self.prefs.recent_decals.retain(|p| p != path);
        if keep {
            self.prefs.recent_decals.insert(0, path.to_owned());
            self.prefs.recent_decals.truncate(8);
        }
        self.write();
    }

    pub fn remember_texture(&mut self, path: &std::path::Path, keep: bool) {
        self.prefs.recent_textures.retain(|p| p != path);
        if keep {
            self.prefs.recent_textures.insert(0, path.to_owned());
            self.prefs.recent_textures.truncate(8);
        }
        self.write();
    }
}

/// The tip card, centred at `pos`. Returns true if the tip was dismissed.
pub fn tip_card(ctx: &egui::Context, pos: egui::Pos2, tip: Tip, tips: &mut Tips) {
    egui::Area::new(egui::Id::unique("tip card"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin { left: 16, right: 12, top: 12, bottom: 10 }).show(ui, |ui| {
                ui.set_width(400.0);
                ui.horizontal_top(|ui| {
                    ui.label(egui::RichText::new(crate::icons::LIGHTBULB).font(theme::icon_font(16.0)).color(pal().accent));
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(tip.text()).color(pal().text_2));
                        ui.add_space(8.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if widgets::button(ui, "Got it", true, 30.0).clicked() {
                                tips.seen(tip);
                            }
                            if widgets::button(ui, "No more tips", false, 30.0)
                                .on_hover_text("Show tips again brings them back (in the command palette)")
                                .clicked()
                            {
                                tips.all_off();
                            }
                        });
                    });
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_work_is_newest_first_without_repeats_or_missing_files() {
        let dir = std::env::temp_dir().join(format!("umber-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = (0..RECENT_WORK + 2).map(|i| dir.join(format!("m{i}.glb"))).collect();
        files.iter().for_each(|f| std::fs::write(f, b"").unwrap());
        let mut tips = Tips { prefs: Prefs::default(), path: None };
        files.iter().for_each(|f| tips.remember_work(f, true));
        tips.remember_work(&files[RECENT_WORK], true);
        let listed: Vec<_> = tips.recent_work().map(std::path::Path::to_owned).collect();
        assert_eq!(listed.len(), RECENT_WORK);
        assert_eq!(listed[0], files[RECENT_WORK]);
        assert_eq!(listed[1], files[RECENT_WORK + 1]);
        assert!(!listed.contains(&files[0]));
        std::fs::remove_file(&files[RECENT_WORK + 1]).unwrap();
        tips.remember_work(&files[RECENT_WORK - 1], false);
        let listed: Vec<_> = tips.recent_work().map(std::path::Path::to_owned).collect();
        assert!(!listed.contains(&files[RECENT_WORK + 1]) && !listed.contains(&files[RECENT_WORK - 1]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_udim_topic_is_short_and_in_the_house_voice() {
        assert!(topic_words(UDIM_TOPIC) < 400, "{} words", topic_words(UDIM_TOPIC));
        let all: String = UDIM_TOPIC.iter().map(|b| match b { Block::Para(t) => (*t).to_owned(), Block::Lead(a, b) => format!("{a} {b}") }).collect();
        assert!(!all.contains('\u{2014}') && !all.contains('\u{2013}'), "no dashes that run on");
        // Every bold mark closes.
        assert_eq!(all.matches("**").count() % 2, 0);
        // The commands it names are ones the palette has, under the names it gives.
        assert!(commands::COMMANDS.iter().any(|c| c.name == "Join UDIM tiles into one material"));
        assert!(commands::COMMANDS.iter().any(|c| c.name == "Move islands to a new UDIM tile"));
        assert!(commands::COMMANDS.iter().any(|c| c.name == "Edit path") && commands::COMMANDS.iter().any(|c| c.name == "Edit decal"));
    }

    /// The tool tips name keys the command table gives those tools, and commands it lists, so
    /// a key changed there changes the tip.
    #[test]
    fn the_tool_tips_name_keys_that_work() {
        let has = |cmd: Cmd, name: &str| commands::COMMANDS.iter().any(|c| c.cmd == cmd && c.name == name);
        let (text, stencil, parts) = (Tip::Text.text(), Tip::Stencil.text(), Tip::Parts.text());
        for (tip, cmd, name) in [(&text, Cmd::Tool(Tool::Text), "Text"), (&stencil, Cmd::StencilAdjust, "Move the stencil"), (&parts, Cmd::PartsPanel, "Parts…")] {
            assert!(has(cmd, name), "{name} is a command");
            let key = commands::key_label(cmd).unwrap_or_else(|| panic!("{name} has a key"));
            assert!(tip.contains(&key), "the tip names {key}: {tip}");
        }
        assert_eq!(commands::key_label(Cmd::Tool(Tool::Text)).as_deref(), Some("Shift+T"));
        assert_eq!(commands::key_label(Cmd::StencilAdjust).as_deref(), Some("N"));
        assert_eq!(commands::key_label(Cmd::PartsPanel).as_deref(), Some("P"));
        // The commands the Text tip points at are in the palette, under the names it gives.
        assert!(has(Cmd::EditText, "Edit text") && has(Cmd::FlattenText, "Flatten text"));
        assert!(text.contains("Edit text") && text.contains("Flatten text"));
        for tip in [&text, &stencil, &parts] {
            assert!(!tip.contains('\u{2014}') && !tip.contains('\u{2013}'), "no dashes that run on");
        }
    }

    #[test]
    fn tips_have_words_and_unique_ids() {
        for (i, a) in Tip::ALL.iter().enumerate() {
            assert!(!a.text().is_empty());
            assert!(a.text().split_whitespace().count() <= 45, "{a:?} is too long to read at a glance");
            for b in &Tip::ALL[i + 1..] {
                assert_ne!(a.id(), b.id());
            }
        }
    }
}
