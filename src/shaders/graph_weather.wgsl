
struct Tx {
    c: vec3<f32>,
    r: f32,
    m: f32,
    h: f32,
}

struct Rules {
    tone: vec3<f32>,
    dull: f32,
    fade: f32,
    film_on: f32,
    film_col: vec3<f32>,
    film_rough: f32,
    film_metal: f32,
    reach: f32,
    patches: i32,
    grime: f32,
    under_on: f32,
    under_col: vec3<f32>,
    under_rough: f32,
    under_metal: f32,
    under_rusts: f32,
    scuff_on: f32,
    scuff_col: vec3<f32>,
    scuff_rough: f32,
    scuff_metal: f32,
    polish: f32,
    chips: i32,
    flatten: f32,
}

fn ss(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn wavy(q: vec2<f32>, n: i32, wobble: f32, seed: u32) -> f32 {
    let w = wobble * fbm(q.x, q.y, 4, 2u, seed + 1u);
    let y = q.y + w;
    return noise2(0.5, (y - floor(y)) * f32(n), n, n, seed);
}

fn fbmp(p: vec2<f32>, n: i32, o: u32, seed: u32) -> f32 {
    return fbm(p.x, p.y, n, o, seed);
}

fn scratch_amount(p: vec2<f32>, seed: u32, amount: f32) -> f32 {
    let lo = 0.72 - 0.22 * amount;
    var total = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        var q = vec2<f32>(p.x, p.x + 2.0 * p.y);
        var n = 17;
        var s = seed;
        if k == 1 {
            q = vec2<f32>(p.y, 2.0 * p.x - p.y);
            n = 13;
            s = seed + 4u;
        } else if k == 2 {
            q = vec2<f32>(p.x, 3.0 * p.x + p.y);
            n = 11;
            s = seed + 8u;
        } else if k == 3 {
            q = vec2<f32>(p.y, p.x - 3.0 * p.y);
            n = 9;
            s = seed + 12u;
        }
        let line = ss(0.012, 0.0, abs(wavy(q, n, 0.04, s) - 0.5));
        total = total + line * ss(lo, lo + 0.12, fbmp(p, 14, 2u, s + 1u));
    }
    return min(total, 1.0);
}

fn mix3(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    return a + (b - a) * t;
}

