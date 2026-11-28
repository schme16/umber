//! Material graphs drawn on the GPU: the graph is written out as a WGSL compute shader, one
//! function for each node's output that calls the functions of whatever feeds it, so a node
//! that reads its input somewhere else (warp, blur, scatter) just calls it at another point.
//! The same sums as [`crate::graph`]'s CPU drawing, so the two agree, but fast enough to draw
//! fills at 2048 and more. Patterns and starter materials are drawn on the CPU once and
//! sampled as textures, as the CPU does.

use std::collections::HashMap;
use std::fmt::Write as _;

use eframe::egui_wgpu::wgpu;

use crate::brush_texture::{GpuTexture, Pixels};
use crate::graph::{Graph, Kind, Node, Val};
use crate::mesh::Image;

/// Source textures (patterns and materials, two maps each) a graph can sample before it's
/// drawn on the CPU instead: a stage can bind 16 textures, and the two outputs take two more.
const MAX_SOURCES: usize = 7;

fn f(v: f32) -> String {
    if v.is_finite() { format!("{v:?}") } else { "0.0".into() }
}

fn u(v: u32) -> String {
    format!("{v}u")
}

fn i(v: i32) -> String {
    format!("{v}i")
}

fn rgb(c: &[u8; 3]) -> String {
    format!("vec3<f32>({}, {}, {})", f(c[0] as f32 / 255.0), f(c[1] as f32 / 255.0), f(c[2] as f32 / 255.0))
}

fn ty(k: Kind) -> &'static str {
    match k {
        Kind::Colour => "vec3<f32>",
        Kind::Value => "f32",
    }
}

fn convert(expr: String, have: Kind, want: Kind) -> String {
    match (have, want) {
        (Kind::Colour, Kind::Value) => format!("dot({expr}, vec3<f32>(0.2126, 0.7152, 0.0722))"),
        (Kind::Value, Kind::Colour) => format!("vec3<f32>({expr})"),
        _ => expr,
    }
}

fn literal(v: Val, want: Kind) -> String {
    match v {
        Val::C(c) => convert(format!("vec3<f32>({}, {}, {})", f(c[0]), f(c[1]), f(c[2])), Kind::Colour, want),
        Val::V(v) => convert(f(v), Kind::Value, want),
    }
}

/// What each node's inputs are read as, in the node's own sums.
fn input_kind(node: &Node, j: usize) -> Kind {
    node.inputs().get(j).map_or(Kind::Value, |x| x.1)
}

const PRELUDE: &str = r#"
@group(0) @binding(0) var out_colour: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(1) var out_surface: texture_storage_2d<rgba8unorm, write>;
// Glow, sheen and subsurface, written only by a graph that feeds one of them. Past where the
// sources and softs go.
@group(0) @binding(40) var out_effects: texture_storage_2d<rgba8unorm, write>;

fn remi(a: i32, n: i32) -> i32 {
    return ((a % n) + n) % n;
}

fn wrap(q: vec2<f32>) -> vec2<f32> {
    return q - floor(q);
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    var h = (bitcast<u32>(x) * 0x27d4eb2du) ^ (bitcast<u32>(y) * 0x165667b1u) ^ (seed * 0x9e3779b9u);
    h = (h ^ (h >> 15u)) * 0x85ebca6bu;
    h = (h ^ (h >> 13u)) * 0xc2b2ae35u;
    h = h ^ (h >> 16u);
    return f32(h & 0xffffffu) / 16777215.0;
}

fn noise2(x: f32, y: f32, px: i32, py: i32, seed: u32) -> f32 {
    let xi = i32(floor(x));
    let yi = i32(floor(y));
    let fx = x - f32(xi);
    let fy = y - f32(yi);
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let px1 = max(px, 1);
    let py1 = max(py, 1);
    let a00 = hash(remi(xi, px1), remi(yi, py1), seed);
    let a10 = hash(remi(xi + 1, px1), remi(yi, py1), seed);
    let a01 = hash(remi(xi, px1), remi(yi + 1, py1), seed);
    let a11 = hash(remi(xi + 1, px1), remi(yi + 1, py1), seed);
    let a = a00 + (a10 - a00) * sx;
    let b = a01 + (a11 - a01) * sx;
    return a + (b - a) * sy;
}

fn fbm(u: f32, v: f32, cells: i32, octaves: u32, seed: u32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var total = 0.0;
    var period = cells;
    for (var o = 0u; o < octaves; o = o + 1u) {
        sum = sum + noise2(u * f32(period), v * f32(period), period, period, seed + o) * amp;
        total = total + amp;
        amp = amp * 0.5;
        period = period * 2;
    }
    return sum / total;
}

