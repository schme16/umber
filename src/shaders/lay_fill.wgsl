// Writes a fill into a paint layer's own textures (see lay.wgsl): what the compositor has been
// laying from its settings each frame, once something needs the pixels themselves.

struct LayParams {
    tex: vec4<f32>,
    shift: vec4<f32>,
    mat: vec4<f32>,
    channels: vec4<f32>,
    // The coverage it lays.
    opacity: vec4<f32>,
};

@group(0) @binding(0) var<uniform> q: LayParams;
@group(0) @binding(1) var brush_colour: texture_2d<f32>;
@group(0) @binding(2) var brush_surface: texture_2d<f32>;
@group(0) @binding(3) var brush_sampler: sampler;
@group(0) @binding(4) var out_colour: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var out_mat: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_cov: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn lay_fill(@builtin(global_invocation_id) g: vec3<u32>) {
    let dims = textureDimensions(out_colour);
    if (g.x >= dims.x || g.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(g.xy);
    let t = lay_texel(c, vec2<i32>(dims), brush_colour, brush_surface, brush_sampler, q.tex, q.shift, q.mat, q.channels, q.opacity.x);
    textureStore(out_colour, c, t.colour);
    textureStore(out_mat, c, t.mat);
    textureStore(out_cov, c, t.cov);
}
