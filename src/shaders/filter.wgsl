// Filter layers: one step of the layer stack that changes what's under it rather than laying
// paint on. It reads the stack so far (one accumulator) and writes it changed into the other,
// as a layer's blend does, so it can sit anywhere in the stack or inside a folder.
//
// Blur and sharpen blur in two passes: `blur_across` blurs along rows into the scratch
// textures, then `apply` blurs those down the columns and lays the result on. Every sample
// goes through the padding map, so a blur near an island's edge takes in the island's own
// texels and not the empty space round it, and the island map, so it leaves out texels of
// other islands that sit close by in the layout. A warp keeps to its island the same way.
//
// Inside a folder that blends as one, the stack keeps how much of each channel is covered;
// blurs then weigh each texel by that, so paint spreads out instead of darkening at its edges.

struct FilterParams {
    channels: vec4<f32>,   // colour, roughness, metal, height changed (0 or 1)
    levels: vec4<f32>,     // shadows, highlights, midtones (1/gamma), unused
    hsv: vec4<f32>,        // hue (turns), saturation, brightness, unused
    kind: u32,             // 0 blur, 1 sharpen, 2 levels, 3 hue and saturation, 4 warp
    group: u32,            // building a folder that blends as one
    extras: u32,           // 1: the stack keeps alpha, effects and anisotropy
    mask_invert: u32,
    folder_mask_invert: u32,
    opacity: f32,
    radius: f32,           // blur and sharpen: texels
    amount: f32,           // sharpen: strength; warp: texels
    scale: f32,            // warp: noise blobs across the texture
    seed: u32,
    by_height: u32,        // warp along the height's slopes
    _pad: u32,
};

@group(0) @binding(0) var<uniform> p: FilterParams;
@group(0) @binding(1) var src_color: texture_2d<f32>;
@group(0) @binding(2) var src_mat: texture_2d<f32>;
// A folder being built: how much of rough, metal, height and glow is covered. A 1x1 stand-in
// otherwise.
@group(0) @binding(3) var src_cov: texture_2d<f32>;
@group(0) @binding(4) var src_extra: texture_2d<f32>;
@group(0) @binding(5) var src_effects: texture_2d<f32>;
@group(0) @binding(6) var src_aniso: texture_2d<f32>;
@group(0) @binding(7) var dst_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var dst_mat: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var dst_cov: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var dst_extra: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(11) var dst_effects: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(12) var dst_aniso: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(13) var mask: texture_2d<f32>;
@group(0) @binding(14) var folder_mask: texture_2d<f32>;
@group(0) @binding(15) var padding: texture_2d<u32>;
// The stack blurred along its rows, weighted by coverage: colour (rgb times its coverage, then
// the coverage), material (times coverage), and coverage. Read by `apply`, written by
// `blur_across`. 1x1 stand-ins for filters that don't blur.
@group(0) @binding(16) var half_color: texture_2d<f32>;
@group(0) @binding(17) var half_mat: texture_2d<f32>;
@group(0) @binding(18) var half_cov: texture_2d<f32>;
@group(0) @binding(19) var half_color_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(20) var half_mat_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(21) var half_cov_out: texture_storage_2d<rgba16float, write>;
// Which UV island covers each texel (0 where none does); a 1x1 stand-in before the mesh's
// islands are worked out.
@group(0) @binding(22) var islands: texture_2d<u32>;
@group(0) @binding(40) var<storage, read> work_tiles: array<u32>;

fn work_texel(g: vec3<u32>) -> vec2<u32> {
    let t = work_tiles[g.z];
    return vec2<u32>(t & 0xffffu, t >> 16u) * 256u + g.xy;
}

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

// The island a (padded) texel belongs to; 0 when there's no island map.
fn island(q: vec2<i32>, dims: vec2<i32>) -> u32 {
    if (any(vec2<i32>(textureDimensions(islands)) != dims)) {
        return 0u;
    }
    return textureLoad(islands, q, 0).r;
}

// A texel of the stack: colour, material, and how much of colour, rough, metal and height is
// covered (all of it, outside a folder being built).
struct Px {
    col: vec3<f32>,
    mat: vec3<f32>,
    cov: vec4<f32>,
};

