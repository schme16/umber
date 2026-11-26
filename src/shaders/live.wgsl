// Live materials: which one shows most at each texel, and how much (see live.rs). One dispatch
// per layer, bottom first, over the tiles the composite worked on. Each texel holds the live
// material in its top 8 bits and how much of it shows in its low 16; every layer laid over
// covers some of it, and a live layer showing more than what's under it takes the texel.

struct StepParams {
    kind: u32,      // 0 clear, 1 paint layer, 2 fill layer, 3 paint layer with materials of its own
    id: u32,        // the layer's live material, 0 for none
    opacity: f32,
    mask_invert: u32,
    folder_mask_invert: u32,
    fill_cov: f32,
    _pad0: u32,
    _pad1: u32,
    // A paint layer's own materials: for each live material, the layer's id for it (0 none).
    locals: vec4<u32>,
};

@group(0) @binding(0) var<uniform> p: StepParams;
@group(0) @binding(1) var layer_color: texture_2d<f32>;
@group(0) @binding(2) var mask: texture_2d<f32>;
@group(0) @binding(3) var folder_mask: texture_2d<f32>;
@group(0) @binding(4) var live: texture_storage_2d<r32uint, read_write>;
@group(0) @binding(5) var<storage, read> work_tiles: array<u32>;
// Which of its own materials each texel of a paint layer shows (see live.rs).
@group(0) @binding(6) var layer_ids: texture_2d<u32>;

@compute @workgroup_size(8, 8)
fn live_step(@builtin(global_invocation_id) g: vec3<u32>) {
    let t = work_tiles[g.z];
    let at = vec2<u32>(t & 0xffffu, t >> 16u) * 256u + g.xy;
    let dims = textureDimensions(live);
    if (at.x >= dims.x || at.y >= dims.y) {
        return;
    }
    let c = vec2<i32>(at);
    if (p.kind == 0u) {
        textureStore(live, c, vec4<u32>(0u));
        return;
    }
    var cov = p.fill_cov;
    var lid = p.id;
    if (p.kind == 1u || p.kind == 3u) {
        cov = textureLoad(layer_color, c, 0).a;
    }
    if (p.kind == 3u) {
        let local = textureLoad(layer_ids, c, 0).r;
        lid = 0u;
        for (var k = 0u; k < 4u; k++) {
            if (local != 0u && p.locals[k] == local) {
                lid = k + 1u;
            }
        }
    }
    let md = textureDimensions(mask);
    var m = textureLoad(mask, vec2<i32>(at * md / dims), 0).r;
    if (p.mask_invert != 0u) {
        m = 1.0 - m;
    }
    let fd = textureDimensions(folder_mask);
    var fm = textureLoad(folder_mask, vec2<i32>(at * fd / dims), 0).r;
    if (p.folder_mask_invert != 0u) {
        fm = 1.0 - fm;
    }
    let a = clamp(cov * p.opacity * m * fm, 0.0, 1.0);
    let was = textureLoad(live, c).r;
    var id = was >> 24u;
    var w = f32(was & 0xffffu) / 65535.0 * (1.0 - a);
    if (lid != 0u && a > 0.0 && a >= w) {
        id = lid;
        w = a;
    }
    if (w <= 0.0) {
        id = 0u;
    }
    textureStore(live, c, vec4<u32>((id << 24u) | u32(round(clamp(w, 0.0, 1.0) * 65535.0)), 0u, 0u, 0u));
}
