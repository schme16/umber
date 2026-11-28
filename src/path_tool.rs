//! The Path tool's curve: anchors with Bezier handles, laid on the model (or flat in the UV
//! view), cut up into points to paint along, and what a path keeps on its layer so it can be
//! edited and re-laid later (see [`PathObject`]).
//!
//! Nothing here paints: the app turns a [`Path`] into screen points and hands them to the
//! brush's own stroke and dab path (or lays decals along it), so a path stroke looks exactly
//! like one drawn by hand with the same brush.

use glam::Vec3;

/// Where a path lives: on the model, in 3D, or flat in the UV view (x and y are U and V).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Space {
    #[default]
    Model,
    Uv,
}

/// One control point: where the path passes, and the two handles that bend it, as offsets from
/// the point (zero for a straight corner).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Anchor {
    pub at: [f32; 3],
    /// The handle on the side the path comes from.
    pub back: [f32; 3],
    /// The handle on the side it goes to.
    pub fwd: [f32; 3],
    /// Moving one handle keeps the other in line with it.
    pub smooth: bool,
}

impl Anchor {
    pub fn corner(at: Vec3) -> Self {
        Self { at: at.to_array(), ..Default::default() }
    }

    pub fn at(&self) -> Vec3 {
        Vec3::from(self.at)
    }

    pub fn back(&self) -> Vec3 {
        Vec3::from(self.back)
    }

    pub fn fwd(&self) -> Vec3 {
        Vec3::from(self.fwd)
    }

    /// Whether either handle is out.
    pub fn has_handles(&self) -> bool {
        self.back() != Vec3::ZERO || self.fwd() != Vec3::ZERO
    }

    /// Move the forward handle to `to` (an offset); a smooth anchor swings the other handle to
    /// stay in line, at its own length, or the same length when it had none.
    pub fn set_fwd(&mut self, to: Vec3) {
        self.fwd = to.to_array();
        if self.smooth {
            let len = if self.back() == Vec3::ZERO { to.length() } else { self.back().length() };
            self.back = (-to.normalize_or_zero() * len).to_array();
        }
    }

    /// [`Self::set_fwd`] for the back handle.
    pub fn set_back(&mut self, to: Vec3) {
        self.back = to.to_array();
        if self.smooth {
            let len = if self.fwd() == Vec3::ZERO { to.length() } else { self.fwd().length() };
            self.fwd = (-to.normalize_or_zero() * len).to_array();
        }
    }
}

/// A curve through anchors, one cubic Bezier between each pair.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Path {
    pub space: Space,
    pub anchors: Vec<Anchor>,
    /// The last anchor joins back to the first.
    pub closed: bool,
}

/// A point on a cubic Bezier.
pub fn bezier(s: &[Vec3; 4], t: f32) -> Vec3 {
    let u = 1.0 - t;
    s[0] * (u * u * u) + s[1] * (3.0 * u * u * t) + s[2] * (3.0 * u * t * t) + s[3] * (t * t * t)
}

impl Path {
    pub fn new(space: Space) -> Self {
        Self { space, anchors: Vec::new(), closed: false }
    }

    /// How many curved pieces there are between anchors.
    pub fn segment_count(&self) -> usize {
        match self.anchors.len() {
            0 | 1 => 0,
            n if self.closed && n > 2 => n,
            n => n - 1,
        }
    }

    /// The four control points of piece `i`: from one anchor, out along its handle, in along
    /// the next one's, to it.
    pub fn segment(&self, i: usize) -> [Vec3; 4] {
        let a = &self.anchors[i];
        let b = &self.anchors[(i + 1) % self.anchors.len()];
        [a.at(), a.at() + a.fwd(), b.at() + b.back(), b.at()]
    }

    /// Points along the whole curve, `steps(piece)` to each piece, the first and last included
    /// once. A single anchor is a single point.
    pub fn sample(&self, steps: impl Fn(&[Vec3; 4]) -> usize) -> Vec<Vec3> {
        let mut out = Vec::new();
        if let Some(a) = self.anchors.first().filter(|_| self.segment_count() == 0) {
            out.push(a.at());
        }
        for i in 0..self.segment_count() {
            let s = self.segment(i);
            let n = steps(&s).max(1);
            if i == 0 {
                out.push(s[0]);
            }
            for k in 1..=n {
                out.push(bezier(&s, k as f32 / n as f32));
            }
        }
        out
    }

