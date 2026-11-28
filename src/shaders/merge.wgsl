// Two paint layers put together as one: the layer below, with its opacity and mask baked in,
// and the layer above blended over it the way a folder that blends as one builds its layers
// up (composite.wgsl, the `group` branch), so what comes out is a paint layer with its own
// coverage, and it looks as the two did. Fill layers go in as if painted solid in the channels
// they set. See layer_merge.rs.

struct Side {
    fill_color: vec4<f32>, // sRGB rgb, then glow coverage
    fill_mat: vec4<f32>,   // roughness, metalness, height, glow
    channels: vec4<f32>,   // fill layers: colour, rough, metal, height switched on (0 or 1)
    adjust: vec4<f32>,     // hue (turns), saturation, brightness, contrast
    levels: vec4<f32>,     // shadows, highlights, midtones (gamma), unused
    opacity: f32,
    mask_invert: u32,
    // 0 nothing (contributes nothing), 1 paint, 2 fill.
    kind: u32,
    // 1 when the layer has alpha, effects and anisotropy textures.
    extras: u32,
};

struct Params {
    lower: Side,
    upper: Side,
    mode: u32,
    // 1 when transmission is kept.
    trans: u32,
    _pad: vec2<u32>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var l_color: texture_2d<f32>;
@group(0) @binding(2) var l_mat: texture_2d<f32>;
@group(0) @binding(3) var l_cov: texture_2d<f32>;
@group(0) @binding(4) var l_mask: texture_2d<f32>;
@group(0) @binding(5) var u_color: texture_2d<f32>;
@group(0) @binding(6) var u_mat: texture_2d<f32>;
@group(0) @binding(7) var u_cov: texture_2d<f32>;
@group(0) @binding(8) var u_mask: texture_2d<f32>;
@group(0) @binding(9) var out_color: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(10) var out_mat: texture_storage_2d<rgba16float, write>;
@group(0) @binding(11) var out_cov: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(12) var l_extra: texture_2d<f32>;
@group(0) @binding(13) var l_effects: texture_2d<f32>;
@group(0) @binding(14) var l_aniso: texture_2d<f32>;
@group(0) @binding(15) var l_trans: texture_2d<f32>;
@group(0) @binding(16) var u_extra: texture_2d<f32>;
@group(0) @binding(17) var u_effects: texture_2d<f32>;
@group(0) @binding(18) var u_aniso: texture_2d<f32>;
@group(0) @binding(19) var u_trans: texture_2d<f32>;
@group(0) @binding(20) var out_extra: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(21) var out_effects: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(22) var out_aniso: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(23) var out_trans: texture_storage_2d<rgba8unorm, write>;

fn adjusted(s: Side, c: vec3<f32>) -> vec3<f32> {
    var rgb = c;
    if (s.adjust.x != 0.0) {
        let k = vec3<f32>(0.57735);
        let a = s.adjust.x * 6.2831853;
        rgb = rgb * cos(a) + cross(k, rgb) * sin(a) + k * dot(k, rgb) * (1.0 - cos(a));
    }
    let grey = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgb = mix(vec3<f32>(grey), rgb, s.adjust.y);
    rgb = (rgb - vec3<f32>(0.5)) * s.adjust.w + vec3<f32>(0.5) + vec3<f32>(s.adjust.z);
    rgb = clamp((rgb - vec3<f32>(s.levels.x)) / (s.levels.y - s.levels.x), vec3<f32>(0.0), vec3<f32>(1.0));
    rgb = pow(rgb, vec3<f32>(1.0 / s.levels.z));
    return rgb;
}

fn blend(mode: u32, b: vec3<f32>, s: vec3<f32>) -> vec3<f32> {
    switch mode {
        case 1u: { return b * s; }
        case 2u: { return b + s - b * s; }
        case 3u: {
            return select(vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - b) * (vec3<f32>(1.0) - s), 2.0 * b * s, b < vec3<f32>(0.5));
        }
        case 4u: { return min(b + s, vec3<f32>(1.0)); }
        case 5u: { return max(b - s, vec3<f32>(0.0)); }
        case 6u: { return min(b, s); }
        case 7u: { return max(b, s); }
        case 8u: {
            let d = select(sqrt(b), ((16.0 * b - 12.0) * b + 4.0) * b, b <= vec3<f32>(0.25));
            return select(b + (2.0 * s - 1.0) * (d - b), b - (1.0 - 2.0 * s) * b * (1.0 - b), s <= vec3<f32>(0.5));
        }
        default: { return s; }
    }
}

// A layer's texel as it lays down: colour, material, and how much of each is covered, with the
// layer's opacity and mask taken into the coverage.
struct Texel {
    rgb: vec3<f32>,
    mat: vec3<f32>,
    glow: f32,
    // Coverage of colour, roughness, metalness, height; then glow's.
    cov: vec4<f32>,
    gcov: f32,
};

