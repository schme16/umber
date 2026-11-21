// The environment prefiltered with the GGX lobe for one roughness, into one mip of an
// equirectangular texture. Filtered importance sampling: each sample reads the source at the
// mip whose texel matches its share of the sphere, so few samples come out smooth.

struct Params {
    roughness: f32,
    src_width: f32,
    src_levels: f32,
    samples: f32,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var dst: texture_storage_2d<rgba16float, write>;

const PI: f32 = 3.14159265;
const TAU: f32 = 6.2831853;

fn dir_of(uv: vec2<f32>) -> vec3<f32> {
    let phi = (uv.x - 0.5) * TAU;
    let theta = uv.y * PI;
    return vec3<f32>(sin(theta) * cos(phi), cos(theta), sin(theta) * sin(phi));
}

fn uv_of(d: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(atan2(d.z, d.x) / TAU + 0.5, acos(clamp(d.y, -1.0, 1.0)) / PI);
}

fn radical_inverse(b: u32) -> f32 {
    var bits = b;
    bits = (bits << 16u) | (bits >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064e-10;
}

@compute @workgroup_size(8, 8)
fn prefilter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5)) / vec2<f32>(dims);
    let n = dir_of(uv);
    if (p.samples < 1.5) {
        textureStore(dst, vec2<i32>(gid.xy), vec4<f32>(textureSampleLevel(src, samp, uv, 0.0).rgb, 1.0));
        return;
    }
    // A frame about the normal; the view and reflection are taken along it (N = V = R).
    let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.999);
    let tx = normalize(cross(up, n));
    let ty = cross(n, tx);
    let a = p.roughness * p.roughness;
    let a2 = a * a;
    // Solid angle of one source texel at mip 0.
    let texel = 4.0 * PI / (p.src_width * p.src_width * 0.5);
    let count = u32(p.samples);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = 0u; i < count; i++) {
        let xi = vec2<f32>(f32(i) / f32(count), radical_inverse(i));
        let phi = TAU * xi.x;
        let ct = sqrt((1.0 - xi.y) / (1.0 + (a2 - 1.0) * xi.y));
        let st = sqrt(max(1.0 - ct * ct, 0.0));
        let h = normalize(tx * st * cos(phi) + ty * st * sin(phi) + n * ct);
        let l = 2.0 * dot(n, h) * h - n;
        let nl = dot(n, l);
        if (nl > 0.0) {
            let nh = max(dot(n, h), 0.0);
            let d = a2 / (PI * pow(nh * nh * (a2 - 1.0) + 1.0, 2.0));
            let pdf = d / 4.0;
            let sample_sa = 1.0 / (f32(count) * pdf + 1e-4);
            let lod = clamp(0.5 * log2(sample_sa / texel) + 1.0, 0.0, p.src_levels - 1.0);
            sum += textureSampleLevel(src, samp, uv_of(l), lod).rgb * nl;
            weight += nl;
        }
    }
    textureStore(dst, vec2<i32>(gid.xy), vec4<f32>(sum / max(weight, 1e-4), 1.0));
}
