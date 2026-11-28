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
/// Built-in decals are drawn at this size across their longer side when they're placed, so
/// they stay sharp on a 2K or 4K texture (the picker's small pictures use [`PREVIEW`]).
const BUILT_IN: u32 = 1024;
/// And at this size for the small pictures in the picker.
const PREVIEW: u32 = 128;
/// How close to a corner or the turn knob a press grabs it, in points.
const GRAB: f32 = 14.0;
/// How far the turn knob sits beyond the top edge, in points.
const KNOB: f32 = 26.0;

/// Pictures that come with Umber, for game props and creatures.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Rivet,
    Bolt,
    Screw,
    BulletHole,
    FlatScrew,
    Vent,
    Grille,
    Panel,
    Weld,
    Rust,
    Hazard,
    Gear,
    Hinge,
    Flange,
    Gauge,
    TreadPlate,
    Circuit,
    Socket,
    Light,
    Voltage,
    Cable,
    Leaf,
    Moss,
    Pebble,
    Lichen,
    Puddle,
    Scales,
    Blood,
    Slime,
    Claws,
    Veins,
    Crystals,
    Gem,
    Frost,
    CrackedGlass,
    Geode,
}

/// The headings the picker sorts built-ins under.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Hardware,
    Wear,
    Mechanical,
    Electrical,
    Nature,
    Organic,
    Crystal,
}

impl Group {
    pub const ALL: [Group; 7] = [Group::Hardware, Group::Wear, Group::Mechanical, Group::Electrical, Group::Nature, Group::Organic, Group::Crystal];

    pub fn name(self) -> &'static str {
        match self {
            Group::Hardware => "Hardware",
            Group::Wear => "Wear and damage",
            Group::Mechanical => "Mechanical",
            Group::Electrical => "Electrical",
            Group::Nature => "Nature",
            Group::Organic => "Organic",
            Group::Crystal => "Crystal and glass",
        }
    }
}

impl Kind {
    pub const ALL: [Kind; 36] = [
        Kind::Rivet,
        Kind::Bolt,
        Kind::Screw,
        Kind::FlatScrew,
        Kind::Vent,
        Kind::Grille,
        Kind::Panel,
        Kind::Hazard,
        Kind::BulletHole,
        Kind::Weld,
        Kind::Rust,
        Kind::Claws,
        Kind::Gear,
        Kind::Hinge,
        Kind::Flange,
        Kind::Gauge,
        Kind::TreadPlate,
        Kind::Circuit,
        Kind::Socket,
        Kind::Light,
        Kind::Voltage,
        Kind::Cable,
        Kind::Leaf,
        Kind::Moss,
        Kind::Pebble,
        Kind::Lichen,
        Kind::Puddle,
        Kind::Scales,
        Kind::Blood,
        Kind::Slime,
        Kind::Veins,
        Kind::Crystals,
        Kind::Gem,
        Kind::Frost,
        Kind::CrackedGlass,
        Kind::Geode,
    ];

    pub fn group(self) -> Group {
        match self {
            Kind::Rivet | Kind::Bolt | Kind::Screw | Kind::FlatScrew | Kind::Vent | Kind::Grille | Kind::Panel | Kind::Hazard => Group::Hardware,
            Kind::BulletHole | Kind::Weld | Kind::Rust | Kind::Claws => Group::Wear,
            Kind::Gear | Kind::Hinge | Kind::Flange | Kind::Gauge | Kind::TreadPlate => Group::Mechanical,
            Kind::Circuit | Kind::Socket | Kind::Light | Kind::Voltage | Kind::Cable => Group::Electrical,
            Kind::Leaf | Kind::Moss | Kind::Pebble | Kind::Lichen | Kind::Puddle => Group::Nature,
            Kind::Scales | Kind::Blood | Kind::Slime | Kind::Veins => Group::Organic,
            Kind::Crystals | Kind::Gem | Kind::Frost | Kind::CrackedGlass | Kind::Geode => Group::Crystal,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Rivet => "Rivet",
            Kind::Bolt => "Bolt",
            Kind::Screw => "Screw",
            Kind::BulletHole => "Bullet hole",
            Kind::FlatScrew => "Slotted screw",
            Kind::Vent => "Vent",
            Kind::Grille => "Grille",
            Kind::Panel => "Access panel",
            Kind::Weld => "Weld",
            Kind::Rust => "Rust",
            Kind::Hazard => "Hazard stripes",
            Kind::Gear => "Gear",
            Kind::Hinge => "Hinge",
            Kind::Flange => "Pipe flange",
            Kind::Gauge => "Pressure gauge",
            Kind::TreadPlate => "Tread plate",
            Kind::Circuit => "Circuit",
            Kind::Socket => "Power socket",
            Kind::Light => "Indicator light",
            Kind::Voltage => "High voltage sign",
            Kind::Cable => "Cable",
            Kind::Leaf => "Leaf",
            Kind::Moss => "Moss",
            Kind::Pebble => "Pebble",
            Kind::Lichen => "Lichen",
            Kind::Puddle => "Puddle",
            Kind::Scales => "Scales",
            Kind::Blood => "Blood splatter",
            Kind::Slime => "Slime",
            Kind::Claws => "Claw marks",
            Kind::Veins => "Veins",
            Kind::Crystals => "Crystal cluster",
            Kind::Gem => "Cut gem",
            Kind::Frost => "Frost",
            Kind::CrackedGlass => "Cracked glass",
            Kind::Geode => "Geode",
        }
    }

    /// Width over height.
    pub fn aspect(self) -> f32 {
        match self {
            Kind::Vent => 2.0,
            Kind::Weld => 4.0,
            Kind::Hazard => 3.0,
            Kind::Hinge => 2.0,
            Kind::Cable => 4.0,
            _ => 1.0,
        }
    }
}

/// Where a decal's picture comes from. Saved with the brush settings.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Source {
    BuiltIn(Kind),
    File(PathBuf),
    /// What was last copied or cut from a layer; the number tells one copy from the next.
    Pasted(u32),
    /// Words or numbers, in a style, a colour (sRGB) and a font. Emoji keep their own colours.
    Text {
        text: String,
        style: TextStyle,
        colour: [u8; 3],
        #[serde(default)]
        font: crate::fonts::Font,
    },
}

impl Source {
    /// The font file lettering is set in, if it's set in one.
    pub fn font_path(&self) -> Option<&std::path::Path> {
        match self {
            Source::Text { font: crate::fonts::Font::File(p), .. } => Some(p),
            _ => None,
        }
    }
}

/// How lettering is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum TextStyle {
    /// Bold, every hole bridged to the outside, as a sprayed stencil leaves it.
    Stencil,
    Plain,
    /// Seven-segment, like a display or a painted serial plate.
    Digital,
}

impl TextStyle {
    pub const ALL: [TextStyle; 3] = [TextStyle::Stencil, TextStyle::Plain, TextStyle::Digital];

    pub fn name(self) -> &'static str {
        match self {
            TextStyle::Stencil => "Stencil",
            TextStyle::Plain => "Plain",
            TextStyle::Digital => "Digital",
        }
    }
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
            Source::Pasted(_) => "Pasted piece".to_owned(),
            Source::Text { text, .. } => format!("“{text}”"),
        }
    }
}

/// The picture and its surface. A file brings the rest of its texture set, as the brush
/// texture does.
pub fn pixels(source: &Source) -> anyhow::Result<Pixels> {
    match source {
        Source::BuiltIn(k) => Ok(built_in(*k, BUILT_IN)),
        // Decals are painted through a 1024 px view, so a 4K set only costs time.
        Source::File(p) => crate::brush_texture::load_file_within(p, Some(2048)),
        Source::Text { text, style, colour, font } => text_pixels(text, *style, *colour, font),
        Source::Pasted(n) => {
            let clip = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
            match &*clip {
                Some((k, px)) if k == n => Ok(px.clone()),
                _ => Err(anyhow::anyhow!("it was copied in an earlier session")),
            }
        }
    }
}

/// The picture for a small preview: a built-in drawn small (and quickly), anything else as it is.
pub fn preview_pixels(source: &Source) -> anyhow::Result<Pixels> {
    match source {
        Source::BuiltIn(k) => Ok(built_in(*k, PREVIEW)),
        other => pixels(other),
    }
}

/// What Copy or Cut took last, and its number.
static CLIPBOARD: std::sync::Mutex<Option<(u32, Pixels)>> = std::sync::Mutex::new(None);

/// Keep `px` as the piece to paste, and return the source that places it.
pub fn copy(px: Pixels) -> Source {
    let mut clip = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    let n = clip.as_ref().map_or(1, |(k, _)| k + 1);
    *clip = Some((n, px));
    Source::Pasted(n)
}


