//! Updating the model under the paint. A changed version of the model comes in (a new bevel,
//! UVs moved in Blender), and every texel of its UV layout finds the nearest point of the old
//! model's surface that faces the same way. That point's old UV is where the texel's paint
//! was, so each layer can fetch its paint from there
//! ([`crate::texset::Compositor::transfer_by_lookup`]).
//!
//! It works texel by texel rather than corner by corner, as Unwrap's transfer does, because
//! the new triangles don't respect the old seams: a corner-by-corner lookup would smear right
//! across the gap between two old islands.

use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use glam::{Vec2, Vec3};

use crate::highpoly::Bvh;
use crate::mesh::Mesh;

/// A texel nothing of the old model's paint reaches.
pub const NONE: u32 = u32::MAX;

/// A covered texel that found nothing, while the work is under way (v of 65535 is never encoded).
const MISS: u32 = u32::MAX - 1;

/// An old UV in 16 bits a side (an eighth of a texel at 8K), wrapped into the square as the
/// viewport wraps it. Never [`NONE`].
pub fn encode(uv: Vec2) -> u32 {
    let f = uv - uv.floor();
    let q = |x: f32| ((x * 65535.0).round() as u32).min(65534);
    q(f.x) | q(f.y) << 16
}

#[cfg(test)]
pub fn decode(texel: u32) -> Vec2 {
    Vec2::new((texel & 0xffff) as f32, (texel >> 16) as f32) / 65535.0
}

/// Where one new material's texels fetch their paint from.
pub struct Lookup {
    /// The old material (texture set) whose stack and paint it carries on.
    pub source: usize,
    pub size: u32,
    /// Per texel, row by row: the encoded old UV, or [`NONE`].
    pub texels: Vec<u32>,
    /// Texels the new layout covers, and how many of those found paint to fetch.
    pub covered: usize,
    pub found: usize,
}

/// How far a texel looks for the old surface, as a share of the old model's size.
pub const REACH: f32 = 0.04;

/// Which old material each new one carries on from: the one of the same name, otherwise the
/// one most of its surface lies on (by area), otherwise none (a part that's all new).
pub fn sources(old: &Mesh, new: &Mesh, bvh: &Bvh) -> Vec<Option<usize>> {
    let old_material = materials_of(old);
    let reach = reach(old);
    let mut votes = vec![vec![0f32; old.materials.len()]; new.materials.len()];
    for s in &new.submeshes {
        for tri in (s.index_start / 3)..((s.index_start + s.index_count) / 3) {
            let [a, b, c] = corners(new, tri);
            let cross = (b - a).cross(c - a);
            let centre = (a + b + c) / 3.0;
            if let Some((t, ..)) = bvh.closest(centre, cross, reach, None) {
                votes[s.material][old_material[t as usize] as usize] += cross.length();
            }
        }
    }
    new.materials
        .iter()
        .enumerate()
        .map(|(j, m)| {
            old.materials.iter().position(|o| o.name == m.name).or_else(|| {
                votes[j].iter().enumerate().filter(|(_, v)| **v > 0.0).max_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| k)
            })
        })
        .collect()
}

/// Rows each thread takes at a time.
const BAND_ROWS: u32 = 8;

