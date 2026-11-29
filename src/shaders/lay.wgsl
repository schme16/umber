// A material fill, laid straight from its settings: what the brush's fill pass writes into a
// new layer for a texture (brush.wgsl: `ink`, `ink_at`, `layer_out` with nothing under it),
// worked out at one texel from nothing but its place. The compositor lays an untouched fill this
// way each frame, and `lay_fill` writes it into a layer's textures the first time something
// needs its pixels, so the two always agree.
//
// A texture tiled across the UVs (projection 2) needs nothing but the texel. One wrapped round
// the model (1, surface) or fixed to the screen (3, view) needs the model's own point at the
// texel, which the brush gets from the hardware's interpolation of the triangle drawn there:
// here the triangle's number comes from a map of the set (see `SurfaceMap`), its corners from
// the mesh, and the point, the normal and how they change from texel to texel are worked out
// from those, the way the hardware's quad of four texels would.
//
// The brush stores colour and coverage in 8 bits and material in half floats, and what the
// layer blends over later is what it stored, so the values here are rounded the same way.

// A fill's settings, one block for the shaders (`LayConsts` in texset.rs).
struct LayConsts {
    // Repeats per unit, the cosine and sine of its turn, 1 to break up repeats.
    tex: vec4<f32>,
    // The shift across and up (repeats), then 1 where the texture's own roughness and metalness
    // stand in for the sliders.
    shift: vec4<f32>,
    // The roughness, metalness and height sliders, then the glow it lays.
    mat: vec4<f32>,
    // Which of colour, roughness, metalness and height it lays (0 or 1).
    channels: vec4<f32>,
    // The coverage it lays, then the alpha it paints.
    opacity: vec4<f32>,
    // The projection (1 surface, 2 UV, 3 view), whether the model is longer front to back than
    // across, the texture's grain (0 none).
    look: vec4<f32>,
    // The view's width and height in pixels.
    view: vec4<f32>,
    // Whether it lays glow, alpha and clear coat (0 or 1), then the coat's amount.
    fx: vec4<f32>,
    // The sheen, subsurface, anisotropy and transmission it lays (-1 for none).
    fx2: vec4<f32>,
    // Whether the texture's surface alpha is its transmission; the effects it brings as a mask
    // (glow 1, sheen 2, subsurface 4, cut-out 8); whether a selection limits it; whether it lays
    // alpha, coat, sheen, subsurface, anisotropy or transmission.
    tex2: vec4<f32>,
    // Where the view puts a point of the model (view projection).
    view_proj: mat4x4<f32>,
};

// The model's triangles, as the mesh holds them: 12 floats a vertex (point, normal, UV, tangent;
// three vectors of four), three indices a triangle. Bound by whatever lays a surface or view fill.
@group(0) @binding(47) var<storage, read> lay_vertices: array<vec4<f32>>;
@group(0) @binding(48) var<storage, read> lay_indices: array<u32>;

struct LayInk {
    colour: vec4<f32>,
    height: f32,
    rough: f32,
    metal: f32,
    trans: f32,
    fx: vec3<f32>,
};

/// A look-up turned by the texture's rotation (its cosine and sine in `cs`).
fn lay_turn(c: vec2<f32>, cs: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(c.x * cs.x - c.y * cs.y, c.x * cs.y + c.y * cs.x);
}

