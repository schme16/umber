// The model's triangle edges over it, drawn from the mesh's own buffers: no extra geometry. Each
// triangle is drawn again with its corners' barycentric weights, and keeps only the pixels
// within a line's width of its own edges, so a shared edge is drawn once, half from each side.

// The same block as viewport.wgsl's, which the buffer is laid out for.
struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    key_dir: vec4<f32>,
    fill_dir: vec4<f32>,
    params: vec4<f32>,
    misc: vec4<f32>,
    key_col: vec4<f32>,
    fill_col: vec4<f32>,
    rim_col: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    env: vec4<f32>,
    env_rot: vec4<f32>,
    shadow: vec4<f32>,
    flat: vec4<f32>,    // flat view: clip position of UV (0, 0), clip size of the square
    sh: array<vec4<f32>, 9>,
    ibl: vec4<f32>,     // z: how strongly the edges show
};

@group(0) @binding(0) var<uniform> g: Globals;
// Twelve floats a vertex (position, normal, uv, tangent), and the triangles' indices.
@group(1) @binding(0) var<storage, read> verts: array<f32>;
@group(1) @binding(1) var<storage, read> indices: array<u32>;

struct WireOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) bary: vec3<f32>,
};

fn corner(vi: u32) -> vec3<f32> {
    let k = vi % 3u;
    return vec3<f32>(f32(k == 0u), f32(k == 1u), f32(k == 2u));
}

@vertex
fn vs_wire(@builtin(vertex_index) vi: u32) -> WireOut {
    let b = indices[vi] * 12u;
    var o: WireOut;
    o.clip = g.view_proj * vec4<f32>(verts[b], verts[b + 1u], verts[b + 2u], 1.0);
    o.bary = corner(vi);
    return o;
}

/// The same triangles on the texture laid flat. The instance says which UDIM tile (1001 is 0)
/// they're drawn in, so tiles lie side by side, the rows going up.
@vertex
fn vs_wire_flat(@builtin(vertex_index) vi: u32, @builtin(instance_index) tile: u32) -> WireOut {
    let b = indices[vi] * 12u;
    var o: WireOut;
    let origin = vec2<f32>(f32(tile % 10u), -f32(tile / 10u));
    o.clip = vec4<f32>(g.flat.xy + (vec2<f32>(verts[b + 6u], verts[b + 7u]) + origin) * g.flat.zw, 0.4, 1.0);
    o.bary = corner(vi);
    return o;
}

@fragment
fn fs_wire(i: WireOut) -> @location(0) vec4<f32> {
    let w = fwidth(i.bary);
    // Pixels to the nearest edge.
    let d = min(min(i.bary.x / max(w.x, 1e-6), i.bary.y / max(w.y, 1e-6)), i.bary.z / max(w.z, 1e-6));
    // Triangles smaller than a few pixels would only turn the model to a haze: fade them out.
    let fade = 1.0 - smoothstep(0.2, 0.45, max(w.x, max(w.y, w.z)));
    // A light line with a dark rim, so it reads on bright paint and on dark.
    let core = 1.0 - smoothstep(0.4, 1.1, d);
    let rim = (1.0 - smoothstep(1.1, 2.2, d)) * 0.5;
    let a = max(core, rim);
    if (a * fade * g.ibl.z < 0.004) {
        discard;
    }
    return vec4<f32>(vec3<f32>(core / max(a, 1e-4)), a * fade * g.ibl.z);
}