fn weather_run(r: Rules, seed: u32, p: vec2<f32>, c_in: vec3<f32>, rough_in: f32, metal_in: f32, h_in: f32, soft: f32, age_in: f32, wear_in: f32) -> Tx {
    var c = c_in;
    var rough = rough_in;
    var metal = metal_in;
    var h = h_in;
    let age = clamp(age_in, 0.0, 1.0);
    let wear = clamp(wear_in, 0.0, 1.0);
    let cavity = clamp((soft - h) * 14.0, 0.0, 1.0);
    let ridge = clamp((h - soft) * 14.0, 0.0, 1.0);
    var worn = 0.0;
    var chip = 0.0;
    var scratch = 0.0;
    if wear > 0.0 {
        let ragged = fbmp(p, 24, 4u, seed + 20u);
        let lo = 1.02 - 0.5 * wear;
        worn = ss(lo, lo + 0.2, 0.7 * ridge + ragged);
        if r.chips > 0 {
            let k = 0.6 / f32(r.chips);
            let q = p + k * vec2<f32>(fbmp(p, r.chips * 3, 3u, seed + 25u) - 0.5, fbmp(p, r.chips * 3, 3u, seed + 26u) - 0.5);
            let cv = cells(q, r.chips, seed + 21u);
            let jag = fbmp(p, r.chips * 8, 3u, seed + 22u);
            if cv.z < wear * 0.45 {
                let rr = 0.12 + 0.3 * (cv.z / max(wear * 0.45, 0.001)) * wear + 0.35 * (jag - 0.5);
                chip = ss(rr, rr - 0.03, cv.x);
            }
        }
        scratch = scratch_amount(p, seed + 23u, wear) * ss(0.0, 0.25, wear);
    }
    if age > 0.0 {
        let a = age * (0.7 + 0.6 * fbmp(p, 3, 3u, seed));
        c = c * (vec3<f32>(1.0) + (r.tone - vec3<f32>(1.0)) * a);
        rough = rough + r.dull * a;
        if r.fade > 0.0 {
            let lum = 0.3 * c.x + 0.59 * c.y + 0.11 * c.z;
            let pale = 0.38 + 0.55 * lum;
            c = mix3(c, vec3<f32>(pale, pale, pale * 0.97), r.fade * a * 0.75);
            rough = rough + 0.15 * r.fade * a;
        }
        if r.film_on > 0.5 {
            let nf = 0.7 * fbmp(p, r.patches, 5u, seed + 1u) + 0.3 * fbmp(p, r.patches * 5, 3u, seed + 2u) + 0.06 * (fbmp(p, 160, 2u, seed + 7u) - 0.5);
            let fine = 0.82 + 0.3 * fbmp(p, 64, 2u, seed + 3u) + 0.12 * (fbmp(p, r.patches * 3, 3u, seed + 8u) - 0.5);
            let field = nf + 0.3 * cavity - 0.15 * ridge;
            let lo = 0.74 - 0.44 * age * r.reach;
            let clean = 1.0 - r.polish * worn;
            let film = ss(lo, lo + 0.025, field) * clean;
            let stain = ss(lo - 0.07, lo, field) * clean * 0.3;
            let depth = ss(lo, lo + 0.18, field);
            let colour = r.film_col * fine * (1.08 - 0.22 * depth);
            c = mix3(c, colour, max(stain, film));
            rough = mix(rough, r.film_rough, film);
            metal = mix(metal, r.film_metal, film);
            h = h + 0.004 * film + 0.006 * depth * film;
        }
        if r.grime > 0.0 {
            let streak = ss(0.62, 0.9, noise2(p.x * 90.0, p.y * 5.0, 90, 5, seed + 4u)) * ss(0.4, 0.65, noise2(p.x * 30.0, p.y * 3.0, 30, 3, seed + 5u));
            let gn = fbmp(p, 6, 4u, seed + 6u);
            let g = min(r.grime * age * (1.2 * cavity + 0.5 * streak + 0.3 * gn) * (1.0 - 0.7 * worn), 0.85);
            c = mix3(c, vec3<f32>(0.15, 0.12, 0.09), g * 0.75);
            rough = rough + 0.15 * g;
            metal = metal * (1.0 - 0.6 * g);
        }
    }
    if wear > 0.0 {
        if r.under_on > 0.5 {
            var ucol = r.under_col;
            var urough = r.under_rough;
            var umetal = r.under_metal;
            if r.under_rusts > 0.5 {
                let rr = age * ss(0.35, 0.6, fbmp(p, 9, 3u, seed + 24u));
                ucol = mix3(ucol, vec3<f32>(0.42, 0.2, 0.09), rr);
                urough = mix(urough, 0.88, rr);
                umetal = mix(umetal, 0.0, rr);
            }
            let bare = max(worn, max(chip, scratch));
            c = mix3(c, ucol, bare);
            rough = mix(rough, urough, bare);
            metal = mix(metal, umetal, bare);
            h = h - 0.03 * max(worn, chip) - 0.006 * scratch;
        } else {
            let polish = r.polish * worn;
            rough = rough * (1.0 - 0.65 * polish);
            let scuffed = min(scratch + chip, 1.0);
            if r.scuff_on > 0.5 {
                let k = scuffed * 0.8 + worn * (1.0 - r.polish) * 0.4;
                c = mix3(c, r.scuff_col, k);
                rough = mix(rough, r.scuff_rough, k);
            } else if metal > 0.5 {
                c = c * (1.0 + 0.08 * polish + 0.2 * scratch);
                rough = rough + 0.1 * scratch;
            } else {
                let k = scuffed * 0.5 + worn * (1.0 - r.polish) * 0.25;
                c = mix3(c, vec3<f32>(0.25) + 0.75 * c, k);
                rough = rough + 0.15 * k;
            }
            h = h - 0.035 * chip - 0.005 * scratch;
        }
        h = mix(h, soft, r.flatten * wear);
    }
    return Tx(c, clamp(rough, 0.02, 1.0), clamp(metal, 0.0, 1.0), h);
}

fn finish_run(seed: u32, p: vec2<f32>, c_in: vec3<f32>, rough_in: f32, metal_in: f32, h: f32, soft: f32) -> Tx {
    let is_metal = metal_in > 0.5;
    let drift = fbmp(p, 3, 3u, seed) - 0.5;
    let drift_rough = fbmp(p, 4, 3u, seed + 3u) - 0.5;
    let tone = 1.0 + drift * select(0.14, 0.08, is_metal);
    let grain = fbmp(p, 96, 2u, seed + 5u) - 0.5;
    let rough = clamp(rough_in + drift_rough * 0.1 + grain * 0.06, 0.02, 1.0);
    let cavity = clamp((soft - h) * 12.0, 0.0, 1.0);
    let occlusion = 1.0 - cavity * select(0.32, 0.18, is_metal);
    var c = c_in * tone * occlusion;
    if !is_metal {
        c = clamp(c, vec3<f32>(0.12), vec3<f32>(0.94));
    }
    return Tx(c, rough, metal_in, h);
}