fn lay_ink_one(colour: texture_2d<f32>, surface: texture_2d<f32>, fx: texture_2d<f32>, smp: sampler, q: LayConsts, c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LayInk {
    var k: LayInk;
    let cs = q.tex.yz;
    let at = lay_turn(c, cs) - q.shift.xy;
    let tdx = lay_turn(dx, cs);
    let tdy = lay_turn(dy, cs);
    k.colour = textureSampleGrad(colour, smp, at, tdx, tdy);
    let s = textureSampleGrad(surface, smp, at, tdx, tdy);
    k.height = s.r;
    k.rough = s.g;
    k.metal = s.b;
    k.trans = select(q.fx2.w, 1.0 - s.a, q.tex2.x > 0.5);
    k.fx = vec3<f32>(0.0);
    if (q.tex2.y > 0.5) {
        k.fx = textureSampleGrad(fx, smp, at, tdx, tdy).rgb;
    }
    return k;
}

/// Two numbers in 0..1 for a corner of the hexagons' grid (the same as the brush's).
fn lay_hash22(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<u32>(vec2<i32>(p) + vec2<i32>(4096));
    var h = q.x * 1664525u + q.y * 1013904223u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return vec2<f32>(f32(h & 0xffffu), f32(h >> 16u)) / 65536.0;
}

/// The texture at `c` (in repeats), laid in hexagons that each take it from a different place
/// when the fill breaks up its repeats, so they don't show as a grid.
fn lay_ink_at(colour: texture_2d<f32>, surface: texture_2d<f32>, fx: texture_2d<f32>, smp: sampler, q: LayConsts, c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LayInk {
    if (q.tex.w < 0.5) {
        return lay_ink_one(colour, surface, fx, smp, q, c, dx, dy);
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
    let a = lay_ink_one(colour, surface, fx, smp, q, c + lay_hash22(v0), dx, dy);
    let b = lay_ink_one(colour, surface, fx, smp, q, c + lay_hash22(v1), dx, dy);
    let d = lay_ink_one(colour, surface, fx, smp, q, c + lay_hash22(v2), dx, dy);
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
    let m = vec3<f32>(a.height + dot(a.colour.rgb, lum), b.height + dot(b.colour.rgb, lum), d.height + dot(d.colour.rgb, lum)) * 0.5;
    var k3 = pow(w, vec3<f32>(6.0)) * mix(vec3<f32>(1.0), m * 2.0 + vec3<f32>(0.05), 0.75);
    k3 = k3 / max(k3.x + k3.y + k3.z, 1e-6);
    var k: LayInk;
    k.colour = a.colour * k3.x + b.colour * k3.y + d.colour * k3.z;
    k.height = a.height * k3.x + b.height * k3.y + d.height * k3.z;
    k.rough = a.rough * k3.x + b.rough * k3.y + d.rough * k3.z;
    k.metal = a.metal * k3.x + b.metal * k3.y + d.metal * k3.z;
    k.trans = a.trans * k3.x + b.trans * k3.y + d.trans * k3.z;
    k.fx = a.fx * k3.x + b.fx * k3.y + d.fx * k3.z;
    return k;
}

/// The texture wrapped round the model: three projections, one from each axis, blended by which
/// way the surface faces (brush.wgsl's `ink`, surface projection). `p` is the point in repeats,
/// `dpx` and `dpy` how it changes a texel across and down. A projection the surface faces not at
/// all (its weight is exactly 0, as on a flat face square to an axis) adds nothing, so it is not
/// looked up.
fn lay_ink_surface(colour: texture_2d<f32>, surface: texture_2d<f32>, fx: texture_2d<f32>, smp: sampler, q: LayConsts, normal: vec3<f32>, p: vec3<f32>, dpx: vec3<f32>, dpy: vec3<f32>) -> LayInk {
    var w = pow(abs(normalize(normal)), vec3<f32>(4.0));
    w = w / max(w.x + w.y + w.z, 1e-5);
    var a: LayInk;
    var b: LayInk;
    var c: LayInk;
    let long = q.look.y > 0.5;
    if (q.look.z > 0.5) {
        // A grained texture keeps its direction across the model's edges.
        let n = normalize(normal);
        let sx = select(-1.0, 1.0, n.x >= 0.0);
        let sz = select(-1.0, 1.0, n.z >= 0.0);
        let ax = select(vec2<f32>(p.x - sx * p.y, p.z), vec2<f32>(p.z, -p.y), long);
        let adx = select(vec2<f32>(dpx.x - sx * dpx.y, dpx.z), vec2<f32>(dpx.z, -dpx.y), long);
        let ady = select(vec2<f32>(dpy.x - sx * dpy.y, dpy.z), vec2<f32>(dpy.z, -dpy.y), long);
        let bx = select(vec2<f32>(p.x, p.z), vec2<f32>(p.z, -p.x), long);
        let bdx = select(vec2<f32>(dpx.x, dpx.z), vec2<f32>(dpx.z, -dpx.x), long);
        let bdy = select(vec2<f32>(dpy.x, dpy.z), vec2<f32>(dpy.z, -dpy.x), long);
        let cx = select(vec2<f32>(p.x, -p.y), vec2<f32>(p.z - sz * p.y, -p.x), long);
        let cdx = select(vec2<f32>(dpx.x, -dpx.y), vec2<f32>(dpx.z - sz * dpx.y, -dpx.x), long);
        let cdy = select(vec2<f32>(dpy.x, -dpy.y), vec2<f32>(dpy.z - sz * dpy.y, -dpy.x), long);
        if (w.x > 0.0) {
            a = lay_ink_at(colour, surface, fx, smp, q, ax, adx, ady);
        }
        if (w.y > 0.0) {
            b = lay_ink_at(colour, surface, fx, smp, q, bx, bdx, bdy);
        }
        if (w.z > 0.0) {
            c = lay_ink_at(colour, surface, fx, smp, q, cx, cdx, cdy);
        }
    } else {
        if (w.x > 0.0) {
            a = lay_ink_at(colour, surface, fx, smp, q, vec2<f32>(p.z, -p.y), vec2<f32>(dpx.z, -dpx.y), vec2<f32>(dpy.z, -dpy.y));
        }
        if (w.y > 0.0) {
            if (long) {
                b = lay_ink_at(colour, surface, fx, smp, q, vec2<f32>(p.z, -p.x), vec2<f32>(dpx.z, -dpx.x), vec2<f32>(dpy.z, -dpy.x));
            } else {
                b = lay_ink_at(colour, surface, fx, smp, q, p.xz, dpx.xz, dpy.xz);
            }
        }
        if (w.z > 0.0) {
            c = lay_ink_at(colour, surface, fx, smp, q, vec2<f32>(p.x, -p.y), vec2<f32>(dpx.x, -dpx.y), vec2<f32>(dpy.x, -dpy.y));
        }
    }
    var k: LayInk;
    k.colour = a.colour * w.x + b.colour * w.y + c.colour * w.z;
    k.height = a.height * w.x + b.height * w.y + c.height * w.z;
    k.rough = a.rough * w.x + b.rough * w.y + c.rough * w.z;
    k.metal = a.metal * w.x + b.metal * w.y + c.metal * w.z;
    k.trans = a.trans * w.x + b.trans * w.y + c.trans * w.z;
    k.fx = a.fx * w.x + b.fx * w.y + c.fx * w.z;
    return k;
}

/// A triangle of the model: its three points, normals and UVs.
struct LayTri {
    p: array<vec3<f32>, 3>,
    n: array<vec3<f32>, 3>,
    u: array<vec2<f32>, 3>,
};

fn lay_tri(tri: u32, dims: vec2<f32>) -> LayTri {
    var t: LayTri;
    for (var k = 0u; k < 3u; k++) {
        // Twelve floats a vertex: the point and the normal's first, then the rest of the normal and the UV.
        let at = lay_indices[tri * 3u + k] * 3u;
        let a = lay_vertices[at];
        let b = lay_vertices[at + 1u];
        t.p[k] = a.xyz;
        t.n[k] = vec3<f32>(a.w, b.x, b.y);
        t.u[k] = round(b.zw * dims * 256.0) / (dims * 256.0);
    }
    return t;
}

/// The point and normal the hardware would interpolate at `uv` of the triangle, which it does
/// the same past the triangle's edge too (as it does for the helper texels of a quad).
struct LayPlace {
    world: vec3<f32>,
    normal: vec3<f32>,
};

fn lay_place(t: LayTri, uv: vec2<f32>) -> LayPlace {
    let d = t.u[1] - t.u[0];
    let e = t.u[2] - t.u[0];
    let r = uv - t.u[0];
    let det = d.x * e.y - d.y * e.x;
    let b1 = (r.x * e.y - r.y * e.x) / det;
    let b2 = (d.x * r.y - d.y * r.x) / det;
    let b0 = 1.0 - b1 - b2;
    var o: LayPlace;
    o.world = t.p[0] * b0 + t.p[1] * b1 + t.p[2] * b2;
    o.normal = t.n[0] * b0 + t.n[1] * b1 + t.n[2] * b2;
    return o;
}

/// Where the view puts a point of the model, in pixels, in repeats.
fn lay_screen(q: LayConsts, world: vec3<f32>) -> vec2<f32> {
    let cp = q.view_proj * vec4<f32>(world, 1.0);
    let ndc = cp.xy / select(cp.w, 1.0, abs(cp.w) < 1e-6);
    return vec2<f32>((ndc.x * 0.5 + 0.5) * q.view.x, (0.5 - ndc.y * 0.5) * q.view.y) * q.tex.x;
}

/// `v` as a render target stores it in a half float, back as a float: cut off, not rounded,
/// as the GPU does it (see the test `how_render_targets_round`).
fn lay_f16(v: f32) -> f32 {
    let a = abs(v);
    if (a == 0.0) {
        return 0.0;
    }
    // The spacing of half floats at this size: 11 bits of mantissa, and none finer than 2^-24.
    let e = max(i32((bitcast<u32>(a) >> 23u) & 255u) - 127, -14);
    let ulp = exp2(f32(e - 10));
    return sign(v) * floor(a / ulp) * ulp;
}

/// `v` as an 8-bit render target stores it, back as a float. The GPU cuts the value to a half
/// float first (so the level it rounds to can differ from the nearest to the exact value), then
/// takes the nearest level, the lower one where it is half way between.
fn lay_q8(v: f32) -> f32 {
    return ceil(lay_f16(clamp(v, 0.0, 1.0)) * 255.0 - 0.5) / 255.0;
}

struct LayTexel {
    // Colour with its coverage in alpha, as the layer's colour texture holds it.
    colour: vec4<f32>,
    // Roughness, metalness, height, and glow.
    mat: vec4<f32>,
    // Coverage of colour, roughness, metalness, height and glow, as the coverage texture holds it.
    cov: vec4<f32>,
    // Alpha and its coverage, clear coat and its coverage.
    extra: vec4<f32>,
    // Sheen and its coverage, subsurface and its coverage.
    effects: vec4<f32>,
    // Anisotropy, its grain's direction as a doubled angle (two), its coverage.
    aniso: vec4<f32>,
    // Transmission and its coverage.
    trans: vec4<f32>,
};

/// What a fill lays at texel `c` of `dims`. `tri` is the number of the model's triangle the
/// brush's pass would have drawn it from, plus one, and 0 where it drew none; `sel` is how far a
/// selection reaches there, 1 for none.
fn lay_texel(c: vec2<i32>, dims: vec2<i32>, tri: u32, sel: f32, colour: texture_2d<f32>, surface: texture_2d<f32>, fx: texture_2d<f32>, smp: sampler, q: LayConsts) -> LayTexel {
    var o: LayTexel;
    // The place on the UV square the brush's pass reaches this texel at, and how far the
    // neighbouring texels are from it (what the hardware's derivatives come to there).
    let uv = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(dims);
    let step = vec2<f32>(1.0) / vec2<f32>(dims);
    let rep = q.tex.x;
    var k: LayInk;
    if (u32(q.look.x) == 2u) {
        k = lay_ink_at(colour, surface, fx, smp, q, uv * rep, vec2<f32>(step.x, 0.0) * rep, vec2<f32>(0.0, step.y) * rep);
    } else {
        // Texels the model's UVs don't cover are not painted at all.
        if (tri == 0u) {
            return o;
        }
        let t = lay_tri(tri - 1u, vec2<f32>(dims));
        let here = lay_place(t, uv);
        if (u32(q.look.x) == 1u) {
            // The point moves the same way across the whole triangle: how far in a texel across
            // and down is what the hardware's derivatives come to.
            let d = t.u[1] - t.u[0];
            let e = t.u[2] - t.u[0];
            let inv = 1.0 / (d.x * e.y - d.y * e.x);
            let g1 = vec2<f32>(e.y, -e.x) * inv;
            let g2 = vec2<f32>(-d.y, d.x) * inv;
            let p1 = t.p[1] - t.p[0];
            let p2 = t.p[2] - t.p[0];
            k = lay_ink_surface(colour, surface, fx, smp, q, here.normal, here.world * rep, (p1 * g1.x + p2 * g2.x) * (step.x * rep), (p1 * g1.y + p2 * g2.y) * (step.y * rep));
        } else {
            // The screen's place is not the same all over, so the hardware's derivatives are
            // taken from the pair of texels it shares a quad with, across and down, wherever they
            // land, worked out on the same triangle.
            let x0 = vec2<f32>(f32(c.x & ~1), f32(c.y)) + vec2<f32>(0.5);
            let y0 = vec2<f32>(f32(c.x), f32(c.y & ~1)) + vec2<f32>(0.5);
            let ax = lay_place(t, x0 * step);
            let bx = lay_place(t, (x0 + vec2<f32>(1.0, 0.0)) * step);
            let ay = lay_place(t, y0 * step);
            let by = lay_place(t, (y0 + vec2<f32>(0.0, 1.0)) * step);
            k = lay_ink_at(colour, surface, fx, smp, q, lay_screen(q, here.world), lay_screen(q, bx.world) - lay_screen(q, ax.world), lay_screen(q, by.world) - lay_screen(q, ay.world));
        }
    }

    // A texture's see-through parts lay nothing, but a cut-out painted with alpha lands
    // everywhere, its holes painted as the layer's alpha.
    let cutting = (u32(q.tex2.y) & 8u) != 0u && q.fx.y > 0.5;
    let land = select(k.colour.a, 1.0, cutting);
    let m = clamp(q.opacity.x, 0.0, 1.0) * sel;
    let a = clamp(m * land * q.channels, vec4<f32>(0.0), vec4<f32>(1.0));
    let rough = select(q.mat.x, k.rough, q.shift.z > 0.5);
    let metal = select(q.mat.y, k.metal, q.shift.w > 0.5);
    let height = clamp(0.5 + (k.height - 0.5) * (q.mat.z - 0.5) * 2.0, 0.0, 1.0);
    let values = vec3<f32>(rough, metal, height);
    // Laid over nothing: coverage is the amount, and the values are the ink's own.
    var rgb = vec3<f32>(0.0);
    if (a.x > 0.0) {
        rgb = k.colour.rgb * a.x / max(a.x, 1e-5);
    }
    let cv = a.yzw;
    var mv = vec3<f32>(0.0);
    if (cv.x > 0.0) { mv.x = values.x * cv.x / max(cv.x, 1e-5); }
    if (cv.y > 0.0) { mv.y = values.y * cv.y / max(cv.y, 1e-5); }
    if (cv.z > 0.0) { mv.z = values.z * cv.z / max(cv.z, 1e-5); }
    // Glow, with a texture's own scaling the slider's.
    let ga = clamp(m * land * q.fx.x, 0.0, 1.0);
    var glow = 0.0;
    if (ga > 0.0) {
        glow = q.mat.w * select(1.0, k.fx.r, (u32(q.tex2.y) & 1u) != 0u) * ga / max(ga, 1e-5);
    }
    o.colour = vec4<f32>(lay_q8(rgb.r), lay_q8(rgb.g), lay_q8(rgb.b), lay_q8(a.x));
    o.mat = vec4<f32>(lay_f16(mv.x), lay_f16(mv.y), lay_f16(mv.z), lay_f16(glow));
    o.cov = vec4<f32>(lay_q8(cv.x), lay_q8(cv.y), lay_q8(cv.z), lay_q8(ga));

    // Most fills lay nothing more.
    if (q.tex2.w < 0.5) {
        return o;
    }
    // Alpha: the paint's own, scaled by the texture's where it is cut out.
    let xa = clamp(m * land * q.fx.y, 0.0, 1.0);
    var xv = 0.0;
    if (xa > 0.0) {
        xv = q.opacity.y * select(1.0, k.colour.a, cutting) * xa / max(xa, 1e-5);
    }
    // Clear coat.
    let ka = clamp(m * land * q.fx.z, 0.0, 1.0);
    var kv = 0.0;
    if (ka > 0.0) {
        kv = q.fx.w * ka / max(ka, 1e-5);
    }
    o.extra = vec4<f32>(lay_q8(xv), lay_q8(xa), lay_q8(kv), lay_q8(ka));
    // Sheen and subsurface.
    let sheen_on = select(0.0, 1.0, q.fx2.x >= 0.0);
    let sss_on = select(0.0, 1.0, q.fx2.y >= 0.0);
    let sa = clamp(m * land * sheen_on, 0.0, 1.0);
    var sv = 0.0;
    if (sa > 0.0) {
        sv = max(q.fx2.x, 0.0) * select(1.0, k.fx.g, (u32(q.tex2.y) & 2u) != 0u) * sa / max(sa, 1e-5);
    }
    let ua = clamp(m * land * sss_on, 0.0, 1.0);
    var uv2 = 0.0;
    if (ua > 0.0) {
        uv2 = max(q.fx2.y, 0.0) * select(1.0, k.fx.b, (u32(q.tex2.y) & 4u) != 0u) * ua / max(ua, 1e-5);
    }
    o.effects = vec4<f32>(lay_q8(sv), lay_q8(sa), lay_q8(uv2), lay_q8(ua));
    // Anisotropy, its grain running along U (a fill has no stroke to follow).
    let aniso_on = select(0.0, 1.0, q.fx2.z >= 0.0);
    let aa = clamp(m * land * aniso_on, 0.0, 1.0);
    var av = vec3<f32>(0.0);
    if (aa > 0.0) {
        av = vec3<f32>(max(q.fx2.z, 0.0), 1.0, 0.5) * aa / max(aa, 1e-5);
    }
    o.aniso = vec4<f32>(lay_q8(av.x), lay_q8(av.y), lay_q8(av.z), lay_q8(aa));
    // Transmission.
    let trans_on = select(0.0, 1.0, q.fx2.w >= 0.0);
    let ta = clamp(m * land * trans_on, 0.0, 1.0);
    var tv = 0.0;
    if (ta > 0.0) {
        tv = max(k.trans, 0.0) * ta / max(ta, 1e-5);
    }
    o.trans = vec4<f32>(lay_q8(tv), lay_q8(ta), 0.0, 0.0);
    return o;
}

/// A texel of the map of the model's triangles (see `SurfaceMap`): the triangle's number plus
/// one, held in the four bytes of an 8-bit texture, 0 where the model's UVs cover nothing.
fn lay_triangle_of(t: vec4<f32>) -> u32 {
    let b = vec4<u32>(t * 255.0 + vec4<f32>(0.5));
    return b.x | (b.y << 8u) | (b.z << 16u) | (b.w << 24u);
}
