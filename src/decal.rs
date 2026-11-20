//! Decals: a picture placed on the model that stays live while you move, size and turn it,
//! then is set down as paint on the selected layer.
//!
//! A placed decal is a rectangle lying on the surface at a point, facing out along the
//! surface's normal there. It is painted by projecting straight down that normal (an
//! orthographic view of its own, see [`Placed::view`]), so it lands the same however the
//! camera looks at it, and the camera can turn round it freely while it's being placed.

use std::path::PathBuf;

use egui::{Pos2, Vec2 as EVec2};
use glam::{Mat4, Quat, Vec2, Vec3};

use crate::brush::{Dab, View};
use crate::brush_texture::Pixels;
use crate::mesh::Image;

/// Pixels across the decal's own view, for working out which surfaces it can reach.
pub const RES: u32 = 1024;
/// Built-in decals are drawn at this size.
const BUILT_IN: u32 = 256;
/// How close to a corner or the turn knob a press grabs it, in points.
const GRAB: f32 = 14.0;
/// How far the turn knob sits beyond the top edge, in points.
const KNOB: f32 = 26.0;

/// Pictures that come with Umber: hardware for game props.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Rivet,
    Bolt,
    Screw,
    BulletHole,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Rivet, Kind::Bolt, Kind::Screw, Kind::BulletHole];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Rivet => "Rivet",
            Kind::Bolt => "Bolt",
            Kind::Screw => "Screw",
            Kind::BulletHole => "Bullet hole",
        }
    }
}

/// Where a decal's picture comes from. Saved with the brush settings.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Source {
    BuiltIn(Kind),
    File(PathBuf),
}

impl Default for Source {
    fn default() -> Self {
        Source::BuiltIn(Kind::Rivet)
    }
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Source::BuiltIn(k) => k.name().to_owned(),
            Source::File(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
        }
    }
}

/// The picture and its surface. A file brings the rest of its texture set, as the brush
/// texture does.
pub fn pixels(source: &Source) -> anyhow::Result<Pixels> {
    match source {
        Source::BuiltIn(k) => Ok(built_in(*k)),
        Source::File(p) => crate::brush_texture::load_file(p),
    }
}

/// A small picture for the picker and the pointer, the whole decal fitted in a square, still
/// see-through where it is.
pub fn thumbnail(img: &Image, size: u32) -> egui::ColorImage {
    let src = image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone()).expect("sized to match");
    let scale = size as f32 / img.width.max(img.height) as f32;
    let (w, h) = (((img.width as f32 * scale).round() as u32).max(1), ((img.height as f32 * scale).round() as u32).max(1));
    let small = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
    let (ox, oy) = ((size - w.min(size)) / 2, (size - h.min(size)) / 2);
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let p = if x >= ox && y >= oy && x - ox < w && y - oy < h { *small.get_pixel(x - ox, y - oy) } else { image::Rgba([0, 0, 0, 0]) };
            rgba.extend_from_slice(&p.0);
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([size as usize, size as usize], &rgba)
}

// ---------------------------------------------------------------- built-in pictures

/// One texel of a built-in: coverage, sRGB colour, then height (0.5 is level with the
/// surface), roughness and metalness, all 0..1.
struct Texel {
    alpha: f32,
    colour: [f32; 3],
    height: f32,
    rough: f32,
    metal: f32,
}

/// Coverage of a shape whose edge is `d` away (negative inside), smoothed over about a texel.
fn edge(d: f32) -> f32 {
    let texel = 2.0 / BUILT_IN as f32;
    (0.5 - d / texel).clamp(0.0, 1.0)
}

/// Distance outside a hexagon with corners on the x axis, `apothem` from centre to each flat side.
fn hexagon(p: Vec2, apothem: f32) -> f32 {
    let d = [0.0f32, 60.0, 120.0].iter().map(|a| p.dot(Vec2::from_angle((a + 30.0f32).to_radians())).abs()).fold(0.0, f32::max);
    d - apothem
}