/// Nearest point, next nearest, and the nearest one's number.
fn cells(p: vec2<f32>, n: i32, seed: u32) -> vec3<f32> {
    let q = p * f32(n);
    let ix = i32(floor(q.x));
    let iy = i32(floor(q.y));
    var f1 = 3.4e38;
    var f2 = 3.4e38;
    var id = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let cx = ix + dx;
            let cy = iy + dy;
            let wx = remi(cx, n);
            let wy = remi(cy, n);
            let c = vec2<f32>(f32(cx) + 0.1 + 0.8 * hash(wx, wy, seed), f32(cy) + 0.1 + 0.8 * hash(wx, wy, seed + 1u));
            let d = length(q - c);
            if d < f1 {
                f2 = f1;
                f1 = d;
                id = hash(wx, wy, seed + 2u);
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    return vec3<f32>(f1, f2, id);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn texel_of(p: f32, n: i32) -> i32 {
    return clamp(i32(p * f32(n)), 0, n - 1);
}
"#;

/// A graph written out as WGSL, and what it needs bound beside the two outputs.
pub struct Program {
    pub code: String,
    /// The nodes whose pictures it samples (patterns and materials), in binding order.
    pub sources: Vec<usize>,
    /// The Soften nodes, in the order they're drawn: each reads a picture of what feeds it.
    pub softs: Vec<usize>,
    /// The Weather nodes, in the order their age and wear are read from the live values.
    pub weathers: Vec<usize>,
}

/// Weather nodes whose age and wear can change without the shader being made again.
const MAX_WEATHERS: usize = 8;

/// The nodes `roots` need, inputs before the nodes that read them. A Soften node's input is
/// drawn on its own, in an earlier pass, so the walk stops there.
fn walk(g: &Graph, roots: &[usize]) -> Vec<usize> {
    fn visit(g: &Graph, n: usize, seen: &mut Vec<bool>, order: &mut Vec<usize>) {
        if std::mem::replace(&mut seen[n], true) {
            return;
        }
        if !matches!(g.nodes[n].node, Node::Soften { .. }) {
            for l in g.links.iter().filter(|l| l.to.0 == n) {
                visit(g, l.from.0, seen, order);
            }
        }
        order.push(n);
    }
    let mut seen = vec![false; g.nodes.len()];
    let mut order = Vec::new();
    for &r in roots {
        visit(g, r, &mut seen, &mut order);
    }
    order
}

/// Whether a node's outputs all come from one sum, worked out once.
fn is_surface(node: &Node) -> bool {
    matches!(node, Node::Weather { .. } | Node::Finish { .. })
}

/// What feeds input `j` of node `n` at the point `p`, as an expression in the straight-line
/// code, which names each output it has worked out `v{node}_{output}`.
fn arg(g: &Graph, n: usize, j: usize) -> String {
    let want = input_kind(&g.nodes[n].node, j);
    match g.links.iter().find(|l| l.to == (n, j)) {
        Some(l) => {
            let have = g.nodes[l.from.0].node.outputs()[l.from.1].1;
            convert(format!("v{}_{}", l.from.0, l.from.1), have, want)
        }
        // A Weather or Finish node's soft height is its own height until one is plugged in.
        None if is_surface(&g.nodes[n].node) && j == 4 => arg(g, n, 3),
        None => literal(g.nodes[n].node.default_input(j), want),
    }
}

/// Straight-line code that works out `order`'s nodes once each at `p`.
fn straight(g: &Graph, order: &[usize]) -> String {
    let mut s = String::new();
    for &n in order {
        let node = &g.nodes[n].node;
        if matches!(node, Node::Output) {
            continue;
        }
        // A Soften node reads its own picture, drawn earlier, not what feeds it.
        let args: String = if matches!(node, Node::Soften { .. }) { ", 0.0".into() } else { (0..node.inputs().len()).map(|j| format!(", {}", arg(g, n, j))).collect() };
        if is_surface(node) {
            let _ = writeln!(s, "    let t{n} = tx{n}(p{args});");
            for (k, field) in ["c", "r", "m", "h"].iter().enumerate() {
                let _ = writeln!(s, "    let v{n}_{k} = t{n}.{field};");
            }
        } else {
            for k in 0..node.outputs().len() {
                let _ = writeln!(s, "    let v{n}_{k} = s{n}_{k}(p{args});");
            }
        }
    }
    s
}

/// The graph as a compute shader. Each node is a function of the point it's asked at, called
/// by the nodes that read it, so a node that reads its input somewhere else (warp, blur,
/// scatter) just calls it at another point; at the texel being drawn the nodes are worked out
/// once each in order, so one that feeds many isn't drawn many times. `None` if it needs more
/// pictures than a shader can take.
pub fn wgsl(g: &Graph) -> Option<Program> {
    let sources: Vec<usize> = g.nodes.iter().enumerate().filter(|(_, n)| matches!(n.node, Node::Pattern(_) | Node::Material(_) | Node::Image(_))).map(|(k, _)| k).collect();
    // Soften nodes after the ones that feed them.
    let mut softs: Vec<usize> = Vec::new();
    let mut todo: Vec<usize> = g.nodes.iter().enumerate().filter(|(_, n)| matches!(n.node, Node::Soften { .. })).map(|(k, _)| k).collect();
    while !todo.is_empty() {
        let pick = todo.iter().position(|&k| todo.iter().all(|&j| j == k || !g.feeds(j, k))).unwrap_or(0);
        softs.push(todo.remove(pick));
    }
    let weathers: Vec<usize> = g.nodes.iter().enumerate().filter(|(_, n)| matches!(n.node, Node::Weather { .. })).map(|(k, _)| k).collect();
    if sources.len() > MAX_SOURCES || sources.len() * 2 + softs.len() > 16 || weathers.len() > MAX_WEATHERS {
        return None;
    }
    let mut s = String::from(PRELUDE);
    s.push_str(include_str!("shaders/graph_weather.wgsl"));
    let _ = writeln!(s, "@group(0) @binding(2) var out_stage: texture_storage_2d<r32float, write>;");
    let _ = writeln!(s, "@group(0) @binding(3) var<uniform> live: array<vec4<f32>, {MAX_WEATHERS}>;");
    for (slot, node) in sources.iter().enumerate() {
        let _ = writeln!(s, "@group(0) @binding({}) var src_c{node}: texture_2d<f32>;", 4 + slot * 2);
        let _ = writeln!(s, "@group(0) @binding({}) var src_s{node}: texture_2d<f32>;", 5 + slot * 2);
    }
    for (slot, node) in softs.iter().enumerate() {
        let _ = writeln!(s, "@group(0) @binding({}) var soft{node}: texture_2d<f32>;", 4 + sources.len() * 2 + slot);
    }
    for (n, placed) in g.nodes.iter().enumerate() {
        let node = &placed.node;
        let m = node.inputs().len();
        // The inputs: what's plugged in, or the node's own default, read from anywhere.
        for j in 0..m {
            let want = input_kind(node, j);
            let body = match g.links.iter().find(|l| l.to == (n, j)) {
                Some(l) => {
                    let have = g.nodes[l.from.0].node.outputs()[l.from.1].1;
                    convert(format!("n{}_{}(p)", l.from.0, l.from.1), have, want)
                }
                None if is_surface(node) && j == 4 => format!("i{n}_3(p)"),
                None => literal(node.default_input(j), want),
            };
            let _ = writeln!(s, "fn i{n}_{j}(p: vec2<f32>) -> {} {{ return {body}; }}", ty(want));
        }
        let params: String = (0..m).map(|j| format!(", x{j}: {}", ty(input_kind(node, j)))).collect();
        let calls: String = (0..m).map(|j| format!(", i{n}_{j}(p)")).collect();
        if is_surface(node) {
            let call = match node {
                Node::Weather { rules, seed, .. } => {
                    let ord = weathers.iter().position(|&w| w == n).unwrap_or(0);
                    let look = |l: &Option<crate::materials::Look>| match l {
                        Some(l) => (1.0, l.colour, l.rough, l.metal),
                        None => (0.0, [0.0; 3], 0.0, 0.0),
                    };
                    let (film, under, scuff) = (look(&rules.film), look(&rules.under), look(&rules.scuff));
                    let v3 = |c: [f32; 3]| format!("vec3<f32>({}, {}, {})", f(c[0]), f(c[1]), f(c[2]));
                    let _ = writeln!(
                        s,
                        "fn rules{n}() -> Rules {{ return Rules({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}); }}",
                        v3(rules.tone),
                        f(rules.dull),
                        f(rules.fade),
                        f(film.0),
                        v3(film.1),
                        f(film.2),
                        f(film.3),
                        f(rules.reach),
                        i(rules.patches.max(1)),
                        f(rules.grime),
                        f(under.0),
                        v3(under.1),
                        f(under.2),
                        f(under.3),
                        f(rules.under_rusts as u8 as f32),
                        f(scuff.0),
                        v3(scuff.1),
                        f(scuff.2),
                        f(scuff.3),
                        f(rules.polish),
                        i(rules.chips.max(0)),
                        f(rules.flatten)
                    );
                    format!("weather_run(rules{n}(), {}, p, x0, x1, x2, x3, x4, live[{ord}u].x, live[{ord}u].y)", u(*seed))
                }
                Node::Finish { seed } => format!("finish_run({}, p, x0, x1, x2, x3, x4)", u(*seed)),
                _ => unreachable!(),
            };
            let _ = writeln!(s, "fn tx{n}(p: vec2<f32>{params}) -> Tx {{ return {call}; }}");
            for (k, field) in ["c", "r", "m", "h"].iter().enumerate() {
                let _ = writeln!(s, "fn n{n}_{k}(p: vec2<f32>) -> {} {{ return tx{n}(p{calls}).{field}; }}", ty(node.outputs()[k].1));
            }
            continue;
        }
        for (k, (_, kind)) in node.outputs().iter().enumerate() {
            let _ = writeln!(s, "fn n{n}_{k}(p: vec2<f32>) -> {} {{\n{}\n}}", ty(*kind), node_body(node, n, k, false));
            let _ = writeln!(s, "fn s{n}_{k}(p: vec2<f32>{params}) -> {} {{\n{}\n}}", ty(*kind), node_body(node, n, k, true));
        }
    }
    // The material: what feeds the output, drawn at each texel.
    let out = g.output();
    let order = out.map_or_else(Vec::new, |o| walk(g, &[o]));
    let read = |j: usize| match out {
        Some(o) => arg(g, o, j),
        None => literal(Node::Output.default_input(j), input_kind(&Node::Output, j)),
    };
    let _ = writeln!(
        s,
        r#"
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {{
    let size = textureDimensions(out_colour);
    if gid.x >= size.x || gid.y >= size.y {{
        return;
    }}
    let p = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(size);
{}    let c = clamp({}, vec3<f32>(0.0), vec3<f32>(1.0));
    let r = {};
    let m = {};
    let h = {};
    let t = {};
    let cut = {};
{}    textureStore(out_colour, vec2<i32>(gid.xy), vec4<f32>(c, clamp(cut, 0.0, 1.0)));
    // The surface's alpha is how solid it is: how much light passes through is taken from one.
    textureStore(out_surface, vec2<i32>(gid.xy), vec4<f32>(clamp(vec3<f32>(h, r, m), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0 - clamp(t, 0.0, 1.0)));
}}"#,
        straight(g, &order),
        read(0),
        read(1),
        read(2),
        read(3),
        read(4),
        read(8),
        if g.has_effects() {
            format!("    textureStore(out_effects, vec2<i32>(gid.xy), vec4<f32>(clamp(vec3<f32>({}, {}, {}), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));\n", read(5), read(6), read(7))
        } else {
            String::new()
        }
    );
    // Each Soften node's input, drawn over the whole square before the picture is.
    for &n in &softs {
        let from = g.links.iter().find(|l| l.to == (n, 0)).map(|l| l.from.0);
        let order = from.map_or_else(Vec::new, |f| walk(g, &[f]));
        let _ = writeln!(
            s,
            r#"
@compute @workgroup_size(8, 8)
fn stage{n}(@builtin(global_invocation_id) gid: vec3<u32>) {{
    let size = textureDimensions(out_stage);
    if gid.x >= size.x || gid.y >= size.y {{
        return;
    }}
    let p = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(size);
{}    textureStore(out_stage, vec2<i32>(gid.xy), vec4<f32>({}, 0.0, 0.0, 1.0));
}}"#,
            straight(g, &order),
            arg(g, n, 0)
        );
    }
    Some(Program { code: s, sources, softs, weathers })
}

/// One output's sums, mirroring [`Graph::eval`].
fn node_body(node: &Node, n: usize, k: usize, args: bool) -> String {
    let inp = |j: usize| if args { format!("x{j}") } else { format!("i{n}_{j}(p)") };
    let at = |j: usize, q: &str| format!("i{n}_{j}(wrap({q}))");
    match node {
        Node::Output => "    return 0.0;".into(),
        Node::Colour(c) => format!("    return {};", rgb(c)),
        Node::Value(v) => format!("    return {};", f(*v)),
        Node::Noise { scale, detail, seed } => format!("    return fbm(p.x, p.y, {}, {}, {});", i((*scale).max(1) as i32), u((*detail).clamp(1, 8)), u(*seed)),
        Node::Image(_) => {
            let pick = match k {
                0 => "return c.rgb;",
                1 => "return dot(c.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));",
                _ => "return c.a;",
            };
            format!("    let size = i32(textureDimensions(src_c{n}).x);\n    let t = vec2<i32>(texel_of(p.x, size), texel_of(p.y, size));\n    let c = textureLoad(src_c{n}, t, 0);\n    {pick}")
        }
        Node::Transform2D { tile, offset, rotate } => {
            let (s, c) = rotate.to_radians().sin_cos();
            format!(
                "    let q = p - vec2<f32>(0.5) - vec2<f32>({}, {});\n    let r = vec2<f32>({} * q.x - {} * q.y, {} * q.x + {} * q.y);\n    return {};",
                f(offset[0]),
                f(offset[1]),
                f(c),
                f(s),
                f(s),
                f(c),
                at(0, &format!("r * vec2<f32>({}, {}) + vec2<f32>(0.5)", f(tile[0].max(1) as f32), f(tile[1].max(1) as f32)))
            )
        }
        Node::GradientMap { stops } => {
            let mut sorted = stops.clone();
            sorted.sort_by(|a, b| a.at.total_cmp(&b.at));
            match sorted.split_first() {
                None => format!("    return vec3<f32>(clamp({}, 0.0, 1.0));", inp(0)),
                Some((first, rest)) => {
                    let mut body = format!("    let t = clamp({}, 0.0, 1.0);\n    var c = {};\n", inp(0), rgb(&first.colour));
                    let mut before = *first;
                    for s in rest {
                        let _ = writeln!(body, "    c = mix(c, {}, clamp((t - {}) / {}, 0.0, 1.0));", rgb(&s.colour), f(before.at), f((s.at - before.at).max(1e-5)));
                        before = *s;
                    }
                    body.push_str("    return c;");
                    body
                }
            }
        }
        Node::Pattern(_) | Node::Material(_) => {
            let pattern = matches!(node, Node::Pattern(_));
            let pick = match (pattern, k) {
                (_, 0) => "return c.rgb;",
                (true, 1) => "return s.r;",
                (true, _) => "return s.g;",
                (false, 1) => "return s.g;",
                (false, 2) => "return s.b;",
                (false, _) => "return s.r;",
            };
            format!(
                "    let size = i32(textureDimensions(src_c{n}).x);\n    let t = vec2<i32>(texel_of(p.x, size), texel_of(p.y, size));\n    let c = textureLoad(src_c{n}, t, 0);\n    let s = textureLoad(src_s{n}, t, 0);\n    {pick}"
            )
        }
        Node::Mix => format!("    return mix({}, {}, clamp({}, 0.0, 1.0));", inp(0), inp(1), inp(2)),
        Node::Levels { low, high, mid } => format!(
            "    return pow(clamp(({} - {}) / {}, 0.0, 1.0), {});",
            inp(0),
            f(*low),
            f((high - low).max(1e-4)),
            f(1.0 / mid.max(0.05))
        ),
        Node::Invert => format!("    return 1.0 - {};", inp(0)),
        Node::Voronoi { scale, seed } => {
            let pick = ["min(v.x * 1.4, 1.0)", "min((v.y - v.x) * 3.0, 1.0)", "v.z"][k.min(2)];
            format!("    let v = cells(p, {}, {});\n    return {pick};", i((*scale).max(1) as i32), u(*seed))
        }
        Node::Blend(mode) => format!("    let a = {};\n    let b = {};\n    return mix(a, {}, clamp({}, 0.0, 1.0));", inp(0), inp(1), mode.glsl("a", "b").replace("vec3(", "vec3<f32>("), inp(2)),
        Node::Warp { amount } => format!(
            "    let e = 1.0 / 48.0;\n    let slope = vec2<f32>({} - {}, {} - {}) / (2.0 * e);\n    return {};",
            at(1, "p + vec2<f32>(e, 0.0)"),
            at(1, "p - vec2<f32>(e, 0.0)"),
            at(1, "p + vec2<f32>(0.0, e)"),
            at(1, "p - vec2<f32>(0.0, e)"),
            at(0, &format!("p - slope * {} * 0.01", f(*amount)))
        ),
        Node::Blur { radius } => format!(
            "    var sum = {};\n    for (var r = 0; r < 2; r = r + 1) {{\n        let ring = select(1.0, 0.5, r == 0);\n        for (var k = 0; k < 6; k = k + 1) {{\n            let a = (f32(k) + ring) / 6.0 * 6.2831855;\n            sum = sum + {};\n        }}\n    }}\n    return sum / 13.0;",
            inp(0),
            at(0, &format!("p + vec2<f32>(cos(a), sin(a)) * {} * ring", f(*radius)))
        ),
        Node::Colourise { dark, light } => format!("    return mix({}, {}, clamp({}, 0.0, 1.0));", rgb(dark), rgb(light), inp(0)),
        Node::Scatter { count, size, jitter, seed } => format!(
            r#"    let n = {n_};
    let q = p * f32(n);
    let ix = i32(floor(q.x));
    let iy = i32(floor(q.y));
    var best = vec3<f32>(0.0);
    var best_v = -1.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {{
        for (var dx = -1; dx <= 1; dx = dx + 1) {{
            let cx = ix + dx;
            let cy = iy + dy;
            let wx = remi(cx, n);
            let wy = remi(cy, n);
            let centre = vec2<f32>(f32(cx) + 0.5 + (hash(wx, wy, {seed}) - 0.5) * {jit}, f32(cy) + 0.5 + (hash(wx, wy, {seed} + 1u) - 0.5) * {jit});
            let scale = max({size} * (1.0 - 0.5 * {jit} * hash(wx, wy, {seed} + 2u)), 0.02);
            let ang = -hash(wx, wy, {seed} + 3u) * 6.2831855 * {jit};
            let d = q - centre;
            let local = vec2<f32>(cos(ang) * d.x - sin(ang) * d.y, sin(ang) * d.x + cos(ang) * d.y) / scale;
            if abs(local.x) > 0.5 || abs(local.y) > 0.5 {{
                continue;
            }}
            let c = {sample};
            let v = luma(c);
            if v > best_v {{
                best = c;
                best_v = v;
            }}
        }}
    }}
    return best;"#,
            n_ = i((*count).max(1) as i32),
            seed = u(*seed),
            jit = f(*jitter),
            size = f(*size),
            sample = at(0, "local + vec2<f32>(0.5)")
        ),
        Node::Streaks { scale, stretch, angle, seed } => {
            let (dir, wraps) = crate::graph::streak_axis(*angle);
            let pa = (*scale).max(1) as i32;
            let pc = ((*scale).max(1) as f32 * stretch.max(1.0)).round() as i32;
            format!(
                r#"    let dir = vec2<f32>({dx}, {dy});
    let along = dot(p, dir) * {wraps};
    let across = dot(p, vec2<f32>(-dir.y, dir.x)) * {wraps};
    let al = along - floor(along);
    let ac = across - floor(across);
    var v = 0.0;
    var amp = 0.5;
    var total = 0.0;
    for (var o = 0u; o < 4u; o = o + 1u) {{
        let k = i32(1u << o);
        v = v + noise2(al * f32({pa} * k), ac * f32({pc} * k), {pa} * k, {pc} * k, {seed} + o) * amp;
        total = total + amp;
        amp = amp * 0.5;
    }}
    return v / total;"#,
                dx = f(dir.x),
                dy = f(dir.y),
                wraps = f(wraps),
                pa = i(pa),
                pc = i(pc),
                seed = u(*seed)
            )
        }
        Node::Scratches { count, length, seed } => format!(
            r#"    var v = 0.0;
    for (var k = 0; k < {count}; k = k + 1) {{
        let h0 = hash(k, 7, {seed});
        let h1 = hash(k, 7, {seed} + 1u);
        let a = select(h1 * 3.1415927, 0.25 + 0.3 * (h1 - 0.5), h0 < 0.85);
        let half = {len} * (0.4 + 0.6 * hash(k, 7, {seed} + 2u)) * 0.5;
        let c = vec2<f32>(hash(k, 7, {seed} + 3u), hash(k, 7, {seed} + 4u));
        var d = wrap(p - c + vec2<f32>(0.5)) - vec2<f32>(0.5);
        let dir = vec2<f32>(cos(a), sin(a));
        let t = clamp(dot(d, dir), -half, half);
        d = d - dir * t;
        let w = 0.0015 + 0.002 * hash(k, 7, {seed} + 5u);
        let s = abs(t / max(half, 0.0001));
        let fade = 1.0 - s * s * s * s;
        v = max(v, clamp(1.0 - length(d) / w, 0.0, 1.0) * fade * (0.5 + 0.5 * hash(k, 7, {seed} + 6u)));
    }}
    return v;"#,
            count = i((*count).min(400) as i32),
            seed = u(*seed),
            len = f(*length)
        ),
        Node::Emboss { strength } => format!(
            "    let e = 1.0 / 512.0;\n    let slope = vec2<f32>({} - {}, {} - {}) / (2.0 * e);\n    return clamp(0.5 - (slope.x + slope.y) * 0.004 * {}, 0.0, 1.0);",
            at(0, "p + vec2<f32>(e, 0.0)"),
            at(0, "p - vec2<f32>(e, 0.0)"),
            at(0, "p + vec2<f32>(0.0, e)"),
            at(0, "p - vec2<f32>(0.0, e)"),
            f(*strength)
        ),
        Node::NormalMap { strength } => format!(
            "    let e = 1.0 / 512.0;\n    let slope = vec2<f32>({} - {}, {} - {}) / (2.0 * e);\n    let n = normalize(vec3<f32>(-slope.x * 0.04 * {s}, slope.y * 0.04 * {s}, 1.0));\n    return n * 0.5 + vec3<f32>(0.5);",
            at(0, "p + vec2<f32>(e, 0.0)"),
            at(0, "p - vec2<f32>(e, 0.0)"),
            at(0, "p + vec2<f32>(0.0, e)"),
            at(0, "p - vec2<f32>(0.0, e)"),
            s = f(*strength)
        ),
        Node::HeightBlend { contrast } => {
            let pick = if k == 0 { format!("mix({}, {}, t)", inp(0), inp(2)) } else { "ha + (hb - ha) * t".into() };
            format!(
                "    let ha = {};\n    let hb = {};\n    let t0 = clamp((hb - ha) / {} * 0.5 + 0.5, 0.0, 1.0);\n    let t = t0 * t0 * (3.0 - 2.0 * t0);\n    return {pick};",
                inp(1),
                inp(3),
                f(contrast.max(0.005))
            )
        }
        Node::Weave { count, seed } => format!(
            r#"    let n = {n_};
    let q = p * f32(n);
    let ix = i32(floor(q.x));
    let iy = i32(floor(q.y));
    let fx = q.x - f32(ix);
    let fy = q.y - f32(iy);
    let warp_top = remi(ix + iy, 2) == 0;
    let tx = hash(remi(ix, n), 3, {seed});
    let ty = hash(remi(iy, n), 3, {seed} + 1u);
    let rw = min(abs(fx - 0.5) * 2.0 / (0.82 + 0.1 * tx), 1.0);
    let rf = min(abs(fy - 0.5) * 2.0 / (0.82 + 0.1 * ty), 1.0);
    let bw = select(0.55 - 0.35 * sin(3.1415927 * fy), 0.55 + 0.45 * sin(3.1415927 * fy), warp_top);
    let bf = select(0.55 - 0.35 * sin(3.1415927 * fx), 0.55 + 0.45 * sin(3.1415927 * fx), !warp_top);
    let warp = sqrt(1.0 - rw * rw) * bw;
    let weft = sqrt(1.0 - rf * rf) * bf;
    {pick}"#,
            n_ = i((*count).max(1) as i32),
            seed = u(*seed),
            pick = if k == 0 {
                "return max(warp, weft);".to_string()
            } else {
                format!("return select(0.75 - 0.1 * hash(remi(iy, n), 3, {s} + 3u), 0.25 + 0.1 * hash(remi(ix, n), 3, {s} + 2u), warp >= weft);", s = u(*seed))
            }
        ),
        Node::Truchet { count, width, seed } => format!(
            r#"    let n = {n_};
    let q = p * f32(n);
    let ix = i32(floor(q.x));
    let iy = i32(floor(q.y));
    var g = vec2<f32>(q.x - f32(ix), q.y - f32(iy));
    if hash(remi(ix, n), remi(iy, n), {seed}) < 0.5 {{
        g.x = 1.0 - g.x;
    }}
    let d = min(abs(length(g) - 0.5), abs(length(g - vec2<f32>(1.0)) - 0.5));
    let t = clamp(1.0 - d / {w}, 0.0, 1.0);
    return sqrt(t * (2.0 - t));"#,
            n_ = i((*count).max(1) as i32),
            seed = u(*seed),
            w = f(width.max(0.01) * 0.5)
        ),
        Node::Fibres { count, length, seed } => format!(
            r#"    var v = 0.0;
    for (var k = 0; k < {count}; k = k + 1) {{
        let a = 0.15 * (hash(k, 11, {seed}) - 0.5);
        let half = {len} * (0.5 + 0.5 * hash(k, 11, {seed} + 1u)) * 0.5;
        let c = vec2<f32>(hash(k, 11, {seed} + 2u), hash(k, 11, {seed} + 3u));
        let d = wrap(p - c + vec2<f32>(0.5)) - vec2<f32>(0.5);
        let dir = vec2<f32>(cos(a), sin(a));
        let along = dot(d, dir);
        if abs(along) > half {{
            continue;
        }}
        let s = along / max(half, 0.0001);
        let bend = (hash(k, 11, {seed} + 4u) - 0.5) * 0.03 * (1.0 - s * s);
        let across = dot(d, vec2<f32>(-dir.y, dir.x)) - bend;
        let w = 0.002 + 0.004 * hash(k, 11, {seed} + 5u);
        let fade = 1.0 - abs(s) * abs(s) * abs(s);
        v = v + exp(-(across / w) * (across / w)) * fade * (0.3 + 0.4 * hash(k, 11, {seed} + 6u));
    }}
    return min(v, 1.0);"#,
            count = i((*count).min(400) as i32),
            seed = u(*seed),
            len = f(*length)
        ),
        Node::SlopeBlur { length } => format!(
            r#"    let e = 1.0 / 256.0;
    var at = p;
    var sum = {here};
    var n = 1.0;
    for (var k = 0; k < 8; k = k + 1) {{
        let slope = vec2<f32>({bx1} - {bx0}, {by1} - {by0});
        if dot(slope, slope) < 1e-10 {{
            break;
        }}
        at = at + normalize(slope) * {len} / 8.0;
        sum = sum + {sample};
        n = n + 1.0;
    }}
    return sum / n;"#,
            here = inp(0),
            bx1 = at(1, "at + vec2<f32>(e, 0.0)"),
            bx0 = at(1, "at - vec2<f32>(e, 0.0)"),
            by1 = at(1, "at + vec2<f32>(0.0, e)"),
            by0 = at(1, "at - vec2<f32>(0.0, e)"),
            len = f(*length),
            sample = at(0, "at")
        ),
        Node::Edges { width } => format!(
            "    let here = {};\n    var most = 0.0;\n    for (var k = 0; k < 8; k = k + 1) {{\n        let a = f32(k) / 8.0 * 6.2831855;\n        most = max(most, abs({} - here));\n    }}\n    return min(most * 4.0, 1.0);",
            inp(0),
            at(0, &format!("p + vec2<f32>(cos(a), sin(a)) * {}", f(width.max(0.001))))
        ),
        Node::Maths { op, .. } => format!("    return {};", op.wgsl(&inp(0), &inp(1))),
        Node::Smoothstep { from, to } => format!("    return ss({}, {}, {});", f(*from), f(*to), inp(0)),
        Node::Sum { base, weights } => {
            let terms: String = (0..6).filter(|&j| weights[j] != 0.0).map(|j| format!(" + {} * {}", f(weights[j]), inp(j))).collect();
            format!("    return {}{terms};", f(*base))
        }
        Node::Lines { cells, wobble, seed, turn } => format!(
            "    let q = vec2<f32>({} * p.x + {} * p.y, {} * p.x + {} * p.y + {});\n    return wavy(q, {}, {}, {});",
            f(turn[0]),
            f(turn[1]),
            f(turn[2]),
            f(turn[3]),
            inp(0),
            i((*cells).max(1) as i32),
            f(*wobble),
            u(*seed)
        ),
        Node::Cells { scale, seed } => {
            let pick = ["v.x", "v.y - v.x", "v.z"][k.min(2)];
            format!("    let v = cells(p + vec2<f32>({}, {}), {}, {});\n    return {pick};", inp(0), inp(1), i((*scale).max(1) as i32), u(*seed))
        }
        Node::Waves { ramp, across, down } => {
            let wave = if *ramp { "ph - floor(ph)" } else { "0.5 + 0.5 * sin(6.2831855 * ph)" };
            format!("    let ph = {} * p.x + {} * p.y + {};\n    return {wave};", f(*across), f(*down), inp(0))
        }
        Node::Twill { count, over, under, flip, seed } => {
            let thread = format!("hash(ui, select(vi, 0, up), {})", u(*seed));
            let pick = ["select(0.0, 1.0, up)", "sin(across * 3.1415927)", thread.as_str(), "abs(sin(across * 6.2831855))"][k.min(3)];
            format!(
                "    let u = p.x * {n_};\n    let v = p.y * {n_};\n    let ui = i32(floor(u));\n    let vi = i32(floor(v));\n    let up = remi({d}, {period}) < {over};\n    let across = select(v - floor(v), u - floor(u), up);\n    return {pick};",
                n_ = f((*count).max(1) as f32),
                d = if *flip { "ui + vi" } else { "ui - vi" },
                period = i(((*over + *under).max(1)) as i32),
                over = i(*over as i32)
            )
        }
        Node::Soften { .. } => format!("    let w = i32(textureDimensions(soft{n}).x);\n    return textureLoad(soft{n}, vec2<i32>(texel_of(p.x, w), texel_of(p.y, w)), 0).r;"),
        Node::Weather { .. } | Node::Finish { .. } => "    return 0.0;".into(),
    }
}

/// A graph's shader, compiled: the picture's pipeline, one for drawing each Soften node's
/// input, and the layout they share.
struct Compiled {
    main: wgpu::ComputePipeline,
    stages: Vec<wgpu::ComputePipeline>,
    layout: wgpu::BindGroupLayout,
}

/// Softening a picture of heights: a pass along its rows then one down its columns, each a
/// triangle of taps (what boxes of the same width laid over each other twice come to).
const SOFTEN_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<r32float, write>;
@group(0) @binding(2) var<storage, read> taps: array<f32>;
struct Pass {
    reach: i32,
    down: u32,
}
@group(0) @binding(3) var<uniform> pass_: Pass;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(src));
    if i32(gid.x) >= size.x || i32(gid.y) >= size.y {
        return;
    }
    let at = vec2<i32>(gid.xy);
    var sum = 0.0;
    for (var k = -pass_.reach; k <= pass_.reach; k = k + 1) {
        var t = at;
        if pass_.down == 0u {
            t.x = (at.x + k + size.x * 64) % size.x;
        } else {
            t.y = (at.y + k + size.y * 64) % size.y;
        }
        sum = sum + textureLoad(src, t, 0).r * taps[u32(k + pass_.reach)];
    }
    textureStore(dst, at, vec4<f32>(sum, 0.0, 0.0, 1.0));
}
"#;

/// A graph's shader compiled: its pipelines, or `None` when it doesn't compile (logged), which
/// shouldn't take the app down.
fn build(device: &wgpu::Device, prog: &Program) -> Option<Compiled> {
    let tex = |binding: u32, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    };
    let store = |binding: u32, format| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format, view_dimension: wgpu::TextureViewDimension::D2 },
        count: None,
    };
    let mut entries = vec![
        store(0, wgpu::TextureFormat::Rgba8Unorm),
        store(1, wgpu::TextureFormat::Rgba8Unorm),
        store(2, wgpu::TextureFormat::R32Float),
        store(40, wgpu::TextureFormat::Rgba8Unorm),
        wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        },
    ];
    for k in 0..prog.sources.len() * 2 {
        entries.push(tex(4 + k as u32, wgpu::TextureSampleType::Float { filterable: true }));
    }
    for k in 0..prog.softs.len() {
        entries.push(tex(4 + prog.sources.len() as u32 * 2 + k as u32, wgpu::TextureSampleType::Float { filterable: false }));
    }
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("material graph"), entries: &entries });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("material graph"), bind_group_layouts: &[Some(&layout)], ..Default::default() });
    // A shader that doesn't compile shouldn't take the app down: fall back instead.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("material graph"), source: wgpu::ShaderSource::Wgsl(prog.code.as_str().into()) });
    let make = |entry: &str| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("material graph"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        })
    };
    let main = make("main");
    let stages: Vec<wgpu::ComputePipeline> = prog.softs.iter().map(|n| make(&format!("stage{n}"))).collect();
    if let Some(e) = pollster::block_on(scope.pop()) {
        log::error!("material graph shader: {e}");
        #[cfg(test)]
        eprintln!("material graph shader: {e}");
        return None;
    }
    Some(Compiled { main, stages, layout })
}

