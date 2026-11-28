// Projection painting. The mesh is drawn in UV space, one fragment per texel of the paint
// layer. Each fragment projects its surface point through the camera and asks whether any dab
// (a screen-space ellipse) covers it, and whether the camera can actually see that point.
// Strokes therefore cross UV seams and stretched UVs without breaking up, the way they look on
// screen.
//
// A stroke builds up in `stroke` (one float per texel): each dab pulls the texel towards its
// strength at the brush's flow rate, never past it, so overlapping dabs can't exceed the
// stroke's opacity. The layer is then written as the copy taken when the stroke started
// (`base_*`) with the stroke laid over it, so repainting a texel never compounds.
//
// The copy and the stroke hold only the tiles the stroke can reach, packed into slots (see
// `slots`); the app copies each tile in before the first frame whose dabs can reach it.

struct Stroke {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // Viewport size in pixels, dab count, mode.
    viewport: vec4<f32>,
    // Paint values: sRGB colour, then roughness, metalness, height and glow.
    colour: vec4<f32>,
    material: vec4<f32>,
    // Channels the brush paints: colour, rough, metal, height (0 or 1).
    channels: vec4<f32>,
    // Hardness, fill opacity, then whether the brush texture's roughness and metalness replace
    // the brush's own (0 or 1).
    shape: vec4<f32>,
    // Brush texture: projection (0 none, 1 surface, 2 UV, 3 view), repeats per unit, then the
    // cosine and sine of its rotation.
    tex: vec4<f32>,
    // Tip: stamped (0 round, 1 stamp, 2 a decal's solid square), the stamp's size in texels,
    // then the grain's repeats per unit and its depth (0 is no grain).
    tip: vec4<f32>,
    // Projecting straight along one direction (a decal) rather than from the eye: the
    // direction towards the eye, then 1 when it applies.
    along: vec4<f32>,
    // The brush texture's shift across and up, in repeats; then 1 when the brush paints glow.
    shift: vec4<f32>,
    // Symmetry: the centre, then a number: which axes are mirrored as a mask (x 1, y 2, z 4),
    // above them the axis a turn goes round plus one (2 bits), then how many copies it makes
    // (5 bits). See symmetry_mask in brush.rs.
    mirror: vec4<f32>,
    // 1 when the brush paints clear coat, then how much; then the sheen and the subsurface it
    // paints, -1 for none.
    coat: vec4<f32>,
    // The anisotropy it paints (-1 for none), then the stroke's way on screen (zero: along U);
    // then the transmission it paints (-1 for none).
    aniso: vec4<f32>,
    // 1 while drawing stand-ins: triangles that paint their own texels but are placed on screen
    // by stand-in positions (unfolded for a wrapping decal, set beside a seam in the flat view),
    // which nothing hides and which always face the brush. Then 1 when the texture's surface
    // alpha is its transmission, then 1 when the model is longer front to back than across.
    stand_in: vec4<f32>,
    // The texture's tiles across, the copy's tiles across, and where in `tiles` to flag a
    // texel reached in a tile the copy doesn't hold.
    copy: vec4<f32>,
    // A gradient's two ends in viewport pixels, then its far colour (the near one is `colour`).
    gradient: vec4<f32>,
    gradient_to: vec4<f32>,
    // The live material the stroke lays: its id in the layer, 0 for plain colour.
    live: vec4<u32>,
    // Which way the brush texture's grain runs: 0 none, 1 along U, 2 along V (see Grain in
    // brush_texture.rs).
    grain: vec4<f32>,
};

struct Dab {
    // Centre in viewport pixels, then the ellipse's long axis (unit vector).
    center_axis: vec4<f32>,
    // Radius in pixels, squash across the axis (1 = round), strength, flow.
    params: vec4<f32>,
    // The stamp's turn on screen: cosine and sine.
    turn: vec4<f32>,
};

const MODE_PAINT: u32 = 0u;
const MODE_ERASE: u32 = 1u;
const MODE_FILL: u32 = 2u;
// Erase everywhere the selection allows, as a fill does: for Cut.
const MODE_CLEAR: u32 = 3u;
const TILE: u32 = 256u;
// Samples in a blur: more is smoother, and each costs a read for every texel the brush covers.
const BLUR_TAPS: i32 = 40;
const NO_SLOT: u32 = 0xffffffffu;

@group(0) @binding(0) var<uniform> s: Stroke;
@group(0) @binding(1) var<storage, read> dabs: array<Dab>;
@group(0) @binding(2) var dist: texture_2d<f32>;
// The stroke so far, and below the copy of the layer, packed by slot like the copy.
@group(0) @binding(3) var stroke: texture_storage_2d<r32float, read_write>;
@group(0) @binding(4) var base_color: texture_2d<f32>;
@group(0) @binding(5) var base_mat: texture_2d<f32>;
@group(0) @binding(6) var base_cov: texture_2d<f32>;
// Alpha (red) and its coverage (green) as they were when the stroke began.
@group(0) @binding(16) var base_extra: texture_2d<f32>;
// Sheen and its coverage, subsurface and its coverage, likewise.
@group(0) @binding(17) var base_effects: texture_2d<f32>;
// Anisotropy, its grain's direction as a doubled angle, and its coverage, likewise.
@group(0) @binding(18) var base_aniso: texture_2d<f32>;
// Transmission (red) and its coverage (green), likewise.
@group(0) @binding(21) var base_trans: texture_2d<f32>;
// Which live material each texel showed, for layers that say (see live.rs).
@group(0) @binding(23) var base_ids: texture_2d<u32>;
@group(0) @binding(7) var<storage, read_write> tiles: array<atomic<u32>>;
// The same, since the compositor last looked: it composites only these (and their neighbours).
@group(0) @binding(19) var<storage, read_write> frame_tiles: array<atomic<u32>>;
@group(0) @binding(8) var brush_colour: texture_2d<f32>;
@group(0) @binding(9) var brush_height: texture_2d<f32>;
// Glow, sheen and subsurface, for a texture that brings them (s.stand_in.w says which).
@group(0) @binding(22) var brush_effects: texture_2d<f32>;
@group(0) @binding(10) var brush_sampler: sampler;
@group(0) @binding(11) var tip_stamp: texture_2d<f32>;
@group(0) @binding(12) var grain_tex: texture_2d<f32>;
@group(0) @binding(13) var edge_sampler: sampler;
// Where strokes reach: white is selected. One white texel when nothing is.
@group(0) @binding(14) var selection: texture_2d<f32>;
// What the view showed, unlit, for clone and smudge (sRGB bytes, alpha 0 off the model).
@group(0) @binding(15) var source_view: texture_2d<f32>;
// Each tile's slot in the copy, row after row, or NO_SLOT.
@group(0) @binding(20) var<storage, read> slots: array<u32>;

