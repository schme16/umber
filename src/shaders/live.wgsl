// Live materials: the two that show most at each texel, and how much of each (see live.rs). One
// dispatch per layer, bottom first, over the tiles the composite worked on. Each texel holds two
// halves of 16 bits, the one showing more in the low half: the live material in its top 4 bits
// and how much of it shows in its low 12. Every layer laid over covers some of both; a live
// layer adds to its own material where the texel has it, or else takes the place of the one
// showing less, if it shows more than that. Two a texel, so where a stroke of one material
// meets another the view knows how much of each shows on both sides and draws one edge.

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
    locals: array<vec4<u32>, 4>,
};

@group(0) @binding(0) var<uniform> p: StepParams;
@group(0) @binding(1) var layer_color: texture_2d<f32>;
@group(0) @binding(2) var mask: texture_2d<f32>;
@group(0) @binding(3) var folder_mask: texture_2d<f32>;
@group(0) @binding(4) var live: texture_storage_2d<r32uint, read_write>;
@group(0) @binding(5) var<storage, read> work_tiles: array<u32>;
// Which of its own materials each texel of a paint layer shows (see live.rs).
@group(0) @binding(6) var layer_ids: texture_2d<u32>;
// For every texel, the nearest one the UVs cover (see composite.wgsl): texels past an island's
// edge take what shows there, so the view can blend the live material across them smoothly.
@group(0) @binding(7) var padding: texture_2d<u32>;

fn padded(c: vec2<i32>, dims: vec2<i32>) -> vec2<i32> {
    if (any(vec2<i32>(textureDimensions(padding)) != dims)) {
        return c;
    }
    let v = textureLoad(padding, c, 0).r;
    if (v == 0xffffffffu) {
        return c;
    }
    return vec2<i32>(i32(v & 0xffffu), i32(v >> 16u));
}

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
    let src_at = padded(c, vec2<i32>(dims));
    let at_from = vec2<u32>(src_at);
    var cov = p.fill_cov;
    var lid = p.id;
    if (p.kind == 1u || p.kind == 3u) {
        cov = textureLoad(layer_color, src_at, 0).a;
    }
    if (p.kind == 3u) {
        let local = textureLoad(layer_ids, src_at, 0).r;
        lid = 0u;
        for (var k = 0u; k < 16u; k++) {
            if (local != 0u && p.locals[k >> 2u][k & 3u] == local) {
                lid = k + 1u;
            }
        }
    }
    let md = textureDimensions(mask);
    var m = textureLoad(mask, vec2<i32>(at_from * md / dims), 0).r;
    if (p.mask_invert != 0u) {
        m = 1.0 - m;
    }
    let fd = textureDimensions(folder_mask);
    var fm = textureLoad(folder_mask, vec2<i32>(at_from * fd / dims), 0).r;
    if (p.folder_mask_invert != 0u) {
        fm = 1.0 - fm;
    }
    let a = clamp(cov * p.opacity * m * fm, 0.0, 1.0);
    let was = textureLoad(live, c).r;
    var ia = (was >> 12u) & 15u;
    var wa = f32(was & 0xfffu) / 4095.0 * (1.0 - a);
    var ib = was >> 28u;
    var wb = f32((was >> 16u) & 0xfffu) / 4095.0 * (1.0 - a);
    if (lid != 0u && a > 0.0) {
        if (lid == ia) {
            wa += a;
        } else if (lid == ib) {
            wb += a;
        } else if (wb <= wa && a >= wb) {
            ib = lid;
            wb = a;
        } else if (wa < wb && a >= wa) {
            ia = lid;
            wa = a;
        }
    }
    textureStore(live, c, vec4<u32>(live_pack(ia, wa, ib, wb), 0u, 0u, 0u));
}

fn live_half(id: u32, w: f32) -> u32 {
    let q = u32(round(clamp(w, 0.0, 1.0) * 4095.0));
    return select((id << 12u) | q, 0u, q == 0u || id == 0u);
}

/// Both materials into one texel, the one showing more in the low half.
fn live_pack(ia: u32, wa: f32, ib: u32, wb: f32) -> u32 {
    let a = live_half(ia, wa);
    let b = live_half(ib, wb);
    if (wb > wa) {
        return b | (a << 16u);
    }
    return a | (b << 16u);
}