fn texel(kind: Kind, p: Vec2) -> Texel {
    let r = p.length();
    match kind {
        Kind::Rivet => {
            let rad = 0.9;
            let dome = (1.0 - (r / rad).powi(2)).max(0.0).sqrt();
            Texel { alpha: edge(r - rad), colour: [0.56, 0.57, 0.6], height: 0.5 + 0.45 * dome, rough: 0.35, metal: 1.0 }
        }
        Kind::Bolt => {
            // A hex head on a round washer.
            let washer = 0.95;
            let hex = hexagon(p, 0.6);
            let head = (-hex / 0.1).clamp(0.0, 1.0);
            let shade = 0.42 + 0.08 * head;
            Texel { alpha: edge(r - washer), colour: [shade, shade, shade + 0.02], height: 0.58 + 0.3 * head, rough: 0.45, metal: 1.0 }
        }
        Kind::Screw => {
            // A brass dome with a cross in it.
            let rad = 0.9;
            let dome = (1.0 - (r / rad).powi(2)).max(0.0).sqrt();
            let slot = |a: f32, b: f32| a.abs() < 0.09 && b.abs() < 0.58;
            let cut = slot(p.x, p.y) || slot(p.y, p.x);
            let height = if cut { 0.5 } else { 0.5 + 0.32 * dome };
            let colour = if cut { [0.35, 0.27, 0.12] } else { [0.72, 0.58, 0.32] };
            Texel { alpha: edge(r - rad), colour, height, rough: 0.3, metal: 1.0 }
        }
        Kind::BulletHole => {
            // A dark hole, a torn rim, and scorching that fades out.
            let hole = 0.3;
            let rim = 0.48;
            if r < hole {
                Texel { alpha: 1.0, colour: [0.06, 0.05, 0.05], height: 0.08 + 0.3 * (r / hole).powi(2), rough: 0.9, metal: 0.0 }
            } else if r < rim {
                let t = (r - hole) / (rim - hole);
                let lift = (t * std::f32::consts::PI).sin();
                Texel { alpha: 1.0, colour: [0.24, 0.21, 0.19], height: 0.5 + 0.14 * lift, rough: 0.7, metal: 0.0 }
            } else {
                let fade = (1.0 - (r - rim) / (0.95 - rim)).clamp(0.0, 1.0);
                Texel { alpha: fade * fade * 0.85, colour: [0.1, 0.09, 0.08], height: 0.5, rough: 0.85, metal: 0.0 }
            }
        }
    }
}

/// A built-in decal. Each is drawn once and kept, so the picker and the decal share it.
fn built_in(kind: Kind) -> Pixels {
    static DRAWN: std::sync::Mutex<Vec<(Kind, Pixels)>> = std::sync::Mutex::new(Vec::new());
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, px)) = drawn.iter().find(|(k, _)| *k == kind) {
        return px.clone();
    }
    let n = BUILT_IN;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut colour = Vec::with_capacity((n * n * 4) as usize);
    let mut surface = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let p = Vec2::new((x as f32 + 0.5) / n as f32 * 2.0 - 1.0, (y as f32 + 0.5) / n as f32 * 2.0 - 1.0);
            let t = texel(kind, p);
            let c = t.colour.map(byte);
            colour.extend_from_slice(&[c[0], c[1], c[2], byte(t.alpha)]);
            surface.extend_from_slice(&[byte(t.height), byte(t.rough), byte(t.metal), 255]);
        }
    }
    let px = Pixels {
        colour: Image { width: n, height: n, rgba: colour },
        height: Image { width: n, height: n, rgba: surface },
        rough_map: true,
        metal_map: true,
        found: vec!["colour", "height", "roughness", "metal"],
    };
    drawn.push((kind, px.clone()));
    px
}

// ---------------------------------------------------------------- placing

/// A decal on the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub at: Vec3,
    /// Out of the surface, on the side it's seen from.
    pub normal: Vec3,
    /// Which way the picture's top points before `turn`, lying flat on the surface.
    pub up: Vec3,
    /// Radians about the normal, anticlockwise seen from outside.
    pub turn: f32,
    /// Model units across the picture's longer side.
    pub size: f32,
    /// The picture's width over its height.
    pub aspect: f32,
}