/// Compiled graphs, by their shader, so dragging a slider back and forth doesn't recompile.
#[derive(Default)]
pub struct GraphGpu {
    pipelines: HashMap<String, Compiled>,
    soften: Option<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>,
    mip: Option<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>,
    ahead: Option<Ahead>,
}

/// Graphs being compiled on a worker ahead of being drawn (see [`GraphGpu::compile_ahead`]).
struct Ahead {
    done: std::sync::mpsc::Receiver<(String, Option<Compiled>)>,
    /// Shaders the worker has still to hand over.
    queued: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// Handed over, not yet drawn.
    ready: HashMap<String, Option<Compiled>>,
}

impl GraphGpu {
    /// Compile these graphs' shaders on a worker, in order and a few ahead, so drawing them one
    /// after another (the shelf's balls) doesn't spend 4 or 5 ms a graph compiling on the
    /// caller's thread. Replaces any list still being worked through.
    pub fn compile_ahead(&mut self, device: &wgpu::Device, graphs: Vec<Graph>) {
        let (send, done) = std::sync::mpsc::sync_channel(3);
        let queued = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let (device, list) = (device.clone(), queued.clone());
        let known: std::collections::HashSet<String> = self.pipelines.keys().cloned().collect();
        let spawned = std::thread::Builder::new().name("graph shaders".into()).spawn(move || {
            let progs: Vec<Program> = graphs.iter().filter_map(wgsl).filter(|p| !known.contains(&p.code)).collect();
            list.lock().expect("not poisoned").extend(progs.iter().map(|p| p.code.clone()));
            for prog in progs {
                let built = build(&device, &prog);
                // Gone: the list was replaced or the app is closing.
                if send.send((prog.code.clone(), built)).is_err() {
                    return;
                }
                list.lock().expect("not poisoned").remove(&prog.code);
            }
        });
        self.ahead = spawned.is_ok().then_some(Ahead { done, queued, ready: HashMap::new() });
    }

