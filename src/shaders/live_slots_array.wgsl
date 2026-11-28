// The live materials' textures as two arrays, one entry each, every one at its own size, for
// devices that can bind arrays of textures (see live.rs). Slot `id` is the material the live map
// calls `id + 1`.
@group(1) @binding(12) var live_c: binding_array<texture_2d<f32>, LIVE_N>;
@group(1) @binding(13) var live_s: binding_array<texture_2d<f32>, LIVE_N>;

fn live_one(id: u32, at: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LiveInk {
    var k: LiveInk;
    k.colour = textureSampleGrad(live_c[id], samp, at, dx, dy);
    let g = live_surface_grad(vec2<f32>(textureDimensions(live_s[id])), dx, dy);
    k.surface = textureSampleGrad(live_s[id], samp, at, dx * g, dy * g);
    return k;
}
