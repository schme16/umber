// Viewport preview shading: GGX key + fill + rim lights, hemisphere ambient, ACES tonemap.
// Output target is sRGB, so everything here stays linear.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    key_dir: vec4<f32>,
    fill_dir: vec4<f32>,
    params: vec4<f32>, // overlay (0 off, 1 tint, 2 alone, 3 heat, 4 islands, 5 density), mask inverted, view mode, source pass
    misc: vec4<f32>,   // exposure, relief (model units the height range runs; 0 off)
    key_col: vec4<f32>,
    fill_col: vec4<f32>,
    rim_col: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    env: vec4<f32>,     // on, last mip, blur, shown behind
    env_rot: vec4<f32>, // cos, sin of its turn; ground shadow strength
    shadow: vec4<f32>,  // floor centre x, height, centre z, radius
    flat: vec4<f32>,    // flat view: clip position of UV (0, 0), clip size of the square
    sh: array<vec4<f32>, 9>, // the environment's diffuse light, cosine-convolved harmonics
    ibl: vec4<f32>,          // the prefiltered environment's roughest mip
};

@group(0) @binding(0) var<uniform> g: Globals;
// An equirectangular environment, linear; its mips stand in for blur behind the model.
@group(0) @binding(1) var env_tex: texture_2d<f32>;
@group(0) @binding(2) var env_samp: sampler;
// The same, prefiltered with the GGX lobe: roughness rises one step per mip.
@group(0) @binding(3) var spec_tex: texture_2d<f32>;
// The split-sum table: across N.V, down roughness; F0 scale in red, bias in green.
@group(0) @binding(4) var brdf_lut: texture_2d<f32>;

const TAU: f32 = 6.2831853;
// How bright full glow is, over the surface's colour; exports use the same.
const GLOW_STRENGTH: f32 = 2.0;

/// A direction turned with the environment.
fn env_dir(d: vec3<f32>) -> vec3<f32> {
    let c = g.env_rot.x;
    let s = g.env_rot.y;
    return vec3<f32>(c * d.x - s * d.z, d.y, s * d.x + c * d.z);
}

fn env_uv(r: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(atan2(r.z, r.x) / TAU + 0.5, acos(clamp(r.y, -1.0, 1.0)) / 3.14159265);
}

/// The environment seen along `d`, blurred to mip `lod`.
fn env_at(d: vec3<f32>, lod: f32) -> vec3<f32> {
    return textureSampleLevel(env_tex, env_samp, env_uv(env_dir(d)), lod).rgb;
}

/// What a surface of `rough`ness reflects along `r`.
fn spec_at(r: vec3<f32>, rough: f32) -> vec3<f32> {
    return textureSampleLevel(spec_tex, env_samp, env_uv(env_dir(r)), rough * g.ibl.x).rgb;
}

/// The light arriving at a surface facing `n`, from the environment's harmonics.
fn irradiance(n: vec3<f32>) -> vec3<f32> {
    let d = env_dir(n);
    var e = g.sh[0].rgb * 0.282095;
    e += g.sh[1].rgb * 0.488603 * d.y + g.sh[2].rgb * 0.488603 * d.z + g.sh[3].rgb * 0.488603 * d.x;
    e += g.sh[4].rgb * 1.092548 * d.x * d.y + g.sh[5].rgb * 1.092548 * d.y * d.z;
    e += g.sh[6].rgb * 0.315392 * (3.0 * d.z * d.z - 1.0) + g.sh[7].rgb * 1.092548 * d.x * d.z;
    e += g.sh[8].rgb * 0.546274 * (d.x * d.x - d.y * d.y);
    return max(e, vec3<f32>(0.0));
}
// The texture set's maps: colour (sRGB view, so samples are linear), material
// (roughness, metalness, height, AO) and a tangent-space normal map (OpenGL convention).
@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(1) @binding(2) var mat_tex: texture_2d<f32>;
@group(1) @binding(3) var normal_tex: texture_2d<f32>;
// A layer mask being painted: grey in red, alpha 0 where none is shown.
@group(1) @binding(4) var overlay_tex: texture_2d<f32>;
// The selection: white is selected, alpha 0 when there's none.
@group(1) @binding(5) var selection_tex: texture_2d<f32>;
// Alpha in red: below a half, the surface is cut away; clear coat in green; transmission in
// blue (how much light passes through).
@group(1) @binding(6) var extra_tex: texture_2d<f32>;
// Sheen in red, subsurface in green.
@group(1) @binding(7) var effects_tex: texture_2d<f32>;
// Anisotropy in red, its grain's direction across the texture as a doubled angle in green and
// blue (cosine and sine, 0.5 for zero).
@group(1) @binding(8) var aniso_tex: texture_2d<f32>;
// How this material's see-through parts bend and hold light: index of refraction, then how
// thick it is as a fraction of the model's size.
@group(1) @binding(9) var<uniform> glass: vec4<f32>;
// What's behind the see-through surfaces: the scene without them, blurred a level a mip.
// Live materials (see live.rs): which one shows most at each texel and how much, in its top 8
// and low 16 bits; what each one is; and their colour and surface (height, roughness,
// metalness) textures.
struct LiveSource {
    tex: vec4<f32>,      // projection (1 surface, 2 UV), repeats per unit, cos and sin of the turn
    shift: vec4<f32>,    // shift across and up (repeats), break up repeats (0 or 1), maps (1 rough, 2 metal)
    material: vec4<f32>, // height slider
};
struct LiveUniform {
    count: vec4<f32>,    // live materials, texture set size
    sources: array<LiveSource, 4>,
};
@group(1) @binding(10) var live_at: texture_2d<u32>;
@group(1) @binding(11) var<uniform> live: LiveUniform;
@group(1) @binding(12) var live_c0: texture_2d<f32>;
@group(1) @binding(13) var live_s0: texture_2d<f32>;
@group(1) @binding(14) var live_c1: texture_2d<f32>;
@group(1) @binding(15) var live_s1: texture_2d<f32>;
@group(1) @binding(16) var live_c2: texture_2d<f32>;
@group(1) @binding(17) var live_s2: texture_2d<f32>;
@group(1) @binding(18) var live_c3: texture_2d<f32>;
@group(1) @binding(19) var live_s3: texture_2d<f32>;

/// A live material's colour (sRGB) and surface at a point in its own repeats.
struct LiveInk {
    colour: vec4<f32>,
    surface: vec4<f32>,
};

fn live_one(id: u32, at: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LiveInk {
    var k: LiveInk;
    switch id {
        case 0u: {
            k.colour = textureSampleGrad(live_c0, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s0)), dx, dy);
            k.surface = textureSampleGrad(live_s0, samp, at, dx * g, dy * g);
        }
        case 1u: {
            k.colour = textureSampleGrad(live_c1, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s1)), dx, dy);
            k.surface = textureSampleGrad(live_s1, samp, at, dx * g, dy * g);
        }
        case 2u: {
            k.colour = textureSampleGrad(live_c2, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s2)), dx, dy);
            k.surface = textureSampleGrad(live_s2, samp, at, dx * g, dy * g);
        }
        default: {
            k.colour = textureSampleGrad(live_c3, samp, at, dx, dy);
            let g = live_surface_grad(vec2<f32>(textureDimensions(live_s3)), dx, dy);
            k.surface = textureSampleGrad(live_s3, samp, at, dx * g, dy * g);
        }
    }
    return k;
}

/// How much wider to read a material's surface than the pixel: over at least two of its
/// texels. Its height comes in 256 steps, and up close each step, lit as a slope, drew a
/// contour line across flat stone; averaged over a few texels the steps blend away.
fn live_surface_grad(size: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    let fp = max(length(dx * size), length(dy * size));
    return max(1.0, 2.0 / max(fp, 1e-6));
}

fn live_turn(c: vec2<f32>, cs: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(c.x * cs.x - c.y * cs.y, c.x * cs.y + c.y * cs.x);
}

fn live_hash22(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<u32>(vec2<i32>(p) + vec2<i32>(4096));
    var h = q.x * 1664525u + q.y * 1013904223u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return vec2<f32>(f32(h & 0xffffu), f32(h >> 16u)) / 65536.0;
}

