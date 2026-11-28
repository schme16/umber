// Layer stack compositor. One `blend` dispatch per visible layer ping-pongs between two
// accumulators; `resolve` then writes the maps the viewport samples and derives the normal
// map from height.
//
// Colour is kept sRGB-encoded throughout, so blend modes behave the way painters expect
// (multiply, screen and overlay all work on the encoded values, as in Photoshop or Krita).
// The material accumulator holds roughness, metalness, height (0.5 = flat) and AO.

struct LayerParams {
    fill_color: vec4<f32>, // sRGB rgb, unused
    fill_mat: vec4<f32>,   // roughness, metalness, height, unused
    channels: vec4<f32>,   // fill layers: colour, rough, metal, height switched on (0 or 1)
    mode: u32,             // BlendMode
    kind: u32,             // 0 clear, 1 paint, 2 fill, 3 a fill laid from its settings
    opacity: f32,
    mask_invert: u32,
    adjust: vec4<f32>,     // hue (turns), saturation, brightness, contrast
    levels: vec4<f32>,     // shadows, highlights, midtones (gamma), unused
    folder_mask_invert: u32,
    // 1 while building a folder that blends as one: the accumulators then start empty and keep
    // how much of each channel is covered, like a paint layer's own textures.
    group: u32,
    // Bit 1: the layer has alpha, effects and anisotropy textures (most never paint them).
    // Bit 2: some layer in the stack has, so the stack keeps them; otherwise the textures for
    // them are 1x1 stand-ins, never read or written.
    extras: u32,
    // A Warp filter over the layer that moves paint and leaves masks be: 0 none, 1 by noise,
    // 2 along the height of the stack so far. The layer's paint is read from where it pushes;
    // its mask stays where it is.
    warp: u32,
    warp_push: vec4<f32>,      // amount (texels), noise blobs across, the filter's opacity, unused
    warp_channels: vec4<f32>,  // colour, rough, metal, height moved (0 or 1)
    warp_seed: u32,
    warp_mask_invert: u32,
    warp_folder_mask_invert: u32,
    _pad3: u32,
    // A mask following what's painted under the layer: 0 none, else 1 + read * 4 + shape (read:
    // 0 height, 1 brightness; shape: 0 edges, 1 hollows, 2 high, 3 low); then 16 added if the
    // layer has a mask of its own, 32 if it shows only within that.
    follows: u32,
    _pad4: u32,
    _pad5: u32,
    _pad6: u32,
    follow: vec4<f32>,         // width (texels), amount, softness, unused
    // A fill laid from its settings (kind 3, see lay.wgsl). Its texture is bound as the layer's
    // colour and material, the texture's effects as the layer's effects, the model's triangles
    // (surface and view fills) as its coverage, and the selection it was laid inside as its alpha.
    lay: LayConsts,
};

fn layer_extras() -> bool {
    return (p.extras & 1u) != 0u;
}

fn stack_extras() -> bool {
    return (p.extras & 2u) != 0u;
}

// Bit 4: some layer has transmission painted, so the stack blends and keeps it; otherwise none
// of it is read or written.
fn stack_trans() -> bool {
    return (p.extras & 4u) != 0u;
}

/// A layer's colour adjusted: hue turned round the grey axis, saturation and contrast scaled
/// about grey, brightness added.
fn adjusted(c: vec3<f32>) -> vec3<f32> {
    var rgb = c;
    if (p.adjust.x != 0.0) {
        // Rodrigues' rotation about (1,1,1).
        let k = vec3<f32>(0.57735);
        let a = p.adjust.x * 6.2831853;
        rgb = rgb * cos(a) + cross(k, rgb) * sin(a) + k * dot(k, rgb) * (1.0 - cos(a));
    }
    let grey = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgb = mix(vec3<f32>(grey), rgb, p.adjust.y);
    rgb = (rgb - vec3<f32>(0.5)) * p.adjust.w + vec3<f32>(0.5) + vec3<f32>(p.adjust.z);
    // Levels: shadows to black, highlights to white, the tones between bent by the gamma.
    rgb = clamp((rgb - vec3<f32>(p.levels.x)) / (p.levels.y - p.levels.x), vec3<f32>(0.0), vec3<f32>(1.0));
    rgb = pow(rgb, vec3<f32>(1.0 / p.levels.z));
    return rgb;
}