fn weight(s: Side, mask: texture_2d<f32>, c: vec2<i32>, dims: vec2<u32>) -> f32 {
    let md = textureDimensions(mask);
    var m = textureLoad(mask, vec2<i32>(vec2<u32>(c) * md / dims), 0).r;
    if (s.mask_invert != 0u) {
        m = 1.0 - m;
    }
    return m * s.opacity;
}

fn lower_texel(c: vec2<i32>, dims: vec2<u32>) -> Texel {
    var t: Texel;
    let w = weight(p.lower, l_mask, c, dims);
    if (p.lower.kind == 1u) {
        let lc = textureLoad(l_color, c, 0);
        let lm = textureLoad(l_mat, c, 0);
        let lv = textureLoad(l_cov, c, 0);
        t.rgb = adjusted(p.lower, lc.rgb);
        t.mat = lm.xyz;
        t.glow = lm.w;
        t.cov = clamp(vec4<f32>(lc.a, lv.xyz) * w, vec4<f32>(0.0), vec4<f32>(1.0));
        t.gcov = clamp(lv.w * w, 0.0, 1.0);
    } else if (p.lower.kind == 2u) {
        t.rgb = adjusted(p.lower, p.lower.fill_color.rgb);
        t.mat = p.lower.fill_mat.xyz;
        t.glow = p.lower.fill_mat.w;
        t.cov = clamp(p.lower.channels * w, vec4<f32>(0.0), vec4<f32>(1.0));
        t.gcov = clamp(p.lower.fill_color.a * w, 0.0, 1.0);
    } else {
        t.rgb = vec3<f32>(0.0);
        t.mat = vec3<f32>(0.0);
        t.glow = 0.0;
        t.cov = vec4<f32>(0.0);
        t.gcov = 0.0;
    }
    return t;
}

fn upper_texel(c: vec2<i32>, dims: vec2<u32>) -> Texel {
    var t: Texel;
    let w = weight(p.upper, u_mask, c, dims);
    if (p.upper.kind == 1u) {
        let lc = textureLoad(u_color, c, 0);
        let lm = textureLoad(u_mat, c, 0);
        let lv = textureLoad(u_cov, c, 0);
        t.rgb = adjusted(p.upper, lc.rgb);
        t.mat = lm.xyz;
        t.glow = lm.w;
        t.cov = clamp(vec4<f32>(lc.a, lv.xyz) * w, vec4<f32>(0.0), vec4<f32>(1.0));
        t.gcov = clamp(lv.w * w, 0.0, 1.0);
    } else if (p.upper.kind == 2u) {
        t.rgb = adjusted(p.upper, p.upper.fill_color.rgb);
        t.mat = p.upper.fill_mat.xyz;
        t.glow = p.upper.fill_mat.w;
        t.cov = clamp(p.upper.channels * w, vec4<f32>(0.0), vec4<f32>(1.0));
        t.gcov = clamp(p.upper.fill_color.a * w, 0.0, 1.0);
    } else {
        t.rgb = vec3<f32>(0.0);
        t.mat = vec3<f32>(0.0);
        t.glow = 0.0;
        t.cov = vec4<f32>(0.0);
        t.gcov = 0.0;
    }
    return t;
}

