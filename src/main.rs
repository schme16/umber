//! Umber: GPU-accelerated UV unwrapping and texture/material painting.

mod abr;
mod app;
mod bake;
mod bridge;
mod brush;
mod brush_texture;
mod brush_preset;
mod brush_tip;
mod camera;
mod cli;
mod cc0;
mod cc0_browser;
mod commands;
mod decal;
mod decal_library;
mod disk_cache;
mod export;
mod fbx;
mod fbx_rig;
mod fonts;
mod formats;
mod generators;
mod gltf_keep;
mod graph;
mod graph_gpu;
mod help;
mod ibl;
mod highpoly;
mod remodel;
mod history;
mod maps;
mod catalogue;
mod layer_merge;
mod library;
mod live;
#[cfg(test)]
mod lay_tests;
#[cfg(test)]
mod udim_tests;
#[cfg(test)]
mod grain_tests;
mod material_maker;
mod materials;
mod icons;
mod import_maps;
mod mesh;
mod palette;
mod parts;
mod path_tool;
mod picture_ops;
mod photo_material;
mod pen;
mod pick;
mod practice;
mod project;
mod psd;
mod psd_stack;
mod render_out;
mod renderer;
mod selection;
mod smart;
mod smart_mask;
mod smart_recipe;
mod ssao;
mod starters;
mod stencil;
#[cfg(test)]
mod starter_build;
mod stats;
mod texset;
mod texture_set;
mod theme;
mod unwrap;
mod uv_edit;
mod uv_solve;
mod uv_cut;
mod uv_hide;
mod tiles;
mod udim;
mod uv_stack;
mod widget_names;
mod widgets;

/// eframe's GPU setup, plus timestamp queries where the adapter has them, so the F3 overlay
/// can time each pass.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
    let mut options = WgpuConfiguration::default();
    // The benchmark runs flat out, so frame times are throughput and the GPU isn't idling at
    // its lowest clocks between frames.
    if std::env::var_os("UMBER_BENCH").is_some() {
        options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut desc = base(adapter);
            desc.required_features |= stats::wanted_features(adapter) | live::wanted_features(adapter);
            texset::raise_limits(adapter, &mut desc.required_limits);
            live::raise_limits(adapter, &mut desc.required_limits);
            // Small memory blocks. Layers (64 to 128 MB each at 4K) get memory of their own,
            // and the many small things (egui's buffers, brush textures, SSAO) share blocks
            // that big ones would leave mostly empty: 4 to 16 MB blocks waste about 600 MB less
            // than wgpu's default 128 to 256 MB.
            desc.memory_hints = eframe::wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: (4 << 20)..(16 << 20) };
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
    let _ = app::STARTED.set(std::time::Instant::now());
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("umber=info,wgpu=warn"))
        .init();

    let mut options = eframe::NativeOptions {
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

    // `umber --import-decals <folder>` adds a pack to Your decals without opening a window.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--import-decals") {
        let Some(folder) = args.get(2) else {
            eprintln!("usage: umber --import-decals <folder>");
            std::process::exit(2);
        };
        let started = std::time::Instant::now();
        match decal_library::import(std::path::Path::new(folder), &Default::default()) {
            Ok(r) => {
                println!(
                    "Added {} decals to {} in {:.0} s: {:.1} GB read, {:.0} MB kept.",
                    r.added,
                    r.pack,
                    started.elapsed().as_secs_f32(),
                    r.bytes_in as f64 / 1e9,
                    r.bytes_out as f64 / 1e6
                );
                for (name, why) in &r.failed {
                    println!("  couldn't add {name}: {why}");
                }
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("couldn't add the decals: {e:#}");
                std::process::exit(1);
            }
        }
    }
    let mut initial_file = args.get(1).map(std::path::PathBuf::from);
    let mut export = None;
    match cli::parse(&args[1..]) {
        Err(e) => {
            eprintln!("{e}\n{}", cli::USAGE);
            std::process::exit(2);
        }
        Ok(Some(cli::Command::Send(send))) => match bridge::send(&send.file, send.mode) {
            Ok(true) => {
                println!("Sent {} to the running Umber.", send.file.display());
                std::process::exit(0);
            }
            // None running: start one on the file.
            Ok(false) => initial_file = Some(send.file),
            Err(e) => {
                eprintln!("couldn't send {}: {e:#}", send.file.display());
                std::process::exit(1);
            }
        },
        Ok(Some(cli::Command::Export(e))) => {
            // No window to look at: it opens the project, writes the export and exits.
            options.viewport = options.viewport.with_visible(false);
            initial_file = Some(e.project.clone());
            export = Some(e);
        }
        Ok(None) => {}
    }

    eframe::run_native(
        "Umber",
        options,
        Box::new(move |cc| {
            let mut app = app::UmberApp::new(cc, initial_file);
            if let Some(e) = export {
                app.export_from_command_line(e);
            }
            Ok(Box::new(app))
        }),
    )
}