@group(0) @binding(0) var<uniform> p: LayerParams;
@group(0) @binding(1) var src_color: texture_2d<f32>;
@group(0) @binding(2) var src_mat: texture_2d<f32>;
@group(0) @binding(3) var dst_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var dst_mat: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var layer_color: texture_2d<f32>;
@group(0) @binding(6) var layer_mat: texture_2d<f32>;
@group(0) @binding(7) var layer_cov: texture_2d<f32>;
@group(0) @binding(8) var mask: texture_2d<f32>;
// The mask of the folder the layer is in; 1x1 white when it has none or isn't in one.
@group(0) @binding(16) var folder_mask: texture_2d<f32>;
// A folder being built: what's covered so far (rough, metal, height; colour's is in alpha), read
// and written. 1x1 stand-ins otherwise.
@group(0) @binding(17) var src_cov: texture_2d<f32>;
@group(0) @binding(18) var dst_cov: texture_storage_2d<rgba16float, write>;
// Alpha: the layer's (value in red, coverage in green), and the stack's so far (value in red;
// a folder being built keeps its coverage in green).
@group(0) @binding(20) var layer_extra: texture_2d<f32>;
@group(0) @binding(21) var src_extra: texture_2d<f32>;
@group(0) @binding(22) var dst_extra: texture_storage_2d<rgba8unorm, write>;
// Sheen and subsurface: the layer's (each value then coverage), and the stack's so far (values
// in red and green; a folder being built keeps sheen, its coverage, subsurface, its coverage).
@group(0) @binding(25) var layer_effects: texture_2d<f32>;
@group(0) @binding(26) var src_effects: texture_2d<f32>;
@group(0) @binding(27) var dst_effects: texture_storage_2d<rgba8unorm, write>;
// Anisotropy: how much, its grain's direction as a doubled angle (cosine and sine, 0.5 for
// zero), and its coverage; the layer's, and the stack's so far (the same four).
@group(0) @binding(30) var layer_aniso: texture_2d<f32>;
@group(0) @binding(31) var src_aniso: texture_2d<f32>;
@group(0) @binding(32) var dst_aniso: texture_storage_2d<rgba8unorm, write>;
// Transmission: how much light passes through, and its coverage (red, green); the layer's, and
// the stack's so far (the value in red; a folder being built keeps its coverage in green).
@group(0) @binding(42) var layer_trans: texture_2d<f32>;
@group(0) @binding(43) var src_trans: texture_2d<f32>;
@group(0) @binding(44) var dst_trans: texture_storage_2d<rgba8unorm, write>;
// The warp's own mask and its folder's (1x1 white without), and which UV island covers each
// texel (1x1 without), so a pushed read keeps to its island.
@group(0) @binding(35) var warp_mask: texture_2d<f32>;
@group(0) @binding(36) var warp_folder_mask: texture_2d<f32>;
@group(0) @binding(37) var islands: texture_2d<u32>;
// How a fill laid from its settings looks its texture up (the brush's).
@group(0) @binding(46) var lay_sampler: sampler;

fn island(q: vec2<i32>, dims: vec2<i32>) -> u32 {
    if (any(vec2<i32>(textureDimensions(islands)) != dims)) {
        return 0u;
    }
    return textureLoad(islands, q, 0).r;
}

// A texel of the layer being laid on: colour (coverage in alpha), material (glow in w),
// coverage of rough, metal, height and glow, and its alpha, effects and anisotropy.
struct Lpx {
    col: vec4<f32>,
    mat: vec4<f32>,
    cov: vec4<f32>,
    x: vec4<f32>,
    fx: vec4<f32>,
    an: vec4<f32>,
    tr: vec4<f32>,
};

fn load_layer(q: vec2<i32>) -> Lpx {
    var l: Lpx;
    l.col = textureLoad(layer_color, q, 0);
    l.mat = textureLoad(layer_mat, q, 0);
    l.cov = textureLoad(layer_cov, q, 0);
    l.x = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    l.fx = vec4<f32>(0.0);
    l.an = vec4<f32>(0.0, 0.5, 0.5, 0.0);
    l.tr = vec4<f32>(0.0);
    if (layer_extras()) {
        if (stack_trans()) {
            l.tr = textureLoad(layer_trans, q, 0);
        }
        l.x = textureLoad(layer_extra, q, 0);
        l.fx = textureLoad(layer_effects, q, 0);
        l.an = textureLoad(layer_aniso, q, 0);
    }
    return l;
}

