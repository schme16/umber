//! Where the stencil of the View projection sits on screen. The brush lays its picture fixed
//! to the view (see `ink` in `brush.wgsl`): a screen point p, in pixels from the view's
//! top-left, reads the picture at `R(p / tile) - offset`, with R a turn by the brush's angle
//! and `tile` 512 points times the scale. The stencil is described the way it's moved, by its
//! middle, scale and turn, and this works out both the offset the shader wants and where the
//! picture lies on screen, from the same numbers, so what's drawn over the view is what paints.

use egui::{Pos2, Rect, Vec2, vec2};

/// The side of the picture at scale 1, in points: [`crate::brush_texture::Projection::tile`].
pub const SIDE: f32 = 512.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stencil {
    /// The view the stencil is on.
    pub rect: Rect,
    /// Its middle, as a share of the view across and down.
    pub at: [f32; 2],
    pub scale: f32,
    /// Degrees: the brush's texture turn.
    pub turn: f32,
}

impl Stencil {
    fn cs_sn(&self) -> (f32, f32) {
        let a = self.turn.to_radians();
        (a.cos(), a.sin())
    }

    /// The side of the picture, in points.
    pub fn side(&self) -> f32 {
        SIDE * self.scale
    }

    pub fn centre(&self) -> Pos2 {
        self.rect.min + vec2(self.at[0] * self.rect.width(), self.at[1] * self.rect.height())
    }

    /// The picture's coordinates (0 to 1 across and down it) at screen point `p`.
    pub fn uv_at(&self, p: Pos2) -> Vec2 {
        let (cs, sn) = self.cs_sn();
        let q = (p - self.centre()) / self.side();
        vec2(q.x * cs - q.y * sn + 0.5, q.x * sn + q.y * cs + 0.5)
    }

    /// The screen point showing the picture's coordinates `uv`.
    pub fn point_at(&self, uv: Vec2) -> Pos2 {
        let (cs, sn) = self.cs_sn();
        let d = uv - vec2(0.5, 0.5);
        self.centre() + vec2(d.x * cs + d.y * sn, -d.x * sn + d.y * cs) * self.side()
    }

    /// The picture's corners: top-left, top-right, bottom-right, bottom-left.
    pub fn corners(&self) -> [Pos2; 4] {
        [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0)].map(|uv| self.point_at(uv))
    }

    /// The knob that turns it: out from the middle of its top edge.
    pub fn knob(&self) -> Pos2 {
        let top = self.point_at(vec2(0.5, 0.0));
        let out = (top - self.centre()).normalized();
        top + out * 34.0
    }

    /// The offset the shader subtracts, in repeats, to put the picture's middle at `at`.
    pub fn offset(&self) -> [f32; 2] {
        let (cs, sn) = self.cs_sn();
        let c = (self.centre() - self.rect.min) / self.side();
        [c.x * cs - c.y * sn - 0.5, c.x * sn + c.y * cs - 0.5]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    /// The shader's reading, on physical pixels from the view's corner: see `ink_one`.
    fn shader_at(s: &Stencil, ppp: f32, p: Pos2) -> Vec2 {
        let a = s.turn.to_radians();
        let tile = SIDE * ppp * s.scale;
        let v = (p - s.rect.min) * ppp / tile;
        let off = s.offset();
        vec2(v.x * a.cos() - v.y * a.sin() - off[0], v.x * a.sin() + v.y * a.cos() - off[1])
    }

    #[test]
    fn what_is_drawn_is_what_paints() {
        for (rect, at, scale, turn, ppp) in [
            (Rect::from_min_size(pos2(90.0, 60.0), vec2(1200.0, 800.0)), [0.5, 0.5], 1.0, 0.0, 1.0),
            (Rect::from_min_size(pos2(90.0, 60.0), vec2(1200.0, 800.0)), [0.3, 0.7], 0.6, 37.0, 1.0),
            (Rect::from_min_size(pos2(0.0, 40.0), vec2(900.0, 600.0)), [0.8, 0.2], 2.5, -120.0, 1.5),
        ] {
            let s = Stencil { rect, at, scale, turn };
            for p in [pos2(100.0, 100.0), pos2(500.0, 321.0), pos2(1000.0, 700.0), s.centre()] {
                let drawn = s.uv_at(p);
                let paints = shader_at(&s, ppp, p);
                assert!((drawn - paints).length() < 1e-3, "{p:?}: drawn {drawn:?}, paints {paints:?}");
            }
            assert!((s.uv_at(s.centre()) - vec2(0.5, 0.5)).length() < 1e-4, "the middle is the picture's middle");
        }
    }

    #[test]
    fn corners_are_where_the_picture_ends() {
        let s = Stencil { rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0)), at: [0.5, 0.5], scale: 0.5, turn: 90.0 };
        let c = s.corners();
        for (p, uv) in c.iter().zip([vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0)]) {
            assert!((s.uv_at(*p) - uv).length() < 1e-4);
        }
        // Turned a quarter, the picture's top is no longer on top, and its side is still 256.
        assert!((c[0].distance(c[1]) - 256.0).abs() < 1e-2);
        assert!((s.centre() - pos2(500.0, 400.0)).length() < 1e-3);
        assert!((s.knob().distance(s.point_at(vec2(0.5, 0.0))) - 34.0).abs() < 1e-3);
    }
}