/// A small picture for the picker and the pointer, the whole decal fitted in a square, still
/// see-through where it is.
pub fn thumbnail(img: &Image, size: u32) -> egui::ColorImage {
    // Shrunk premultiplied, so the colour of see-through texels doesn't bleed in.
    let pre: Vec<f32> = img
        .rgba
        .chunks_exact(4)
        .flat_map(|p| {
            let a = p[3] as f32 / 255.0;
            [p[0] as f32 / 255.0 * a, p[1] as f32 / 255.0 * a, p[2] as f32 / 255.0 * a, a]
        })
        .collect();
    let src = image::Rgba32FImage::from_raw(img.width, img.height, pre).expect("sized to match");
    let scale = size as f32 / img.width.max(img.height) as f32;
    let (w, h) = (((img.width as f32 * scale).round() as u32).max(1), ((img.height as f32 * scale).round() as u32).max(1));
    let small = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
    let (ox, oy) = ((size - w.min(size)) / 2, (size - h.min(size)) / 2);
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..size {
        for x in 0..size {
            if x >= ox && y >= oy && x - ox < w && y - oy < h {
                let [r, g, b, a] = small.get_pixel(x - ox, y - oy).0;
                // Thin lines (cracks, drips, rust flecks) thin out when shrunk: lift what's left.
                let shown = 1.0 - (1.0 - a.clamp(0.0, 1.0)).powi(3);
                let k = if a > 1e-4 { 1.0 / a } else { 0.0 };
                rgba.extend_from_slice(&[byte(r * k), byte(g * k), byte(b * k), byte(shown)]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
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
    let texel = DRAWING.with(|r| r.get());
    (0.5 - d / texel).clamp(0.0, 1.0)
}

/// Distance outside a hexagon with corners on the x axis, `apothem` from centre to each flat side.
fn hexagon(p: Vec2, apothem: f32) -> f32 {
    let d = [0.0f32, 60.0, 120.0].iter().map(|a| p.dot(Vec2::from_angle((a + 30.0f32).to_radians())).abs()).fold(0.0, f32::max);
    d - apothem
}

/// Distance outside a rectangle centred on the origin, `half` across, its corners rounded by `round`.
fn rounded_rect(p: Vec2, half: Vec2, round: f32) -> f32 {
    let q = p.abs() - half + Vec2::splat(round);
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - round
}

/// Noise over the picture, `cells` across its height.
fn grime(p: Vec2, cells: i32, octaves: u32, seed: u32) -> f32 {
    crate::brush_texture::fbm(p.x * 0.125 + 0.5, p.y * 0.125 + 0.5, cells * 4, octaves, seed)
}

/// One texel at `p`, which runs -1..1 down the picture and -aspect..aspect across it.
fn texel(kind: Kind, p: Vec2) -> Texel {
    let r = p.length();
    let a = kind.aspect();
    let steel = |shade: f32| [shade, shade, shade + 0.02];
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
        Kind::FlatScrew => {
            // A steel dome with one slot across it.
            let rad = 0.9;
            let dome = (1.0 - (r / rad).powi(2)).max(0.0).sqrt();
            let cut = p.y.abs() < 0.09 && p.x.abs() < 0.64;
            let height = if cut { 0.5 } else { 0.5 + 0.3 * dome };
            let colour = if cut { steel(0.2) } else { steel(0.6) };
            Texel { alpha: edge(r - rad), colour, height, rough: 0.35, metal: 1.0 }
        }
        Kind::Vent => {
            // A plate with louvred slots and a screw in each corner.
            let plate = rounded_rect(p, Vec2::new(a - 0.06, 0.92), 0.16);
            let mut t = Texel { alpha: edge(plate), colour: steel(0.4), height: 0.57, rough: 0.5, metal: 1.0 };
            let slots = rounded_rect(Vec2::new(p.x, 0.0), Vec2::new(a - 0.42, 1.0), 0.0) < 0.0;
            let row = (p.y + 0.6) / 0.3;
            let (k, f) = (row.round(), (row - row.round()) * 0.3);
            if slots && (0.0..=4.0).contains(&k) {
                if f.abs() < 0.07 {
                    t.colour = steel(0.05);
                    t.height = 0.15;
                    t.rough = 0.9;
                } else if (-0.13..-0.07).contains(&f) {
                    // The louvre's lip, angled out over the slot below it.
                    t.height = 0.6 + 0.12 * (-0.07 - f) / 0.06;
                    t.colour = steel(0.48);
                }
            }
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let d = (p - Vec2::new(sx * (a - 0.22), sy * 0.72)).length();
                if d < 0.08 {
                    t.colour = steel(0.6);
                    t.height = 0.62 + 0.06 * (1.0 - d / 0.08);
                }
            }
            t
        }
        Kind::Grille => {
            // A round plate punched with rows of holes, inside a raised rim.
            let rad = 0.92;
            let mut t = Texel { alpha: edge(r - rad), colour: steel(0.38), height: 0.55, rough: 0.5, metal: 1.0 };
            if r > 0.8 {
                t.height = 0.6;
                t.colour = steel(0.45);
            } else {
                let pitch = 0.17;
                let row = (p.y / (pitch * 0.866)).round();
                let shift = if row as i32 % 2 == 0 { 0.0 } else { pitch * 0.5 };
                let col = ((p.x - shift) / pitch).round();
                let c = Vec2::new(col * pitch + shift, row * pitch * 0.866);
                if (p - c).length() < 0.06 && c.length() < 0.72 {
                    t.colour = steel(0.04);
                    t.height = 0.1;
                    t.rough = 0.9;
                }
            }
            t
        }
        Kind::Panel => {
            // Only the seam round a hatch, its screws and a finger notch: the panel itself is
            // whatever the surface already is.
            let seam = rounded_rect(p, Vec2::splat(0.82), 0.1).abs() - 0.025;
            let notch = rounded_rect(p - Vec2::new(0.0, 0.66), Vec2::new(0.16, 0.045), 0.045);
            let mut t = Texel { alpha: edge(seam).max(edge(notch)), colour: steel(0.06), height: 0.3, rough: 0.9, metal: 0.0 };
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let d = (p - Vec2::new(sx, sy) * 0.66).length();
                if d < 0.08 {
                    let dome = (1.0 - (d / 0.08).powi(2)).sqrt();
                    t = Texel { alpha: edge(d - 0.07).max(t.alpha), colour: steel(0.55), height: 0.5 + 0.12 * dome, rough: 0.35, metal: 1.0 };
                }
            }
            t
        }
        Kind::Weld => {
            // A bead of overlapping ripples, with heat colour fading out either side.
            let ends = 1.0 - smoothstep(a - 0.5, a - 0.08, p.x.abs());
            let w = 0.5 * ends.sqrt();
            let across = p.y / w.max(1e-3);
            if across.abs() < 1.0 && w > 0.02 {
                let crown = (1.0 - across * across).sqrt();
                let ripple = ((p.x - 0.55 * across * across) / 0.22).rem_euclid(1.0);
                let height = 0.5 + 0.34 * crown * (0.82 + 0.18 * ripple);
                Texel { alpha: edge((across.abs() - 1.0) * w), colour: steel(0.32 + 0.14 * ripple), height, rough: 0.55, metal: 1.0 }
            } else {
                let heat = (1.0 - (p.y.abs() - w) / 0.45).clamp(0.0, 1.0) * ends;
                Texel { alpha: heat * heat * 0.7, colour: [0.28, 0.22, 0.26], height: 0.5, rough: 0.45, metal: 1.0 }
            }
        }
        Kind::Rust => {
            // A ragged patch, orange where it's fresh and dark where it's deep, slightly pitted.
            let edge_at = 0.7 + 0.45 * (grime(p, 3, 3, 21) - 0.5);
            let patch = 1.0 - smoothstep(edge_at - 0.25, edge_at, r);
            let flake = smoothstep(0.3, 0.55, grime(p, 6, 4, 23));
            let tone = grime(p, 12, 3, 25);
            let colour = [0.3 + 0.32 * tone, 0.13 + 0.14 * tone, 0.06 + 0.04 * tone];
            Texel { alpha: patch * flake, colour, height: 0.47 - 0.05 * grime(p, 24, 2, 27), rough: 0.92, metal: 0.0 }
        }
        Kind::Hazard => {
            // Yellow and black stripes on the slant, worn a little.
            let band = rounded_rect(p, Vec2::new(a - 0.06, 0.88), 0.08);
            let stripe = ((p.x + p.y) / 0.9).rem_euclid(1.0) < 0.5;
            let colour = if stripe { [0.93, 0.72, 0.08] } else { [0.06, 0.06, 0.06] };
            let wear = smoothstep(0.22, 0.32, grime(p, 8, 4, 31));
            Texel { alpha: edge(band) * wear, colour, height: 0.51, rough: 0.6, metal: 0.0 }
        }
        Kind::Gear => {
            // Twelve teeth round a body with lightening holes and a raised hub.
            let teeth = 12.0;
            let k = (p.y.atan2(p.x) / std::f32::consts::TAU * teeth).rem_euclid(1.0);
            let outer = 0.74 + 0.18 * (1.0 - smoothstep(0.17, 0.27, (k - 0.5).abs()));
            let mut alpha = edge(r - outer) * edge(0.15 - r);
            for i in 0..5 {
                let c = Vec2::from_angle(i as f32 / 5.0 * std::f32::consts::TAU - 1.57) * 0.45;
                alpha *= edge(0.13 - (p - c).length());
            }
            let hub = r < 0.3;
            let wear = grime(p, 10, 3, 41);
            let colour = steel(if hub { 0.58 } else { 0.46 } + 0.08 * wear);
            let height = if hub { 0.68 } else if r > 0.72 { 0.6 } else { 0.62 };
            Texel { alpha, colour, height, rough: 0.38 + 0.2 * wear, metal: 1.0 }
        }
        Kind::Hinge => {
            // Two leaves either side of a knuckle, each held by two screws.
            let leaf = rounded_rect(p, Vec2::new(a - 0.08, 0.78), 0.1);
            let knuckle = p.x.abs() < 0.17 && p.y.abs() < 0.92;
            let mut t = Texel { alpha: edge(leaf), colour: steel(0.46), height: 0.56, rough: 0.45, metal: 1.0 };
            if knuckle {
                let across = (p.x / 0.17).clamp(-1.0, 1.0);
                let round = (1.0 - across * across).sqrt();
                let seg = ((p.y + 0.92) / 1.84 * 5.0).rem_euclid(1.0);
                let gap = !(0.03..=0.97).contains(&seg);
                t = Texel {
                    alpha: edge(p.y.abs() - 0.92),
                    colour: steel(if gap { 0.12 } else { 0.38 + 0.3 * round * (1.0 - 0.5 * (across + 0.3).abs()) }),
                    height: if gap { 0.55 } else { 0.56 + 0.3 * round },
                    rough: 0.35,
                    metal: 1.0,
                };
            }
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let d = p - Vec2::new(sx * (a * 0.55), sy * 0.42);
                if d.length() < 0.13 {
                    let cut = d.y.abs() < 0.025 || d.x.abs() < 0.025;
                    t.colour = steel(if cut { 0.15 } else { 0.62 });
                    t.height = if cut { 0.56 } else { 0.56 + 0.08 * dome(d.length(), 0.13) };
                }
            }
            t
        }
        Kind::Flange => {
            // A ring of eight bolts round the open end of a pipe.
            let mut t = Texel { alpha: edge(r - 0.92), colour: steel(0.4 + 0.08 * grime(p, 8, 3, 51)), height: 0.6, rough: 0.55, metal: 1.0 };
            if r < 0.5 {
                let depth = 1.0 - r / 0.5;
                t.colour = steel(0.05 + 0.1 * (1.0 - depth));
                t.height = 0.15 + 0.3 * (1.0 - depth);
                t.rough = 0.9;
            } else if r < 0.58 {
                t.colour = steel(0.5);
                t.height = 0.68;
            }
            for i in 0..8 {
                let c = Vec2::from_angle(i as f32 / 8.0 * std::f32::consts::TAU + 0.39) * 0.75;
                let d = p - c;
                if hexagon(d, 0.075) < 0.0 {
                    t.colour = steel(0.55 + 0.1 * (1.0 - d.length() / 0.09));
                    t.height = 0.74;
                    t.rough = 0.4;
                } else if d.length() < 0.11 {
                    t.colour = steel(0.5);
                    t.height = 0.65;
                }
            }
            t
        }
        Kind::Gauge => {
            // A chrome bezel round a glass-covered dial, its needle well into the red.
            if r > 0.78 {
                let k = (r - 0.78) / 0.14;
                return Texel { alpha: edge(r - 0.92), colour: steel(0.55 + 0.3 * (1.0 - (k - 0.4).abs())), height: 0.58 + 0.12 * (1.0 - (2.0 * k - 1.0).powi(2)), rough: 0.18, metal: 1.0 };
            }
            let mut colour = [0.88, 0.86, 0.8];
            // The scale sweeps 270 degrees, from bottom left round to bottom right.
            let ang = p.x.atan2(-p.y);
            let sweep = (ang + 2.356) / 4.712;
            if (0.0..=1.0).contains(&sweep) {
                let tick = (sweep * 10.0 - (sweep * 10.0).round()).abs() * 0.1 * 4.712 * r;
                let minor = (sweep * 50.0 - (sweep * 50.0).round()).abs() * 0.02 * 4.712 * r;
                if (0.55..0.7).contains(&r) && tick < 0.012 || (0.62..0.7).contains(&r) && minor < 0.006 {
                    colour = [0.08, 0.08, 0.08];
                }
                if sweep > 0.78 && (0.66..0.72).contains(&r) {
                    colour = [0.75, 0.08, 0.05];
                }
            }
            let needle_tip = Vec2::from_angle(-0.62) * 0.62;
            let (d, along) = segment(p, Vec2::ZERO - needle_tip * 0.18, needle_tip);
            if d < 0.03 * (1.0 - along * 0.8) {
                colour = [0.7, 0.06, 0.04];
            }
            if r < 0.07 {
                colour = [0.1, 0.1, 0.1];
            }
            // The glass catches the light top left.
            let glint = smoothstep(0.25, 0.0, (p - Vec2::new(-0.32, -0.38)).length()) * 0.35;
            Texel { alpha: 1.0, colour: mix3(colour, [1.0, 1.0, 1.0], glint), height: 0.56, rough: 0.08, metal: 0.0 }
        }
        Kind::TreadPlate => {
            // Raised lozenges, turned alternately, on a steel plate.
            let mut t = Texel { alpha: edge(rounded_rect(p, Vec2::splat(0.92), 0.06)), colour: steel(0.5 + 0.08 * grime(p, 6, 3, 61)), height: 0.55, rough: 0.4, metal: 1.0 };
            let pitch = 0.3;
            let (ix, iy) = ((p.x / pitch).floor(), (p.y / pitch).floor());
            let c = Vec2::new((ix + 0.5) * pitch, (iy + 0.5) * pitch);
            let turn = if (ix + iy) as i32 % 2 == 0 { 0.785 } else { -0.785 };
            let q = Vec2::from_angle(-turn).rotate(p - c);
            let e = (q.x / 0.12).powi(2) + (q.y / 0.035).powi(2);
            if e < 1.0 {
                t.height = 0.55 + 0.12 * (1.0 - e).sqrt();
                t.colour = steel(0.62 - 0.1 * q.y / 0.035);
            }
            t
        }
        Kind::Circuit => {
            // A chip with copper traces running out from its pins to round pads.
            let chip = rounded_rect(p, Vec2::new(0.3, 0.2), 0.02);
            if chip < 0.0 {
                let dot = (p - Vec2::new(-0.22, -0.12)).length() < 0.03;
                return Texel { alpha: 1.0, colour: if dot { [0.25, 0.25, 0.26] } else { [0.07, 0.07, 0.08] }, height: 0.66, rough: 0.5, metal: 0.0 };
            }
            let copper = [0.78, 0.48, 0.22];
            let mut alpha: f32 = 0.0;
            let mut colour = copper;
            let mut height = 0.53;
            let mut metal = 1.0;
            for i in 0..5 {
                let x = -0.24 + 0.12 * i as f32;
                for side in [-1.0f32, 1.0] {
                    // Pin, then straight out, a 45 degree jog, and on to a pad.
                    let spread = (i as f32 - 2.0) * 0.12;
                    let a1 = Vec2::new(x, 0.2 * side);
                    let a2 = Vec2::new(x, 0.42 * side);
                    let a3 = Vec2::new(x + spread, (0.42 + spread.abs()) * side);
                    let a4 = Vec2::new(x + spread, 0.8 * side);
                    let d = segment(p, a1, a2).0.min(segment(p, a2, a3).0).min(segment(p, a3, a4).0);
                    alpha = alpha.max(edge(d - 0.022));
                    let pad = (p - a4).length();
                    if pad < 0.065 {
                        alpha = 1.0;
                        colour = if pad < 0.025 { [0.05, 0.05, 0.05] } else { [0.78, 0.78, 0.75] };
                        height = if pad < 0.025 { 0.4 } else { 0.55 };
                    }
                    if (p - Vec2::new(x, 0.23 * side)).abs().cmplt(Vec2::new(0.025, 0.035)).all() {
                        alpha = 1.0;
                        colour = [0.8, 0.8, 0.78];
                        height = 0.58;
                    }
                }
            }
            for side in [-1.0f32, 1.0] {
                for k in 0..3 {
                    let y = -0.1 + 0.1 * k as f32;
                    let d = segment(p, Vec2::new(0.3 * side, y), Vec2::new(0.62 * side, y)).0.min(segment(p, Vec2::new(0.62 * side, y), Vec2::new((0.75 + 0.1 * k as f32) * side, y + 0.25 * (k as f32 - 1.0))).0);
                    alpha = alpha.max(edge(d - 0.02));
                }
            }
            if alpha <= 0.0 {
                metal = 0.0;
            }
            Texel { alpha, colour, height, rough: 0.35, metal }
        }
        Kind::Socket => {
            // A plastic wall plate with two slots and an earth hole, screwed top and bottom.
            let plate = rounded_rect(p, Vec2::new(0.62, 0.9), 0.14);
            let mut t = Texel { alpha: edge(plate), colour: [0.86, 0.84, 0.79], height: 0.6, rough: 0.4, metal: 0.0 };
            if (p - Vec2::new(0.0, 0.05)).length() < 0.42 {
                t.colour = [0.8, 0.78, 0.73];
                t.height = 0.57;
            }
            let slot = |cx: f32| (p.x - cx).abs() < 0.035 && (p.y + 0.02).abs() < 0.13;
            let earth = (p - Vec2::new(0.0, 0.24)).length() < 0.06 && p.y > 0.2;
            if slot(-0.16) || slot(0.16) || earth {
                t.colour = [0.05, 0.05, 0.05];
                t.height = 0.2;
            }
            for sy in [-0.72f32, 0.72] {
                let d = p - Vec2::new(0.0, sy);
                if d.length() < 0.07 {
                    t.colour = if d.y.abs() < 0.015 { steel(0.2) } else { steel(0.65) };
                    t.height = 0.62;
                    t.metal = 1.0;
                }
            }
            t
        }
        Kind::Light => {
            // A green lens in a chrome bezel, brightest in the middle.
            if r > 0.62 {
                let k = (r - 0.62) / 0.3;
                return Texel { alpha: edge(r - 0.92), colour: steel(0.5 + 0.35 * (1.0 - (k - 0.35).abs())), height: 0.6 + 0.08 * (1.0 - (2.0 * k - 1.0).powi(2)), rough: 0.2, metal: 1.0 };
            }
            let glow = 1.0 - r / 0.62;
            let hot = smoothstep(0.18, 0.0, (p - Vec2::new(-0.18, -0.2)).length());
            let colour = mix3(mix3([0.08, 0.45, 0.12], [0.45, 1.0, 0.5], glow), [1.0, 1.0, 1.0], hot * 0.8);
            Texel { alpha: 1.0, colour, height: 0.55 + 0.22 * dome(r, 0.62), rough: 0.06, metal: 0.0 }
        }
        Kind::Voltage => {
            // A yellow warning triangle with a black border and a lightning bolt.
            let q = p - Vec2::new(0.0, 0.16);
            let outer = regular(q, 3, 0.42);
            let border = regular(q, 3, 0.32);
            let bolt = [
                Vec2::new(0.07, -0.42),
                Vec2::new(-0.13, 0.05),
                Vec2::new(0.0, 0.05),
                Vec2::new(-0.08, 0.42),
                Vec2::new(0.15, -0.07),
                Vec2::new(0.02, -0.07),
                Vec2::new(0.15, -0.42),
            ];
            let inside_bolt = polygon((p - Vec2::new(0.0, 0.2)) / 0.85, &bolt) * 0.85;
            let black = 1.0 - edge(border).min(edge(-inside_bolt));
            let colour = mix3([0.96, 0.78, 0.08], [0.05, 0.05, 0.05], black);
            let wear = smoothstep(0.2, 0.3, grime(p, 8, 4, 71));
            Texel { alpha: edge(outer) * wear, colour, height: 0.51, rough: 0.5, metal: 0.0 }
        }
        Kind::Cable => {
            // A rubber cable snaking along, seamless end to end so copies join up.
            let centre = 0.32 * (p.x * std::f32::consts::FRAC_PI_2).sin();
            let half = 0.26;
            let across = (p.y - centre) / half;
            let round = (1.0 - across * across).max(0.0).sqrt();
            let sheen = smoothstep(0.35, 0.0, (across + 0.45).abs());
            Texel { alpha: edge((across.abs() - 1.0) * half), colour: mix3([0.06, 0.06, 0.07], [0.4, 0.4, 0.42], sheen), height: 0.5 + 0.38 * round, rough: 0.5, metal: 0.0 }
        }
        Kind::Leaf => {
            // A leaf lying on the slant, with a paler midrib and veins, and a little curl.
            let q = Vec2::from_angle(0.6).rotate(p);
            let (start, end) = (-0.85, 0.9);
            let t = (q.x - start) / (end - start);
            let stalk = q.y.abs() < 0.02 && q.x < start && q.x > -1.0;
            if !(0.0..=1.0).contains(&t) {
                return Texel { alpha: if stalk { 1.0 } else { 0.0 }, colour: [0.3, 0.32, 0.1], height: 0.53, rough: 0.6, metal: 0.0 };
            }
            let half = 0.42 * t.powf(0.6) * (1.0 - t) / 0.347;
            let across = q.y.abs() / half.max(1e-3);
            let midrib = q.y.abs() < 0.02;
            let vein = (q.x - q.y.abs() * 1.1) * 6.0;
            let veins = (vein - vein.round()).abs() < 0.06 && across < 0.85;
            let tone = grime(p, 6, 3, 81);
            let mut colour = mix3([0.18, 0.36, 0.08], [0.42, 0.5, 0.12], tone);
            if midrib || veins {
                colour = mix3(colour, [0.62, 0.66, 0.3], 0.5);
            }
            let curl = 0.06 * (1.0 - across * across).max(0.0);
            Texel { alpha: edge((across - 1.0) * half), colour, height: 0.52 + curl + if midrib { 0.02 } else { 0.0 }, rough: 0.55, metal: 0.0 }
        }
        Kind::Moss => {
            // A soft, lumpy patch: deep green in the hollows, yellow-green on the tufts.
            let edge_at = 0.68 + 0.4 * (grime(p, 3, 3, 91) - 0.5);
            let patch = 1.0 - smoothstep(edge_at - 0.2, edge_at + 0.05, r);
            let tuft = grime(p, 20, 3, 93);
            let fuzz = smoothstep(0.3, 0.6, grime(p, 48, 2, 95));
            let alpha = patch * smoothstep(0.25, 0.5, tuft * 0.6 + fuzz * 0.4 + patch * 0.3);
            let colour = mix3([0.08, 0.16, 0.04], [0.42, 0.52, 0.12], tuft * 0.7 + fuzz * 0.3);
            Texel { alpha, colour, height: 0.5 + 0.18 * patch * tuft, rough: 0.97, metal: 0.0 }
        }
        Kind::Pebble => {
            // A smooth, slightly flattened stone, speckled.
            let q = Vec2::new(p.x / 0.88, p.y / 0.66);
            let wobble = 1.0 + 0.08 * (grime(p, 3, 2, 101) - 0.5);
            let rq = q.length() / wobble;
            let speck = hash((p.x * 90.0) as i32, (p.y * 90.0) as i32, 103);
            let tone = grime(p, 5, 3, 105);
            let mut colour = mix3([0.36, 0.34, 0.31], [0.56, 0.53, 0.48], tone);
            if speck > 0.93 {
                colour = shade3(colour, 0.55);
            } else if speck < 0.04 {
                colour = mix3(colour, [0.85, 0.83, 0.78], 0.6);
            }
            let top = dome(rq, 1.0);
            colour = shade3(colour, 0.75 + 0.35 * top);
            Texel { alpha: edge((rq - 1.0) * 0.66), colour, height: 0.5 + 0.42 * top, rough: 0.6, metal: 0.0 }
        }
        Kind::Lichen => {
            // Crusty rosettes, pale at their growing rims and duller inside.
            let mut best: f32 = 0.0;
            let mut rim: f32 = 0.0;
            for i in 0..6 {
                let c = Vec2::new(hash(i, 0, 111) * 1.1 - 0.55, hash(i, 1, 111) * 1.1 - 0.55);
                let rad = 0.2 + 0.22 * hash(i, 2, 111);
                let d = p - c;
                let lobes = 1.0 + 0.12 * (d.y.atan2(d.x) * (5.0 + i as f32)).sin() + 0.1 * (grime(p, 10, 2, 113) - 0.5);
                let k = d.length() / (rad * lobes);
                if k < 1.0 {
                    best = best.max(edge((k - 1.0) * rad));
                    rim = rim.max(smoothstep(0.7, 0.95, k));
                }
            }
            let colour = mix3([0.5, 0.54, 0.36], [0.78, 0.8, 0.55], rim);
            let crust = grime(p, 30, 2, 117);
            Texel { alpha: best * smoothstep(0.2, 0.4, crust + 0.2), colour: shade3(colour, 0.85 + 0.25 * crust), height: 0.52 + 0.04 * rim, rough: 0.92, metal: 0.0 }
        }
        Kind::Puddle => {
            // Standing water: dark, mirror smooth, a touch below the ground, wet round its edge.
            let edge_at = 0.7 + 0.45 * (grime(p, 3, 3, 121) - 0.5);
            let water = 1.0 - smoothstep(edge_at - 0.04, edge_at, r);
            let damp = 1.0 - smoothstep(edge_at, edge_at + 0.16, r);
            let alpha = (water * 0.8).max(damp * 0.4);
            let sky = smoothstep(0.5, -0.6, p.y) * water * 0.25;
            Texel { alpha, colour: mix3([0.13, 0.14, 0.15], [0.55, 0.6, 0.66], sky), height: 0.5 - 0.04 * water, rough: 0.04 + 0.5 * (1.0 - water), metal: 0.0 }
        }
        Kind::Scales => {
            // Overlapping scales in rows, each lower row lying over the one above, the patch
            // fraying at its edge.
            let q = p * 3.6;
            let mut found = None;
            for j in ((q.y.floor() as i32 - 1)..=(q.y.floor() as i32 + 1)).rev() {
                let off = if j.rem_euclid(2) == 0 { 0.0 } else { 0.5 };
                for i in [(q.x - off).round() as i32 - 1, (q.x - off).round() as i32, (q.x - off).round() as i32 + 1] {
                    let c = Vec2::new(i as f32 + off, j as f32);
                    let d = q - c;
                    if d.length() < 0.72 && d.y > -0.4 {
                        found = Some((d, hash(i, j, 131)));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            let patch = 1.0 - smoothstep(0.65, 0.95, r + 0.15 * (grime(p, 4, 2, 133) - 0.5));
            let Some((d, id)) = found else { return Texel { alpha: 0.0, colour: [0.0; 3], height: 0.5, rough: 0.5, metal: 0.0 } };
            let k = d.length() / 0.72;
            let colour = mix3([0.12, 0.3, 0.22], [0.3, 0.5, 0.3], 1.0 - k);
            let colour = mix3(colour, [0.42, 0.36, 0.14], id * 0.35);
            Texel { alpha: patch, colour: shade3(colour, 0.6 + 0.5 * (1.0 - k * k)), height: 0.5 + 0.22 * (1.0 - k * k) * (0.5 + 0.5 * (d.y + 0.4) / 1.1), rough: 0.35, metal: 0.0 }
        }
        Kind::Blood => {
            // A splash: a wet pool, droplets thrown out round it, and a few streaks.
            let mut wet = blob(p, 0.38, 0.14, 4, 141);
            for i in 0..18 {
                let ang = hash(i, 0, 143) * std::f32::consts::TAU;
                let dist = 0.45 + 0.45 * hash(i, 1, 143);
                let c = Vec2::from_angle(ang) * dist;
                let rad = 0.02 + 0.05 * hash(i, 2, 143) * (1.0 - dist * 0.6);
                wet = wet.max(edge((p - c).length() - rad));
                if i < 6 {
                    let (d, t) = segment(p, Vec2::from_angle(ang) * 0.3, c);
                    wet = wet.max(edge(d - 0.03 * (1.0 - t)));
                }
            }
            let thick = blob(p, 0.22, 0.1, 4, 145);
            let tone = grime(p, 6, 2, 147);
            Texel { alpha: wet, colour: mix3([0.45, 0.03, 0.03], [0.26, 0.01, 0.02], thick * 0.6 + tone * 0.4), height: 0.5 + 0.03 * thick, rough: 0.12, metal: 0.0 }
        }
        Kind::Slime => {
            // A glossy green blob at the top with drips running down from it.
            let mut body = blob(p - Vec2::new(0.0, -0.42), 0.42, 0.1, 3, 151);
            let mut thick = dome((p - Vec2::new(0.0, -0.42)).length(), 0.5);
            for i in 0..5 {
                let x = -0.36 + 0.18 * i as f32 + 0.06 * (hash(i, 0, 153) - 0.5);
                let len = 0.25 + 0.6 * hash(i, 1, 153);
                let w = 0.045 + 0.03 * hash(i, 2, 153);
                let (d, t) = segment(p, Vec2::new(x, -0.3), Vec2::new(x, -0.3 + len));
                body = body.max(edge(d - w * (1.0 - 0.3 * t)));
                let bulb = (p - Vec2::new(x, -0.3 + len)).length();
                body = body.max(edge(bulb - w * 1.5));
                thick = thick.max(dome(d, w).max(dome(bulb, w * 1.5)) * 0.6);
            }
            let glint = smoothstep(0.5, 0.9, thick) * smoothstep(0.1, -0.2, p.x + p.y * 0.3 + 0.1);
            let colour = mix3(mix3([0.18, 0.42, 0.06], [0.45, 0.82, 0.18], thick), [0.9, 1.0, 0.8], glint * 0.6);
            Texel { alpha: body * 0.92, colour, height: 0.5 + 0.2 * thick, rough: 0.05, metal: 0.0 }
        }
        Kind::Claws => {
            // Three curved gouges, deepest in the middle and torn at their edges.
            let mut t = Texel { alpha: 0.0, colour: [0.1, 0.07, 0.05], height: 0.5, rough: 0.85, metal: 0.0 };
            for k in 0..3 {
                let off = (k as f32 - 1.0) * 0.3;
                let a0 = Vec2::new(-0.55 + off, -0.75 + off * 0.3);
                let a1 = Vec2::new(0.55 + off, 0.75 + off * 0.3);
                let bend = Vec2::new(0.12, -0.12);
                // Two halves bowed out, so each mark curves.
                let mid = (a0 + a1) * 0.5 + bend;
                let (d1, t1) = segment(p, a0, mid);
                let (d2, t2) = segment(p, mid, a1);
                let (d, along) = if d1 < d2 { (d1, t1 * 0.5) } else { (d2, 0.5 + t2 * 0.5) };
                let w = 0.075 * (along * std::f32::consts::PI).sin().powf(0.6) * (1.0 - 0.2 * k as f32 * 0.5);
                let torn = w * (1.0 + 0.5 * (grime(p, 24, 2, 161 + k as u32) - 0.5));
                if d < torn {
                    let deep = 1.0 - (d / torn).powi(2);
                    t = Texel { alpha: 1.0, colour: mix3([0.32, 0.27, 0.22], [0.06, 0.04, 0.03], deep), height: 0.5 - 0.35 * deep, rough: 0.9, metal: 0.0 };
                } else if d < torn + 0.035 && t.alpha < 0.5 {
                    t = Texel { alpha: 0.7 * (1.0 - (d - torn) / 0.035), colour: [0.55, 0.5, 0.44], height: 0.55, rough: 0.8, metal: 0.0 };
                }
            }
            t
        }
        Kind::Veins => {
            // A raised network of branching veins, fading out towards the edge.
            let n = grime(p, 3, 4, 171);
            let m = grime(p + Vec2::splat(3.1), 5, 3, 173);
            let ridge = (1.0 - (2.0 * n - 1.0).abs()).powi(3).max((1.0 - (2.0 * m - 1.0).abs()).powi(4) * 0.85);
            let fade = 1.0 - smoothstep(0.55, 0.95, r);
            let alpha = smoothstep(0.62, 0.85, ridge) * fade;
            Texel { alpha, colour: mix3([0.3, 0.06, 0.16], [0.52, 0.12, 0.22], ridge), height: 0.5 + 0.1 * ridge * fade, rough: 0.3, metal: 0.0 }
        }
        Kind::Crystals => {
            // Six-sided points seen from above, the tallest one on top where they overlap.
            let mut t = Texel { alpha: 0.0, colour: [0.0; 3], height: 0.0, rough: 0.08, metal: 0.0 };
            for i in 0..8 {
                let c = if i == 0 { Vec2::ZERO } else { Vec2::from_angle(hash(i, 0, 181) * std::f32::consts::TAU) * (0.3 + 0.32 * hash(i, 1, 181)) };
                let size = if i == 0 { 0.36 } else { 0.14 + 0.14 * hash(i, 2, 181) };
                let turn = hash(i, 3, 181);
                let d = Vec2::from_angle(turn).rotate(p - c);
                let hex = hexagon(d, size);
                if hex < 0.0 {
                    let rise = (-hex / size).min(1.0);
                    let h = 0.5 + 0.45 * rise * (size / 0.36).sqrt();
                    if h > t.height {
                        let facet = ((d.y.atan2(d.x) / std::f32::consts::TAU * 6.0).floor() as i32).rem_euclid(6);
                        let light = [1.0, 0.8, 0.55, 0.42, 0.6, 0.9][facet as usize];
                        let colour = shade3(mix3([0.42, 0.24, 0.62], [0.75, 0.6, 0.92], rise), light);
                        t = Texel { alpha: edge(hex), colour, height: h, rough: 0.08, metal: 0.0 };
                    }
                }
            }
            t
        }
        Kind::Gem => {
            // A round brilliant from above: a flat table ringed by facets catching the light.
            let girdle = regular(Vec2::from_angle(0.39).rotate(p), 8, 0.86);
            let table = regular(Vec2::from_angle(0.39).rotate(p), 8, 0.42);
            let base = [0.72, 0.04, 0.12];
            if table < 0.0 {
                let glint = smoothstep(0.2, 0.0, (p - Vec2::new(-0.12, -0.14)).length());
                return Texel { alpha: 1.0, colour: mix3(shade3(base, 1.15), [1.0, 0.9, 0.92], glint * 0.7), height: 0.9, rough: 0.03, metal: 0.0 };
            }
            let facet = ((p.y.atan2(p.x) / std::f32::consts::TAU * 16.0).floor() as i32).rem_euclid(16);
            let light = 0.45 + 0.75 * hash(facet, 0, 191);
            let k = (table / (table - girdle)).clamp(0.0, 1.0);
            Texel { alpha: edge(girdle), colour: shade3(base, light), height: 0.9 - 0.35 * k, rough: 0.03, metal: 0.0 }
        }
        Kind::Frost => {
            // A six-armed ice crystal, each arm feathered with side branches.
            let ang = p.y.atan2(p.x).rem_euclid(std::f32::consts::FRAC_PI_3);
            let folded = Vec2::from_angle(ang.min(std::f32::consts::FRAC_PI_3 - ang)) * r;
            let mut d = segment(folded, Vec2::ZERO, Vec2::new(0.9, 0.0)).0;
            for k in 1..6 {
                let x = 0.15 * k as f32;
                let len = 0.3 * (1.0 - x / 0.95);
                let tip = Vec2::new(x, 0.0) + Vec2::from_angle(std::f32::consts::FRAC_PI_3) * len;
                d = d.min(segment(folded, Vec2::new(x, 0.0), tip).0);
                // Smaller twigs off each branch.
                let mid = Vec2::new(x, 0.0) + Vec2::from_angle(std::f32::consts::FRAC_PI_3) * len * 0.55;
                d = d.min(segment(folded, mid, mid + Vec2::new(len * 0.35, 0.0)).0);
            }
            let w = 0.022 * (1.0 - r * 0.5);
            let glow = 0.35 * (1.0 - smoothstep(0.0, 0.07, d - w));
            let line = edge(d - w);
            Texel { alpha: line.max(glow * 0.5), colour: mix3([0.62, 0.78, 0.92], [0.95, 0.98, 1.0], line), height: 0.5 + 0.04 * line, rough: 0.15, metal: 0.0 }
        }
        Kind::CrackedGlass => {
            // Cracks running out from an impact, crossed by rings, and crazed white at its heart.
            let ang = p.y.atan2(p.x);
            let mut d = f32::MAX;
            let spokes = 13;
            for i in 0..spokes {
                let a0 = (i as f32 + 0.6 * hash(i, 0, 201)) / spokes as f32 * std::f32::consts::TAU;
                let end = 0.6 + 0.4 * hash(i, 1, 201);
                let kink = Vec2::from_angle(a0 + 0.12 * (hash(i, 2, 201) - 0.5)) * end * 0.5;
                d = d.min(segment(p, Vec2::ZERO, kink).0).min(segment(p, kink, Vec2::from_angle(a0 + 0.2 * (hash(i, 3, 201) - 0.5)) * end).0);
            }
            for (k, rad) in [0.22f32, 0.4, 0.62].into_iter().enumerate() {
                // Rings broken into straight runs between the spokes, some missing.
                let sector = (ang / std::f32::consts::TAU * spokes as f32).floor() as i32;
                if hash(sector, k as i32, 203) < 0.7 {
                    let wobble = rad * (1.0 + 0.15 * (hash(sector, k as i32 + 7, 203) - 0.5));
                    d = d.min((r - wobble).abs());
                }
            }
            let line = edge(d - 0.008 * (1.4 - r));
            let heart = 1.0 - smoothstep(0.03, 0.12, r);
            let alpha = line.max(heart) * (1.0 - smoothstep(0.85, 1.0, r));
            Texel { alpha: alpha * 0.9, colour: [0.9, 0.93, 0.96], height: 0.5 - 0.03 * alpha, rough: 0.1, metal: 0.0 }
        }
        Kind::Geode => {
            // A broken stone: rough rind, a band of white quartz, and purple points inside.
            let edge_at = 0.88 + 0.1 * (grime(p, 4, 3, 211) - 0.5);
            let alpha = edge(r - edge_at);
            if r > 0.68 {
                let tone = grime(p, 14, 3, 213);
                return Texel { alpha, colour: mix3([0.3, 0.26, 0.22], [0.5, 0.45, 0.38], tone), height: 0.62 + 0.06 * tone, rough: 0.9, metal: 0.0 };
            }
            if r > 0.56 {
                return Texel { alpha, colour: [0.86, 0.84, 0.82], height: 0.58, rough: 0.4, metal: 0.0 };
            }
            let (f1, f2, _, id) = cells(p, 7.0, 215);
            let point = (1.0 - f1 / (f1 + f2)).powf(1.5);
            let deep = 1.0 - r / 0.56;
            let colour = shade3(mix3([0.36, 0.16, 0.5], [0.72, 0.52, 0.86], point), 0.55 + 0.45 * (1.0 - deep) + 0.2 * id);
            Texel { alpha, colour, height: 0.3 + 0.2 * (1.0 - deep) + 0.12 * point, rough: 0.08, metal: 0.0 }
        }
    }
}

/// Distance from `p` to the segment `a`-`b`, and how far along it the nearest point is (0..1).
fn segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, f32) {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
    ((p - a - ab * t).length(), t)
}

/// Signed distance to a closed polygon (negative inside).
fn polygon(p: Vec2, pts: &[Vec2]) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        d = d.min(segment(p, a, b).0);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    if inside { -d } else { d }
}

/// Distance outside a regular `n`-sided shape with a corner pointing up, `apothem` from its
/// centre to each side.
fn regular(p: Vec2, n: u32, apothem: f32) -> f32 {
    let sector = std::f32::consts::TAU / n as f32;
    // Angle from straight up (towards -y), so a corner sits there.
    let a = p.x.atan2(-p.y);
    let local = a.rem_euclid(sector) - sector * 0.5;
    p.length() * local.cos() - apothem
}

/// Scattered cells, `scale` across a unit: the distance to the nearest cell's centre and to
/// the next nearest, that centre, and a number 0..1 for the cell.
fn cells(p: Vec2, scale: f32, seed: u32) -> (f32, f32, Vec2, f32) {
    let q = p * scale;
    let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
    let (mut f1, mut f2, mut centre, mut id) = (f32::MAX, f32::MAX, Vec2::ZERO, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (ix + dx, iy + dy);
            let c = Vec2::new(cx as f32 + 0.15 + 0.7 * hash(cx, cy, seed), cy as f32 + 0.15 + 0.7 * hash(cx, cy, seed + 1));
            let d = (q - c).length();
            if d < f1 {
                (f2, f1, centre, id) = (f1, d, c, hash(cx, cy, seed + 2));
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    (f1 / scale, f2 / scale, centre / scale, id)
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    crate::brush_texture::hash(x, y, seed)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn shade3(c: [f32; 3], k: f32) -> [f32; 3] {
    c.map(|v| v * k)
}

/// A dome `rad` across: 1 in the middle, 0 at the rim.
fn dome(r: f32, rad: f32) -> f32 {
    (1.0 - (r / rad).powi(2)).max(0.0).sqrt()
}

/// A noisy round outline: coverage of a blob about `rad` across whose edge wanders by `wander`.
fn blob(p: Vec2, rad: f32, wander: f32, cells: i32, seed: u32) -> f32 {
    let edge_at = rad + wander * (grime(p, cells, 3, seed) - 0.5) * 2.0;
    edge(p.length() - edge_at)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    crate::brush_texture::smoothstep(e0, e1, x)
}

thread_local! {
    /// How wide a texel of the built-in being drawn is, in its own units (the picture is two
    /// tall), for the softness of its edges.
    static DRAWING: std::cell::Cell<f32> = const { std::cell::Cell::new(2.0 / BUILT_IN as f32) };
}

/// A built-in decal drawn `res` texels across its longer side. Each size is drawn once and
/// kept, so the picker and the decal share it.
fn built_in(kind: Kind, res: u32) -> Pixels {
    static DRAWN: std::sync::Mutex<Vec<(Kind, u32, Pixels)>> = std::sync::Mutex::new(Vec::new());
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((.., px)) = drawn.iter().find(|(k, r, _)| *k == kind && *r == res) {
        return px.clone();
    }
    DRAWING.with(|r| r.set(2.0 * kind.aspect().max(1.0) / res as f32));
    // The longer side is `res`: the wide ones (a stripe, a plate) are wider than they are tall.
    let (w, n) = if kind.aspect() >= 1.0 { (res, ((res as f32 / kind.aspect()).round() as u32).max(1)) } else { (((res as f32 * kind.aspect()).round() as u32).max(1), res) };
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut colour = Vec::with_capacity((w * n * 4) as usize);
    let mut surface = Vec::with_capacity((w * n * 4) as usize);
    for y in 0..n {
        for x in 0..w {
            let p = Vec2::new(((x as f32 + 0.5) / w as f32 * 2.0 - 1.0) * kind.aspect(), (y as f32 + 0.5) / n as f32 * 2.0 - 1.0);
            let t = texel(kind, p);
            let c = t.colour.map(byte);
            colour.extend_from_slice(&[c[0], c[1], c[2], byte(t.alpha)]);
            surface.extend_from_slice(&[byte(t.height), byte(t.rough), byte(t.metal), 255]);
        }
    }
    let px = Pixels {
        colour: Image { width: w, height: n, rgba: colour },
        height: Image { width: w, height: n, rgba: surface },
        effects: None,
        rough_map: true,
        metal_map: true,
        found: vec!["colour", "height", "roughness", "metal"],
    };
    drawn.push((kind, res, px.clone()));
    px
}

// ---------------------------------------------------------------- smart objects

/// What a layer holding `source` is called.
pub fn layer_name_of(source: &Source) -> String {
    match source {
        Source::Text { text, .. } => {
            let first = text.lines().next().unwrap_or("").trim();
            let short: String = first.chars().take(24).collect();
            if short.is_empty() { "Text".to_owned() } else { format!("Text: {short}") }
        }
        other => format!("Decal: {}", other.name()),
    }
}

/// A decal kept on its own layer, with everything it was laid with, so it can be moved,
/// turned, sized, retyped or changed to another picture or font later, until it's flattened
/// into plain paint. Saved with the layer.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Object {
    pub source: Source,
    /// Where it sits on the model: the point, the way out of the surface there, and which way
    /// its top points.
    pub at: [f32; 3],
    pub normal: [f32; 3],
    pub up: [f32; 3],
    /// Across its longer side, as a share of the model's size.
    pub size: f32,
    /// Radians about the normal.
    pub turn: f32,
    pub opacity: f32,
    /// Colour, roughness, metalness, height.
    pub channels: [bool; 4],
    pub depth: f32,
    /// Copies side by side, and the gap between them as a share of one's width.
    pub count: u32,
    pub gap: f32,
    pub from_view: bool,
    pub wrap: bool,
    /// Smudges, blurs and erasing done to a text's picture, run again over it whenever it's
    /// drawn afresh (see [`crate::picture_ops`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<crate::picture_ops::Op>,
}

impl Object {
    /// Where it sits, as [`Placed`] at size 1 and no turn (size and turn come from the settings).
    pub fn placed(&self) -> Placed {
        Placed::new(Vec3::from(self.at), Vec3::from(self.normal), Vec3::from(self.up), 1.0, 0.0, 1.0)
    }

    /// What a layer is called for it: the lettering, or the picture's name.
    pub fn layer_name(&self) -> String {
        layer_name_of(&self.source)
    }

    pub fn is_text(&self) -> bool {
        matches!(self.source, Source::Text { .. })
    }

    /// Whether it can be laid again after the work is opened (a piece copied this session can't).
    pub fn keeps(&self) -> bool {
        !matches!(self.source, Source::Pasted(_))
    }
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

    /// Where copies in a row along its width sit, from its centre: `count` of them, `gap` (a
    /// share of its width) apart, centred on it. One copy sits at the centre.
    pub fn row(&self, count: u32, gap: f32) -> Vec<Vec3> {
        let (right, _) = self.axes();
        let n = count.max(1);
        let step = 2.0 * self.half().x * (1.0 + gap.max(0.0));
        (0..n).map(|i| right * (i as f32 - (n - 1) as f32 * 0.5) * step).collect()
    }

    /// The outline round a whole row of copies of it.
    pub fn span(&self, count: u32, gap: f32) -> Placed {
        let h = self.half();
        let n = count.max(1) as f32;
        let hx = h.x * (n + (n - 1.0) * gap.max(0.0));
        Placed { size: 2.0 * hx.max(h.y), aspect: hx / h.y.max(1e-6), ..*self }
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
        View { view_proj: proj * view, eye, size: [RES, RES], along: Some(self.normal), flat: false }
    }

    /// The faces round the decal laid flat in its plane, as a sticker bends over a rounded edge:
    /// from `seed` (the face under its middle) across every side where the faces meet at less
    /// than `smooth` degrees, as far as the picture reaches, flattened as one piece (so it has
    /// no cracks) and set so its middle sits where the decal does. Each face comes back as three
    /// stand-in corners for the brush: placed where it lies flat, painting its own UVs.
    pub fn wrapped(&self, mesh: &crate::mesh::Mesh, near: &crate::uv_cut::Neighbours, seed: usize, smooth: f32) -> Vec<crate::mesh::Vertex> {
        let corner = |t: usize, k: usize| mesh.indices[t * 3 + k];
        let pos = |v: u32| Vec3::from(mesh.vertices[v as usize].pos);
        let middle = |t: usize| (pos(corner(t, 0)) + pos(corner(t, 1)) + pos(corner(t, 2))) / 3.0;
        let face_normal = |t: usize| (pos(corner(t, 1)) - pos(corner(t, 0))).cross(pos(corner(t, 2)) - pos(corner(t, 0))).normalize_or_zero();
        let limit = smooth.to_radians().cos();
        let h = self.half();
        // The faces within reach over the surface, nearest first.
        let reach = h.length() * 1.4;
        let mut dist: std::collections::HashMap<usize, f32> = [(seed, middle(seed).distance(self.at))].into();
        let mut todo = std::collections::BinaryHeap::new();
        todo.push((std::cmp::Reverse(0u32), seed));
        while let Some((_, t)) = todo.pop() {
            let d = dist[&t];
            for &u in &near.0[t] {
                if u == u32::MAX {
                    continue;
                }
                let u = u as usize;
                if face_normal(u).dot(face_normal(t)) < limit {
                    continue;
                }
                let du = d + middle(u).distance(middle(t));
                if du <= reach && dist.get(&u).is_none_or(|&old| du < old) {
                    dist.insert(u, du);
                    todo.push((std::cmp::Reverse((du / reach * 1e6) as u32), u));
                }
            }
        }
        let mut tris: Vec<usize> = dist.keys().copied().collect();
        tris.sort_unstable();
        // Corners joined by where they are on the model, so UV seams don't split the sticker.
        let mut weld: std::collections::HashMap<[u32; 3], u32> = Default::default();
        let mut at_of: Vec<Vec3> = Vec::new();
        let mut id = vec![u32::MAX; mesh.vertices.len()];
        for &t in &tris {
            for k in 0..3 {
                let v = corner(t, k);
                let n = *weld.entry(mesh.vertices[v as usize].pos.map(f32::to_bits)).or_insert_with(|| {
                    at_of.push(pos(v));
                    at_of.len() as u32 - 1
                });
                id[v as usize] = n;
            }
        }
        let region = crate::uv_solve::Region::with_points(mesh, &tris, &|v| id[v as usize], Some(1.0), 1.0);
        let flat = region.unfold(&vec![false; region.len()], 8);
        // Where each point sits on the decal's plane now (seen straight on), and how much it
        // counts in fitting the flattened piece over that: most at the middle.
        let (right, up) = self.axes();
        let onto = |p: Vec3| Vec2::new((p - self.at).dot(right), (p - self.at).dot(up));
        let target: Vec<Vec2> = region.points.iter().map(|&p| onto(at_of[p as usize])).collect();
        let weight: Vec<f32> = target.iter().map(|q| (-q.length_squared() / (h.length_squared() * 0.25).max(1e-12)).exp()).collect();
        let fit = |flat: &[Vec2]| {
            let total: f32 = weight.iter().sum::<f32>().max(1e-12);
            let cf = flat.iter().zip(&weight).map(|(p, w)| *p * *w).sum::<Vec2>() / total;
            let ct = target.iter().zip(&weight).map(|(p, w)| *p * *w).sum::<Vec2>() / total;
            let (mut c, mut s) = (0.0f32, 0.0f32);
            for ((p, q), w) in flat.iter().zip(&target).zip(&weight) {
                let (p, q) = (*p - cf, *q - ct);
                c += w * (p.x * q.x + p.y * q.y);
                s += w * (p.x * q.y - p.y * q.x);
            }
            let r = Vec2::from_angle(s.atan2(c));
            let placed: Vec<Vec2> = flat.iter().map(|p| ct + r.rotate(*p - cf)).collect();
            let err: f32 = placed.iter().zip(&target).zip(&weight).map(|((a, b), w)| w * a.distance_squared(*b)).sum();
            (placed, err)
        };
        // It may have come out mirrored: take whichever way round sits better.
        let (straight, e1) = fit(&flat);
        let mirrored: Vec<Vec2> = flat.iter().map(|p| Vec2::new(-p.x, p.y)).collect();
        let (turned, e2) = fit(&mirrored);
        let placed = if e1 <= e2 { straight } else { turned };
        let local: std::collections::HashMap<u32, usize> = region.points.iter().enumerate().map(|(i, &p)| (p, i)).collect();
        let mut out = Vec::with_capacity(tris.len() * 3);
        for &t in &tris {
            for k in 0..3 {
                let v = mesh.vertices[corner(t, k) as usize];
                let q = placed[local[&id[corner(t, k) as usize]]];
                let p = self.at + right * q.x + up * q.y;
                out.push(crate::mesh::Vertex { pos: p.into(), normal: self.normal.into(), uv: v.uv, tangent: v.tangent });
            }
        }
        out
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

    #[test]
    fn a_wrapped_decal_lies_flat_over_a_bend_at_its_length_on_the_surface() {
        use crate::mesh::{Mesh, Vertex};
        // A strip of eight squares across, bent 40 degrees down at the middle.
        let n = 8u32;
        let bend = 40f32.to_radians();
        let mut vertices = Vec::new();
        for y in 0..=1 {
            for x in 0..=n {
                let u = x as f32 / n as f32 * 2.0 - 1.0;
                let p = if u <= 0.0 { Vec3::new(u, 0.0, y as f32 * 0.25) } else { Vec3::new(u * bend.cos(), -u * bend.sin(), y as f32 * 0.25) };
                vertices.push(Vertex { pos: p.into(), normal: [0.0, 1.0, 0.0], uv: [x as f32 / n as f32, y as f32], tangent: [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let mut indices = Vec::new();
        for x in 0..n {
            let (a, b) = (x, x + n + 1);
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
        let mesh = Mesh::test_mesh(vertices, indices);
        let near = crate::uv_cut::Neighbours::new(&mesh);
        let placed = Placed { at: Vec3::new(-0.1, 0.0, 0.125), normal: Vec3::Y, up: Vec3::Z, turn: 0.0, size: 1.6, aspect: 1.0 };
        let seed = (0..mesh.triangle_count()).find(|&t| (0..3).all(|k| mesh.vertices[mesh.indices[t * 3 + k] as usize].pos[0] <= 0.0)).unwrap();
        let corners = placed.wrapped(&mesh, &near, seed, 50.0);
        assert!(!corners.is_empty());
        // Every corner on the decal's plane.
        assert!(corners.iter().all(|c| c.pos[1].abs() < 1e-3), "flat");
        // The strip's far end, round the bend, lies its length along the surface from the start.
        let far = corners.iter().filter(|c| c.uv[0] > 0.99).map(|c| c.pos[0]).fold(f32::MIN, f32::max);
        let near_end = corners.iter().filter(|c| c.uv[0] < 0.01).map(|c| c.pos[0]).fold(f32::MAX, f32::min);
        if far > f32::MIN && near_end < f32::MAX {
            assert!((far - near_end - 2.0).abs() < 0.05, "length over the bend: {}", far - near_end);
        }
    }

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
    fn a_row_is_centred_and_its_outline_holds_every_copy() {
        let p = Placed { aspect: 1.0, ..flat() };
        let row = p.row(3, 1.0);
        assert_eq!(row.len(), 3);
        assert!(row[1].length() < 1e-6, "the middle copy sits on the decal");
        // Two units wide, with a width's gap: four apart.
        assert!((row[2] - row[0]).length() - 8.0 < 1e-5);
        let span = p.span(3, 1.0);
        assert!((span.half().x - 5.0).abs() < 1e-5 && (span.half().y - 1.0).abs() < 1e-5, "{:?}", span.half());
        assert_eq!(p.span(1, 3.0), p);
    }

    #[test]
    fn wide_built_ins_keep_their_shape() {
        for k in Kind::ALL {
            let px = built_in(k, BUILT_IN);
            let aspect = px.colour.width as f32 / px.colour.height as f32;
            assert!((aspect - k.aspect()).abs() < 0.01, "{} is {aspect} wide", k.name());
        }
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
            let px = built_in(k, BUILT_IN);
            assert_eq!(px.colour.rgba[3], 0, "{} has a see-through corner", k.name());
            let solid = px.colour.rgba.chunks_exact(4).filter(|c| c[3] > 200).count();
            assert!(solid * 50 > px.colour.rgba.len() / 4, "{} paints something", k.name());
        }
    }
}

/// `UMBER_DECAL_SHEET=out.png cargo test decal_sheet -- --ignored` draws every built-in, lit
/// from the top left by its own height, on a grey ground, to look them over.
#[cfg(test)]
#[test]
#[ignore]
fn decal_sheet() {
    let Ok(out) = std::env::var("UMBER_DECAL_SHEET") else { return };
    let only: Option<Vec<String>> = std::env::var("UMBER_DECAL_ONLY").ok().map(|s| s.split(',').map(str::to_owned).collect());
    let kinds: Vec<Kind> = Kind::ALL.into_iter().filter(|k| only.as_ref().is_none_or(|o| o.iter().any(|n| n == k.name()))).collect();
    let (cell, cols) = (512 + 16, 4u32);
    let rows = (kinds.len() as u32).div_ceil(cols);
    let mut sheet = image::RgbImage::from_pixel(cell * cols, cell * rows, image::Rgb([96, 92, 88]));
    for (i, k) in kinds.iter().enumerate() {
        let px = built_in(*k, 256);
        let (w, h) = (px.colour.width, px.colour.height);
        let scale = 512.0 / w.max(h) as f32;
        let (ox, oy) = ((i as u32 % cols) * cell + 8, (i as u32 / cols) * cell + 8);
        let at = |x: u32, y: u32| ((y.min(h - 1) * w + x.min(w - 1)) * 4) as usize;
        for y in 0..(h as f32 * scale) as u32 {
            for x in 0..(w as f32 * scale) as u32 {
                let (sx, sy) = ((x as f32 / scale) as u32, (y as f32 / scale) as u32);
                let c = &px.colour.rgba[at(sx, sy)..at(sx, sy) + 4];
                let hgt = |x: u32, y: u32| px.height.rgba[at(x, y)] as f32 / 255.0;
                let (dx, dy) = (hgt(sx + 1, sy) - hgt(sx.saturating_sub(1), sy), hgt(sx, sy + 1) - hgt(sx, sy.saturating_sub(1)));
                let n = Vec3::new(-dx * 40.0, -dy * 40.0, 1.0).normalize();
                let light = (0.35 + 0.75 * n.dot(Vec3::new(-0.5, -0.5, 0.7).normalize()).max(0.0)).min(1.3);
                let a = c[3] as f32 / 255.0;
                let ground = 92.0 * (0.35 + 0.75 * Vec3::Z.dot(Vec3::new(-0.5, -0.5, 0.7).normalize()));
                let v = |ch: usize| ((c[ch] as f32 * light) * a + ground * (1.0 - a)).clamp(0.0, 255.0) as u8;
                sheet.put_pixel(ox + x, oy + y, image::Rgb([v(0), v(1), v(2)]));
            }
        }
    }
    sheet.save(out).unwrap();
}


// ---------------------------------------------------------------- lettering

/// Pixels tall a line of lettering is drawn.
const TEXT_HEIGHT: u32 = 512;

/// Words drawn as a decal: coverage from the font (or segments), in `colour`, a touch raised.
/// What the font draws in colours of its own (an emoji) keeps them.
fn text_pixels(text: &str, style: TextStyle, colour: [u8; 3], font: &crate::fonts::Font) -> anyhow::Result<Pixels> {
    let text = text.trim();
    anyhow::ensure!(!text.is_empty(), "there's no text to place");
    let (w, h, mut cover, own) = match style {
        TextStyle::Digital => {
            let (w, h, cover) = segments(text);
            (w, h, cover, None)
        }
        _ => {
            let l = crate::fonts::render(text, font, TEXT_HEIGHT as f32 * 0.8)?;
            (l.width, l.height, l.cover, Some((l.rgb, l.own)))
        }
    };
    if style == TextStyle::Stencil {
        bridge_holes(&mut cover, w, h);
    }
    let colour_rgba: Vec<u8> = cover
        .iter()
        .enumerate()
        .flat_map(|(i, &a)| match &own {
            Some((rgb, own)) if own[i] => [rgb[i][0], rgb[i][1], rgb[i][2], a],
            _ => [colour[0], colour[1], colour[2], a],
        })
        .collect();
    // A thin coat of paint: a little proud of the surface, satin.
    let surface: Vec<u8> = cover.iter().flat_map(|&a| [128 + a / 24, 150, 0, 255]).collect();
    Ok(Pixels {
        colour: Image { width: w, height: h, rgba: colour_rgba },
        effects: None,
        height: Image { width: w, height: h, rgba: surface },
        rough_map: true,
        metal_map: true,
        found: vec!["colour", "height"],
    })
}

/// Cut a bridge through the ink above and below every hole (the inside of an O, A or 8), so
/// each piece of the stencil holds together, the way stencil lettering is cut.
fn bridge_holes(cover: &mut [u8], w: u32, h: u32) {
    let (w, h) = (w as usize, h as usize);
    let ink = |c: &[u8], i: usize| c[i] > 110;
    // Background reachable from the border is outside; any left over is a hole.
    let mut outside = vec![false; w * h];
    let mut stack: Vec<usize> = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1])).filter(|&i| !ink(cover, i)).collect();
    while let Some(i) = stack.pop() {
        if outside[i] || ink(cover, i) {
            continue;
        }
        outside[i] = true;
        let (x, y) = (i % w, i / w);
        if x > 0 { stack.push(i - 1) }
        if x + 1 < w { stack.push(i + 1) }
        if y > 0 { stack.push(i - w) }
        if y + 1 < h { stack.push(i + w) }
    }
    let mut seen = vec![false; w * h];
    let bar = (h / 40).max(3);
    for start in 0..w * h {
        if seen[start] || outside[start] || ink(cover, start) {
            continue;
        }
        // One hole: its extent.
        let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            if seen[i] || outside[i] || ink(cover, i) {
                continue;
            }
            seen[i] = true;
            let (x, y) = (i % w, i / w);
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
            if x > 0 { stack.push(i - 1) }
            if x + 1 < w { stack.push(i + 1) }
            if y > 0 { stack.push(i - w) }
            if y + 1 < h { stack.push(i + w) }
        }
        if (x1 - x0) * (y1 - y0) < 16 {
            continue;
        }
        // Up from its top and down from its bottom, through the ink to open air.
        let cx = (x0 + x1) / 2;
        for x in cx.saturating_sub(bar / 2)..(cx + bar / 2 + 1).min(w) {
            let mut y = y0;
            while y > 0 && !outside[(y - 1) * w + x] {
                y -= 1;
                cover[y * w + x] = 0;
            }
            let mut y = y1;
            while y + 1 < h && !outside[(y + 1) * w + x] {
                y += 1;
                cover[y * w + x] = 0;
            }
        }
    }
}

/// Seven-segment lettering: digits, a few letters, a dash and a colon.
fn segments(text: &str) -> (u32, u32, Vec<u8>) {
    // Segments a..g as a bit mask: a top, b top right, c bottom right, d bottom, e bottom left,
    // f top left, g middle.
    let mask = |c: char| -> Option<u8> {
        Some(match c.to_ascii_uppercase() {
            '0' | 'O' => 0b0111111, '1' | 'I' => 0b0000110, '2' | 'Z' => 0b1011011, '3' => 0b1001111, '4' => 0b1100110,
            '5' | 'S' => 0b1101101, '6' => 0b1111101, '7' => 0b0000111, '8' | 'B' => 0b1111111, '9' => 0b1101111,
            'A' => 0b1110111, 'C' => 0b0111001, 'D' => 0b1011110, 'E' => 0b1111001, 'F' => 0b1110001, 'H' => 0b1110110,
            'L' => 0b0111000, 'P' => 0b1110011, 'U' => 0b0111110, 'R' => 0b1010000, 'N' => 0b1010100, 'T' => 0b1111000,
            'Y' => 0b1101110, 'J' => 0b0011110, 'G' => 0b0111101, 'Q' => 0b1100111, 'K' | 'X' => 0b1110110, 'V' => 0b0111110,
            'M' => 0b0110111, 'W' => 0b0111110, '-' => 0b1000000, '_' => 0b0001000, ' ' => 0,
            _ => return None,
        })
    };
    let h = TEXT_HEIGHT as usize;
    let cell = h * 6 / 10;
    let (glyph_w, glyph_h, thick) = (cell * 7 / 10, h * 8 / 10, h / 11);
    let margin = h / 10;
    let chars: Vec<char> = text.chars().collect();
    let w = margin * 2 + chars.len() * cell;
    let mut cover = vec![0u8; w * h];
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize| {
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                cover[y * w + x] = 255;
            }
        }
    };
    for (k, c) in chars.iter().enumerate() {
        let x = margin + k * cell + (cell - glyph_w) / 2;
        let y = (h - glyph_h) / 2;
        let gap = thick / 3;
        if *c == ':' || *c == '.' {
            let cx = x + glyph_w / 2 - thick / 2;
            if *c == ':' {
                fill(cx, y + glyph_h / 3 - thick / 2, cx + thick, y + glyph_h / 3 + thick / 2);
            }
            fill(cx, y + glyph_h * 2 / 3 - thick / 2 + if *c == '.' { glyph_h / 3 - thick } else { 0 }, cx + thick, y + glyph_h * 2 / 3 + thick / 2 + if *c == '.' { glyph_h / 3 - thick } else { 0 });
            continue;
        }
        let m = mask(*c).unwrap_or(0b1000000);
        let mid = y + glyph_h / 2;
        let (l, r, t, b) = (x, x + glyph_w, y, y + glyph_h);
        if m & 1 != 0 { fill(l + thick, t, r - thick, t + thick) }
        if m & 2 != 0 { fill(r - thick, t + thick + gap, r, mid - gap) }
        if m & 4 != 0 { fill(r - thick, mid + gap, r, b - thick - gap) }
        if m & 8 != 0 { fill(l + thick, b - thick, r - thick, b) }
        if m & 16 != 0 { fill(l, mid + gap, l + thick, b - thick - gap) }
        if m & 32 != 0 { fill(l, t + thick + gap, l + thick, mid - gap) }
        if m & 64 != 0 { fill(l + thick, mid - thick / 2, r - thick, mid + thick / 2 + 1) }
    }
    (w as u32, h as u32, cover)
}

#[cfg(test)]
mod text_tests {
    use super::*;

    /// A decal kept on its layer comes back from a saved project as it was, lettering, font and
    /// all, and lettering saved before fonts reads as the built-in one.
    #[test]
    fn a_kept_decal_survives_saving_and_older_lettering_reads() {
        let object = Object {
            source: Source::Text { text: "A-113\nB".into(), style: TextStyle::Plain, colour: [10, 20, 30], font: crate::fonts::Font::File("/fonts/x.woff2".into()) },
            at: [1.0, 2.0, 3.0],
            normal: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            size: 0.07,
            turn: 0.5,
            opacity: 0.8,
            channels: [true, false, true, false],
            depth: 1.5,
            count: 3,
            gap: 0.25,
            from_view: true,
            wrap: false,
            edits: Vec::new(),
        };
        let json = serde_json::to_string(&object).unwrap();
        assert_eq!(serde_json::from_str::<Object>(&json).unwrap(), object);
        assert_eq!(object.layer_name(), "Text: A-113");
        assert!(object.keeps() && object.is_text());
        let old = r#"{"Text":{"text":"Hi","style":"Stencil","colour":[1,2,3]}}"#;
        let Source::Text { font, .. } = serde_json::from_str::<Source>(old).unwrap() else { panic!("lettering") };
        assert_eq!(font, crate::fonts::Font::Default);
        let placed = object.placed();
        assert!((placed.at - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-6 && placed.normal == Vec3::Y);
        assert!(!Object { source: Source::Pasted(3), ..object }.keeps(), "a piece copied this session can't be laid again after");
    }

    /// A stencilled O loses ink where its hole is bridged; digital lettering lies along a line.
    #[test]
    fn stencil_opens_holes() {
        let l = crate::fonts::render("O", &crate::fonts::Font::Default, TEXT_HEIGHT as f32 * 0.8).unwrap();
        let (w, h, plain) = (l.width, l.height, l.cover);
        let mut stencil = plain.clone();
        bridge_holes(&mut stencil, w, h);
        let ink = |c: &[u8]| c.iter().filter(|&&v| v > 110).count();
        assert!(ink(&stencil) < ink(&plain), "something was cut");
        let px = text_pixels("A-12", TextStyle::Digital, [255, 200, 0], &crate::fonts::Font::Default).unwrap();
        assert!(px.colour.width > px.colour.height);
    }
}