// The layer between texels, from the four round the point that are on island `own`.
fn layer_between(at: vec2<f32>, dims: vec2<i32>, own: u32) -> Lpx {
    let x = at - vec2<f32>(0.5);
    let i = vec2<i32>(floor(x));
    let f = fract(x);
    var s: Lpx;
    var total = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let q = padded(i + o, dims);
        if (island(q, dims) != own) {
            continue;
        }
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let t = load_layer(q);
        s.col += w * t.col;
        s.mat += w * t.mat;
        s.cov += w * t.cov;
        s.x += w * t.x;
        s.fx += w * t.fx;
        s.an += w * t.an;
        s.tr += w * t.tr;
        total += w;
    }
    if (total <= 0.0) {
        return load_layer(padded(vec2<i32>(floor(at)), dims));
    }
    s.col /= total;
    s.mat /= total;
    s.cov /= total;
    s.x /= total;
    s.fx /= total;
    s.an /= total;
    s.tr /= total;
    return s;
}

// How far the warp over this layer pushes where its paint is read, in texels.
fn paint_push(c: vec2<i32>, dims: vec2<i32>) -> vec2<f32> {
    let ud = vec2<u32>(dims);
    let wd = textureDimensions(warp_mask);
    var m = textureLoad(warp_mask, vec2<i32>(vec2<u32>(c) * wd / ud), 0).r;
    if (p.warp_mask_invert != 0u) {
        m = 1.0 - m;
    }
    let fd = textureDimensions(warp_folder_mask);
    var fm = textureLoad(warp_folder_mask, vec2<i32>(vec2<u32>(c) * fd / ud), 0).r;
    if (p.warp_folder_mask_invert != 0u) {
        fm = 1.0 - fm;
    }
    let t = clamp(p.warp_push.z * m * fm, 0.0, 1.0);
    if (t <= 0.0) {
        return vec2<f32>(0.0);
    }
    var push: vec2<f32>;
    if (p.warp == 2u) {
        // Downhill along the height of the stack so far, as the filter does with what's under it.
        let e = max(i32(round(f32(dims.x) / 1024.0)), 1);
        let hx = textureLoad(src_mat, padded(c + vec2<i32>(e, 0), dims), 0).z - textureLoad(src_mat, padded(c - vec2<i32>(e, 0), dims), 0).z;
        let hy = textureLoad(src_mat, padded(c + vec2<i32>(0, e), dims), 0).z - textureLoad(src_mat, padded(c - vec2<i32>(0, e), dims), 0).z;
        push = clamp(vec2<f32>(hx, hy) * 5.0, vec2<f32>(-1.0), vec2<f32>(1.0));
    } else {
        push = warp_by_noise(c, dims, p.warp_push.y, p.warp_seed);
    }
    return keep_to_island(c, push * p.warp_push.x * t, dims);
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
            // W3C soft light.
            let d = select(sqrt(b), ((16.0 * b - 12.0) * b + 4.0) * b, b <= vec3<f32>(0.25));
            return select(b + (2.0 * s - 1.0) * (d - b), b - (1.0 - 2.0 * s) * b * (1.0 - b), s <= vec3<f32>(0.5));
        }
        default: { return s; }
    }
}

// The tiles to work on, each 256 texels square, packed x | y << 16: every tile, or only those
// a stroke reached this frame (and their neighbours). Dispatched 32 x 32 workgroups a tile.
@group(0) @binding(40) var<storage, read> work_tiles: array<u32>;

fn work_texel(g: vec3<u32>) -> vec2<u32> {
    let t = work_tiles[g.z];
    return vec2<u32>(t & 0xffffu, t >> 16u) * 256u + g.xy;
}

