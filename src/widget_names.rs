//! UMBER_WIDGETS=file.json: write what is on screen, by name, for scripts/capture.sh to click. Off
//! unless that is set, and then free: one cached lookup a frame.
//!
//! Each entry is a widget with words (its label, or the tooltip an icon button carries) and where
//! it sits in screen pixels: {"name", "about", "role", "x0", "y0", "x1", "y1"}. Written only when
//! it changes.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static TARGET: OnceLock<Option<PathBuf>> = OnceLock::new();
static LAST: Mutex<String> = Mutex::new(String::new());

pub fn dump(ctx: &egui::Context) {
    let Some(path) = TARGET.get_or_init(|| std::env::var_os("UMBER_WIDGETS").map(PathBuf::from)) else { return };
    // The tree is only built while this is on, from the frame after it is turned on.
    ctx.enable_accesskit();
    let ppp = ctx.pixels_per_point() as f64;
    let mut found: Vec<serde_json::Value> = ctx.viewport(|vp| {
        let Some(state) = &vp.this_pass.accesskit_state else { return Vec::new() };
        state
            .nodes
            .values()
            .filter_map(|node| {
                // A text field is named by its hint, an icon-only button (its label a lone private-use glyph) by its tooltip.
                let glyph = node.label().is_some_and(|l| l.chars().count() == 1 && l.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)));
                let name = [if glyph { None } else { node.label() }, node.placeholder(), node.value(), node.description(), node.label()].into_iter().flatten().find(|n| !n.is_empty())?;
                let b = node.bounds()?;
                Some(serde_json::json!({
                    "name": name.lines().next().unwrap_or(""), "about": name, "role": format!("{:?}", node.role()),
                    "x0": (b.x0 * ppp).round(), "y0": (b.y0 * ppp).round(), "x1": (b.x1 * ppp).round(), "y1": (b.y1 * ppp).round(),
                }))
            })
            .collect()
    });
    found.sort_by_key(|w| (w["y0"].as_f64().unwrap_or(0.0) as i64, w["x0"].as_f64().unwrap_or(0.0) as i64, w["name"].to_string()));
    let text = serde_json::to_string(&found).unwrap_or_default();
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if *last != text {
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &text).is_ok() && std::fs::rename(&tmp, path).is_ok() {
            *last = text;
        }
    }
}
