// The live materials' textures as four pairs, for devices that can't bind an array of textures
// (see live.rs and live_slots_array.wgsl). Slot `id` is the material the live map calls `id + 1`.
@group(1) @binding(12) var live_c0: texture_2d<f32>;
@group(1) @binding(13) var live_s0: texture_2d<f32>;
@group(1) @binding(14) var live_c1: texture_2d<f32>;
@group(1) @binding(15) var live_s1: texture_2d<f32>;
@group(1) @binding(16) var live_c2: texture_2d<f32>;
@group(1) @binding(17) var live_s2: texture_2d<f32>;
@group(1) @binding(18) var live_c3: texture_2d<f32>;
@group(1) @binding(19) var live_s3: texture_2d<f32>;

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