/// One look-up as the brush makes it (brush.wgsl's ink_one and ink_at, which this must match):
/// turned, shifted, and laid in hexagons when the material breaks up its repeats.
fn live_at_point(id: u32, c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> LiveInk {
    let src = live.sources[id];
    let cs = src.tex.zw;
    if (src.shift.z < 0.5) {
        return live_one(id, live_turn(c, cs) - src.shift.xy, live_turn(dx, cs), live_turn(dy, cs));
    }
    let g = c * 2.0;
    let skewed = vec2<f32>(g.x - 0.57735027 * g.y, 1.15470054 * g.y);
    let base = floor(skewed);
    let f = fract(skewed);
    let z = 1.0 - f.x - f.y;
    var w: vec3<f32>;
    var v0: vec2<f32>;
    var v1: vec2<f32>;
    var v2: vec2<f32>;
    if (z > 0.0) {
        w = vec3<f32>(z, f.y, f.x);
        v0 = base;
        v1 = base + vec2<f32>(0.0, 1.0);
        v2 = base + vec2<f32>(1.0, 0.0);
    } else {
        w = vec3<f32>(-z, 1.0 - f.y, 1.0 - f.x);
        v0 = base + vec2<f32>(1.0, 1.0);
        v1 = base + vec2<f32>(1.0, 0.0);
        v2 = base + vec2<f32>(0.0, 1.0);
    }
    let tdx = live_turn(dx, cs);
    let tdy = live_turn(dy, cs);
    // Most of a hexagon is one look or two: a look weighing under a hundredth of the most is
    // left out, unread: next to no change to what shows, for a third or more less to read.
    let w6 = pow(w, vec3<f32>(6.0));
    let keep = w6 >= vec3<f32>(max(max(w6.x, w6.y), w6.z) * 0.01);
    var a: LiveInk;
    var b: LiveInk;
    var d: LiveInk;
    if (keep.x) {
        a = live_one(id, live_turn(c + live_hash22(v0), cs) - src.shift.xy, tdx, tdy);
    }
    if (keep.y) {
        b = live_one(id, live_turn(c + live_hash22(v1), cs) - src.shift.xy, tdx, tdy);
    }
    if (keep.z) {
        d = live_one(id, live_turn(c + live_hash22(v2), cs) - src.shift.xy, tdx, tdy);
    }
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
    let m = vec3<f32>(a.surface.r + dot(a.colour.rgb, lum), b.surface.r + dot(b.colour.rgb, lum), d.surface.r + dot(d.colour.rgb, lum)) * 0.5;
    var k3 = select(vec3<f32>(0.0), w6, keep) * mix(vec3<f32>(1.0), m * 2.0 + vec3<f32>(0.05), 0.75);
    k3 = k3 / max(k3.x + k3.y + k3.z, 1e-6);
    var k: LiveInk;
    k.colour = a.colour * k3.x + b.colour * k3.y + d.colour * k3.z;
    k.surface = a.surface * k3.x + b.surface * k3.y + d.surface * k3.z;
    return k;
}

/// A live material at a surface point, with the footprint given along the screen's two ways
/// (`dx`, `dy`: how the model's point or the UV moves). Surface projection blends three looks
/// by facing, as brush.wgsl's ink does.
fn live_sample(id: u32, world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, dx: vec3<f32>, dy: vec3<f32>, long_z: bool) -> LiveInk {
    let src = live.sources[id];
    let rep = src.tex.y;
    if (src.tex.x > 1.5) {
        return live_at_point(id, uv * rep, dx.xy * rep, dy.xy * rep);
    }
    let p = world * rep;
    let px = dx * rep;
    let py = dy * rep;
    var w = pow(abs(normalize(normal)), vec3<f32>(4.0));
    w = w / max(w.x + w.y + w.z, 1e-5);
    var k: LiveInk;
    k.colour = vec4<f32>(0.0);
    k.surface = vec4<f32>(0.0);
    if (w.x > 0.001) {
        let a = live_at_point(id, vec2<f32>(p.z, -p.y), vec2<f32>(px.z, -px.y), vec2<f32>(py.z, -py.y));
        k.colour += a.colour * w.x;
        k.surface += a.surface * w.x;
    }
    if (w.y > 0.001) {
        var b: LiveInk;
        if (long_z) {
            b = live_at_point(id, vec2<f32>(p.z, -p.x), vec2<f32>(px.z, -px.x), vec2<f32>(py.z, -py.x));
        } else {
            b = live_at_point(id, p.xz, px.xz, py.xz);
        }
        k.colour += b.colour * w.y;
        k.surface += b.surface * w.y;
    }
    if (w.z > 0.001) {
        let c = live_at_point(id, vec2<f32>(p.x, -p.y), vec2<f32>(px.x, -px.y), vec2<f32>(py.x, -py.y));
        k.colour += c.colour * w.z;
        k.surface += c.surface * w.z;
    }
    return k;
}

/// What the texels couldn't hold of the live materials showing here: each material seen at this
/// pixel's size less the same seen at a texel's, times how much of it shows. Zero when a texel
/// is no bigger on screen than a pixel. Colour is sRGB; then roughness, metalness and height.
/// Up to two materials: where a stroke of one meets another, both show across the edge.
struct LiveDetail {
    colour: vec3<f32>,
    surface: vec3<f32>,
    // The height alone, before it is weighed by how much of the materials show, and that
    // weight: the slope of the height is taken from this, so the steps in the weight from texel
    // to texel don't draw the texel grid into the normals. Then the live material showing most
    // (0 none), and the other one showing here (0 none).
    height: f32,
    weight: f32,
    id: u32,
    id2: u32,
    // How much of the two the texels show here, blended between the four nearest as the colour
    // texture is, so a hard stroke edge is a blur a texel wide (`bs`, each; `blurred`, both), and
    // how much each shows once its edge is drawn sharp (`ws`, see `live_sharpen`). Then each
    // material at a texel's size (sRGB colour; roughness and metalness, or -1 where the material
    // brings none): the edge is drawn again from these (see `live_relay`).
    blurred: f32,
    bs: vec2<f32>,
    ws: vec2<f32>,
    coarse: vec3<f32>,
    coarse2: vec3<f32>,
    coarse_surface: vec2<f32>,
    coarse_surface2: vec2<f32>,
    // Each one's detail before it is weighed (colour, then roughness, metalness and height),
    // their bumps finer than a texel, a texel's size in pixels, and the texel at the corner of
    // the four round the point: what `live_sharpen` needs.
    raw_colour: vec3<f32>,
    raw_colour2: vec3<f32>,
    raw_surface: vec3<f32>,
    raw_surface2: vec3<f32>,
    bump: vec2<f32>,
    px_per_texel: f32,
    corner: vec2<i32>,
};

/// The texels' value (sRGB colour, or roughness and metalness) with the live materials' edges
/// drawn where `d.ws` puts them rather than where the blur between texels does: what's under
/// the materials is worked out from the blur and the materials, then all are laid again.
fn live_relay(texels: vec3<f32>, c1: vec3<f32>, c2: vec3<f32>, d: LiveDetail) -> vec3<f32> {
    let b = d.bs.x + d.bs.y;
    let s = d.ws.x + d.ws.y;
    if (all(d.ws == d.bs)) {
        return texels;
    }
    var under = texels;
    if (1.0 - b > 1e-3) {
        under = clamp((texels - c1 * d.bs.x - c2 * d.bs.y) / (1.0 - b), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return clamp(texels + c1 * (d.ws.x - d.bs.x) + c2 * (d.ws.y - d.bs.y) + under * (b - s), vec3<f32>(0.0), vec3<f32>(1.0));
}

/// How the model's point moves along U and V, from how both move across the screen; zero
/// where the UVs don't move (a degenerate triangle).
struct DwDuv {
    du: vec3<f32>,
    dv: vec3<f32>,
};

fn dw_duv(dw_dx: vec3<f32>, dw_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> DwDuv {
    var o: DwDuv;
    o.du = vec3<f32>(0.0);
    o.dv = vec3<f32>(0.0);
    let det = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
    if (abs(det) < 1e-12) {
        return o;
    }
    o.du = (dw_dx * duv_dy.y - dw_dy * duv_dx.y) / det;
    o.dv = (dw_dy * duv_dx.x - dw_dx * duv_dy.x) / det;
    return o;
}

/// One live material's detail at a point (see `LiveDetail`); `ok` false where a texel is no
/// bigger on screen than a pixel.
struct LiveMat {
    ok: bool,
    raw_colour: vec3<f32>,
    raw_surface: vec3<f32>,
    coarse: vec3<f32>,
    coarse_surface: vec2<f32>,
    bump: f32,
    px_per_texel: f32,
};

fn live_mat(id: u32, world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, along: DwDuv, dw_dx: vec3<f32>, dw_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> LiveMat {
    var m: LiveMat;
    m.ok = false;
    m.raw_colour = vec3<f32>(0.0);
    m.raw_surface = vec3<f32>(0.0);
    m.coarse = vec3<f32>(0.0);
    m.coarse_surface = vec2<f32>(-1.0);
    m.bump = 0.0;
    m.px_per_texel = 0.0;
    let size = live.count.y;
    let src = live.sources[id - 1u];
    let uv_mode = src.tex.x > 1.5;
    // A texel's footprint, as the brush saw it laying the material.
    let tx = select(along.du, vec3<f32>(1.0, 0.0, 0.0), uv_mode) / size;
    let ty = select(along.dv, vec3<f32>(0.0, 1.0, 0.0), uv_mode) / size;
    let sx = select(dw_dx, vec3<f32>(duv_dx, 0.0), uv_mode);
    let sy = select(dw_dy, vec3<f32>(duv_dy, 0.0), uv_mode);
    let texel_fp = max(dot(tx, tx), dot(ty, ty));
    let screen_fp = max(dot(sx, sx), dot(sy, sy));
    if (screen_fp >= texel_fp) {
        return m;
    }
    let long_z = glass.z > 0.5;
    let fine = live_sample(id - 1u, world, normal, uv, sx, sy, long_z);
    let coarse = live_sample(id - 1u, world, normal, uv, tx, ty, long_z);
    let maps = u32(src.shift.w + 0.5);
    let rough = select(0.0, fine.surface.g - coarse.surface.g, (maps & 1u) != 0u);
    let metal = select(0.0, fine.surface.b - coarse.surface.b, (maps & 2u) != 0u);
    // The brush lays the texture's bumps scaled by how far the height slider is from flat.
    let height = (fine.surface.r - coarse.surface.r) * (src.material.x - 0.5) * 2.0;
    m.ok = true;
    m.raw_colour = fine.colour.rgb - coarse.colour.rgb;
    m.raw_surface = vec3<f32>(rough, metal, height);
    m.coarse = coarse.colour.rgb;
    m.coarse_surface = vec2<f32>(select(-1.0, coarse.surface.g, (maps & 1u) != 0u), select(-1.0, coarse.surface.b, (maps & 2u) != 0u));
    m.bump = fine.surface.r - coarse.surface.r;
    // A texel's narrower side against a pixel's longer step, so a surface seen edge on, where a
    // texel is many pixels one way and few the other, isn't sharpened into a saw along its edge.
    m.px_per_texel = sqrt(min(dot(tx, tx), dot(ty, ty)) / screen_fp);
    return m;
}

/// How much of live material `id` a row of four texels of the live map shows (0 where it has none).
fn live_has(p: vec4<u32>, id: u32) -> vec4<f32> {
    let a = select(vec4<f32>(0.0), vec4<f32>(p & vec4<u32>(0x1fffu)) / 8191.0, ((p >> vec4<u32>(13u)) & vec4<u32>(7u)) == vec4<u32>(id));
    let b = select(vec4<f32>(0.0), vec4<f32>((p >> vec4<u32>(16u)) & vec4<u32>(0x1fffu)) / 8191.0, (p >> vec4<u32>(29u)) == vec4<u32>(id));
    return a + b;
}

/// A row of four texels of the live map, from `c` rightwards, wrapping.
fn live_row(c: vec2<i32>, n: i32) -> vec4<u32> {
    let y = (c.y + n) % n;
    return vec4<u32>(
        textureLoad(live_at, vec2<i32>((c.x + n) % n, y), 0).r,
        textureLoad(live_at, vec2<i32>((c.x + 1 + n) % n, y), 0).r,
        textureLoad(live_at, vec2<i32>((c.x + 2 + n) % n, y), 0).r,
        textureLoad(live_at, vec2<i32>((c.x + 3 + n) % n, y), 0).r,
    );
}

fn live_detail(world: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, dw_dx: vec3<f32>, dw_dy: vec3<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> LiveDetail {
    var d: LiveDetail;
    d.colour = vec3<f32>(0.0);
    d.surface = vec3<f32>(0.0);
    d.height = 0.0;
    d.weight = 0.0;
    d.id = 0u;
    d.id2 = 0u;
    d.blurred = 0.0;
    d.bs = vec2<f32>(0.0);
    d.ws = vec2<f32>(0.0);
    d.coarse = vec3<f32>(0.0);
    d.coarse2 = vec3<f32>(0.0);
    d.coarse_surface = vec2<f32>(-1.0);
    d.coarse_surface2 = vec2<f32>(-1.0);
    d.raw_colour = vec3<f32>(0.0);
    d.raw_colour2 = vec3<f32>(0.0);
    d.raw_surface = vec3<f32>(0.0);
    d.raw_surface2 = vec3<f32>(0.0);
    d.bump = vec2<f32>(0.0);
    d.px_per_texel = 0.0;
    d.corner = vec2<i32>(0);
    if (live.count.x < 0.5) {
        return d;
    }
    let size = live.count.y;
    let n = i32(size);
    // The four texels round this point, as the colour texture blends them, and how much of each
    // material they show together.
    let f = fract(uv) * size - vec2<f32>(0.5);
    let corner = floor(f);
    let fr = f - corner;
    let c0 = vec2<i32>(corner);
    let bl = array<f32, 4>((1.0 - fr.x) * (1.0 - fr.y), fr.x * (1.0 - fr.y), (1.0 - fr.x) * fr.y, fr.x * fr.y);
    let ids = vec4<u32>(1u, 2u, 3u, 4u);
    var acc = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let at = (c0 + vec2<i32>(k & 1, k >> 1) + vec2<i32>(n)) % vec2<i32>(n);
        let packed = textureLoad(live_at, at, 0).r;
        acc += select(vec4<f32>(0.0), vec4<f32>(f32(packed & 0x1fffu) / 8191.0 * bl[k]), ids == vec4<u32>((packed >> 13u) & 7u));
        acc += select(vec4<f32>(0.0), vec4<f32>(f32((packed >> 16u) & 0x1fffu) / 8191.0 * bl[k]), ids == vec4<u32>(packed >> 29u));
    }
    // The two showing most here; the second only where it shows a little at least.
    let top = max(max(acc.x, acc.y), max(acc.z, acc.w));
    if (top <= 0.0) {
        return d;
    }
    let first = select(select(select(4u, 3u, acc.z == top), 2u, acc.y == top), 1u, acc.x == top);
    let rest = select(acc, vec4<f32>(-1.0), ids == vec4<u32>(first));
    let best2 = max(max(rest.x, rest.y), max(rest.z, rest.w));
    let id = first;
    var id2 = select(select(select(4u, 3u, rest.z == best2), 2u, rest.y == best2), 1u, rest.x == best2);
    let best = top;
    if (best2 < 0.002) {
        id2 = 0u;
    }
    let along = dw_duv(dw_dx, dw_dy, duv_dx, duv_dy);
    if (dot(along.du, along.du) == 0.0) {
        return d;
    }
    let m = live_mat(id, world, normal, uv, along, dw_dx, dw_dy, duv_dx, duv_dy);
    if (!m.ok) {
        return d;
    }
    var m2: LiveMat;
    m2.ok = false;
    if (id2 != 0u) {
        m2 = live_mat(id2, world, normal, uv, along, dw_dx, dw_dy, duv_dx, duv_dy);
    }
    if (!m2.ok) {
        id2 = 0u;
        m2.raw_colour = vec3<f32>(0.0);
        m2.raw_surface = vec3<f32>(0.0);
        m2.coarse = vec3<f32>(0.0);
        m2.coarse_surface = vec2<f32>(-1.0);
        m2.bump = 0.0;
    }
    let bs = vec2<f32>(best, select(0.0, best2, id2 != 0u));
    d.id = id;
    d.id2 = id2;
    d.bs = bs;
    d.ws = bs;
    d.blurred = bs.x + bs.y;
    d.weight = d.blurred;
    d.coarse = m.coarse;
    d.coarse2 = m2.coarse;
    d.coarse_surface = m.coarse_surface;
    d.coarse_surface2 = m2.coarse_surface;
    d.raw_colour = m.raw_colour;
    d.raw_colour2 = m2.raw_colour;
    d.raw_surface = m.raw_surface;
    d.raw_surface2 = m2.raw_surface;
    d.bump = vec2<f32>(m.bump, m2.bump);
    d.px_per_texel = m.px_per_texel;
    d.corner = c0;
    return live_weigh(d);
}

/// The detail weighed by how much of each material shows (`ws`).
fn live_weigh(d0: LiveDetail) -> LiveDetail {
    var d = d0;
    d.weight = d.ws.x + d.ws.y;
    d.colour = d.raw_colour * d.ws.x + d.raw_colour2 * d.ws.y;
    d.surface = d.raw_surface * d.ws.x + d.raw_surface2 * d.ws.y;
    d.height = (d.raw_surface.z * d.ws.x + d.raw_surface2.z * d.ws.y) / max(d.weight, 1e-6);
    return d;
}

/// Over four by four texels (four rows): their least, their span, and how hard the steepest
/// step between neighbours is as a share of that span (0 soft, 1 hard). Texels with `ok` false
/// are left out.
fn live_steps(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, r3: vec4<f32>, k0: vec4<bool>, k1: vec4<bool>, k2: vec4<bool>, k3: vec4<bool>) -> vec3<f32> {
    let h = max(max(select(vec4<f32>(0.0), r0, k0), select(vec4<f32>(0.0), r1, k1)), max(select(vec4<f32>(0.0), r2, k2), select(vec4<f32>(0.0), r3, k3)));
    let l = min(min(select(vec4<f32>(1.0), r0, k0), select(vec4<f32>(1.0), r1, k1)), min(select(vec4<f32>(1.0), r2, k2), select(vec4<f32>(1.0), r3, k3)));
    let hi = max(max(h.x, h.y), max(h.z, h.w));
    let lo = min(min(l.x, l.y), min(l.z, l.w));
    // Across: each texel less the one to its left; down: each row less the one above.
    let z3 = vec3<f32>(0.0);
    let ax = max(max(select(z3, abs(r0.yzw - r0.xyz), k0.yzw & k0.xyz), select(z3, abs(r1.yzw - r1.xyz), k1.yzw & k1.xyz)), max(select(z3, abs(r2.yzw - r2.xyz), k2.yzw & k2.xyz), select(z3, abs(r3.yzw - r3.xyz), k3.yzw & k3.xyz)));
    let z4 = vec4<f32>(0.0);
    let ay = max(max(select(z4, abs(r1 - r0), k1 & k0), select(z4, abs(r2 - r1), k2 & k1)), select(z4, abs(r3 - r2), k3 & k2));
    let steepest = max(max(max(ax.x, ax.y), ax.z), max(max(ay.x, ay.y), max(ay.z, ay.w)));
    let span = hi - lo;
    if (span <= 0.05) {
        return vec3<f32>(lo, span, 0.0);
    }
    return vec3<f32>(lo, span, smoothstep(0.25, 0.5, steepest / span));
}

/// `v` blended between texels, drawn again as a step across about a pixel where the texels
/// round about step hard (`st`, from `live_steps`), moved out over `bump`'s high parts.
fn live_step_sharp(v: f32, st: vec3<f32>, bump: f32, px_per_texel: f32) -> f32 {
    let hard = st.z;
    if (hard <= 0.0) {
        return v;
    }
    let t = (v - st.x) / st.y + bump * 1.5 * hard;
    let gain = mix(1.0, max(px_per_texel * 0.8, 1.0), hard);
    return st.x + st.y * clamp(0.5 + (t - 0.5) * gain, 0.0, 1.0);
}

/// The live materials' edges, drawn again as sharp as the screen's pixels where the texels blur
/// a hard one: across it the weight goes from its least to its most round about within about a
/// texel. A soft brush's edge, spread over many texels, is left as it is. The materials' bumps
/// finer than a texel push the edge out over their high parts and back off their low ones, so
/// rust's edge follows the rust rather than the texel grid. Two edges: of both materials
/// together against what's under them, and between the two, where one meets the other, so a
/// stroke of gold over wood has one edge, not one of the gold's and another of the wood's. Only
/// for the pixel's own colour: the parallax's steps go without it.
fn live_sharpen(d0: LiveDetail) -> LiveDetail {
    var d = d0;
    if (d.id == 0u || d.px_per_texel <= 1.0) {
        return d;
    }
    let n = i32(live.count.y);
    // Over the four by four texels round the point (a hard edge's texels can themselves be part
    // covered, so the four nearest alone can't say where the full step is): both materials
    // together, and the first's share of the two where they show.
    let c = d.corner - vec2<i32>(1);
    let p0 = live_row(c, n);
    let p1 = live_row(c + vec2<i32>(0, 1), n);
    let p2 = live_row(c + vec2<i32>(0, 2), n);
    let p3 = live_row(c + vec2<i32>(0, 3), n);
    let a0 = live_has(p0, d.id);
    let a1 = live_has(p1, d.id);
    let a2 = live_has(p2, d.id);
    let a3 = live_has(p3, d.id);
    let id2 = select(7u, d.id2, d.id2 != 0u);
    let t0 = a0 + live_has(p0, id2);
    let t1 = a1 + live_has(p1, id2);
    let t2 = a2 + live_has(p2, id2);
    let t3 = a3 + live_has(p3, id2);
    let yes = vec4<bool>(true);
    let b = d.blurred;
    var s = b;
    let st = live_steps(t0, t1, t2, t3, yes, yes, yes, yes);
    if (st.z > 0.0) {
        let bump = (d.bump.x * d.bs.x + d.bump.y * d.bs.y) / max(b, 1e-6);
        s = live_step_sharp(b, st, bump, d.px_per_texel);
        // Past the outer half of the edge, what's under is pushed out from the blur, which gets
        // shaky where the materials covered most of the texel; held to a sensible reach.
        s = max(s, b - 1.5 * (1.0 - b));
    }
    var r = 1.0;
    if (d.id2 != 0u) {
        r = d.bs.x / max(b, 1e-6);
        let e = vec4<f32>(1e-6);
        let sh = live_steps(a0 / max(t0, e), a1 / max(t1, e), a2 / max(t2, e), a3 / max(t3, e), t0 > vec4<f32>(0.05), t1 > vec4<f32>(0.05), t2 > vec4<f32>(0.05), t3 > vec4<f32>(0.05));
        if (sh.z > 0.0) {
            r = live_step_sharp(r, sh, d.bump.x - d.bump.y, d.px_per_texel);
        }
    }
    d.ws = vec2<f32>(s * r, s * (1.0 - r));
    return live_weigh(d);
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn from_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@group(3) @binding(0) var behind_tex: texture_2d<f32>;
// Occlusion from the view, at half resolution: ambient occlusion in red, the main light's
// contact shadow in green (both 1 for none).
@group(2) @binding(0) var ao_tex: texture_2d<f32>;
@group(2) @binding(1) var ao_samp: sampler;
// The key light's shadow map, and how to read it.
struct KeyShadow {
    light_vp: mat4x4<f32>,
    // Strength (0 for none), softness in shadow-map texels, normal offset, depth bias.
    params: vec4<f32>,
};
@group(2) @binding(2) var shadow_map: texture_depth_2d;
@group(2) @binding(3) var shadow_samp: sampler_comparison;
@group(2) @binding(4) var<uniform> key_shadow: KeyShadow;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var o: VsOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    o.world = v.pos;
    o.normal = v.normal;
    o.uv = v.uv;
    o.tangent = v.tangent;
    return o;
}

const PI: f32 = 3.14159265;

fn d_ggx(nh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

fn v_smith(nv: f32, nl: f32, a: f32) -> f32 {
    let k = a * 0.5;
    return 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k));
}

fn f_schlick(f0: vec3<f32>, vh: f32) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
}

fn shade(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, radiance: vec3<f32>, albedo: vec3<f32>, f0: vec3<f32>, rough: f32, metal: f32) -> vec3<f32> {
    let h = normalize(v + l);
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, v), 1e-4);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let a = max(rough * rough, 0.002);
    let spec = d_ggx(nh, a) * v_smith(nv, nl, a) * f_schlick(f0, vh);
    let diffuse = (1.0 - metal) * albedo / PI;
    return (diffuse + spec) * radiance * nl;
}

/// `shade` for an anisotropic surface: the highlight's roughness stretched across the grain
/// `gr` (unit, in the surface), by `aniso`, as glTF's anisotropy does.
fn shade_aniso(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, radiance: vec3<f32>, albedo: vec3<f32>, f0: vec3<f32>, rough: f32, metal: f32, gr: vec3<f32>, aniso: f32) -> vec3<f32> {
    let h = normalize(v + l);
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, v), 1e-4);
    let vh = max(dot(v, h), 0.0);
    let a = max(rough * rough, 0.002);
    // Rough across the grain, as smooth as before along it.
    let across = normalize(cross(n, gr));
    let at = mix(a, 1.0, aniso * aniso);
    let ab = a;
    let th = dot(across, h);
    let bh = dot(gr, h);
    let nh = dot(n, h);
    let d2 = th * th / (at * at) + bh * bh / (ab * ab) + nh * nh;
    let d = 1.0 / (PI * at * ab * d2 * d2);
    let spec = d * v_smith(nv, nl, mix(a, at, 0.5)) * f_schlick(f0, vh);
    let diffuse = (1.0 - metal) * albedo / PI;
    return (diffuse + spec) * radiance * nl;
}

fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn uv_checker(uv: vec2<f32>) -> vec3<f32> {
    let cell = floor(uv * 8.0);
    let parity = (cell.x + cell.y) - 2.0 * floor((cell.x + cell.y) * 0.5);
    let base = mix(0.16, 0.72, parity);
    let tint = mix(vec3<f32>(1.0, 0.62, 0.28), vec3<f32>(0.36, 0.6, 1.0), fract(uv.x));
    return vec3<f32>(base) * mix(vec3<f32>(1.0), tint, 0.45);
}

/// Show the mask being painted over the finished colour: a red tint over what it hides, or
/// the mask alone in grey.
fn with_mask(c: vec3<f32>, uv: vec2<f32>) -> vec4<f32> {
    let how = u32(g.params.x + 0.5);
    let o = textureSample(overlay_tex, samp, uv);
    if (how == 0u || o.a < 0.5) {
        return vec4<f32>(c, 1.0);
    }
    let shown = select(o.r, 1.0 - o.r, g.params.y > 0.5);
    if (how == 2u) {
        // Linear, so the grey on screen is the grey painted.
        return vec4<f32>(vec3<f32>(pow(shown, 2.2)), 1.0);
    }
    if (how == 3u || how == 5u) {
        // Blue, green, yellow, red as the value rises. Density keeps 0 for no island there.
        if (how == 5u && o.r < 0.002) {
            return vec4<f32>(c, 1.0);
        }
        let t = select(o.r, (o.r * 255.0 - 1.0) / 254.0, how == 5u);
        let heat = select(
            mix(vec3<f32>(0.05, 0.2, 0.9), vec3<f32>(0.1, 0.8, 0.2), t * 3.0),
            select(mix(vec3<f32>(0.1, 0.8, 0.2), vec3<f32>(0.95, 0.85, 0.1), t * 3.0 - 1.0), mix(vec3<f32>(0.95, 0.85, 0.1), vec3<f32>(0.9, 0.1, 0.05), t * 3.0 - 2.0), t > 0.6667),
            t > 0.3333);
        return vec4<f32>(mix(c, heat, 0.6), 1.0);
    }
    if (how == 4u) {
        // Islands: brass over the picked ones (1), paler over the one under the pen (0.5).
        let lit = select(vec3<f32>(0.98, 0.9, 0.62), vec3<f32>(0.85, 0.62, 0.2), o.r > 0.75);
        return vec4<f32>(mix(c, lit, select(0.0, 0.5, o.r > 0.25)), 1.0);
    }
    return vec4<f32>(mix(c, vec3<f32>(0.75, 0.06, 0.04), (1.0 - shown) * 0.6), 1.0);
}