/// `v` laid flat on the surface with normal `n`, or any direction along it when `v` points
/// straight out of it.
fn flatten(v: Vec3, n: Vec3) -> Vec3 {
    let u = v - n * v.dot(n);
    if u.length_squared() > 1e-6 {
        return u.normalize();
    }
    n.any_orthonormal_vector()
}

impl Placed {
    /// A decal at `at`, upright as seen by a camera whose up is `camera_up`.
    pub fn new(at: Vec3, normal: Vec3, camera_up: Vec3, size: f32, turn: f32, aspect: f32) -> Self {
        let normal = normal.normalize_or(Vec3::Z);
        Self { at, normal, up: flatten(camera_up, normal), turn, size, aspect: aspect.max(1e-3) }
    }

    /// The same decal slid to another spot, keeping the way it points as best the new surface
    /// allows.
    pub fn moved_to(&self, at: Vec3, normal: Vec3) -> Self {
        let normal = normal.normalize_or(self.normal);
        Self { at, normal, up: flatten(self.up, normal), ..*self }
    }

    /// The picture's right and top directions, turned.
    pub fn axes(&self) -> (Vec3, Vec3) {
        let up = Quat::from_axis_angle(self.normal, self.turn) * self.up;
        (up.cross(self.normal), up)
    }

    /// Half the width and half the height, in model units.
    pub fn half(&self) -> Vec2 {
        let s = self.size * 0.5;
        if self.aspect >= 1.0 { Vec2::new(s, s / self.aspect) } else { Vec2::new(s * self.aspect, s) }
    }

    /// Top left, top right, bottom right, bottom left.
    pub fn corners(&self) -> [Vec3; 4] {
        let (right, up) = self.axes();
        let h = self.half();
        let (x, y) = (right * h.x, up * h.y);
        [self.at - x + y, self.at + x + y, self.at + x - y, self.at - x - y]
    }

    /// Looking straight down the normal from a little way out, over the picture and no more.
    /// `reach` is how far past the surface it looks, so it can tell what it can reach.
    pub fn view(&self, reach: f32) -> View {
        let back = self.size.max(1e-4);
        let eye = self.at + self.normal * back;
        let (_, up) = self.axes();
        let h = self.half();
        let view = Mat4::look_at_rh(eye, self.at, up);
        let proj = Mat4::orthographic_rh(-h.x, h.x, -h.y, h.y, 0.0, back + reach.max(back));
        View { view_proj: proj * view, eye, size: [RES, RES], along: Some(self.normal) }
    }

    /// The one dab that covers the whole of [`Self::view`].
    pub fn dab(strength: f32) -> Dab {
        let c = RES as f32 * 0.5;
        Dab { center: [c, c], axis: [1.0, 0.0], radius: c, squash: 1.0, strength, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] }
    }
}

// ---------------------------------------------------------------- handles on screen

/// What a press on a placed decal takes hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Move,
    /// Sizes it from the centre.
    Corner(usize),
    Turn,
}

/// A placed decal as it lands on screen, in points.
#[derive(Clone, Copy, Debug)]
pub struct Handles {
    pub corners: [Pos2; 4],
    pub centre: Pos2,
    pub knob: Pos2,
    /// The middle of the top edge, where the knob's stalk starts.
    pub top: Pos2,
}

impl Handles {
    /// `project` takes a point on the model to the screen, or `None` behind the camera.
    pub fn new(placed: &Placed, project: impl Fn(Vec3) -> Option<Pos2>) -> Option<Self> {
        let c = placed.corners();
        let corners = [project(c[0])?, project(c[1])?, project(c[2])?, project(c[3])?];
        let centre = project(placed.at)?;
        let top = corners[0] + (corners[1] - corners[0]) * 0.5;
        let out = top - centre;
        let dir = if out.length() > 1e-3 { out / out.length() } else { EVec2::new(0.0, -1.0) };
        Some(Self { corners, centre, knob: top + dir * KNOB, top })
    }

