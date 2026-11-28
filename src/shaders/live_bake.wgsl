// Live materials baked for export at more texels than the texture set has (see live.rs and
// ViewportRenderer::bake_live). Two passes into maps of the size asked for: the set's maps
// blended up, over the whole of each (texels past the UV islands too, which the composite
// padded); then the model drawn flat in its UVs, each pixel adding what the view adds up close,
// with a pixel of the map standing for a pixel of the screen (live_view.wgsl). So a material
// laid live exports as sharp as the size asked for, not as the set's texels blown up.

// The texture set's maps, bound as the view binds them (renderer.rs's material layout).
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(1) @binding(2) var mat_tex: texture_2d<f32>;
@group(1) @binding(3) var normal_tex: texture_2d<f32>;
@group(1) @binding(6) var extra_tex: texture_2d<f32>;
@group(1) @binding(7) var effects_tex: texture_2d<f32>;
@group(1) @binding(8) var aniso_tex: texture_2d<f32>;
@group(1) @binding(9) var<storage, read> glass: vec4<f32>;

struct Full {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> Full {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Full;
    o.clip = vec4<f32>(p * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

struct Up3 {
    @location(0) color: vec4<f32>,
    @location(1) mat: vec4<f32>,
    @location(2) normal: vec4<f32>,
};

struct Up6 {
    @location(0) color: vec4<f32>,
    @location(1) mat: vec4<f32>,
    @location(2) normal: vec4<f32>,
    @location(3) extra: vec4<f32>,
    @location(4) effects: vec4<f32>,
    @location(5) aniso: vec4<f32>,
};

fn up3(uv: vec2<f32>) -> Up3 {
    var o: Up3;
    // The colour target is an sRGB view: linear in, encoded as the set's map is.
    o.color = textureSampleLevel(color_tex, samp, uv, 0.0);
    o.mat = textureSampleLevel(mat_tex, samp, uv, 0.0);
    o.normal = textureSampleLevel(normal_tex, samp, uv, 0.0);
    return o;
}

@fragment
fn fs_up3(i: Full) -> Up3 {
    return up3(i.uv);
}

@fragment
fn fs_up6(i: Full) -> Up6 {
    let a = up3(i.uv);
    var o: Up6;
    o.color = a.color;
    o.mat = a.mat;
    o.normal = a.normal;
    o.extra = textureSampleLevel(extra_tex, samp, i.uv, 0.0);
    o.effects = textureSampleLevel(effects_tex, samp, i.uv, 0.0);
    o.aniso = textureSampleLevel(aniso_tex, samp, i.uv, 0.0);
    return o;
}

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
};

struct Flat {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_flat(v: VsIn) -> Flat {
    var o: Flat;
    o.clip = vec4<f32>(v.uv.x * 2.0 - 1.0, 1.0 - v.uv.y * 2.0, 0.0, 1.0);
    o.world = v.pos;
    o.normal = v.normal;
    o.uv = v.uv;
    return o;
}

/// As the view's shade_frag lays the live detail on the texels, without the parallax.
@fragment
fn fs_live(i: Flat) -> Up3 {
    let uv = i.uv;
    let duv_dx = dpdx(uv);
    let duv_dy = dpdy(uv);
    let dw_dx = dpdx(i.world);
    let dw_dy = dpdy(i.world);
    var o = up3(uv);
    var albedo = o.color.rgb;
    var mat = o.mat;
    var nt = o.normal.xyz * 2.0 - vec3<f32>(1.0);
    let ld = live_sharpen(live_detail(i.world, i.normal, uv, dw_dx, dw_dy, duv_dx, duv_dy));
    let lh_dx = dpdxFine(ld.height);
    let lh_dy = dpdyFine(ld.height);
    let lid = f32(ld.id + ld.id2 * 16u);
    let same_id = dpdxFine(lid) == 0.0 && dpdyFine(lid) == 0.0;
    if (any(ld.colour != vec3<f32>(0.0)) || any(ld.surface != vec3<f32>(0.0)) || any(ld.ws != ld.bs)) {
        albedo = from_srgb(clamp(live_relay(to_srgb(albedo), ld.coarse, ld.coarse2, ld) + ld.colour, vec3<f32>(0.0), vec3<f32>(1.0)));
        let rm = vec3<f32>(mat.rg, 0.0);
        let rm1 = vec3<f32>(select(mat.rg, ld.coarse_surface, ld.coarse_surface >= vec2<f32>(0.0)), 0.0);
        let rm2 = vec3<f32>(select(mat.rg, ld.coarse_surface2, ld.coarse_surface2 >= vec2<f32>(0.0)), 0.0);
        let edged = live_relay(rm, rm1, rm2, ld).xy;
        mat = vec4<f32>(clamp(vec3<f32>(edged, mat.b) + ld.surface, vec3<f32>(0.0), vec3<f32>(1.0)), mat.a);
        let det = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
        if (same_id && abs(det) > 1e-14) {
            let dh_du = (lh_dx * duv_dy.y - lh_dy * duv_dx.y) / det;
            let dh_dv = (lh_dy * duv_dx.x - lh_dx * duv_dy.x) / det;
            let k = 20.0 / 2048.0 * ld.weight;
            var tilt = vec2<f32>(-dh_du, dh_dv) * k;
            let lt = length(tilt);
            if (lt > 3.0) {
                tilt *= 3.0 / lt;
            }
            nt = normalize(vec3<f32>(nt.xy + tilt * nt.z, nt.z));
        }
    }
    o.color = vec4<f32>(albedo, o.color.a);
    o.mat = mat;
    o.normal = vec4<f32>(nt * 0.5 + vec3<f32>(0.5), o.normal.a);
    return o;
}
