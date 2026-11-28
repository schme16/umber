//! What the benchmark times for the features added after the first performance review: a big
//! lasso, a smart mask's sliders, a path set down, text drawn again after a smudge, the
//! Material tab's ball while a slider is held. Each is a [`Gesture`] function called once a
//! frame until it returns true; pointer events go in the way a hand's would, and work with no
//! pointer (a slider's change, a set-down) is timed where it is called.
//!
//! `UMBER_BENCH_FEATURES=1` runs them (see `Bench::from_env`).

use super::*;

/// What a [`Step::Feature`] gets each frame: the app, a way to feed it pointer events, how far
/// into the step it is, and where to write numbers that go into the step's report.
pub(super) struct Gesture<'a> {
    pub(super) app: &'a mut UmberApp,
    pub(super) events: &'a mut Vec<egui::Event>,
    /// Frames into the step: 1 on the first.
    pub(super) frame: u32,
    /// The viewport.
    pub(super) rect: Rect,
    pub(super) out: &'a mut Map<String, Value>,
}

impl Gesture<'_> {
    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
    }

    /// A point on an ellipse round the middle of the view, `r` of its short side across, `k` of
    /// `of` of the way round.
    fn round(&self, r: f32, k: f32, of: f32) -> Pos2 {
        let t = k * std::f32::consts::TAU / of;
        let c = self.rect.center();
        let r = self.rect.width().min(self.rect.height()) * r;
        Pos2::new(c.x + r * t.cos(), c.y + r * 0.8 * t.sin())
    }

    /// Run `f`, then wait for the GPU, and put how long it took, in ms, under `key`.
    fn timed<T>(&mut self, key: &str, f: impl FnOnce(&mut UmberApp) -> T) -> T {
        let t = Instant::now();
        let v = f(self.app);
        let _ = self.app.rs.device.poll(wgpu::PollType::wait_indefinitely());
        self.out.insert(key.into(), json!(round(t.elapsed().as_secs_f32() * 1000.0)));
        v
    }
}

/// The middle and the worst of some times, in ms.
fn spread(ms: &mut [f32]) -> Value {
    ms.sort_by(f32::total_cmp);
    json!({ "median": round(ms.get(ms.len() / 2).copied().unwrap_or(0.0)), "max": round(ms.last().copied().unwrap_or(0.0)), "n": ms.len() })
}

/// Frames a drag takes in the lasso, and points a frame.
const LASSO_FRAMES: u32 = 40;
const LASSO_MOVES: u32 = 12;

/// A freehand lasso round nearly the whole view, hundreds of points long, then let go: what
/// closing it and making its selection takes (the longest frame in the report is that).
pub(super) fn big_lasso(g: &mut Gesture) -> bool {
    let at = |g: &Gesture, k: u32| g.round(0.47, k as f32, (LASSO_FRAMES * LASSO_MOVES) as f32);
    match g.frame {
        1 => {
            g.app.tool = Tool::Select;
            g.app.brush.select_shape = Shape::Lasso;
            let p = at(g, 0);
            g.events.push(egui::Event::PointerMoved(p));
            g.button(p, true);
        }
        f if f <= LASSO_FRAMES => {
            for j in 0..LASSO_MOVES {
                let p = at(g, (f - 1) * LASSO_MOVES + j);
                g.events.push(egui::Event::PointerMoved(p));
            }
        }
        f if f == LASSO_FRAMES + 1 => {
            let p = at(g, LASSO_FRAMES * LASSO_MOVES);
            g.button(p, false);
        }
        f => return f >= LASSO_FRAMES + 6,
    }
    false
}

/// Strokes with the Select tool put away: the brush again, nothing selected.
pub(super) fn clear_selection(g: &mut Gesture) -> bool {
    g.app.tool = Tool::Brush;
    g.app.run(Cmd::Deselect);
    g.frame >= 3
}