/// Where the copy holds `texel` of the layer, or -1 when it holds none of its tile.
fn in_copy(texel: vec2<i32>) -> vec2<i32> {
    let t = vec2<u32>(texel) / TILE;
    let slot = slots[t.y * u32(s.copy.x) + t.x];
    if (slot == NO_SLOT) {
        return vec2<i32>(-1);
    }
    let cols = u32(s.copy.y);
    return vec2<i32>(vec2<u32>(slot % cols, slot / cols) * TILE + vec2<u32>(texel) % TILE);
}

/// The stroke so far at `at` in the copy: none where it holds nothing.
fn stroke_at(at: vec2<i32>) -> f32 {
    if (at.x < 0) {
        return 0.0;
    }
    return textureLoad(stroke, at).r;
}

/// A dab reached a texel in a tile the copy doesn't hold: flag it, for the app to hear of.
fn missed() {
    atomicStore(&tiles[u32(s.copy.z)], 1u);
}

fn selected(texel: vec2<i32>) -> f32 {
    let last = vec2<i32>(textureDimensions(selection)) - vec2<i32>(1);
    return textureLoad(selection, min(texel, last), 0).r;
}

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct UvOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_uv(v: VsIn) -> UvOut {
    var o: UvOut;
    o.clip = vec4<f32>(v.uv.x * 2.0 - 1.0, 1.0 - v.uv.y * 2.0, 0.0, 1.0);
    o.world = v.pos;
    o.normal = v.normal;
    o.uv = v.uv;
    return o;
}

// ---------------------------------------------------------------- brush texture

/// What the brush lays down at a texel: colour with alpha (how much of it lands), height,
/// roughness and metalness.
struct Ink {
    colour: vec4<f32>,
    height: f32,
    rough: f32,
    metal: f32,
    // How much light passes through: the slider, or the texture's own where it has some.
    trans: f32,
    // Glow, sheen and subsurface from the texture's effects map (0 without one).
    fx: vec3<f32>,
};

/// Which of glow, sheen, subsurface and cut-out (1, 2, 4, 8) the brush texture brings.
fn has_fx(bit: u32) -> bool {
    return (u32(s.stand_in.w) & bit) != 0u;
}

fn turn(c: vec2<f32>) -> vec2<f32> {
    let cs = s.tex.zw;
    return vec2<f32>(c.x * cs.x - c.y * cs.y, c.x * cs.y + c.y * cs.x);
}