    /// The pipelines for this shader if the worker has them or is about to: waits for it rather
    /// than compiling the same shader twice.
    fn take_ahead(&mut self, code: &str) -> Option<Option<Compiled>> {
        let ahead = self.ahead.as_mut()?;
        while let Ok((c, built)) = ahead.done.try_recv() {
            ahead.ready.insert(c, built);
        }
        if !ahead.ready.contains_key(code) && ahead.queued.lock().expect("not poisoned").contains(code) {
            while let Ok((c, built)) = ahead.done.recv() {
                let found = c == code;
                ahead.ready.insert(c, built);
                if found {
                    break;
                }
            }
        }
        ahead.ready.remove(code)
    }

    fn compile(&mut self, device: &wgpu::Device, prog: &Program) -> bool {
        if self.pipelines.contains_key(&prog.code) {
            return true;
        }
        let built = match self.take_ahead(&prog.code) {
            Some(built) => built,
            None => build(device, prog),
        };
        let Some(compiled) = built else { return false };
        if self.pipelines.len() > 32 {
            self.pipelines.clear();
        }
        self.pipelines.insert(prog.code.clone(), compiled);
        true
    }

    fn soften_pipeline(&mut self, device: &wgpu::Device) -> &(wgpu::BindGroupLayout, wgpu::ComputePipeline) {
        self.soften.get_or_insert_with(|| {
            let entry = |binding: u32, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("soften"),
                entries: &[
                    entry(0, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }),
                    entry(1, wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::R32Float, view_dimension: wgpu::TextureViewDimension::D2 }),
                    entry(2, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }),
                    entry(3, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("soften"), bind_group_layouts: &[Some(&layout)], ..Default::default() });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("soften"), source: wgpu::ShaderSource::Wgsl(SOFTEN_WGSL.into()) });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("soften"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
            (layout, pipeline)
        })
    }

    /// The graph drawn `size` across, or `None` when it's one to leave to the CPU.
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, g: &Graph, size: u32) -> Option<Pixels> {
        let [colour, surface, fx] = self.draw(device, queue, g, size, false)?;
        let mut read = crate::texset::read_levels(device, queue, &[&colour, &surface, &fx], 0, 4).into_iter();
        let (colour, surface, fx) = (read.next().expect("three"), read.next().expect("three"), read.next().expect("three"));
        let effects = g.has_effects().then(|| Image { width: size, height: size, rgba: fx });
        Some(Pixels {
            colour: Image { width: size, height: size, rgba: colour },
            height: Image { width: size, height: size, rgba: surface },
            effects,
            rough_map: true,
            metal_map: true,
            found: g.found(),
        })
    }

    /// The graph drawn `size` across and left on the GPU, mips and all, ready to paint with:
    /// nothing is read back or uploaded again. With it, the colour texture, to read a small
    /// level of for a thumbnail.
    pub fn render_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, g: &Graph, size: u32) -> Option<(GpuTexture, wgpu::Texture)> {
        let [colour, surface, fx] = self.draw(device, queue, g, size, true)?;
        let found = g.found();
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        // The same as [`Pixels::maps_of_effects`] and [`Pixels::has_transmission`], from the
        // graph rather than its pixels.
        let has = |w| g.has_effects() && found.contains(&w);
        let effects = if g.has_effects() { view(&fx) } else { crate::brush_texture::upload(device, queue, "brush texture effects", &Image { width: 1, height: 1, rgba: vec![0, 0, 0, 255] }) };
        let gpu = GpuTexture {
            colour: view(&colour),
            height: view(&surface),
            maps: [true, true],
            trans: found.contains(&"transmission"),
            effects,
            fx: [has("glow"), has("sheen"), has("subsurface"), found.contains(&"cut-out")],
            // A graph's colour is solid unless it says it cuts holes.
            opaque: !found.contains(&"cut-out"),
            // Read from a small level of the colour: 128 across is plenty to see which way it streaks.
            grain: {
                let level = (size / 128).max(1).trailing_zeros();
                let (small, rgba) = crate::texset::read_level(device, queue, &colour, level, 4);
                crate::brush_texture::Grain::of_rgba(&rgba, small, small)
            },
        };
        Some((gpu, colour))
    }

    /// The graph's colour, surface and effects (1 across unless it has effects), drawn on the
    /// GPU; with `mips`, each with a full chain of mips made the same way as
    /// [`crate::brush_texture::upload`] makes them.
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, g: &Graph, size: u32, mips: bool) -> Option<[wgpu::Texture; 3]> {
        use wgpu::util::DeviceExt as _;
        let prog = wgsl(g)?;
        if !self.compile(device, &prog) {
            return None;
        }
        self.soften_pipeline(device);
        if mips {
            self.mip_pipeline(device);
        }

        let levels_of = |w: u32| if mips { 32 - w.leading_zeros() } else { 1 };
        let tex = |label: &str, w: u32, h: u32, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: if format == wgpu::TextureFormat::Rgba8Unorm && usage & wgpu::TextureUsages::COPY_SRC == wgpu::TextureUsages::COPY_SRC { levels_of(w.max(h)) } else { 1 },
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        let store_read = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        // What's kept: the colour, surface and effects, sampled when painted with.
        let kept = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        let out = [tex("graph colour", size, size, rgba, kept), tex("graph surface", size, size, rgba, kept)];
        // Stand-ins for the outputs a pass doesn't write.
        let dummy = [
            tex("graph unused", 1, 1, rgba, wgpu::TextureUsages::STORAGE_BINDING),
            tex("graph unused", 1, 1, rgba, wgpu::TextureUsages::STORAGE_BINDING),
            tex("graph unused", 1, 1, wgpu::TextureFormat::R32Float, wgpu::TextureUsages::STORAGE_BINDING),
            tex("graph unused", 1, 1, rgba, wgpu::TextureUsages::STORAGE_BINDING),
        ];
        let upload = |img: &Image| {
            let t = tex("graph source", img.width, img.height, rgba, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
            queue.write_texture(t.as_image_copy(), &img.rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(img.width * 4), rows_per_image: Some(img.height) }, t.size());
            t
        };
        let mut source_textures = Vec::new();
        for &n in &prog.sources {
            let px = match &g.nodes[n].node {
                Node::Pattern(pattern) => crate::generators::pixels(pattern),
                Node::Material(m) => crate::materials::pixels(*m),
                Node::Image(b) => crate::brush_texture::Pixels::from_image(Image::clone(&b.at_size(size))),
                _ => unreachable!("only patterns, materials and images are sources"),
            };
            source_textures.push(upload(&px.colour));
            source_textures.push(upload(&px.height));
        }
        let r32 = wgpu::TextureFormat::R32Float;
        // Each Soften node: what feeds it, that along its rows, and the finished picture.
        let stage_textures: Vec<[wgpu::Texture; 3]> = prog.softs.iter().map(|_| [tex("soften in", size, size, r32, store_read), tex("soften rows", size, size, r32, store_read), tex("soften", size, size, r32, store_read)]).collect();
        let mut live = [[0.0f32; 4]; MAX_WEATHERS];
        for (k, &n) in prog.weathers.iter().enumerate() {
            if let Node::Weather { age, wear, .. } = g.nodes[n].node {
                live[k] = [age.clamp(0.0, 1.0), wear.clamp(0.0, 1.0), 0.0, 0.0];
            }
        }
        let live_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("graph live values"), contents: bytemuck::cast_slice(&live), usage: wgpu::BufferUsages::UNIFORM });
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let source_views: Vec<wgpu::TextureView> = source_textures.iter().map(view).collect();
        let soft_views: Vec<wgpu::TextureView> = stage_textures.iter().map(|t| view(&t[2])).collect();
        let compiled = &self.pipelines[&prog.code];
        // The bind group a pass uses: its three targets, then everything it may read.
        let group = |targets: [&wgpu::TextureView; 4]| {
            let mut entries: Vec<wgpu::BindGroupEntry> = targets.iter().enumerate().map(|(b, v)| wgpu::BindGroupEntry { binding: if b == 3 { 40 } else { b as u32 }, resource: wgpu::BindingResource::TextureView(v) }).collect();
            entries.push(wgpu::BindGroupEntry { binding: 3, resource: live_buffer.as_entire_binding() });
            for (b, v) in source_views.iter().chain(&soft_views).enumerate() {
                entries.push(wgpu::BindGroupEntry { binding: 4 + b as u32, resource: wgpu::BindingResource::TextureView(v) });
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("material graph"), layout: &compiled.layout, entries: &entries })
        };
        let dummy_views: Vec<wgpu::TextureView> = dummy.iter().map(view).collect();
        // Only drawn full size when the graph has glow, sheen or subsurface.
        let fx_size = if g.has_effects() { size } else { 1 };
        let fx = tex("graph effects", fx_size, fx_size, rgba, kept);
        // Level 0 only: the levels below are made from it after.
        let level = |t: &wgpu::Texture, mip: u32| t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: mip, mip_level_count: Some(1), ..Default::default() });
        let fx_view = level(&fx, 0);
        let out_views: Vec<wgpu::TextureView> = out.iter().map(|t| level(t, 0)).collect();
        let groups = size.div_ceil(8);
        let mut enc = device.create_command_encoder(&Default::default());
        let (soften_layout, soften_pipeline) = self.soften.as_ref().expect("made above");
        for (k, &n) in prog.softs.iter().enumerate() {
            let radius = match g.nodes[n].node {
                Node::Soften { radius } => radius,
                _ => 0.0,
            };
            let reach = crate::materials::soften_reach(radius, size) as i32;
            // Two boxes of 2r + 1 laid over each other: a triangle 4r + 1 across.
            let w = (2 * reach + 1) as f32;
            let taps: Vec<f32> = (-2 * reach..=2 * reach).map(|i| (w - i.abs() as f32) / (w * w)).collect();
            let taps_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("soften taps"), contents: bytemuck::cast_slice(&taps), usage: wgpu::BufferUsages::STORAGE });
            let [raw, rows, done] = &stage_textures[k];
            {
                let bg = group([&dummy_views[0], &dummy_views[1], &view(raw), &dummy_views[3]]);
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&compiled.stages[k]);
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups(groups, groups, 1);
            }
            for (from, to, down) in [(raw, rows, 0u32), (rows, done, 1u32)] {
                let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("soften pass"), contents: bytemuck::cast_slice(&[2 * reach, down as i32, 0, 0]), usage: wgpu::BufferUsages::UNIFORM });
                let (from, to) = (view(from), view(to));
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("soften"),
                    layout: soften_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&from) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&to) },
                        wgpu::BindGroupEntry { binding: 2, resource: taps_buffer.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: uniform.as_entire_binding() },
                    ],
                });
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(soften_pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups(groups, groups, 1);
            }
        }
        {
            let effects = if g.has_effects() { &fx_view } else { &dummy_views[3] };
            let bg = group([&out_views[0], &out_views[1], &dummy_views[2], effects]);
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&compiled.main);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(groups, groups, 1);
        }
        let [colour, surface] = out;
        if mips {
            let (mip_layout, mip_pipeline) = self.mip.as_ref().expect("made above");
            for t in [&colour, &surface, &fx] {
                for mip in 1..t.mip_level_count() {
                    let (from, to) = (level(t, mip - 1), level(t, mip));
                    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("graph mip"),
                        layout: mip_layout,
                        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&from) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&to) }],
                    });
                    let n = (t.width() >> mip).max(1).div_ceil(8);
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(mip_pipeline);
                    pass.set_bind_group(0, &bg, &[]);
                    pass.dispatch_workgroups(n, n, 1);
                }
            }
        }
        queue.submit([enc.finish()]);
        Some([colour, surface, fx])
    }

    fn mip_pipeline(&mut self, device: &wgpu::Device) {
        self.mip.get_or_insert_with(|| {
            let entry = |binding: u32, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("graph mip"),
                entries: &[
                    entry(0, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }),
                    entry(1, wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba8Unorm, view_dimension: wgpu::TextureViewDimension::D2 }),
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("graph mip"), bind_group_layouts: &[Some(&layout)], ..Default::default() });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("graph mip"), source: wgpu::ShaderSource::Wgsl(MIP_WGSL.into()) });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("graph mip"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
            (layout, pipeline)
        });
    }
}