/// For every texel the triangles in `ranges` of `new` cover at `size` texels a side, the old
/// UV of the nearest point facing the same way on `old`'s material `source`. Texels whose
/// nearest point is on another of the old materials, or that find nothing of the old model
/// within reach (a part that's new), fetch nothing. `progress` counts finished bands.
pub fn lookup(old: &Mesh, bvh: &Bvh, new: &Mesh, ranges: &[Range<u32>], source: usize, size: u32, progress: &AtomicU32) -> Lookup {
    let s = size as usize;
    let fsize = size as f32;
    let old_material = materials_of(old);
    let reach = reach(old);
    let bands = size.div_ceil(BAND_ROWS) as usize;
    let mut in_band: Vec<Vec<u32>> = vec![Vec::new(); bands];
    for r in ranges {
        for tri in (r.start / 3)..(r.end / 3) {
            let ys = (0..3).map(|k| new.vertices[new.indices[(tri * 3 + k) as usize] as usize].uv[1] * fsize);
            let (y0, y1) = ys.fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
            if !(y1 >= 0.0 && y0 < fsize) {
                continue;
            }
            let first = (y0.max(0.0) as u32 / BAND_ROWS) as usize;
            let last = (y1.min(fsize - 1.0) as u32 / BAND_ROWS) as usize;
            for b in in_band.iter_mut().take(last.min(bands - 1) + 1).skip(first) {
                b.push(tri);
            }
        }
    }
    let mut texels = vec![NONE; s * s];
    let work: Vec<(usize, &mut [u32])> = texels.chunks_mut(BAND_ROWS as usize * s).enumerate().collect();
    let work = Mutex::new(work);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut hint = None;
                loop {
                    let Some((band, out)) = work.lock().unwrap_or_else(|e| e.into_inner()).pop() else { break };
                    let y_base = band * BAND_ROWS as usize;
                    for &tri in &in_band[band] {
                        let idx = &new.indices[tri as usize * 3..tri as usize * 3 + 3];
                        let uv = [0, 1, 2].map(|k| Vec2::from(new.vertices[idx[k] as usize].uv) * fsize);
                        let pos = [0, 1, 2].map(|k| Vec3::from(new.vertices[idx[k] as usize].pos));
                        let facing = (pos[1] - pos[0]).cross(pos[2] - pos[0]);
                        let area = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]);
                        if area.abs() < 1e-12 {
                            continue;
                        }
                        let (lo, hi) = (uv[0].min(uv[1]).min(uv[2]), uv[0].max(uv[1]).max(uv[2]));
                        let rows = out.len() / s;
                        let y0 = ((lo.y - 0.5).ceil().max(y_base as f32) as usize).max(y_base);
                        let y1 = ((hi.y - 0.5).floor() as i64).min((y_base + rows) as i64 - 1);
                        let x0 = (lo.x - 0.5).ceil().max(0.0) as usize;
                        let x1 = ((hi.x - 0.5).floor() as i64).min(s as i64 - 1);
                        if y1 < y0 as i64 || x1 < x0 as i64 {
                            continue;
                        }
                        for y in y0..=y1 as usize {
                            for x in x0..=x1 as usize {
                                let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                                let l0 = (uv[2] - uv[1]).perp_dot(c - uv[1]) / area;
                                let l1 = (uv[0] - uv[2]).perp_dot(c - uv[2]) / area;
                                let l2 = 1.0 - l0 - l1;
                                if l0 < -1e-5 || l1 < -1e-5 || l2 < -1e-5 {
                                    continue;
                                }
                                let i = (y - y_base) * s + x;
                                // A texel on an edge two triangles share: the first one's will do.
                                if out[i] != NONE && out[i] != MISS {
                                    continue;
                                }
                                let p = pos[0] * l0 + pos[1] * l1 + pos[2] * l2;
                                // Facing the same way first; failing that, whatever is nearest,
                                // for a model whose triangles turned round.
                                let hit = bvh.closest(p, facing, reach, hint).or_else(|| bvh.closest(p, Vec3::ZERO, reach, None));
                                out[i] = match hit {
                                    Some((t, _, u, v)) if old_material[t as usize] as usize == source => {
                                        hint = Some(t);
                                        let oi = &old.indices[t as usize * 3..t as usize * 3 + 3];
                                        let ouv = |k: usize| Vec2::from(old.vertices[oi[k] as usize].uv);
                                        encode(ouv(0) * (1.0 - u - v) + ouv(1) * u + ouv(2) * v)
                                    }
                                    _ => MISS,
                                };
                            }
                        }
                    }
                    progress.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    let (mut covered, mut found) = (0, 0);
    for t in &mut texels {
        if *t != NONE {
            covered += 1;
            if *t == MISS {
                *t = NONE;
            } else {
                found += 1;
            }
        }
    }
    Lookup { source, size, texels, covered, found }
}

/// Bands [`lookup`] will count through for a set of `size`.
pub fn bands(size: u32) -> u32 {
    size.div_ceil(BAND_ROWS)
}

/// The index ranges drawn with each of `mesh`'s materials.
pub fn ranges_of(mesh: &Mesh, material: usize) -> Vec<Range<u32>> {
    mesh.submeshes.iter().filter(|s| s.material == material).map(|s| s.index_start..s.index_start + s.index_count).collect()
}

fn reach(mesh: &Mesh) -> f32 {
    let (lo, hi) = mesh.bounds();
    (hi - lo).length().max(1e-6) * REACH
}

fn corners(mesh: &Mesh, tri: u32) -> [Vec3; 3] {
    [0, 1, 2].map(|k| Vec3::from(mesh.vertices[mesh.indices[(tri * 3 + k) as usize] as usize].pos))
}