/// Show the selection over the finished colour: what's outside it a little darker, and a
/// dashed line along its edge, the same width on screen however close the camera is.
fn with_selection(c: vec4<f32>, uv: vec2<f32>, px: vec2<f32>) -> vec4<f32> {
    let o = textureSample(selection_tex, samp, uv);
    // Look a pixel to each side: where they fall either side of the edge from this one, it's
    // on the line, which is so a pixel or two wide however many texels a pixel covers.
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    let inside = o.r > 0.5;
    var edge = 0.0;
    for (var k = 0; k < 4; k++) {
        let d = select(select(-dy, dy, k == 2), select(-dx, dx, k == 0), k < 2);
        let n = textureSampleLevel(selection_tex, samp, uv + d, 0.0).r > 0.5;
        if (n != inside) {
            edge = 1.0;
        }
    }
    if (o.a < 0.5 || g.params.w > 0.5) {
        return c;
    }
    var rgb = c.rgb * mix(0.55, 1.0, o.r);
    let dash = step(0.5, fract((px.x + px.y) / 12.0));
    rgb = mix(rgb, vec3<f32>(dash * 0.9 + 0.02), edge);
    return vec4<f32>(rgb, 1.0);
}

/// Parallax occlusion: where the view ray really meets the height field, taking level height
/// (0.5) as the surface the mesh draws, so flat areas stay put and raised or sunken detail
/// shifts and hides what's behind it as the view turns.
///
/// `parallax_shift` gives how far across the texture the ray runs over the whole height range
/// (the uv at height h is uv + shift * (h - 0.5)), and the most steps the march takes; zero
/// steps when there's no depth to see here.
fn parallax_shift(uv: vec2<f32>, v: vec3<f32>, t: vec3<f32>, b_up: vec3<f32>, ng: vec3<f32>, world_per_uv: f32, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    let relief = g.misc.y;
    if (relief <= 0.0 || g.params.z > 0.5) {
        return vec3<f32>(0.0);
    }
    // The view in texture space: +u along t, +v down the image (against b_up).
    let vt = vec3<f32>(dot(v, t), -dot(v, b_up), dot(v, ng));
    if (vt.z < 0.05) {
        return vec3<f32>(0.0);
    }
    // How far across the texture the ray moves per unit of height, at full relief. It fades
    // out towards grazing angles, where the ray would run long past the UV island's edge
    // into padding.
    // And near a UV island's edge, read from the island coverage blurred across about 32
    // texels, so the depth eases off before the seam instead of stopping dead at it.
    let near_edge = textureSampleLevel(normal_tex, samp, uv, 5.0).a;
    let fade = smoothstep(0.3, 0.7, vt.z) * smoothstep(0.55, 0.95, near_edge);
    var shift = vt.xy / vt.z * (relief / max(world_per_uv, 1e-6)) * fade;
    // At most a twentieth of the texture across the whole height range.
    let len = length(shift);
    if (len > 0.05) {
        shift *= 0.05 / len;
    }
    // Shortened so neither end of the ray leaves the island: the shift then goes to nothing
    // smoothly at the edge. Stopping the march where it ran off instead sent every pixel
    // whose ray crossed the edge to the same few texels there, a smeared band along it.
    let off_top = textureSampleLevel(normal_tex, samp, uv + shift * 0.5, 0.0).a < 0.5;
    let off_bottom = textureSampleLevel(normal_tex, samp, uv - shift * 0.5, 0.0).a < 0.5;
    if (off_top || off_bottom) {
        var ok = 0.0;
        var bad = 1.0;
        for (var j = 0; j < 6; j++) {
            let mid = (ok + bad) * 0.5;
            let a = textureSampleLevel(normal_tex, samp, uv + shift * (0.5 * mid), 0.0).a;
            let b = textureSampleLevel(normal_tex, samp, uv - shift * (0.5 * mid), 0.0).a;
            if (a >= 0.5 && b >= 0.5) {
                ok = mid;
            } else {
                bad = mid;
            }
        }
        shift *= ok;
    }
    // A step per screen pixel the shift spans is all the march needs (the halving below
    // finds the crossing between steps), up to 64 at grazing views and 16 face-on. From afar
    // the whole height range is a pixel or two across, and dozens of steps there were spent
    // inside one pixel; under a quarter of a pixel the shift can't be seen at all.
    let pixels = length(shift) / max(max(length(dx), length(dy)), 1e-7);
    if (pixels < 0.25) {
        return vec3<f32>(0.0);
    }
    return vec3<f32>(shift, clamp(ceil(pixels), 4.0, mix(64.0, 16.0, vt.z)));
}

