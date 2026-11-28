// Draws the model into its UV square the way the brush's fill pass does, each texel holding the
// number of the triangle it is drawn from, plus one (see `SurfaceSlot`). The earlier triangle
// wins where two lie over each other, so they are drawn last first: each range of the mesh's
// triangles is drawn from its end to its start, the last range first, and the instance is the
// sum of the numbers of its first and last triangle, which turns a triangle's place in the draw
// into its number.

@group(0) @binding(0) var<storage, read> vertices: array<f32>;
@group(0) @binding(1) var<storage, read> indices: array<u32>;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) tri: u32,
};

@vertex
fn vs(@builtin(vertex_index) i: u32, @builtin(instance_index) turn: u32) -> Out {
    let tri = turn - i / 3u;
    let at = indices[tri * 3u + i % 3u] * 12u;
    let uv = vec2<f32>(vertices[at + 6u], vertices[at + 7u]);
    var o: Out;
    o.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.tri = tri + 1u;
    return o;
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(f32(i.tri & 255u), f32((i.tri >> 8u) & 255u), f32((i.tri >> 16u) & 255u), f32(i.tri >> 24u)) / 255.0;
}
