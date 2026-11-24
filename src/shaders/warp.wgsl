// What the Warp filter pushes, shared by the filter pass (a warp that moves everything under
// it) and the layer blend (a warp that moves each layer's paint and leaves its mask be). Put in
// front of both shaders; each has its own `padded` and `island` for `keep_to_island`.

fn warp_hash(q: vec2<i32>, seed: u32) -> f32 {
    var h = bitcast<u32>(q.x) * 374761393u + bitcast<u32>(q.y) * 668265263u + seed * 2246822519u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0xffffffu) / 16777215.0;
}

// Smooth value noise, 0..1, tiling every `period` cells so the warp meets itself at the
// texture's edges.
fn warp_noise(x: vec2<f32>, period: i32, seed: u32) -> f32 {
    let i = vec2<i32>(floor(x));
    let f = fract(x);
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let w = vec2<i32>(period);
    let a = warp_hash(i % w, seed);
    let b = warp_hash((i + vec2<i32>(1, 0)) % w, seed);
    let c = warp_hash((i + vec2<i32>(0, 1)) % w, seed);
    let d = warp_hash((i + vec2<i32>(1, 1)) % w, seed);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Three octaves, -1..1, `scale` blobs across the texture.
fn warp_fbm(uv: vec2<f32>, scale: f32, seed: u32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var period = max(i32(round(scale)), 1);
    for (var o = 0u; o < 3u; o++) {
        sum += amp * (warp_noise(uv * f32(period), period, seed + o * 101u) * 2.0 - 1.0);
        amp *= 0.5;
        period *= 2;
    }
    return sum / 0.875;
}

// The noise push at a texel, -1..1 each way; times the amount, in texels.
fn warp_by_noise(c: vec2<i32>, dims: vec2<i32>, scale: f32, seed: u32) -> vec2<f32> {
    let uv = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(dims);
    return vec2<f32>(warp_fbm(uv, scale, seed), warp_fbm(uv, scale, seed + 7919u));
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
