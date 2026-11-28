//! A material graph as a Godot 4 shader, and the material that wears it.
//!
//! A graph of a few nodes is redone in the shader: the mixes, levels and colours are uniforms
//! to change in Godot, and each noise, pattern or finish that a shader can't redo is drawn into
//! a picture it samples. A graph too big for that (every starter material is) goes as one set of
//! pictures, with the settings you choose staying live on top of them. Either way the surface's
//! relief goes along: a normal map worked out from the height, and the height for parallax.
//!
//! The graph does its sums on colours as they're stored (sRGB, the way the viewport shows
//! them), so the shader does too: pictures are read as they are, colour uniforms are turned
//! back into stored values, and the result is made linear for Godot's ALBEDO at the end.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::*;

/// More nodes than this that a shader can't redo, and the graph goes as pictures.
const MAX_REDONE: usize = 8;

/// What to write.
#[derive(Clone, Debug)]
pub struct ShaderOptions {
    /// The side of every picture drawn: the project's map size.
    pub size: u32,
    /// For a graph too big for a shader to redo: the nodes whose settings stay live in Godot
    /// (any not on offer in [`Graph::shader_live_choices`] are left out). `None` keeps all of
    /// them.
    pub live: Option<Vec<usize>>,
    /// How deep the parallax runs, as the Export panel works it out for the open model: the number
    /// a StandardMaterial3D's Height > Scale takes, which `height_scale` here matches; `None` uses
    /// Godot's own default (5).
    pub relief: Option<f32>,
}

impl ShaderOptions {
    pub fn new(size: u32) -> Self {
        Self { size: size.clamp(64, 8192), live: None, relief: None }
    }
}

/// Godot's own depth for parallax when nothing says better.
const DEFAULT_RELIEF: f32 = 5.0;

/// Tidy names for files and shader identifiers.
fn ident(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    let s = s.trim_matches('_');
    if s.is_empty() { "material".to_owned() } else { s.to_owned() }
}

/// Whether a shader can redo the node itself, without a picture of it.
fn is_light(node: &Node) -> bool {
    matches!(
        node,
        Node::Output | Node::Colour(_) | Node::Value(_) | Node::Mix | Node::Levels { .. } | Node::Invert | Node::Blend(_) | Node::Colourise { .. } | Node::GradientMap { .. } | Node::Image(_) | Node::HeightBlend { .. } | Node::Maths { .. } | Node::Smoothstep { .. } | Node::Sum { .. }
    )
}

/// What a node's settings are, for the nodes whose settings can be uniforms.
fn settings_of(node: &Node) -> Option<&'static str> {
    Some(match node {
        Node::Colour(_) => "its colour",
        Node::Value(_) => "its value",
        Node::Levels { .. } => "low, high and middle",
        Node::Colourise { .. } => "dark and light colours",
        Node::HeightBlend { .. } => "contrast",
        Node::Maths { .. } => "its second number",
        Node::Smoothstep { .. } => "from and to",
        Node::Sum { .. } => "base and weights",
        _ => return None,
    })
}

/// A shader built of what stays live, what's drawn into pictures it samples, and what is left out
/// because a picture already holds it.
struct LivePlan {
    /// Every node feeding the output, inputs first.
    order: Vec<usize>,
    /// Redone in the shader.
    live: Vec<bool>,
    /// Settings are uniforms (a live node without them has its numbers written in).
    exposed: Vec<bool>,
    /// Drawn into pictures, with all that feeds it, and sampled.
    baked: Vec<bool>,
}

/// sRGB to linear and back, for a shader that does its sums on stored colours.
const SRGB: &str = "vec3 lin_(vec3 e) {\n\te = clamp(e, 0.0, 1.0);\n\treturn mix(pow((e + vec3(0.055)) / vec3(1.055), vec3(2.4)), e / vec3(12.92), step(e, vec3(0.04045)));\n}\n\nvec3 enc_(vec3 l) {\n\tl = clamp(l, 0.0, 1.0);\n\treturn mix(vec3(1.055) * pow(l, vec3(1.0 / 2.4)) - vec3(0.055), l * vec3(12.92), step(l, vec3(0.0031308)));\n}\n";

/// The small functions the graph's nodes use.
const HELPERS: &str = "float smoothstep_(float e0, float e1, float x) {\n\tfloat t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);\n\treturn t * t * (3.0 - 2.0 * t);\n}\n\nfloat step_(bool c) {\n\treturn c ? 1.0 : 0.0;\n}\n\nfloat hash_(int x, int y, uint seed) {\n\tuint h = (uint(x) * 0x27d4eb2du) ^ (uint(y) * 0x165667b1u) ^ (seed * 0x9e3779b9u);\n\th = (h ^ (h >> 15u)) * 0x85ebca6bu;\n\th = (h ^ (h >> 13u)) * 0xc2b2ae35u;\n\th = h ^ (h >> 16u);\n\treturn float(h & 0xffffffu) / 16777215.0;\n}\n";

/// The uniforms parallax reads, then (below) the lines of `fragment()` that shift `uv` by it.
const PARALLAX_UNIFORMS: &str = "uniform sampler2D height_tex : repeat_enable, filter_linear_mipmap;\nuniform float height_scale : hint_range(0.0, 16.0) = {SCALE};\nuniform int parallax_min_layers : hint_range(1, 64) = 8;\nuniform int parallax_max_layers : hint_range(1, 64) = 32;\n";
const PARALLAX: &str = "\t// Parallax: slide the texture's coordinates along the view, down to where the height is.\n\tif (height_scale > 0.0) {\n\t\tfloat depth_scale = height_scale * 0.008;\n\t\tvec3 view_dir = normalize(normalize(-VERTEX + EYE_OFFSET) * mat3(TANGENT * depth_scale, -BINORMAL * depth_scale, NORMAL));\n\t\tfloat layers = mix(float(parallax_max_layers), float(parallax_min_layers), abs(dot(vec3(0.0, 0.0, 1.0), view_dir)));\n\t\tfloat step_depth = 1.0 / layers;\n\t\tvec2 delta = view_dir.xy / layers;\n\t\tvec2 ofs = uv;\n\t\tfloat depth = 1.0 - textureLod(height_tex, ofs, 0.0).r;\n\t\tfloat at = 0.0;\n\t\tfor (int i = 0; i < 64 && at < depth; i++) {\n\t\t\tofs -= delta;\n\t\t\tdepth = 1.0 - textureLod(height_tex, ofs, 0.0).r;\n\t\t\tat += step_depth;\n\t\t}\n\t\tvec2 before_ofs = ofs + delta;\n\t\tfloat after = depth - at;\n\t\tfloat before = (1.0 - textureLod(height_tex, before_ofs, 0.0).r) - at + step_depth;\n\t\tuv = mix(ofs, before_ofs, clamp(after / min(after - before, -0.00001), 0.0, 1.0));\n\t}\n\tNORMAL_MAP = texture(normal_tex, uv).rgb;\n\tNORMAL_MAP_DEPTH = normal_depth;\n";
const RELIEF_UNIFORMS: &str = "uniform sampler2D normal_tex : hint_normal, repeat_enable, filter_linear_mipmap_anisotropic;\nuniform float normal_depth : hint_range(0.0, 4.0) = 1.0;\n";

