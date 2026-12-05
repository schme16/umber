// Mesh bakes: ambient occlusion, curvature, thickness and world normals per texel.
//
// The model is drawn from many directions round it. Each view keeps the nearest and farthest
// depth and the world normal there. For every texel of the UV layout (its world position and
// normal drawn first), each view then adds to its tally: whether the texel can be seen from
// that side (occlusion), how deep the model is along that line (thickness) and how fast the
// normal turns there on screen (curvature, which catches hard edges low-poly models have).

struct Bake {
    view_proj: mat4x4<f32>,
    // Towards the viewer, and the view's pixel size in model units.
    dir: vec4<f32>,
    // Model diameter, view resolution, curvature reach in pixels, unused.
    misc: vec4<f32>,
    // The view's right and up axes in the world.
    right: vec4<f32>,
    up: vec4<f32>,
};

@group(0) @binding(0) var<uniform> b: Bake;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

// ---------------------------------------------------------------- the UV layout

struct UvOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

@vertex
fn vs_layout(v: VsIn) -> UvOut {
    var o: UvOut;
    o.clip = vec4<f32>(v.uv.x * 2.0 - 1.0, 1.0 - v.uv.y * 2.0, 0.0, 1.0);
    o.world = v.pos;
    o.normal = v.normal;
    return o;
}

struct LayoutOut {
    @location(0) pos: vec4<f32>,
    @location(1) normal: vec4<f32>,
};

@fragment
fn fs_layout(i: UvOut) -> LayoutOut {
    var o: LayoutOut;
    o.pos = vec4<f32>(i.world, 1.0);
    o.normal = vec4<f32>(normalize(i.normal), 1.0);
    return o;
}

// ---------------------------------------------------------------- one view

struct ViewOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

@vertex
fn vs_view(v: VsIn) -> ViewOut {
    var o: ViewOut;
    o.clip = b.view_proj * vec4<f32>(v.pos, 1.0);
    o.normal = v.normal;
    return o;
}

@fragment
fn fs_view(i: ViewOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var n = normalize(i.normal);
    if (!front) {
        n = -n;
    }
    return vec4<f32>(n, 1.0);
}

// Depth only, for the far side.
@fragment
fn fs_far(i: ViewOut) {
}

// ---------------------------------------------------------------- curvature in the view

@group(0) @binding(1) var view_normal: texture_2d<f32>;
@group(0) @binding(2) var view_near: texture_depth_2d;
@group(0) @binding(3) var view_curv: texture_storage_2d<r32float, write>;

const UNKNOWN: f32 = 100.0;

/// How fast the normal turns across a pixel's neighbourhood: positive over convex edges,
/// negative in creases, scaled so a right-angled edge reaches 1.
@compute @workgroup_size(8, 8)
fn curvature(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(view_normal));
    let q = vec2<i32>(gid.xy);
    if (q.x >= size.x || q.y >= size.y) {
        return;
    }
    let reach = i32(b.misc.z);
    let n0 = textureLoad(view_normal, q, 0);
    if (n0.a < 0.5) {
        textureStore(view_curv, q, vec4<f32>(0.0));
        return;
    }
    let d0 = textureLoad(view_near, q, 0);
    // Further than this in depth is another surface behind, not the same one turning.
    let gap = b.dir.w * f32(reach) * 4.0 / (b.misc.x * 2.0);
    var sum = 0.0;
    var count = 0.0;
    for (var axis = 0; axis < 2; axis++) {
        let step = select(vec2<i32>(0, reach), vec2<i32>(reach, 0), axis == 0);
        let a = clamp(q + step, vec2<i32>(0), size - vec2<i32>(1));
        let c = clamp(q - step, vec2<i32>(0), size - vec2<i32>(1));
        let na = textureLoad(view_normal, a, 0);
        let nc = textureLoad(view_normal, c, 0);
        // At a silhouette this view can't tell how the surface turns: say so, rather than
        // calling it flat.
        if (na.a < 0.5 || nc.a < 0.5) {
            textureStore(view_curv, q, vec4<f32>(UNKNOWN));
            return;
        }
        if (abs(textureLoad(view_near, a, 0) - d0) > gap || abs(textureLoad(view_near, c, 0) - d0) > gap) {
            textureStore(view_curv, q, vec4<f32>(UNKNOWN));
            return;
        }
        // Screen x runs along the view's right axis; screen rows run down its up axis.
        let along = select(-b.up.xyz, b.right.xyz, axis == 0);
        sum += dot(na.xyz - nc.xyz, along);
        count += 1.0;
    }
    textureStore(view_curv, q, vec4<f32>(select(0.0, sum / count, count > 0.0), 0.0, 0.0, 0.0));
}