    /// What a press at `p` would take hold of. The knob and corners win over the inside.
    pub fn grip_at(&self, p: Pos2) -> Option<Grip> {
        if self.knob.distance(p) <= GRAB {
            return Some(Grip::Turn);
        }
        if let Some(i) = (0..4).filter(|i| self.corners[*i].distance(p) <= GRAB).min_by(|a, b| {
            self.corners[*a].distance(p).total_cmp(&self.corners[*b].distance(p))
        }) {
            return Some(Grip::Corner(i));
        }
        self.contains(p).then_some(Grip::Move)
    }

    /// Whether `p` is inside the outline (which may be seen from behind, so either winding).
    pub fn contains(&self, p: Pos2) -> bool {
        let side = |a: Pos2, b: Pos2| (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        let s: Vec<f32> = (0..4).map(|i| side(self.corners[i], self.corners[(i + 1) % 4])).collect();
        s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat() -> Placed {
        // On the ground, seen from above with the camera's up along -Z.
        Placed::new(Vec3::ZERO, Vec3::Y, Vec3::NEG_Z, 2.0, 0.0, 2.0)
    }

    #[test]
    fn a_wide_picture_lies_wide_and_upright() {
        let p = flat();
        let [tl, tr, br, bl] = p.corners();
        assert!((tr - tl).length() > (tl - bl).length(), "wider than tall");
        assert!((tl.z - bl.z) < 0.0, "top is towards the camera's up");
        assert!((tr.x - tl.x) > 0.0, "right is to the right, seen from above");
        assert!((br - bl).length() - 2.0 < 1e-5);
    }

    #[test]
    fn turning_goes_anticlockwise_seen_from_outside() {
        let p = Placed { turn: std::f32::consts::FRAC_PI_2, ..flat() };
        let (_, up) = p.axes();
        // Seen from above (+Y) with -Z up the screen, anticlockwise turns up towards -X.
        assert!((up - Vec3::NEG_X).length() < 1e-5, "{up}");
    }

    #[test]
    fn its_own_view_covers_exactly_the_picture() {
        let p = Placed { turn: 0.7, ..flat() };
        let v = p.view(10.0);
        let corners = p.corners();
        let expect = [[0.0, 0.0], [RES as f32, 0.0], [RES as f32, RES as f32], [0.0, RES as f32]];
        for (c, want) in corners.iter().zip(expect) {
            let ndc = v.view_proj.project_point3(*c);
            let px = [(ndc.x * 0.5 + 0.5) * RES as f32, (0.5 - ndc.y * 0.5) * RES as f32];
            assert!((px[0] - want[0]).abs() < 0.5 && (px[1] - want[1]).abs() < 0.5, "{c} lands at {px:?}, wanted {want:?}");
        }
    }

    #[test]
    fn moving_onto_a_wall_keeps_it_pointing_the_same_way() {
        let p = flat().moved_to(Vec3::new(0.0, 1.0, 1.0), Vec3::Z);
        assert!(p.up.dot(Vec3::Z).abs() < 1e-5, "lies on the wall");
        assert!(p.up.length() > 0.99);
    }

    #[test]
    fn presses_find_the_right_handle() {
        let h = Handles::new(&flat(), |v| Some(Pos2::new(100.0 + v.x * 50.0, 100.0 + v.z * 50.0))).unwrap();
        assert_eq!(h.grip_at(h.corners[2] + EVec2::new(3.0, 3.0)), Some(Grip::Corner(2)));
        assert_eq!(h.grip_at(h.knob), Some(Grip::Turn));
        assert_eq!(h.grip_at(h.centre), Some(Grip::Move));
        assert_eq!(h.grip_at(Pos2::new(400.0, 400.0)), None);
    }

    #[test]
    fn built_ins_are_see_through_round_the_outside() {
        for k in Kind::ALL {
            let px = built_in(k);
            assert_eq!(px.colour.rgba[3], 0, "{} has a see-through corner", k.name());
            let mid = ((BUILT_IN / 2 * BUILT_IN + BUILT_IN / 2) * 4) as usize;
            assert!(px.colour.rgba[mid + 3] > 200, "{} is solid in the middle", k.name());
        }
    }
}
