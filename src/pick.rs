//! Which triangle shows at each pixel, worked out on the CPU: for picking everything inside a
//! box on screen (a marquee over mesh pieces), and for telling pieces apart where a magnetic
//! lasso looks for edges. One-off actions, not something the view needs every frame.

use glam::{Mat4, Vec4};

use crate::mesh::Mesh;

/// Nothing shows at this pixel.
pub const NONE: u32 = u32::MAX;

/// The nearest triangle at every pixel of a `size` view (`view_proj` takes the model to the
/// screen), row by row from the top, [`NONE`] where the model isn't. Both sides of a triangle
/// count, as in picking by a ray.
pub fn triangle_buffer(mesh: &Mesh, view_proj: Mat4, size: [u32; 2]) -> Vec<u32> {
    let (w, h) = (size[0].max(1) as usize, size[1].max(1) as usize);
    let mut ids = vec![NONE; w * h];
    let mut depth = vec![f32::MAX; w * h];
    let clip: Vec<Vec4> = mesh.vertices.iter().map(|v| view_proj * Vec4::new(v.pos[0], v.pos[1], v.pos[2], 1.0)).collect();
    let near = 1e-4;
    for (t, idx) in mesh.indices.chunks_exact(3).enumerate() {
        let c = [clip[idx[0] as usize], clip[idx[1] as usize], clip[idx[2] as usize]];
        if c.iter().all(|p| p.w <= near) {
            continue;
        }
        // Cut off what's behind the eye: a polygon of three or four corners.
        let mut poly: Vec<Vec4> = Vec::with_capacity(4);
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if a.w > near {
                poly.push(a);
            }
            if (a.w > near) != (b.w > near) {
                poly.push(a + (b - a) * ((near - a.w) / (b.w - a.w)));
            }
        }
        for k in 1..poly.len().saturating_sub(1) {
            raster([poly[0], poly[k], poly[k + 1]], t as u32, w, h, &mut ids, &mut depth);
        }
    }
    ids
}

fn raster(c: [Vec4; 3], id: u32, w: usize, h: usize, ids: &mut [u32], depth: &mut [f32]) {
    let p = c.map(|v| [(v.x / v.w * 0.5 + 0.5) * w as f32, (1.0 - (v.y / v.w * 0.5 + 0.5)) * h as f32, v.z / v.w]);
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    if area.abs() < 1e-9 || p.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
        return;
    }
    let lo = [p.iter().map(|q| q[0]).fold(f32::MAX, f32::min), p.iter().map(|q| q[1]).fold(f32::MAX, f32::min)];
    let hi = [p.iter().map(|q| q[0]).fold(f32::MIN, f32::max), p.iter().map(|q| q[1]).fold(f32::MIN, f32::max)];
    if hi[0] < 0.0 || hi[1] < 0.0 || lo[0] > w as f32 || lo[1] > h as f32 {
        return;
    }
    let (x0, x1) = ((lo[0].floor().max(0.0)) as usize, (hi[0].ceil().min(w as f32)) as usize);
    let (y0, y1) = ((lo[1].floor().max(0.0)) as usize, (hi[1].ceil().min(h as f32)) as usize);
    for y in y0..y1 {
        for x in x0..x1 {
            let q = [x as f32 + 0.5, y as f32 + 0.5];
            let e0 = ((p[2][0] - p[1][0]) * (q[1] - p[1][1]) - (p[2][1] - p[1][1]) * (q[0] - p[1][0])) / area;
            let e1 = ((p[0][0] - p[2][0]) * (q[1] - p[2][1]) - (p[0][1] - p[2][1]) * (q[0] - p[2][0])) / area;
            let e2 = 1.0 - e0 - e1;
            if e0 < 0.0 || e1 < 0.0 || e2 < 0.0 {
                continue;
            }
            let z = e0 * p[0][2] + e1 * p[1][2] + e2 * p[2][2];
            let i = y * w + x;
            if z < depth[i] {
                depth[i] = z;
                ids[i] = id;
            }
        }
    }
}

/// The triangles with a pixel inside `rect` (left, top, right, bottom in pixels), each once.
pub fn triangles_in(ids: &[u32], size: [u32; 2], rect: [f32; 4]) -> Vec<u32> {
    let (w, h) = (size[0] as usize, size[1] as usize);
    let (x0, x1) = (rect[0].floor().max(0.0) as usize, (rect[2].ceil().max(0.0) as usize).min(w));
    let (y0, y1) = (rect[1].floor().max(0.0) as usize, (rect[3].ceil().max(0.0) as usize).min(h));
    let mut seen = std::collections::BTreeSet::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let t = ids[y * w + x];
            if t != NONE {
                seen.insert(t);
            }
        }
    }
    seen.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn front_view() -> Mat4 {
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, Vec3::Y);
        Mat4::perspective_rh(40f32.to_radians(), 1.0, 0.1, 20.0) * view
    }

    #[test]
    fn the_cube_shows_only_its_front_triangles_in_the_middle() {
        let mesh = crate::mesh::cube();
        let ids = triangle_buffer(&mesh, front_view(), [64, 64]);
        assert_eq!(ids[0], NONE, "corners see past the cube");
        let middle = ids[32 * 64 + 32];
        assert_ne!(middle, NONE);
        // The front face of the cube: both of its triangles are along +Z.
        let tri = &mesh.indices[middle as usize * 3..middle as usize * 3 + 3];
        let z: Vec<f32> = tri.iter().map(|&i| mesh.vertices[i as usize].pos[2]).collect();
        assert!(z.iter().all(|&z| z > 0.0), "the nearest face, not the back: {z:?}");
        // A box over the middle holds that face's triangles and nothing hidden behind.
        let inside = triangles_in(&ids, [64, 64], [20.0, 20.0, 44.0, 44.0]);
        assert!(!inside.is_empty() && inside.len() <= 4, "{inside:?}");
        assert!(inside.iter().all(|&t| mesh.indices[t as usize * 3..t as usize * 3 + 3].iter().all(|&i| mesh.vertices[i as usize].pos[2] > 0.0)));
    }

    #[test]
    fn a_triangle_partly_behind_the_eye_still_shows() {
        // A big floor under the camera, reaching behind it.
        let mut mesh = crate::mesh::cube();
        for v in &mut mesh.vertices {
            v.pos = [v.pos[0] * 40.0, -1.0 + v.pos[1] * 0.01, v.pos[2] * 40.0];
        }
        let ids = triangle_buffer(&mesh, front_view(), [32, 32]);
        assert_ne!(ids[31 * 32 + 16], NONE, "the floor fills the bottom of the view");
    }
}