    /// The piece nearest `to` as `project` puts the curve on screen: which piece, where along
    /// it (0 to 1) and how far away.
    pub fn nearest(&self, project: impl Fn(Vec3) -> Option<glam::Vec2>, to: glam::Vec2) -> Option<(usize, f32, f32)> {
        let mut best: Option<(usize, f32, f32)> = None;
        for i in 0..self.segment_count() {
            let s = self.segment(i);
            const N: usize = 32;
            let pts: Vec<Option<glam::Vec2>> = (0..=N).map(|k| project(bezier(&s, k as f32 / N as f32))).collect();
            for k in 0..N {
                let (Some(a), Some(b)) = (pts[k], pts[k + 1]) else { continue };
                let ab = b - a;
                let u = if ab.length_squared() > 1e-9 { ((to - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
                let d = (a + ab * u - to).length();
                if best.is_none_or(|(.., bd)| d < bd) {
                    best = Some((i, (k as f32 + u) / N as f32, d));
                }
            }
        }
        best
    }

    /// Put a new anchor on piece `i` at `t`, shaped so the curve stays exactly as it was.
    /// Returns its index.
    pub fn insert(&mut self, i: usize, t: f32) -> usize {
        let s = self.segment(i);
        let q0 = s[0].lerp(s[1], t);
        let q1 = s[1].lerp(s[2], t);
        let q2 = s[2].lerp(s[3], t);
        let r0 = q0.lerp(q1, t);
        let r1 = q1.lerp(q2, t);
        let at = r0.lerp(r1, t);
        let next = (i + 1) % self.anchors.len();
        self.anchors[i].fwd = (q0 - s[0]).to_array();
        self.anchors[next].back = (q2 - s[3]).to_array();
        let anchor = Anchor { at: at.to_array(), back: (r0 - at).to_array(), fwd: (r1 - at).to_array(), smooth: true };
        self.anchors.insert(i + 1, anchor);
        i + 1
    }

    /// Give anchor `i` handles that run along the way the path goes through it, a third of the
    /// way to each neighbour, so a corner becomes a smooth bend.
    pub fn round(&mut self, i: usize) {
        let n = self.anchors.len();
        if n < 2 {
            return;
        }
        let at = self.anchors[i].at();
        let prev = (i > 0 || self.closed).then(|| self.anchors[(i + n - 1) % n].at());
        let next = (i + 1 < n || self.closed).then(|| self.anchors[(i + 1) % n].at());
        let way = match (prev, next) {
            (Some(p), Some(q)) => (q - p).normalize_or_zero(),
            (None, Some(q)) => (q - at).normalize_or_zero(),
            (Some(p), None) => (at - p).normalize_or_zero(),
            (None, None) => return,
        };
        let back = prev.map_or(0.0, |p| (at - p).length() / 3.0);
        let fwd = next.map_or(0.0, |q| (q - at).length() / 3.0);
        let a = &mut self.anchors[i];
        a.back = (-way * back).to_array();
        a.fwd = (way * fwd).to_array();
        a.smooth = true;
    }

    /// Make anchor `i` a sharp corner again, with no handles.
    pub fn sharpen(&mut self, i: usize) {
        self.anchors[i] = Anchor::corner(self.anchors[i].at());
    }

    /// Take anchor `i` out; the curve closes up over the gap. A closed path left with fewer
    /// than three anchors opens.
    pub fn remove(&mut self, i: usize) {
        if i < self.anchors.len() {
            self.anchors.remove(i);
        }
        if self.anchors.len() < 3 {
            self.closed = false;
        }
    }
}

/// How a stroke along a path changes from end to end.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Profile {
    /// The share of the length (0 to 0.5) over which the stroke swells from a point to its
    /// full width at the start, and shrinks back to a point at the end.
    pub taper_in: f32,
    pub taper_out: f32,
    /// Pen pressure along the curve: what it is at the start and at the end, in between steadily
    /// changing. Where the brush follows pressure (size, opacity), this is what it follows.
    pub press_in: f32,
    pub press_out: f32,
}

impl Default for Profile {
    fn default() -> Self {
        Self { taper_in: 0.0, taper_out: 0.0, press_in: 1.0, press_out: 1.0 }
    }
}

/// The smallest a taper brings a stroke down to (of its width), so it ends in a point rather
/// than in nothing.
const TAPER_FLOOR: f32 = 0.06;

impl Profile {
    /// Pressure and width scale at `along` of a stroke `total` long.
    pub fn at(&self, along: f32, total: f32) -> (f32, f32) {
        let t = if total > 0.0 { (along / total).clamp(0.0, 1.0) } else { 0.0 };
        let ramp = |x: f32, over: f32| {
            if over <= 1e-4 {
                return 1.0;
            }
            let k = (x / over).clamp(0.0, 1.0);
            let k = k * k * (3.0 - 2.0 * k);
            TAPER_FLOOR + (1.0 - TAPER_FLOOR) * k
        };
        let taper = ramp(t, self.taper_in.clamp(0.0, 0.5)).min(ramp(1.0 - t, self.taper_out.clamp(0.0, 0.5)));
        (self.press_in + (self.press_out - self.press_in) * t, taper)
    }
}

/// A path kept on its layer, with the brush it was laid with, so it can be taken back in hand
/// and edited, and laid again.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PathObject {
    pub path: Path,
    pub profile: Profile,
    /// Scatter and jitter vary stroke to stroke; kept, so laying it again gives the same one.
    pub seed: u32,
    /// The brush's settings (as a brush preset keeps them) and the colour it painted.
    pub brush: serde_json::Map<String, serde_json::Value>,
    pub colour: [u8; 3],
    /// How wide the stroke was, in the model's (or the texture's) own units, so it comes out as
    /// wide at any zoom.
    pub width: f32,
    /// A decal repeated along the path in place of the brush; only its picture, size, turn,
    /// opacity, channels, depth and gap are used.
    pub decal: Option<crate::decal::Object>,
}

impl PathObject {
    /// Whether it can be laid again after the work is opened.
    pub fn keeps(&self) -> bool {
        self.path.anchors.len() >= 2 && self.decal.as_ref().is_none_or(|d| d.keeps())
    }