// What a following mask reads from the stack under the layer, at a texel.
fn follow_value(q: vec2<i32>, read: u32) -> f32 {
    if (read == 0u) {
        return textureLoad(src_mat, q, 0).z;
    }
    return dot(textureLoad(src_color, q, 0).rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The mask following what's painted under the layer, at `c`: edges and hollows from how much
// higher (or lighter) it is than the ring round it, at the width and half of it, never looking
// past its own UV island.
fn follow_mask(c: vec2<i32>, dims: vec2<i32>) -> f32 {
    let code = (p.follows - 1u) & 15u;
    let read = code / 4u;
    let shape = code % 4u;
    let here = padded(c, dims);
    let v = follow_value(here, read);
    var x: f32;
    if (shape >= 2u) {
        // Height is 0.5 for flat: a step of 0.25 up or down shows it all.
        let d = select(v, (v - 0.5) * 2.0 + 0.5, read == 0u);
        x = select(1.0 - d, d, shape == 2u) * 2.0 - 1.0;
    } else {
        let own = island(here, dims);
        let w = max(p.follow.x, 1.0);
        var sum = 0.0;
        var lo = v;
        var hi = v;
        for (var i = 0u; i < 16u; i++) {
            let r = select(w, w * 0.5, i >= 8u);
            let a = (f32(i % 8u) + select(0.0, 0.5, i >= 8u)) * 0.7853982;
            let n = padded(c + vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * r)), dims);
            let s = select(v, follow_value(n, read), island(n, dims) == own);
            sum += s;
            lo = min(lo, s);
            hi = max(hi, s);
        }
        // Higher than round it, against how much the height (or brightness) changes there, so
        // a soft dent's rim shows as well as a sharp one's: up to 1 on a rim, down to -1 in a
        // hollow. Steps under 0.05 count for less, so faint texture underneath stays quiet.
        let curv = (v - sum / 16.0) / max(hi - lo, 0.05) * 3.0;
        x = select(-curv, curv, shape == 0u);
    }
    let soft = max(p.follow.z, 0.01) * 0.5;
    let lo = 1.0 - p.follow.y;
    return smoothstep(lo - soft, lo + soft, x);
}

// Set for the pipeline that blends fills laid from their settings, so what only a layer's own
// pixels need (a warp reads them from several places) is left out of it and doesn't take its
// registers.
override LAZY_ONLY: bool = false;