fn load_px(q: vec2<i32>) -> Px {
    var s: Px;
    let c = textureLoad(src_color, q, 0);
    s.col = c.rgb;
    s.mat = textureLoad(src_mat, q, 0).xyz;
    s.cov = vec4<f32>(1.0);
    if (p.group != 0u) {
        s.cov = vec4<f32>(c.a, textureLoad(src_cov, q, 0).xyz);
    }
    return s;
}

// Taps each side of the centre, and how far apart: past 24 texels the taps spread out, so a
// wide blur costs no more than a 24-texel one.
fn taps() -> i32 {
    return i32(clamp(ceil(p.radius), 1.0, 24.0));
}

fn weight(off: f32) -> f32 {
    let sigma = max(p.radius * 0.5, 0.5);
    return exp(-0.5 * (off * off) / (sigma * sigma));
}

@compute @workgroup_size(8, 8)
fn blur_across(@builtin(global_invocation_id) g: vec3<u32>) {
    let gid = work_texel(g);
    let udims = textureDimensions(src_color);
    if (gid.x >= udims.x || gid.y >= udims.y) {
        return;
    }
    let dims = vec2<i32>(udims);
    let c = vec2<i32>(gid);
    let n = taps();
    let spacing = max(p.radius, 1.0) / f32(n);
    let own = island(padded(c, dims), dims);
    let keep = own != 0u;
    var col = vec4<f32>(0.0);
    var mat = vec3<f32>(0.0);
    var cov = vec4<f32>(0.0);
    var total = 0.0;
    for (var k = -n; k <= n; k++) {
        let off = round(f32(k) * spacing);
        let q = padded(c + vec2<i32>(i32(off), 0), dims);
        if (keep && k != 0 && textureLoad(islands, q, 0).r != own) {
            continue;
        }
        let w = weight(off);
        let s = load_px(q);
        col += w * vec4<f32>(s.col * s.cov.x, s.cov.x);
        mat += w * s.mat * s.cov.yzw;
        cov += w * s.cov;
        total += w;
    }
    textureStore(half_color_out, c, col / total);
    textureStore(half_mat_out, c, vec4<f32>(mat / total, 0.0));
    if (p.group != 0u) {
        textureStore(half_cov_out, c, cov / total);
    }
}

// The rows' blur blurred down the columns: the stack blurred both ways.
fn blurred(c: vec2<i32>, dims: vec2<i32>) -> Px {
    let n = taps();
    let spacing = max(p.radius, 1.0) / f32(n);
    let own = island(padded(c, dims), dims);
    let keep = own != 0u;
    var col = vec4<f32>(0.0);
    var mat = vec3<f32>(0.0);
    var cov = vec4<f32>(0.0);
    var total = 0.0;
    for (var k = -n; k <= n; k++) {
        let off = round(f32(k) * spacing);
        let q = padded(c + vec2<i32>(0, i32(off)), dims);
        if (keep && k != 0 && textureLoad(islands, q, 0).r != own) {
            continue;
        }
        let w = weight(off);
        col += w * textureLoad(half_color, q, 0);
        mat += w * textureLoad(half_mat, q, 0).xyz;
        if (p.group != 0u) {
            cov += w * textureLoad(half_cov, q, 0);
        }
        total += w;
    }
    col /= total;
    mat /= total;
    var s: Px;
    s.cov = vec4<f32>(1.0);
    if (p.group != 0u) {
        s.cov = vec4<f32>(col.a, (cov / total).yzw);
    }
    s.col = col.rgb / max(s.cov.x, 1e-4);
    s.mat = mat / max(s.cov.yzw, vec3<f32>(1e-4));
    return s;
}