/// One level of mips from the one above: each texel the mean of four, rounded as
/// [`crate::brush_texture::halve`] rounds, so it comes out the same as an upload's.
const MIP_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let last = vec2<i32>(textureDimensions(src)) - 1;
    let p = vec2<i32>(id.xy) * 2;
    let sum = textureLoad(src, min(p, last), 0) + textureLoad(src, min(p + vec2(1, 0), last), 0) + textureLoad(src, min(p + vec2(0, 1), last), 0) + textureLoad(src, min(p + vec2(1, 1), last), 0);
    let v = floor((round(sum * 255.0) + 2.0) / 4.0);
    textureStore(dst, vec2<i32>(id.xy), v / 255.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every demo graph, and the starting one, comes out the same on the GPU as on the CPU
    /// (give or take a little rounding where noise and hashes land on an edge).
    #[test]
    fn gpu_matches_cpu() {
        let (device, queue) = crate::texset::tests::gpu();
        let mut gpu = GraphGpu::default();
        let mut graphs = crate::graph::demos();
        graphs.push(("Starting graph", Graph::default()));
        for (name, g) in graphs {
            let size = 64;
            let cpu = g.render(size);
            let on_gpu = gpu.render(&device, &queue, &g, size).unwrap_or_else(|| panic!("{name} didn't draw on the GPU"));
            for (what, a, b) in [("colour", &cpu.colour.rgba, &on_gpu.colour.rgba), ("surface", &cpu.height.rgba, &on_gpu.height.rgba)] {
                let off = a.iter().zip(b.iter()).filter(|(x, y)| (**x as i32 - **y as i32).abs() > 3).count();
                assert!(off * 100 <= a.len(), "{name}: {off} of {} {what} bytes differ by more than 3", a.len());
            }
        }
    }

    /// A picture, moved about and turned, and a gradient map of three stops, come out the same
    /// on the GPU as on the CPU.
    #[test]
    fn gpu_draws_images_transforms_and_gradient_maps_like_the_cpu() {
        use crate::graph::{Placed, Stop, picture_node_tests::picture_graph};
        let (device, queue) = crate::texset::tests::gpu();
        let mut gpu = GraphGpu::default();
        let mut graphs = vec![
            ("Picture", picture_graph(None)),
            ("Transformed picture", picture_graph(Some(Node::Transform2D { tile: [2, 3], offset: [0.25, -0.125], rotate: 90.0 }))),
            ("Turned picture", picture_graph(Some(Node::Transform2D { tile: [1, 1], offset: [0.0, 0.0], rotate: 30.0 }))),
        ];
        let mut g = Graph::default();
        let out = g.output().unwrap();
        let n = g.nodes.len();
        g.nodes.push(Placed { node: Node::Noise { scale: 3, detail: 2, seed: 4 }, at: [0.0; 2] });
        g.nodes.push(Placed { node: Node::GradientMap { stops: vec![Stop { at: 0.7, colour: [250, 240, 10] }, Stop { at: 0.1, colour: [10, 20, 200] }, Stop { at: 0.4, colour: [200, 30, 30] }] }, at: [0.0; 2] });
        assert!(g.connect((n, 0), (n + 1, 0)) && g.connect((n + 1, 0), (out, 0)));
        graphs.push(("Gradient map", g));
        for (name, g) in graphs {
            let size = 32;
            let cpu = g.render(size);
            let on_gpu = gpu.render(&device, &queue, &g, size).unwrap_or_else(|| panic!("{name} didn't draw on the GPU"));
            let off = cpu.colour.rgba.iter().zip(on_gpu.colour.rgba.iter()).filter(|(x, y)| (**x as i32 - **y as i32).abs() > 3).count();
            assert!(off * 100 <= cpu.colour.rgba.len() * 2, "{name}: {off} of {} colour bytes differ by more than 3", cpu.colour.rgba.len());
        }
    }

    /// Glow, sheen, subsurface and the cut-out come out the same on the GPU as on the CPU, and
    /// a graph without them has no effects map on either.
    #[test]
    fn gpu_draws_effects_and_cut_out() {
        let (device, queue) = crate::texset::tests::gpu();
        let mut gpu = GraphGpu::default();
        let mut g = Graph::default();
        assert!(gpu.render(&device, &queue, &g, 16).unwrap().effects.is_none());
        let out = g.output().unwrap();
        let noise = g.nodes.len();
        g.nodes.push(crate::graph::Placed { node: Node::Noise { scale: 4, detail: 2, seed: 3 }, at: [0.0; 2] });
        for j in 5..=8 {
            assert!(g.connect((noise, 0), (out, j)));
        }
        let (cpu, on_gpu) = (g.render(32), gpu.render(&device, &queue, &g, 32).unwrap());
        let (a, b) = (cpu.effects.clone().unwrap().rgba, on_gpu.effects.clone().expect("the GPU draws the effects map").rgba);
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 3), "effects match");
        let alpha = |px: &Pixels| px.colour.rgba.chunks_exact(4).map(|p| p[3]).collect::<Vec<u8>>();
        assert!(alpha(&cpu).iter().zip(alpha(&on_gpu)).all(|(x, y)| x.abs_diff(y) <= 3), "cut-out matches");
        assert!(alpha(&on_gpu).iter().any(|&x| x < 200), "and it does cut");
    }

    /// The Transmission socket lands in the surface's alpha on the GPU as it does on the CPU.
    #[test]
    fn gpu_draws_transmission() {
        let (device, queue) = crate::texset::tests::gpu();
        let mut gpu = GraphGpu::default();
        let mut g = Graph::default();
        let value = g.nodes.len();
        g.nodes.push(crate::graph::Placed { node: Node::Value(0.75), at: [0.0; 2] });
        let out = g.output().unwrap();
        assert!(g.connect((value, 0), (out, 4)));
        let px = gpu.render(&device, &queue, &g, 32).expect("drew on the GPU");
        assert!(px.height.rgba.chunks_exact(4).all(|p| p[3].abs_diff(64) <= 1));
        assert!(px.found.contains(&"transmission"));
    }

    /// Left on the GPU, a graph has the same pixels and the same mips as when it's read back and
    /// uploaded, and the same flags as its pixels give.
    #[test]
    fn kept_on_the_gpu_matches_an_upload() {
        let (device, queue) = crate::texset::tests::gpu();
        let mut gpu = GraphGpu::default();
        let mut graphs = crate::graph::demos();
        let mut fx = Graph::default();
        let (out, noise) = (fx.output().unwrap(), fx.nodes.len());
        fx.nodes.push(crate::graph::Placed { node: Node::Noise { scale: 4, detail: 2, seed: 3 }, at: [0.0; 2] });
        for j in 4..=8 {
            assert!(fx.connect((noise, 0), (out, j)));
        }
        graphs.push(("Every effect", fx));
        for (name, g) in graphs {
            let px = gpu.render(&device, &queue, &g, 64).unwrap();
            let (kept, colour) = gpu.render_texture(&device, &queue, &g, 64).unwrap();
            let up = crate::brush_texture::GpuTexture::upload(&device, &queue, &px);
            assert_eq!((kept.maps, kept.trans, kept.fx), (up.maps, up.trans, up.fx), "{name}: flags");
            assert_eq!(colour.mip_level_count(), 7);
            let mut level = px.colour.rgba.clone();
            for mip in 0..colour.mip_level_count() {
                let n = 64 >> mip;
                assert_eq!(crate::texset::read_levels(&device, &queue, &[&colour], mip, 4).pop().unwrap(), level, "{name}: level {mip}");
                level = crate::brush_texture::halve(&level, n, n);
            }
        }
    }
}

