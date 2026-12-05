// The view's live materials (see live.rs), shared by viewport.wgsl and the bake for export
// (live_bake.wgsl). Whoever includes it declares `samp` and `glass` (glass.z: whether the model is
// longest along Z).

// Live materials (see live.rs): the two that show most at each texel and how much of each (see
// live.wgsl); what each one is; and their colour and surface (height, roughness, metalness)
// textures.
struct LiveSource {
    tex: vec4<f32>,      // projection (1 surface, 2 UV), repeats per unit, cos and sin of the turn
    shift: vec4<f32>,    // shift across and up (repeats), break up repeats (0 or 1), maps (1 rough, 2 metal)
    material: vec4<f32>, // height slider
};
struct LiveUniform {
    count: vec4<f32>,    // live materials, texture set size
    sources: array<LiveSource, 4>,
};
@group(1) @binding(10) var live_at: texture_2d<u32>;
@group(1) @binding(11) var<uniform> live: LiveUniform;
@group(1) @binding(12) var live_c0: texture_2d<f32>;
@group(1) @binding(13) var live_s0: texture_2d<f32>;
@group(1) @binding(14) var live_c1: texture_2d<f32>;
@group(1) @binding(15) var live_s1: texture_2d<f32>;
@group(1) @binding(16) var live_c2: texture_2d<f32>;
@group(1) @binding(17) var live_s2: texture_2d<f32>;
@group(1) @binding(18) var live_c3: texture_2d<f32>;
@group(1) @binding(19) var live_s3: texture_2d<f32>;

/// A live material's colour (sRGB) and surface at a point in its own repeats.
struct LiveInk {
    colour: vec4<f32>,
    surface: vec4<f32>,
};

fn live_one(id: u32, at: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LiveInk {
    var k: LiveInk;
    switch id {
        case 0u: {
            k.colour = textureSampleGrad(live_c0, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s0)), dx, dy);
            k.surface = textureSampleGrad(live_s0, samp, at, dx * g, dy * g);
        }
        case 1u: {
            k.colour = textureSampleGrad(live_c1, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s1)), dx, dy);
            k.surface = textureSampleGrad(live_s1, samp, at, dx * g, dy * g);
        }
        case 2u: {
            k.colour = textureSampleGrad(live_c2, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s2)), dx, dy);
            k.surface = textureSampleGrad(live_s2, samp, at, dx * g, dy * g);
        }
        default: {
            k.colour = textureSampleGrad(live_c3, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s3)), dx, dy);
            k.surface = textureSampleGrad(live_s3, samp, at, dx * g, dy * g);
        }
    }
    return k;
}

/// How much wider to read a material's surface than the pixel: over at least two of its
/// texels. Its height comes in 256 steps, and up close each step, lit as a slope, drew a
/// contour line across flat stone; averaged over a few texels the steps blend away.
fn live_surface_grad(size: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    let fp = max(length(dx * size), length(dy * size));
    return max(1.0, 2.0 / max(fp, 1e-6));
}

fn live_turn(c: vec2<f32>, cs: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(c.x * cs.x - c.y * cs.y, c.x * cs.y + c.y * cs.x);
}

fn live_hash22(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<u32>(vec2<i32>(p) + vec2<i32>(4096));
    var h = q.x * 1664525u + q.y * 1013904223u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return vec2<f32>(f32(h & 0xffffu), f32(h >> 16u)) / 65536.0;
}

