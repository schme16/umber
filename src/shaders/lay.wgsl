// A UV-tiled material fill, laid straight from its settings: what the brush's fill pass writes
// into a new layer for a texture laid across the UVs (brush.wgsl: `ink`, `ink_at`, `layer_out`
// with nothing under it), worked out at one texel from nothing but its place. The compositor
// lays an untouched fill this way each frame, and `lay_fill` writes it into a layer's textures
// the first time something needs its pixels, so the two always agree.
//
// The brush stores colour and coverage in 8 bits and material in half floats, and what the
// layer blends over later is what it stored, so the values here are rounded the same way.

struct LayInk {
    colour: vec4<f32>,
    height: f32,
    rough: f32,
    metal: f32,
};

/// A look-up turned by the texture's rotation (its cosine and sine in `cs`).
fn lay_turn(c: vec2<f32>, cs: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(c.x * cs.x - c.y * cs.y, c.x * cs.y + c.y * cs.x);
}

fn lay_ink_one(colour: texture_2d<f32>, surface: texture_2d<f32>, smp: sampler, cs: vec2<f32>, shift: vec2<f32>, c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LayInk {
    var k: LayInk;
    let at = lay_turn(c, cs) - shift;
    k.colour = textureSampleGrad(colour, smp, at, lay_turn(dx, cs), lay_turn(dy, cs));
    let s = textureSampleGrad(surface, smp, at, lay_turn(dx, cs), lay_turn(dy, cs));
    k.height = s.r;
    k.rough = s.g;
    k.metal = s.b;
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
/// when `breaks` is set, so its repeats don't show as a grid.
fn lay_ink_at(colour: texture_2d<f32>, surface: texture_2d<f32>, smp: sampler, cs: vec2<f32>, shift: vec2<f32>, breaks: bool, c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LayInk {
    if (!breaks) {
        return lay_ink_one(colour, surface, smp, cs, shift, c, dx, dy);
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
    let a = lay_ink_one(colour, surface, smp, cs, shift, c + lay_hash22(v0), dx, dy);
    let b = lay_ink_one(colour, surface, smp, cs, shift, c + lay_hash22(v1), dx, dy);
    let d = lay_ink_one(colour, surface, smp, cs, shift, c + lay_hash22(v2), dx, dy);
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
    let m = vec3<f32>(a.height + dot(a.colour.rgb, lum), b.height + dot(b.colour.rgb, lum), d.height + dot(d.colour.rgb, lum)) * 0.5;
    var k3 = pow(w, vec3<f32>(6.0)) * mix(vec3<f32>(1.0), m * 2.0 + vec3<f32>(0.05), 0.75);
    k3 = k3 / max(k3.x + k3.y + k3.z, 1e-6);
    var k: LayInk;
    k.colour = a.colour * k3.x + b.colour * k3.y + d.colour * k3.z;
    k.height = a.height * k3.x + b.height * k3.y + d.height * k3.z;
    k.rough = a.rough * k3.x + b.rough * k3.y + d.rough * k3.z;
    k.metal = a.metal * k3.x + b.metal * k3.y + d.metal * k3.z;
    return k;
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
    // Roughness, metalness, height, and glow (never laid by a fill that comes this way).
    mat: vec4<f32>,
    // Coverage of colour, roughness, metalness, height and glow, as the coverage texture holds it.
    cov: vec4<f32>,
};

/// What a fill lays at texel `c` of `dims`:
///   tex    repeats per UV unit, the cosine and sine of its turn, 1 to break up repeats
///   shift  the shift across and up (repeats), then 1 where the texture's own roughness and
///          metalness stand in for the sliders
///   mat    the roughness, metalness and height sliders
///   channels  which of colour, roughness, metalness and height it lays (0 or 1)
///   opacity   the coverage it lays
fn lay_texel(c: vec2<i32>, dims: vec2<i32>, colour: texture_2d<f32>, surface: texture_2d<f32>, smp: sampler, tex: vec4<f32>, shift: vec4<f32>, mat: vec4<f32>, channels: vec4<f32>, opacity: f32) -> LayTexel {
    // The place on the UV square the brush's pass reaches this texel at, and how far the
    // neighbouring texels are from it (what the hardware's derivatives come to there).
    let uv = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(dims);
    let step = vec2<f32>(1.0) / vec2<f32>(dims);
    let k = lay_ink_at(colour, surface, smp, tex.yz, shift.xy, tex.w > 0.5, uv * tex.x, vec2<f32>(step.x, 0.0) * tex.x, vec2<f32>(0.0, step.y) * tex.x);

    let a = clamp(clamp(opacity, 0.0, 1.0) * k.colour.a * channels, vec4<f32>(0.0), vec4<f32>(1.0));
    let rough = select(mat.x, k.rough, shift.z > 0.5);
    let metal = select(mat.y, k.metal, shift.w > 0.5);
    let height = clamp(0.5 + (k.height - 0.5) * (mat.z - 0.5) * 2.0, 0.0, 1.0);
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
    var o: LayTexel;
    o.colour = vec4<f32>(lay_q8(rgb.r), lay_q8(rgb.g), lay_q8(rgb.b), lay_q8(a.x));
    o.mat = vec4<f32>(lay_f16(mv.x), lay_f16(mv.y), lay_f16(mv.z), 0.0);
    o.cov = vec4<f32>(lay_q8(cv.x), lay_q8(cv.y), lay_q8(cv.z), 0.0);
    return o;
}
