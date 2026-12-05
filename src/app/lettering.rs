//! Choosing the font for lettering: Umber's own, any font installed on the computer (with a
//! search box, since there can be hundreds), or a font file. The fonts themselves, and the
//! drawing of the text, are in [`crate::fonts`].
//!
//! `UMBER_FONT_FILE` (a font file) presets the file dialog, which would otherwise open on the
//! real desktop during captures and tests.

use super::*;
use crate::fonts::{self, Font};

impl UmberApp {
    /// The font row of the lettering section: the font's name, which opens the list; true when
    /// the font changed.
    pub(super) fn font_row(&mut self, ui: &mut egui::Ui, w: f32) -> bool {
        let was = self.decal_font.clone();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Font").color(pal().text_2));
            let name = self.decal_font.name();
            let label = if self.font_open { name } else { format!("{name}…") };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = widgets::button_sized(ui, &label, false, w - 50.0, 28.0);
                if button.on_hover_text("Any font on this computer, or a font file: .ttf, .otf, .woff and .woff2. Emoji come in colour.\nA font file is kept inside the project, so the text stays editable when the file moves; it stays under the font's own licence, so check it lets you share it before you send the project on").clicked() {
                    self.font_open = !self.font_open;
                    if self.font_open && self.font_families.is_none() {
                        self.font_families = Some(fonts::families());
                    }
                }
            });
        });
        if self.font_open {
            ui.add_space(2.0);
            ui.add(egui::TextEdit::singleline(&mut self.font_filter).hint_text("Search fonts").desired_width(w).min_size(egui::vec2(0.0, 26.0)));
            let filter = self.font_filter.trim().to_lowercase();
            let families = self.font_families.clone().unwrap_or_default();
            let shown: Vec<&String> = families.iter().filter(|f| filter.is_empty() || f.to_lowercase().contains(&filter)).collect();
            let mut chosen = None;
            let mut file = false;
            egui::ScrollArea::vertical().id_salt("font_list").min_scrolled_height(260.0).max_height(260.0).auto_shrink([false, true]).show_rows(ui, 26.0, shown.len() + 2, |ui, range| {
                for i in range {
                    match i {
                        0 => {
                            if ui.selectable_label(self.decal_font == Font::Default, "Inter (built in)").clicked() {
                                chosen = Some(Font::Default);
                            }
                        }
                        1 => {
                            if ui.selectable_label(false, "Open a font file…").clicked() {
                                file = true;
                            }
                        }
                        n => {
                            let family = shown[n - 2];
                            if ui.selectable_label(self.decal_font == Font::System(family.clone()), family).clicked() {
                                chosen = Some(Font::System(family.clone()));
                            }
                        }
                    }
                }
            });
            if shown.is_empty() {
                hint(ui, "No font has that in its name");
            }
            if file {
                self.open_font_file();
            }
            if let Some(f) = chosen {
                self.decal_font = f;
                self.font_open = false;
            }
        }
        self.decal_font != was
    }

    /// Pick a font file for the lettering.
    fn open_font_file(&mut self) {
        let path = std::env::var_os("UMBER_FONT_FILE").map(PathBuf::from).or_else(|| self.dialog().set_title("Use a font file").add_filter("Fonts", &["ttf", "otf", "ttc", "woff", "woff2"]).pick_file());
        if let Some(path) = path {
            self.tips.remember_folder(&path);
            self.use_font_file(path);
        }
    }

    /// Letter in the font file `path` from now on: picked, or dropped on the window.
    pub(super) fn use_font_file(&mut self, path: PathBuf) {
        match fonts::pick_file(&path) {
            Ok(family) => {
                self.toast = Some((format!("Lettering in {family}. The Decal tool's Lettering places it"), self.now));
                self.decal_font = Font::File(path);
                self.font_open = false;
                self.font_families = Some(fonts::families());
                // Text already chosen as the decal is set again in it.
                if let decal::Source::Text { text, style, colour, .. } = self.brush.decal.clone() {
                    self.choose_decal(decal::Source::Text { text, style, colour, font: self.decal_font.clone() });
                }
            }
            Err(e) => self.toast = Some((format!("Couldn't use {}: {e:#}", path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())), self.now)),
        }
    }
}