/// `UMBER_GRAPH_GPU_SHEET=out.png cargo test graph_gpu_sheet -- --ignored`: the same corner of
/// two demo graphs drawn on the CPU at 512 and on the GPU at 2048, blown up to the same size,
/// to see what the bigger fill brings.
#[cfg(test)]
#[test]
#[ignore]
fn graph_gpu_sheet() {
    let Ok(out) = std::env::var("UMBER_GRAPH_GPU_SHEET") else { return };
    let (device, queue) = crate::texset::tests::gpu();
    let mut gpu = GraphGpu::default();
    let picks: Vec<Graph> = crate::graph::demos().into_iter().filter(|(n, _)| *n == "Truchet" || *n == "Edges of Voronoi cells").map(|(_, g)| g).collect();
    let side = 400u32;
    let mut sheet = image::RgbImage::from_pixel(side * 2 + 12, side * picks.len() as u32 + 6 * (picks.len() as u32 - 1), image::Rgb([30, 28, 26]));
    for (row, g) in picks.iter().enumerate() {
        for (col, px) in [g.render(512), gpu.render(&device, &queue, g, 2048).unwrap()].iter().enumerate() {
            // The top left eighth of the square, filling the cell.
            let n = px.colour.width;
            let part = n / 8;
            let img = image::RgbaImage::from_raw(n, n, px.colour.rgba.clone()).unwrap();
            let crop = image::imageops::crop_imm(&img, 0, 0, part, part).to_image();
            let big = image::imageops::resize(&crop, side, side, image::imageops::FilterType::Triangle);
            for (x, y, p) in big.enumerate_pixels() {
                sheet.put_pixel(col as u32 * (side + 12) + x, row as u32 * (side + 6) + y, image::Rgb([p[0], p[1], p[2]]));
            }
        }
    }
    sheet.save(out).unwrap();
}