// ---------------------------------------------------------------- each texel's tally

@group(0) @binding(4) var layout_pos: texture_2d<f32>;
@group(0) @binding(5) var layout_normal: texture_2d<f32>;
@group(0) @binding(6) var view_far: texture_depth_2d;
@group(0) @binding(7) var view_curv_read: texture_2d<f32>;
// Per texel: seen, could be seen, thickness sum, thickness count; curvature sum, its weight,
// and seen and could be seen again for the normal's other side (models whose normals point
// inwards bake the same).
@group(0) @binding(8) var<storage, read_write> tally: array<vec4<f32>>;

@compute @workgroup_size(8, 8)
fn gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = textureDimensions(layout_pos);
    if (gid.x >= size.x || gid.y >= size.y) {
        return;
    }
    let t = vec2<i32>(gid.xy);
    let p = textureLoad(layout_pos, t, 0);
    if (p.w < 0.5) {
        return;
    }
    let n = normalize(textureLoad(layout_normal, t, 0).xyz);
    let facing = dot(n, b.dir.xyz);
    let i = (gid.y * size.x + gid.x) * 2u;
    let clip = b.view_proj * vec4<f32>(p.xyz, 1.0);
    let res = b.misc.y;
    let px = vec2<i32>(floor(vec2<f32>(clip.x * 0.5 + 0.5, 0.5 - clip.y * 0.5) * res));
    if (any(px < vec2<i32>(0)) || any(px >= vec2<i32>(i32(res)))) {
        return;
    }
    let near = textureLoad(view_near, px, 0);
    // A pixel or two of slack, more where the surface slopes away from the view.
    let depth_px = b.dir.w / (b.misc.x * 2.0);
    let slope = sqrt(max(1.0 - facing * facing, 0.0)) / max(abs(facing), 0.15);
    let seen = clip.z <= near + depth_px * (2.0 + 3.0 * slope);
    var a = tally[i];
    var c = tally[i + 1u];
    if (facing > 0.0) {
        a.y += facing;
        if (seen) {
            a.x += facing;
        }
    } else {
        c.w -= facing;
        if (seen) {
            c.z -= facing;
        }
    }
    if (seen) {
        let far = textureLoad(view_far, px, 0);
        a.z += max(far - near, 0.0);
        a.w += 1.0;
        let k = textureLoad(view_curv_read, px, 0).r;
        if (abs(facing) > 0.2 && k < UNKNOWN * 0.5) {
            c.x += k * abs(facing);
            c.y += abs(facing);
        }
    }
    tally[i] = a;
    tally[i + 1u] = c;
}

// ---------------------------------------------------------------- the finished maps

// Occlusion, curvature (0.5 flat), thinness, and coverage; and the world normal.
@group(0) @binding(9) var out_maps: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(10) var out_normal: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = textureDimensions(layout_pos);
    if (gid.x >= size.x || gid.y >= size.y) {
        return;
    }
    let t = vec2<i32>(gid.xy);
    let p = textureLoad(layout_pos, t, 0);
    if (p.w < 0.5) {
        textureStore(out_maps, t, vec4<f32>(1.0, 0.5, 0.0, 0.0));
        textureStore(out_normal, t, vec4<f32>(0.5, 0.5, 1.0, 0.0));
        return;
    }
    let i = (gid.y * size.x + gid.x) * 2u;
    let a = tally[i];
    let c = tally[i + 1u];
    // The side of the surface open to the sky is its outside, whichever way its normal points.
    let ao = max(select(0.0, a.x / a.y, a.y > 0.0), select(0.0, c.z / c.w, c.w > 0.0));
    let curv = clamp(0.5 + 0.5 * select(0.0, c.x / c.y, c.y > 0.0), 0.0, 1.0);
    // Depth runs over the view box, two diameters deep: as a share of the model's size,
    // thin parts come out white.
    let depth = select(1.0, (a.z / a.w) * 2.0, a.w > 0.0);
    let thin = 1.0 - clamp(depth * 2.5, 0.0, 1.0);
    textureStore(out_maps, t, vec4<f32>(ao, curv, thin, 1.0));
    let n = normalize(textureLoad(layout_normal, t, 0).xyz);
    textureStore(out_normal, t, vec4<f32>(n * 0.5 + vec3<f32>(0.5), 1.0));
}