@compute @workgroup_size(8, 8)
fn blend_layer(@builtin(global_invocation_id) g: vec3<u32>) {
    let gid = vec3<u32>(work_texel(g), 0u);
    let dims = textureDimensions(dst_color);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(gid.xy);
    if (p.kind == 0u) {
        if (p.group != 0u) {
            textureStore(dst_color, c, vec4<f32>(0.0));
            textureStore(dst_mat, c, vec4<f32>(0.5, 0.0, 0.5, 0.0));
            textureStore(dst_cov, c, vec4<f32>(0.0));
            if (stack_extras()) {
                textureStore(dst_extra, c, vec4<f32>(1.0, 0.0, 0.0, 0.0));
                textureStore(dst_effects, c, vec4<f32>(0.0));
                textureStore(dst_aniso, c, vec4<f32>(0.0, 0.5, 0.5, 0.0));
                if (stack_trans()) {
                    textureStore(dst_trans, c, vec4<f32>(0.0));
                }
            }
            return;
        }
        // Solid to start with, and no sheen or subsurface.
        if (stack_extras()) {
            textureStore(dst_extra, c, vec4<f32>(1.0, 0.0, 0.0, 0.0));
            textureStore(dst_effects, c, vec4<f32>(0.0));
            textureStore(dst_aniso, c, vec4<f32>(0.0, 0.5, 0.5, 0.0));
            if (stack_trans()) {
                textureStore(dst_trans, c, vec4<f32>(0.0));
            }
        }
        // Alpha is the glow so far: none to start with.
        textureStore(dst_color, c, vec4<f32>(0.5, 0.5, 0.5, 0.0));
        textureStore(dst_mat, c, vec4<f32>(0.5, 0.0, 0.5, 1.0));
        return;
    }
    let bc = textureLoad(src_color, c, 0);
    let bm = textureLoad(src_mat, c, 0);

    var sc: vec3<f32>;
    var sm: vec3<f32>;
    var cov: vec4<f32>;
    // Glow: how strong, and how much of the texel the layer's glow covers.
    var sg = 0.0;
    var gcov = 0.0;
    // Alpha: value and coverage (fill layers paint none).
    var sx = 1.0;
    var xcov = 0.0;
    // Clear coat: amount and coverage.
    var sk = 0.0;
    var kcov = 0.0;
    var le = vec4<f32>(0.0);
    var lan = vec4<f32>(0.0, 0.5, 0.5, 0.0);
    // Transmission: amount and coverage.
    var ltr = vec4<f32>(0.0);
    if (!LAZY_ONLY && p.kind == 1u) {
        var l = load_layer(c);
        if (p.warp != 0u) {
            let di = vec2<i32>(dims);
            let push = paint_push(c, di);
            if (any(push != vec2<f32>(0.0))) {
                // Each channel moved comes from where the warp looks; alpha, glow, effects and
                // anisotropy go with the colour.
                let w = layer_between(vec2<f32>(c) + vec2<f32>(0.5) + push, di, island(padded(c, di), di));
                let ch = p.warp_channels > vec4<f32>(0.0);
                if (ch.x) {
                    l.col = w.col;
                    l.mat.w = w.mat.w;
                    l.cov.w = w.cov.w;
                    l.x = w.x;
                    l.fx = w.fx;
                    l.an = w.an;
                    l.tr = w.tr;
                }
                l.mat = vec4<f32>(select(l.mat.xyz, w.mat.xyz, ch.yzw), l.mat.w);
                l.cov = vec4<f32>(select(l.cov.xyz, w.cov.xyz, ch.yzw), l.cov.w);
            }
        }
        if (layer_extras()) {
            lan = l.an;
            ltr = l.tr;
            le = l.fx;
            sx = l.x.r;
            xcov = l.x.g;
            sk = l.x.b;
            kcov = l.x.a;
        }
        let lc = l.col;
        let lm = l.mat;
        let lv = l.cov;
        sc = lc.rgb;
        sm = lm.xyz;
        cov = vec4<f32>(lc.a, lv.xyz);
        sg = lm.w;
        gcov = lv.w;
    } else if (p.kind == 3u) {
        // The fill the brush would have written into a layer, worked out here instead.
        var tri = 0u;
        if (u32(p.lay.look.x) != 2u) {
            tri = lay_triangle_of(textureLoad(layer_cov, c, 0));
        }
        var sel = 1.0;
        if (p.lay.tex2.z > 0.5) {
            sel = textureLoad(layer_extra, min(c, vec2<i32>(textureDimensions(layer_extra)) - vec2<i32>(1)), 0).r;
        }
        let t = lay_texel(c, vec2<i32>(dims), tri, sel, layer_color, layer_mat, layer_effects, lay_sampler, p.lay);
        sc = t.colour.rgb;
        sm = t.mat.xyz;
        cov = vec4<f32>(t.colour.a, t.cov.xyz);
        sg = t.mat.w;
        gcov = t.cov.w;
        sx = t.extra.r;
        xcov = t.extra.g;
        sk = t.extra.b;
        kcov = t.extra.a;
        le = t.effects;
        lan = t.aniso;
        ltr = t.trans;
    } else {
        sc = p.fill_color.rgb;
        sm = p.fill_mat.xyz;
        cov = p.channels;
        sg = p.fill_mat.w;
        gcov = p.fill_color.a;
    }

    // Masks may be smaller than the texture set (a 1x1 white texture stands in for "no mask").
    let md = textureDimensions(mask);
    var m = textureLoad(mask, vec2<i32>(gid.xy * md / dims), 0).r;
    if (p.follows != 0u) {
        let f = follow_mask(c, vec2<i32>(dims));
        if ((p.follows & 16u) == 0u) {
            m = f;
        } else if ((p.follows & 32u) != 0u) {
            m *= f;
        } else {
            m = max(m, f);
        }
    }
    if (p.mask_invert != 0u) {
        m = 1.0 - m;
    }
    let fd = textureDimensions(folder_mask);
    var fm = textureLoad(folder_mask, vec2<i32>(gid.xy * fd / dims), 0).r;
    if (p.folder_mask_invert != 0u) {
        fm = 1.0 - fm;
    }
    m *= fm;
    sc = adjusted(sc);
    let a = clamp(cov * p.opacity * m, vec4<f32>(0.0), vec4<f32>(1.0));
    let ga = clamp(gcov * p.opacity * m, 0.0, 1.0);
    let xa = clamp(xcov * p.opacity * m, 0.0, 1.0);
    let ka = clamp(kcov * p.opacity * m, 0.0, 1.0);
    let sha = clamp(le.g * p.opacity * m, 0.0, 1.0);
    let ssa = clamp(le.a * p.opacity * m, 0.0, 1.0);
    var bfx = vec4<f32>(0.0);
    var bx = vec4<f32>(0.0);
    var ban = vec4<f32>(0.0);
    let ana = clamp(lan.a * p.opacity * m, 0.0, 1.0);
    let tra = clamp(ltr.g * p.opacity * m, 0.0, 1.0);
    var btr = vec4<f32>(0.0);
    if (stack_extras()) {
        if (stack_trans()) {
            btr = textureLoad(src_trans, c, 0);
        }
        bfx = textureLoad(src_effects, c, 0);
        bx = textureLoad(src_extra, c, 0);
        ban = textureLoad(src_aniso, c, 0);
    }

    if (p.group != 0u) {
        // Into an empty folder: where nothing's under the layer yet it lays down as it is;
        // where something is, it blends with that. Coverage adds up as layers stack.
        let under = vec4<f32>(bc.a, textureLoad(src_cov, c, 0).xyz);
        let over = a + under * (vec4<f32>(1.0) - a);
        let keep = max(over, vec4<f32>(1e-5));
        let src_rgb = mix(sc, blend(p.mode, bc.rgb, sc), under.x);
        let src_mat = mix(sm, blend(p.mode, bm.xyz, sm), under.yzw);
        let rgb = (src_rgb * a.x + bc.rgb * under.x * (1.0 - a.x)) / keep.x;
        let mat = (src_mat * a.yzw + bm.xyz * under.yzw * (vec3<f32>(1.0) - a.yzw)) / keep.yzw;
        // Glow builds up the same way: its amount in the material's fourth channel, its
        // coverage in the coverage's, as a paint layer keeps them.
        let under_g = textureLoad(src_cov, c, 0).w;
        let over_g = ga + under_g * (1.0 - ga);
        let glow = (sg * ga + bm.w * under_g * (1.0 - ga)) / max(over_g, 1e-5);
        let over_x = xa + bx.g * (1.0 - xa);
        let alpha = (sx * xa + bx.r * bx.g * (1.0 - xa)) / max(over_x, 1e-5);
        textureStore(dst_color, c, vec4<f32>(rgb, over.x));
        textureStore(dst_mat, c, vec4<f32>(mat, glow));
        textureStore(dst_cov, c, vec4<f32>(over.yzw, over_g));
        if (!stack_extras()) {
            return;
        }
        let over_k = ka + bx.a * (1.0 - ka);
        let coat = (sk * ka + bx.b * bx.a * (1.0 - ka)) / max(over_k, 1e-5);
        textureStore(dst_extra, c, vec4<f32>(select(1.0, alpha, over_x > 0.0), over_x, coat, over_k));
        let over_s = sha + bfx.g * (1.0 - sha);
        let over_u = ssa + bfx.a * (1.0 - ssa);
        let sheen = (le.r * sha + bfx.r * bfx.g * (1.0 - sha)) / max(over_s, 1e-5);
        let sub = (le.b * ssa + bfx.b * bfx.a * (1.0 - ssa)) / max(over_u, 1e-5);
        textureStore(dst_effects, c, vec4<f32>(sheen, over_s, sub, over_u));
        let over_a = ana + ban.a * (1.0 - ana);
        let an = (lan.rgb * ana + ban.rgb * ban.a * (1.0 - ana)) / max(over_a, 1e-5);
        textureStore(dst_aniso, c, vec4<f32>(select(vec3<f32>(0.0, 0.5, 0.5), an, over_a > 0.0), over_a));
        let over_t = tra + btr.g * (1.0 - tra);
        let trans = (ltr.r * tra + btr.r * btr.g * (1.0 - tra)) / max(over_t, 1e-5);
        if (stack_trans()) {
            textureStore(dst_trans, c, vec4<f32>(trans, over_t, 0.0, 0.0));
        }
        return;
    }

    let rgb = mix(bc.rgb, blend(p.mode, bc.rgb, sc), a.x);
    let mat = mix(bm.xyz, blend(p.mode, bm.xyz, sm), a.yzw);
    textureStore(dst_color, c, vec4<f32>(rgb, mix(bc.a, sg, ga)));
    textureStore(dst_mat, c, vec4<f32>(mat, bm.w));
    if (!stack_extras()) {
        return;
    }
    // The stack keeps alpha in red and the coat in green.
    textureStore(dst_extra, c, vec4<f32>(mix(bx.r, sx, xa), mix(bx.g, sk, ka), 0.0, 0.0));
    // The stack keeps sheen in red and subsurface in green.
    textureStore(dst_effects, c, vec4<f32>(mix(bfx.r, le.r, sha), mix(bfx.g, le.b, ssa), 0.0, 0.0));
    textureStore(dst_aniso, c, vec4<f32>(mix(ban.rgb, lan.rgb, ana), 0.0));
    // And transmission in red.
    if (stack_trans()) {
        textureStore(dst_trans, c, vec4<f32>(mix(btr.r, ltr.r, tra), 0.0, 0.0, 0.0));
    }
}