fn level(x: vec3<f32>) -> vec3<f32> {
    let lo = p.levels.x;
    let hi = max(p.levels.y, lo + 0.01);
    let t = clamp((x - vec3<f32>(lo)) / (hi - lo), vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(t, vec3<f32>(1.0 / max(p.levels.z, 0.01)));
}

fn hue_saturation(c: vec3<f32>) -> vec3<f32> {
    var rgb = c;
    if (p.hsv.x != 0.0) {
        // Rodrigues' rotation about the grey axis, as a layer's own colour adjustment.
        let k = vec3<f32>(0.57735);
        let a = p.hsv.x * 6.2831853;
        rgb = rgb * cos(a) + cross(k, rgb) * sin(a) + k * dot(k, rgb) * (1.0 - cos(a));
    }
    let grey = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgb = mix(vec3<f32>(grey), rgb, p.hsv.y) + vec3<f32>(p.hsv.z);
    return clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn hash(q: vec2<i32>, seed: u32) -> f32 {
    var h = bitcast<u32>(q.x) * 374761393u + bitcast<u32>(q.y) * 668265263u + seed * 2246822519u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0xffffffu) / 16777215.0;
}

// Smooth value noise, 0..1, tiling every `period` cells so the warp meets itself at the
// texture's edges.
fn noise(x: vec2<f32>, period: i32, seed: u32) -> f32 {
    let i = vec2<i32>(floor(x));
    let f = fract(x);
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let w = vec2<i32>(period);
    let a = hash(i % w, seed);
    let b = hash((i + vec2<i32>(1, 0)) % w, seed);
    let c = hash((i + vec2<i32>(0, 1)) % w, seed);
    let d = hash((i + vec2<i32>(1, 1)) % w, seed);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Three octaves, -1..1.
fn fbm(uv: vec2<f32>, seed: u32) -> f32 {
    let base = max(i32(round(p.scale)), 1);
    var sum = 0.0;
    var amp = 0.5;
    var period = base;
    for (var o = 0u; o < 3u; o++) {
        sum += amp * (noise(uv * f32(period), period, seed + o * 101u) * 2.0 - 1.0);
        amp *= 0.5;
        period *= 2;
    }
    return sum / 0.875;
}

// How far the warp pushes this texel's lookup, in texels.
fn warp_offset(c: vec2<i32>, dims: vec2<i32>) -> vec2<f32> {
    if (p.by_height != 0u) {
        // Downhill along the height under it, so detail slides off the bumps into the dents.
        let e = max(i32(round(f32(dims.x) / 1024.0)), 1);
        let hx = textureLoad(src_mat, padded(c + vec2<i32>(e, 0), dims), 0).z - textureLoad(src_mat, padded(c - vec2<i32>(e, 0), dims), 0).z;
        let hy = textureLoad(src_mat, padded(c + vec2<i32>(0, e), dims), 0).z - textureLoad(src_mat, padded(c - vec2<i32>(0, e), dims), 0).z;
        // A height step of a tenth across the gap pushes the full amount.
        return clamp(vec2<f32>(hx, hy) * 5.0, vec2<f32>(-1.0), vec2<f32>(1.0)) * p.amount;
    }
    let uv = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(dims);
    return vec2<f32>(fbm(uv, p.seed), fbm(uv, p.seed + 7919u)) * p.amount;
}

// How far along its push a warp can look and stay on texel `c`'s own island: all of it, or
// the longest of a half, a quarter or an eighth that does, or none. So paint near a seam
// smears along its own piece instead of fetching the colour of the piece next to it.
fn keep_to_island(c: vec2<i32>, push: vec2<f32>, dims: vec2<i32>) -> vec2<f32> {
    let own = island(padded(c, dims), dims);
    let start = vec2<f32>(c) + vec2<f32>(0.5);
    var t = 1.0;
    for (var k = 0; k < 4; k++) {
        if (island(padded(vec2<i32>(floor(start + push * t)), dims), dims) == own) {
            return push * t;
        }
        t *= 0.5;
    }
    return vec2<f32>(0.0);
}

// The stack at a point between texels, blended from the four round it that are on island
// `own` (all four, with no island map).
fn bilinear(at: vec2<f32>, dims: vec2<i32>, own: u32) -> Px {
    let x = at - vec2<f32>(0.5);
    let i = vec2<i32>(floor(x));
    let f = fract(x);
    var s: Px;
    s.col = vec3<f32>(0.0);
    s.mat = vec3<f32>(0.0);
    s.cov = vec4<f32>(0.0);
    var total = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let q = padded(i + o, dims);
        if (island(q, dims) != own) {
            continue;
        }
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let t = load_px(q);
        s.col += w * t.col;
        s.mat += w * t.mat;
        s.cov += w * t.cov;
        total += w;
    }
    if (total <= 0.0) {
        return load_px(padded(vec2<i32>(floor(at)), dims));
    }
    s.col /= total;
    s.mat /= total;
    s.cov /= total;
    return s;
}

@compute @workgroup_size(8, 8)
fn apply(@builtin(global_invocation_id) g: vec3<u32>) {
    let gid = work_texel(g);
    let udims = textureDimensions(src_color);
    if (gid.x >= udims.x || gid.y >= udims.y) {
        return;
    }
    let dims = vec2<i32>(udims);
    let c = vec2<i32>(gid);
    let raw_col = textureLoad(src_color, c, 0);
    let raw_mat = textureLoad(src_mat, c, 0);
    let o = load_px(c);
    var f = o;
    // Where alpha, effects and anisotropy come from: here, or where the warp looks.
    var look = c;
    switch p.kind {
        case 0u: {
            f = blurred(c, dims);
        }
        case 1u: {
            // Unsharp mask: push each texel away from its blurred surroundings.
            let b = blurred(c, dims);
            f.col = clamp(o.col + p.amount * (o.col - b.col), vec3<f32>(0.0), vec3<f32>(1.0));
            f.mat = clamp(o.mat + p.amount * (o.mat - b.mat), vec3<f32>(0.0), vec3<f32>(1.0));
        }
        case 2u: {
            f.col = level(o.col);
            f.mat = level(o.mat);
        }
        case 3u: {
            f.col = hue_saturation(o.col);
        }
        default: {
            let at = vec2<f32>(c) + vec2<f32>(0.5) + keep_to_island(c, warp_offset(c, dims), dims);
            f = bilinear(at, dims, island(padded(c, dims), dims));
            look = padded(vec2<i32>(floor(at)), dims);
        }
    }

    let md = textureDimensions(mask);
    var m = textureLoad(mask, vec2<i32>(gid * md / udims), 0).r;
    if (p.mask_invert != 0u) {
        m = 1.0 - m;
    }
    let fd = textureDimensions(folder_mask);
    var fm = textureLoad(folder_mask, vec2<i32>(gid * fd / udims), 0).r;
    if (p.folder_mask_invert != 0u) {
        fm = 1.0 - fm;
    }
    let t = clamp(p.opacity * m * fm, 0.0, 1.0) * p.channels;

    let col = mix(o.col, f.col, t.x);
    let mat = mix(o.mat, f.mat, t.yzw);
    if (p.group != 0u) {
        // Coverage moves with what's filtered (a blur spreads paint out).
        let cov = mix(o.cov, f.cov, t);
        textureStore(dst_color, c, vec4<f32>(col, cov.x));
        textureStore(dst_mat, c, vec4<f32>(mat, raw_mat.w));
        textureStore(dst_cov, c, vec4<f32>(cov.yzw, textureLoad(src_cov, c, 0).w));
    } else {
        // Alpha keeps the glow, the material's fourth channel the occlusion: both as they were.
        textureStore(dst_color, c, vec4<f32>(col, raw_col.a));
        textureStore(dst_mat, c, vec4<f32>(mat, raw_mat.w));
    }
    if (p.extras == 0u) {
        return;
    }
    // Alpha, effects and anisotropy go with the colour when a warp moves it; the others leave
    // them be.
    let q = select(c, look, t.x > 0.0 && p.kind == 4u);
    let ex = textureLoad(src_extra, c, 0);
    let ef = textureLoad(src_effects, c, 0);
    let an = textureLoad(src_aniso, c, 0);
    textureStore(dst_extra, c, mix(ex, textureLoad(src_extra, q, 0), t.x));
    textureStore(dst_effects, c, mix(ef, textureLoad(src_effects, q, 0), t.x));
    textureStore(dst_aniso, c, mix(an, textureLoad(src_aniso, q, 0), t.x));
}
