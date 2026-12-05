// Screen-space ambient occlusion and contact shadows for the viewport, at half resolution:
// how much of the sky each pixel's surface sees past the model's own nearby shapes (red), and
// whether a short ray towards the main light is blocked (green). Then a blur that keeps to
// each surface, so occlusion doesn't bleed across silhouettes.

struct Params {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    // Towards the main light (unit), and how dark its contact shadows go (0 for none).
    light: vec4<f32>,
    // Radius in model units, strength, then the full-resolution frame's width and height.
    params: vec4<f32>,
    // The key light's view of the model, for its shadow map.
    light_vp: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var normal_tex: texture_2d<f32>;
// The unblurred result, for the blur.
@group(0) @binding(3) var raw_tex: texture_2d<f32>;

const TAU: f32 = 6.2831853;
const SAMPLES: u32 = 12u;
const STEPS: u32 = 10u;

/// The key light's shadow map: the model's depth seen from the light.
@vertex
fn vs_shadow(@location(0) pos: vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.light_vp * vec4<f32>(pos, 1.0);
}

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
}

fn full() -> vec2<f32> {
    return u.params.zw;
}

/// The surface at a full-resolution pixel: its world position, and its depth (1 for none).
fn world_at(px: vec2<i32>) -> vec4<f32> {
    let d = textureLoad(depth_tex, px, 0);
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) / full();
    let w = u.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return vec4<f32>(w.xyz / w.w, d);
}

/// Where a world point lands, in full-resolution pixels; false when off screen or behind.
fn pixel_of(p: vec3<f32>) -> vec3<f32> {
    let c = u.view_proj * vec4<f32>(p, 1.0);
    if (c.w <= 1e-5) {
        return vec3<f32>(-1.0, -1.0, 0.0);
    }
    let n = c.xy / c.w;
    return vec3<f32>((n.x * 0.5 + 0.5) * full().x, (0.5 - n.y * 0.5) * full().y, 1.0);
}

fn on_screen(px: vec2<i32>) -> bool {
    return all(px >= vec2<i32>(0)) && all(px < vec2<i32>(full()));
}

/// The flat face under a pixel, from the depth of its neighbours (on each axis the one nearer
/// in depth, so an outline beside it doesn't tip it over), turned towards the eye.
fn face_normal(px: vec2<i32>, c: vec4<f32>, eye: vec3<f32>) -> vec3<f32> {
    let p = c.xyz;
    let hi = vec2<i32>(full()) - vec2<i32>(1);
    let r = world_at(min(px + vec2<i32>(1, 0), hi));
    let l = world_at(max(px - vec2<i32>(1, 0), vec2<i32>(0)));
    let d = world_at(min(px + vec2<i32>(0, 1), hi));
    let up = world_at(max(px - vec2<i32>(0, 1), vec2<i32>(0)));
    let dx = select(p - l.xyz, r.xyz - p, abs(r.w - c.w) <= abs(l.w - c.w));
    let dy = select(p - up.xyz, d.xyz - p, abs(d.w - c.w) <= abs(up.w - c.w));
    var f = cross(dy, dx);
    let len = length(f);
    if (len < 1e-12) {
        return normalize(eye - p);
    }
    f /= len;
    return select(-f, f, dot(f, eye - p) > 0.0);
}

@fragment
fn fs_ssao(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = min(vec2<i32>(floor(pos.xy) * 2.0), vec2<i32>(full()) - vec2<i32>(1));
    let c = world_at(px);
    if (c.w >= 1.0) {
        return vec4<f32>(1.0, 1.0, 1e9, 1.0);
    }
    let p = c.xyz;
    let n = normalize(textureLoad(normal_tex, px, 0).xyz);
    let eye = u.cam_pos.xyz;
    let ng = face_normal(px, c, eye);
    let dist = length(p - eye);
    let radius = u.params.x;
    // A different turn of the sample pattern for every pixel; the blur evens it out.
    let jitter = fract(52.9829189 * fract(dot(pos.xy, vec2<f32>(0.06711056, 0.00583715))));
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t = normalize(cross(up, n));
    let b = cross(n, t);

    var occluded = 0.0;
    for (var k = 0u; k < SAMPLES; k++) {
        let fk = f32(k);
        // A spiral over the hemisphere, nearer samples more often.
        let a = jitter * TAU + fk * 2.39996;
        let r = sqrt((fk + 0.5) / f32(SAMPLES));
        var dir = t * (cos(a) * r) + b * (sin(a) * r) + n * sqrt(max(1.0 - r * r, 0.0));
        // Kept on the open side of the triangle itself: near an outline the smooth normal
        // leans past the flat face, and a sample behind the face finds the face in front of
        // it, a dark notch on every triangle along a fold.
        let below = dot(dir, ng);
        if (below < 0.0) {
            dir -= ng * (2.0 * below);
        }
        let reach = mix(0.15, 1.0, fract(fk * 0.618034 + jitter));
        let s = p + ng * radius * 0.02 + dir * radius * reach * reach;
        let sp = pixel_of(s);
        let spx = vec2<i32>(sp.xy);
        if (sp.z < 0.5 || !on_screen(spx)) {
            continue;
        }
        let q = world_at(spx);
        if (q.w >= 1.0) {
            continue;
        }
        let ds = length(s - eye);
        let dq = length(q.xyz - eye);
        if (ds - dq > radius * 0.03) {
            // Something nearer the camera hides the sample: occluded, unless that something
            // is far in front (another part of the model, not this surface's surroundings).
            occluded += smoothstep(0.0, 1.0, radius / max(abs(dist - dq), 1e-5));
        }
    }
    let ao = clamp(1.0 - occluded / f32(SAMPLES) * u.params.y, 0.0, 1.0);

    // Contact shadow: a short march towards the light, blocked by anything in the way.
    var lit = 1.0;
    let l = u.light.xyz;
    if (u.light.w > 0.0 && dot(n, l) > 0.0) {
        let length_ = radius * 0.8;
        for (var k = 1u; k <= STEPS; k++) {
            let along = (f32(k) - jitter) / f32(STEPS);
            let s = p + n * radius * 0.015 + l * length_ * along;
            let sp = pixel_of(s);
            let spx = vec2<i32>(sp.xy);
            if (sp.z < 0.5 || !on_screen(spx)) {
                break;
            }
            let q = world_at(spx);
            if (q.w >= 1.0) {
                continue;
            }
            let gap = length(s - eye) - length(q.xyz - eye);
            // In front of the ray, and not so far in front that it's a different surface
            // floating between it and the camera.
            if (gap > radius * 0.02 && gap < radius * 1.5) {
                lit = 1.0 - u.light.w * (1.0 - along * along);
                break;
            }
        }
    }
    return vec4<f32>(ao, lit, dist, 1.0);
}

/// A 5x5 blur that keeps to surfaces at about the same distance from the camera.
@fragment
fn fs_blur(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(raw_tex));
    let c = vec2<i32>(floor(pos.xy));
    let centre = textureLoad(raw_tex, c, 0);
    if (centre.b > 1e8) {
        return vec4<f32>(1.0, 1.0, centre.b, 1.0);
    }
    var sum = vec2<f32>(0.0);
    var weight = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let q = clamp(c + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let v = textureLoad(raw_tex, q, 0);
            let w = exp(-abs(v.b - centre.b) / (centre.b * 0.01 + 1e-5)) * (1.0 - 0.1 * f32(abs(x) + abs(y)));
            sum += v.rg * w;
            weight += w;
        }
    }
    return vec4<f32>(sum / max(weight, 1e-5), centre.b, 1.0);
}