/// Where the ray along `shift` first meets the texels' height field, marched in `steps`: the
/// uv there, then the height.
fn parallax_march(uv: vec2<f32>, shift: vec2<f32>, steps: f32, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    // From the top of the range (height 1) down to the bottom (0).
    let n = i32(steps);
    var prev_h = 1.0;
    var prev_d = 1.0 - textureSampleGrad(mat_tex, samp, uv + shift * 0.5, dx, dy).b;
    for (var k = 1; k <= n; k++) {
        let h = 1.0 - f32(k) / steps;
        let here = uv + shift * (h - 0.5);
        // Off the island (into padding, which belongs to no surface): stop where it was.
        if (textureSampleGrad(normal_tex, samp, here, dx, dy).a < 0.5) {
            return vec3<f32>(uv + shift * (prev_h - 0.5), prev_h);
        }
        let d = h - textureSampleGrad(mat_tex, samp, here, dx, dy).b;
        if (d <= 0.0) {
            // Between the last step and this one: halve in on where the ray crossed the
            // surface, then settle between the last two guesses.
            var hi = prev_h;
            var lo = h;
            var d_hi = prev_d;
            var d_lo = d;
            for (var j = 0; j < 5; j++) {
                let mid = (hi + lo) * 0.5;
                let dm = mid - textureSampleGrad(mat_tex, samp, uv + shift * (mid - 0.5), dx, dy).b;
                if (dm <= 0.0) {
                    lo = mid;
                    d_lo = dm;
                } else {
                    hi = mid;
                    d_hi = dm;
                }
            }
            let w = d_hi / max(d_hi - d_lo, 1e-5);
            let at = mix(hi, lo, w);
            return vec3<f32>(uv + shift * (at - 0.5), at);
        }
        prev_h = h;
        prev_d = d;
    }
    return vec3<f32>(uv + shift * (-0.5), 0.0);
}