/// A smart mask made on the selected layer, then its sliders moved one tick after another, each
/// working the mask out again as a held slider does (at most ten times a second in the app; this
/// is the cost of one, on the GPU's queue and back).
pub(super) fn smart_slider(g: &mut Gesture) -> bool {
    const TICKS: u32 = 24;
    let selected = |app: &UmberApp| app.sets.get(app.active_set).map(|s| (app.active_set, s.selected));
    match g.frame {
        1 => {
            g.app.tool = Tool::Brush;
            g.app.run(Cmd::MaskFrom(bake::MaskFrom::Edges));
            return false;
        }
        f if f > 4000 => return true,
        _ => {}
    }
    let Some((set, layer)) = selected(g.app) else { return true };
    // Until it has baked and the mask is there.
    if g.app.sets[set].layers.get(layer).is_none_or(|l| l.smart.is_none()) {
        return false;
    }
    if !g.out.contains_key("mask_made_after_frames") {
        g.out.insert("mask_made_after_frames".into(), json!(g.frame));
    }
    let tick = g.out.get("ticks_done").and_then(Value::as_u64).unwrap_or(0) as u32;
    if tick >= TICKS * 2 {
        return true;
    }
    // The first half moves Amount alone; the second has Spread, Breakup and Blur on as well.
    if tick == TICKS {
        if let Some(sm) = g.app.sets[set].layers[layer].smart.as_mut() {
            sm.recipe.spread = 8.0;
            sm.recipe.breakup = 0.5;
            sm.recipe.blur = 6.0;
        }
    }
    if let Some(sm) = g.app.sets[set].layers[layer].smart.as_mut() {
        sm.recipe.amount = ((tick % TICKS) as f32 / TICKS as f32 - 0.5) * 0.6;
    }
    let t = Instant::now();
    g.app.refresh_smart(set, layer);
    let ms = t.elapsed().as_secs_f32() * 1000.0;
    let key = if tick < TICKS { "amount_ticks_ms" } else { "all_sliders_ticks_ms" };
    let mut all: Vec<f32> = g.out.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_f64().map(|v| v as f32)).collect()).unwrap_or_default();
    all.push(ms);
    g.out.insert(key.into(), json!(all));
    g.out.insert("ticks_done".into(), json!(tick + 1));
    false
}

/// Reduce the lists `smart_slider` kept to a middle and a worst.
pub(super) fn finish(out: &mut Map<String, Value>) {
    for key in ["amount_ticks_ms", "all_sliders_ticks_ms"] {
        if let Some(a) = out.get(key).and_then(Value::as_array) {
            let mut ms: Vec<f32> = a.iter().filter_map(|v| v.as_f64().map(|v| v as f32)).collect();
            out.insert(key.into(), spread(&mut ms));
        }
    }
}

/// A path of six corners clicked in, then set down: the click frames are the report, and the
/// set-down (the stroke ended, its undo step made, its path kept as an object) is `set_down_ms`.
pub(super) fn path_commit(g: &mut Gesture) -> bool {
    let corners = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    match g.frame {
        1 => {
            g.app.tool = Tool::Path;
            g.app.brush.size = 64.0;
            g.app.brush.path_keep = true;
        }
        f if f >= 3 && f < 3 + corners.len() as u32 * 2 => {
            let i = ((f - 3) / 2) as usize;
            let p = g.round(0.3, corners[i] * 0.9, 6.0);
            if (f - 3) % 2 == 0 {
                g.events.push(egui::Event::PointerMoved(p));
                g.button(p, true);
            } else {
                g.button(p, false);
            }
        }
        f if f == 3 + corners.len() as u32 * 2 + 3 => {
            let open = g.app.path.is_some();
            g.out.insert("path_open".into(), json!(open));
            g.timed("set_down_ms", |app| app.set_down_path());
        }
        f => return f >= 3 + corners.len() as u32 * 2 + 8,
    }
    false
}

