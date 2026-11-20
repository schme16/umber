//! Umber: GPU-accelerated UV unwrapping and texture/material painting.

mod app;
mod bake;
mod brush;
mod brush_texture;
mod brush_tip;
mod camera;
mod commands;
mod decal;
mod export;
mod formats;
mod generators;
mod graph;
mod help;
mod history;
mod maps;
mod library;
mod materials;
mod icons;
mod mesh;
mod pen;
mod project;
mod renderer;
mod selection;
mod stats;
mod texset;
mod texture_set;
mod theme;
mod unwrap;
mod widgets;

/// eframe's GPU setup, plus timestamp queries where the adapter has them, so the F3 overlay
/// can time each pass.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
    let mut options = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut desc = base(adapter);
            desc.required_features |= stats::wanted_features(adapter);
            desc
        });
    }
    options
}

/// The app icon on the window, for taskbars and Alt+Tab.
fn window_icon() -> egui::IconData {
    let png = include_bytes!("../assets/icon/umber-256.png");
    match image::load_from_memory_with_format(png, image::ImageFormat::Png) {
        Ok(img) => {
            let img = img.into_rgba8();
            egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
        }
        Err(_) => egui::IconData::default(),
    }
}

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("umber=info,wgpu=warn"))
        .init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Umber")
            .with_app_id("umber")
            .with_inner_size([1600.0, 1000.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true)
            .with_icon(window_icon()),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_options(),
        // Ctrl+C, X and V arrive as keys, so they copy and paste paint even with nothing on
        // the system clipboard; text fields get them back through the app (see handle_shortcuts).
        clipboard_shortcuts: false,
        ..Default::default()
    };

    let initial_file = std::env::args().nth(1).map(std::path::PathBuf::from);

    eframe::run_native(
        "Umber",
        options,
        Box::new(move |cc| Ok(Box::new(app::UmberApp::new(cc, initial_file)))),
    )
}