/// The march's meeting point moved to where the ray meets the height with a live material's
/// finer bumps added (`live_detail`), which the march's steps through the texels can't see.
/// The bumps are small next to the steps, so a few secant steps from the texels' answer find
/// it; the model's point moves with the uv, for materials laid on the surface.
fn live_relief(uv0: vec2<f32>, hit: vec3<f32>, shift: vec2<f32>, world: vec3<f32>, normal: vec3<f32>, along: DwDuv, dw_dx: vec3<f32>, dw_dy: vec3<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    var h0 = hit.z;
    var f0 = h0 - live_height_at(uv0, h0, shift, world, normal, along, dw_dx, dw_dy, dx, dy);
    if (abs(f0) < 1e-4) {
        return hit.xy;
    }
    var h1 = clamp(h0 - f0, 0.0, 1.0);
    var f1 = h1 - live_height_at(uv0, h1, shift, world, normal, along, dw_dx, dw_dy, dx, dy);
    for (var k = 0; k < 3; k++) {
        if (abs(f1) < 1e-4 || abs(f1 - f0) < 1e-6) {
            break;
        }
        let h2 = clamp(h1 - f1 * (h1 - h0) / (f1 - f0), 0.0, 1.0);
        h0 = h1;
        f0 = f1;
        h1 = h2;
        f1 = h1 - live_height_at(uv0, h1, shift, world, normal, along, dw_dx, dw_dy, dx, dy);
    }
    let at = uv0 + shift * (h1 - 0.5);
    // Never off the island the march kept to.
    if (textureSampleLevel(normal_tex, samp, at, 0.0).a < 0.5) {
        return hit.xy;
    }
    return at;
}

/// The height, texels and live bumps together, where the ray is at height `h`.
fn live_height_at(uv0: vec2<f32>, h: f32, shift: vec2<f32>, world: vec3<f32>, normal: vec3<f32>, along: DwDuv, dw_dx: vec3<f32>, dw_dy: vec3<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    let d = shift * (h - 0.5);
    let q = uv0 + d;
    let base = textureSampleGrad(mat_tex, samp, q, dx, dy).b;
    return base + live_detail(world + along.du * d.x + along.dv * d.y, normal, q, dw_dx, dw_dy, dx, dy).surface.z;
}

/// The surface as lit, everything opaque (a view without see-through surfaces).
@fragment
fn fs_main(i: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_frag(i, front, 0u);
}

/// The scene a see-through surface is seen against: its front faces left out, its back faces
/// (the far wall of a bottle) as they are.
@fragment
fn fs_behind(i: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_frag(i, front, 1u);
}

/// The front faces of see-through surfaces alone, over what's behind them.
@fragment
fn fs_see(i: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_frag(i, front, 2u);
}

/// Below this much transmission a surface is drawn as opaque.
const SEE_MIN: f32 = 0.02;

/// How much of a see-through surface's colour is what's behind it, bent and blurred: the point
/// where the light leaves (after `thickness`, along the refracted ray) is where on screen the
/// scene is read from, and its roughness picks how soft.
fn see_behind(world: vec3<f32>, n: vec3<f32>, v: vec3<f32>, rough: f32) -> vec3<f32> {
    let ior = max(glass.x, 1.0);
    var rd = refract(-v, n, 1.0 / ior);
    if (dot(rd, rd) < 0.5) {
        rd = -v;
    }
    let thick = glass.y * 2.0 * g.ibl.y;
    let c = g.view_proj * vec4<f32>(world + rd * thick, 1.0);
    let uv = clamp(vec2<f32>(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5), vec2<f32>(0.002), vec2<f32>(0.998));
    // Rough surfaces scatter what they pass: up to a very soft picture at full roughness.
    let lod = min(rough * rough * 1.6 + rough * 0.4, 1.0) * max(f32(textureNumLevels(behind_tex)) - 3.0, 0.0);
    return textureSampleLevel(behind_tex, env_samp, uv, lod).rgb;
}