impl Graph {
    /// Whether the shader can redo node `n` itself: [`is_light`], and a Transform 2D only when
    /// what it moves is a picture, which the shader can sample at another point (it can't
    /// work out any other node somewhere else, so those are drawn into a picture first).
    fn is_light_at(&self, n: usize) -> bool {
        match &self.nodes[n].node {
            Node::Transform2D { .. } => self.links.iter().any(|l| l.to == (n, 0) && l.from.1 == 0 && matches!(self.nodes[l.from.0].node, Node::Image(_))),
            node => is_light(node),
        }
    }

    /// Every node feeding the output, inputs first.
    fn shader_order(&self, out: usize) -> Vec<usize> {
        fn visit(g: &Graph, n: usize, done: &mut Vec<bool>, order: &mut Vec<usize>) {
            if done[n] {
                return;
            }
            done[n] = true;
            for l in g.links.iter().filter(|l| l.to.0 == n) {
                visit(g, l.from.0, done, order);
            }
            order.push(n);
        }
        let mut order = Vec::new();
        visit(self, out, &mut vec![false; self.nodes.len()], &mut order);
        order
    }

    /// Whether the graph has more nodes a shader can't redo than it will carry, so most of it goes
    /// as pictures and only some settings can stay live.
    pub fn shader_is_big(&self) -> bool {
        let Some(out) = self.output() else { return false };
        self.shader_order(out).iter().filter(|&&n| !self.is_light_at(n)).count() > MAX_REDONE
    }

    /// The nodes whose settings can stay live on a graph too big for a shader to redo, with what
    /// their settings are: those with settings, and only light nodes between them and the output
    /// (a picture can't follow a number that changes).
    pub fn shader_live_choices(&self) -> Vec<(usize, String)> {
        let Some(out) = self.output() else { return Vec::new() };
        let order = self.shader_order(out);
        let mut fed = vec![false; self.nodes.len()];
        for &n in &order {
            fed[n] = true;
        }
        order
            .into_iter()
            .filter_map(|n| {
                let what = settings_of(&self.nodes[n].node)?;
                if matches!(self.nodes[n].node, Node::Maths { .. }) && self.links.iter().any(|l| l.to == (n, 1)) {
                    return None;
                }
                // Everything downstream, to the output, has to be a node the shader redoes.
                let mut seen = vec![false; self.nodes.len()];
                let mut stack = vec![n];
                while let Some(m) = stack.pop() {
                    for l in self.links.iter().filter(|l| l.from.0 == m && fed[l.to.0]) {
                        if !self.is_light_at(l.to.0) {
                            return None;
                        }
                        if !std::mem::replace(&mut seen[l.to.0], true) {
                            stack.push(l.to.0);
                        }
                    }
                }
                Some((n, format!("{}, {what}", self.nodes[n].node.name())))
            })
            .collect()
    }

    /// How the graph goes into the shader, or `None` when all of it goes as pictures.
    fn shader_plan(&self, out: usize, opts: &ShaderOptions) -> Option<LivePlan> {
        let order = self.shader_order(out);
        let n = self.nodes.len();
        let (mut live, mut exposed) = (vec![false; n], vec![false; n]);
        live[out] = true;
        if !self.shader_is_big() {
            // The shader redoes every light node it can reach through light nodes; the rest
            // are drawn.
            let mut stack = vec![out];
            while let Some(m) = stack.pop() {
                for l in self.links.iter().filter(|l| l.to.0 == m) {
                    let s = l.from.0;
                    if !live[s] && self.is_light_at(s) {
                        live[s] = true;
                        exposed[s] = true;
                        stack.push(s);
                    }
                }
            }
        } else {
            let offered: Vec<usize> = self.shader_live_choices().into_iter().map(|(n, _)| n).collect();
            let chosen: Vec<usize> = match &opts.live {
                Some(c) => offered.iter().copied().filter(|n| c.contains(n)).collect(),
                None => offered,
            };
            if chosen.is_empty() {
                return None;
            }
            // What's chosen, and everything between it and the output, stays live.
            let mut stack = chosen.clone();
            for &c in &chosen {
                live[c] = true;
                exposed[c] = true;
            }
            while let Some(m) = stack.pop() {
                for l in self.links.iter().filter(|l| l.from.0 == m) {
                    if !live[l.to.0] && order.contains(&l.to.0) {
                        live[l.to.0] = true;
                        stack.push(l.to.0);
                    }
                }
            }
            // A bare colour or number feeding it is written in, not drawn.
            for l in &self.links {
                if live[l.to.0] && order.contains(&l.to.0) && matches!(self.nodes[l.from.0].node, Node::Colour(_) | Node::Value(_)) {
                    live[l.from.0] = true;
                }
            }
        }
        let mut baked = vec![false; n];
        for l in &self.links {
            if live[l.to.0] && order.contains(&l.to.0) && !live[l.from.0] {
                baked[l.from.0] = true;
            }
        }
        Some(LivePlan { order, live, exposed, baked })
    }

