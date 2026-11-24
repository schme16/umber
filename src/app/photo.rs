//! The app's side of Material from a photo: picking the photo, drawing the panel, and what
//! happens when the material has been added. The work itself is in [`crate::photo_material`].
//!
//! `UMBER_PHOTO_FILE` presets the photo, so the picker doesn't open on the real desktop
//! during captures and tests.

use super::*;

impl UmberApp {
    /// Open the panel on a photo (asking for one first), or close it when it's open.
    pub(super) fn photo_material_toggle(&mut self) {
        if self.photo.is_open() {
            self.photo.close();
            return;
        }
        let preset = std::env::var_os("UMBER_PHOTO_FILE").map(PathBuf::from);
        let picked = preset.or_else(|| {
            let mut dialog = self.dialog().set_title("Pick a photo to make a material from").add_filter("Photos", &["jpg", "jpeg", "png", "webp", "tga"]);
            if let Some(dir) = self.start_folder() {
                dialog = dialog.set_directory(dir);
            }
            dialog.pick_file()
        });
        let Some(path) = picked else { return };
        if let Err(e) = self.photo.open(&path) {
            self.toast = Some((format!("Couldn't open that photo: {e:#}"), self.now));
        }
    }

    /// Draw the panel when it's open, and deal with a finished Add.
    pub(super) fn photo_panel(&mut self, ctx: &egui::Context, vp: Rect) {
        let Some(done) = self.photo.show(ctx, vp, &self.my_materials, self.mesh.is_some()) else { return };
        match done.result {
            Ok(saved) => {
                self.my_materials = library::load();
                self.toast = Some((format!("Added {} to your materials (Materials workspace, under Yours).", saved.name), self.now));
                if done.fill
                    && let Some(path) = saved.maps_path()
                {
                    self.choose_texture(Source::File(path));
                    self.fill_new_layer();
                    // The layer goes by the material's name, not its colour map's file.
                    if let Some(layer) = self.sets.get_mut(self.active_set).and_then(|s| s.layers.get_mut(s.selected)) {
                        layer.name = saved.name.clone();
                    }
                }
            }
            Err(e) => self.toast = Some((format!("Couldn't make the material: {e:#}"), self.now)),
        }
    }
}