/// `stage`: 0 everything opaque, 1 the scene behind see-through surfaces, 2 those surfaces.
fn shade_frag(i: VsOut, front: bool, stage: u32) -> vec4<f32> {
    var ng = normalize(i.normal);
    if (!front) {
        ng = -ng;
    }
    // Normal map: +X along the tangent (+u), +Y towards the top of the image (-v).
    let t = normalize(i.tangent.xyz - ng * dot(ng, i.tangent.xyz));
    let b_up = -cross(ng, t) * i.tangent.w;
    let v = normalize(g.cam_pos.xyz - i.world);

    // Derivatives first, while every pixel of the quad is still here.
    let duv_dx = dpdx(i.uv);
    let duv_dy = dpdy(i.uv);
    let dw_dx = dpdx(i.world);
    let dw_dy = dpdy(i.world);
    let world_per_uv = sqrt(dot(dpdx(i.world), dpdx(i.world)) + dot(dpdy(i.world), dpdy(i.world)))
        / max(sqrt(dot(duv_dx, duv_dx) + dot(duv_dy, duv_dy)), 1e-8);
    let along = dw_duv(dw_dx, dw_dy, duv_dx, duv_dy);
    let pom = parallax_shift(i.uv, v, t, b_up, ng, world_per_uv, duv_dx, duv_dy);
    var uv = i.uv;
    if (pom.z > 0.0) {
        let hit = parallax_march(i.uv, pom.xy, pom.z, duv_dx, duv_dy);
        uv = hit.xy;
        if (live.count.x > 0.5) {
            uv = live_relief(i.uv, hit, pom.xy, i.world, i.normal, along, dw_dx, dw_dy, duv_dx, duv_dy);
        }
    }
    // The model's point the ray reached, for materials laid on the surface.
    let duv = uv - i.uv;
    let world_at = i.world + along.du * duv.x + along.dv * duv.y;

    // Cut out where it was painted see-through; green is the clear coat.
    let extra = textureSampleGrad(extra_tex, samp, uv, duv_dx, duv_dy);
    if (extra.r < 0.5) {
        discard;
    }
    let coat = extra.g;
    // See-through front faces are left out of the scene they're seen against, and are the only
    // thing the pass over it draws.
    let sees = extra.b > SEE_MIN && front;
    if ((stage == 1u && sees) || (stage == 2u && !sees)) {
        discard;
    }
    // The far wall of a see-through surface lets the scene through it too, over the clear view.
    let far_wall = stage == 1u && !front && extra.b > SEE_MIN;
    let trans = select(0.0, extra.b, stage == 2u || far_wall);
    let fx = textureSampleGrad(effects_tex, samp, uv, duv_dx, duv_dy);
    let an = textureSampleGrad(aniso_tex, samp, uv, duv_dx, duv_dy);
    let sheen = fx.r;
    let subsurface = fx.g;
    var nt = textureSampleGrad(normal_tex, samp, uv, duv_dx, duv_dy).xyz * 2.0 - vec3<f32>(1.0);
    let col_glow = textureSampleGrad(color_tex, samp, uv, duv_dx, duv_dy);
    var albedo = col_glow.rgb;
    // Glow: light of the surface's own colour, as strong as painted (alpha).
    let glow = col_glow.a;
    var mat = textureSampleGrad(mat_tex, samp, uv, duv_dx, duv_dy);
    // A live material's detail, finer than the texels.
    let ld = live_sharpen(live_detail(world_at, i.normal, uv, dw_dx, dw_dy, duv_dx, duv_dy));
    // Its bumps' slope across the screen, from neighbouring pixels (so out here, where every
    // pixel of the quad still runs), taken onto U and V and made as steep as the normal map
    // makes the texels' height (texset.rs's normal_strength: 20 per texel at 2048).
    let lh_dx = dpdxFine(ld.height);
    let lh_dy = dpdyFine(ld.height);
    let lid = f32(ld.id + ld.id2 * 8u);
    let same_id = dpdxFine(lid) == 0.0 && dpdyFine(lid) == 0.0;
    if (any(ld.colour != vec3<f32>(0.0)) || any(ld.surface != vec3<f32>(0.0)) || any(ld.ws != ld.bs)) {
        albedo = from_srgb(clamp(live_relay(to_srgb(albedo), ld.coarse, ld.coarse2, ld) + ld.colour, vec3<f32>(0.0), vec3<f32>(1.0)));
        // Roughness and metalness take the same edges, where the materials bring them.
        let rm = vec3<f32>(mat.rg, 0.0);
        let rm1 = vec3<f32>(select(mat.rg, ld.coarse_surface, ld.coarse_surface >= vec2<f32>(0.0)), 0.0);
        let rm2 = vec3<f32>(select(mat.rg, ld.coarse_surface2, ld.coarse_surface2 >= vec2<f32>(0.0)), 0.0);
        let edged = live_relay(rm, rm1, rm2, ld).xy;
        mat = vec4<f32>(clamp(vec3<f32>(edged, mat.b) + ld.surface, vec3<f32>(0.0), vec3<f32>(1.0)), mat.a);
        let det = duv_dx.x * duv_dy.y - duv_dx.y * duv_dy.x;
        // Where the quad straddles two materials, or none, the difference isn't a slope.
        if (same_id && abs(det) > 1e-14) {
            let dh_du = (lh_dx * duv_dy.y - lh_dy * duv_dx.y) / det;
            let dh_dv = (lh_dy * duv_dx.x - lh_dx * duv_dy.x) / det;
            let k = 20.0 / 2048.0 * ld.weight;
            // Image rows run down, so V's slope flips, as in composite.wgsl.
            var tilt = vec2<f32>(-dh_du, dh_dv) * k;
            // No steeper than about 70 degrees, so a seam in the quad can't flip it over.
            let lt = length(tilt);
            if (lt > 3.0) {
                tilt *= 3.0 / lt;
            }
            nt = vec3<f32>(nt.xy + tilt * nt.z, nt.z);
        }
    }
    var n = normalize(t * nt.x + b_up * nt.y + ng * nt.z);

    let mode = u32(g.params.z + 0.5);
    if (mode == 2u) {
        albedo = uv_checker(i.uv);
    }
    if (mode == 1u) {
        return with_selection(with_mask(albedo, uv), uv, i.clip.xy);
    }
    if (mode == 3u) {
        return with_selection(with_mask(pow(n * 0.5 + vec3<f32>(0.5), vec3<f32>(2.2)), uv), uv, i.clip.xy);
    }

    if (mode == 2u) {
        n = ng;
    }
    let rough = select(clamp(mat.r, 0.04, 1.0), 0.55, mode == 2u);
    let metal = select(mat.g, 0.0, mode == 2u);
    let occ = occlusion_at(i.clip.xy, length(i.world - g.cam_pos.xyz));
    let ao = select(mat.a * occ.r, 1.0, mode == 2u);
    let contact = select(occ.g * key_lit(i.world, ng), 1.0, mode == 2u);
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    // Transmission takes the place of diffuse light, as in glTF.
    let albedo_d = albedo * (1.0 - trans);

    let key = g.key_dir.xyz;
    let fill = g.fill_dir.xyz;
    // Rim light sits behind the model relative to the camera.
    let rim = normalize(-v + vec3<f32>(0.0, 0.6, 0.0));

    // Anisotropy: the grain's way across the texture (half the doubled angle) taken onto the
    // surface; with none, zero and the surface shades as before.
    let way2 = an.gb * 2.0 - vec2<f32>(1.0);
    let aniso = select(an.r, 0.0, mode == 2u || dot(way2, way2) < 1e-4);
    let half_angle = 0.5 * atan2(way2.y, way2.x);
    let gw = t * cos(half_angle) - b_up * sin(half_angle);
    let gr = normalize(gw - n * dot(n, gw));
    // Reflections bend as off fibres running along the grain (Filament's bent normal).
    let bent_t = cross(gr, v);
    let bent_n = cross(bent_t, gr);
    let n_spec = normalize(mix(n, bent_n, aniso * clamp(5.0 * rough, 0.0, 1.0)));
    let r = reflect(-v, n_spec);
    var color = vec3<f32>(0.0);
    if (g.env.x > 0.5 && mode != 2u) {
        // Lit by the environment, split-sum style: reflections from the GGX-prefiltered
        // environment weighed by the table, the light rough surfaces lose to single scattering
        // given back (multi-scatter), diffuse from the harmonics, and occlusion that dims
        // reflections as well as diffuse, more so on rough surfaces.
        let nv = clamp(dot(n, v), 1e-4, 1.0);
        let lut_uv = vec2<f32>(nv, rough) * (f32(31) / 32.0) + vec2<f32>(0.5 / 32.0);
        let ab = textureSampleLevel(brdf_lut, env_samp, lut_uv, 0.0).rg;
        let fss = f0 * ab.x + vec3<f32>(ab.y);
        let ess = ab.x + ab.y;
        let favg = f0 + (vec3<f32>(1.0) - f0) / 21.0;
        let fms = fss * favg / (vec3<f32>(1.0) - (1.0 - ess) * favg);
        let e = irradiance(n);
        let spec = spec_at(r, rough) * fss + fms * (1.0 - ess) * e / 3.14159265;
        let kd = (vec3<f32>(1.0) - fss - fms * (1.0 - ess)) * (1.0 - metal);
        // Subsurface: light wraps further round the form (as if from a softer normal), and
        // some comes through from behind, warmed.
        let e_soft = mix(e, irradiance(ng) * 0.6 + e * 0.4, subsurface * 0.6);
        let through = irradiance(-n) * albedo * vec3<f32>(1.0, 0.55, 0.4) * subsurface * 0.35;
        let diffuse = kd * albedo_d * e_soft / 3.14159265 + through * (1.0 - trans) / 3.14159265;
        let spec_ao = clamp(pow(nv + ao, exp2(-16.0 * rough - 1.0)) - 1.0 + ao, 0.0, 1.0);
        color = (diffuse * ao + spec * spec_ao) * contact;
        // Sheen: the soft light along cloth's edges, strongest at grazing angles.
        if (sheen > 0.0) {
            let rim = pow(1.0 - nv, 2.5);
            color += sheen * rim * (e / 3.14159265) * mix(vec3<f32>(1.0), albedo, 0.4) * 1.8 * ao;
        }
    } else {
        if (aniso > 0.0) {
            color = shade_aniso(n, v, key, g.key_col.rgb, albedo_d, f0, rough, metal, gr, aniso) * contact;
            color += shade_aniso(n, v, fill, g.fill_col.rgb, albedo_d, f0, rough, metal, gr, aniso);
            color += shade_aniso(n, v, rim, g.rim_col.rgb, albedo_d, f0, rough, metal, gr, aniso);
        } else {
            color = shade(n, v, key, g.key_col.rgb, albedo_d, f0, rough, metal) * contact;
            color += shade(n, v, fill, g.fill_col.rgb, albedo_d, f0, rough, metal);
            color += shade(n, v, rim, g.rim_col.rgb, albedo_d, f0, rough, metal);
        }
        let hemi = mix(g.ground.rgb, g.sky.rgb, n.y * 0.5 + 0.5);
        let env_spec = mix(g.ground.rgb, g.sky.rgb * 1.4, r.y * 0.5 + 0.5) * f_schlick(f0, max(dot(n, v), 0.0)) * (1.0 - rough * 0.7);
        color += (hemi * albedo_d * (1.0 - metal) + env_spec) * ao;
        let nv = clamp(dot(n, v), 0.0, 1.0);
        color += sheen * pow(1.0 - nv, 2.5) * (hemi + g.key_col.rgb * 0.3) * mix(vec3<f32>(1.0), albedo, 0.4) * 1.8 * ao;
        // Subsurface under a rig: light wraps past the terminator, warmed, and a little comes
        // through from behind.
        let nl = dot(n, key);
        let wrap = max((nl + 0.6) / 1.6, 0.0) - max(nl, 0.0);
        color += subsurface * albedo * vec3<f32>(1.0, 0.45, 0.3) * wrap * g.key_col.rgb * 0.9;
        color += subsurface * albedo * vec3<f32>(1.0, 0.55, 0.4) * max(-nl, 0.0) * g.key_col.rgb * 0.15;
    }

    if (mode != 2u) {
        color += albedo * glow * GLOW_STRENGTH;
        // Clear coat: a smooth varnish over everything, reflecting along the surface's own
        // shape (not its bumps), taking its share of the light from what's under it.
        if (coat > 0.0) {
            let nv_c = clamp(dot(ng, v), 1e-4, 1.0);
            let fc = f_schlick(vec3<f32>(0.04), nv_c) * coat;
            let rc = reflect(-v, ng);
            var coat_light = vec3<f32>(0.0);
            if (g.env.x > 0.5) {
                coat_light = spec_at(rc, 0.04);
            } else {
                coat_light = shade(ng, v, g.key_dir.xyz, g.key_col.rgb, vec3<f32>(0.0), vec3<f32>(1.0), 0.06, 0.0) + mix(g.ground.rgb, g.sky.rgb * 1.4, rc.y * 0.5 + 0.5);
            }
            color = color * (vec3<f32>(1.0) - fc) + coat_light * fc;
        }
    }
    var shown = aces(color * g.misc.x);
    if (far_wall) {
        // Drawn over what's behind it, which shows through by what it lets pass.
        let f0t = pow((glass.x - 1.0) / (glass.x + 1.0), 2.0);
        let nvt = clamp(dot(n, v), 0.0, 1.0);
        let reflected = f0t + (1.0 - f0t) * pow(1.0 - nvt, 5.0);
        let pass_through = trans * (1.0 - reflected) * (1.0 - metal);
        var out = with_selection(with_mask(shown, uv), uv, i.clip.xy);
        out.a = 1.0 - pass_through * dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
        return out;
    }
    if (trans > 0.0) {
        // What's behind, tinted by the surface's colour and let through by what it doesn't
        // reflect (Fresnel, from the index of refraction).
        let f0t = pow((glass.x - 1.0) / (glass.x + 1.0), 2.0);
        let nvt = clamp(dot(n, v), 0.0, 1.0);
        let reflected = f0t + (1.0 - f0t) * pow(1.0 - nvt, 5.0);
        shown += see_behind(i.world, n, v, rough) * albedo * trans * (1.0 - reflected) * (1.0 - metal);
    }
    return with_selection(with_mask(shown, uv), uv, i.clip.xy);
}