/// How long the demo graphs take at 2048, on the GPU and on the CPU (`--nocapture` to see).
#[cfg(test)]
#[test]
#[ignore]
fn graph_gpu_timing() {
    let (device, queue) = crate::texset::tests::gpu();
    let mut gpu = GraphGpu::default();
    for (name, g) in crate::graph::demos() {
        let _ = gpu.render(&device, &queue, &g, 64);
        let t = std::time::Instant::now();
        let _ = gpu.render(&device, &queue, &g, 2048);
        let on_gpu = t.elapsed();
        let t = std::time::Instant::now();
        let _ = g.render(2048);
        println!("{name}: GPU {:.0} ms, CPU {:.0} ms", on_gpu.as_secs_f32() * 1000.0, t.elapsed().as_secs_f32() * 1000.0);
    }
}

/// Every starter as a graph comes out the same on the GPU as on the CPU, fresh and aged and
/// worn, and `--nocapture` shows what 2048 costs.
#[cfg(test)]
#[test]
fn starters_draw_the_same_on_the_gpu() {
    use crate::materials::{Material, Starter};
    let (device, queue) = crate::texset::tests::gpu();
    let mut gpu = GraphGpu::default();
    for m in Material::ALL {
        for (age, wear) in [(0.0, 0.0), (0.8, 0.7)] {
            let g = crate::starters::aged(Starter { material: m, age, wear });
            let cpu = g.render(128);
            let on_gpu = gpu.render(&device, &queue, &g, 128).unwrap_or_else(|| panic!("{} didn't draw on the GPU", m.name()));
            for (what, a, b) in [("colour", &cpu.colour.rgba, &on_gpu.colour.rgba), ("surface", &cpu.height.rgba, &on_gpu.height.rgba)] {
                let off = a.iter().zip(b.iter()).filter(|(x, y)| (**x as i32 - **y as i32).abs() > 6).count();
                assert!(off * 50 <= a.len(), "{} at {age}/{wear}: {off} of {} {what} bytes differ by more than 6", m.name(), a.len());
            }
        }
        let g = crate::starters::graph(m);
        let t = std::time::Instant::now();
        let _ = gpu.render(&device, &queue, &g, 2048);
        println!("{}: 2048 on the GPU in {:.0} ms (with its first compile)", m.name(), t.elapsed().as_secs_f32() * 1000.0);
        let t = std::time::Instant::now();
        let _ = gpu.render(&device, &queue, &g, 2048);
        println!("{}: 2048 on the GPU in {:.0} ms", m.name(), t.elapsed().as_secs_f32() * 1000.0);
    }
}
