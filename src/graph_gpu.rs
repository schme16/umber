//! Material graphs drawn on the GPU: the graph is written out as a WGSL compute shader, one
//! function for each node's output that calls the functions of whatever feeds it, so a node
//! that reads its input somewhere else (warp, blur, scatter) just calls it at another point.
//! The same sums as [`crate::graph`]'s CPU drawing, so the two agree, but fast enough to draw
//! fills at 2048 and more. Patterns and starter materials are drawn on the CPU once and
//! sampled as textures, as the CPU does.

use std::collections::HashMap;
use std::fmt::Write as _;

use eframe::egui_wgpu::wgpu;

use crate::brush_texture::Pixels;
use crate::graph::{Graph, Kind, Node, Val};
use crate::mesh::Image;

/// Source textures (patterns and materials, two maps each) a graph can sample before it's
/// drawn on the CPU instead: a stage can bind 16 textures, and the two outputs take two more.
const MAX_SOURCES: usize = 7;

/// Compiled graphs, by their shader, so dragging a slider back and forth doesn't recompile.
#[derive(Default)]
pub struct GraphGpu {
    pipelines: HashMap<String, wgpu::ComputePipeline>,
}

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

/// The graph as a compute shader, and the nodes whose pictures it samples (in binding order).
/// `None` if it needs more pictures than a shader can take.
pub fn wgsl(g: &Graph) -> Option<(String, Vec<usize>)> {
    let sources: Vec<usize> = g.nodes.iter().enumerate().filter(|(_, n)| matches!(n.node, Node::Pattern(_) | Node::Material(_))).map(|(k, _)| k).collect();
    if sources.len() > MAX_SOURCES {
        return None;
    }
    let mut s = String::from(PRELUDE);
    for (slot, node) in sources.iter().enumerate() {
        let _ = writeln!(s, "@group(0) @binding({}) var src_c{node}: texture_2d<f32>;", 2 + slot * 2);
        let _ = writeln!(s, "@group(0) @binding({}) var src_s{node}: texture_2d<f32>;", 3 + slot * 2);
    }
    for (n, placed) in g.nodes.iter().enumerate() {
        let node = &placed.node;
        // The inputs: what's plugged in, or the node's own default.
        for j in 0..node.inputs().len() {
            let want = input_kind(node, j);
            let body = match g.links.iter().find(|l| l.to == (n, j)) {
                Some(l) => {
                    let have = g.nodes[l.from.0].node.outputs()[l.from.1].1;
                    convert(format!("n{}_{}(p)", l.from.0, l.from.1), have, want)
                }
                None => literal(node.default_input(j), want),
            };
            let _ = writeln!(s, "fn i{n}_{j}(p: vec2<f32>) -> {} {{ return {body}; }}", ty(want));
        }
        for (k, (_, kind)) in node.outputs().iter().enumerate() {
            let body = node_body(node, n, k);
            let _ = writeln!(s, "fn n{n}_{k}(p: vec2<f32>) -> {} {{\n{body}\n}}", ty(*kind));
        }
    }
    let read = |j: usize| match g.output() {
        Some(o) => format!("i{o}_{j}(p)"),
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
    let c = clamp({}, vec3<f32>(0.0), vec3<f32>(1.0));
    let r = {};
    let m = {};
    let h = {};
    let t = {};
    textureStore(out_colour, vec2<i32>(gid.xy), vec4<f32>(c, 1.0));
    // The surface's alpha is how solid it is: how much light passes through is taken from one.
    textureStore(out_surface, vec2<i32>(gid.xy), vec4<f32>(clamp(vec3<f32>(h, r, m), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0 - clamp(t, 0.0, 1.0)));
}}"#,
        read(0),
        read(1),
        read(2),
        read(3),
        read(4)
    );
    Some((s, sources))
}

/// One output's sums, mirroring [`Graph::eval`].
fn node_body(node: &Node, n: usize, k: usize) -> String {
    let inp = |j: usize| format!("i{n}_{j}(p)");
    let at = |j: usize, q: &str| format!("i{n}_{j}(wrap({q}))");
    match node {
        Node::Output => "    return 0.0;".into(),
        Node::Colour(c) => format!("    return {};", rgb(c)),
        Node::Value(v) => format!("    return {};", f(*v)),
        Node::Noise { scale, detail, seed } => format!("    return fbm(p.x, p.y, {}, {}, {});", i((*scale).max(1) as i32), u((*detail).clamp(1, 8)), u(*seed)),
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
    }
}

impl GraphGpu {
    /// The graph drawn `size` across, or `None` when it's one to leave to the CPU.
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, g: &Graph, size: u32) -> Option<Pixels> {
        let (code, sources) = wgsl(g)?;
        if !self.pipelines.contains_key(&code) {
            // A shader that doesn't compile shouldn't take the app down: fall back instead.
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("material graph"), source: wgpu::ShaderSource::Wgsl(code.as_str().into()) });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("material graph"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
            if let Some(e) = pollster::block_on(scope.pop()) {
                log::error!("material graph shader: {e}");
                return None;
            }
            if self.pipelines.len() > 32 {
                self.pipelines.clear();
            }
            self.pipelines.insert(code.clone(), pipeline);
        }
        let pipeline = &self.pipelines[&code];

        let tex = |label: &str, w: u32, h: u32, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage,
                view_formats: &[],
            })
        };
        let out = [tex("graph colour", size, size, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC), tex("graph surface", size, size, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC)];
        let upload = |img: &Image| {
            let t = tex("graph source", img.width, img.height, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
            queue.write_texture(
                t.as_image_copy(),
                &img.rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(img.width * 4), rows_per_image: Some(img.height) },
                t.size(),
            );
            t
        };
        let mut source_textures = Vec::new();
        for &n in &sources {
            let px = match &g.nodes[n].node {
                Node::Pattern(pattern) => crate::generators::pixels(pattern),
                Node::Material(m) => crate::materials::pixels(*m),
                _ => unreachable!("only patterns and materials are sources"),
            };
            source_textures.push(upload(&px.colour));
            source_textures.push(upload(&px.height));
        }
        let views: Vec<wgpu::TextureView> = out.iter().chain(&source_textures).map(|t| t.create_view(&Default::default())).collect();
        let entries: Vec<wgpu::BindGroupEntry> = views.iter().enumerate().map(|(b, v)| wgpu::BindGroupEntry { binding: b as u32, resource: wgpu::BindingResource::TextureView(v) }).collect();
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("material graph"), layout: &pipeline.get_bind_group_layout(0), entries: &entries });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), 1);
        }
        queue.submit([enc.finish()]);
        let (_, colour) = crate::texset::read_level(device, queue, &out[0], 0, 4);
        let (_, surface) = crate::texset::read_level(device, queue, &out[1], 0, 4);
        Some(Pixels {
            colour: Image { width: size, height: size, rgba: colour },
            height: Image { width: size, height: size, rgba: surface },
            rough_map: true,
            metal_map: true,
            found: g.found(),
        })
    }
}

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