/// The view's occlusion here (ambient, contact), from the half-resolution buffer: of the four
/// texels around, those on this same surface (about as far from the camera), so a crease's
/// shading doesn't bleed over the edge of what's in front of it.
fn occlusion_at(clip: vec2<f32>, dist: f32) -> vec2<f32> {
    let dims = vec2<i32>(textureDimensions(ao_tex));
    if (dims.x <= 1) {
        return vec2<f32>(1.0);
    }
    let h = clip * 0.5 - vec2<f32>(0.5);
    let base = vec2<i32>(floor(h));
    let f = fract(h);
    var sum = vec2<f32>(0.0);
    var total = 0.0;
    for (var y = 0; y < 2; y++) {
        for (var x = 0; x < 2; x++) {
            let q = clamp(base + vec2<i32>(x, y), vec2<i32>(0), dims - vec2<i32>(1));
            let v = textureLoad(ao_tex, q, 0);
            let bw = select(1.0 - f.x, f.x, x == 1) * select(1.0 - f.y, f.y, y == 1);
            let w = bw * (exp(-abs(v.b - dist) / (dist * 0.015 + 1e-4)) + 1e-4);
            sum += v.rg * w;
            total += w;
        }
    }
    return sum / max(total, 1e-8);
}

/// How much of the key light reaches here past the model itself, softened over a few texels
/// of its shadow map (1 lit, 0 in shadow).
fn key_lit(world: vec3<f32>, n: vec3<f32>) -> f32 {
    let k = key_shadow.params;
    if (k.x <= 0.0) {
        return 1.0;
    }
    let c = key_shadow.light_vp * vec4<f32>(world + n * k.z, 1.0);
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || c.z > 1.0) {
        return 1.0;
    }
    let texel = 1.0 / f32(textureDimensions(shadow_map).x);
    // A ring of taps turned a little each pixel, for a soft edge without a pattern.
    let turn = fract(sin(dot(world.xz, vec2<f32>(12.9898, 78.233))) * 43758.5453) * TAU;
    var sum = 0.0;
    for (var i = 0u; i < 12u; i++) {
        let a = turn + f32(i) * 2.39996;
        let r = sqrt((f32(i) + 0.5) / 12.0) * k.y * texel;
        sum += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(cos(a), sin(a)) * r, c.z - k.w);
    }
    return mix(1.0, sum / 12.0, k.x);
}

/// For occlusion: the surface's normal, turned to face the camera.
@fragment
fn fs_gbuf(i: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(i.normal);
    let towards = g.cam_pos.xyz - i.world;
    return vec4<f32>(select(-n, n, dot(n, towards) >= 0.0), 1.0);
}

// ---------------------------------------------------------------- where each pixel lands

struct UvIdOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) material: u32,
};

/// The texture set comes in as the instance number, so one buffer of draws covers them all.
@vertex
fn vs_uv_id(v: VsIn, @builtin(instance_index) material: u32) -> UvIdOut {
    var o: UvIdOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    o.uv = v.uv;
    o.material = material;
    return o;
}

/// UV and texture set under each pixel; alpha 1 where the model is.
@fragment
fn fs_uv_id(i: UvIdOut) -> @location(0) vec4<f32> {
    return vec4<f32>(i.uv, f32(i.material), 1.0);
}

// ---------------------------------------------------------------- environment and floor

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

/// One triangle over the whole view, at the far plane.
@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - vec2<f32>(1.0);
    var o: SkyOut;
    o.clip = vec4<f32>(p, 1.0, 1.0);
    o.ndc = p;
    return o;
}

@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let near = g.inv_view_proj * vec4<f32>(i.ndc, 0.0, 1.0);
    let far = g.inv_view_proj * vec4<f32>(i.ndc, 1.0, 1.0);
    let d = normalize(far.xyz / far.w - near.xyz / near.w);
    let c = env_at(d, g.env.z * g.env.y);
    return vec4<f32>(aces(c * g.misc.x), 1.0);
}

struct GroundOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
};

/// A square on the floor under the model, two triangles.
@vertex
fn vs_ground(@builtin(vertex_index) i: u32) -> GroundOut {
    let corners = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    let c = corners[i];
    let world = vec3<f32>(g.shadow.x + c.x * g.shadow.w, g.shadow.y, g.shadow.z + c.y * g.shadow.w);
    var o: GroundOut;
    o.clip = g.view_proj * vec4<f32>(world, 1.0);
    o.local = c;
    return o;
}

/// A soft dark pool, darkest under the middle, gone by the square's edge.
@fragment
fn fs_ground(i: GroundOut) -> @location(0) vec4<f32> {
    let r = length(i.local);
    let a = g.env_rot.z * (1.0 - smoothstep(0.15, 1.0, r)) * 0.85;
    return vec4<f32>(0.0, 0.0, 0.0, a);
}

// ---------------------------------------------------------------- the texture laid flat

struct FlatOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_flat(@builtin(vertex_index) i: u32) -> FlatOut {
    let corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    let c = corners[i];
    var o: FlatOut;
    o.clip = vec4<f32>(g.flat.xy + c * g.flat.zw, 0.5, 1.0);
    o.uv = c;
    return o;
}

/// The texture as painted, unlit, with the mask and selection shown the way they are on the
/// model.
@fragment
fn fs_flat(i: FlatOut) -> @location(0) vec4<f32> {
    let c = textureSample(color_tex, samp, i.uv).rgb;
    return with_selection(with_mask(c, i.uv), i.uv, i.clip.xy);
}