    pub fn layer_name(&self) -> String {
        match &self.decal {
            Some(d) => format!("Path: {}", d.layer_name()),
            None => "Path".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> Path {
        let mut p = Path::new(Space::Model);
        p.anchors.push(Anchor::corner(Vec3::ZERO));
        p.anchors.push(Anchor::corner(Vec3::new(4.0, 0.0, 0.0)));
        p
    }

    #[test]
    fn a_straight_piece_samples_evenly() {
        let pts = line().sample(|_| 4);
        assert_eq!(pts.len(), 5);
        assert!((pts[2].x - 2.0).abs() < 1e-5);
        assert!((pts[4].x - 4.0).abs() < 1e-5);
    }

    #[test]
    fn handles_bend_the_curve_towards_them() {
        let mut p = line();
        p.anchors[0].fwd = [0.0, 3.0, 0.0];
        p.anchors[1].back = [0.0, 3.0, 0.0];
        let pts = p.sample(|_| 8);
        assert!(pts[4].y > 1.0, "the middle is pulled up: {:?}", pts[4]);
        assert_eq!(pts[0], Vec3::ZERO);
        assert_eq!(*pts.last().unwrap(), Vec3::new(4.0, 0.0, 0.0));
    }

    #[test]
    fn inserting_keeps_the_curve_where_it_was() {
        let mut p = line();
        p.anchors[0].fwd = [1.0, 2.0, 0.0];
        p.anchors[1].back = [-1.0, 2.0, 0.0];
        let before = p.segment(0);
        let mid = bezier(&before, 0.3);
        let i = p.insert(0, 0.3);
        assert_eq!(p.anchors.len(), 3);
        assert!((p.anchors[i].at() - mid).length() < 1e-5);
        // Every point of the old curve is still on the two new pieces.
        for k in 0..=10 {
            let old = bezier(&before, 0.3 * k as f32 / 10.0);
            let new = bezier(&p.segment(0), k as f32 / 10.0);
            assert!((old - new).length() < 1e-4, "{old:?} vs {new:?}");
        }
    }

    #[test]
    fn rounding_a_middle_anchor_runs_it_along_its_neighbours() {
        let mut p = Path::new(Space::Model);
        for x in [0.0, 3.0, 6.0] {
            p.anchors.push(Anchor::corner(Vec3::new(x, if x == 3.0 { 1.0 } else { 0.0 }, 0.0)));
        }
        p.round(1);
        let a = p.anchors[1];
        assert!(a.smooth && a.fwd().x > 0.0 && a.back().x < 0.0);
        assert!((a.fwd() + a.back()).length() < 1e-5, "the two handles are in line and as long");
        p.sharpen(1);
        assert!(!p.anchors[1].has_handles());
    }

    #[test]
    fn a_smooth_anchor_keeps_its_handles_in_line() {
        let mut a = Anchor { smooth: true, ..Anchor::corner(Vec3::ZERO) };
        a.set_fwd(Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(a.back(), Vec3::new(-2.0, 0.0, 0.0));
        a.set_fwd(Vec3::new(0.0, 4.0, 0.0));
        assert!((a.back() - Vec3::new(0.0, -2.0, 0.0)).length() < 1e-5, "the other keeps its length: {:?}", a.back());
        let mut c = Anchor::corner(Vec3::ZERO);
        c.set_fwd(Vec3::X);
        assert_eq!(c.back(), Vec3::ZERO, "a corner's handles are its own");
    }

    #[test]
    fn closing_adds_a_piece_and_removing_reopens() {
        let mut p = Path::new(Space::Uv);
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)] {
            p.anchors.push(Anchor::corner(Vec3::new(x, y, 0.0)));
        }
        assert_eq!(p.segment_count(), 2);
        p.closed = true;
        assert_eq!(p.segment_count(), 3);
        p.remove(1);
        assert!(!p.closed && p.segment_count() == 1);
    }

    #[test]
    fn the_nearest_piece_is_found_through_a_projection() {
        let mut p = line();
        p.anchors.push(Anchor::corner(Vec3::new(4.0, 4.0, 0.0)));
        let flat = |w: Vec3| Some(glam::Vec2::new(w.x, w.y));
        let (piece, t, d) = p.nearest(flat, glam::Vec2::new(4.2, 3.0)).unwrap();
        assert_eq!(piece, 1);
        // Where it says, on the piece, is the point level with where it was asked about.
        let at = bezier(&p.segment(1), t);
        assert!((at.y - 3.0).abs() < 0.05 && (d - 0.2).abs() < 0.05, "{at:?} {d}");
    }

    #[test]
    fn a_profile_tapers_the_ends_and_slides_the_pressure() {
        let pr = Profile { taper_in: 0.2, taper_out: 0.2, press_in: 0.4, press_out: 1.0 };
        let (p0, w0) = pr.at(0.0, 100.0);
        let (p1, w1) = pr.at(100.0, 100.0);
        let (pm, wm) = pr.at(50.0, 100.0);
        assert!(w0 < 0.1 && w1 < 0.1 && wm == 1.0, "{w0} {w1} {wm}");
        assert!((p0 - 0.4).abs() < 1e-6 && (p1 - 1.0).abs() < 1e-6 && (pm - 0.7).abs() < 1e-6);
        // No taper, no change.
        assert_eq!(Profile::default().at(3.0, 10.0), (1.0, 1.0));
    }

    #[test]
    fn a_kept_path_survives_saving() {
        let mut brush = serde_json::Map::new();
        brush.insert("size".into(), serde_json::json!(24.0));
        let object = PathObject { path: line(), profile: Profile { taper_out: 0.3, ..Default::default() }, seed: 7, brush, colour: [200, 10, 10], width: 0.02, decal: None };
        let text = serde_json::to_string(&object).unwrap();
        let back: PathObject = serde_json::from_str(&text).unwrap();
        assert_eq!(back, object);
        assert!(back.keeps());
    }
}
