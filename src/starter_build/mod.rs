//! Writes the starter materials as graphs: each follows the Rust drawing in `materials` line
//! by line, in the graph's own nodes. `write_starter_files` (ignored) makes `assets/starters`
//! from it, and a test keeps the files the same as what this writes.

mod dsl;
pub mod library;
mod metals;
mod organic;
mod stone;

use crate::graph::Graph;
use crate::materials::Material;

/// A starter material as a graph.
pub fn build(m: Material) -> Graph {
    let mut g = dsl::G::new();
    let tex = metals::texel(&mut g, m).or_else(|| organic::texel(&mut g, m)).or_else(|| stone::texel(&mut g, m));
    match tex {
        Some(t) => g.finish(m, t),
        None => panic!("no graph written for {}", m.name()),
    }
}

/// The file a starter is shipped as.
fn file_text(m: Material) -> String {
    let saved = crate::library::Saved { name: m.name().to_owned(), graph: build(m), tags: m.tags().iter().map(|t| t.to_string()).collect(), ..Default::default() };
    crate::library::export_text(&saved).expect("starter graphs write")
}

/// `cargo test write_starter_files -- --ignored` writes every starter's file into
/// `assets/starters`.
#[test]
#[ignore]
fn write_starter_files() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/starters");
    std::fs::create_dir_all(&dir).unwrap();
    for m in Material::ALL {
        std::fs::write(dir.join(format!("{}.umbermat", crate::starters::slug(m))), file_text(m)).unwrap();
    }
}

/// A starter exports to Godot as one baked colour picture and one surface picture.
#[test]
fn a_starter_exports_to_godot_baked() {
    let dir = std::env::temp_dir().join(format!("umber-starter-shader-{}", std::process::id()));
    let mut opts = crate::graph::ShaderOptions::new(64);
    opts.live = Some(Vec::new());
    let files = build(Material::Rust).write_godot_shader(&dir, "Rust", &opts).unwrap();
    assert!(files.len() >= 4);
    let shader = std::fs::read_to_string(dir.join("rust.gdshader")).unwrap();
    assert!(shader.contains("vec3 albedo = c.rgb * tint;"), "{shader}");
    assert!(!shader.contains("ALPHA"), "a solid starter writes no alpha: {shader}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn shipped_starters_are_what_the_builder_writes() {
    for m in Material::ALL {
        let shipped = crate::starters::graph(m);
        assert!(shipped == build(m), "{}'s file is out of date: run `cargo test write_starter_files -- --ignored`", m.name());
    }
}

/// How far a starter's graph strays from the Rust drawing, per map: the average difference in
/// 8-bit steps, and the share of texels more than 12 steps off.
#[cfg(test)]
fn drift(m: Material, size: u32, graph: &Graph, age: f32, wear: f32) -> [(f32, f32); 4] {
    let a = crate::materials::pixels_at(crate::materials::Starter { material: m, age, wear }, size);
    let b = graph.render(size);
    let mut out = [(0.0, 0.0); 4];
    for (k, (img_a, img_b, ch)) in [(&a.colour, &b.colour, 0), (&a.height, &b.height, 0), (&a.height, &b.height, 1), (&a.height, &b.height, 2)].into_iter().enumerate() {
        let (mut sum, mut far, mut count) = (0.0f64, 0usize, 0usize);
        for (x, y) in img_a.rgba.chunks_exact(4).zip(img_b.rgba.chunks_exact(4)) {
            let chans: &[usize] = if k == 0 { &[0, 1, 2] } else { &[ch] };
            for &c in chans {
                let d = (x[c] as i32 - y[c] as i32).abs();
                sum += d as f64;
                far += (d > 12) as usize;
                count += 1;
            }
        }
        out[k] = ((sum / count as f64) as f32, far as f32 / count as f32);
    }
    out
}

/// Each starter as a graph against the Rust drawing: `UMBER_ONLY=Rust,Wood` to pick some, and
/// `cargo test --release starters_match -- --ignored --nocapture` to see the table.
#[test]
#[ignore]
fn starters_match_the_rust_originals() {
    let only = std::env::var("UMBER_ONLY").unwrap_or_default().to_lowercase();
    let size = std::env::var("UMBER_SIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(256);
    let age_wear = std::env::var("UMBER_WEATHER").ok().and_then(|s| s.split_once(',').map(|(a, w)| (a.parse().unwrap_or(0.0), w.parse().unwrap_or(0.0)))).unwrap_or((0.0, 0.0));
    for m in Material::ALL {
        if !only.is_empty() && !only.split(',').any(|o| o.trim() == m.name().to_lowercase()) {
            continue;
        }
        let mut g = build(m);
        crate::starters::set_weather(&mut g, age_wear.0, age_wear.1);
        let t = std::time::Instant::now();
        let d = drift(m, size, &g, age_wear.0, age_wear.1);
        println!(
            "{:18} colour {:5.2} ({:4.1}%)  height {:5.2} ({:4.1}%)  rough {:5.2} ({:4.1}%)  metal {:5.2} ({:4.1}%)  {} nodes, {:.1}s",
            m.name(),
            d[0].0,
            d[0].1 * 100.0,
            d[1].0,
            d[1].1 * 100.0,
            d[2].0,
            d[2].1 * 100.0,
            d[3].0,
            d[3].1 * 100.0,
            g.nodes.len(),
            t.elapsed().as_secs_f32()
        );
    }
}