/// Lettering drawn afresh after it has been smudged and blurred: the text's picture made, the
/// strokes run over it again, and the picture sent to the GPU, which is what retyping a text with
/// strokes on it does (`sync_decal_picture`).
pub(super) fn text_relayout(g: &mut Gesture) -> bool {
    if g.frame < 3 {
        return false;
    }
    let source = decal::Source::Text { text: "WARNING 1234".into(), style: decal::TextStyle::Stencil, colour: [230, 200, 40], font: g.app.decal_font.clone() };
    let mut ops = Vec::new();
    for (i, kind) in [picture_ops::Kind::Smudge, picture_ops::Kind::Blur, picture_ops::Kind::Smudge, picture_ops::Kind::Erase, picture_ops::Kind::Smudge].into_iter().enumerate() {
        let mut op = picture_ops::Op::new(kind, 0.06, 0.8, 0.5, [255, 255, 255]);
        op.points = (0..60).map(|k| [0.05 + k as f32 / 70.0, 0.1 + 0.05 * i as f32 + 0.02 * (k as f32 * 0.4).sin()]).collect();
        ops.push(op);
    }
    let (mut made, mut run, mut sent) = (Vec::new(), Vec::new(), Vec::new());
    let mut size = [0u32; 2];
    for _ in 0..9 {
        let t = Instant::now();
        let Ok(mut px) = decal::pixels(&source) else { return true };
        made.push(t.elapsed().as_secs_f32() * 1000.0);
        size = [px.colour.width, px.colour.height];
        let t = Instant::now();
        picture_ops::apply_to_text(&mut px, &ops);
        run.push(t.elapsed().as_secs_f32() * 1000.0);
        let t = Instant::now();
        let gpu = brush_texture::GpuTexture::upload(&g.app.rs.device, &g.app.rs.queue, &px);
        g.app.brush_engine.set_decal(&gpu);
        let _ = g.app.rs.device.poll(wgpu::PollType::wait_indefinitely());
        sent.push(t.elapsed().as_secs_f32() * 1000.0);
    }
    g.out.insert("picture_px".into(), json!(size));
    g.out.insert("strokes".into(), json!(ops.len()));
    g.out.insert("draw_text_ms".into(), spread(&mut made));
    g.out.insert("run_strokes_ms".into(), spread(&mut run));
    g.out.insert("upload_ms".into(), spread(&mut sent));
    true
}

/// The Material tab's ball while a slider is held: the brush's material chosen, then Scale moved
/// a tick at a time, each tick drawing the ball small as the held slider does, and once at full
/// size as when it is let go.
pub(super) fn material_ball(g: &mut Gesture) -> bool {
    const TICKS: u32 = 30;
    if g.frame == 1 {
        g.app.brush.use_texture = true;
        g.app.choose_texture(Source::Material(materials::Material::ALL[0].into()));
        return false;
    }
    if g.frame > 3000 {
        return true;
    }
    let tick = g.out.get("ticks_done").and_then(Value::as_u64).unwrap_or(0) as u32;
    // The first draw makes the material's maps for the ball; it counts on its own.
    if tick == 0 {
        let key = g.app.ball_key();
        let t = Instant::now();
        if !g.app.draw_ball(&key, false, 0.0) {
            return false;
        }
        g.out.insert("first_full_ms".into(), json!(round(t.elapsed().as_secs_f32() * 1000.0)));
        g.out.insert("ticks_done".into(), json!(1));
        return false;
    }
    if tick > TICKS {
        let key = g.app.ball_key();
        g.timed("full_on_release_ms", |app| {
            app.draw_ball(&key, false, 1.0);
        });
        if let Some(a) = g.out.get("draft_ticks_ms").and_then(Value::as_array) {
            let mut ms: Vec<f32> = a.iter().filter_map(|v| v.as_f64().map(|v| v as f32)).collect();
            g.out.insert("draft_ticks_ms".into(), spread(&mut ms));
        }
        return true;
    }
    g.app.brush.texture_scale = 0.5 + tick as f32 * 0.1;
    let key = g.app.ball_key();
    let t = Instant::now();
    g.app.draw_ball(&key, true, tick as f64);
    let ms = t.elapsed().as_secs_f32() * 1000.0;
    let mut all: Vec<Value> = g.out.get("draft_ticks_ms").and_then(Value::as_array).cloned().unwrap_or_default();
    all.push(json!(ms));
    g.out.insert("draft_ticks_ms".into(), json!(all));
    g.out.insert("ticks_done".into(), json!(tick + 1));
    false
}
