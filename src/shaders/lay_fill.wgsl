// Writes a fill into a paint layer's own textures (see lay.wgsl): what the compositor has been
// laying from its settings each frame, once something needs the pixels themselves.

@group(0) @binding(0) var<uniform> q: LayConsts;
@group(0) @binding(1) var brush_colour: texture_2d<f32>;
@group(0) @binding(2) var brush_surface: texture_2d<f32>;
@group(0) @binding(3) var brush_sampler: sampler;
@group(0) @binding(4) var out_colour: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var out_mat: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_cov: texture_storage_2d<rgba8unorm, write>;
// The model's triangles at each texel (surface and view fills), the texture's own glow, sheen
// and subsurface, and the selection's reach (1x1 white without one).
@group(0) @binding(7) var triangles: texture_2d<f32>;
@group(0) @binding(8) var brush_effects: texture_2d<f32>;
@group(0) @binding(9) var selection: texture_2d<f32>;
// Alpha, effects, anisotropy and transmission, for a fill that lays any of them.
@group(0) @binding(10) var out_extra: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(11) var out_effects: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(12) var out_aniso: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(13) var out_trans: texture_storage_2d<rgba8unorm, write>;

fn lay_here(c: vec2<i32>, dims: vec2<u32>) -> LayTexel {
    var tri = 0u;
    if (u32(q.look.x) != 2u) {
        tri = lay_triangle_of(textureLoad(triangles, c, 0));
    }
    var sel = 1.0;
    if (q.tex2.z > 0.5) {
        sel = textureLoad(selection, min(c, vec2<i32>(textureDimensions(selection)) - vec2<i32>(1)), 0).r;
    }
    return lay_texel(c, vec2<i32>(dims), tri, sel, brush_colour, brush_surface, brush_effects, brush_sampler, q);
}

@compute @workgroup_size(8, 8)
fn lay_fill(@builtin(global_invocation_id) g: vec3<u32>) {
    let dims = textureDimensions(out_colour);
    if (g.x >= dims.x || g.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(g.xy);
    let t = lay_here(c, dims);
    textureStore(out_colour, c, t.colour);
    textureStore(out_mat, c, t.mat);
    textureStore(out_cov, c, t.cov);
}

@compute @workgroup_size(8, 8)
fn lay_fill_extras(@builtin(global_invocation_id) g: vec3<u32>) {
    let dims = textureDimensions(out_colour);
    if (g.x >= dims.x || g.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(g.xy);
    let t = lay_here(c, dims);
    textureStore(out_colour, c, t.colour);
    textureStore(out_mat, c, t.mat);
    textureStore(out_cov, c, t.cov);
    textureStore(out_extra, c, t.extra);
    textureStore(out_effects, c, t.effects);
    textureStore(out_aniso, c, t.aniso);
    textureStore(out_trans, c, t.trans);
}