@compute @workgroup_size(8, 8)
fn merge_base(@builtin(global_invocation_id) g: vec3<u32>) {
    let dims = textureDimensions(out_color);
    if (g.x >= dims.x || g.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(g.xy);
    let lo = lower_texel(c, dims);
    let up = upper_texel(c, dims);
    // What the layer below put down, as the folder's first layer would: just its own paint.
    let under = lo.cov;
    let a = up.cov;
    let over = a + under * (vec4<f32>(1.0) - a);
    let keep = max(over, vec4<f32>(1e-5));
    // Where something is under the upper layer it blends with that; where nothing is, it lays down as it is.
    let src_rgb = mix(up.rgb, blend(p.mode, lo.rgb, up.rgb), under.x);
    let src_mat = mix(up.mat, blend(p.mode, lo.mat, up.mat), under.yzw);
    let rgb = (src_rgb * a.x + lo.rgb * under.x * (1.0 - a.x)) / keep.x;
    let mat = (src_mat * a.yzw + lo.mat * under.yzw * (vec3<f32>(1.0) - a.yzw)) / keep.yzw;
    let over_g = up.gcov + lo.gcov * (1.0 - up.gcov);
    let glow = (up.glow * up.gcov + lo.glow * lo.gcov * (1.0 - up.gcov)) / max(over_g, 1e-5);
    textureStore(out_color, c, vec4<f32>(rgb, over.x));
    textureStore(out_mat, c, vec4<f32>(mat, glow));
    textureStore(out_cov, c, vec4<f32>(over.yzw, over_g));
}

// The layer's further channels with its opacity and mask in their coverage: alpha, clear coat,
// sheen, subsurface, anisotropy, transmission.
struct Extra {
    x: vec4<f32>,
    fx: vec4<f32>,
    an: vec4<f32>,
    tr: vec4<f32>,
};

fn solid() -> Extra {
    var e: Extra;
    e.x = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    e.fx = vec4<f32>(0.0);
    e.an = vec4<f32>(0.0, 0.5, 0.5, 0.0);
    e.tr = vec4<f32>(0.0);
    return e;
}

fn lower_extra(c: vec2<i32>, dims: vec2<u32>) -> Extra {
    var e = solid();
    if (p.lower.kind == 1u && p.lower.extras != 0u) {
        let w = weight(p.lower, l_mask, c, dims);
        e.x = textureLoad(l_extra, c, 0);
        e.fx = textureLoad(l_effects, c, 0);
        e.an = textureLoad(l_aniso, c, 0);
        if (p.trans != 0u) {
            e.tr = textureLoad(l_trans, c, 0);
        }
        e.x.g = clamp(e.x.g * w, 0.0, 1.0);
        e.x.a = clamp(e.x.a * w, 0.0, 1.0);
        e.fx.g = clamp(e.fx.g * w, 0.0, 1.0);
        e.fx.a = clamp(e.fx.a * w, 0.0, 1.0);
        e.an.a = clamp(e.an.a * w, 0.0, 1.0);
        e.tr.g = clamp(e.tr.g * w, 0.0, 1.0);
    }
    return e;
}

fn upper_extra(c: vec2<i32>, dims: vec2<u32>) -> Extra {
    var e = solid();
    if (p.upper.kind == 1u && p.upper.extras != 0u) {
        let w = weight(p.upper, u_mask, c, dims);
        e.x = textureLoad(u_extra, c, 0);
        e.fx = textureLoad(u_effects, c, 0);
        e.an = textureLoad(u_aniso, c, 0);
        if (p.trans != 0u) {
            e.tr = textureLoad(u_trans, c, 0);
        }
        e.x.g = clamp(e.x.g * w, 0.0, 1.0);
        e.x.a = clamp(e.x.a * w, 0.0, 1.0);
        e.fx.g = clamp(e.fx.g * w, 0.0, 1.0);
        e.fx.a = clamp(e.fx.a * w, 0.0, 1.0);
        e.an.a = clamp(e.an.a * w, 0.0, 1.0);
        e.tr.g = clamp(e.tr.g * w, 0.0, 1.0);
    }
    return e;
}

@compute @workgroup_size(8, 8)
fn merge_extras(@builtin(global_invocation_id) g: vec3<u32>) {
    let dims = textureDimensions(out_extra);
    if (g.x >= dims.x || g.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(g.xy);
    let lo = lower_extra(c, dims);
    let up = upper_extra(c, dims);
    // Alpha: value red, coverage green. Coat: value blue, coverage alpha.
    let xa = up.x.g;
    let over_x = xa + lo.x.g * (1.0 - xa);
    let alpha = (up.x.r * xa + lo.x.r * lo.x.g * (1.0 - xa)) / max(over_x, 1e-5);
    let ka = up.x.a;
    let over_k = ka + lo.x.a * (1.0 - ka);
    let coat = (up.x.b * ka + lo.x.b * lo.x.a * (1.0 - ka)) / max(over_k, 1e-5);
    textureStore(out_extra, c, vec4<f32>(select(1.0, alpha, over_x > 0.0), over_x, coat, over_k));
    // Sheen: value red, coverage green. Subsurface: value blue, coverage alpha.
    let sha = up.fx.g;
    let ssa = up.fx.a;
    let over_s = sha + lo.fx.g * (1.0 - sha);
    let over_u = ssa + lo.fx.a * (1.0 - ssa);
    let sheen = (up.fx.r * sha + lo.fx.r * lo.fx.g * (1.0 - sha)) / max(over_s, 1e-5);
    let sub = (up.fx.b * ssa + lo.fx.b * lo.fx.a * (1.0 - ssa)) / max(over_u, 1e-5);
    textureStore(out_effects, c, vec4<f32>(sheen, over_s, sub, over_u));
    let ana = up.an.a;
    let over_a = ana + lo.an.a * (1.0 - ana);
    let an = (up.an.rgb * ana + lo.an.rgb * lo.an.a * (1.0 - ana)) / max(over_a, 1e-5);
    textureStore(out_aniso, c, vec4<f32>(select(vec3<f32>(0.0, 0.5, 0.5), an, over_a > 0.0), over_a));
    if (p.trans != 0u) {
        let tra = up.tr.g;
        let over_t = tra + lo.tr.g * (1.0 - tra);
        let trans = (up.tr.r * tra + lo.tr.r * lo.tr.g * (1.0 - tra)) / max(over_t, 1e-5);
        textureStore(out_trans, c, vec4<f32>(trans, over_t, 0.0, 0.0));
    }
}