/// One look-up as the brush makes it (brush.wgsl's ink_one and ink_at, which this must match):
/// turned, shifted, and laid in hexagons when the material breaks up its repeats.
fn live_at_point(id: u32, c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LiveInk {
    let src = live.sources[id];
    let cs = src.tex.zw;
    if (src.shift.z < 0.5) {
        return live_one(id, live_turn(c, cs) - src.shift.xy, live_turn(dx, cs), live_turn(dy, cs));
    }
    let g = c * 2.0;
    let skewed = vec2<f32>(g.x - 0.57735027 * g.y, 1.15470054 * g.y);
    let base = floor(skewed);
    let f = fract(skewed);
    let z = 1.0 - f.x - f.y;
    var w: vec3<f32>;
    var v0: vec2<f32>;
    var v1: vec2<f32>;
    var v2: vec2<f32>;
    if (z > 0.0) {
        w = vec3<f32>(z, f.y, f.x);
        v0 = base;
        v1 = base + vec2<f32>(0.0, 1.0);
        v2 = base + vec2<f32>(1.0, 0.0);
    } else {
        w = vec3<f32>(-z, 1.0 - f.y, 1.0 - f.x);
        v0 = base + vec2<f32>(1.0, 1.0);
        v1 = base + vec2<f32>(1.0, 0.0);
        v2 = base + vec2<f32>(0.0, 1.0);
    }
    let tdx = live_turn(dx, cs);
    let tdy = live_turn(dy, cs);
    // Most of a hexagon is one look or two: a look weighing under a hundredth of the most is
    // left out, unread: next to no change to what shows, for a third or more less to read.
    let w6 = pow(w, vec3<f32>(6.0));
    let keep = w6 >= vec3<f32>(max(max(w6.x, w6.y), w6.z) * 0.01);
    var a: LiveInk;
    var b: LiveInk;
    var d: LiveInk;
    if (keep.x) {
        a = live_one(id, live_turn(c + live_hash22(v0), cs) - src.shift.xy, tdx, tdy);
    }
    if (keep.y) {
        b = live_one(id, live_turn(c + live_hash22(v1), cs) - src.shift.xy, tdx, tdy);
    }
    if (keep.z) {
        d = live_one(id, live_turn(c + live_hash22(v2), cs) - src.shift.xy, tdx, tdy);
    }
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
    let m = vec3<f32>(a.surface.r + dot(a.colour.rgb, lum), b.surface.r + dot(b.colour.rgb, lum), d.surface.r + dot(d.colour.rgb, lum)) * 0.5;
    var k3 = select(vec3<f32>(0.0), w6, keep) * mix(vec3<f32>(1.0), m * 2.0 + vec3<f32>(0.05), 0.75);
    k3 = k3 / max(k3.x + k3.y + k3.z, 1e-6);
    var k: LiveInk;
    k.colour = a.colour * k3.x + b.colour * k3.y + d.colour * k3.z;
    k.surface = a.surface * k3.x + b.surface * k3.y + d.surface * k3.z;
    return k;
}

/// A live material at a surface point, with the footprint given along the screen's two ways
/// (`dx`, `dy`: how the model's point or the UV moves). Surface projection blends three looks
/// by facing, as brush.wgsl's ink does.
fn live_sample(id: u32, world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, dx: vec3<f32>, dy: vec3<f32>, long_z: bool) -> LiveInk {
    let src = live.sources[id];
    let rep = src.tex.y;
    if (src.tex.x > 1.5) {
        return live_at_point(id, uv * rep, dx.xy * rep, dy.xy * rep);
    }
    let p = world * rep;
    let px = dx * rep;
    let py = dy * rep;
    var w = pow(abs(normalize(normal)), vec3<f32>(4.0));
    w = w / max(w.x + w.y + w.z, 1e-5);
    var k: LiveInk;
    k.colour = vec4<f32>(0.0);
    k.surface = vec4<f32>(0.0);
    if (w.x > 0.001) {
        let a = live_at_point(id, vec2<f32>(p.z, -p.y), vec2<f32>(px.z, -px.y), vec2<f32>(py.z, -py.y));
        k.colour += a.colour * w.x;
        k.surface += a.surface * w.x;
    }
    if (w.y > 0.001) {
        var b: LiveInk;
        if (long_z) {
            b = live_at_point(id, vec2<f32>(p.z, -p.x), vec2<f32>(px.z, -px.x), vec2<f32>(py.z, -py.x));
        } else {
            b = live_at_point(id, p.xz, px.xz, py.xz);
        }
        k.colour += b.colour * w.y;
        k.surface += b.surface * w.y;
    }
    if (w.z > 0.001) {
        let c = live_at_point(id, vec2<f32>(p.x, -p.y), vec2<f32>(px.x, -px.y), vec2<f32>(py.x, -py.y));
        k.colour += c.colour * w.z;
        k.surface += c.surface * w.z;
    }
    return k;
}

/// What the texels couldn't hold of the live materials showing here: each material seen at this
/// pixel's size less the same seen at a texel's, times how much of it shows. Zero when a texel
/// is no bigger on screen than a pixel. Colour is sRGB; then roughness, metalness and height.
/// Up to two materials: where a stroke of one meets another, both show across the edge.
struct LiveDetail {
    colour: vec3<f32>,
    surface: vec3<f32>,
    // The height alone, before it is weighed by how much of the materials show, and that
    // weight: the slope of the height is taken from this, so the steps in the weight from texel
    // to texel don't draw the texel grid into the normals. Then the live material showing most
    // (0 none), and the other one showing here (0 none).
    height: f32,
    weight: f32,
    id: u32,
    id2: u32,
    // How much of the two the texels show here, blended between the four nearest as the colour
    // texture is, so a hard stroke edge is a blur a texel wide (`bs`, each; `blurred`, both), and
    // how much each shows once its edge is drawn sharp (`ws`, see `live_sharpen`). Then each
    // material at a texel's size (sRGB colour; roughness and metalness, or -1 where the material
    // brings none): the edge is drawn again from these (see `live_relay`).
    blurred: f32,
    bs: vec2<f32>,
    ws: vec2<f32>,
    coarse: vec3<f32>,
    coarse2: vec3<f32>,
    coarse_surface: vec2<f32>,
    coarse_surface2: vec2<f32>,
    // Each one's detail before it is weighed (colour, then roughness, metalness and height),
    // their bumps finer than a texel, a texel's size in pixels, and the texel at the corner of
    // the four round the point: what `live_sharpen` needs.
    raw_colour: vec3<f32>,
    raw_colour2: vec3<f32>,
    raw_surface: vec3<f32>,
    raw_surface2: vec3<f32>,
    bump: vec2<f32>,
    px_per_texel: f32,
    corner: vec2<i32>,
};

/// The texels' value (sRGB colour, or roughness and metalness) with the live materials' edges
/// drawn where `d.ws` puts them rather than where the blur between texels does: what's under
/// the materials is worked out from the blur and the materials, then all are laid again.
fn live_relay(texels: vec3<f32>, c1: vec3<f32>, c2: vec3<f32>, d: LiveDetail) -> vec3<f32> {
    let b = d.bs.x + d.bs.y;
    let s = d.ws.x + d.ws.y;
    if (all(d.ws == d.bs)) {
        return texels;
    }
    var under = texels;
    if (1.0 - b > 1e-3) {
        under = clamp((texels - c1 * d.bs.x - c2 * d.bs.y) / (1.0 - b), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return clamp(texels + c1 * (d.ws.x - d.bs.x) + c2 * (d.ws.y - d.bs.y) + under * (b - s), vec3<f32>(0.0), vec3<f32>(1.0));
}

/// How the model's point moves along U and V, from how both move across the screen; zero
/// where the UVs don't move (a degenerate triangle).
struct DwDuv {
    du: vec3<f32>,
    dv: vec3<f32>,
};

fn dw_duv(dw_dx: vec3<f32>, dw_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> DwDuv {
    var o: DwDuv;
    o.du = vec3<f32>(0.0);
    o.dv = vec3<f32>(0.0);
    let det = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
    if (abs(det) < 1e-12) {
        return o;
    }
    o.du = (dw_dx * duv_dy.y - dw_dy * duv_dx.y) / det;
    o.dv = (dw_dy * duv_dx.x - dw_dx * duv_dy.x) / det;
    return o;
}

/// One live material's detail at a point (see `LiveDetail`); `ok` false where a texel is no
/// bigger on screen than a pixel.
struct LiveMat {
    ok: bool,
    raw_colour: vec3<f32>,
    raw_surface: vec3<f32>,
    coarse: vec3<f32>,
    coarse_surface: vec2<f32>,
    bump: f32,
    px_per_texel: f32,
};

fn live_mat(id: u32, world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, along: DwDuv, dw_dx: vec3<f32>, dw_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> LiveMat {
    var m: LiveMat;
    m.ok = false;
    m.raw_colour = vec3<f32>(0.0);
    m.raw_surface = vec3<f32>(0.0);
    m.coarse = vec3<f32>(0.0);
    m.coarse_surface = vec2<f32>(-1.0);
    m.bump = 0.0;
    m.px_per_texel = 0.0;
    let size = live.count.y;
    let src = live.sources[id - 1u];
    let uv_mode = src.tex.x > 1.5;
    // A texel's footprint, as the brush saw it laying the material.
    let tx = select(along.du, vec3<f32>(1.0, 0.0, 0.0), uv_mode) / size;
    let ty = select(along.dv, vec3<f32>(0.0, 1.0, 0.0), uv_mode) / size;
    let sx = select(dw_dx, vec3<f32>(duv_dx, 0.0), uv_mode);
    let sy = select(dw_dy, vec3<f32>(duv_dy, 0.0), uv_mode);
    let texel_fp = max(dot(tx, tx), dot(ty, ty));
    let screen_fp = max(dot(sx, sx), dot(sy, sy));
    if (screen_fp >= texel_fp) {
        return m;
    }
    let long_z = glass.z > 0.5;
    let fine = live_sample(id - 1u, world, normal, uv, sx, sy, long_z);
    let coarse = live_sample(id - 1u, world, normal, uv, tx, ty, long_z);
    let maps = u32(src.shift.w + 0.5);
    let rough = select(0.0, fine.surface.g - coarse.surface.g, (maps & 1u) != 0u);
    let metal = select(0.0, fine.surface.b - coarse.surface.b, (maps & 2u) != 0u);
    // The brush lays the texture's bumps scaled by how far the height slider is from flat.
    let height = (fine.surface.r - coarse.surface.r) * (src.material.x - 0.5) * 2.0;
    m.ok = true;
    m.raw_colour = fine.colour.rgb - coarse.colour.rgb;
    m.raw_surface = vec3<f32>(rough, metal, height);
    m.coarse = coarse.colour.rgb;
    m.coarse_surface = vec2<f32>(select(-1.0, coarse.surface.g, (maps & 1u) != 0u), select(-1.0, coarse.surface.b, (maps & 2u) != 0u));
    m.bump = fine.surface.r - coarse.surface.r;
    // A texel's narrower side against a pixel's longer step, so a surface seen edge on, where a
    // texel is many pixels one way and few the other, isn't sharpened into a saw along its edge.
    m.px_per_texel = sqrt(min(dot(tx, tx), dot(ty, ty)) / screen_fp);
    return m;
}

/// How much of live material `id` a row of four texels of the live map shows (0 where it has none).
fn live_has(p: vec4<u32>, id: u32) -> vec4<f32> {
    let a = select(vec4<f32>(0.0), vec4<f32>(p & vec4<u32>(0x1fffu)) / 8191.0, ((p >> vec4<u32>(13u)) & vec4<u32>(7u)) == vec4<u32>(id));
    let b = select(vec4<f32>(0.0), vec4<f32>((p >> vec4<u32>(16u)) & vec4<u32>(0x1fffu)) / 8191.0, (p >> vec4<u32>(29u)) == vec4<u32>(id));
    return a + b;
}

/// A row of four texels of the live map, from `c` rightwards, wrapping.
fn live_row(c: vec2<i32>, n: i32) -> vec4<u32> {
    let y = (c.y + n) % n;
    return vec4<u32>(
        textureLoad(live_at, vec2<i32>((c.x + n) % n, y), 0).r,
        textureLoad(live_at, vec2<i32>((c.x + 1 + n) % n, y), 0).r,
        textureLoad(live_at, vec2<i32>((c.x + 2 + n) % n, y), 0).r,
        textureLoad(live_at, vec2<i32>((c.x + 3 + n) % n, y), 0).r,
    );
}

fn live_detail(world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, dw_dx: vec3<f32>, dw_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> LiveDetail {
    var d: LiveDetail;
    d.colour = vec3<f32>(0.0);
    d.surface = vec3<f32>(0.0);
    d.height = 0.0;
    d.weight = 0.0;
    d.id = 0u;
    d.id2 = 0u;
    d.blurred = 0.0;
    d.bs = vec2<f32>(0.0);
    d.ws = vec2<f32>(0.0);
    d.coarse = vec3<f32>(0.0);
    d.coarse2 = vec3<f32>(0.0);
    d.coarse_surface = vec2<f32>(-1.0);
    d.coarse_surface2 = vec2<f32>(-1.0);
    d.raw_colour = vec3<f32>(0.0);
    d.raw_colour2 = vec3<f32>(0.0);
    d.raw_surface = vec3<f32>(0.0);
    d.raw_surface2 = vec3<f32>(0.0);
    d.bump = vec2<f32>(0.0);
    d.px_per_texel = 0.0;
    d.corner = vec2<i32>(0);
    if (live.count.x < 0.5) {
        return d;
    }
    let size = live.count.y;
    let n = i32(size);
    // The four texels round this point, as the colour texture blends them, and how much of each
    // material they show together.
    let f = fract(uv) * size - vec2<f32>(0.5);
    let corner = floor(f);
    let fr = f - corner;
    let c0 = vec2<i32>(corner);
    let bl = array<f32, 4>((1.0 - fr.x) * (1.0 - fr.y), fr.x * (1.0 - fr.y), (1.0 - fr.x) * fr.y, fr.x * fr.y);
    let ids = vec4<u32>(1u, 2u, 3u, 4u);
    var acc = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let at = (c0 + vec2<i32>(k & 1, k >> 1) + vec2<i32>(n)) % vec2<i32>(n);
        let packed = textureLoad(live_at, at, 0).r;
        acc += select(vec4<f32>(0.0), vec4<f32>(f32(packed & 0x1fffu) / 8191.0 * bl[k]), ids == vec4<u32>((packed >> 13u) & 7u));
        acc += select(vec4<f32>(0.0), vec4<f32>(f32((packed >> 16u) & 0x1fffu) / 8191.0 * bl[k]), ids == vec4<u32>(packed >> 29u));
    }
    // The two showing most here; the second only where it shows a little at least.
    let top = max(max(acc.x, acc.y), max(acc.z, acc.w));
    if (top <= 0.0) {
        return d;
    }
    let first = select(select(select(4u, 3u, acc.z == top), 2u, acc.y == top), 1u, acc.x == top);
    let rest = select(acc, vec4<f32>(-1.0), ids == vec4<u32>(first));
    let best2 = max(max(rest.x, rest.y), max(rest.z, rest.w));
    let id = first;
    var id2 = select(select(select(4u, 3u, rest.z == best2), 2u, rest.y == best2), 1u, rest.x == best2);
    let best = top;
    if (best2 < 0.002) {
        id2 = 0u;
    }
    let along = dw_duv(dw_dx, dw_dy, duv_dx, duv_dy);
    if (dot(along.du, along.du) == 0.0) {
        return d;
    }
    let m = live_mat(id, world, normal, uv, along, dw_dx, dw_dy, duv_dx, duv_dy);
    if (!m.ok) {
        return d;
    }
    var m2: LiveMat;
    m2.ok = false;
    if (id2 != 0u) {
        m2 = live_mat(id2, world, normal, uv, along, dw_dx, dw_dy, duv_dx, duv_dy);
    }
    if (!m2.ok) {
        id2 = 0u;
        m2.raw_colour = vec3<f32>(0.0);
        m2.raw_surface = vec3<f32>(0.0);
        m2.coarse = vec3<f32>(0.0);
        m2.coarse_surface = vec2<f32>(-1.0);
        m2.bump = 0.0;
    }
    let bs = vec2<f32>(best, select(0.0, best2, id2 != 0u));
    d.id = id;
    d.id2 = id2;
    d.bs = bs;
    d.ws = bs;
    d.blurred = bs.x + bs.y;
    d.weight = d.blurred;
    d.coarse = m.coarse;
    d.coarse2 = m2.coarse;
    d.coarse_surface = m.coarse_surface;
    d.coarse_surface2 = m2.coarse_surface;
    d.raw_colour = m.raw_colour;
    d.raw_colour2 = m2.raw_colour;
    d.raw_surface = m.raw_surface;
    d.raw_surface2 = m2.raw_surface;
    d.bump = vec2<f32>(m.bump, m2.bump);
    d.px_per_texel = m.px_per_texel;
    d.corner = c0;
    return live_weigh(d);
}

/// The detail weighed by how much of each material shows (`ws`).
fn live_weigh(d0: LiveDetail) -> LiveDetail {
    var d = d0;
    d.weight = d.ws.x + d.ws.y;
    d.colour = d.raw_colour * d.ws.x + d.raw_colour2 * d.ws.y;
    d.surface = d.raw_surface * d.ws.x + d.raw_surface2 * d.ws.y;
    d.height = (d.raw_surface.z * d.ws.x + d.raw_surface2.z * d.ws.y) / max(d.weight, 1e-6);
    return d;
}

/// Over four by four texels (four rows): their least, their span, and how hard the steepest
/// step between neighbours is as a share of that span (0 soft, 1 hard). Texels with `ok` false
/// are left out.
fn live_steps(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, r3: vec4<f32>, k0: vec4<bool>, k1: vec4<bool>, k2: vec4<bool>, k3: vec4<bool>) -> vec3<f32> {
    let h = max(max(select(vec4<f32>(0.0), r0, k0), select(vec4<f32>(0.0), r1, k1)), max(select(vec4<f32>(0.0), r2, k2), select(vec4<f32>(0.0), r3, k3)));
    let l = min(min(select(vec4<f32>(1.0), r0, k0), select(vec4<f32>(1.0), r1, k1)), min(select(vec4<f32>(1.0), r2, k2), select(vec4<f32>(1.0), r3, k3)));
    let hi = max(max(h.x, h.y), max(h.z, h.w));
    let lo = min(min(l.x, l.y), min(l.z, l.w));
    // Across: each texel less the one to its left; down: each row less the one above.
    let z3 = vec3<f32>(0.0);
    let ax = max(max(select(z3, abs(r0.yzw - r0.xyz), k0.yzw & k0.xyz), select(z3, abs(r1.yzw - r1.xyz), k1.yzw & k1.xyz)), max(select(z3, abs(r2.yzw - r2.xyz), k2.yzw & k2.xyz), select(z3, abs(r3.yzw - r3.xyz), k3.yzw & k3.xyz)));
    let z4 = vec4<f32>(0.0);
    let ay = max(max(select(z4, abs(r1 - r0), k1 & k0), select(z4, abs(r2 - r1), k2 & k1)), select(z4, abs(r3 - r2), k3 & k2));
    let steepest = max(max(max(ax.x, ax.y), ax.z), max(max(ay.x, ay.y), max(ay.z, ay.w)));
    let span = hi - lo;
    if (span <= 0.05) {
        return vec3<f32>(lo, span, 0.0);
    }
    return vec3<f32>(lo, span, smoothstep(0.25, 0.5, steepest / span));
}

/// `v` blended between texels, drawn again as a step across about a pixel where the texels
/// round about step hard (`st`, from `live_steps`), moved out over `bump`'s high parts.
fn live_step_sharp(v: f32, st: vec3<f32>, bump: f32, px_per_texel: f32) -> f32 {
    let hard = st.z;
    if (hard <= 0.0) {
        return v;
    }
    let t = (v - st.x) / st.y + bump * 1.5 * hard;
    let gain = mix(1.0, max(px_per_texel * 0.8, 1.0), hard);
    return st.x + st.y * clamp(0.5 + (t - 0.5) * gain, 0.0, 1.0);
}

/// The live materials' edges, drawn again as sharp as the screen's pixels where the texels blur
/// a hard one: across it the weight goes from its least to its most round about within about a
/// texel. A soft brush's edge, spread over many texels, is left as it is. The materials' bumps
/// finer than a texel push the edge out over their high parts and back off their low ones, so
/// rust's edge follows the rust rather than the texel grid. Two edges: of both materials
/// together against what's under them, and between the two, where one meets the other, so a
/// stroke of gold over wood has one edge, not one of the gold's and another of the wood's. Only
/// for the pixel's own colour: the parallax's steps go without it.
fn live_sharpen(d0: LiveDetail) -> LiveDetail {
    var d = d0;
    if (d.id == 0u || d.px_per_texel <= 1.0) {
        return d;
    }
    let n = i32(live.count.y);
    // Over the four by four texels round the point (a hard edge's texels can themselves be part
    // covered, so the four nearest alone can't say where the full step is): both materials
    // together, and the first's share of the two where they show.
    let c = d.corner - vec2<i32>(1);
    let p0 = live_row(c, n);
    let p1 = live_row(c + vec2<i32>(0, 1), n);
    let p2 = live_row(c + vec2<i32>(0, 2), n);
    let p3 = live_row(c + vec2<i32>(0, 3), n);
    let a0 = live_has(p0, d.id);
    let a1 = live_has(p1, d.id);
    let a2 = live_has(p2, d.id);
    let a3 = live_has(p3, d.id);
    let id2 = select(7u, d.id2, d.id2 != 0u);
    let t0 = a0 + live_has(p0, id2);
    let t1 = a1 + live_has(p1, id2);
    let t2 = a2 + live_has(p2, id2);
    let t3 = a3 + live_has(p3, id2);
    let yes = vec4<bool>(true);
    let b = d.blurred;
    var s = b;
    let st = live_steps(t0, t1, t2, t3, yes, yes, yes, yes);
    if (st.z > 0.0) {
        let bump = (d.bump.x * d.bs.x + d.bump.y * d.bs.y) / max(b, 1e-6);
        s = live_step_sharp(b, st, bump, d.px_per_texel);
        // Past the outer half of the edge, what's under is pushed out from the blur, which gets
        // shaky where the materials covered most of the texel; held to a sensible reach.
        s = max(s, b - 1.5 * (1.0 - b));
    }
    var r = 1.0;
    if (d.id2 != 0u) {
        r = d.bs.x / max(b, 1e-6);
        let e = vec4<f32>(1e-6);
        let sh = live_steps(a0 / max(t0, e), a1 / max(t1, e), a2 / max(t2, e), a3 / max(t3, e), t0 > vec4<f32>(0.05), t1 > vec4<f32>(0.05), t2 > vec4<f32>(0.05), t3 > vec4<f32>(0.05));
        if (sh.z > 0.0) {
            r = live_step_sharp(r, sh, d.bump.x - d.bump.y, d.px_per_texel);
        }
    }
    d.ws = vec2<f32>(s * r, s * (1.0 - r));
    return live_weigh(d);
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn from_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