struct ResolveParams {
    // How steep a height change reads in the normal map, per texel.
    normal_strength: f32,
    // 1 when the stack keeps alpha, effects and anisotropy; otherwise the maps for them are
    // 1x1 and already hold "solid, none, none".
    extras: f32,
    // While painting under a filter that reads round each texel: how many texels round the
    // stroke's tiles the maps can change (0: all of every tile listed), and tiles a side.
    near: f32,
    tiles: f32,
};

@group(0) @binding(9) var<uniform> r: ResolveParams;
// The tiles the stroke marked, when `near` is set.
@group(0) @binding(41) var<storage, read> marks: array<u32>;

// Whether the texel is close enough to the stroke to change. Past that, the steps under the
// filter only had the stack right as far as the filters over them read it.
fn near_stroke(c: vec2<i32>) -> bool {
    let d = i32(r.near);
    if (d <= 0) {
        return true;
    }
    let n = i32(r.tiles);
    let t = c / 256;
    let k = (d + 255) / 256;
    for (var dy = -k; dy <= k; dy++) {
        for (var dx = -k; dx <= k; dx++) {
            let tt = t + vec2<i32>(dx, dy);
            if (any(tt < vec2<i32>(0)) || any(tt >= vec2<i32>(n)) || marks[u32(tt.y * n + tt.x)] == 0u) {
                continue;
            }
            let lo = tt * 256;
            let off = max(max(lo - c, c - (lo + vec2<i32>(255))), vec2<i32>(0));
            if (max(off.x, off.y) <= d) {
                return true;
            }
        }
    }
    return false;
}
@group(0) @binding(10) var out_color: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(11) var out_mat: texture_storage_2d<rgba16float, write>;
@group(0) @binding(12) var out_normal: texture_storage_2d<rgba8unorm, write>;
// For each texel, the nearest texel inside a UV island (packed x | y << 16), so the maps are
// padded past island edges. A 1x1 texture stands in when the set has no islands worked out.
@group(0) @binding(13) var padding: texture_2d<u32>;
// Baked ambient occlusion, multiplied into the material's; one white texel when there's none.
@group(0) @binding(14) var baked_ao: texture_2d<f32>;
// A normal map baked from a high-poly model, which the painted height's normals are laid
// over; one flat texel when there's none.
@group(0) @binding(15) var baked_normal: texture_2d<f32>;
// The high-poly model's height over this one (0.5 level), added to the material's height;
// one level texel when there's none.
@group(0) @binding(19) var baked_height: texture_2d<f32>;
// The stack's alpha, and the alpha map written from it (red, 1 solid).
@group(0) @binding(23) var final_extra: texture_2d<f32>;
@group(0) @binding(24) var out_extra: texture_storage_2d<rgba8unorm, write>;
// Sheen and subsurface, and the map written from them (sheen red, subsurface green).
@group(0) @binding(28) var final_effects: texture_2d<f32>;
@group(0) @binding(29) var out_effects: texture_storage_2d<rgba8unorm, write>;
// Anisotropy and its grain's direction (doubled angle), and the map written from them.
@group(0) @binding(33) var final_aniso: texture_2d<f32>;
@group(0) @binding(34) var out_aniso: texture_storage_2d<rgba8unorm, write>;
// Transmission, written into the extra map's blue.
@group(0) @binding(45) var final_trans: texture_2d<f32>;