    /// Write the graph as a Godot 4 shader into `dir`: `<name>.gdshader`, the pictures it reads and
    /// `<name>.tres`, a ShaderMaterial wired to them. Returns the files written, the material
    /// last.
    pub fn write_godot_shader(&self, dir: &Path, name: &str, opts: &ShaderOptions) -> Result<Vec<PathBuf>> {
        std::fs::create_dir_all(dir).with_context(|| format!("Couldn't create {}", dir.display()))?;
        let base = ident(name);
        let out = self.output().ok_or_else(|| anyhow::anyhow!("the graph has no output"))?;
        let mut files = Vec::new();
        let mut doc = ShaderDoc::default();
        let Some(plan) = self.shader_plan(out, opts) else {
            return self.write_baked_shader(dir, &base, name, opts);
        };
        let size = opts.size;
        let input = |n: usize, i: usize, want: Kind| -> String {
            match self.links.iter().find(|l| l.to == (n, i)) {
                Some(l) => {
                    let have = self.nodes[l.from.0].node.outputs()[l.from.1].1;
                    let v = format!("n{}_{}", l.from.0, l.from.1);
                    match (have, want) {
                        (Kind::Colour, Kind::Value) => format!("dot({v}, vec3(0.2126, 0.7152, 0.0722))"),
                        (Kind::Value, Kind::Colour) => format!("vec3({v})"),
                        _ => v,
                    }
                }
                None => match self.nodes[n].node.default_input(i) {
                    Val::C(c) => format!("vec3({:.3}, {:.3}, {:.3})", c[0], c[1], c[2]),
                    Val::V(v) => format!("{v:.3}"),
                },
            }
        };
        for &n in &plan.order {
            let node = &self.nodes[n].node;
            if plan.baked[n] {
                self.bake_node(out, n, &base, dir, size, &mut doc, &mut files)?;
                continue;
            }
            if !plan.live[n] {
                continue;
            }
            let ex = plan.exposed[n];
            // A number that is a uniform when its node is on offer, else written in.
            let number = |doc: &mut ShaderDoc, name: &str, hint: &str, v: f32| -> String {
                if ex {
                    let _ = writeln!(doc.uniforms, "uniform float {name}_{n}{hint} = {v:.4};");
                    format!("{name}_{n}")
                } else {
                    format!("{v:.4}")
                }
            };
            // A colour, as it is stored, whether it is a uniform (turned back from linear) or written in.
            let colour = |doc: &mut ShaderDoc, name: &str, c: &[u8; 3]| -> String {
                let lit = format!("vec3({:.4}, {:.4}, {:.4})", c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
                if ex {
                    let _ = writeln!(doc.uniforms, "uniform vec3 {name}_{n} : source_color = {lit};");
                    format!("enc_({name}_{n})")
                } else {
                    lit
                }
            };
            match node {
                Node::Output => {}
                Node::Colour(c) => {
                    let v = colour(&mut doc, "colour", c);
                    let _ = writeln!(doc.body, "\tvec3 n{n}_0 = {v};");
                }
                Node::Value(v) => {
                    let v = number(&mut doc, "value", " : hint_range(0.0, 1.0)", *v);
                    let _ = writeln!(doc.body, "\tfloat n{n}_0 = {v};");
                }
                Node::Mix => {
                    let _ = writeln!(doc.body, "\tvec3 n{n}_0 = mix({}, {}, clamp({}, 0.0, 1.0));", input(n, 0, Kind::Colour), input(n, 1, Kind::Colour), input(n, 2, Kind::Value));
                }
                Node::Levels { low, high, mid } => {
                    let (low, high, mid) = (number(&mut doc, "low", " : hint_range(0.0, 1.0)", *low), number(&mut doc, "high", " : hint_range(0.0, 1.0)", *high), number(&mut doc, "mid", " : hint_range(0.2, 5.0)", *mid));
                    let _ = writeln!(doc.body, "\tfloat n{n}_0 = pow(clamp(({} - {low}) / max({high} - {low}, 0.0001), 0.0, 1.0), 1.0 / max({mid}, 0.05));", input(n, 0, Kind::Value));
                }
                Node::Invert => {
                    let _ = writeln!(doc.body, "\tfloat n{n}_0 = 1.0 - {};", input(n, 0, Kind::Value));
                }
                Node::Blend(mode) => {
                    let (a, b) = (format!("({})", input(n, 0, Kind::Colour)), format!("({})", input(n, 1, Kind::Colour)));
                    let _ = writeln!(doc.body, "\tvec3 n{n}_0 = mix({a}, {}, clamp({}, 0.0, 1.0));", mode.glsl(&a, &b), input(n, 2, Kind::Value));
                }
                Node::Colourise { dark, light } => {
                    let (d, l) = (colour(&mut doc, "dark", dark), colour(&mut doc, "light", light));
                    let _ = writeln!(doc.body, "\tvec3 n{n}_0 = mix({d}, {l}, clamp({}, 0.0, 1.0));", input(n, 0, Kind::Value));
                }
                Node::HeightBlend { contrast } => {
                    let contrast = number(&mut doc, "contrast", " : hint_range(0.0, 1.0)", *contrast);
                    let (ha, hb) = (input(n, 1, Kind::Value), input(n, 3, Kind::Value));
                    let _ = writeln!(doc.body, "\tfloat t{n} = smoothstep(0.0, 1.0, clamp(({hb} - {ha}) / max({contrast}, 0.005) * 0.5 + 0.5, 0.0, 1.0));");
                    let _ = writeln!(doc.body, "\tvec3 n{n}_0 = mix({}, {}, t{n});\n\tfloat n{n}_1 = mix({ha}, {hb}, t{n});", input(n, 0, Kind::Colour), input(n, 2, Kind::Colour));
                }
                Node::Maths { op, b } => {
                    // The second number is a setting only where nothing is wired to it.
                    let b = if self.links.iter().any(|l| l.to == (n, 1)) { input(n, 1, Kind::Value) } else { number(&mut doc, "b", "", *b) };
                    let glsl = op.wgsl(&input(n, 0, Kind::Value), &b).replace("hash(i32(floor(", "hash_(int(floor(").replace("u32(max(", "uint(max(").replace("select(0.0, 1.0, ", "step_(");
                    let _ = writeln!(doc.body, "\tfloat n{n}_0 = {glsl};");
                }
                Node::Image(b) => {
                    // The picture goes beside the shader and is sampled as it is stored.
                    let file = format!("{base}_image_{n}.png");
                    std::fs::write(dir.join(&file), b.png()).with_context(|| format!("Couldn't write {file}"))?;
                    files.push(dir.join(&file));
                    let _ = writeln!(doc.uniforms, "uniform sampler2D image_{n} : repeat_enable, filter_linear_mipmap;");
                    doc.textures.push((format!("image_{n}"), file));
                    let _ = writeln!(doc.body, "\tvec4 n{n}_t = texture(image_{n}, uv);\n\tvec3 n{n}_0 = n{n}_t.rgb;\n\tfloat n{n}_1 = dot(n{n}_t.rgb, vec3(0.2126, 0.7152, 0.0722));\n\tfloat n{n}_2 = n{n}_t.a;");
                }
                Node::Transform2D { tile, offset, rotate } => {
                    // The picture it moves, sampled where the point lands: slid, turned about the middle, repeated.
                    let Some(from) = self.links.iter().find(|l| l.to == (n, 0)).map(|l| l.from.0) else { continue };
                    let (s, c) = rotate.to_radians().sin_cos();
                    let _ = writeln!(doc.body, "\tvec2 n{n}_q = uv - vec2(0.5) - vec2({:.4}, {:.4});", offset[0], offset[1]);
                    let _ = writeln!(doc.body, "\tvec2 n{n}_r = vec2({c:.6} * n{n}_q.x - {s:.6} * n{n}_q.y, {s:.6} * n{n}_q.x + {c:.6} * n{n}_q.y) * vec2({:.1}, {:.1}) + vec2(0.5);", tile[0].max(1) as f32, tile[1].max(1) as f32);
                    let _ = writeln!(doc.body, "\tvec3 n{n}_0 = texture(image_{from}, n{n}_r).rgb;");
                }
                Node::GradientMap { stops } => {
                    // The stops written in, sorted: a mix to each in turn, held flat before the first and past the last.
                    let mut sorted = stops.clone();
                    sorted.sort_by(|a, b| a.at.total_cmp(&b.at));
                    let lit = |c: &[u8; 3]| format!("vec3({:.4}, {:.4}, {:.4})", c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
                    let t = input(n, 0, Kind::Value);
                    match sorted.split_first() {
                        None => {
                            let _ = writeln!(doc.body, "\tvec3 n{n}_0 = vec3(clamp({t}, 0.0, 1.0));");
                        }
                        Some((first, rest)) => {
                            let _ = writeln!(doc.body, "\tfloat n{n}_t = clamp({t}, 0.0, 1.0);\n\tvec3 n{n}_0 = {};", lit(&first.colour));
                            let mut before = *first;
                            for s in rest {
                                let _ = writeln!(doc.body, "\tn{n}_0 = mix(n{n}_0, {}, clamp((n{n}_t - {:.4}) / {:.4}, 0.0, 1.0));", lit(&s.colour), before.at, (s.at - before.at).max(1e-5));
                                before = *s;
                            }
                        }
                    }
                }
                Node::Smoothstep { from, to } => {
                    let (from, to) = (number(&mut doc, "from", "", *from), number(&mut doc, "to", "", *to));
                    let _ = writeln!(doc.body, "\tfloat n{n}_0 = smoothstep_({from}, {to}, {});", input(n, 0, Kind::Value));
                }
                Node::Sum { base: b, weights } => {
                    let mut line = number(&mut doc, "base", "", *b);
                    for k in (0..6).filter(|&k| weights[k] != 0.0) {
                        let w = number(&mut doc, &format!("weight{k}"), "", weights[k]);
                        let _ = write!(line, " + {w} * {}", input(n, k, Kind::Value));
                    }
                    let _ = writeln!(doc.body, "\tfloat n{n}_0 = {line};");
                }
                // Everything else is drawn, and never lands here live (the plan only keeps light nodes).
                _ => {}
            }
        }
        // The output's own inputs: colour, roughness, metal, then the extras.
        let colour = input(out, 0, Kind::Colour);
        let fed = |j: usize| self.fed(j).then(|| input(out, j, Kind::Value));
        let _ = write!(doc.tail, "\tvec3 albedo = lin_({colour});\n\tALBEDO = albedo;\n\tROUGHNESS = clamp({}, 0.0, 1.0);\n\tMETALLIC = clamp({}, 0.0, 1.0);\n{}", input(out, 1, Kind::Value), input(out, 2, Kind::Value), self.godot_extras(&fed, "albedo"));
        doc.live = true;
        // Where the height is wired, it is drawn from the whole graph as it stands.
        let heights = self.fed(3).then(|| self.render_with_height(size).1);
        self.finish_shader(dir, &base, name, opts, doc, files, heights)
    }

    /// Draw node `n`, and all that feeds it, into two pictures the shader samples in place of it.
    /// Its outputs ride in the channels the output's inputs have: colour (or the first value) in the
    /// colour picture, then roughness, metal and height in the surface picture's green, blue and red.
    fn bake_node(&self, out: usize, n: usize, base: &str, dir: &Path, size: u32, doc: &mut ShaderDoc, files: &mut Vec<PathBuf>) -> Result<()> {
        let mut sub = self.clone();
        sub.links.retain(|l| l.to.0 != out);
        let outputs = self.nodes[n].node.outputs();
        for (k, _) in outputs.iter().enumerate() {
            sub.links.push(Link { from: (n, k), to: (out, k.min(3)) });
        }
        let px = sub.render(size);
        let (colour_file, surface_file) = (format!("{base}_{n}_colour.png"), format!("{base}_{n}_surface.png"));
        save_rgba(&dir.join(&colour_file), size, px.colour.rgba)?;
        save_rgba(&dir.join(&surface_file), size, px.height.rgba)?;
        files.push(dir.join(&colour_file));
        files.push(dir.join(&surface_file));
        let _ = writeln!(doc.uniforms, "uniform sampler2D baked_{n} : repeat_enable, filter_linear_mipmap;\nuniform sampler2D baked_surface_{n} : repeat_enable, filter_linear_mipmap;");
        for (k, (_, kind)) in outputs.iter().enumerate() {
            let line = match (kind, k) {
                (Kind::Colour, 0) => format!("vec3 n{n}_{k} = texture(baked_{n}, uv).rgb;"),
                (_, 0) => format!("float n{n}_{k} = texture(baked_{n}, uv).r;"),
                (_, 1) => format!("float n{n}_{k} = texture(baked_surface_{n}, uv).g;"),
                (_, 2) => format!("float n{n}_{k} = texture(baked_surface_{n}, uv).b;"),
                _ => format!("float n{n}_{k} = texture(baked_surface_{n}, uv).r;"),
            };
            let _ = writeln!(doc.body, "\t{line}");
        }
        doc.textures.push((format!("baked_{n}"), colour_file));
        doc.textures.push((format!("baked_surface_{n}"), surface_file));
        Ok(())
    }

    /// Lines of Godot for whichever of transmission, glow, sheen, subsurface and cut-out the
    /// output is fed (`fed` gives each one's expression), after ALBEDO is the linear colour `albedo`.
    fn godot_extras(&self, fed: &dyn Fn(usize) -> Option<String>, albedo: &str) -> String {
        let mut s = String::new();
        // Where light passes through, the surface lets what's behind show, and a cut-out's holes
        // go: Godot blends by alpha once it's written. A cut-out alone is cut sharp, so it
        // stays in the depth pass.
        match (fed(4), fed(8)) {
            (None, None) => {}
            (Some(t), None) => s += &format!("\tALPHA = 1.0 - clamp({t}, 0.0, 1.0);\n"),
            (None, Some(c)) => s += &format!("\tALPHA = clamp({c}, 0.0, 1.0);\n\tALPHA_SCISSOR_THRESHOLD = 0.5;\n"),
            (Some(t), Some(c)) => s += &format!("\tALPHA = clamp({c}, 0.0, 1.0) * (1.0 - clamp({t}, 0.0, 1.0));\n"),
        }
        // Glow is light of the surface's own colour, as bright as the viewport shows it.
        if let Some(g) = fed(5) {
            s += &format!("\tEMISSION = ({albedo}) * clamp({g}, 0.0, 1.0) * {:.1};\n", crate::export::GLOW_STRENGTH);
        }
        // Sheen as Godot's rim, half tinted by the colour, as the texture-set export has it.
        if let Some(r) = fed(6) {
            s += &format!("\tRIM = clamp({r}, 0.0, 1.0);\n\tRIM_TINT = 0.5;\n");
        }
        if let Some(u) = fed(7) {
            s += &format!("\tSSS_STRENGTH = clamp({u}, 0.0, 1.0);\n");
        }
        s
    }

    /// The whole graph drawn once into a colour picture and a surface picture (height,
    /// roughness and metal), and one more of glow, sheen and subsurface when it has any, with
    /// the shader that reads them. For graphs too big for a shader to redo, like the starter
    /// materials', where none of the settings were chosen to stay live.
    fn write_baked_shader(&self, dir: &Path, base: &str, name: &str, opts: &ShaderOptions) -> Result<Vec<PathBuf>> {
        let size = opts.size;
        let (px, heights) = self.render_with_height(size);
        let mut files = Vec::new();
        let mut doc = ShaderDoc::default();
        let mut picture = |doc: &mut ShaderDoc, suffix: &str, param: &str, rgba: Vec<u8>| -> Result<()> {
            let file = format!("{base}_{suffix}.png");
            save_rgba(&dir.join(&file), size, rgba)?;
            files.push(dir.join(&file));
            doc.textures.push((param.to_owned(), file));
            Ok(())
        };
        // What is left to change in Godot of a graph that went as pictures: all of it is in the pictures, so
        // these scale the whole.
        let _ = writeln!(doc.uniforms, "uniform vec3 tint : source_color = vec3(1.0);\nuniform float roughness_scale : hint_range(0.0, 2.0) = 1.0;\nuniform float metallic_scale : hint_range(0.0, 2.0) = 1.0;");
        let _ = writeln!(doc.uniforms, "uniform sampler2D colour_tex : source_color, repeat_enable, filter_linear_mipmap_anisotropic;\nuniform sampler2D surface_tex : repeat_enable, filter_linear_mipmap_anisotropic;");
        picture(&mut doc, "colour", "colour_tex", px.colour.rgba)?;
        picture(&mut doc, "surface", "surface_tex", px.height.rgba)?;
        let has_fx = px.effects.is_some();
        if let Some(fx) = px.effects {
            let _ = writeln!(doc.uniforms, "uniform sampler2D effects_tex : repeat_enable, filter_linear_mipmap_anisotropic;");
            picture(&mut doc, "effects", "effects_tex", fx.rgba)?;
        }
        let _ = writeln!(doc.body, "\tvec4 c = texture(colour_tex, uv);\n\tvec4 st = texture(surface_tex, uv);");
        if has_fx {
            let _ = writeln!(doc.body, "\tvec3 fx = texture(effects_tex, uv).rgb;");
        }
        let read = |j: usize| -> Option<String> {
            self.fed(j).then(|| {
                match j {
                    // How solid it is rides in the surface's alpha, the cut-out in the colour's.
                    4 => "(1.0 - st.a)",
                    5 => "fx.r",
                    6 => "fx.g",
                    7 => "fx.b",
                    _ => "c.a",
                }
                .to_owned()
            })
        };
        let _ = write!(doc.tail, "\tvec3 albedo = c.rgb * tint;\n\tALBEDO = albedo;\n\tROUGHNESS = clamp(st.g * roughness_scale, 0.0, 1.0);\n\tMETALLIC = clamp(st.b * metallic_scale, 0.0, 1.0);\n{}", self.godot_extras(&read, "albedo"));
        doc.baked_whole = true;
        self.finish_shader(dir, base, name, opts, doc, files, self.fed(3).then_some(heights))
    }

    /// The relief pictures, the shader text and the material, once the colours are settled.
    fn finish_shader(&self, dir: &Path, base: &str, name: &str, opts: &ShaderOptions, mut doc: ShaderDoc, mut files: Vec<PathBuf>, heights: Option<Vec<u16>>) -> Result<Vec<PathBuf>> {
        let size = opts.size;
        // Relief: a normal map worked out from the height, and the height itself for parallax. A
        // height that never changes (to within 1/512) is flat, and has neither.
        let heights: Option<Vec<f32>> = heights
            .filter(|h| h.iter().max().zip(h.iter().min()).is_some_and(|(hi, lo)| hi - lo > 128))
            .map(|h| h.into_iter().map(|v| v as f32 / 65535.0).collect());
        let relief = heights.is_some();
        if let Some(h) = &heights {
            let (normal_file, height_file) = (format!("{base}_normal.png"), format!("{base}_height.png"));
            save_rgb(&dir.join(&normal_file), size, normal_from_height(h, size))?;
            let grey: Vec<u8> = h.iter().map(|&v| (v * 255.0).round() as u8).collect();
            image::GrayImage::from_raw(size, size, grey).context("height size")?.save(dir.join(&height_file))?;
            files.push(dir.join(&normal_file));
            files.push(dir.join(&height_file));
            doc.textures.push(("normal_tex".to_owned(), normal_file));
            doc.textures.push(("height_tex".to_owned(), height_file));
            doc.uniforms += RELIEF_UNIFORMS;
            doc.uniforms += &PARALLAX_UNIFORMS.replace("{SCALE}", &format!("{:.3}", opts.relief.unwrap_or(DEFAULT_RELIEF)));
        }
        let cut_out = self.fed(8);
        let mut how = if doc.baked_whole {
            "drawn into pictures: colour, then height, roughness and metal in red, green and blue".to_owned()
        } else {
            "redone here where a shader can, with each noise, pattern and finish drawn into a picture it samples".to_owned()
        };
        if relief {
            how += ";\n// its relief is a normal map and a height map, drawn from the graph's height";
        }
        let settings = if doc.baked_whole { "// Tint, roughness, metal and relief scale what the pictures hold: change them in the material's Shader Parameters.\n" } else { "// The colours, values and levels are uniforms: change them in the material's Shader Parameters.\n" };
        let mut shader = format!("// Made in Umber from a material graph, {how}.\n{settings}// Meshes need tangents for the relief (Godot makes them when it imports a model).\nshader_type spatial;\n");
        if cut_out {
            shader += "render_mode cull_disabled;\n";
        }
        shader += "\nuniform vec2 tiling = vec2(1.0);\n";
        shader += &doc.uniforms;
        if doc.live {
            shader += "\n";
            shader += SRGB;
            shader += "\n";
            shader += HELPERS;
        }
        shader += "\nvoid fragment() {\n\tvec2 uv = UV * tiling;\n";
        if relief {
            shader += PARALLAX;
        }
        shader += &doc.body;
        shader += &doc.tail;
        shader += "}\n";
        let shader_file = format!("{base}.gdshader");
        std::fs::write(dir.join(&shader_file), shader)?;
        files.push(dir.join(&shader_file));
        // The material: the shader, then each picture it reads.
        let mut tres = format!("[gd_resource type=\"ShaderMaterial\" load_steps={} format=3]\n\n[ext_resource type=\"Shader\" path=\"{shader_file}\" id=\"1\"]\n", doc.textures.len() + 2);
        for (k, (_, file)) in doc.textures.iter().enumerate() {
            let _ = writeln!(tres, "[ext_resource type=\"Texture2D\" path=\"{file}\" id=\"{}\"]", k + 2);
        }
        let _ = write!(tres, "\n[resource]\nresource_name = \"{}\"\nshader = ExtResource(\"1\")\n", name.replace('"', "'"));
        for (k, (param, _)) in doc.textures.iter().enumerate() {
            let _ = writeln!(tres, "shader_parameter/{param} = ExtResource(\"{}\")", k + 2);
        }
        if relief {
            let _ = writeln!(tres, "shader_parameter/height_scale = {:.3}", opts.relief.unwrap_or(DEFAULT_RELIEF));
        }
        let tres_file = format!("{base}.tres");
        std::fs::write(dir.join(&tres_file), tres)?;
        files.push(dir.join(&tres_file));
        Ok(files)
    }
}

/// The pieces of a shader as they're gathered.
#[derive(Default)]
struct ShaderDoc {
    uniforms: String,
    /// Lines of `fragment()` before the output is set.
    body: String,
    /// The lines that set ALBEDO and the rest.
    tail: String,
    /// Each picture's uniform and file.
    textures: Vec<(String, String)>,
    live: bool,
    baked_whole: bool,
}

fn save_rgba(path: &Path, size: u32, rgba: Vec<u8>) -> Result<()> {
    image::RgbaImage::from_raw(size, size, rgba).context("image size")?.save(path).with_context(|| format!("Couldn't write {}", path.display()))
}

fn save_rgb(path: &Path, size: u32, rgb: Vec<u8>) -> Result<()> {
    image::RgbImage::from_raw(size, size, rgb).context("image size")?.save(path).with_context(|| format!("Couldn't write {}", path.display()))
}

/// A tangent-space normal map (OpenGL convention, +Y up the image) from heights that tile, steep
/// the way Umber's own normal maps are: the same bumps whatever the size.
fn normal_from_height(h: &[f32], size: u32) -> Vec<u8> {
    let (s, strength) = (size as usize, crate::texset::normal_strength(size));
    let at = |x: usize, y: usize| h[(y % s) * s + x % s];
    let mut out = vec![0u8; s * s * 3];
    for y in 0..s {
        for x in 0..s {
            let dx = (at(x + 1, y) - at(x + s - 1, y)) * 0.5;
            let dy = (at(x, y + 1) - at(x, y + s - 1)) * 0.5;
            let n = glam::Vec3::new(-dx * strength, dy * strength, 1.0).normalize();
            let o = (y * s + x) * 3;
            for k in 0..3 {
                out[o + k] = ((n[k] * 0.5 + 0.5) * 255.0).round() as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod shader_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn text_of(files: &[PathBuf], ext: &str) -> String {
        std::fs::read_to_string(files.iter().find(|f| f.extension().is_some_and(|e| e == ext)).unwrap()).unwrap()
    }

    /// `UMBER_SHADER_DIR=dir cargo test write_shader_for_godot -- --ignored` writes the starting
    /// graph's shader there, to open in Godot.
    #[test]
    #[ignore]
    fn write_shader_for_godot() {
        let Some(dir) = std::env::var_os("UMBER_SHADER_DIR") else { return };
        Graph::default().write_godot_shader(Path::new(&dir), "Grimy Brass", &ShaderOptions::new(512)).unwrap();
    }

    /// `UMBER_PARITY_DIR=dir cargo test write_parity_shaders -- --ignored` writes a few graphs'
    /// shaders into `dir/<name>/` beside what Umber draws for each (`<name>.cpu.png`), for
    /// scripts/shader-parity.sh to draw in Godot and compare.
    #[test]
    #[ignore]
    fn write_parity_shaders() {
        let Some(dir) = std::env::var_os("UMBER_PARITY_DIR") else { return };
        let dir = PathBuf::from(dir);
        let size = 256;
        let mut graphs: Vec<(String, Graph, ShaderOptions)> = vec![("brass".to_owned(), Graph::default(), ShaderOptions::new(size))];
        for (name, g) in super::new_node_tests::demos() {
            graphs.push((ident(name), g, ShaderOptions::new(size)));
        }
        for m in [crate::materials::Material::Rust, crate::materials::Material::Cobblestone, crate::materials::Material::Wood] {
            let g = crate::starter_build::build(m);
            let mut all = ShaderOptions::new(size);
            let name = ident(m.name());
            graphs.push((format!("{name}_live"), g.clone(), all.clone()));
            all.live = Some(Vec::new());
            graphs.push((format!("{name}_whole"), g, all));
        }
        let (big, _, colourise) = big_graph();
        let mut one = ShaderOptions::new(size);
        one.live = Some(vec![colourise]);
        let mut whole = ShaderOptions::new(size);
        whole.live = Some(Vec::new());
        graphs.push(("big_live".to_owned(), big.clone(), ShaderOptions::new(size)));
        graphs.push(("big_one".to_owned(), big.clone(), one));
        graphs.push(("big_whole".to_owned(), big, whole));
        for (name, g, opts) in graphs {
            let d = dir.join(&name);
            std::fs::create_dir_all(&d).unwrap();
            g.write_godot_shader(&d, &name, &opts).unwrap();
            let px = g.render(size);
            image::RgbaImage::from_raw(size, size, px.colour.rgba).unwrap().save(dir.join(format!("{name}.cpu.png"))).unwrap();
            println!("{name}: big {}, {} choices", g.shader_is_big(), g.shader_live_choices().len());
        }
    }

    /// Nine noises, the highest taken, run through levels and a colourise: too many pictures for a
    /// shader to redo, so it goes as pictures, with the colourise and levels on offer to stay live.
    fn big_graph() -> (Graph, usize, usize) {
        let mut g = Graph::default();
        g.nodes.clear();
        g.links.clear();
        let push = |g: &mut Graph, node: Node| {
            g.nodes.push(Placed { node, at: [0.0; 2] });
            g.nodes.len() - 1
        };
        let mut sum = push(&mut g, Node::Noise { scale: 3, detail: 2, seed: 0 });
        for seed in 1..9 {
            let n = push(&mut g, Node::Noise { scale: 3, detail: 2, seed });
            let add = push(&mut g, Node::Maths { op: MathOp::Highest, b: 0.0 });
            g.links.push(Link { from: (sum, 0), to: (add, 0) });
            g.links.push(Link { from: (n, 0), to: (add, 1) });
            sum = add;
        }
        let levels = push(&mut g, Node::Levels { low: 0.5, high: 0.9, mid: 1.0 });
        let colourise = push(&mut g, Node::Colourise { dark: [30, 20, 10], light: [200, 180, 120] });
        let out = push(&mut g, Node::Output);
        g.links.push(Link { from: (sum, 0), to: (levels, 0) });
        g.links.push(Link { from: (levels, 0), to: (colourise, 0) });
        g.links.push(Link { from: (colourise, 0), to: (out, 0) });
        g.links.push(Link { from: (levels, 0), to: (out, 3) });
        (g, levels, colourise)
    }

    /// What a shader declares it reads, the material hands it, and the folder holds, all agree.
    fn assert_wired(files: &[PathBuf], size: u32) {
        let shader = text_of(files, "gdshader");
        let tres = text_of(files, "tres");
        let wanted: Vec<&str> = shader.lines().filter_map(|l| l.strip_prefix("uniform sampler2D ")).filter_map(|l| l.split([' ', ':']).next()).collect();
        for w in &wanted {
            assert!(tres.contains(&format!("shader_parameter/{w} = ExtResource(")), "{w} is set in the material:\n{tres}");
        }
        assert_eq!(tres.matches("shader_parameter/").count(), wanted.len() + tres.matches("shader_parameter/height_scale").count(), "the material sets nothing the shader doesn't read:\n{tres}");
        for line in tres.lines().filter(|l| l.contains("type=\"Texture2D\"")) {
            let file = line.split("path=\"").nth(1).unwrap().split('"').next().unwrap();
            let path = files.iter().find(|f| f.file_name().is_some_and(|n| n == file)).unwrap_or_else(|| panic!("{file} is written"));
            assert_eq!(image::image_dimensions(path).unwrap(), (size, size), "{file} is the map size");
        }
        let steps: usize = tres.split("load_steps=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert_eq!(steps, tres.matches("[ext_resource").count() + 1, "load_steps counts the resources and the material");
    }

    #[test]
    fn pictures_are_the_map_size_and_everything_is_wired() {
        let dir = scratch("wired");
        let (big, _, _) = big_graph();
        for (name, g, live) in [("brass", Graph::default(), None), ("big", big.clone(), None), ("whole", big, Some(Vec::new()))] {
            let mut opts = ShaderOptions::new(96);
            opts.live = live;
            let files = g.write_godot_shader(&dir.join(name), name, &opts).unwrap();
            assert_wired(&files, 96);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn relief_goes_out_as_a_normal_map_and_parallax() {
        let dir = scratch("relief");
        // Height wired to the output: the shader reads a normal map and a height map.
        let (g, _, _) = big_graph();
        let files = g.write_godot_shader(&dir, "relief", &ShaderOptions::new(64)).unwrap();
        let shader = text_of(&files, "gdshader");
        for line in ["NORMAL_MAP = texture(normal_tex, uv).rgb;", "uniform sampler2D height_tex", "uniform float height_scale", "hint_normal"] {
            assert!(shader.contains(line), "{line}:\n{shader}");
        }
        assert!(text_of(&files, "tres").contains("shader_parameter/height_scale = 5.000"));
        assert!(files.iter().any(|f| f.ends_with("relief_normal.png")) && files.iter().any(|f| f.ends_with("relief_height.png")));
        // A relief depth worked out for the open model goes in as it is.
        let mut opts = ShaderOptions::new(64);
        opts.relief = Some(2.5);
        let files = g.write_godot_shader(&dir, "relief", &opts).unwrap();
        assert!(text_of(&files, "tres").contains("shader_parameter/height_scale = 2.500"));
        // Nothing wired to height, or a height that never changes: flat, so no normal map is written.
        let mut flat = g.clone();
        flat.links.retain(|l| l.to.1 != 3);
        let files = flat.write_godot_shader(&dir.join("flat"), "flat", &ShaderOptions::new(64)).unwrap();
        assert!(!text_of(&files, "gdshader").contains("NORMAL_MAP"));
        assert!(!files.iter().any(|f| f.to_string_lossy().contains("normal")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_big_graph_keeps_the_chosen_settings_live() {
        let dir = scratch("live");
        let (g, levels, colourise) = big_graph();
        assert!(g.shader_is_big());
        let choices: Vec<usize> = g.shader_live_choices().into_iter().map(|(n, _)| n).collect();
        assert_eq!(choices, [levels, colourise], "the levels and the colourise, and not the additions (nothing to set) or the noises (pictures)");
        // Everything on offer: the colourise's and levels' numbers are uniforms over one picture of the rest.
        let files = g.write_godot_shader(&dir.join("all"), "all", &ShaderOptions::new(64)).unwrap();
        let shader = text_of(&files, "gdshader");
        for u in [format!("uniform vec3 dark_{colourise} : source_color"), format!("uniform float low_{levels}"), "uniform sampler2D baked_".to_owned()] {
            assert!(shader.contains(&u), "{u}:\n{shader}");
        }
        assert!(!shader.contains("tint"), "live, not a whole picture");
        assert_eq!(files.iter().filter(|f| f.to_string_lossy().contains("_colour.png")).count(), 1, "only the part that can't stay live is drawn");
        // Only the colourise: the levels are written in.
        let mut opts = ShaderOptions::new(64);
        opts.live = Some(vec![colourise]);
        let shader = text_of(&g.write_godot_shader(&dir.join("one"), "one", &opts).unwrap(), "gdshader");
        assert!(shader.contains("uniform vec3 dark_") && !shader.contains("uniform float low_"), "{shader}");
        // None: all of it as pictures, with tint and scales on top.
        opts.live = Some(Vec::new());
        let shader = text_of(&g.write_godot_shader(&dir.join("none"), "none", &opts).unwrap(), "gdshader");
        for u in ["uniform vec3 tint", "uniform float roughness_scale", "uniform sampler2D colour_tex : source_color"] {
            assert!(shader.contains(u), "{u}:\n{shader}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The sums are done on stored colours, as the graph does them, and made linear at the end.
    #[test]
    fn colours_are_summed_as_stored_and_made_linear_last() {
        let dir = scratch("space");
        let shader = text_of(&Graph::default().write_godot_shader(&dir, "space", &ShaderOptions::new(64)).unwrap(), "gdshader");
        assert!(shader.contains("enc_(colour_1)") && shader.contains("vec3 albedo = lin_("), "{shader}");
        assert!(!shader.contains("source_color, repeat_enable"), "pictures are read as they are: {shader}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Height rising down the image tilts the normal up the image (green over half), and rising to
    /// the right tilts it left (red under half), as the viewport's own normals do.
    /// A picture goes out as a texture the shader samples (the picture itself written beside it),
    /// a Transform 2D over it as the sums on the coordinates, and a gradient map as a chain of
    /// mixes between its stops.
    #[test]
    fn an_image_a_transform_and_a_gradient_map_are_written_into_the_shader() {
        let dir = std::env::temp_dir().join(format!("umber-picture-nodes-{}", std::process::id()));
        let g = crate::graph::picture_node_tests::picture_graph(Some(Node::Transform2D { tile: [3, 2], offset: [0.1, 0.0], rotate: 90.0 }));
        let files = g.write_godot_shader(&dir, "Bricks photo", &ShaderOptions::new(32)).unwrap();
        let text = std::fs::read_to_string(files.iter().find(|f| f.extension().is_some_and(|e| e == "gdshader")).unwrap()).unwrap();
        assert!(text.contains("uniform sampler2D image_"), "the picture is a texture uniform: {text}");
        assert!(text.contains("_r = vec2(") && text.contains("vec2(3.0, 2.0)"), "the transform is inline maths: {text}");
        assert!(text.contains("texture(image_") && text.contains("_r).rgb"), "sampled where the transform lands: {text}");
        let picture = files.iter().find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().contains("_image_"))).expect("the picture is written beside the shader");
        assert_eq!(image::open(picture).unwrap().to_rgba8().width(), 8);
        let material = std::fs::read_to_string(files.last().unwrap()).unwrap();
        assert!(material.contains("image_"), "the material wires it: {material}");

        let mut g = Graph::default();
        let out = g.output().unwrap();
        let n = g.nodes.len();
        g.nodes.push(Placed { node: Node::Value(0.3), at: [0.0; 2] });
        g.nodes.push(Placed { node: Node::GradientMap { stops: vec![Stop { at: 1.0, colour: [0, 0, 255] }, Stop { at: 0.0, colour: [255, 0, 0] }, Stop { at: 0.5, colour: [0, 255, 0] }] }, at: [0.0; 2] });
        assert!(g.connect((n, 0), (n + 1, 0)) && g.connect((n + 1, 0), (out, 0)));
        let files = g.write_godot_shader(&dir, "Ramp", &ShaderOptions::new(32)).unwrap();
        let text = std::fs::read_to_string(files.iter().find(|f| f.extension().is_some_and(|e| e == "gdshader")).unwrap()).unwrap();
        assert_eq!(text.matches("= mix(n").count(), 2, "a mix to each stop after the first: {text}");
        assert!(text.contains("vec3(1.0000, 0.0000, 0.0000)"), "the first stop by place is red: {text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn normals_lean_away_from_rising_height() {
        let size = 64u32;
        let rows: Vec<f32> = (0..size * size).map(|i| ((i / size) % 8) as f32 / 8.0).collect();
        let n = normal_from_height(&rows, size);
        let mid = ((3 * size + 20) * 3) as usize;
        assert!(n[mid].abs_diff(128) <= 1, "no lean across: {}", n[mid]);
        assert!(n[mid + 1] > 132, "up the image: {}", n[mid + 1]);
        let cols: Vec<f32> = (0..size * size).map(|i| ((i % size) % 8) as f32 / 8.0).collect();
        let n = normal_from_height(&cols, size);
        let mid = ((20 * size + 3) * 3) as usize;
        assert!(n[mid] < 123, "away from the right: {}", n[mid]);
        assert!(n[mid + 1].abs_diff(128) <= 1, "no lean down: {}", n[mid + 1]);
    }

    /// `cargo test --release time_shader_export -- --ignored --nocapture`: how long the export takes at each size.
    #[test]
    #[ignore]
    fn time_shader_export() {
        let dir = scratch("time");
        for m in [crate::materials::Material::Cobblestone, crate::materials::Material::Rust] {
            let g = crate::starter_build::build(m);
            for size in [1024, 2048, 4096] {
                let t = std::time::Instant::now();
                g.write_godot_shader(&dir, "t", &ShaderOptions::new(size)).unwrap();
                println!("{} at {size}: {:.2?}", m.name(), t.elapsed());
            }
        }
        let (g, _, _) = big_graph();
        for size in [1024, 2048, 4096] {
            let t = std::time::Instant::now();
            g.write_godot_shader(&dir, "t", &ShaderOptions::new(size)).unwrap();
            println!("big at {size}: {:.2?}", t.elapsed());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_starting_graph_writes_a_shader_and_its_textures() {
        let dir = scratch("shader");
        let files = Graph::default().write_godot_shader(&dir, "Grimy Brass", &ShaderOptions::new(64)).unwrap();
        let shader = std::fs::read_to_string(dir.join("grimy_brass.gdshader")).unwrap();
        assert!(shader.starts_with("// Made in Umber"));
        assert!(shader.contains("shader_type spatial;"));
        assert!(shader.contains("ALBEDO = albedo;") && shader.contains("vec3 albedo = lin_(n4_0);"), "the output reads the mix: {shader}");
        assert!(shader.contains("uniform float low_3"));
        let tres = std::fs::read_to_string(dir.join("grimy_brass.tres")).unwrap();
        assert!(tres.contains("type=\"ShaderMaterial\""));
        for f in &files {
            assert!(f.is_file(), "{f:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