/// A look-up, laid in hexagons that each take the texture from a different place when the
/// brush breaks up its repeats (`s.copy.w`), so the tile's grid doesn't show across a big
/// surface; neighbouring hexagons blend where they meet, the higher and lighter one winning,
/// so the join follows the material's own shapes rather than a soft cross-fade.
fn ink_at(c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> Ink {
    if (s.copy.w < 0.5) {
        return ink_one(c, dx, dy);
    }
    // Hexagons about two-thirds of a repeat across: the triangle grid they are the duals of,
    // skewed, and the three corners round this point with how near it is to each.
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
    let a = ink_one(c + hash22(v0), dx, dy);
    let b = ink_one(c + hash22(v1), dx, dy);
    let d = ink_one(c + hash22(v2), dx, dy);
    let lum = vec3<f32>(0.2126, 0.7152, 0.0722);
    let m = vec3<f32>(a.height + dot(a.colour.rgb, lum), b.height + dot(b.colour.rgb, lum), d.height + dot(d.colour.rgb, lum)) * 0.5;
    var k3 = pow(w, vec3<f32>(6.0)) * mix(vec3<f32>(1.0), m * 2.0 + vec3<f32>(0.05), 0.75);
    k3 = k3 / max(k3.x + k3.y + k3.z, 1e-6);
    var k: Ink;
    k.colour = a.colour * k3.x + b.colour * k3.y + d.colour * k3.z;
    k.height = a.height * k3.x + b.height * k3.y + d.height * k3.z;
    k.rough = a.rough * k3.x + b.rough * k3.y + d.rough * k3.z;
    k.metal = a.metal * k3.x + b.metal * k3.y + d.metal * k3.z;
    k.trans = a.trans * k3.x + b.trans * k3.y + d.trans * k3.z;
    k.fx = a.fx * k3.x + b.fx * k3.y + d.fx * k3.z;
    return k;
}

/// Two numbers in 0..1 for a corner of the hexagons' grid.
fn hash22(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<u32>(vec2<i32>(p) + vec2<i32>(4096));
    var h = q.x * 1664525u + q.y * 1013904223u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return vec2<f32>(f32(h & 0xffffu), f32(h >> 16u)) / 65536.0;
}

/// One look-up, with the footprint given so the right mip level is used.
fn ink_one(c: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> Ink {
    var k: Ink;
    let at = turn(c) - s.shift.xy;
    k.colour = textureSampleGrad(brush_colour, brush_sampler, at, turn(dx), turn(dy));
    let surface = textureSampleGrad(brush_height, brush_sampler, at, turn(dx), turn(dy));
    k.height = surface.r;
    k.rough = surface.g;
    k.metal = surface.b;
    k.trans = select(s.aniso.w, 1.0 - surface.a, s.stand_in.y > 0.5);
    k.fx = textureSampleGrad(brush_effects, brush_sampler, at, turn(dx), turn(dy)).rgb;
    return k;
}

/// The brush's colour and height at this texel: flat paint, or a look-up in its texture.
/// Must run before anything branches per texel, since it takes screen derivatives.
fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

fn ink(i: UvOut) -> Ink {
    let mode = u32(s.tex.x);
    let rep = s.tex.y;
    // The same three projections are worked out whichever is used: derivatives need every
    // texel to take the same path.
    let p = i.world * rep;
    let dpx = dpdx(p);
    let dpy = dpdy(p);
    let u = i.uv * rep;
    let dux = dpdx(u);
    let duy = dpdy(u);
    let cp = s.view_proj * vec4<f32>(placed(i), 1.0);
    let ndc = cp.xy / select(cp.w, 1.0, abs(cp.w) < 1e-6);
    let v = vec2<f32>((ndc.x * 0.5 + 0.5) * s.viewport.x, (0.5 - ndc.y * 0.5) * s.viewport.y) * rep;
    let dvx = dpdx(v);
    let dvy = dpdy(v);
    // A decal is one picture across the first dab's square.
    let d = dab_square(v / rep, dabs[0]) * 0.5 + vec2<f32>(0.5);
    let ddx = dpdx(d);
    let ddy = dpdy(d);

    var k: Ink;
    k.colour = vec4<f32>(s.colour.rgb, 1.0);
    k.height = 1.0;
    k.rough = s.material.x;
    k.metal = s.material.y;
    k.trans = s.aniso.w;
    k.fx = vec3<f32>(0.0);
    if (mode == 1u) {
        // Three projections blended by which way the surface faces. Up stays up on walls.
        var w = pow(abs(normalize(i.normal)), vec3<f32>(4.0));
        w = w / max(w.x + w.y + w.z, 1e-5);
        var a: Ink;
        var b: Ink;
        var c: Ink;
        if (s.grain.x > 0.5) {
            // A grained texture keeps its direction across the model's edges. The top and the
            // faces along the model's long way (front to back when `long_z`, else across) are
            // laid as ever; the faces at its ends carry the top's coordinates on down over the
            // edge, so the lines go on round it, as wide as they were.
            let n = normalize(i.normal);
            let sx = select(-1.0, 1.0, n.x >= 0.0);
            let sz = select(-1.0, 1.0, n.z >= 0.0);
            let long = s.stand_in.z > 0.5;
            let ax = select(vec2<f32>(p.x - sx * p.y, p.z), vec2<f32>(p.z, -p.y), long);
            let adx = select(vec2<f32>(dpx.x - sx * dpx.y, dpx.z), vec2<f32>(dpx.z, -dpx.y), long);
            let ady = select(vec2<f32>(dpy.x - sx * dpy.y, dpy.z), vec2<f32>(dpy.z, -dpy.y), long);
            let bx = select(vec2<f32>(p.x, p.z), vec2<f32>(p.z, -p.x), long);
            let bdx = select(vec2<f32>(dpx.x, dpx.z), vec2<f32>(dpx.z, -dpx.x), long);
            let bdy = select(vec2<f32>(dpy.x, dpy.z), vec2<f32>(dpy.z, -dpy.x), long);
            let cx = select(vec2<f32>(p.x, -p.y), vec2<f32>(p.z - sz * p.y, -p.x), long);
            let cdx = select(vec2<f32>(dpx.x, -dpx.y), vec2<f32>(dpx.z - sz * dpx.y, -dpx.x), long);
            let cdy = select(vec2<f32>(dpy.x, -dpy.y), vec2<f32>(dpy.z - sz * dpy.y, -dpy.x), long);
            a = ink_at(ax, adx, ady);
            b = ink_at(bx, bdx, bdy);
            c = ink_at(cx, cdx, cdy);
        } else {
            a = ink_at(vec2<f32>(p.z, -p.y), vec2<f32>(dpx.z, -dpx.y), vec2<f32>(dpy.z, -dpy.y));
            // The top's rows run along the model's longer side, so they carry on over the edge from
            // the long sides rather than turning across them.
            if (s.stand_in.z > 0.5) {
                b = ink_at(vec2<f32>(p.z, -p.x), vec2<f32>(dpx.z, -dpx.x), vec2<f32>(dpy.z, -dpy.x));
            } else {
                b = ink_at(p.xz, dpx.xz, dpy.xz);
            }
            c = ink_at(vec2<f32>(p.x, -p.y), vec2<f32>(dpx.x, -dpx.y), vec2<f32>(dpy.x, -dpy.y));
        }
        k.colour = a.colour * w.x + b.colour * w.y + c.colour * w.z;
        k.height = a.height * w.x + b.height * w.y + c.height * w.z;
        k.rough = a.rough * w.x + b.rough * w.y + c.rough * w.z;
        k.metal = a.metal * w.x + b.metal * w.y + c.metal * w.z;
        k.trans = a.trans * w.x + b.trans * w.y + c.trans * w.z;
        k.fx = a.fx * w.x + b.fx * w.y + c.fx * w.z;
    } else if (mode == 2u) {
        k = ink_at(u, dux, duy);
    } else if (mode == 3u) {
        k = ink_at(v, dvx, dvy);
    } else if (mode == 5u) {
        // Clone and smudge: the view's own picture, from s.tex.zw pixels away.
        let at = vec2<i32>(floor(v / rep - s.tex.zw));
        let size = vec2<i32>(textureDimensions(source_view));
        if (all(at >= vec2<i32>(0)) && all(at < size)) {
            k.colour = textureLoad(source_view, at, 0);
        } else {
            k.colour = vec4<f32>(0.0);
        }
    } else if (mode == 6u) {
        // Smudge: the source averaged along the way back to where the brush came from.
        let size = vec2<i32>(textureDimensions(source_view));
        var sum = vec4<f32>(0.0);
        var n = 0.0;
        for (var j = 0; j < 7; j++) {
            let at = vec2<i32>(floor(v / rep - s.tex.zw * (f32(j) / 6.0)));
            if (all(at >= vec2<i32>(0)) && all(at < size)) {
                let c = textureLoad(source_view, at, 0);
                sum += vec4<f32>(c.rgb * c.a, c.a);
                n += 1.0;
            }
        }
        k.colour = select(vec4<f32>(0.0), vec4<f32>(sum.rgb / max(sum.a, 1e-4), sum.a / max(n, 1.0)), n > 0.0);
    } else if (mode == 7u) {
        // Blur: the source averaged over a disc of s.tex.z pixels. Only the texels a dab
        // reaches pay for the taps; the rest are thrown away below anyway.
        if (stroke_value(i, 0.0, 1.0) >= 0.0) {
            let size = vec2<i32>(textureDimensions(source_view));
            let c = v / rep;
            let radius = s.tex.z;
            let turn = hash21(floor(i.clip.xy)) * 6.2831853;
            var sum = vec4<f32>(0.0);
            for (var j = 0; j < BLUR_TAPS; j++) {
                // A spiral that fills the disc evenly, turned a little at each texel so the
                // taps' pattern shows as fine noise rather than rings.
                let a = f32(j) * 2.3999632 + turn;
                let r = radius * sqrt((f32(j) + 0.5) / f32(BLUR_TAPS));
                let at = vec2<i32>(floor(c + vec2<f32>(cos(a), sin(a)) * r));
                if (all(at >= vec2<i32>(0)) && all(at < size)) {
                    let t = textureLoad(source_view, at, 0);
                    sum += vec4<f32>(t.rgb * t.a, t.a);
                }
            }
            k.colour = select(vec4<f32>(0.0), vec4<f32>(sum.rgb / max(sum.a, 1e-4), sum.a / f32(BLUR_TAPS)), sum.a > 0.0);
        } else {
            k.colour = vec4<f32>(0.0);
        }
    } else if (mode == 8u) {
        // Gradient: the colour at this texel's place on screen, along the line from the first
        // end to the second, or in rings round the first. A little noise keeps 8 bits from
        // banding.
        let start = s.gradient.xy;
        let along = s.gradient.zw - start;
        let span = max(dot(along, along), 1e-4);
        var t = dot(v - start, along) / span;
        if (s.tex.z > 0.5) {
            t = length(v - start) / sqrt(span);
        }
        t = clamp(t, 0.0, 1.0);
        let grain = (hash21(floor(i.clip.xy)) - 0.5) / 255.0;
        if (s.tex.w > 0.5) {
            k.colour = vec4<f32>(s.colour.rgb, 1.0 - t);
        } else {
            k.colour = vec4<f32>(clamp(mix(s.colour.rgb, s.gradient_to.rgb, t) + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
        }
    } else if (mode == 4u) {
        // Clamped at the edges, so the far side of the picture never bleeds round.
        k.colour = textureSampleGrad(brush_colour, edge_sampler, d, ddx, ddy);
        let surface = textureSampleGrad(brush_height, edge_sampler, d, ddx, ddy);
        k.height = surface.r;
        k.rough = surface.g;
        k.metal = surface.b;
        k.trans = select(s.aniso.w, 1.0 - surface.a, s.stand_in.y > 0.5);
        k.fx = textureSampleGrad(brush_effects, edge_sampler, d, ddx, ddy).rgb;
    }
    return k;
}

/// The height the brush paints: the slider alone, or with a texture, the texture's bumps
/// scaled by how far the slider is from flat (0.5).
fn ink_height(k: Ink) -> f32 {
    if (u32(s.tex.x) == 0u) {
        return s.material.z;
    }
    return clamp(0.5 + (k.height - 0.5) * (s.material.z - 0.5) * 2.0, 0.0, 1.0);
}

/// Where a point on screen falls in a dab's own square, turned to the dab's angle: -1..1 across
/// it, or further out when it misses.
fn dab_square(px: vec2<f32>, dab: Dab) -> vec2<f32> {
    let rel = px - dab.center_axis.xy;
    let axis = dab.center_axis.zw;
    let perp = vec2<f32>(-axis.y, axis.x);
    let along = dot(rel, axis) / max(dab.params.y, 0.05);
    let across = dot(rel, perp);
    let local = axis * along + perp * across;
    let turn = dab.turn.xy;
    return vec2<f32>(dot(local, turn), dot(local, vec2<f32>(-turn.y, turn.x))) / max(dab.params.x, 0.5);
}

/// How far `world` is from the eye: straight-line, or for a decal, along its direction.
fn eye_distance(world: vec3<f32>) -> f32 {
    if (s.along.w > 0.5) {
        return dot(s.eye.xyz - world, s.along.xyz);
    }
    return distance(world, s.eye.xyz);
}

/// Painting on the texture laid flat: the view places UVs, not the model's points, and
/// nothing hides anything else.
fn flat() -> bool {
    return s.along.w > 1.5;
}

/// What the view places for this texel: its point on the model, or its UV when flat.
fn placed(i: UvOut) -> vec3<f32> {
    return select(i.world, vec3<f32>(i.uv, 0.0), flat() && !standing_in());
}

fn standing_in() -> bool {
    return s.stand_in.x > 0.5;
}

/// Where `world` lands on screen, in viewport pixels.
fn screen_px(world: vec3<f32>) -> vec2<f32> {
    let cp = s.view_proj * vec4<f32>(world, 1.0);
    let ndc = cp.xy / select(cp.w, 1.0, abs(cp.w) < 1e-6);
    return vec2<f32>((ndc.x * 0.5 + 0.5) * s.viewport.x, (0.5 - ndc.y * 0.5) * s.viewport.y);
}

/// How many screen pixels apart neighbouring texels land, so stamps are sampled at the right
/// mip level. Takes derivatives, so it runs before anything branches.
/// The stroke's way on screen turned into the way it runs across the texture (unit, in texels,
/// +x along U and +y along V), through how texels land on screen here. Along U for a fill.
/// Takes derivatives, so it runs before anything branches.
fn uv_way(i: UvOut) -> vec2<f32> {
    let p = screen_px(placed(i));
    let jx = dpdx(p);
    let jy = dpdy(p);
    let d = s.aniso.yz;
    let det = jx.x * jy.y - jy.x * jx.y;
    if (dot(d, d) < 1e-6 || abs(det) < 1e-12) {
        return vec2<f32>(1.0, 0.0);
    }
    let t = vec2<f32>(jy.y * d.x - jy.x * d.y, jx.x * d.y - jx.y * d.x) / det;
    if (dot(t, t) < 1e-20) {
        return vec2<f32>(1.0, 0.0);
    }
    return normalize(t);
}

fn footprint(i: UvOut) -> f32 {
    let p = screen_px(placed(i));
    return max(length(dpdx(p)), length(dpdy(p)));
}

/// The grain under this texel, 0..1, wrapped round the model from three sides like a surface
/// texture. 1 when there's no grain. Takes derivatives, so it runs before anything branches.
fn grain(i: UvOut) -> f32 {
    let p = i.world * s.tip.z;
    let dx = dpdx(p);
    let dy = dpdy(p);
    if (s.tip.w <= 0.0) {
        return 1.0;
    }
    var w = pow(abs(normalize(i.normal)), vec3<f32>(4.0));
    w = w / max(w.x + w.y + w.z, 1e-5);
    let a = textureSampleGrad(grain_tex, brush_sampler, p.zy, dx.zy, dy.zy).r;
    let b = textureSampleGrad(grain_tex, brush_sampler, p.xz, dx.xz, dy.xz).r;
    let c = textureSampleGrad(grain_tex, brush_sampler, p.xy, dx.xy, dy.xy).r;
    return a * w.x + b * w.y + c * w.z;
}

/// The stroke as it lands through the grain: paint reaches the grain's high points first and
/// needs more to fill the low ones.
fn through_grain(m: f32, g: f32) -> f32 {
    let low = (1.0 - g) * s.tip.w;
    return clamp((m - low) / max(1.0 - low, 0.05), 0.0, 1.0);
}

/// Can the camera see `world`? Compares its distance from the eye with the nearest surface
/// in the distance buffer at the four pixels around where it lands.
/// With `on_surface`, it must also lie on that nearest surface rather than in empty space in
/// front of it: a mirror image off the side of the model isn't a place paint can go.
fn visible(world: vec3<f32>, px: vec2<f32>, on_surface: bool) -> bool {
    if (flat() || standing_in()) {
        return true;
    }
    let size = vec2<i32>(textureDimensions(dist));
    let d = eye_distance(world);
    let tol = d * 0.004 + 1e-5;
    let p0 = vec2<i32>(floor(px - vec2<f32>(0.5)));
    for (var k = 0; k < 4; k++) {
        let p = clamp(p0 + vec2<i32>(k & 1, k >> 1), vec2<i32>(0), size - vec2<i32>(1));
        let surface = textureLoad(dist, p, 0).r;
        if (d <= surface + tol && (!on_surface || d >= surface - 3.0 * tol)) {
            return true;
        }
    }
    return false;
}

fn sym_axes() -> u32 {
    return u32(s.mirror.w + 0.5) & 7u;
}

/// The axis the copies turn round, plus one; 0 for none.
fn sym_turn_axis() -> u32 {
    return (u32(s.mirror.w + 0.5) >> 3u) & 3u;
}

fn sym_copies() -> u32 {
    return (u32(s.mirror.w + 0.5) >> 5u) & 31u;
}

/// Whether there's any symmetry to look through.
fn symmetric() -> bool {
    return (sym_axes() > 0u || (sym_turn_axis() > 0u && sym_copies() > 1u)) && !flat() && !standing_in();
}

/// How many turns round the axis there are: one when there's no turn.
fn sym_turns() -> u32 {
    return select(1u, sym_copies(), sym_turn_axis() > 0u && sym_copies() > 1u);
}

/// `p` in one image of the symmetry: mirrored across the axes in `k`, then `turn` steps round
/// the axis, both through the centre; `point` says whether `p` is a place (it moves with the
/// centre) or a direction.
fn sym_image(p: vec3<f32>, k: u32, turn: u32, point: bool) -> vec3<f32> {
    var q = p;
    let centre = select(vec3<f32>(0.0), s.mirror.xyz, point);
    for (var a = 0u; a < 3u; a++) {
        if ((k & (1u << a)) != 0u) {
            q[a] = 2.0 * centre[a] - q[a];
        }
    }
    if (turn > 0u) {
        let ang = 6.2831853 * f32(turn) / f32(sym_copies());
        let sn = sin(ang);
        let cs = cos(ang);
        let u = sym_turn_axis() % 3u;
        let v = (sym_turn_axis() + 1u) % 3u;
        let du = q[u] - centre[u];
        let dv = q[v] - centre[v];
        q[u] = centre[u] + du * cs - dv * sn;
        q[v] = centre[v] + du * sn + dv * cs;
    }
    return q;
}

/// How much of this frame's dabs reach a texel placed at `at` on screen (its point on the
/// model, `world`, facing `n`), starting from stroke value `m`: the new value, and 1 if any dab
/// touched it.
fn reach(at: vec3<f32>, world: vec3<f32>, n: vec3<f32>, m_in: f32, fp: f32, mirrored: bool) -> vec2<f32> {
    var m = m_in;
    let cp = s.view_proj * vec4<f32>(at, 1.0);
    if (cp.w <= 0.0) {
        return vec2<f32>(m_in, 0.0);
    }
    let ndc = cp.xy / cp.w;
    let px = vec2<f32>((ndc.x * 0.5 + 0.5) * s.viewport.x, (0.5 - ndc.y * 0.5) * s.viewport.y);
    if (px.x < -1.0 || px.y < -1.0 || px.x > s.viewport.x + 1.0 || px.y > s.viewport.y + 1.0) {
        return vec2<f32>(m_in, 0.0);
    }

    // Fade out where the surface turns away, so paint doesn't smear along grazing faces.
    let toward = select(normalize(s.eye.xyz - world), s.along.xyz, s.along.w > 0.5 && !flat());
    // A gradient reaches every face the camera sees, grazing ones too: a gap along a rim would
    // show as a crack in it.
    let grazing_ok = flat() || standing_in() || u32(s.tex.x) == 8u;
    let facing = select(smoothstep(0.03, 0.18, abs(dot(n, toward))), 1.0, grazing_ok);
    if (facing <= 0.0) {
        return vec2<f32>(m_in, 0.0);
    }

    let hard = clamp(s.shape.x, 0.0, 0.98);
    let stamped = s.tip.x > 0.5;
    let solid = s.tip.x > 1.5;
    var touched = false;
    var checked = false;
    let count = u32(s.viewport.z);
    for (var k = 0u; k < count; k++) {
        let dab = dabs[k];
        let rel = px - dab.center_axis.xy;
        let axis = dab.center_axis.zw;
        let perp = vec2<f32>(-axis.y, axis.x);
        let radius = max(dab.params.x, 0.5);
        // Undo the tilt's squash, so the dab is round again.
        let along = dot(rel, axis) / max(dab.params.y, 0.05);
        let across = dot(rel, perp);
        var falloff = 1.0;
        var tc = vec2<f32>(0.0);
        if (stamped) {
            // Into the stamp's own square, turned to the dab's angle.
            tc = dab_square(px, dab);
            if (max(abs(tc.x), abs(tc.y)) >= 1.0) {
                continue;
            }
        } else {
            let r = length(vec2<f32>(along, across)) / radius;
            if (r >= 1.0) {
                continue;
            }
            falloff = 1.0 - smoothstep(hard, 1.0, r);
        }
        if (!checked) {
            // Only the first dab that reaches the texel pays for the visibility test.
            if (!visible(world, px, mirrored)) {
                return vec2<f32>(m_in, 0.0);
            }
            checked = true;
        }
        if (stamped && !solid) {
            let lod = log2(max(fp * s.tip.y / (2.0 * radius), 1.0));
            falloff = textureSampleLevel(tip_stamp, brush_sampler, tc * 0.5 + 0.5, lod).r;
        }
        let t = dab.params.z * falloff * facing;
        if (t > m) {
            m = m + (t - m) * dab.params.w;
            touched = true;
        }
    }
    return vec2<f32>(m, select(0.0, 1.0, touched));
}

/// How much of the brush reaches this texel this frame, as an updated stroke value from `m`.
/// Returns -1 when no dab touches it.
fn stroke_value(i: UvOut, m: f32, fp: f32) -> f32 {
    let mode = u32(s.viewport.w);
    if (mode == MODE_FILL || mode == MODE_CLEAR) {
        let t = s.shape.y;
        return select(-1.0, t, t > m);
    }

    let n = normalize(i.normal);
    var r = reach(placed(i), i.world, n, m, fp, false);
    // Symmetry: the texel also takes paint laid on its mirror images, across each chosen
    // axis through the centre and every combination of them, and on each turn of those round
    // the chosen axis. Each is the texel carried to where the dab would be, so the normal is
    // carried the same way.
    if (symmetric()) {
        let axes = sym_axes();
        for (var j = 0u; j < sym_turns(); j++) {
            for (var k = 0u; k < 8u; k++) {
                if ((k & axes) != k || (j == 0u && k == 0u)) {
                    continue;
                }
                var nn = n;
                for (var a = 0u; a < 3u; a++) {
                    if ((k & (1u << a)) != 0u) {
                        nn[a] = -nn[a];
                    }
                }
                let w = sym_image(i.world, k, j, true);
                let r2 = reach(w, w, sym_image(nn, 0u, j, false), r.x, fp, true);
                if (r2.y > 0.5) {
                    r = vec2<f32>(r2.x, 1.0);
                }
            }
        }
    }
    return select(-1.0, r.x, r.y > 0.5);
}

/// Whether a dab, or one of its mirror images, lands near this texel on screen: a cheap test
/// that lets the texels nowhere near the brush stop before sampling the brush texture and the
/// grain (most of the layer, most frames). It errs wide by a few footprints, so a texel the
/// brush does reach keeps its neighbours alive for the derivatives taken after. Takes
/// derivatives, so it runs before anything branches.
fn near_dabs(i: UvOut) -> bool {
    let mode = u32(s.viewport.w);
    if (mode == MODE_FILL || mode == MODE_CLEAR) {
        return true;
    }
    let p = screen_px(placed(i));
    var hit = near_px(p, max(length(dpdx(p)), length(dpdy(p))));
    if (symmetric()) {
        let axes = sym_axes();
        for (var j = 0u; j < sym_turns(); j++) {
            for (var k = 0u; k < 8u; k++) {
                if ((k & axes) != k || (j == 0u && k == 0u)) {
                    continue;
                }
                let q = screen_px(sym_image(i.world, k, j, true));
                let f = max(length(dpdx(q)), length(dpdy(q)));
                hit = near_px(q, f) || hit;
            }
        }
    }
    return hit;
}

/// Whether some dab's reach (a stamp's corners, a tilted dab's long axis), widened by a few
/// footprints `fp`, takes in screen point `px`.
fn near_px(px: vec2<f32>, fp: f32) -> bool {
    let count = u32(s.viewport.z);
    for (var k = 0u; k < count; k++) {
        let dab = dabs[k];
        let far = max(dab.params.x, 0.5) * 1.5 * max(dab.params.y, 1.0) + 3.0 * fp + 2.0;
        let rel = px - dab.center_axis.xy;
        if (dot(rel, rel) < far * far) {
            return true;
        }
    }
    return false;
}

fn mark_tile(texel: vec2<i32>) {
    let n = u32(s.copy.x);
    let t = vec2<u32>(texel) / TILE;
    atomicStore(&tiles[t.y * n + t.x], 1u);
    atomicStore(&frame_tiles[t.y * n + t.x], 1u);
}

struct LayerOut {
    @location(0) color: vec4<f32>,
    @location(1) mat: vec4<f32>,
    @location(2) cov: vec4<f32>,
    @location(3) extra: vec4<f32>,
    @location(4) effects: vec4<f32>,
    @location(5) aniso: vec4<f32>,
    @location(6) trans: vec4<f32>,
};

/// Paint layers: colour with its coverage in alpha, material values, material coverage, and
/// alpha, effects and anisotropy once the layer has them.
@fragment
fn fs_layer(i: UvOut) -> LayerOut {
    return layer_out(i);
}

struct LayerOut3 {
    @location(0) color: vec4<f32>,
    @location(1) mat: vec4<f32>,
    @location(2) cov: vec4<f32>,
};

/// A layer without alpha, effects or anisotropy (most of them): only the first three.
@fragment
fn fs_layer3(i: UvOut) -> LayerOut3 {
    let o = layer_out(i);
    return LayerOut3(o.color, o.mat, o.cov);
}

// The live material a texel shows once the stroke is laid (see live.rs), set by layer_out:
// the stroke's own where its colour shows more than what was under it, else what was there.
var<private> laid_id: u32;

struct LayerOutIds {
    @location(0) color: vec4<f32>,
    @location(1) mat: vec4<f32>,
    @location(2) cov: vec4<f32>,
    @location(3) extra: vec4<f32>,
    @location(4) effects: vec4<f32>,
    @location(5) aniso: vec4<f32>,
    @location(6) trans: vec4<f32>,
    @location(7) ids: vec4<u32>,
};

/// The same, for layers that say which live material each texel shows.
@fragment
fn fs_layer_ids(i: UvOut) -> LayerOutIds {
    let o = layer_out(i);
    return LayerOutIds(o.color, o.mat, o.cov, o.extra, o.effects, o.aniso, o.trans, vec4<u32>(laid_id, 0u, 0u, 0u));
}

struct LayerOut3Ids {
    @location(0) color: vec4<f32>,
    @location(1) mat: vec4<f32>,
    @location(2) cov: vec4<f32>,
    @location(3) ids: vec4<u32>,
};

@fragment
fn fs_layer3_ids(i: UvOut) -> LayerOut3Ids {
    let o = layer_out(i);
    return LayerOut3Ids(o.color, o.mat, o.cov, vec4<u32>(laid_id, 0u, 0u, 0u));
}

fn layer_out(i: UvOut) -> LayerOut {
    if (!near_dabs(i)) {
        discard;
    }
    let k = ink(i);
    let fp = footprint(i);
    let g = grain(i);
    let grain_way = uv_way(i);
    let texel = vec2<i32>(floor(i.clip.xy));
    let at = in_copy(texel);
    let stroked = stroke_value(i, stroke_at(at), fp);
    if (stroked < 0.0) {
        discard;
    }
    if (at.x < 0) {
        missed();
        discard;
    }
    textureStore(stroke, at, vec4<f32>(stroked, 0.0, 0.0, 0.0));
    mark_tile(texel);
    let m0 = through_grain(stroked, g) * selected(texel);

    let bc = textureLoad(base_color, at, 0);
    let bm = textureLoad(base_mat, at, 0);
    let bv = textureLoad(base_cov, at, 0);
    laid_id = textureLoad(base_ids, at, 0).r;
    // Alpha lock (live.y): paint lands only where the layer already has some, and how solid it
    // is stays as it was. The rest of the effects follow whether anything is there at all.
    let locked = s.live.y == 1u;
    let erasing = u32(s.viewport.w) == MODE_ERASE || u32(s.viewport.w) == MODE_CLEAR;
    let held = select(1.0, step(1e-4, max(max(bc.a, bv.x), max(bv.y, max(bv.z, bv.w)))), locked);
    let m = m0 * held * select(1.0, 0.0, locked && erasing);
    var o: LayerOut;
    // Glow: its amount in the material's fourth channel, its coverage in the coverage's.
    // Alpha: its value and coverage in the extra texture's red and green.
    let glow_on = s.shift.z;
    let alpha_on = s.shift.w;
    let bx = textureLoad(base_extra, at, 0);
    let be = textureLoad(base_effects, at, 0);
    let sheen_on = select(0.0, 1.0, s.coat.z >= 0.0);
    let sss_on = select(0.0, 1.0, s.coat.w >= 0.0);
    let aniso_on = select(0.0, 1.0, s.aniso.x >= 0.0);
    let ba = textureLoad(base_aniso, at, 0);
    let bt = textureLoad(base_trans, at, 0);
    let trans_on = select(0.0, 1.0, s.aniso.w >= 0.0);
    if (u32(s.viewport.w) == MODE_ERASE || u32(s.viewport.w) == MODE_CLEAR) {
        let a = clamp(m * s.channels, vec4<f32>(0.0), vec4<f32>(1.0));
        o.color = vec4<f32>(bc.rgb, bc.a * (1.0 - a.x));
        o.mat = bm;
        o.cov = vec4<f32>(bv.xyz * (vec3<f32>(1.0) - a.yzw), bv.w * (1.0 - clamp(m * glow_on, 0.0, 1.0)));
        o.extra = vec4<f32>(bx.r, bx.g * (1.0 - clamp(m * alpha_on, 0.0, 1.0)), bx.b, bx.a * (1.0 - clamp(m * s.coat.x, 0.0, 1.0)));
        o.effects = vec4<f32>(be.r, be.g * (1.0 - clamp(m * sheen_on, 0.0, 1.0)), be.b, be.a * (1.0 - clamp(m * sss_on, 0.0, 1.0)));
        o.aniso = vec4<f32>(ba.rgb, ba.a * (1.0 - clamp(m * aniso_on, 0.0, 1.0)));
        o.trans = vec4<f32>(bt.r, bt.g * (1.0 - clamp(m * trans_on, 0.0, 1.0)), bt.ba);
        return o;
    }
    // Where the texture is see-through, the brush lays nothing down; but a cut-out painted
    // with alpha lands everywhere, its holes painted as the layer's alpha.
    let cutting = has_fx(8u) && alpha_on > 0.5;
    let land = select(k.colour.a, 1.0, cutting);
    var a = clamp(m * land * s.channels, vec4<f32>(0.0), vec4<f32>(1.0));
    if (locked) {
        a = a * vec4<f32>(step(1e-4, bc.a), step(1e-4, bv.x), step(1e-4, bv.y), step(1e-4, bv.z));
    }
    if (a.x > 0.0 && a.x >= bc.a * (1.0 - a.x)) {
        laid_id = s.live.x;
    }
    // A texture set's roughness and metal maps stand in for the sliders.
    let textured = u32(s.tex.x) != 0u;
    let rough = select(s.material.x, k.rough, textured && s.shape.z > 0.5);
    let metal = select(s.material.y, k.metal, textured && s.shape.w > 0.5);
    let material = vec3<f32>(rough, metal, ink_height(k));
    // Lay the paint over what was there: coverage adds, values mix by coverage.
    var ca = a.x + bc.a * (1.0 - a.x);
    var rgb = (k.colour.rgb * a.x + bc.rgb * bc.a * (1.0 - a.x)) / max(ca, 1e-5);
    if (locked) {
        ca = bc.a;
        rgb = mix(bc.rgb, k.colour.rgb, a.x);
    }
    o.color = vec4<f32>(select(bc.rgb, rgb, ca > 0.0), ca);
    var cv = a.yzw + bv.xyz * (vec3<f32>(1.0) - a.yzw);
    var mv = (material * a.yzw + bm.xyz * bv.xyz * (vec3<f32>(1.0) - a.yzw)) / max(cv, vec3<f32>(1e-5));
    if (locked) {
        cv = bv.xyz;
        mv = mix(bm.xyz, material, a.yzw);
    }
    let ga = clamp(m * land * glow_on, 0.0, 1.0);
    let gc = ga + bv.w * (1.0 - ga);
    // A texture's own glow scales the slider's.
    let glow = s.material.w * select(1.0, k.fx.r, has_fx(1u));
    let gv = (glow * ga + bm.w * bv.w * (1.0 - ga)) / max(gc, 1e-5);
    o.mat = vec4<f32>(select(bm.xyz, mv, cv > vec3<f32>(0.0)), select(bm.w, gv, gc > 0.0));
    o.cov = vec4<f32>(cv, gc);
    // The texture's own see-through parts don't paint alpha either.
    let xa = clamp(m * land * alpha_on, 0.0, 1.0);
    let xc = xa + bx.g * (1.0 - xa);
    let xv = (s.colour.a * select(1.0, k.colour.a, cutting) * xa + bx.r * bx.g * (1.0 - xa)) / max(xc, 1e-5);
    // Clear coat: its amount in blue, its coverage in alpha.
    let ka = clamp(m * land * s.coat.x, 0.0, 1.0);
    let kc = ka + bx.a * (1.0 - ka);
    let kv = (s.coat.y * ka + bx.b * bx.a * (1.0 - ka)) / max(kc, 1e-5);
    o.extra = vec4<f32>(select(bx.r, xv, xc > 0.0), xc, select(bx.b, kv, kc > 0.0), kc);
    // Sheen and subsurface, the same way.
    let sa = clamp(m * land * sheen_on, 0.0, 1.0);
    let sc2 = sa + be.g * (1.0 - sa);
    let sv = (max(s.coat.z, 0.0) * select(1.0, k.fx.g, has_fx(2u)) * sa + be.r * be.g * (1.0 - sa)) / max(sc2, 1e-5);
    let ua = clamp(m * land * sss_on, 0.0, 1.0);
    let uc = ua + be.a * (1.0 - ua);
    let uv2 = (max(s.coat.w, 0.0) * select(1.0, k.fx.b, has_fx(4u)) * ua + be.b * be.a * (1.0 - ua)) / max(uc, 1e-5);
    o.effects = vec4<f32>(select(be.r, sv, sc2 > 0.0), sc2, select(be.b, uv2, uc > 0.0), uc);
    // Anisotropy and the way its grain runs, the same way.
    let aa = clamp(m * land * aniso_on, 0.0, 1.0);
    let ac = aa + ba.a * (1.0 - aa);
    let way2 = vec2<f32>(grain_way.x * grain_way.x - grain_way.y * grain_way.y, 2.0 * grain_way.x * grain_way.y) * 0.5 + vec2<f32>(0.5);
    let av = (vec3<f32>(max(s.aniso.x, 0.0), way2) * aa + ba.rgb * ba.a * (1.0 - aa)) / max(ac, 1e-5);
    o.aniso = vec4<f32>(select(ba.rgb, av, ac > 0.0), ac);
    // Transmission, the same way: its amount in red, its coverage in green.
    let ta = clamp(m * land * trans_on, 0.0, 1.0);
    let tc = ta + bt.g * (1.0 - ta);
    let tv = (max(k.trans, 0.0) * ta + bt.r * bt.g * (1.0 - ta)) / max(tc, 1e-5);
    o.trans = vec4<f32>(select(bt.r, tv, tc > 0.0), tc, 0.0, 0.0);
    return o;
}

/// Layer masks: greyscale in red, painted towards the brush's grey value.
@fragment
fn fs_mask(i: UvOut) -> @location(0) vec4<f32> {
    if (!near_dabs(i)) {
        discard;
    }
    let k = ink(i);
    let fp = footprint(i);
    let g = grain(i);
    let texel = vec2<i32>(floor(i.clip.xy));
    let at = in_copy(texel);
    let stroked = stroke_value(i, stroke_at(at), fp);
    if (stroked < 0.0) {
        discard;
    }
    if (at.x < 0) {
        missed();
        discard;
    }
    textureStore(stroke, at, vec4<f32>(stroked, 0.0, 0.0, 0.0));
    mark_tile(texel);
    let m = through_grain(stroked, g) * selected(texel);
    let b = textureLoad(base_color, at, 0).r;
    // With a texture, its brightness is the grey, and see-through parts leave the mask alone.
    let grey = select(s.colour.r, dot(k.colour.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), u32(s.tex.x) != 0u);
    var v = mix(b, grey, m * k.colour.a);
    if (u32(s.viewport.w) == MODE_ERASE || u32(s.viewport.w) == MODE_CLEAR) {
        // Erasing a mask brings the layer back.
        v = mix(b, 1.0, m);
    }
    return vec4<f32>(v, v, v, 1.0);
}

// ---------------------------------------------------------------- camera distance buffer

struct DistOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs_dist(v: VsIn) -> DistOut {
    var o: DistOut;
    o.clip = s.view_proj * vec4<f32>(v.pos, 1.0);
    o.world = v.pos;
    return o;
}

@fragment
fn fs_dist(i: DistOut) -> @location(0) vec4<f32> {
    return vec4<f32>(eye_distance(i.world), 0.0, 0.0, 0.0);
}