fn padded(c: vec2<i32>, dims: vec2<i32>) -> vec2<i32> {
    let cc = clamp(c, vec2<i32>(0), dims - vec2<i32>(1));
    if (any(vec2<i32>(textureDimensions(padding)) != dims)) {
        return cc;
    }
    let v = textureLoad(padding, cc, 0).r;
    if (v == 0xffffffffu) {
        return cc;
    }
    return vec2<i32>(i32(v & 0xffffu), i32(v >> 16u));
}

fn height_at(c: vec2<i32>, dims: vec2<i32>) -> f32 {
    return textureLoad(src_mat, padded(c, dims), 0).z;
}

@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) g: vec3<u32>) {
    let gid = vec3<u32>(work_texel(g), 0u);
    let udims = textureDimensions(out_color);
    if (gid.x >= udims.x || gid.y >= udims.y) {
        return;
    }
    let dims = vec2<i32>(udims);
    let c = vec2<i32>(gid.xy);
    if (!near_stroke(c)) {
        return;
    }
    let src_px = padded(c, dims);
    let col = textureLoad(src_color, src_px, 0);
    var mat = textureLoad(src_mat, src_px, 0);
    if (all(vec2<i32>(textureDimensions(baked_ao)) == dims)) {
        mat.w *= textureLoad(baked_ao, c, 0).r;
    }
    if (all(vec2<i32>(textureDimensions(baked_height)) == dims)) {
        // Into the height map only: the normal below comes from the painted height, and the
        // baked normal map already carries this shape.
        mat.z += textureLoad(baked_height, c, 0).r - 0.5;
    }
    // Alpha carries the glow: the viewport and exports read it as emission of this colour.
    textureStore(out_color, c, vec4<f32>(clamp(col.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(col.a, 0.0, 1.0)));
    textureStore(out_mat, c, clamp(mat, vec4<f32>(0.0), vec4<f32>(1.0)));
    if (r.extras > 0.5) {
        let fx = textureLoad(final_extra, src_px, 0);
        var ft = vec4<f32>(0.0);
        if (r.extras > 2.5) {
            ft = textureLoad(final_trans, src_px, 0);
        }
        textureStore(out_extra, c, vec4<f32>(clamp(fx.r, 0.0, 1.0), clamp(fx.g, 0.0, 1.0), clamp(ft.r, 0.0, 1.0), 1.0));
        let fe = textureLoad(final_effects, src_px, 0);
        textureStore(out_effects, c, vec4<f32>(clamp(fe.r, 0.0, 1.0), clamp(fe.g, 0.0, 1.0), 0.0, 1.0));
        let fa = textureLoad(final_aniso, src_px, 0);
        textureStore(out_aniso, c, vec4<f32>(clamp(fa.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
    }

    // Tangent-space normal, OpenGL convention (+Y points to the top of the image, as Godot
    // and Blender expect). Image rows run down, so the Y gradient flips sign.
    let dx = (height_at(c + vec2<i32>(1, 0), dims) - height_at(c - vec2<i32>(1, 0), dims)) * 0.5;
    let dy = (height_at(c + vec2<i32>(0, 1), dims) - height_at(c - vec2<i32>(0, 1), dims)) * 0.5;
    var n = normalize(vec3<f32>(-dx * r.normal_strength, dy * r.normal_strength, 1.0));
    if (all(vec2<i32>(textureDimensions(baked_normal)) == dims)) {
        // Whiteout blend: the slopes add, so painted detail sits on the baked shape.
        let b = textureLoad(baked_normal, c, 0).xyz * 2.0 - vec3<f32>(1.0);
        n = normalize(vec3<f32>(b.xy + n.xy, b.z * n.z));
    }
    // Alpha says whether the texel is inside a UV island (1) or padding past its edge (0), for
    // the viewport's parallax to stop at. Exports take only the normal's colour.
    let inside = select(0.0, 1.0, all(src_px == c) || any(vec2<i32>(textureDimensions(padding)) != dims));
    textureStore(out_normal, c, vec4<f32>(n * 0.5 + vec3<f32>(0.5), inside));
}
