//! The benchmark: `UMBER_BENCH=out.json umber [model]` runs a scripted session and writes how
//! long each part took, then closes. Start-up, opening the model, the starter materials and
//! their balls on the shelf, the view standing still and turning with every effect on,
//! painting at 2K and 4K with a normal and a big brush, a smart material, Age and Wear, saving,
//! exporting, and memory. Pointer events go in through egui like a mouse would, so painting
//! takes the same path a person's stroke does.
//!
//! `scripts/bench.sh` runs it on a hidden display and prints the numbers; keep each result
//! next to the change it measured so a slowdown shows up as a different number.

use std::time::Instant;

use serde_json::{json, Map, Value};

use super::*;

mod features;

/// When the process began, set first thing in `main`, for the start-up time.
pub static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Frames each timed stretch runs for (the overlay keeps 240).
const FRAMES: u32 = 180;
/// Pointer moves a frame while painting: a pen reports about 200 a second.
const MOVES: usize = 4;
/// Frames a stroke lasts before the pen lifts and the next begins.
const STROKE: u32 = 60;

enum Step {
    Open(PathBuf),
    Wait(u32),
    /// Until every starter material's maps are drawn, from cold.
    Starters,
    /// Every starter material's ball for the shelf, from cold.
    Previews,
    View { name: &'static str, orbit: bool },
    /// The window as `set` leaves it, held still: what the panels cost on their own.
    Panels { name: &'static str, set: fn(&mut UmberApp) },
    /// A figure of eight with the brush at `size`; on the lowest paint layer with `under`
    /// (others composited over it), else the selected one.
    Paint { name: &'static str, size: f32, under: bool, span: f32 },
    /// A command, then frames until whatever it started has finished.
    Run { name: &'static str, cmd: Cmd },
    /// The view drawn again and again off screen, timed as a whole: what a frame costs the
    /// GPU with each effect, free of waiting on the display.
    GpuView(&'static str),
    /// Every texture set composited again and again, timed as a whole.
    GpuComposite(&'static str),
    /// A Placement slider on a fill dragged, the layer that many below the top: each tick lays it
    /// again as the slider does and composites, timed as a whole.
    GpuSlider(&'static str, usize),
    Save,
    /// The project just saved, opened again: how long until it's on screen, and the longest
    /// the window stood still meanwhile.
    OpenProject,
    Export,
    Memory,
    /// New paint layers on the set being painted until it has this many.
    PaintLayers(usize),
    /// The brush's material: the nth starter.
    BrushMaterial(usize),
    /// The view moved this many zoom steps towards the middle of the model.
    Zoom(f32),
    /// The brush moved over the view in a figure of eight without painting, as hovering does.
    Hover { name: &'static str, span: f32 },
    /// The set being painted baked for export at this many times its size, live materials
    /// drawn in (with UMBER_BENCH_SHOT, its maps and the set's own as pictures).
    BakeLive(u32),
    /// A feature timed by `f`, called every frame until it says it has finished (see
    /// [`features::Gesture`]); its numbers go in the report with the frames' own.
    Feature { name: &'static str, f: fn(&mut features::Gesture) -> bool },
}

impl Step {
    fn name(&self) -> &'static str {
        match self {
            Step::Open(_) => "open_model",
            Step::Wait(_) => "wait",
            Step::Starters => "starter_materials_drawn",
            Step::Previews => "shelf_balls",
            Step::View { name, .. } | Step::Paint { name, .. } | Step::Run { name, .. } | Step::Panels { name, .. } => name,
            Step::GpuView(name) | Step::GpuComposite(name) | Step::GpuSlider(name, _) => name,
            Step::Save => "save_project",
            Step::OpenProject => "open_project",
            Step::Export => "export_godot",
            Step::Memory => "memory_mb",
            Step::PaintLayers(_) => "paint_layers",
            Step::Zoom(_) => "zoom",
            Step::BrushMaterial(_) => "brush_material",
            Step::Hover { name, .. } => name,
            Step::BakeLive(_) => "bake_live",
            Step::Feature { name, .. } => name,
        }
    }
}

pub(super) struct Bench {
    out: PathBuf,
    steps: std::collections::VecDeque<Step>,
    /// Frames into the current step, and when it began.
    frames: u32,
    began: Instant,
    report: Map<String, Value>,
    /// For egui at the start of the next frame.
    pub(super) events: Vec<egui::Event>,
    scratch: PathBuf,
    /// Time spent rendering each ball, and the balls still to come.
    previews: (Vec<f32>, Vec<Source>),
    /// What a feature step has found so far, and the frame it finished on (0 while it hasn't).
    extra: Map<String, Value>,
    feature_done: u32,
    first_frame: bool,
    /// When the last frame began, and the longest gap between frames in this step: a freeze.
    last_tick: Instant,
    longest: f32,
    /// Memory after each step.
    rss: Map<String, Value>,
    /// Video memory after each step, as wgpu's allocator and as the driver count it.
    vram: Map<String, Value>,
    driver_vram: Map<String, Value>,
}

impl Bench {
    /// The benchmark, if `UMBER_BENCH` asks for one.
    pub(super) fn from_env(model: Option<PathBuf>) -> Option<Self> {
        let out = PathBuf::from(std::env::var_os("UMBER_BENCH")?);
        let model = model.unwrap_or_else(|| PathBuf::from("assets/practice/chest.glb"));
        let scratch = std::env::temp_dir().join(format!("umber-bench-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&scratch);
        use Step::*;
        // UMBER_BENCH_LIVE=1: only a live material, close up: the view, hovering and painting.
        // Run again with UMBER_LIVE_OFF=1 for the same without it.
        // UMBER_BENCH_STROKE=n: the stroke's material, the nth starter (6 gold, as without it).
        let stroke = std::env::var("UMBER_BENCH_STROKE").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
        // UMBER_BENCH_LIVE=quick: the same without the shelf's balls and the hovering, a minute
        // or two less, for trying a change to how live materials are drawn.
        let quick = std::env::var("UMBER_BENCH_LIVE").is_ok_and(|v| v == "quick");
        let live: Vec<Step> = vec![
            Previews,
            Starters,
            Open(model.clone()),
            Wait(10),
            // UMBER_BENCH_LIVE_TEXTURE=3: the texture at 4K (1 is 1K, 2 is 2K).
            Run { name: "texture_size_live", cmd: Cmd::TextureSize(std::env::var("UMBER_BENCH_LIVE_TEXTURE").ok().and_then(|v| v.parse().ok()).unwrap_or(2)) },
            // Hovering first: the shelf's balls are drawn while the pointer rests, not under it.
            Hover { name: "hover_before_fill", span: 0.3 },
            View { name: "still_before_fill", orbit: false },
            Run { name: "fill_material_layer", cmd: Cmd::FillNewLayer },
            View { name: "still_after_fill", orbit: false },
            Zoom(std::env::var("UMBER_BENCH_ZOOM").ok().and_then(|v| v.parse().ok()).unwrap_or(14.0)),
            Wait(10),
            GpuView("gpu_view_live_close"),
            Hover { name: "hover_live_close", span: 0.3 },
            // A stroke of another live material on a layer of its own, over the first.
            Run { name: "new_paint_layer", cmd: Cmd::NewPaintLayer },
            BrushMaterial(stroke),
            Paint { name: "paint_live_close", size: 64.0, under: false, span: 0.22 },
            GpuView("gpu_view_live_painted"),
            Hover { name: "hover_live_close_after_paint", span: 0.3 },
            BakeLive(2),
        ];
        let steps = [
            Previews,
            Starters,
            Open(model.clone()),
            Wait(10),
            View { name: "view_still", orbit: false },
            View { name: "view_turning", orbit: true },
            // The Materials workspace with every starter on its shelf, then the busiest the
            // window gets: the palette open over the shortcut sheet, back in Paint.
            Panels { name: "ui_materials_shelf", set: |app| app.workspace = Workspace::Materials },
            Panels {
                name: "ui_everything_open",
                set: |app| {
                    app.workspace = Workspace::Paint;
                    app.shortcuts_open = true;
                    app.palette.open = true;
                },
            },
            Panels {
                name: "ui_closed_again",
                set: |app| {
                    app.shortcuts_open = false;
                    app.palette.open = false;
                },
            },
            GpuView("gpu_view"),
            Paint { name: "paint_2k", size: 64.0, under: false, span: 0.22 },
            Paint { name: "paint_2k_big_brush", size: 400.0, under: false, span: 0.22 },
            Run { name: "smart_material", cmd: Cmd::Smart(0) },
            View { name: "view_turning_smart", orbit: true },
            GpuComposite("gpu_composite_2k_smart"),
            Run { name: "fill_material_layer", cmd: Cmd::FillNewLayer },
            Run { name: "material_age_old", cmd: Cmd::MaterialAge(2) },
            Run { name: "material_wear_worn", cmd: Cmd::MaterialWear(2) },
            // UMBER_BENCH_8K=1: the "4K" steps at 8K instead (about 11 GB of video memory).
            Run { name: "texture_size_4k", cmd: Cmd::TextureSize(if std::env::var_os("UMBER_BENCH_8K").is_some() { 4 } else { 3 }) },
            PaintLayers(8),
            // A short stroke, as most are: what its copy of the layer takes.
            Paint { name: "paint_4k_short", size: 64.0, under: false, span: 0.03 },
            Paint { name: "paint_4k", size: 64.0, under: false, span: 0.22 },
            Paint { name: "paint_4k_big_brush", size: 400.0, under: false, span: 0.22 },
            Paint { name: "paint_4k_under_others", size: 64.0, under: true, span: 0.22 },
            View { name: "view_turning_4k_layers", orbit: true },
            GpuComposite("gpu_composite_4k"),
            GpuView("gpu_view_4k_layers"),
            Memory,
            Save,
            OpenProject,
            Export,
        ];
        // UMBER_BENCH_FILLS=n: n material fills at 4K, then the view turning, its GPU time, the
        // composite's and the memory. UMBER_BENCH_UV=1 lays them across the UVs (the fills that
        // are kept as settings); UMBER_LAZY_OFF=1 makes those pixels again, to compare.
        let fills: Vec<Step> = std::env::var("UMBER_BENCH_FILLS").ok().and_then(|v| v.parse::<usize>().ok()).map_or_else(Vec::new, |n| {
            let mut v = vec![Previews, Starters, Open(PathBuf::from(std::env::var("UMBER_BENCH_MODEL").unwrap_or_else(|_| "assets/practice/chest.glb".into()))), Wait(10), Run { name: "texture_size_4k", cmd: Cmd::TextureSize(3) }];
            v.extend((0..n).map(|_| Run { name: "fill_material_layer", cmd: Cmd::FillNewLayer }));
            v.extend([View { name: "view_still", orbit: false }, View { name: "view_turning_fills", orbit: true }, GpuView("gpu_view_fills"), GpuComposite("gpu_composite_fills"), GpuSlider("gpu_slider_top_fill", 0), GpuSlider("gpu_slider_middle_fill", n / 2), Memory]);
            // UMBER_BENCH_HOLD=n: then n frames more before it closes, for a screenshot.
            v.extend(std::env::var("UMBER_BENCH_HOLD").ok().and_then(|h| h.parse().ok()).map(Wait));
            v
        });
        // UMBER_BENCH_FEATURES=1: what the second round of features costs, each with a plain
        // one beside it (radial strokes against a stroke, merging two 4K layers). UMBER_BENCH_UDIM
        // =<model> (scripts/make-udim-test.py writes one): strokes across the border of two tiles.
        // Lazy fills have their own run, UMBER_BENCH_FILLS above.
        let features: Vec<Step> = vec![
            Starters,
            Open(model.clone()),
            Wait(10),
            Paint { name: "paint_2k", size: 64.0, under: false, span: 0.22 },
            Run { name: "radial_6_on", cmd: Cmd::RadialCount(6) },
            Paint { name: "paint_2k_radial_6", size: 64.0, under: false, span: 0.22 },
            Run { name: "radial_off", cmd: Cmd::Radial(Axis::Y) },
            Feature { name: "lasso_big", f: features::big_lasso },
            Feature { name: "lasso_cleared", f: features::clear_selection },
            Feature { name: "smart_mask_slider", f: features::smart_slider },
            Feature { name: "path_commit", f: features::path_commit },
            Feature { name: "text_relayout_after_smudge", f: features::text_relayout },
            Feature { name: "material_tab_ball", f: features::material_ball },
            Run { name: "texture_size_4k", cmd: Cmd::TextureSize(3) },
            PaintLayers(2),
            Paint { name: "paint_4k_short", size: 64.0, under: false, span: 0.03 },
            Run { name: "merge_down_4k", cmd: Cmd::MergeDown },
        ];
        let udim: Vec<Step> = std::env::var_os("UMBER_BENCH_UDIM").map_or_else(Vec::new, |m| {
            vec![
                Starters,
                Open(PathBuf::from(m)),
                Wait(10),
                Paint { name: "paint_udim_border", size: 64.0, under: false, span: 0.3 },
                Paint { name: "paint_udim_border_big_brush", size: 400.0, under: false, span: 0.3 },
            ]
        });
        // UMBER_BENCH_UI=1: only the start and the panels, up to the GPU view.
        let steps = if !fills.is_empty() {
            fills.into_iter().collect()
        } else if !udim.is_empty() {
            udim.into_iter().collect()
        } else if std::env::var_os("UMBER_BENCH_FEATURES").is_some() {
            // UMBER_BENCH_ONLY=smart_mask_slider,path_commit: just these (the opening stays).
            let only = std::env::var("UMBER_BENCH_ONLY").ok();
            features.into_iter().filter(|s| only.as_ref().is_none_or(|o| matches!(s, Starters | Open(_) | Wait(_)) || o.split(',').any(|n| n == s.name()))).collect()
        } else if std::env::var_os("UMBER_BENCH_LIVE").is_some() {
            live.into_iter().filter(|s| !quick || !matches!(s, Previews | Hover { .. } | View { .. } | BakeLive(_))).collect()
        } else if std::env::var_os("UMBER_BENCH_VIEW").is_some() {
            // UMBER_BENCH_VIEW=1: as UI, plus the GPU view step, for timing the view alone.
            // UMBER_BENCH_VIEW=2: up to the second GPU view step (4K, ten layers), and so on.
            let mut left: u32 = std::env::var("UMBER_BENCH_VIEW").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
            let mut v = Vec::new();
            for s in steps {
                let done = matches!(s, GpuView(_)) && {
                    left -= 1;
                    left == 0
                };
                v.push(s);
                if done {
                    break;
                }
            }
            v.into_iter().collect()
        } else if std::env::var_os("UMBER_BENCH_UI").is_some() {
            steps.into_iter().take_while(|s| !matches!(s, GpuView(_))).collect()
        } else {
            steps.into_iter().collect()
        };
        Some(Self {
            out,
            steps,
            frames: 0,
            began: Instant::now(),
            report: Map::new(),
            events: Vec::new(),
            scratch,
            previews: (Vec::new(), Vec::new()),
            extra: Map::new(),
            feature_done: 0,
            first_frame: true,
            last_tick: Instant::now(),
            longest: 0.0,
            rss: Map::new(),
            vram: Map::new(),
            driver_vram: Map::new(),
        })
    }

    fn next(&mut self, app: &mut UmberApp) {
        if let Some(name) = self.steps.front().map(Step::name) {
            self.rss.insert(name.into(), json!(rss_mb()));
            self.vram.insert(name.into(), json!(vram(app).0));
            if let Some(mb) = driver_vram_mb() {
                self.driver_vram.insert(name.into(), json!(mb));
            }
            if let Some(Value::Object(o)) = self.report.get_mut(name) {
                o.insert("longest_frame_ms".into(), json!(round(self.longest)));
            }
        }
        self.longest = 0.0;
        self.steps.pop_front();
        // Kept as it goes, so a step that crashes still leaves the ones before it.
        let mut so_far = self.report.clone();
        so_far.insert("rss_mb_after".into(), Value::Object(self.rss.clone()));
        so_far.insert("vram_mb_after".into(), Value::Object(self.vram.clone()));
        so_far.insert("driver_vram_mb_after".into(), Value::Object(self.driver_vram.clone()));
        let _ = std::fs::write(&self.out, serde_json::to_string_pretty(&Value::Object(so_far)).unwrap_or_default());
        self.frames = 0;
        self.began = Instant::now();
        app.stats.clear();
    }

    fn ms(&self) -> f64 {
        (self.began.elapsed().as_secs_f64() * 1e5).round() / 100.0
    }

    /// Called once a frame, before the panels. Returns false once it's all done.
    pub(super) fn tick(&mut self, app: &mut UmberApp, ctx: &egui::Context) -> bool {
        ctx.request_repaint();
        let gap = self.last_tick.elapsed().as_secs_f32() * 1000.0;
        self.last_tick = Instant::now();
        if self.frames > 0 {
            self.longest = self.longest.max(gap);
            // A frame past 60 fps's budget: say where, so a hitch can be found.
            if gap > 16.7 {
                log::info!("bench: slow frame in {} at frame {}: {gap:.1} ms ({}; balls {})", self.steps.front().map_or("", |s| s.name()), self.frames, app.stats.last_parts(), app.previews_this_frame);
            }
        }
        if self.first_frame {
            self.first_frame = false;
            let since = STARTED.get().map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
            self.report.insert("startup_to_first_frame_ms".into(), json!((since * 100.0).round() / 100.0));
            app.stats.time_hidden();
            self.began = Instant::now();
        }
        let Some(step) = self.steps.front() else {
            self.finish(app);
            return false;
        };
        self.frames += 1;
        match step {
            Step::Wait(n) => {
                if self.frames >= *n {
                    self.next(app);
                }
            }
            Step::Open(path) => {
                let path = path.clone();
                if self.frames == 1 {
                    app.open_now(&path);
                }
                if app.opening.is_some() {
                    return true;
                }
                let tris = app.mesh.as_ref().map_or(0, |m| m.triangle_count());
                self.report.insert(
                    "open_model".into(),
                    json!({ "file": path.display().to_string(), "triangles": tris, "ms": self.ms(), "frames": self.frames }),
                );
                app.workspace = Workspace::Paint;
                app.tool = Tool::Brush;
                app.occlusion = true;
                app.parallax = true;
                self.next(app);
            }
            Step::Starters => {
                let all = materials::Material::ALL;
                let ready = all.iter().filter(|m| materials::ready((**m).into())).count();
                if ready == all.len() {
                    self.report.insert("starter_materials_drawn".into(), json!({ "count": all.len(), "ms": self.ms() }));
                    self.next(app);
                }
            }
            Step::Previews => {
                if self.frames == 1 {
                    app.previews.clear();
                    self.previews = (Vec::new(), materials::Material::ALL.into_iter().map(|m| Source::Material(m.into())).collect());
                }
                // As the shelf asks: every ball each frame, a few rendered a frame.
                let left = std::mem::take(&mut self.previews.1);
                for s in left {
                    let t = Instant::now();
                    let before = app.previews_this_frame;
                    let got = app.material_preview(&s);
                    if app.previews_this_frame > before {
                        self.previews.0.push(t.elapsed().as_secs_f32() * 1000.0);
                    }
                    if got.is_none() {
                        self.previews.1.push(s);
                    }
                }
                if self.previews.1.is_empty() {
                    let each = &self.previews.0;
                    let mean = each.iter().sum::<f32>() / each.len().max(1) as f32;
                    let worst = each.iter().copied().fold(0.0, f32::max);
                    self.report.insert(
                        "shelf_balls".into(),
                        json!({ "count": each.len(), "frames": self.frames, "ms": self.ms(), "each_ms_mean": round(mean), "each_ms_max": round(worst) }),
                    );
                    self.next(app);
                }
            }
            Step::Panels { name, set } => {
                if self.frames == 1 {
                    set(app);
                }
                if self.frames >= FRAMES {
                    let name = *name;
                    self.report.insert(name.into(), app.stats.summary());
                    self.next(app);
                }
            }
            Step::View { name, orbit } => {
                if *orbit {
                    app.camera.turn(6.0, 0.0, app.nav.pivot, app.cam_prefs.turning);
                }
                if self.frames >= FRAMES {
                    let name = *name;
                    self.report.insert(name.into(), app.stats.summary());
                    self.next(app);
                }
            }
            Step::BrushMaterial(n) => {
                let n = *n;
                if self.frames == 1 {
                    app.brush.use_texture = true;
                    app.choose_texture(Source::Material(materials::Material::ALL[n].into()));
                }
                // A few frames for its maps to reach the GPU.
                if self.frames >= 5 {
                    self.next(app);
                }
            }
            Step::BakeLive(times) => {
                let times = *times;
                let i = app.active_set;
                let size = app.sets[i].size * times;
                let ms = gpu_ms(app, 3, |app| {
                    let _ = app.renderer.bake_live(&app.rs.device, &app.rs.queue, i, &app.sets[i], size);
                });
                self.report.insert("bake_live".into(), json!({ "ms": ms, "size": size, "live": app.sets[i].is_live() }));
                if let Some(dir) = std::env::var_os("UMBER_BENCH_SHOT") {
                    let dir = PathBuf::from(dir);
                    let save = |maps: &texset::SetTextures, tag: &str| {
                        for (k, name) in [(0, "colour"), (2, "normal")] {
                            let (n, px) = texset::read_level(&app.rs.device, &app.rs.queue, &maps.outputs[k], 0, 4);
                            if let Some(img) = image::RgbaImage::from_raw(n, n, px) {
                                let _ = img.save(dir.join(format!("bake_{tag}_{name}.png")));
                            }
                        }
                    };
                    if let Some(baked) = app.renderer.bake_live(&app.rs.device, &app.rs.queue, i, &app.sets[i], size) {
                        save(&baked, "live");
                    }
                    save(&app.sets[i].maps(), "texels");
                }
                self.next(app);
            }
            Step::Zoom(steps) => {
                let steps = *steps;
                app.camera.zoom(steps, None);
                self.next(app);
            }
            Step::Hover { name, span } => {
                let (rect, _) = app.view;
                let c = rect.center();
                let r = rect.width().min(rect.height()) * *span;
                for j in 0..MOVES {
                    let t = (self.frames as usize * MOVES + j) as f32 * std::f32::consts::TAU / (STROKE as f32 * MOVES as f32);
                    self.events.push(egui::Event::PointerMoved(Pos2::new(c.x + r * t.sin(), c.y + r * 0.6 * (2.0 * t).sin())));
                }
                if self.frames >= FRAMES {
                    let name = *name;
                    self.report.insert(name.into(), app.stats.summary());
                    self.next(app);
                }
            }
            Step::Paint { name, size, under, span } => {
                let (rect, _) = app.view;
                if self.frames == 1 {
                    app.brush_engine.counts = Default::default();
                    app.brush.size = *size;
                    app.tool = Tool::Brush;
                    if *under
                        && let Some(set) = app.sets.get_mut(app.active_set)
                        && let Some(i) = set.layers.iter().position(|l| l.is_paint())
                    {
                        set.selected = i;
                    }
                }
                let c = rect.center();
                let r = rect.width().min(rect.height()) * *span;
                // A figure of eight over the middle of the view, a few moves a frame.
                let at = |k: f32| {
                    let t = k * std::f32::consts::TAU / (STROKE as f32 * MOVES as f32) * 1.5;
                    Pos2::new(c.x + r * t.sin(), c.y + r * 0.6 * (2.0 * t).sin())
                };
                let k = (self.frames - 1) % STROKE;
                let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                if k == 0 {
                    let p = at(0.0);
                    self.events.push(egui::Event::PointerMoved(p));
                    self.events.push(button(p, true));
                } else {
                    for j in 0..MOVES {
                        self.events.push(egui::Event::PointerMoved(at((k as usize * MOVES + j) as f32)));
                    }
                    if k == STROKE - 1 {
                        self.events.push(button(at((k as usize * MOVES + MOVES - 1) as f32), false));
                    }
                }
                if self.frames >= FRAMES {
                    let name = *name;
                    let mut s = app.stats.summary();
                    s["brush_px"] = json!(size);
                    s["texture"] = json!(app.sets.get(app.active_set).map_or(0, |s| s.size));
                    // How many of the texture's tiles each stroke copied, and painted.
                    let c = app.brush_engine.counts;
                    let per = |n: u64| round(n as f32 / c.strokes.max(1) as f32);
                    s["stroke_tiles"] = json!({ "strokes": c.strokes, "of": c.of, "copied_mean": per(c.copied), "copied_max": c.most_copied, "painted_mean": per(c.painted), "missed": c.missed, "copy_mb_max": c.most_bytes >> 20 });
                    self.report.insert(name.into(), s);
                    self.next(app);
                }
            }
            Step::Feature { name, f } => {
                let (name, f) = (*name, *f);
                let (rect, _) = app.view;
                if self.feature_done == 0 {
                    if f(&mut features::Gesture { app, events: &mut self.events, frame: self.frames, rect, out: &mut self.extra }) {
                        self.feature_done = self.frames;
                    }
                    return true;
                }
                // Finished: a few frames more for whatever it started to settle.
                let busy = app.weathering.is_some() || app.baking.is_some() || app.smart_job.is_some() || app.resizing.is_some();
                if !busy && self.frames > self.feature_done + 3 {
                    let mut s = app.stats.summary();
                    features::finish(&mut self.extra);
                    if let Value::Object(o) = &mut s {
                        o.extend(std::mem::take(&mut self.extra));
                    }
                    self.report.insert(name.into(), s);
                    self.feature_done = 0;
                    self.next(app);
                }
            }
            Step::Run { name, cmd } => {
                let (name, cmd) = (*name, *cmd);
                // A material layer needs the brush's material on the GPU first, as picking it
                // from the shelf would leave it; the command runs a few frames later.
                let run_at = if cmd == Cmd::FillNewLayer { 5 } else { 1 };
                if cmd == Cmd::FillNewLayer && self.frames == 1 {
                    app.brush.use_texture = true;
                    if std::env::var_os("UMBER_BENCH_UV").is_some() {
                        app.brush.projection = crate::brush_texture::Projection::Uv;
                    }
                    // UMBER_BENCH_MATERIAL=n: the nth starter (0 steel, 3 rust, 8 concrete).
                    let n = std::env::var("UMBER_BENCH_MATERIAL").ok().and_then(|v| v.parse().ok()).unwrap_or(0usize);
                    app.choose_texture(Source::Material(materials::Material::ALL[n.min(materials::Material::ALL.len() - 1)].into()));
                }
                if self.frames < run_at {
                    return true;
                }
                if self.frames == run_at {
                    self.began = Instant::now();
                    self.longest = 0.0;
                    let t = Instant::now();
                    match app.unavailable(cmd) {
                        None => app.run(cmd),
                        Some(why) => log::warn!("bench: {name} unavailable: {why}"),
                    }
                    self.report.insert(name.into(), json!({ "run_ms": round(t.elapsed().as_secs_f32() * 1000.0) }));
                    return true;
                }
                // Settled once nothing is drawing on a worker and a few frames have passed.
                let busy = app.weathering.is_some() || app.save_job.is_some() || app.export_job.is_some() || app.baking.is_some() || app.smart_job.is_some() || app.resizing.is_some();
                if !busy && self.frames > run_at + 3 {
                    let ms = self.ms();
                    if let Some(Value::Object(o)) = self.report.get_mut(name) {
                        o.insert("until_settled_ms".into(), json!(ms));
                        o.insert("frames".into(), json!(self.frames - run_at));
                    }
                    self.next(app);
                }
            }
            Step::GpuView(name) => {
                let name = *name;
                if let Some((params, size)) = app.bench_frame.clone() {
                    let mut out = Map::new();
                    let variants: [(&str, fn(&mut FrameParams)); 8] = [
                        ("everything", |_| {}),
                        ("no_contact_shading", |p| p.occlusion = false),
                        ("no_parallax", |p| p.relief = 0.0),
                        ("light_rig_not_hdri", |p| p.light.env = false),
                        ("wireframe", |p| p.wireframe = 0.6),
                        ("solo_roughness", |p| p.view_mode = ViewMode::Roughness),
                        ("normals_view", |p| p.view_mode = ViewMode::Normals),
                        ("bare", |p| {
                            p.occlusion = false;
                            p.relief = 0.0;
                            p.light.env = false;
                        }),
                    ];
                    // UMBER_BENCH_VARIANTS=everything,no_parallax: only these, to save time.
                    let only = std::env::var("UMBER_BENCH_VARIANTS").ok();
                    for (label, change) in variants {
                        if only.as_ref().is_some_and(|o| !o.split(',').any(|n| n == label)) {
                            continue;
                        }
                        let mut p = params.clone();
                        change(&mut p);
                        out.insert(label.into(), json!(gpu_ms(app, 40, |app| {
                            app.renderer.render(&app.rs, size, &p);
                        })));
                        // Where it goes: each timed pass's GPU time in one frame (a few, the median kept).
                        let mut runs: Vec<Vec<(&'static str, f64)>> = Vec::new();
                        for _ in 0..5 {
                            crate::stats::pass_times(&app.rs.device, &app.rs.queue);
                            app.renderer.render(&app.rs, size, &p);
                            runs.push(crate::stats::pass_times(&app.rs.device, &app.rs.queue));
                        }
                        let mut parts = Map::new();
                        for (pass, _) in runs.last().cloned().unwrap_or_default() {
                            let mut ms: Vec<f64> = runs.iter().filter_map(|r| r.iter().find(|(l, _)| *l == pass).map(|(_, t)| *t)).collect();
                            ms.sort_by(f64::total_cmp);
                            parts.insert(pass.into(), json!(round(ms[ms.len() / 2] as f32)));
                        }
                        out.insert(format!("{label}_passes"), Value::Object(parts));
                    }
                    // UMBER_BENCH_SHOT=dir: the view as timed, as dir/<step>.png, to compare by eye.
                    if let Some(dir) = std::env::var_os("UMBER_BENCH_SHOT") {
                        let px = app.renderer.render_offscreen(&app.rs, size, &params, Some(pal().viewport));
                        app.renderer.release_offscreen(&app.rs);
                        if let Some(img) = image::RgbaImage::from_raw(size[0], size[1], px) {
                            let _ = img.save(PathBuf::from(dir).join(format!("{name}.png")));
                        }
                    }
                    out.insert("pixels".into(), json!(format!("{}x{}", size[0], size[1])));
                    out.insert("triangles".into(), json!(app.mesh.as_ref().map_or(0, |m| m.triangle_count())));
                    self.report.insert(name.into(), Value::Object(out));
                }
                self.next(app);
            }
            Step::GpuComposite(name) => {
                let name = *name;
                let layers: usize = app.sets.iter().map(|s| s.layers.len()).sum();
                let ms = gpu_ms(app, 20, |app| {
                    for set in &mut app.sets {
                        set.touch();
                        app.compositor.update(&app.rs.device, &app.rs.queue, set);
                    }
                });
                // As a stroke on the selected layer sees it, when that's the top of the stack.
                let top_ms = gpu_ms(app, 20, |app| {
                    let set = &mut app.sets[app.active_set];
                    let layer = set.selected;
                    set.paint_touch(layer);
                    app.compositor.update(&app.rs.device, &app.rs.queue, set);
                });
                let quick = app.compositor.only_top;
                let size = app.sets.first().map_or(0, |s| s.size);
                self.report.insert(name.into(), json!({ "ms": ms, "painting_top_ms": top_ms, "painting_top_quick": quick, "layers": layers, "sets": app.sets.len(), "texture": size }));
                self.next(app);
            }
            Step::GpuSlider(name, below) => {
                let (name, below) = (*name, *below);
                let set = app.active_set;
                let Some(at) = app.sets.get(set).and_then(|s| s.layers.len().checked_sub(1 + below)) else {
                    self.next(app);
                    return true;
                };
                app.sets[set].selected = at;
                let mut tick = 0;
                let ms = gpu_ms(app, 20, |app| {
                    tick += 1;
                    let set = app.active_set;
                    if let Some(texture) = app.sets[set].layers[at].placed.as_mut().and_then(|p| p.paint.texture.as_mut()) {
                        texture.rotation = (tick % 90) as f32 * 0.01;
                    }
                    // What the Placement sliders do: a fill laid from its settings is laid again by
                    // the compositor, one with pixels has them painted again.
                    app.relay_placed(None);
                    app.compositor.update(&app.rs.device, &app.rs.queue, &mut app.sets[set]);
                });
                let resumed = app.compositor.resumed;
                self.report.insert(name.into(), json!({ "ms": ms, "resumed": resumed, "layer": at }));
                self.next(app);
            }
            Step::Save => {
                if self.frames == 1 {
                    app.project_path = Some(self.scratch.join(format!("bench.{}", project::EXTENSION)));
                    app.save(false);
                } else if app.save_job.is_none() {
                    let size = app.project_path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
                    self.report.insert("save_project".into(), json!({ "ms": self.ms(), "frames": self.frames, "bytes": size }));
                    self.next(app);
                }
            }
            Step::OpenProject => {
                if self.frames == 1 {
                    let Some(path) = app.project_path.clone() else {
                        self.next(app);
                        return true;
                    };
                    app.open_now(&path);
                } else if app.opening.is_none() {
                    let layers = app.sets.iter().map(|s| s.layers.len()).sum::<usize>();
                    self.report.insert("open_project".into(), json!({ "ms": self.ms(), "frames": self.frames, "layers": layers }));
                    self.next(app);
                }
            }
            Step::Export => {
                if self.frames == 1 {
                    app.export_dir = Some(self.scratch.join("export"));
                    let _ = std::fs::create_dir_all(self.scratch.join("export"));
                    app.export_to_godot();
                } else if app.export_job.is_none() {
                    self.report.insert("export_godot".into(), json!({ "ms": self.ms(), "frames": self.frames }));
                    self.next(app);
                }
            }
            Step::PaintLayers(n) => {
                let n = *n;
                let paint_layers = |app: &UmberApp| app.sets.get(app.active_set).map_or(0, |s| s.layers.iter().filter(|l| l.is_paint()).count());
                if paint_layers(app) < n && self.frames < 100 {
                    app.run(Cmd::NewPaintLayer);
                    return true;
                }
                self.report.insert("paint_layers".into(), json!({ "paint_layers": paint_layers(app) }));
                self.next(app);
            }
            Step::Memory => {
                let m = app.memory();
                let mb = |b: u64| (b as f64 / 1048576.0).round();
                self.report.insert(
                    "memory_mb".into(),
                    json!({ "layers": mb(m.layers), "maps": mb(m.maps), "undo": mb(m.undo), "undo_ram": mb(m.undo_ram), "process_rss": rss_mb(), "process_peak_rss": peak_rss_mb(), "vram": vram(app).0 }),
                );
                self.report.insert("vram_by_label_mb".into(), vram(app).1);
                if let Some(r) = app.rs.device.generate_allocator_report() {
                    self.report.insert("vram_reserved_mb".into(), json!((r.total_reserved_bytes >> 20) as f64));
                    // Blocks with room to spare: what's reserved but not used, and what's in them.
                    let mut slack: Vec<(u64, String)> = r
                        .blocks
                        .iter()
                        .map(|b| {
                            let used: u64 = r.allocations[b.allocations.clone()].iter().map(|a| a.size).sum();
                            let names: std::collections::BTreeSet<&str> = r.allocations[b.allocations.clone()].iter().map(|a| a.name.as_str()).collect();
                            (b.size - used, format!("{} MB block: {}", b.size >> 20, names.into_iter().collect::<Vec<_>>().join(", ")))
                        })
                        .filter(|(free, _)| *free > 4 << 20)
                        .collect();
                    slack.sort_by_key(|(f, _)| std::cmp::Reverse(*f));
                    let slack: Map<String, Value> = slack.into_iter().take(12).enumerate().map(|(i, (f, what))| (format!("{i:02} {what}"), json!((f >> 20) as f64))).collect();
                    self.report.insert("vram_slack_mb".into(), Value::Object(slack));
                }
                self.next(app);
            }
        }
        true
    }

    fn finish(&mut self, app: &mut UmberApp) {
        self.report.insert("rss_mb_after".into(), Value::Object(std::mem::take(&mut self.rss)));
        self.report.insert("vram_mb_after".into(), Value::Object(std::mem::take(&mut self.vram)));
        self.report.insert("driver_vram_mb_after".into(), Value::Object(std::mem::take(&mut self.driver_vram)));
        self.report.insert("gpu".into(), json!(app.rs.adapter.get_info().name));
        let text = serde_json::to_string_pretty(&Value::Object(std::mem::take(&mut self.report))).unwrap_or_default();
        if let Err(e) = std::fs::write(&self.out, &text) {
            log::error!("couldn't write the benchmark to {}: {e}", self.out.display());
        }
        println!("{text}");
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

/// Milliseconds `f` takes the GPU, on average over `n` runs back to back with nothing else
/// queued, so the GPU runs flat out at its full clocks.
fn gpu_ms(app: &mut UmberApp, n: u32, mut f: impl FnMut(&mut UmberApp)) -> f64 {
    let wait = |app: &UmberApp| {
        let _ = app.rs.device.poll(wgpu::PollType::wait_indefinitely());
    };
    // Unmeasured first, until it takes the same time twice running: a card that has been idle
    // sits at a low clock and takes a second or so of work to come up, and what is measured
    // first would be that, not the work (a view that takes 0.45 ms read 2 to 4 ms).
    let warm = Instant::now();
    let mut last = f32::MAX;
    while warm.elapsed().as_millis() < 4000 {
        let t = Instant::now();
        for _ in 0..n.min(10) {
            f(app);
        }
        wait(app);
        let ms = t.elapsed().as_secs_f32();
        if warm.elapsed().as_millis() > 300 && ms > last * 0.85 {
            break;
        }
        last = ms;
    }
    // Then three runs of `n`, the middle one kept, so one stall (another program on the card) doesn't show.
    let mut runs = [0.0f32; 3];
    for run in &mut runs {
        let t = Instant::now();
        for _ in 0..n {
            f(app);
        }
        wait(app);
        *run = t.elapsed().as_secs_f32() * 1000.0 / n as f32;
    }
    runs.sort_by(f32::total_cmp);
    round(runs[1])
}

/// Video memory wgpu has allocated, in MB, and the biggest users by label.
fn vram(app: &UmberApp) -> (f64, Value) {
    let Some(r) = app.rs.device.generate_allocator_report() else { return (0.0, Value::Null) };
    let mut by: std::collections::HashMap<&str, u64> = Default::default();
    for a in &r.allocations {
        *by.entry(a.name.as_str()).or_default() += a.size;
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    let top: Map<String, Value> = by.into_iter().take(20).map(|(n, b)| (n.to_owned(), json!((b >> 20) as f64))).collect();
    ((r.total_allocated_bytes >> 20) as f64, Value::Object(top))
}

/// Video memory this process holds as NVIDIA's driver counts it, which includes what wgpu's
/// allocator report leaves out. `None` without nvidia-smi.
fn driver_vram_mb() -> Option<f64> {
    let out = std::process::Command::new("nvidia-smi").args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]).output().ok()?;
    let me = std::process::id().to_string();
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
        let (pid, mb) = l.split_once(',')?;
        (pid.trim() == me).then(|| mb.trim().parse().ok()).flatten()
    })
}

fn round(v: f32) -> f64 {
    (v as f64 * 100.0).round() / 100.0
}

fn status_kb(field: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(field)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0.0)
}

fn rss_mb() -> f64 {
    (status_kb("VmRSS:") / 1024.0).round()
}

fn peak_rss_mb() -> f64 {
    (status_kb("VmHWM:") / 1024.0).round()
}