/// Each triangle's material.
fn materials_of(mesh: &Mesh) -> Vec<u16> {
    let mut out = vec![0u16; mesh.triangle_count()];
    for s in &mesh.submeshes {
        for t in (s.index_start / 3)..((s.index_start + s.index_count) / 3) {
            if let Some(o) = out.get_mut(t as usize) {
                *o = s.material as u16;
            }
        }
    }
    out
}

/// Everything the worker works out: the new model, and per new material where its paint
/// comes from (none for a part that's all new).
pub struct Remodeled {
    pub mesh: Mesh,
    pub lookups: Vec<Option<Lookup>>,
}

/// Match `new` to `old`: `sizes` gives each old material's texture size.
pub fn remodel(old: &Mesh, new: Mesh, sizes: &[u32], progress: &AtomicU32, total: &AtomicU32) -> Remodeled {
    let bvh = Bvh::build(old);
    let sources = sources(old, &new, &bvh);
    let size_of = |k: usize| sizes.get(k).copied().unwrap_or(crate::texset::size());
    total.store(sources.iter().flatten().map(|&k| bands(size_of(k))).sum::<u32>().max(1), Ordering::Relaxed);
    let lookups = sources
        .iter()
        .enumerate()
        .map(|(j, source)| source.map(|k| lookup(old, &bvh, &new, &ranges_of(&new, j), k, size_of(k), progress)))
        .collect();
    Remodeled { mesh: new, lookups }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;

    fn v(pos: [f32; 3], uv: [f32; 2]) -> Vertex {
        Vertex { pos, normal: [0.0, 0.0, 1.0], uv, tangent: [1.0, 0.0, 0.0, 1.0] }
    }

    /// A square in z = `z`, facing +z (or -z), its UVs the square `uv` (x, y, w, h).
    fn square(z: f32, up: bool, uv: [f32; 4]) -> (Vec<Vertex>, Vec<u32>) {
        let [x, y, w, h] = uv;
        let vs = vec![v([0.0, 0.0, z], [x, y]), v([1.0, 0.0, z], [x + w, y]), v([1.0, 1.0, z], [x + w, y + h]), v([0.0, 1.0, z], [x, y + h])];
        let ix = if up { vec![0, 1, 2, 0, 2, 3] } else { vec![0, 2, 1, 0, 3, 2] };
        (vs, ix)
    }

    #[test]
    fn closest_point_on_a_triangle() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        let (q, u, v) = crate::highpoly::closest_on_triangle(Vec3::new(0.25, 0.25, 3.0), a, b, c);
        assert!((q - Vec3::new(0.25, 0.25, 0.0)).length() < 1e-6 && (u - 0.25).abs() < 1e-6 && (v - 0.25).abs() < 1e-6);
        let (q, ..) = crate::highpoly::closest_on_triangle(Vec3::new(2.0, -1.0, 0.0), a, b, c);
        assert!((q - b).length() < 1e-6);
        let (q, ..) = crate::highpoly::closest_on_triangle(Vec3::new(1.0, 1.0, 0.0), a, b, c);
        assert!((q - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-6);
    }

    #[test]
    fn encoding_round_trips_and_never_reads_as_none() {
        for uv in [Vec2::ZERO, Vec2::new(0.25, 0.75), Vec2::ONE, Vec2::new(0.9999999, 0.9999999), Vec2::new(1.25, -0.5)] {
            let e = encode(uv);
            assert_ne!(e, NONE);
            let back = decode(e);
            let want = uv - uv.floor();
            assert!((back - want).abs().max_element() < 1.0 / 60000.0 || back.max_element() >= 65534.0 / 65535.0, "{uv} -> {back}");
        }
    }

    /// The same square, laid out on the left half before and on the right half now: each new
    /// texel finds the old UV of the same point.
    #[test]
    fn texels_find_the_same_point_under_new_uvs() {
        let (vs, ix) = square(0.0, true, [0.0, 0.0, 0.5, 1.0]);
        let old = Mesh::test_mesh(vs, ix);
        let (vs, ix) = square(0.0, true, [0.5, 0.0, 0.5, 1.0]);
        let new = Mesh::test_mesh(vs, ix);
        let progress = AtomicU32::new(0);
        let bvh = Bvh::build(&old);
        let l = lookup(&old, &bvh, &new, &ranges_of(&new, 0), 0, 64, &progress);
        assert_eq!(l.covered, 32 * 64);
        assert_eq!(l.found, l.covered);
        // Texel (48, 10) is u 0.7578 on the new layout: 0.5156 across the square, so 0.2578 on the old.
        let got = decode(l.texels[10 * 64 + 48]);
        assert!((got - Vec2::new(48.5 / 64.0 - 0.5, 10.5 / 64.0)).abs().max_element() < 1e-3, "{got}");
        assert_eq!(l.texels[10 * 64 + 10], NONE, "the left half is no longer in the layout");
        assert_eq!(progress.load(Ordering::Relaxed), bands(64));
    }

    /// A thin plate: the front and back are a hair apart. Each side's texels fetch that side's
    /// paint, never the other's, however near it is.
    #[test]
    fn the_back_of_a_thin_plate_is_never_taken_for_the_front() {
        let (mut vs, mut ix) = square(0.0, true, [0.0, 0.0, 0.5, 1.0]);
        let (bvs, bix) = square(-0.001, false, [0.5, 0.0, 0.5, 1.0]);
        ix.extend(bix.iter().map(|i| i + vs.len() as u32));
        vs.extend(bvs);
        let old = Mesh::test_mesh(vs.clone(), ix.clone());
        // The new version only swaps the halves round.
        for v in &mut vs {
            v.uv[0] = if v.uv[0] >= 0.5 && v.pos[2] < 0.0 { v.uv[0] - 0.5 } else { v.uv[0] + 0.5 };
        }
        let new = Mesh::test_mesh(vs, ix);
        let bvh = Bvh::build(&old);
        let l = lookup(&old, &bvh, &new, &ranges_of(&new, 0), 0, 64, &AtomicU32::new(0));
        // The front now sits on the right, and fetches from the left, where the front was.
        let front = decode(l.texels[20 * 64 + 40]);
        assert!(front.x < 0.5, "{front}");
        let back = decode(l.texels[20 * 64 + 20]);
        assert!(back.x > 0.5, "{back}");
    }

    /// A part that's new (nowhere near the old model) fetches nothing, and is counted.
    #[test]
    fn new_parts_fetch_nothing() {
        let (vs, ix) = square(0.0, true, [0.0, 0.0, 0.5, 1.0]);
        let old = Mesh::test_mesh(vs.clone(), ix.clone());
        let (mut far, fix) = square(0.0, true, [0.5, 0.0, 0.5, 1.0]);
        for v in &mut far {
            v.pos[0] += 5.0;
        }
        let (mut nvs, mut nix) = (vs, ix);
        nix.extend(fix.iter().map(|i| i + nvs.len() as u32));
        nvs.extend(far);
        let new = Mesh::test_mesh(nvs, nix);
        let bvh = Bvh::build(&old);
        let l = lookup(&old, &bvh, &new, &ranges_of(&new, 0), 0, 64, &AtomicU32::new(0));
        assert_eq!(l.covered, 64 * 64);
        assert_eq!(l.found, 32 * 64);
    }

    /// A material renamed in the new version carries on from the old one its surface lies on.
    #[test]
    fn a_renamed_material_follows_its_surface() {
        let (vs, ix) = square(0.0, true, [0.0, 0.0, 1.0, 1.0]);
        let old = Mesh::test_mesh(vs.clone(), ix.clone());
        let mut new = Mesh::test_mesh(vs, ix);
        new.materials[0].name = "Renamed".into();
        let bvh = Bvh::build(&old);
        assert_eq!(sources(&old, &new, &bvh), vec![Some(0)]);
        let remodeled = remodel(&old, new, &[32], &AtomicU32::new(0), &AtomicU32::new(0));
        let l = remodeled.lookups[0].as_ref().expect("carried on");
        assert_eq!((l.size, l.found), (32, 32 * 32));
    }
}

#[cfg(test)]
mod timing {
    use super::*;

    /// How long matching takes on a big model at 4K. `cargo test --release -- --ignored remodel_timing --nocapture`
    #[test]
    #[ignore]
    fn remodel_timing() {
        let old = crate::mesh::sphere(256, 256);
        let mut new = crate::mesh::sphere(256, 256);
        // Pushed out a little and its UVs turned round, as a new version might be.
        for v in &mut new.vertices {
            for p in &mut v.pos {
                *p *= 1.01;
            }
            v.uv = [1.0 - v.uv[1], v.uv[0]];
        }
        for size in [2048, 4096] {
            let started = std::time::Instant::now();
            let r = remodel(&old, new.clone(), &[size], &AtomicU32::new(0), &AtomicU32::new(0));
            let l = r.lookups[0].as_ref().unwrap();
            println!("{} triangles at {size}: {:.2}s, {} of {} texels found", old.triangle_count(), started.elapsed().as_secs_f32(), l.found, l.covered);
        }
    }
}
