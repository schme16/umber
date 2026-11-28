//! Application state and the Graphite shell: top bar, full-bleed viewport, floating panels.

mod bench;
mod dots;
mod layers;
mod smart_decal;
mod lettering;
mod presets;
mod stencil;
mod photo;
mod psd_job;
pub use bench::STARTED;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

use eframe::egui_wgpu::{self, wgpu};
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use egui::{Align, Align2, Color32, CornerRadius, Layout, Margin, Order, Pos2, Rect, Sense, Stroke, UiBuilder, Vec2};

use crate::brush::{self, BrushEngine, Dab};
use crate::brush_texture::{self, Projection, Source};
use crate::brush_tip::{self, Grain};
use crate::camera::{self, CameraPrefs, OrbitCamera, Pivot, Turning};
use crate::commands::{self, Cmd};
use crate::decal;
use crate::palette;
use crate::parts;
use crate::tiles;
use crate::udim;
use crate::decal_library;
use crate::bake;
use crate::bridge;
use crate::cc0_browser;
use crate::highpoly::{self, HighPoly};
use crate::remodel;
use crate::export;
use crate::fbx;
use crate::maps;
use crate::render_out::{self, Back, Kind as RenderKind, Turn};
use crate::materials;
use crate::practice::{self, Progress};
use crate::generators;
use crate::graph;
use crate::layer_merge;
use dots::PaintsTab;
use crate::library;
use crate::material_maker;
use crate::help::{self, Tip};
use glam::Vec3;
use crate::history::{Applied, Change, History};
use crate::mesh::{self, Mesh};
use crate::pen::{PenInput, PressureCurve};
use crate::project;
use crate::stats::{self, Stats};
use crate::renderer::{FrameParams, LightPreset, Lighting, Overlay, ViewMode, ViewportRenderer};
use crate::selection::{self, Combine, Selection, Shape};
use crate::smart_mask;
use crate::smart_recipe;
use crate::texset::{self, BlendMode, Channels, Compositor, Fill, Layer, LayerKind, Mask, TextureSet};
use crate::theme::{self, *};
use crate::uv_edit;
use crate::uv_solve;
use crate::uv_cut;
use crate::uv_stack;
use crate::unwrap::{self, Health};
use crate::{icons, widgets};

/// Overlapping texels on the UV coverage map, and numbers worth a second look.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Workspace {
    Paint,
    Uv,
    Materials,
    Export,
}

/// How the UV panel lays a model out. Each maps to an [`unwrap::Mode`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum UnwrapMethod {
    Auto,
    Planar,
    Box,
    Cylinder,
    Sphere,
}

impl UnwrapMethod {
    pub(crate) const ALL: [(UnwrapMethod, &'static str); 5] = [
        (UnwrapMethod::Auto, "Auto"),
        (UnwrapMethod::Planar, "Planar"),
        (UnwrapMethod::Box, "Box"),
        (UnwrapMethod::Cylinder, "Cylinder"),
        (UnwrapMethod::Sphere, "Sphere"),
    ];

    fn about(self) -> &'static str {
        match self {
            UnwrapMethod::Auto => "Cuts the model into pieces that lie flat and lays them out. Right for most models; Hide seams puts the cuts where they won't show.",
            UnwrapMethod::Planar => "Flat from one side, like a photo. The back gets its own island; faces seen edge-on get squeezed.",
            UnwrapMethod::Box => "Each face flat from the side it faces most. Good for hard surfaces, crates and buildings.",
            UnwrapMethod::Cylinder => "Wrapped around an axis and unrolled, with flat caps. Good for limbs, bottles, pillars and trunks.",
            UnwrapMethod::Sphere => "Wrapped like a globe. Good for heads, rocks and fruit; squeezes near the poles.",
        }
    }
}

/// Which way a projection looks or turns.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UnwrapAxis {
    /// Along the camera, as the viewport shows the model now.
    View,
    X,
    Y,
    Z,
}

impl UnwrapAxis {
    fn vector(self) -> Vec3 {
        match self {
            UnwrapAxis::X => Vec3::X,
            UnwrapAxis::Y | UnwrapAxis::View => Vec3::Y,
            UnwrapAxis::Z => Vec3::Z,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tool {
    Brush,
    Eraser,
    Smudge,
    Blur,
    Fill,
    Gradient,
    Clone,
    Decal,
    Select,
    Picker,
}

impl Tool {
    pub(crate) const ALL: [Tool; 10] =
        [Tool::Brush, Tool::Eraser, Tool::Smudge, Tool::Blur, Tool::Fill, Tool::Gradient, Tool::Clone, Tool::Decal, Tool::Select, Tool::Picker];

    fn icon(self) -> char {
        match self {
            Tool::Brush => icons::BRUSH,
            Tool::Eraser => icons::ERASER,
            Tool::Smudge => icons::SMUDGE,
            Tool::Blur => icons::BLUR,
            Tool::Fill => icons::FILL,
            Tool::Gradient => icons::GRADIENT,
            Tool::Clone => icons::CLONE,
            Tool::Decal => icons::DECAL,
            Tool::Select => icons::SELECT,
            Tool::Picker => icons::PICKER,
        }
    }

    /// From the command registry, so the rail, the brush bar and the palette agree.
    fn name(self) -> &'static str {
        commands::get(Cmd::Tool(self)).name
    }

    fn shows_brush_cursor(self) -> bool {
        !matches!(self, Tool::Fill | Tool::Gradient | Tool::Picker | Tool::Decal | Tool::Select)
    }

    /// Tools that paint strokes.
    fn strokes(self) -> bool {
        matches!(self, Tool::Brush | Tool::Eraser | Tool::Smudge | Tool::Blur | Tool::Clone)
    }

    /// Tools that work in mask mode (Blur softens what the view shows, which a mask isn't).
    fn paints_masks(self) -> bool {
        matches!(self, Tool::Brush | Tool::Eraser | Tool::Smudge | Tool::Clone | Tool::Fill | Tool::Gradient | Tool::Decal | Tool::Select | Tool::Picker)
    }

    /// Tools on the rail that don't work yet.
    fn later(self) -> bool {
        false
    }
}

/// What a stroke or fill can reach.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Reach {
    /// Everything under the brush (for fills, the UV island).
    #[default]
    All,
    /// Only the face the stroke starts on: triangles that bend less than the edge angle from
    /// their neighbours.
    Face,
    /// Fills only: the one triangle clicked.
    Triangle,
    /// Fills only: the quad a clicked triangle is half of.
    Quad,
    /// Fills only: the whole separate piece of the mesh clicked.
    Part,
}

impl Reach {
    /// The fills' choices, with what each does.
    const FILLS: [(Reach, &'static str, &'static str); 5] = [
        (Reach::All, "UV island", "The island of the UV layout under the click"),
        (Reach::Face, "One face", "The flat face under the click: triangles that bend less than the edge angle"),
        (Reach::Triangle, "Triangle", "Just the triangle under the click"),
        (Reach::Quad, "Quad", "The quad under the click: a triangle and the flat one it was cut from"),
        (Reach::Part, "Mesh part", "The whole separate piece of the model under the click"),
    ];
}

/// A lasso being drawn with the Select tool.
struct Lasso {
    shape: Shape,
    combine: Combine,
    /// The outline so far, in view points: every point of a freehand drag, the corners of a
    /// polygon, or the snapped line of a magnetic lasso.
    points: Vec<Pos2>,
    /// A magnetic lasso: how many of `points` are fixed by clicks, and the line from there to
    /// the pointer as it would be if you clicked now.
    fixed: usize,
    live: Vec<Pos2>,
    /// Where the pointer was when `live` was worked out, in pixels.
    live_for: Option<[i32; 2]>,
    /// When and where the last click was, to take a double click as closing the loop.
    last_click: (f64, Pos2),
}

/// What a magnetic lasso follows: how much each pixel of the view looks like an edge.
struct Magnet {
    edge: Vec<f32>,
    size: [u32; 2],
    /// The camera it was worked out for; it is made again if the view moves.
    view: glam::Mat4,
}

/// How wide the Blur tool's softening reaches, in points, for its 0 to 1 slider: it grows
/// faster towards the top, so the small blurs that matter most are easy to dial in.
fn blur_radius(amount: f32) -> f32 {
    1.0 + amount.clamp(0.0, 1.0).powi(2) * 23.0
}

/// The closest dabs may sit, as a fraction of the brush's diameter, so a tiny gap can't flood
/// a frame with dabs.
const MIN_SPACING: f32 = 0.02;
/// The most copies a decal row lays.
const MAX_DECAL_ROW: u32 = 16;
/// Seconds of no editing before unsaved work is copied to the recovery folder...
const AUTOSAVE_PAUSE: f64 = 2.0;
/// Seconds the brush settings stay put before they're written down for the next session.
const BRUSH_SETTLE: f64 = 0.5;
/// ...and the least time between copies.
const AUTOSAVE_EVERY: f64 = 30.0;
/// The lighting Umber starts with, and goes back to on Reset.
const LIGHT_YAW: f32 = 0.8;
const ENV_BLUR: f32 = 0.6;
const FLOOR_SHADOW: f32 = 0.5;

/// Saved in project files, all but the pen curve (that belongs to the tablet, not the work), and
/// kept in the preferences, curve and all, for the next session.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct BrushSettings {
    size: f32,
    opacity: f32,
    flow: f32,
    /// Fraction of the radius painted at full strength before the edge fades.
    hardness: f32,
    /// The material values the brush paints, alongside the colour.
    rough: f32,
    metal: f32,
    /// 0.5 is flat.
    height: f32,
    pen_size: bool,
    pen_opacity: bool,
    pen_tilt: bool,
    #[serde(skip)]
    curve: PressureCurve,
    /// How far the brush trails the pen, as a share of [`STEADY_REACH`]: 0 paints where the
    /// pen is; more smooths out a shaky hand.
    steady: f32,
    /// With Steady: when the pen lifts, finish the stroke to where it is.
    catch_up: bool,
    paint_colour: bool,
    paint_rough: bool,
    paint_metal: bool,
    /// The brush paints glow: light of the paint's own colour, `glow` strong (0 to 1).
    paint_glow: bool,
    glow: f32,
    /// The brush paints alpha: how solid the surface is, `alpha` (0 see-through, 1 solid).
    paint_alpha: bool,
    alpha: f32,
    /// The brush paints clear coat: a glossy varnish over the surface, `coat` of it.
    paint_coat: bool,
    coat: f32,
    /// The brush paints sheen: the soft rim of cloth and velvet, `sheen` of it.
    paint_sheen: bool,
    sheen: f32,
    /// The brush paints subsurface: light passing into skin, wax or leaves, `subsurface` of it.
    paint_subsurface: bool,
    subsurface: f32,
    /// The brush paints anisotropy: highlights stretched across a grain that runs the way the
    /// stroke goes (brushed metal, hair, satin), `aniso` of it.
    paint_aniso: bool,
    aniso: f32,
    /// The brush paints transmission: how much light passes through (glass, water, frosted
    /// plastic), `transmission` of it. The colour painted with it is the tint.
    paint_transmission: bool,
    transmission: f32,
    paint_height: bool,
    /// Paint with `texture` rather than the colour.
    use_texture: bool,
    /// The last texture chosen, kept while painting with colour so switching back is one tap.
    texture: Option<Source>,
    projection: Projection,
    /// Times the projection's own size; bigger is a bigger pattern.
    texture_scale: f32,
    /// Degrees.
    texture_turn: f32,
    /// The picture laid on from the view is drawn see-through over it (see [`crate::stencil`]):
    /// its middle as a share of the view, how solid it's drawn, and hidden.
    stencil_at: [f32; 2],
    stencil_opacity: f32,
    stencil_hidden: bool,
    /// Laid in hexagons taken from different places, so a material's repeats don't show.
    texture_break_up: bool,
    stroke_reach: Reach,
    fill_reach: Reach,
    /// Neighbouring triangles that bend more than this many degrees are different faces.
    edge_angle: f32,
    /// The shape each dab stamps.
    tip: brush_tip::Tip,
    /// Spacing, scatter, jitter and grain.
    dynamics: brush_tip::Dynamics,
    /// What the Decal tool places.
    decal: decal::Source,
    /// Across its longer side, as a share of the model's size.
    decal_size: f32,
    /// Degrees.
    decal_turn: f32,
    decal_opacity: f32,
    /// How much each newly placed decal varies: up to this share smaller, and up to this share
    /// of a half turn either way.
    decal_size_varies: f32,
    decal_turn_varies: f32,
    /// Colour, roughness, metalness, height: decals keep their own, so a rivet keeps its
    /// height whatever the brush paints.
    decal_channels: [bool; 4],
    /// How deep the picture's bumps go: 1 as its height map has them, 0 flat.
    decal_depth: f32,
    /// Copies placed side by side along its width, and the gap between them as a share of its width.
    decal_count: u32,
    decal_gap: f32,
    /// Laid on facing the way you look, rather than facing out of the surface.
    decal_from_view: bool,
    /// Bent over edges where the faces meet smoothly, like a sticker, rather than projected
    /// straight through (which stretches it down the far side).
    #[serde(default)]
    decal_wrap: bool,
    /// A decal placed goes on a layer of its own, which keeps it to change later (see
    /// [`decal::Object`]); off, it's set down as paint on the selected layer.
    decal_own_layer: bool,
    /// In the texture view, a stroke that runs off an island's edge carries on into the island
    /// that edge joins on the model.
    across_seams: bool,
    /// Before several mirrors: the one axis mirrored. Read from older settings only.
    #[serde(skip_serializing)]
    mirror: Option<Axis>,
    /// Paint the mirror images too, across each axis in the mask (x 1, y 2, z 4)...
    mirror_axes: u8,
    /// ...through this point, or the model's middle when unset.
    mirror_centre: Option<[f32; 3]>,
    /// Paint copies of each stroke turned round this axis (through the same point), and how
    /// many in all, the stroke itself counted.
    radial_axis: Option<Axis>,
    radial_count: u32,
    /// How the Select tool picks, and what a new pick does to the selection there.
    select_shape: selection::Shape,
    select_combine: selection::Combine,
    /// What the Object select takes in with a click.
    select_unit: selection::Unit,
    /// How big the Materials shelf's balls are, across in points (see [`BALL_SIDE_RANGE`]).
    shelf_ball: f32,
    /// Texels of soft edge round a new selection.
    feather: f32,
    /// 0..1: how alike a colour must be for the wand and quick select to take it in.
    similarity: f32,
    /// The wand takes only the area joined to where you click, not that colour everywhere.
    contiguous: bool,
    /// How far the Blur tool softens, 0 (a hair) to 1 (a wide smear).
    blur: f32,
    /// The Gradient tool: rings out from where you press rather than a band across, and
    /// ending in see-through rather than the back colour.
    gradient_radial: bool,
    gradient_fade: bool,
    /// Colours kept to paint with again, front to back as they were added. `None` in a file
    /// from before palettes, so opening it leaves the palette as it is.
    palette: Option<Vec<[u8; 3]>>,
    /// The palette strip under the brush bar is showing.
    palette_shown: bool,
    /// The back dot's material, if it holds one: it swaps with the front's (see `dots`).
    back_material: Option<DotMaterial>,
    /// The two dots' colours, front then back, kept with the brush in the preferences so the next
    /// session starts with them (a project keeps its own).
    dots: Option<[[u8; 4]; 2]>,
}

/// A material a colour dot holds: the texture and the settings it was set to (see `dots`).
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
struct DotMaterial {
    source: Source,
    look: MaterialLook,
}

/// How many materials' settings are kept, the ones used longest ago going first.
const LOOKS_KEPT: usize = 100;
/// How many recent materials the shelf shows (two rows of this many at the most).
const RECENT_KEPT: usize = 40;

/// A material's own settings, remembered for it: how its pattern is laid and which of its
/// channels the brush paints, and how strongly. The brush's size, opacity, flow and hardness
/// aren't here; they stay with the brush whatever material it paints.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct MaterialLook {
    scale: f32,
    turn: f32,
    break_up: bool,
    colour: bool,
    rough: (bool, f32),
    metal: (bool, f32),
    height: (bool, f32),
    glow: (bool, f32),
    alpha: (bool, f32),
    coat: (bool, f32),
    sheen: (bool, f32),
    subsurface: (bool, f32),
    aniso: (bool, f32),
    transmission: (bool, f32),
}

impl Default for MaterialLook {
    fn default() -> Self {
        Self::of(&BrushSettings::default())
    }
}

impl MaterialLook {
    fn of(b: &BrushSettings) -> Self {
        Self {
            scale: b.texture_scale,
            turn: b.texture_turn,
            break_up: b.texture_break_up,
            colour: b.paint_colour,
            rough: (b.paint_rough, b.rough),
            metal: (b.paint_metal, b.metal),
            height: (b.paint_height, b.height),
            glow: (b.paint_glow, b.glow),
            alpha: (b.paint_alpha, b.alpha),
            coat: (b.paint_coat, b.coat),
            sheen: (b.paint_sheen, b.sheen),
            subsurface: (b.paint_subsurface, b.subsurface),
            aniso: (b.paint_aniso, b.aniso),
            transmission: (b.paint_transmission, b.transmission),
        }
    }

    fn apply(&self, b: &mut BrushSettings) {
        b.texture_scale = self.scale;
        b.texture_turn = self.turn;
        b.texture_break_up = self.break_up;
        b.paint_colour = self.colour;
        (b.paint_rough, b.rough) = self.rough;
        (b.paint_metal, b.metal) = self.metal;
        (b.paint_height, b.height) = self.height;
        (b.paint_glow, b.glow) = self.glow;
        (b.paint_alpha, b.alpha) = self.alpha;
        (b.paint_coat, b.coat) = self.coat;
        (b.paint_sheen, b.sheen) = self.sheen;
        (b.paint_subsurface, b.subsurface) = self.subsurface;
        (b.paint_aniso, b.aniso) = self.aniso;
        (b.paint_transmission, b.transmission) = self.transmission;
    }
}

/// The settings kept for each material by the last session, newest used first.
fn remembered_looks(tips: &help::Tips) -> Vec<(String, MaterialLook)> {
    tips.material_looks().and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// The two dots' colours the last session left, front then back.
fn remembered_dots(tips: &help::Tips) -> Option<[Color32; 2]> {
    let b = remembered_brush(tips);
    b.dots.map(|d| d.map(|c| Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3])))
}

/// The brush the last session left, else the default one. A project opened later brings its own.
fn remembered_brush(tips: &help::Tips) -> BrushSettings {
    let (brush, curve) = tips.brush();
    let mut out: BrushSettings = brush.and_then(|b| serde_json::from_value(b.clone()).ok()).unwrap_or_default();
    out.curve = curve.unwrap_or_default();
    out
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            size: 64.0,
            opacity: 0.85,
            flow: 1.0,
            hardness: 0.6,
            rough: 0.5,
            metal: 0.0,
            height: 0.7,
            pen_size: true,
            pen_opacity: true,
            pen_tilt: false,
            curve: PressureCurve::default(),
            steady: 0.0,
            catch_up: false,
            paint_colour: true,
            paint_rough: true,
            paint_metal: false,
            paint_glow: false,
            glow: 1.0,
            paint_alpha: false,
            alpha: 0.0,
            paint_coat: false,
            coat: 1.0,
            paint_sheen: false,
            sheen: 1.0,
            paint_subsurface: false,
            subsurface: 1.0,
            paint_aniso: false,
            aniso: 0.8,
            paint_transmission: false,
            transmission: 1.0,
            paint_height: false,
            use_texture: false,
            texture: None,
            projection: Projection::Surface,
            stencil_at: [0.5, 0.5],
            stencil_opacity: 0.5,
            stencil_hidden: false,
            texture_scale: 1.0,
            texture_turn: 0.0,
            texture_break_up: true,
            stroke_reach: Reach::All,
            fill_reach: Reach::All,
            edge_angle: 40.0,
            tip: brush_tip::Tip::Round,
            dynamics: brush_tip::Dynamics::default(),
            decal: decal::Source::default(),
            decal_size: 0.06,
            decal_turn: 0.0,
            decal_opacity: 1.0,
            decal_size_varies: 0.0,
            decal_turn_varies: 0.0,
            decal_channels: [true; 4],
            decal_depth: 1.0,
            decal_count: 1,
            decal_gap: 1.0,
            decal_from_view: false,
            decal_wrap: false,
            decal_own_layer: true,
            across_seams: true,
            mirror: None,
            mirror_axes: 0,
            mirror_centre: None,
            radial_axis: None,
            radial_count: 6,
            select_shape: selection::Shape::Rectangle,
            select_combine: selection::Combine::New,
            select_unit: selection::Unit::Part,
            shelf_ball: BALL_SIDE_DEFAULT,
            feather: 0.0,
            similarity: 0.85,
            contiguous: true,
            blur: 0.6,
            gradient_radial: false,
            gradient_fade: false,
            palette: None,
            back_material: None,
            dots: None,
            palette_shown: true,
        }
    }
}

/// A stroke in progress.
struct StrokeState {
    set: usize,
    /// The stroke paints the layer's mask rather than its pixels.
    mask: bool,
    paint: brush::Paint,
    /// Where the path carries on from, in points.
    last: Pos2,
    /// Distance along the path to the next dab, in points.
    next: f32,
    /// Pen pressure (after the curve) at `last`.
    pressure: f32,
    /// The triangles this stroke may paint, when it keeps to one face.
    only: Option<(wgpu::Buffer, u32)>,
    /// Keeping to one face, but the stroke hasn't touched the model yet.
    finding_face: bool,
    /// Scatter and jitter for this stroke's dabs.
    jitter: brush_tip::Jitter,
    /// Which way the stroke is heading on screen (a unit vector), smoothed, for tips that
    /// follow it.
    heading: Vec2,
    /// With Steady on: where the brush is, trailing the pen on a string, and where the pen is.
    lazy: Pos2,
    pointer: Pos2,
    /// In the flat view: the faces across each seam laid beside it, so the stroke carries on
    /// over the seam into the island it joins on the model.
    across: Option<SeamStandIns>,
    /// The other tiles of a joined UDIM material, which a stroke reaching over a border also
    /// paints, each as a stroke of its own on its own texture.
    siblings: Vec<Sibling>,
}

/// A tile a stroke paints besides the one it began on.
struct Sibling {
    set: usize,
    slot: brush::StrokeSlot,
    /// Keeping to one face: the triangles of it that are in this tile.
    only: Option<(wgpu::Buffer, u32)>,
}

/// Tile boxes being made on a thread of their own, or made.
enum TileBoxesJob {
    Making(mpsc::Receiver<brush::TileBoxes>),
    Made(Rc<brush::TileBoxes>),
}

/// The flat view's stand-ins for painting across seams (see [`App::seam_stand_ins`]): a vertex
/// buffer of whole triangles, how many corners, and where they paint.
type SeamStandIns = (Rc<wgpu::Buffer>, u32, Rc<brush::TileBoxes>);

/// The longest the Steady string gets, in points.
const STEADY_REACH: f32 = 60.0;

/// A decal being placed. It is painted onto the layer for real, and painted afresh whenever it
/// moves or its settings change, until it's set down (one undo step) or removed.
/// A direction across the model, for symmetry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    fn bit(self) -> u8 {
        1 << self.index()
    }

    fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }
}

/// The interface sizes on offer: small, normal, large, extra large.
const UI_SCALES: [f32; 4] = [0.85, 1.0, 1.2, 1.45];

/// Image files that can become layers or brush textures.
const IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "tga"];

fn is_image(p: &Path) -> bool {
    p.extension().is_some_and(|e| IMAGE_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// A piece copied from a layer, to paste as a decal laid on from the view.
struct Clipboard {
    source: decal::Source,
    /// Model units across its longer side, so it pastes the size it was.
    size: f32,
    /// Where its middle was on screen, so it pastes back over the same spot.
    at: Pos2,
    /// Colour, roughness, metalness, height: which it had any of.
    channels: [bool; 4],
}

/// What a decal being placed paints into: a layer's paint, or its mask.
enum Painted {
    Layer(Rc<texset::PaintPixels>),
    Mask(Rc<Mask>),
}

/// Mesh maps on their way (see [`bake::Pending`]): for the mesh as it was, each set's at its
/// size, then whatever was waiting on them.
/// A smart material being laid a part a frame (see [`UmberApp::step_smart`]): which, on which
/// set, the undo steps from before it, where it goes, the brush settings to put back, and the
/// layers made so far.
struct SmartJob {
    recipe: Rc<smart_recipe::Recipe>,
    /// The texture settings to put back: projection, size, turn, break up repeats.
    kept_place: (Projection, f32, f32, bool),
    set: usize,
    from: usize,
    start: usize,
    folder_unit_end: usize,
    kept: (Option<Source>, bool, f32, [bool; 4]),
    made: Vec<usize>,
}

struct Resizing {
    which: Vec<usize>,
    n: u32,
    done: String,
    document: u64,
    made: mpsc::Receiver<Vec<[wgpu::Texture; 3]>>,
}

struct Baking {
    generation: u64,
    started: std::time::Instant,
    jobs: Vec<(usize, u32, bake::Pending)>,
    then: Vec<Box<dyn FnOnce(&mut UmberApp)>>,
}

impl Painted {
    fn of(layer: &Layer, mask: bool) -> Option<Self> {
        if mask { layer.mask.clone().map(Painted::Mask) } else { layer.pixels().cloned().map(Painted::Layer) }
    }

    fn is(&self, layer: &Layer, mask: bool) -> bool {
        match (self, mask) {
            (Painted::Layer(p), false) => layer.raster().is_some_and(|l| Rc::ptr_eq(l, p)),
            (Painted::Mask(m), true) => layer.mask.as_ref().is_some_and(|l| Rc::ptr_eq(l, m)),
            _ => false,
        }
    }

    fn target(&self) -> brush::Target<'_> {
        match self {
            Painted::Layer(p) => brush::Target::Layer(p),
            Painted::Mask(m) => brush::Target::Mask(m),
        }
    }
}

struct DecalState {
    set: usize,
    /// The layer (or mask) it paints, to notice when another is chosen.
    target: Painted,
    /// The work and the mesh it was placed on.
    document: u64,
    generation: u64,
    /// Where it sits. Its size and turn come from the brush settings, times its own variety.
    at: decal::Placed,
    /// Its share of the variety: times the size, and radians added to the turn.
    size_k: f32,
    turn_j: f32,
    /// What it was last painted as: placement, paint, strength, picture, and the row's copies
    /// and gap. Picking another
    /// picture changes the one being placed.
    painted: Option<(decal::Placed, brush::Paint, f32, decal::Source, u32, f32, bool)>,
    /// A drag on it in progress: what was grabbed, where the press was, how it sat then, and
    /// whether it's still a tap inside it (one that lets go without moving stamps another).
    grip: Option<(decal::Grip, Pos2, decal::Placed, bool)>,
    /// It's on a layer of its own that keeps it to change (see `smart_decal`).
    smart: bool,
    /// Being edited: what it was, and the paint the layer held, to put back on Remove.
    edit: Option<(decal::Object, Rc<texset::PaintPixels>)>,
    /// The other tiles of a joined UDIM material, which a decal over a border lands on too.
    siblings: Vec<DecalTile>,
}

/// A tile besides the one a decal was set down on, painted in a stroke slot of its own.
struct DecalTile {
    set: usize,
    slot: brush::StrokeSlot,
    /// Being edited: the paint its layer held, to put back on Remove.
    old: Option<Rc<texset::PaintPixels>>,
}

/// An unwrap or repack running on a worker thread.
struct UnwrapJob {
    mode: unwrap::Mode,
    progress: unwrap::Progress,
    result: mpsc::Receiver<anyhow::Result<unwrap::Unwrapped>>,
    /// The mesh it started from; the result is dropped if the mesh changed since.
    generation: u64,
}

/// Relax or Unfold working on a worker thread, so a big island never holds the window up.
struct SolveJob {
    how: Solve,
    /// Each moved layout point and where it goes.
    result: mpsc::Receiver<Vec<(u32, glam::Vec2)>>,
    /// The layout it started from; the result is dropped if that changed since.
    generation: u64,
    started: std::time::Instant,
    /// How many runs Straighten strip laid out.
    strips: usize,
}

/// A model or project being read on a worker thread, so the window keeps drawing meanwhile.
struct Opening {
    path: PathBuf,
    /// Unsaved work from the recovery folder, not a project someone saved.
    recovered: bool,
    /// Up to 1000 as a project's layers are decoded; a model stays at 0.
    progress: Arc<AtomicU32>,
    result: mpsc::Receiver<anyhow::Result<Opened>>,
    started: std::time::Instant,
    /// A project read and going onto the GPU, a few maps a frame.
    uploading: Option<project::Uploading>,
    /// The textures its fills and live materials are drawn from, drawn one a frame once its
    /// maps are in, so the frame it goes in doesn't draw them all (3 to 5 ms each).
    drawn: Vec<(Source, Option<brush_texture::GpuTexture>)>,
}

impl Opening {
    /// How far along, 0 to 1: reading is the first four fifths, uploading the rest.
    fn fraction(&self) -> f32 {
        match &self.uploading {
            Some(up) => 0.8 + 0.2 * up.fraction(),
            None => 0.8 * self.progress.load(Ordering::Relaxed) as f32 / 1000.0,
        }
    }
}

/// `umber --export`: the project is opened with its window hidden, exported, and the program exits.
struct CliExport {
    what: crate::cli::Export,
    started: std::time::Instant,
    /// The export has been started and is being waited for.
    writing: bool,
}

/// A new version of the model being read and matched to the old one on a worker.
struct Remodeling {
    path: PathBuf,
    /// The work and the model it was started for: either changing lets the result go.
    document: u64,
    generation: u64,
    /// Bands of texels matched so far, out of `total` (0 while the model is still being read).
    progress: Arc<AtomicU32>,
    total: Arc<AtomicU32>,
    result: mpsc::Receiver<Result<remodel::Remodeled, String>>,
    started: std::time::Instant,
}

impl Remodeling {
    fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 { 0.0 } else { (self.progress.load(Ordering::Relaxed) as f32 / total as f32).min(1.0) }
    }
}

enum Opened {
    Model(Mesh),
    Project(project::Loaded),
}

/// An export writing files on a worker thread.
struct ExportJob {
    plan: export::Plan,
    done: Arc<AtomicU32>,
    result: mpsc::Receiver<anyhow::Result<export::Written>>,
}

/// Texture maps on their own being written on a worker thread.
struct MapsJob {
    plan: maps::Plan,
    done: Arc<AtomicU32>,
    result: mpsc::Receiver<anyhow::Result<maps::Written>>,
}

/// A project save running on a worker thread.
struct SaveJob {
    path: PathBuf,
    /// The history state it holds.
    state: u64,
    /// The work it belongs to (see [`UmberApp::document`]).
    document: u64,
    done: Arc<AtomicU32>,
    steps: u32,
    result: mpsc::Receiver<anyhow::Result<()>>,
    /// Buffers for the copy, being made on a worker (it's the slow part of starting a save),
    /// and whether it's a recovery copy. The work is copied once they're in.
    staging: Option<(mpsc::Receiver<project::Staging>, bool)>,
    /// Taken, while its textures are copied a few a frame; written once they all are.
    copying: Option<project::Snapshot>,
}

/// Something that replaces the open work, held while "Save changes?" is asked.
enum Pending {
    Open(PathBuf),
    Close,
}

/// A UV brush stroke under way in the layout.
struct UvBrushStroke {
    kind: uv_edit::UvBrush,
    /// Where the pen pressed and where it was last frame, in the layout's 0 to 1.
    start: glam::Vec2,
    /// The points it can move (in the material, not pinned) and where they were at the press.
    points: Vec<(u32, glam::Vec2)>,
    /// Grab: the points under the brush at the press, and how much of the drag each takes.
    grab: Vec<(usize, f32)>,
    /// Where the stroke has taken each point so far.
    at: std::collections::HashMap<u32, glam::Vec2>,
    neighbours: Option<Rc<Vec<Vec<u32>>>>,
}

/// Faces meeting at less than this many degrees are one surface to a wrapping decal.
const DECAL_WRAP_ANGLE: f32 = 50.0;

/// What [`App::uv_solve`] does to what's picked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Solve {
    Relax,
    Unfold,
    Strip,
}

/// Something done to the picked UV islands.
#[derive(Clone, Copy, PartialEq, Debug)]
enum IslandOp {
    /// Turn (radians, clockwise as the layout is seen) and scale each about its middle.
    TurnScale(f32, f32),
    Turn,
    Flip,
    Straighten,
    /// Pin them, or unpin them if they all are.
    Pin,
    /// Scale each to this density, in texture lengths per model unit, about its middle.
    Density(f32),
}

/// What [`UmberApp::uv_weights`] was worked out for: the layout, the material, what's picked
/// and soft pick's reach.
type UvWeightsKey = (u64, usize, uv_edit::Pick, Vec<uv_edit::Element>, Vec<u32>, u32);

/// A move, turn or scale of the picked part of the layout, from a press in the layout.
struct UvDrag {
    grip: uv_edit::Grip,
    /// Where the pen pressed, in the layout's 0 to 1.
    from: glam::Vec2,
    /// The box round the points that move all the way, as it was at the press.
    lo: glam::Vec2,
    hi: glam::Vec2,
    /// Where the press was on screen, so a tap that barely moves stays a tap.
    pressed: Pos2,
    /// Whether the box round the points shows while it goes: not for a single point.
    boxed: bool,
    /// The move as it stands, and where it takes each point.
    xf: uv_edit::Xform,
    moved: Vec<(u32, glam::Vec2)>,
}

/// The box round the picked part of the layout, on screen: corners in [`uv_edit::Grip::Corner`]
/// order, the middles of the sides in [`uv_edit::Grip::Side`] order, and the knob that turns it.
struct UvHandles {
    corners: [Pos2; 4],
    sides: [Pos2; 4],
    knob: Pos2,
    /// The middle of the top side, where the knob's stalk starts, and of the box.
    top: Pos2,
    centre: Pos2,
    /// Which handles the box is big enough on screen for.
    corners_show: bool,
    top_bottom: bool,
    left_right: bool,
    /// The box as it stood before any turn, where a press moves what's picked.
    area: Rect,
}

impl UvHandles {
    /// What a press at `p` takes hold of: the knob, a corner, a side, or the inside.
    fn grip_at(&self, p: Pos2) -> Option<uv_edit::Grip> {
        const GRAB: f32 = 14.0;
        if self.knob.distance(p) <= GRAB {
            return Some(uv_edit::Grip::Turn);
        }
        if self.corners_show
            && let Some(i) = (0..4).filter(|i| self.corners[*i].distance(p) <= GRAB).min_by(|a, b| self.corners[*a].distance(p).total_cmp(&self.corners[*b].distance(p)))
        {
            return Some(uv_edit::Grip::Corner(i as u8));
        }
        for i in 0..4 {
            let shows = if i % 2 == 0 { self.top_bottom } else { self.left_right };
            if shows && self.sides[i].distance(p) <= GRAB {
                return Some(uv_edit::Grip::Side(i as u8));
            }
        }
        self.area.expand(6.0).contains(p).then_some(uv_edit::Grip::Move)
    }
}

/// The brush [`Cmd::UvBrush`] chooses.
fn uv_brush_of(i: u8) -> uv_edit::UvBrush {
    match i {
        0 => uv_edit::UvBrush::Grab,
        1 => uv_edit::UvBrush::Relax,
        _ => uv_edit::UvBrush::Pinch,
    }
}

/// The kind of pick [`Cmd::UvPick`] chooses.
fn uv_pick_of(i: u8) -> uv_edit::Pick {
    [uv_edit::Pick::Islands, uv_edit::Pick::Points, uv_edit::Pick::Edges, uv_edit::Pick::Faces][i as usize % 4]
}

/// A straight line as two triangles of `mesh`: thousands of them draw as one shape.
fn line_quad(mesh: &mut egui::Mesh, a: Pos2, b: Pos2, width: f32, colour: Color32) {
    let d = (b - a).normalized().rot90() * (width * 0.5);
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(a + d, colour);
    mesh.colored_vertex(a - d, colour);
    mesh.colored_vertex(b - d, colour);
    mesh.colored_vertex(b + d, colour);
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
}

/// One half of the view when the model and its layout are side by side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pane {
    Model,
    Layout,
}

/// The model and its UV layout side by side. The half under the pen is the one worked in;
/// the other is drawn as it stands.
struct Split {
    /// Where the layout half's texture sits and how big, as [`UmberApp::flat`] keeps it, from
    /// that half's top-left; none until it's first fitted.
    layout: Option<(Vec2, f32)>,
    /// How wide the layout half was last frame, so the texture stays put in what shows of it
    /// when the line between the halves moves.
    layout_width: f32,
    active: Pane,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SeamWay {
    Edges,
    Loops,
    Trace,
}

enum LayerAction {
    AddMask,
    NewFolder,
    LeaveFolder,
    Up,
    Down,
    Duplicate,
    Delete,
}

/// How far back a release looks to see whether the drag was a flick, in seconds.
const FLICK_WINDOW: f64 = 0.08;
/// How quickly a flicked model slows down: its speed falls by e every 1/SPIN_DECAY seconds.
const SPIN_DECAY: f32 = 6.5;

/// A camera drag in progress, and the spin a flick leaves after it.
#[derive(Default)]
struct Nav {
    dragging: bool,
    /// What the model turns about, chosen as the drag starts.
    pivot: Vec3,
    /// How deep the grabbed point is, so a pan keeps it under the cursor.
    depth: f32,
    /// Recent turning moves as (time, points), to tell a flick from a stop.
    recent: Vec<(f64, Vec2)>,
    /// Points per second the model keeps turning after a flick.
    spin: Vec2,
    /// Where the scroll wheel last zoomed: the cursor, and the point under it.
    zoom_at: Option<(Pos2, Vec3)>,
}

/// What stops paint landing right on the UVs a model came with, in a sentence, if anything
/// does: triangles with no room in the layout (paint can't land on them), or parts sharing the
/// same place (painting one paints the other). A few of either is normal and let be.
/// How a texture size reads on a button: 512, 1K, 2K, 4K, 8K.
fn size_label(n: u32) -> &'static str {
    match n {
        512 => "512",
        1024 => "1K",
        2048 => "2K",
        4096 => "4K",
        _ => "8K",
    }
}

fn uv_trouble(mesh: &Mesh) -> Option<String> {
    if !mesh.has_uvs {
        return None;
    }
    let (mut surfaced, mut collapsed, mut overlap) = (0usize, 0usize, 0.0f32);
    for m in 0..mesh.materials.len().max(1) {
        let h = unwrap::health(mesh, m);
        surfaced += h.surfaced;
        collapsed += h.collapsed;
        overlap = overlap.max(h.overlap);
    }
    let mut why = Vec::new();
    if surfaced > 0 && collapsed * 50 > surfaced {
        why.push(format!("{} of its {} triangles have no room in the UV layout, so paint can't land on them.", fmt_count(collapsed), fmt_count(surfaced)));
    }
    if overlap > 0.1 {
        why.push(format!("{} of the layout is shared by more than one part, so painting one paints the other too.", pct(overlap)));
    }
    (!why.is_empty()).then(|| why.join(" "))
}

/// The speed a drag let go at, in points per second, if it was still moving fast: a drag that
/// stopped before letting go doesn't spin.
fn flick(recent: &[(f64, Vec2)], now: f64) -> Vec2 {
    let window = 0.05;
    let moves: Vec<_> = recent.iter().filter(|(t, d)| now - t < window && *d != Vec2::ZERO).collect();
    if moves.len() < 2 {
        return Vec2::ZERO;
    }
    let span = (now - moves[0].0).max(1.0 / 120.0) as f32;
    let v = moves.iter().fold(Vec2::ZERO, |a, (_, d)| a + *d) / span;
    let speed = v.length();
    if speed > 300.0 { v * (speed.min(4000.0) / speed) } else { Vec2::ZERO }
}

pub struct UmberApp {
    ctx: egui::Context,
    rs: egui_wgpu::RenderState,
    renderer: ViewportRenderer,
    camera: OrbitCamera,
    /// How dragging and scrolling move the camera, remembered between sessions.
    cam_prefs: CameraPrefs,
    /// A turn or pan in progress, or the spin a flick left behind.
    nav: Nav,
    camera_open: bool,
    /// The Preferences popover, under the gear in the top bar.
    prefs_open: bool,
    prefs_button: Option<Rect>,
    /// The list of undo steps, under its button beside Undo and Redo.
    history_open: bool,
    /// Shared, so work on a thread of its own can read it (see [`Self::tile_boxes`]).
    mesh: Option<Arc<Mesh>>,
    toast: Option<(String, f64)>,
    /// A button on the toast that went up at this time: the way out of what it warns of.
    toast_button: Option<(&'static str, Cmd, f64)>,
    /// Seconds since start, as of this frame.
    now: f64,

    workspace: Workspace,
    tool: Tool,
    /// Every tool works on the selected layer's mask instead of its paint, and the viewport
    /// shows what the mask hides.
    mask_mode: bool,
    /// The layer whose name is being typed (set, layer), and the name so far. The name goes
    /// in on Enter, so a rename is one undo step.
    renaming: Option<(usize, usize, String)>,
    /// How the mask shows in mask mode: over the paint, or alone.
    mask_alone: bool,
    /// A rectangle or ellipse being dragged out: where the drag started and is now, in points,
    /// and what it will do to the selection.
    marquee: Option<(Pos2, Pos2, Combine)>,
    /// A smart mask whose recipe changed and is to be worked out again: texture set, layer, and
    /// when the last one was (so a slider being dragged doesn't redo it every frame).
    smart_dirty: Option<(usize, usize)>,
    smart_last: f64,
    /// A lasso being drawn, and the edges a magnetic one follows.
    lasso: Option<Lasso>,
    magnet: Option<Magnet>,
    /// The Fill tool's press: where it started and is now, in points, and whether Shift was
    /// held (fill the whole material). Let go, it fills what was clicked or boxed in.
    fill_drag: Option<(Pos2, Pos2, bool)>,
    /// A quick select stroke: its texture set, the map it paints, and what it will do.
    quick: Option<(usize, Rc<Mask>, Combine)>,
    /// What Copy or Cut took last.
    clipboard: Option<Clipboard>,
    /// A layer or folder kept to paste into any material.
    layer_clip: Option<layers::LayerClip>,
    /// The tool to go back to once a pasted piece is set down.
    pasting: Option<Tool>,
    /// Where the Clone stamp copies from, chosen with Ctrl+click.
    clone_from: Option<Pos2>,
    /// The viewport as last drawn, in points, and pixels per point.
    view: (Rect, f32),
    /// Where the last stroke ended on the model, so Shift+click can draw a straight line on.
    stroke_end: Option<glam::Vec3>,
    brush: BrushSettings,
    pen: PenInput,
    pen_open: bool,
    primary: Color32,
    secondary: Color32,
    colour_open: bool,
    /// The Brush paints popup's tab, and whether the popup was up last frame (it starts on the
    /// tab that suits what the brush paints with).
    paints_tab: PaintsTab,
    colour_was_open: bool,
    /// The Material tab's ball, and the maps it's drawn from.
    ball_preview: dots::BallPreview,
    /// The small picture of the back dot's material.
    back_thumb: Option<(Source, egui::TextureHandle)>,
    /// Where the brush bar was drawn last frame, for the colour strip to sit under.
    brush_bar_rect: Rect,
    /// How far across the tool rail reaches, in points from the window's left: it's two tools wide on a short screen, and the bars sit beside it.
    rail_right: f32,

    compositor: Compositor,
    brush_engine: BrushEngine,
    /// Stroke state kept from tiles a stroke painted, for the next stroke over a border.
    spare_slots: Vec<brush::StrokeSlot>,
    /// The brush texture on the GPU, what it was made from, and its thumbnail.
    brush_texture: Option<(Source, egui::TextureHandle, u64)>,
    /// Thumbnails for the texture picker, made the first time it shows each one, and the mesh
    /// generation the model's own textures were taken from.
    texture_thumbs: Vec<(Source, egui::TextureHandle)>,
    /// The shelf's materials rendered on spheres, under the light they were rendered in, and
    /// how many were rendered this frame (a few at a time, so opening the shelf doesn't stall).
    previews: Vec<(Source, egui::TextureHandle)>,
    previews_light: Option<PathBuf>,
    previews_this_frame: u32,
    /// How far drawing every shelf ball ahead has got, and the light it's drawing them under
    /// (see [`Self::bake_shelf`]).
    shelf_bake: usize,
    shelf_bake_light: String,
    /// Whether the library balls still to draw under this light have their shaders being
    /// compiled ahead (see [`crate::graph_gpu::GraphGpu::compile_ahead`]).
    shelf_ahead: bool,
    thumbs_generation: u64,
    /// The tip on the GPU and its thumbnail, and the grain on the GPU.
    brush_stamp: Option<(brush_tip::Tip, egui::TextureHandle)>,
    brush_grain: Grain,
    /// Thumbnails for the tip picker.
    tip_thumbs: Vec<(brush_tip::Tip, egui::TextureHandle)>,
    grain_thumbs: Vec<(Grain, egui::TextureHandle)>,
    /// The brush tip popover is open.
    tip_open: bool,
    /// The brush presets are showing, and the name being typed for the next one.
    presets_open: bool,
    /// The View projection's stencil: its picture, a drag of it in progress, whether a drag of
    /// the view moves it, and when N went down (and whether it was dragged since).
    stencil_tex: Option<(Source, egui::TextureHandle)>,
    stencil_drag: Option<stencil::StencilDrag>,
    stencil_adjust: bool,
    stencil_key: Option<(f64, bool)>,
    preset_name: String,
    presets: crate::brush_preset::Library,
    /// The decal being placed, if one is.
    decal: Option<DecalState>,
    /// The decal picture on the GPU: its thumbnail, its width over height, and whether it has
    /// a height map.
    decal_picture: Option<(decal::Source, egui::TextureHandle, f32, bool)>,
    decal_thumbs: Vec<(decal::Source, egui::TextureHandle)>,
    /// Thumbnails made this frame (when, how many), so a big pack fills in over a few frames.
    thumb_budget: (f64, u32),
    /// Your decals, by pack, and a pack being added.
    decal_packs: Vec<decal_library::Pack>,
    decal_import: Option<(decal_library::Progress, std::thread::JoinHandle<anyhow::Result<decal_library::Report>>)>,
    /// The decal picture popover is open.
    decal_open: bool,
    /// Where the next decal would land under the pointer: the pointer and camera it was worked
    /// out for, and the answer.
    decal_ghost: Option<(Pos2, glam::Mat4, Option<decal::Placed>)>,
    stroke: Option<StrokeState>,
    /// UV island of every triangle, worked out the first time the fill tool needs it.
    islands: Option<Vec<u32>>,
    /// Face of every triangle, for the edge angle it was worked out at.
    faces: Option<(f32, Vec<u32>)>,
    /// One texture set per mesh material.
    sets: Vec<TextureSet>,
    /// The set the layers panel shows and the brush paints.
    active_set: usize,
    history: History,
    /// Bumped whenever the mesh is replaced (open, unwrap, or undoing one).
    mesh_generation: u64,
    unwrap_job: Option<UnwrapJob>,
    /// UV health of one set, with its coverage map, worked out when the UV panel shows it.
    uv_health: Option<(usize, Health, egui::TextureHandle)>,
    /// "Not now" on the offer to unwrap a model that has no UVs.
    no_uv_offer_dismissed: bool,
    /// What's wrong with the UVs a model came with, when they have some but paint can't land
    /// right on them: the unwrap card says so and offers a fresh layout.
    uv_trouble: Option<String>,
    /// [`Self::uv_trouble`] being worked out on a worker, for the model it was asked of (it
    /// takes tens of milliseconds on a big one, too long for the frame a model opens in).
    uv_trouble_job: Option<(std::sync::Weak<Mesh>, mpsc::Receiver<Option<String>>)>,
    /// The UV panel's last choices, kept for the next unwrap.
    unwrap_method: UnwrapMethod,
    planar_axis: UnwrapAxis,
    /// Shared by cylinder and sphere.
    round_axis: UnwrapAxis,

    view_mode: ViewMode,
    light_yaw: f32,
    light_preset: LightPreset,
    /// The environment image lighting the model, if one is loaded, and how it's used.
    env_path: Option<PathBuf>,
    env_on: bool,
    env_blur: f32,
    env_background: bool,
    /// 0..1: the soft shadow on the floor under the model.
    shadow: f32,
    /// The camera swings slowly round the model.
    turntable: bool,
    /// The middle of the model the turntable swings round, found the first time it turns.
    turntable_centre: Option<Vec3>,
    light_open: bool,
    /// Which parts and materials are hidden from the view (see [`parts`]), the triangles that
    /// show as a result (`None`: all), and the Parts list.
    visibility: parts::Visibility,
    shown: Option<Arc<Vec<bool>>>,
    parts_open: bool,
    /// The next tap on the model hides, or isolates, the part it lands on.
    part_pick: Option<PartPick>,
    /// Thumbnails of the active material's bakes, and which bake they show.
    bake_thumbs: Option<(usize, Vec<(&'static str, egui::TextureHandle)>)>,
    /// A project that had bakes was opened: bake again once its mesh is drawn.
    bake_pending: bool,
    /// Mesh maps being baked on the GPU and a worker, and what to do once they're in.
    baking: Option<Baking>,
    smart_job: Option<SmartJob>,
    /// Smart materials and masks you saved, shown on the shelf beside the built-in ones.
    saved_smart: Vec<smart_recipe::Recipe>,
    /// Asked for from the layer panel; begun once it's done drawing.
    pending_smart_save: Option<smart_recipe::Kind>,
    /// The window naming one about to be saved, and what it leaves out.
    smart_saving: Option<(smart_recipe::Recipe, Vec<String>)>,
    /// A texture size change waiting for its new textures (see [`UmberApp::start_resize`]).
    resizing: Option<Resizing>,
    /// Old work let go of a piece a frame (see [`UmberApp::take_out_trash`]).
    trash: Vec<Box<dyn std::any::Any>>,
    /// The bake's pipelines: made on a worker at start-up, kept once here.
    bake_kit: Option<std::sync::Arc<bake::Kit>>,
    bake_kit_coming: Option<mpsc::Receiver<bake::Kit>>,
    /// The detailed model bakes come from, with its triangles on the GPU.
    high_poly: Option<Rc<HighGpu>>,
    /// One being read on a worker thread, and whether to bake once it's in.
    high_loading: Option<(PathBuf, mpsc::Receiver<Result<HighPoly, String>>, bool)>,
    /// How far the rays reach either side of the game model's surface, as a share of its size.
    high_reach: f32,
    /// How those rays are cast: names matched, normals averaged, rays a texel.
    high_rays: highpoly::Rays,
    /// A cage for them to start from: a copy of the game model with its vertices pushed out.
    high_cage: Option<(PathBuf, Rc<Mesh>)>,
    /// The selected layer's colour adjustments are showing.
    adjust_open: bool,
    /// The tool wheel, open round this point.
    radial: Option<Pos2>,
    /// The material graph being built in the Materials workspace, and whether it's showing
    /// (rather than the library).
    graph: graph::Graph,
    graph_open: bool,
    /// Each material's own settings, newest used first: kept in the project and in the
    /// preferences, and brought back when the material is picked again.
    looks: Vec<(String, MaterialLook)>,
    /// When `looks` last changed, so they're written down once they've settled.
    looks_change: Option<f64>,
    /// The picked material's key in `looks`, and its settings as picking it left them (a
    /// material you haven't changed keeps no entry).
    look_key: Option<String>,
    look_base: Option<MaterialLook>,
    /// Settings kept for the material being picked, for [`Self::choose_texture_pixels`] to bring back.
    pending_look: Option<MaterialLook>,
    /// A wire being dragged from a node's output.
    graph_wire: Option<(usize, usize)>,
    graph_preview: Option<(graph::Graph, egui::TextureHandle)>,
    /// Material graphs drawn on the GPU, for fills at full size.
    graph_gpu: std::cell::RefCell<crate::graph_gpu::GraphGpu>,
    /// Your own materials (graphs saved by name), and the name being typed to save one.
    my_materials: Vec<library::Saved>,
    /// Shared materials dropped or opened, waiting on "Add to your materials?".
    offered_materials: Vec<library::Saved>,
    /// A Godot shader waiting on which of a big graph's settings stay live: where it goes, what it
    /// is called, and each choice's node, words and whether it's ticked.
    shader_live: Option<(PathBuf, String, Vec<(usize, String, bool)>)>,
    /// A Godot shader being written (a big one takes seconds): its message when it's done.
    shader_job: Option<mpsc::Receiver<String>>,
    /// Material Maker materials dropped or opened, waiting on "Add to your materials?", and
    /// one being drawn by Material Maker (its name and the worker).
    offered_ptex: Vec<PathBuf>,
    mm_job: Option<(String, Vec<String>, Option<String>, std::thread::JoinHandle<anyhow::Result<Vec<PathBuf>>>)>,
    /// Free CC0 materials and HDRIs to browse and download (Poly Haven, ambientCG).
    cc0: cc0_browser::Browser,
    /// Material Maker's online library, browsed in the Materials workspace.
    mm_open: bool,
    mm_list: Option<Result<Rc<Vec<material_maker::Online>>, String>>,
    mm_list_job: Option<std::thread::JoinHandle<anyhow::Result<Vec<material_maker::Online>>>>,
    mm_search: String,
    mm_licence: String,
    mm_shown: usize,
    mm_picked: Option<u32>,
    mm_thumbs: std::collections::HashMap<u32, Option<egui::TextureHandle>>,
    mm_fetch: Option<mpsc::Sender<u32>>,
    mm_asked: std::collections::HashSet<u32>,
    thumb_for_offer: Option<(graph::Graph, egui::TextureHandle)>,
    /// The Materials shelf: what's typed in its search, the filter chosen ("★" for
    /// favourites, else a tag), and the favourites.
    shelf_search: String,
    shelf_filter: String,
    /// The library sections of the shelf opened this session (they start folded).
    shelf_open: std::collections::HashSet<String>,
    favourites: std::collections::HashSet<String>,
    /// Editing one of your materials' tags or folder: its name, the text, whether it's the folder.
    retagging: Option<(String, String, bool)>,
    save_name: Option<String>,
    /// A placement slider is held: its changes so far are one undo step.
    placing: bool,
    /// The next tap on the model sets where the mirrors cross.
    picking_mirror_centre: bool,
    /// Height shown as depth in the view (parallax), not only through the normal map.
    parallax: bool,
    /// The model's triangle edges drawn over it, and how strongly.
    wireframe: bool,
    wire_opacity: f32,
    /// The view's name shown in the corner of the viewport, and when it was set.
    view_flash: Option<(String, f64)>,
    /// The baked map shown on the model: which view, which bake each set had, and the masks.
    bake_view: Option<(ViewMode, Vec<usize>, Vec<Rc<Mask>>)>,
    views_open: bool,
    /// The practice model being worked through, and which of its steps is showing.
    practice: Option<Progress>,
    /// Creases and where things touch shaded from the view (ambient occlusion and contact
    /// shadows), not only from baked occlusion.
    occlusion: bool,
    /// Waiting for a click on the model to make a mask from the colour ID there.
    picking_id: bool,
    /// While picking: the ID under the pointer and a mask of it, shown tinted on the model.
    id_preview: Option<(u16, Rc<Mask>)>,
    /// Lettering typed in the decal popover, and how it's drawn.
    decal_text: String,
    decal_text_style: decal::TextStyle,
    /// The font lettering is set in, whether its list is open, what's typed to search it, and
    /// the installed families (read when the list first opens).
    decal_font: crate::fonts::Font,
    /// Set while a copied piece is being placed: it goes on the selected layer, not its own.
    decal_classic: bool,
    font_open: bool,
    font_filter: String,
    font_families: Option<Vec<String>>,
    /// The pattern generator or the graph edits the selected layer's fill, live, rather than
    /// making a new one; when it was last laid again.
    live_layer: bool,
    live_relaid: f64,
    /// A starter material asked for at a new age, wear or material, for this set's layer: it's
    /// drawn on a worker and laid on the layer once it's ready.
    weathering: Option<(usize, usize, materials::Starter)>,
    /// What was asked for on the way there, oldest first: whichever is drawn is laid while the
    /// newest is still drawing, so dragging shows the change as it goes.
    weathering_asked: Vec<materials::Starter>,
    /// A graph filled onto the selected layer at a new age or wear, waiting to be laid.
    graph_aged: Option<graph::Graph>,
    focus_save_name: bool,
    /// Edges marked as seams: unwrapping cuts the surface along them.
    seams: std::collections::HashSet<unwrap::Edge>,
    /// Clicking the model marks and clears seams (in the UV workspace).
    marking_seams: bool,
    /// A seam being drawn: the last point, whether it clears, and whether it has moved yet.
    seam_drag: Option<(Pos2, bool, bool)>,
    /// The last edge a seam being drawn marked, so the next joins on.
    seam_last: Option<unwrap::Edge>,
    /// How a tap or drag marks seams: one edge at a time, a whole loop, or a traced path.
    seam_way: SeamWay,
    /// A path being traced: the points on the model it passes, and whether it clears.
    seam_trace: Option<(Vec<Vec3>, bool)>,
    /// The model's edges as a graph, for loops and traces, built when first wanted.
    edge_graph: Option<(u64, Rc<unwrap::EdgeGraph>)>,
    /// Arranging UV islands in the texture view: which are picked (by island number), the
    /// islands of every triangle (made once per layout), and a drag moving the picked ones.
    arranging: bool,
    picked_islands: std::collections::HashSet<u32>,
    island_of: Option<(u64, Rc<Vec<u32>>)>,
    /// Picking points, edges or faces instead of whole islands, and what's picked.
    uv_pick: uv_edit::Pick,
    uv_picked: std::collections::BTreeSet<uv_edit::Element>,
    /// The point, edge or face under the pen (found where `island_hover_at` says).
    uv_hover: Option<uv_edit::Element>,
    /// The model's triangles in a tree for ray tests, once per layout.
    model_bvh: Option<(u64, Rc<highpoly::Bvh>)>,
    /// The layout's points, edges and faces, once per layout.
    uv_topology: Option<(u64, Rc<uv_edit::Topology>)>,
    /// Which triangles are in the active material, once per layout and material.
    uv_active: Option<(u64, usize, Rc<Vec<bool>>)>,
    /// How much each point follows a move of what's picked, worked out when the pick changes.
    uv_weights: Option<(UvWeightsKey, Rc<Vec<(u32, f32)>>)>,
    /// A move, turn or scale of what's picked, under way in the layout.
    uv_drag: Option<UvDrag>,
    /// A box being dragged out in the layout to pick what's inside it: where it started, and
    /// whether it adds (Shift) or takes away (Ctrl).
    uv_box: Option<(Pos2, Pos2, bool, bool)>,
    /// Moved points land on texel corners.
    uv_snap: bool,
    /// Soft pick, and how far it reaches, as a share of the texture's width.
    uv_soft: bool,
    uv_soft_reach: f32,
    /// Vertices of pinned UV points: Relax and Unfold leave them where they are. Unwrapping
    /// numbers the vertices afresh, so it lets them go.
    uv_pins: std::collections::HashSet<u32>,
    solve_job: Option<SolveJob>,
    /// The UV brush the layout is being worked with, if any, its size on screen and strength.
    uv_brush: Option<uv_edit::UvBrush>,
    uv_brush_size: f32,
    uv_brush_strength: f32,
    uv_brush_stroke: Option<UvBrushStroke>,
    /// Stacks to lay back together after the repack under way: each first island's triangles
    /// and its copies'.
    restack: Vec<(Vec<usize>, Vec<Vec<usize>>)>,
    /// Each triangle's neighbours on the model, made once per shape.
    model_neighbours: Option<(u64, Rc<uv_cut::Neighbours>)>,
    /// Painting faces into the pick by dragging over the model (true: taking them away).
    face_painting: Option<bool>,
    /// Triangles of stacked copies the next repack sets free (Unstack).
    unstacking: std::collections::HashSet<usize>,
    /// The repack under way moved unstacked copies out of the texture by whole two-widths.
    fold_old_uv: bool,
    /// The flat view's stand-ins for painting across seams, by layout and material.
    seam_stand_ins: Option<(u64, usize, u32, Option<SeamStandIns>)>,
    /// Where each tile of a material's texture lies on the model, so a stroke copies only the
    /// tiles it can reach: by layout, material and size.
    tile_boxes: Vec<(u64, usize, u32, TileBoxesJob)>,
    /// Each border edge's other side across its seam, made once per layout.
    uv_twins: Option<(u64, Rc<std::collections::HashMap<usize, usize>>)>,
    /// The typed turn (degrees) and scale (percent) the panel's buttons apply.
    uv_turn_by: f32,
    uv_scale_by: f32,
    /// The active material's island outlines (corner, corner, triangle), once per layout.
    island_outline: Option<(u64, usize, Rc<Vec<(u32, u32, usize)>>)>,
    /// Triangles whose islands are pinned: Unwrap and Repack leave them where they are.
    pinned: std::collections::HashSet<usize>,
    /// The UV stretch map shown by the Stretch view, and the mesh and material it's for.
    stretch_map: Option<((u64, usize), Rc<Mask>)>,
    /// The pattern generator's panel, with the settings being tried and a preview of them.
    generator: Option<generators::Generator>,
    generator_preview: Option<(generators::Generator, egui::TextureHandle)>,
    /// Material from a photo: the panel being tuned, and an Add being worked out.
    photo: crate::photo_material::State,
    /// The texture laid flat in the viewport instead of the model: where its top-left corner
    /// sits (points from the viewport's), and how many points across it is.
    flat: Option<(Vec2, f32)>,
    /// The model and its layout side by side, when they are.
    split: Option<Split>,
    /// The whole viewport, where `view` is the half worked in when the view is split.
    view_full: Rect,
    /// The island under the pen in the UV workspace, lit up on the model and the layout alike,
    /// and where the pen was when it was found.
    hover_island: Option<u32>,
    island_hover_at: Option<Pos2>,
    /// The line between the model and the layout is being dragged.
    split_dragging: bool,
    /// Each island coloured by its texel density in the UV workspace, against the model's,
    /// and the map of it, made once per layout.
    density_view: bool,
    density_map: Option<((u64, usize), Rc<Mask>)>,
    /// The density **Set density** scales picked islands to, in texels per metre.
    density_target: f32,
    /// The island picked first, which **Match density** brings the others to.
    picked_first: Option<u32>,
    /// Texels between islands when packing (none for the usual gap), and whether packing may
    /// turn islands.
    pack_padding: Option<u32>,
    keep_orientation: bool,
    /// Auto unwrap cuts where a player won't see: creases, underneath, round the back.
    hide_seams: bool,
    /// A **Pack into space** is under way, so its result says if the islands had to shrink.
    packing_into: bool,
    /// Islands are going to new UDIM tiles: per new material, the set its paint comes from,
    /// and what to say when it's done.
    tiling: Option<(Vec<usize>, String)>,
    /// How many tiles **Pack over** spreads a material's islands across.
    tiles_over: u32,
    /// The picked and hovered islands as a texture-space map, for lighting them up on the
    /// model: made again when the pick, the hover or the layout changes.
    island_tint: Option<((u64, usize, Vec<u32>, Option<u32>, Vec<usize>, Vec<usize>), Rc<Mask>)>,
    /// The floor under the model: centre, radius, and the mesh it was worked out for.
    floor: (Vec3, f32, u64),
    exposure: f32,

    /// Where the open model came from, so the export folder picker can start beside it.
    model_path: Option<PathBuf>,
    /// Asked for on the first export, then reused, so exporting again is one click.
    export_dir: Option<PathBuf>,
    /// One of [`export::SIZES`].
    export_size: u32,
    /// 16-bit height and normal maps, and the baked mesh maps too, for both exports.
    export_opts: export::ExportOptions,
    /// Materials exported at a size of their own, by name: a crate's maps smaller than a hero's.
    export_sizes: std::collections::HashMap<String, u32>,
    maps_dir: Option<PathBuf>,
    maps_preset: maps::Preset,
    /// Presets of your own (see [`maps::CustomPreset`]), and which one packs the maps now, if any.
    custom_presets: Vec<maps::CustomPreset>,
    maps_custom: Option<String>,
    preset_editor: Option<PresetEditor>,
    maps_format: maps::Format,
    /// File names, with {model}, {material} and {map} filled in.
    maps_template: String,
    /// Write the model as a .glb beside the maps.
    maps_with_model: bool,
    /// And the model as an .fbx, for Unity, Unreal and Godot's FBX import.
    maps_with_fbx: bool,
    maps_job: Option<MapsJob>,
    /// A Photoshop file being written or read.
    psd_job: Option<psd_job::PsdJob>,
    /// The Save image and Save turntable video dialog, and the render being made.
    render_out: render_out::Panel,
    export_job: Option<ExportJob>,
    /// What the last export wrote, and when.
    last_export: Option<(String, f64)>,

    /// Where Ctrl+S writes; `None` until the work is saved once.
    project_path: Option<PathBuf>,
    /// The history state as last saved (or opened). Anything else is unsaved.
    saved_state: u64,
    /// Bumped whenever different work is opened, so a save finishing late knows it's stale.
    document: u64,
    save_job: Option<SaveJob>,
    opening: Option<Opening>,
    remodeling: Option<Remodeling>,
    /// The file the open model was read from, watched for changes ("Model changed: Update?").
    model_watch: Option<bridge::ModelWatch>,
    /// Listens for models sent from Blender and the like; `None` for a command-line export.
    bridge: Option<bridge::Bridge>,
    /// Sends heard but not yet acted on, which wait while something else is opening.
    sends: Vec<bridge::Request>,
    /// `umber --export`: what to write, and how far along it is.
    cli_export: Option<CliExport>,
    /// How the last export or maps export ended, for `umber --export` to report.
    export_outcome: Option<Result<String, String>>,
    /// An HDR panorama being decoded on a worker, and whether to light with it once it's in.
    env_loading: Option<(PathBuf, bool, mpsc::Receiver<Result<image::Rgba32FImage, String>>)>,
    /// Unsaved work is copied here now and then, for the welcome card to offer after a crash.
    recovery_path: Option<PathBuf>,
    /// The history state the recovery copy holds, if one has been written.
    recovery_state: Option<u64>,
    autosave_job: Option<SaveJob>,
    /// When the history state last changed (state, time), so autosave waits for a pause.
    last_change: (u64, f64),
    last_autosave: f64,
    /// Unsaved work an earlier Umber left behind, offered on the welcome card.
    recoverable: Vec<project::Recoverable>,
    /// Waiting on "Save changes?"; the flag is set once Save is chosen and the save runs.
    pending: Option<(Pending, bool)>,
    /// The close was agreed to; let it through.
    closing: bool,
    /// The window title as last set.
    title: String,
    /// Umber's own window, so file pickers open on top of it rather than behind.
    parent: Option<Parent>,

    palette: help::Palette,
    shortcuts_open: bool,
    /// Space is down: a left drag turns the model.
    space_held: bool,
    /// Ctrl+Z is held down (`Some`), and whether a drag has happened since (then letting go doesn't
    /// undo). Huion's driver sends Ctrl+Z from a pen button, and holding it while dragging pans.
    undo_held: Option<bool>,
    /// The undo shortcut being held, which runs undo when it's let go.
    undo_key: Option<commands::Shortcut>,
    tips: help::Tips,
    /// The brush settings and pressure curve as of the last change, and when it was, so they are
    /// written to the preferences once they settle rather than every frame of a slider drag.
    brush_change: Option<((serde_json::Value, PressureCurve), f64)>,
    /// The F3 overlay and the numbers behind it.
    stats: Stats,
    /// The benchmark, while one runs (`UMBER_BENCH`).
    bench: Option<bench::Bench>,
    /// What the view drew last, for the benchmark to draw again.
    bench_frame: Option<(FrameParams, [u32; 2])>,
}

/// A high-poly model and its triangles on the GPU, for the bakes' views.
struct HighGpu {
    model: HighPoly,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

impl UmberApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_file: Option<PathBuf>) -> Self {
        // The installed fonts take a moment to read; start now so lettering doesn't wait.
        crate::fonts::warm();
        let tips = help::Tips::load();
        theme::install(&cc.egui_ctx, tips.light_theme());
        let rs = cc.wgpu_render_state.clone().expect("Umber needs the wgpu renderer");
        // The bake's pipelines take a moment to compile: on a worker now, ready when first wanted.
        let bake_kit_coming = {
            let (tx, rx) = mpsc::channel();
            let device = rs.device.clone();
            std::thread::spawn(move || {
                let _ = tx.send(bake::Kit::new(&device));
            });
            Some(rx)
        };
        let info = rs.adapter.get_info();
        log::info!("GPU: {} ({:?}, {:?})", info.name, info.backend, info.device_type);
        stats::install_gpu_timer(&rs.device, &rs.queue);
        // Running out of video memory shouldn't take the work with it: say so and carry on,
        // so it can still be saved. (wgpu's own handler ends the program.)
        rs.device.on_uncaptured_error(Arc::new(|e: wgpu::Error| match e {
            wgpu::Error::OutOfMemory { .. } => {
                log::error!("the GPU is out of memory: {e}");
                if std::env::var_os("UMBER_OOM_TRACE").is_some() { log::error!("{}", std::backtrace::Backtrace::force_capture()); }
                *GPU_TROUBLE.lock().unwrap_or_else(|p| p.into_inner()) = Some(());
            }
            other if cfg!(debug_assertions) => panic!("wgpu error: {other}"),
            other => log::error!("wgpu error: {other}"),
        }));
        let stats = Stats::new(tips.stats_open(), &info);
        cc.egui_ctx.set_zoom_factor(tips.ui_scale());
        commands::load_bindings(tips.bindings());
        let renderer = ViewportRenderer::new(&rs);
        let compositor = Compositor::new(&rs.device, &rs.queue);
        let brush_engine = BrushEngine::new(&rs.device, &rs.queue);
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            rs,
            renderer,
            camera: OrbitCamera::default(),
            cam_prefs: tips.camera(),
            nav: Nav::default(),
            camera_open: false,
            prefs_open: false,
            prefs_button: None,
            history_open: false,
            mesh: None,
            toast: None,
            toast_button: None,
            now: 0.0,
            workspace: Workspace::Paint,
            tool: Tool::Brush,
            mask_mode: false,
            renaming: None,
            mask_alone: false,
            marquee: None,
            smart_dirty: None,
            smart_last: 0.0,
            lasso: None,
            magnet: None,
            fill_drag: None,
            quick: None,
            clipboard: None,
            layer_clip: None,
            pasting: None,
            clone_from: None,
            view: (Rect::NOTHING, 1.0),
            stroke_end: None,
            brush: remembered_brush(&tips),
            looks: remembered_looks(&tips),
            looks_change: None,
            look_key: None,
            look_base: None,
            pending_look: None,
            pen: PenInput::start(cc.egui_ctx.clone()),
            pen_open: false,
            primary: remembered_dots(&tips).map_or(Color32::from_rgb(0x3b, 0x2a, 0x1a), |d| d[0]),
            secondary: remembered_dots(&tips).map_or(Color32::from_rgb(0xe8, 0xcf, 0xa4), |d| d[1]),
            colour_open: false,
            paints_tab: PaintsTab::Colour,
            ball_preview: Default::default(),
            colour_was_open: false,
            back_thumb: None,
            brush_bar_rect: Rect::NOTHING,
            rail_right: 78.0,
            compositor,
            brush_engine,
            spare_slots: Vec::new(),
            brush_texture: None,
            texture_thumbs: Vec::new(),
            previews: Vec::new(),
            previews_light: None,
            previews_this_frame: 0,
            shelf_bake: 0,
            shelf_bake_light: String::new(),
            shelf_ahead: false,
            brush_stamp: None,
            brush_grain: Grain::None,
            tip_thumbs: Vec::new(),
            grain_thumbs: Vec::new(),
            tip_open: false,
            presets_open: false,
            stencil_tex: None,
            stencil_drag: None,
            stencil_adjust: false,
            stencil_key: None,
            preset_name: String::new(),
            presets: crate::brush_preset::Library::load(),
            decal: None,
            decal_picture: None,
            decal_thumbs: Vec::new(),
            thumb_budget: (0.0, 0),
            decal_packs: decal_library::packs(),
            decal_import: None,
            decal_open: false,
            decal_ghost: None,
            thumbs_generation: 0,
            stroke: None,
            islands: None,
            faces: None,
            sets: Vec::new(),
            active_set: 0,
            history: History::default(),
            mesh_generation: 0,
            unwrap_job: None,
            uv_health: None,
            no_uv_offer_dismissed: false,
            uv_trouble: None,
            uv_trouble_job: None,
            unwrap_method: UnwrapMethod::Auto,
            planar_axis: UnwrapAxis::View,
            round_axis: UnwrapAxis::Y,
            view_mode: ViewMode::Lit,
            light_yaw: LIGHT_YAW,
            light_preset: LightPreset::Studio,
            env_path: None,
            env_on: false,
            env_blur: ENV_BLUR,
            env_background: true,
            shadow: FLOOR_SHADOW,
            turntable: false,
            turntable_centre: None,
            light_open: false,
            visibility: parts::Visibility::default(),
            shown: None,
            parts_open: false,
            part_pick: None,
            bake_thumbs: None,
            bake_pending: false,
            baking: None,
            smart_job: None,
            resizing: None,
            trash: Vec::new(),
            bake_kit: None,
            bake_kit_coming,
            high_poly: None,
            high_loading: None,
            high_reach: highpoly::DEFAULT_REACH,
            high_rays: highpoly::Rays::default(),
            high_cage: None,
            adjust_open: false,
            generator: None,
            generator_preview: None,
            photo: Default::default(),
            radial: None,
            stretch_map: None,
            seams: Default::default(),
            graph: graph::Graph::default(),
            graph_open: false,
            graph_wire: None,
            graph_preview: None,
            graph_gpu: Default::default(),
            saved_smart: smart_recipe::load(),
            pending_smart_save: None,
            smart_saving: None,
            my_materials: library::load(),
            offered_materials: Vec::new(),
            shader_live: None,
            shader_job: None,
            offered_ptex: Vec::new(),
            mm_job: None,
            cc0: cc0_browser::Browser::new(cc.egui_ctx.clone()),
            mm_open: false,
            mm_list: None,
            mm_list_job: None,
            mm_search: String::new(),
            mm_licence: String::new(),
            mm_shown: 48,
            mm_picked: None,
            mm_thumbs: Default::default(),
            mm_fetch: None,
            mm_asked: Default::default(),
            thumb_for_offer: None,
            shelf_search: String::new(),
            shelf_filter: String::new(),
            shelf_open: Default::default(),
            favourites: library::favourites(),
            retagging: None,
            save_name: None,
            placing: false,
            picking_mirror_centre: false,
            picking_id: false,
            parallax: true,
            wireframe: false,
            wire_opacity: 0.5,
            view_flash: None,
            bake_view: None,
            views_open: false,
            practice: None,
            occlusion: true,
            id_preview: None,
            decal_text: String::new(),
            decal_text_style: decal::TextStyle::Stencil,
            decal_font: crate::fonts::Font::Default,
            decal_classic: false,
            font_open: false,
            font_filter: String::new(),
            font_families: None,
            live_layer: false,
            live_relaid: 0.0,
            weathering: None,
            weathering_asked: Vec::new(),
            graph_aged: None,
            focus_save_name: false,
            marking_seams: false,
            seam_drag: None,
            seam_last: None,
            seam_way: SeamWay::Edges,
            seam_trace: None,
            edge_graph: None,
            arranging: false,
            picked_islands: Default::default(),
            island_of: None,
            uv_pick: uv_edit::Pick::Islands,
            uv_picked: Default::default(),
            uv_hover: None,
            uv_topology: None,
            model_bvh: None,
            uv_active: None,
            uv_weights: None,
            uv_drag: None,
            uv_box: None,
            uv_snap: false,
            uv_soft: false,
            uv_soft_reach: 0.08,
            uv_pins: Default::default(),
            solve_job: None,
            uv_twins: None,
            seam_stand_ins: None,
            tile_boxes: Vec::new(),
            uv_brush: None,
            uv_brush_size: 60.0,
            uv_brush_strength: 0.5,
            uv_brush_stroke: None,
            restack: Vec::new(),
            unstacking: Default::default(),
            model_neighbours: None,
            face_painting: None,
            fold_old_uv: false,
            uv_turn_by: 15.0,
            uv_scale_by: 50.0,
            island_outline: None,
            pinned: Default::default(),
            flat: None,
            split: tips.side_by_side().then_some(Split { layout: None, layout_width: 0.0, active: Pane::Model }),
            view_full: Rect::NOTHING,
            hover_island: None,
            island_hover_at: None,
            split_dragging: false,
            density_view: false,
            density_map: None,
            density_target: 512.0,
            picked_first: None,
            pack_padding: None,
            keep_orientation: false,
            hide_seams: false,
            packing_into: false,
            tiling: None,
            tiles_over: 2,
            island_tint: None,
            floor: (Vec3::ZERO, 1.0, u64::MAX),
            exposure: 1.0,
            model_path: None,
            // Scripted captures set this, since a folder picker would open on the real desktop.
            export_dir: std::env::var_os("UMBER_EXPORT_DIR").map(PathBuf::from),
            export_size: 2048,
            export_opts: export::ExportOptions::default(),
            export_sizes: Default::default(),
            maps_dir: None,
            maps_preset: maps::Preset::Godot,
            custom_presets: maps::load_custom(),
            maps_custom: None,
            preset_editor: None,
            maps_format: maps::Format::Png,
            maps_template: maps::DEFAULT_TEMPLATE.to_owned(),
            maps_with_model: true,
            maps_with_fbx: true,
            maps_job: None,
            psd_job: None,
            render_out: render_out::Panel::default(),
            export_job: None,
            last_export: None,
            project_path: None,
            saved_state: 0,
            document: 0,
            save_job: None,
            opening: None,
            remodeling: None,
            model_watch: None,
            bridge: bridge::Bridge::start(&cc.egui_ctx),
            sends: Vec::new(),
            cli_export: None,
            export_outcome: None,
            env_loading: None,
            recovery_path: None,
            recovery_state: None,
            autosave_job: None,
            last_change: (0, 0.0),
            last_autosave: f64::NEG_INFINITY,
            recoverable: project::recoverable(),
            pending: None,
            closing: false,
            title: String::new(),
            parent: None,
            palette: help::Palette::default(),
            shortcuts_open: false,
            space_held: false,
            undo_held: None,
            undo_key: None,
            tips,
            brush_change: None,
            stats,
            bench: None,
            bench_frame: None,
        };
        project::sweep_recovery_dir();
        crate::disk_cache::sweep();
        // The last session's brush may paint with a texture; load it, or fall back to colour.
        app.sync_brush_texture();
        // Lit by the Studio HDRI that comes with Umber to start with, and shown behind the
        // model; the light rigs are a tap away in Lighting, and a project brings its own.
        if let Some(studio) = bundled_environments().map(|d| d.join("studio.hdr")).filter(|p| p.is_file()) {
            app.load_environment(&studio, true);
        }
        // UMBER_BENCH: a timed, scripted session that opens the model itself.
        app.bench = bench::Bench::from_env(initial_file.clone());
        if let Some(path) = initial_file.filter(|_| app.bench.is_none()) {
            // A shared material opened with Umber is offered to your materials over the cube.
            if library::is_material_file(&path) || material_maker::is_ptex(&path) {
                app.offer_material(&path);
            } else {
                app.open_now(&path);
            }
        }
        app
    }

    fn set_mesh(&mut self, mesh: Mesh) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let sets = mesh
            .materials
            .iter()
            .map(|m| {
                let mut set = self.compositor.new_set(device, queue, m, texset::size());
                // A model with no texture of its own opens with an empty paint layer chosen, so
                // the first stroke paints rather than landing on the fill layer.
                if !set.layers.iter().any(|l| l.kind == LayerKind::Paint) {
                    set.layers.push(Layer::paint(device, "Paint layer 1", set.size));
                    set.selected = set.layers.len() - 1;
                    set.committed = set.layers.clone();
                }
                set
            })
            .collect();
        self.install(mesh, sets);
        // The tiles of a UDIM model are one material to paint: they share a stack.
        for g in tiles::joinable(&self.sets) {
            if tiles::stacks_match(&self.sets, &g) {
                self.join_tiles(&g);
            }
        }
    }

    /// Join every group of UDIM tiles that opened as separate materials and has the same layers in
    /// each, and say what couldn't be.
    fn join_waiting_tiles(&mut self) {
        let (mut joined, mut apart) = (Vec::new(), Vec::new());
        for g in tiles::joinable(&self.sets) {
            let base = tiles::parts(&self.sets[g[0]].name).map_or_else(String::new, |(b, _)| b.to_owned());
            if tiles::stacks_match(&self.sets, &g) {
                self.join_tiles(&g);
                joined.push(base);
            } else {
                apart.push(base);
            }
        }
        let list = |v: &[String]| v.join(", ");
        self.toast = Some((
            match (joined.is_empty(), apart.is_empty()) {
                (false, true) => format!("Joined the tiles of {}: each is one material now, with one stack of layers.", list(&joined)),
                (false, false) => format!("Joined the tiles of {}. {} have different layers in each tile, so they stay apart: give every tile the same layers (same names, same order), then join them.", list(&joined), list(&apart)),
                (true, false) => format!("{} have different layers in each tile, so they stay apart: give every tile the same layers (same names, same order), then join them.", list(&apart)),
                (true, true) => "No UDIM tiles are waiting to be joined.".into(),
            },
            self.now,
        ));
    }

    /// Make these tiles of one material share a stack: the first one's layers become the
    /// layers of all, the others keeping their own pixels.
    fn join_tiles(&mut self, members: &[usize]) {
        for &m in members {
            self.sets[m].joined = true;
        }
        tiles::relink(&mut self.sets, members);
    }

    /// Make this the open work: a model with its texture sets, nothing to undo, nothing unsaved.
    /// Anything half done at the old sizes is dropped: after opening work or changing sizes.
    fn rebuild_for_size(&mut self) {
        self.stroke = None;
        self.decal = None;
        self.quick = None;
        self.stretch_map = None;
    }

    /// `set` with every layer and mask resampled to `n` texels a side. Its selection and bakes
    /// go, since they belong to the old size.
    fn resized_set(&self, set: &TextureSet, n: u32, made: &std::cell::RefCell<Vec<[wgpu::Texture; 3]>>) -> TextureSet {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let layers: Vec<Layer> = set
            .layers
            .iter()
            .map(|l| {
                let mut nl = l.clone();
                if let Some(px) = l.raster() {
                    // Made on a worker ahead of time if there are some, else now.
                    let fresh = match made.borrow_mut().pop() {
                        Some(textures) => texset::PaintPixels::from_textures(textures),
                        None => texset::PaintPixels::new(device, n),
                    };
                    if px.extras().is_some() {
                        fresh.ensure_extras_like(device, px);
                    }
                    for ((from, _), (to, _)) in px.textures().into_iter().zip(fresh.textures()) {
                        texset::resample(device, queue, from, to);
                    }
                    nl.set_pixels(Some(Rc::new(fresh)));
                } else if let Some(lazy) = l.lazy_resized(n) {
                    // A fill laid from its settings has nothing to resample: it is laid again at the new size.
                    nl.px = lazy;
                }
                if let Some(m) = &l.mask {
                    let fresh = Mask::blank(device, n);
                    texset::resample(device, queue, &m.texture, &fresh.texture);
                    nl.mask = Some(Rc::new(fresh));
                }
                nl
            })
            .collect();
        let mut resized = self.compositor.set_with(device, set.name.clone(), layers, set.selected, n);
        resized.imported = set.imported.as_ref().map(|i| Rc::new(i.resampled(device, queue, n)));
        resized
    }

    /// Change the texture size of the whole work: every material's layers and masks are
    /// resampled to it. Undo, selections and bakes start afresh, since they belong to the old
    /// sizes.
    fn change_texture_size(&mut self, n: u32) {
        if self.mesh.is_none() || (n == texset::size() && self.sets.iter().all(|s| s.size == n)) {
            texset::set_size(n);
            return;
        }
        texset::set_size(n);
        let all: Vec<usize> = (0..self.sets.len()).collect();
        let heavy = if n >= 8192 { " At 8K each paint layer takes about 1 GB of video memory." } else { "" };
        self.start_resize(all, n, format!("Textures are now {n} px.{heavy}"));
    }

    /// Make the new layers' textures on a worker (about 3 ms a layer at 4K, which would hold
    /// the screen up), then resize `which` sets to `n` once they're in and say `done`.
    fn start_resize(&mut self, which: Vec<usize>, n: u32, done: String) {
        let layers = which.iter().filter_map(|&i| self.sets.get(i)).flat_map(|s| &s.layers).filter(|l| l.raster().is_some()).count();
        let (tx, rx) = mpsc::channel();
        let device = self.rs.device.clone();
        std::thread::spawn(move || {
            let made: Vec<[wgpu::Texture; 3]> = (0..layers)
                .map(|_| {
                    let t = texset::PaintPixels::textures_for(&device, n);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    t
                })
                .collect();
            let _ = tx.send(made);
        });
        self.resizing = Some(Resizing { which, n, done, document: self.document, made: rx });
    }

    /// Finish a resize once its textures are made.
    fn poll_resize(&mut self) {
        let Some(r) = &self.resizing else { return };
        if r.document != self.document {
            self.resizing = None;
            return;
        }
        self.ctx.request_repaint();
        let made = match r.made.try_recv() {
            Ok(made) => made,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        let Some(r) = self.resizing.take() else { return };
        self.resize_sets_with(&r.which, r.n, made);
        self.toast = Some((r.done, self.now));
    }

    /// Change one material's texture size, so a small prop can paint at 512 beside a hero at
    /// 4K. Undo starts afresh.
    fn change_material_size(&mut self, set: usize, n: u32) {
        let Some(name) = self.sets.get(set).filter(|s| s.size != n).map(|s| s.name.clone()) else { return };
        self.start_resize(vec![set], n, format!("{name} is now {n} px."));
    }

    fn resize_sets_with(&mut self, which: &[usize], n: u32, made: Vec<[wgpu::Texture; 3]>) {
        let made = std::cell::RefCell::new(made);
        self.set_down_decal();
        self.end_stroke();
        self.rebuild_for_size();
        let mut sets = std::mem::take(&mut self.sets);
        for &i in which {
            if let Some(slot) = sets.get_mut(i) {
                // A stand-in for the moment, as small as a set can be.
                let old = std::mem::replace(slot, self.compositor.set_with(&self.rs.device, String::new(), Vec::new(), 0, 1));
                let resized = self.resized_set(&old, n, &made);
                self.trash.push(Box::new(old));
                *slot = resized;
            }
        }
        self.sets = sets;
        let steps = self.history.clear_keeping();
        self.trash.extend(steps.into_iter().map(|c| Box::new(c) as Box<dyn std::any::Any>));
        self.mesh_to_gpu(false, false);
    }

    /// Let go of one piece of old work (a set's layers, an undo step), so dropping a lot of it
    /// never holds a frame up.
    fn take_out_trash(&mut self) {
        if self.trash.pop().is_some() && !self.trash.is_empty() {
            self.ctx.request_repaint();
        }
    }

    fn install(&mut self, mesh: Mesh, sets: Vec<TextureSet>) {
        self.seams.clear();
        self.pinned.clear();
        self.uv_pins.clear();
        self.picked_islands.clear();
        self.uv_picked.clear();
        self.uv_drag = None;
        self.uv_box = None;
        self.marking_seams = false;
        if self.stroke.take().is_some() {
            self.brush_engine.end(&self.rs.device, &self.rs.queue);
        }
        if let Some(job) = self.unwrap_job.take() {
            job.progress.cancel();
        }
        // The old work is let go of a piece a frame: at once, its undo steps alone hold the
        // frame a project opens in up for about 30 ms.
        let old = std::mem::replace(&mut self.sets, sets);
        self.trash.extend(old.into_iter().map(|s| Box::new(s) as Box<dyn std::any::Any>));
        self.active_set = 0;
        let steps = self.history.clear_keeping();
        self.trash.extend(steps.into_iter().map(|c| Box::new(c) as Box<dyn std::any::Any>));
        self.saved_state = self.history.state();
        self.last_change = (self.saved_state, self.now);
        self.document += 1;
        self.project_path = None;
        self.recovery_path = None;
        self.recovery_state = None;
        self.model_path = None;
        self.last_export = None;
        let (center, radius) = mesh.bounding_sphere();
        self.turntable_centre = None;
        self.camera = OrbitCamera::default();
        self.camera.frame(center, radius);
        self.nav = Nav::default();
        if !mesh.has_uvs {
            self.view_mode = ViewMode::UvCheck;
        }
        self.no_uv_offer_dismissed = false;
        self.high_poly = None;
        self.high_cage = None;
        self.high_loading = None;
        self.visibility.show_all();
        self.stroke_end = None;
        self.mesh = Some(Arc::new(mesh));
        self.check_uv_trouble();
        self.mesh_to_gpu(false, false);
    }

    /// Work out [`Self::uv_trouble`] for the model as it is now, on a worker; until it's in,
    /// there's none.
    fn check_uv_trouble(&mut self) {
        self.uv_trouble = None;
        self.uv_trouble_job = None;
        let Some(mesh) = self.mesh.clone() else { return };
        let (tx, rx) = mpsc::channel();
        let weak = Arc::downgrade(&mesh);
        let ctx = self.ctx.clone();
        let spawned = std::thread::Builder::new().name("uv check".into()).spawn(move || {
            let _ = tx.send(uv_trouble(&mesh));
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            self.uv_trouble_job = Some((weak, rx));
        }
    }

    fn poll_uv_trouble(&mut self) {
        let Some((asked, rx)) = &self.uv_trouble_job else { return };
        let Ok(trouble) = rx.try_recv() else { return };
        // Only for the model it was asked of: one changed since works it out again.
        if self.mesh.as_ref().is_some_and(|m| std::sync::Weak::ptr_eq(asked, &Arc::downgrade(m))) {
            self.uv_trouble = trouble;
        }
        self.uv_trouble_job = None;
    }

    /// Upload the current mesh and work out each set's UV islands again.
    /// Put the mesh on the GPU after it changed. `same_shape` says only its UVs did, so what was
    /// worked out from the shape alone (the model's ray tree and edge graph) carries over instead
    /// of being made again, and `by_hand` that whole points moved, so the layout's points and
    /// edges carry over too: at a million triangles that is about 1.7 s a hand edit doesn't spend.
    fn mesh_to_gpu(&mut self, same_shape: bool, by_hand: bool) {
        let Some(mesh) = &self.mesh else { return };
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        self.renderer.set_mesh(&self.rs, mesh, &self.sets);
        self.visibility.trim(mesh);
        let (shown, drawn) = visibility_views(&self.visibility, mesh);
        self.shown = shown;
        self.renderer.set_drawn(drawn);
        // Which island each vertex is on, so filters keep to the island they're on.
        let island_ids = egui_wgpu::wgpu::util::DeviceExt::create_buffer_init(
            device,
            &egui_wgpu::wgpu::util::BufferInitDescriptor {
                label: Some("uv island numbers"),
                contents: bytemuck::cast_slice(&mesh.uv_island_of_vertices()),
                usage: egui_wgpu::wgpu::BufferUsages::VERTEX,
            },
        );
        for (i, set) in self.sets.iter_mut().enumerate() {
            if let Some(draw) = self.renderer.mesh_draw(i) {
                self.compositor.set_islands(device, queue, set, draw.vertices, &island_ids, draw.indices, &draw.ranges);
            }
        }
        self.islands = None;
        self.faces = None;
        self.uv_health = None;
        let was = self.mesh_generation;
        self.mesh_generation += 1;
        if !same_shape {
            return;
        }
        let now = self.mesh_generation;
        for generation in [self.model_bvh.as_mut().map(|b| &mut b.0), self.edge_graph.as_mut().map(|g| &mut g.0), self.model_neighbours.as_mut().map(|n| &mut n.0)].into_iter().flatten() {
            if *generation == was {
                *generation = now;
            }
        }
        if let Some((generation, topo)) = self.uv_topology.take()
            && by_hand
            && generation == was
            && let Ok(topo) = Rc::try_unwrap(topo)
            && let Some(islands) = self.islands()
            && let Some(mesh) = self.mesh.as_ref()
            && let Some(topo) = topo.carried_to(mesh, &islands)
        {
            self.uv_topology = Some((now, Rc::new(topo)));
        }
    }

    // ---------------------------------------------------------------- unwrap

    fn start_unwrap(&mut self, mode: unwrap::Mode) {
        self.start_unwrap_pinned(mode, self.pinned.clone(), false);
    }

    /// Lay the picked islands out again in the space the rest leave, without moving the rest.
    fn pack_into_space(&mut self) {
        let picked: std::collections::HashSet<usize> = self.picked_triangles().into_iter().collect();
        let Some(mesh) = self.mesh.as_ref() else { return };
        if picked.is_empty() {
            return;
        }
        let pinned = (0..mesh.triangle_count()).filter(|t| !picked.contains(t) || self.pinned.contains(t)).collect();
        self.start_unwrap_pinned(unwrap::Mode::Repack, pinned, true);
    }

    /// The picked islands, and their paint on every layer, to a new UDIM tile of their own:
    /// a new material and texture set ("Body 1002"), packed to fill it.
    fn move_to_new_tile(&mut self) {
        let picked = self.picked_triangles();
        if picked.is_empty() {
            return;
        }
        let n = picked.len();
        let islands = self.picked_islands.len();
        self.start_tiles(vec![picked], false, move |names| {
            format!("Moved {islands} island{} ({n} triangles) to {}, a texture set of its own.", if islands == 1 { "" } else { "s" }, names.join(", "))
        });
    }

    /// The material's islands shared out over `tiles_over` UDIM tiles, about the same surface
    /// on each, each tile packed to fill its own texture set.
    fn pack_over_tiles(&mut self) {
        let n = self.tiles_over.clamp(2, 10) as usize;
        let Some(islands) = self.islands() else { return };
        let Some(draw) = self.renderer.mesh_draw(self.active_set) else { return };
        let tris: Vec<usize> = draw.ranges.iter().flat_map(|r| (r.start / 3) as usize..(r.end / 3) as usize).collect();
        let Some(mesh) = self.mesh.as_ref() else { return };
        let mut groups = udim::share_out(mesh, &tris, &islands, n);
        // The first share stays in this material's own tile.
        groups.remove(0);
        groups.retain(|g| !g.is_empty());
        if groups.is_empty() {
            self.toast = Some(("There's only one island, so there's nothing to share out.".into(), self.now));
            return;
        }
        let total = groups.len() + 1;
        self.start_tiles(groups, true, move |names| {
            let (list, are) = match names {
                [one] => (one.clone(), "is"),
                [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "are"),
                [] => (String::new(), "are"),
            };
            format!("Packed over {total} tiles: {list} {are} new, each a texture set of its own.")
        });
    }

    /// Move each group of the active material's triangles to a new tile and pack the new ones
    /// (and with `repack_here`, this material too), leaving every other material where it is.
    fn start_tiles(&mut self, groups: Vec<Vec<usize>>, repack_here: bool, say: impl FnOnce(&[String]) -> String) {
        if self.unwrap_job.is_some() {
            return;
        }
        let Some(mut mesh) = self.mesh.as_deref().cloned() else { return };
        let material = self.active_set;
        let made = udim::move_to_new_tiles(&mut mesh, material, &groups);
        if made.is_empty() {
            return;
        }
        let names: Vec<String> = made.iter().map(|&m| mesh.materials[m].name.clone()).collect();
        let repack: std::collections::HashSet<usize> = made.iter().copied().chain(repack_here.then_some(material)).collect();
        let pinned = mesh.submeshes.iter().filter(|s| !repack.contains(&s.material)).flat_map(|s| (s.index_start / 3) as usize..((s.index_start + s.index_count) / 3) as usize).collect();
        self.end_stroke();
        self.restack.clear();
        self.unstacking.clear();
        self.fold_old_uv = false;
        self.packing_into = false;
        self.tiling = Some((made.iter().map(|_| material).collect(), say(&names)));
        let mut sizes: Vec<u32> = self.sets.iter().map(|s| s.size).collect();
        let size = sizes.get(material).copied().unwrap_or_else(texset::size);
        sizes.extend(made.iter().map(|_| size));
        let packing = unwrap::Packing { padding: self.pack_padding, sizes, keep_orientation: self.keep_orientation, keep_scale: false, riders: Default::default() };
        let progress = unwrap::Progress::default();
        let (send, result) = mpsc::channel();
        let worker = progress.clone();
        let seams = self.seams.clone();
        let mode = unwrap::Mode::Repack;
        std::thread::spawn(move || {
            let _ = send.send(unwrap::run_packed(&mesh, mode, &worker, &seams, &pinned, &packing));
        });
        self.unwrap_job = Some(UnwrapJob { mode, progress, result, generation: self.mesh_generation });
    }

    /// With `keep_scale`, what isn't pinned keeps its size and fits into the gaps by shape.
    fn start_unwrap_pinned(&mut self, mode: unwrap::Mode, pinned: std::collections::HashSet<usize>, keep_scale: bool) {
        if self.unwrap_job.is_some() {
            return;
        }
        let Some(mut mesh) = self.mesh.as_deref().cloned() else { return };
        self.end_stroke();
        let progress = unwrap::Progress::default();
        let (send, result) = mpsc::channel();
        let worker = progress.clone();
        let seams = self.seams.clone();
        // A full repack keeps stacks: the stacked copies sit out of the packing and are laid
        // back over their islands after.
        self.restack = if mode == unwrap::Mode::Repack && !keep_scale { self.stacks() } else { Vec::new() };
        // Unstack: its copies go free.
        let free = std::mem::take(&mut self.unstacking);
        for (_, members) in &mut self.restack {
            members.retain(|m| !m.iter().any(|t| free.contains(t)));
        }
        self.restack.retain(|(_, members)| !members.is_empty());
        // Copies set free are each moved out of the texture by a whole two widths first, so
        // the packer sees them apart from the island they sat on; the paint is read back from
        // where they were (see apply_unwrap).
        self.fold_old_uv = !free.is_empty();
        if let Some(islands) = self.islands().filter(|_| !free.is_empty()) {
            let mut order: Vec<u32> = free.iter().map(|&t| islands[t]).collect();
            order.sort_unstable();
            order.dedup();
            let mut moved = std::collections::HashSet::new();
            for &t in &free {
                let k = order.binary_search(&islands[t]).unwrap_or(0) as f32;
                for c in 0..3 {
                    let v = mesh.indices[t * 3 + c] as usize;
                    if moved.insert(v) {
                        mesh.vertices[v].uv[0] += 2.0 * (k + 1.0);
                    }
                }
            }
        }
        let riders = self.restack.iter().flat_map(|(_, members)| members.iter().flatten().copied()).collect();
        let packing = unwrap::Packing { padding: self.pack_padding, sizes: self.sets.iter().map(|s| s.size).collect(), keep_orientation: self.keep_orientation, keep_scale, riders };
        self.packing_into = keep_scale;
        std::thread::spawn(move || {
            let _ = send.send(unwrap::run_packed(&mesh, mode, &worker, &seams, &pinned, &packing));
        });
        self.unwrap_job = Some(UnwrapJob { mode, progress, result, generation: self.mesh_generation });
    }

    /// The unwrap the UV panel's choices add up to, looking from the camera as it is now.
    fn chosen_unwrap(&self) -> unwrap::Mode {
        use unwrap::Projection;
        let round = self.round_axis.vector();
        let projection = match self.unwrap_method {
            UnwrapMethod::Auto if self.hide_seams => {
                // The back is away from where you're looking now.
                let front = (self.camera.eye() - self.camera.target).normalize_or_zero();
                return unwrap::Mode::Hidden(crate::uv_hide::Hints { up: Vec3::Y, front: (front != Vec3::ZERO).then_some(front) });
            }
            UnwrapMethod::Auto => return unwrap::Mode::Unwrap,
            UnwrapMethod::Planar if self.planar_axis == UnwrapAxis::View => {
                let view = self.camera.view();
                let up = Vec3::new(view.x_axis.y, view.y_axis.y, view.z_axis.y);
                Projection::Planar { dir: (self.camera.eye() - self.camera.target).normalize_or(Vec3::Z), up }
            }
            UnwrapMethod::Planar => {
                let dir = self.planar_axis.vector();
                // Looking down from above, the front of the model is at the bottom.
                let up = if self.planar_axis == UnwrapAxis::Y { Vec3::NEG_Z } else { Vec3::Y };
                Projection::Planar { dir, up }
            }
            UnwrapMethod::Box => Projection::Box,
            UnwrapMethod::Cylinder => Projection::Cylinder { axis: round },
            UnwrapMethod::Sphere => Projection::Sphere { axis: round },
        };
        unwrap::Mode::Project(projection)
    }

    fn poll_unwrap(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.unwrap_job else { return };
        let outcome = match job.result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("The unwrap stopped unexpectedly")),
        };
        let job = self.unwrap_job.take().expect("checked above");
        match outcome {
            Ok(done) if job.generation == self.mesh_generation => self.apply_unwrap(done, job.mode),
            Ok(_) => {}
            Err(_) if job.progress.is_cancelled() => {}
            Err(e) => {
                log::error!("{e:#}");
                self.toast = Some((format!("{e:#}"), self.now));
            }
        }
    }

    /// Swap in the new layout, carry every layer's paint over to it, and make the whole
    /// thing one undo step.
    fn apply_unwrap(&mut self, done: unwrap::Unwrapped, mode: unwrap::Mode) {
        let what = format!("{} {}.", mode.done(), self.mesh.as_ref().map_or("", |m| m.name.as_str()));
        // Islands are numbered afresh in a new layout: keep the same triangles picked.
        let picked = self.picked_triangles();
        let first = self.picked_first.and_then(|f| self.islands().and_then(|i| picked.iter().copied().find(|t| i[*t] == f)));
        let size = self.sets.get(self.active_set).map_or_else(texset::size, |s| s.size) as f32;
        let before = std::mem::take(&mut self.packing_into).then_some(()).filter(|_| !picked.is_empty()).and_then(|_| self.mesh.as_ref().map(|m| unwrap::density_of(m, picked.iter().copied())));
        let mut done = done;
        if std::mem::take(&mut self.fold_old_uv) {
            for uv in &mut done.old_uv {
                if uv[0] >= 1.5 {
                    uv[0] -= 2.0 * (uv[0] / 2.0).floor();
                }
            }
        }
        let tiling = self.tiling.take();
        if mode == unwrap::Mode::Repack {
            for (lead, members) in std::mem::take(&mut self.restack) {
                for m in &members {
                    uv_stack::lay_over(&mut done.mesh, &mut done.old_uv, &lead, m);
                }
            }
            mesh::compute_tangents(&mut done.mesh.vertices, &done.mesh.indices);
        }
        match tiling {
            Some((sources, said)) => self.apply_layout_from(done, said, false, sources),
            None => self.apply_layout(done, what, false),
        }
        if let Some(islands) = self.islands() {
            self.picked_islands = picked.iter().filter_map(|t| islands.get(*t).copied()).collect();
            self.picked_first = first.and_then(|t| islands.get(t).copied());
        }
        if let (Some(before), Some(mesh)) = (before, self.mesh.as_ref()) {
            let after = unwrap::density_of(mesh, picked.iter().copied());
            if after < before * 0.97 {
                self.toast = Some((
                    format!(
                        "There wasn't room at {} px/m, so it went in at {} px/m. Repack makes room for everything at once. Ctrl+Z puts it back.",
                        (before * size).round(),
                        (after * size).round()
                    ),
                    self.now,
                ));
            }
        }
    }

    /// Put in new UVs, carrying the paint along to them, as one undo step, and say `what`.
    /// `by_hand`: points were moved, turned or scaled, none joined or split apart.
    fn apply_layout(&mut self, done: unwrap::Unwrapped, what: String, by_hand: bool) {
        self.apply_layout_from(done, what, by_hand, Vec::new());
    }

    /// [`Self::apply_layout`] for a layout with more materials than there are sets (islands
    /// gone to new UDIM tiles): `sources` gives, for each material past the old ones, the set
    /// whose stack and paint it starts from.
    fn apply_layout_from(&mut self, done: unwrap::Unwrapped, what: String, by_hand: bool, sources: Vec<usize>) {
        self.end_stroke();
        self.record_stack_changes();
        let Some(old) = self.mesh.replace(Arc::new(done.mesh)).map(Arc::unwrap_or_clone) else { return };
        self.uv_trouble = None;
        self.uv_trouble_job = None;
        let mesh = self.mesh.as_ref().expect("just set");
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        // Paint only moves when it had somewhere to be: without UVs every texel sat at 0,0.
        let carry = old.has_uvs;
        // The new tiles' sets, empty for the moment, so the renderer has one per material.
        let kept = self.sets.len();
        for (k, &from) in sources.iter().enumerate() {
            let size = self.sets.get(from).map_or_else(texset::size, |s| s.size);
            let name = mesh.materials.get(kept + k).map_or_else(String::new, |m| m.name.clone());
            let mut set = self.compositor.set_with(device, name, Vec::new(), 0, size);
            set.baked_ao = self.sets.get(from).is_some_and(|s| s.baked_ao);
            set.glass = self.sets.get(from).map_or_else(Default::default, |s| s.glass);
            self.sets.push(set);
        }
        for (set, material) in self.sets.iter_mut().zip(&mesh.materials) {
            if set.name != material.name {
                if let Some(n) = self.export_sizes.remove(&set.name) {
                    self.export_sizes.insert(material.name.clone(), n);
                }
                set.name.clone_from(&material.name);
            }
        }
        self.renderer.set_mesh(&self.rs, mesh, &self.sets);
        let pairs: Vec<[f32; 4]> =
            mesh.vertices.iter().zip(&done.old_uv).map(|(v, o)| [v.uv[0], v.uv[1], o[0], o[1]]).collect();
        let uvs = device.create_buffer_init(&egui_wgpu::wgpu::util::BufferInitDescriptor {
            label: Some("new and old uvs"),
            contents: bytemuck::cast_slice(&pairs),
            usage: egui_wgpu::wgpu::BufferUsages::VERTEX,
        });
        // Every stack is moved before any is swapped in: a new tile reads its paint from the
        // old layout of the set it came off.
        let from = |i: usize| if i < kept { i } else { sources[i - kept] };
        let moved: Vec<(Vec<Layer>, usize)> = (0..self.sets.len())
            .map(|i| {
                let src = &self.sets[from(i)];
                let layers = match (carry, self.renderer.mesh_draw(i)) {
                    (true, Some(draw)) => self.compositor.transfer(device, queue, src, &uvs, draw.indices, &draw.ranges),
                    _ => src.layers.clone(),
                };
                (layers, src.selected)
            })
            .collect();
        let mut stacks = Vec::with_capacity(kept);
        for (i, (set, (layers, selected))) in self.sets.iter_mut().zip(moved).enumerate() {
            let before = std::mem::replace(&mut set.layers, layers);
            if i < kept {
                stacks.push((before, set.selected));
            }
            set.selected = selected.min(set.layers.len().saturating_sub(1));
            set.committed = set.layers.clone();
            set.touch();
            set.selection = None;
            set.bakes = None;
            set.imported = None;
        }
        // A tile made from a tile that shares its material's stack shares it too, with the
        // layers it was copied from; tiles that have just been named for one material (Body
        // 1001, Body 1002) are joined as models with UDIM tiles open.
        for (i, &src) in sources.iter().enumerate() {
            let joined = self.sets.get(src).is_some_and(|s| s.joined);
            if let Some(set) = self.sets.get_mut(kept + i) {
                set.joined = joined;
            }
        }
        for g in tiles::joinable(&self.sets) {
            if g.iter().any(|&i| i >= kept) && tiles::stacks_match(&self.sets, &g) {
                self.join_tiles(&g);
            }
        }
        let same_shape = old.same_shape(self.mesh.as_ref().expect("just set"));
        let keeps = old.keeps_vertices(self.mesh.as_ref().expect("just set"));
        self.keep_pins(keeps);
        self.history.push(Change::Mesh { mesh: Box::new(old), stacks, by_hand, tail: Vec::new() });
        self.mesh_to_gpu(same_shape, by_hand);
        // Smart masks read the bakes, so a changed model bakes again and they follow it.
        if self.sets.iter().any(|s| s.layers.iter().any(|l| l.smart.is_some())) {
            self.bake_pending = true;
        }
        let moved = if carry { " Paint moved with it; Ctrl+Z puts it back." } else { "" };
        self.toast = Some((format!("{what}{moved}"), self.now));
    }

    // ---------------------------------------------------------------- export

    fn export_plan(&self, dir: &Path) -> Option<export::Plan> {
        let mesh = self.mesh.as_ref()?;
        let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
        let mut plan = export::Plan::new(dir, &mesh.name, &names);
        plan.tonemap = self.export_opts.tonemap;
        Some(plan)
    }

    /// The size a material's maps are exported at: its own, or the one for everything, and
    /// never more than it's painted at.
    /// The size `material`'s maps export at: no more than it was painted at, unless a live
    /// material shows on it, which bakes sharp at any size.
    fn size_for(&self, material: &str) -> u32 {
        let set = self.sets.iter().find(|s| s.name == material);
        let most = match set {
            Some(s) if s.is_live() => u32::MAX,
            Some(s) => s.size,
            None => texset::size(),
        };
        self.export_sizes.get(material).copied().unwrap_or(self.export_size).min(most)
    }

    /// Each set's maps at the size it exports at, baked when that is more than it has.
    fn export_sources(&self) -> Vec<(texset::SetTextures, u32)> {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        self.sets
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let size = self.size_for(&s.name);
                match (size > s.size).then(|| self.renderer.bake_live(device, queue, i, s, size)).flatten() {
                    Some(baked) => (baked, size),
                    None => (s.maps(), size.min(s.size)),
                }
            })
            .collect()
    }

    /// For each material, whether it is a UDIM tile that shares a stack with its material's others.
    fn joined_flags(&self) -> Vec<bool> {
        self.sets.iter().map(|s| s.joined).collect()
    }

    fn maps_plan(&self, dir: &Path) -> Option<maps::Plan> {
        let mesh = self.mesh.as_ref()?;
        let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
        let mut plan = maps::Plan::with_tiles(dir, &self.maps_template, &mesh.name, &names, &self.pack_maps(), self.maps_format, &self.joined_flags());
        (plan.deep, plan.with_baked) = (self.export_opts.deep, self.export_opts.baked);
        Some(plan)
    }

    /// What each set's bakes hold, copied for a worker thread to write, when they're asked for.
    fn export_bakes(&self) -> Vec<Option<export::BakeSource>> {
        self.sets.iter().map(|s| s.bakes.as_deref().filter(|_| self.export_opts.baked).map(export::BakeSource::of)).collect()
    }

    /// Texture maps on their own: ask where each time (starting at the last place), then read
    /// the maps back and write them on a worker thread.
    fn export_maps(&mut self) {
        if self.maps_job.is_some() || self.mesh.is_none() {
            return;
        }
        let start = self.maps_dir.clone().or_else(|| self.export_dir.clone()).or_else(|| self.model_path.as_ref().and_then(|p| p.parent().map(Path::to_owned)));
        let mut dialog = self.dialog().set_title(format!("Export {} maps to which folder?", self.pack_name()));
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        let dir = match std::env::var_os("UMBER_MAPS_DIR") {
            Some(d) => PathBuf::from(d),
            None => match dialog.pick_folder() {
                Some(d) => d,
                None => return,
            },
        };
        self.export_maps_to(dir);
    }

    /// Write the maps to `dir`.
    fn export_maps_to(&mut self, dir: PathBuf) {
        if self.maps_job.is_some() || self.mesh.is_none() {
            return;
        }
        self.maps_dir = Some(dir.clone());
        let Some(plan) = self.maps_plan(&dir) else { return };
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        for set in &mut self.sets {
            self.compositor.update(device, queue, set);
        }
        // Read back on the worker, as Export to Godot does: at 4K the three maps of one material
        // took 160 ms to come back, at 8K 675 ms, all of it with the window standing still.
        let sources = self.export_sources();
        let (bakes, deep) = (self.export_bakes(), self.export_opts.deep);
        // The model too, as a .glb with the maps inside, for engines that take glTF.
        // Tiles that share a stack leave as they are in UDIM space: their UVs 1001 is 0 to 1, 1002
        // 1 to 2, and the tiles one material, wearing the first tile's maps (every tile's maps are
        // written beside it, numbered). Blender, Unreal and the film tools read it so; Godot has no
        // UDIMs, so Export to Godot keeps a material to each tile.
        let joined = self.joined_flags();
        let exchanged = self.mesh.as_ref().map(|mesh| tiles::true_udims(mesh, &joined));
        let model = match (self.maps_with_model, &exchanged) {
            (true, Some((mesh, stand_for))) => Some((mesh.clone(), stand_for.clone())),
            _ => None,
        };
        // The FBX points each material at its colour and normal maps among the files written.
        let fbx = match (self.maps_with_fbx, &exchanged) {
            (true, Some((mesh, stand_for))) => {
                let maps: Vec<fbx::MaterialMaps> = stand_for
                    .iter()
                    .map(|&i| {
                        let mine = || plan.files.iter().filter(move |(set, ..)| *set == i);
                        fbx::MaterialMaps {
                            colour: mine().find(|(_, spec, _)| spec.srgb).map(|(.., f)| f.clone()),
                            normal: mine().find(|(_, spec, _)| spec.name.eq_ignore_ascii_case("normal")).map(|(.., f)| f.clone()),
                        }
                    })
                    .collect();
                let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
                let file = Path::new(&export::Plan::new(&dir, &mesh.name, &names).glb).with_extension("fbx");
                let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                Some((mesh.clone(), dir.join(file), stem, maps))
            }
            _ => None,
        };
        let done = Arc::new(AtomicU32::new(0));
        let (tx, rx) = mpsc::channel();
        let (job_plan, job_done) = (plan.clone(), done.clone());
        let (device, queue) = (self.rs.device.clone(), self.rs.queue.clone());
        std::thread::spawn(move || {
            let raws: Vec<maps::Raw> = sources
                .iter()
                .enumerate()
                .map(|(i, (s, size))| {
                    let mut raw = maps::read(&device, &queue, s, *size, deep);
                    raw.baked = bakes.get(i).and_then(|b| b.as_ref()).map(|b| export::BakedMaps::new(b, raw.size));
                    raw
                })
                .collect();
            let result = maps::write(&job_plan, &raws, &job_done)
                .and_then(|written| {
                    if let Some((mesh, stand_for)) = &model {
                        let set_maps: Vec<export::SetMaps> = stand_for.iter().filter_map(|&i| sources.get(i)).map(|(s, size)| export::read_maps(&device, &queue, s, *size, false)).collect();
                        export::write_glb(&job_plan.dir, &mesh.name, mesh, &set_maps)?;
                    }
                    Ok(written)
                })
                .and_then(|written| match &fbx {
                    Some((mesh, path, stem, maps)) => fbx::write(path, mesh, stem, maps).map(|()| written),
                    None => Ok(written),
                });
            let _ = tx.send(result);
        });
        self.maps_job = Some(MapsJob { plan, done, result: rx });
    }

    fn poll_maps(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.maps_job else { return };
        let outcome = match job.result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("The export stopped unexpectedly")),
        };
        let job = self.maps_job.take().expect("checked above");
        let failed = outcome.is_err();
        let text = match outcome {
            Ok(written) => format!(
                "Wrote {} {} maps{}{} to {}.",
                written.files,
                self.pack_name(),
                if written.skipped > 0 { format!(", leaving out {} nobody painted{}", written.skipped, if written.removed > 0 { format!(" (and removing {} an earlier export left)", written.removed) } else { String::new() }) } else { String::new() },
                match (self.maps_with_model, self.maps_with_fbx) {
                    (true, true) => " and the model as .glb and .fbx",
                    (true, false) => " and the model as a .glb",
                    (false, true) => " and the model as an .fbx",
                    (false, false) => "",
                },
                home_relative(&job.plan.dir)
            ),
            Err(e) => {
                log::error!("{e:#}");
                format!("{e:#}")
            }
        };
        self.export_outcome = Some(if failed { Err(text.clone()) } else { Ok(text.clone()) });
        self.toast = Some((text, self.now));
    }

    // ---------------------------------------------------------------- saving a render

    /// What the 3D view shows from the camera turned `angle` radians about the model's
    /// middle, at `aspect`, with the lights as they stand, or turned with it.
    fn render_params(&mut self, aspect: f32, back: Back, turn: Turn, angle: f32) -> FrameParams {
        let mut cam = self.camera.clone();
        cam.cancel_snap();
        let mut light = self.lighting();
        if angle != 0.0 {
            let pivot = self.mesh.as_ref().map_or(cam.target, |m| {
                let (lo, hi) = m.bounds();
                (lo + hi) * 0.5
            });
            let q = glam::Quat::from_rotation_y(angle);
            cam.target = pivot + q * (cam.target - pivot);
            cam.rot = (q * cam.rot).normalize();
            // The model turning under fixed lights is the camera and the lights going round it.
            if turn == Turn::Model {
                light.yaw += angle;
            }
        }
        light.background = back == Back::Environment && light.env;
        FrameParams {
            view: cam.view(),
            proj: cam.projection(aspect),
            eye: cam.eye(),
            light,
            view_mode: ViewMode::Lit,
            flat: None,
            tiles: Vec::new(),
            overlay: Overlay::Off,
            relief: if self.parallax { self.model_size() * 0.04 } else { 0.0 },
            occlusion: self.occlusion,
            wireframe: 0.0,
        }
    }

    /// Ask where the render goes (or take UMBER_RENDER_DIR, for captures) and start making it.
    fn start_render(&mut self, req: render_out::Request) {
        let stem = self.mesh.as_ref().map_or("render".to_owned(), |m| m.name.clone());
        let (suffix, ext, what) = match (req.kind, req.settings.format) {
            (RenderKind::Image, _) => ("", "png", "PNG picture"),
            (RenderKind::Video, render_out::Format::Mp4) => (" turntable", "mp4", "MP4 video"),
            (RenderKind::Video, render_out::Format::Gif) => (" turntable", "gif", "GIF"),
        };
        let name = format!("{stem}{suffix}.{ext}");
        let path = match std::env::var_os("UMBER_RENDER_DIR") {
            Some(d) => PathBuf::from(d).join(&name),
            None => {
                let start = self.render_out.dir.clone().or_else(|| self.export_dir.clone()).or_else(|| self.model_path.as_ref().and_then(|p| p.parent().map(Path::to_owned)));
                let mut dialog = self.dialog().set_title(format!("Save the {what} as")).set_file_name(name).add_filter(what, &[ext]);
                if let Some(start) = start {
                    dialog = dialog.set_directory(start);
                }
                match dialog.save_file() {
                    Some(p) => p,
                    None => return,
                }
            }
        };
        let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) { path } else { path.with_extension(ext) };
        self.render_out.dir = path.parent().map(Path::to_owned);
        for set in &mut self.sets {
            self.compositor.update(&self.rs.device, &self.rs.queue, set);
        }
        let limit = self.rs.device.limits().max_texture_dimension_2d.min(render_out::MAX_SIDE);
        self.render_out.settings = req.settings.clone();
        self.render_out.job = Some(render_out::Job::start(req.kind, req.settings, path, limit));
    }

    /// The dialog, and each frame of the render going on behind it: one drawn a frame of the
    /// window, so it keeps moving, and handed to a worker to write.
    fn render_out_ui(&mut self, ctx: &egui::Context) {
        self.step_render(ctx);
        let info = render_out::Context {
            has_model: self.mesh.is_some(),
            has_environment: self.env_on && self.renderer.has_environment(),
            view_px: {
                let ppp = ctx.pixels_per_point();
                [(self.view_full.width() * ppp).round() as u32, (self.view_full.height() * ppp).round() as u32]
            },
            device_max: self.rs.device.limits().max_texture_dimension_2d,
        };
        if let Some(req) = self.render_out.ui(ctx, &info) {
            self.start_render(req);
        }
    }

    fn step_render(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.render_out.job.take() else { return };
        job.flush();
        if job.wants_frame() {
            let s = job.settings.clone();
            let back = s.back(job.kind);
            let angle = if job.kind == RenderKind::Video { render_out::angle(job.frame, job.frames) } else { 0.0 };
            let params = self.render_params(job.size[0] as f32 / job.size[1] as f32, back, s.turn, angle);
            let background = match back {
                Back::Clear => None,
                Back::Colour => Some(s.colour),
                Back::Environment => Some(pal().viewport),
            };
            self.renderer.sync(&self.rs.device, &self.sets, &[]);
            let pixels = self.renderer.render_offscreen(&self.rs, job.size, &params, background);
            job.send(pixels);
        }
        match job.poll() {
            render_out::Outcome::Running => {
                self.render_out.job = Some(job);
                ctx.request_repaint();
                return;
            }
            render_out::Outcome::Done(path, size) => {
                self.toast = Some((format!("Saved {} ({} x {} px).", home_relative(&path), size[0], size[1]), self.now));
                self.render_out.open = None;
            }
            render_out::Outcome::Failed(e) => {
                log::error!("{e}");
                self.toast = Some((e, self.now));
            }
            render_out::Outcome::Cancelled => {}
        }
        self.renderer.release_offscreen(&self.rs);
    }

    /// The top bar's button and Ctrl+E: the first time it asks where, after that it just goes.
    fn export_to_godot(&mut self) {
        if self.export_job.is_some() {
            return;
        }
        let Some(mesh) = &self.mesh else {
            self.toast = Some(("Open a model first, then export it.".into(), self.now));
            return;
        };
        if !mesh.has_uvs {
            self.toast = Some(("This model has no UVs yet, so its maps wouldn't line up. Unwrap it first.".into(), self.now));
            self.workspace = Workspace::Uv;
            return;
        }
        let dir = match self.export_dir.clone() {
            Some(dir) => dir,
            None => match self.pick_export_dir() {
                Some(dir) => dir,
                None => return,
            },
        };
        self.start_export(dir);
    }

    fn pick_export_dir(&mut self) -> Option<PathBuf> {
        let start = self.export_dir.clone().or_else(|| self.model_path.as_ref().and_then(|p| p.parent().map(Path::to_owned)));
        let mut dialog = self.dialog().set_title("Export to which folder? One inside your Godot project works best");
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        let dir = dialog.pick_folder()?;
        self.export_dir = Some(dir.clone());
        Some(dir)
    }

    /// Read the maps back now (it takes a moment on the GPU), then encode and write them on a
    /// worker thread so the window keeps drawing.
    fn start_export(&mut self, dir: PathBuf) {
        let (Some(plan), Some(mesh)) = (self.export_plan(&dir), self.mesh.as_deref().cloned()) else { return };
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        for set in &mut self.sets {
            self.compositor.update(device, queue, set);
        }
        // Read back on the worker too: the GPU's copies queue behind what's already sent, so they
        // get the maps as composited now.
        let sources = self.export_sources();
        let (bakes, deep) = (self.export_bakes(), self.export_opts.deep);
        let (device, queue) = (device.clone(), queue.clone());
        let done = Arc::new(AtomicU32::new(0));
        let (tx, rx) = mpsc::channel();
        let (job_plan, job_done) = (plan.clone(), done.clone());
        std::thread::spawn(move || {
            let maps: Vec<export::SetMaps> = sources
                .iter()
                .enumerate()
                .map(|(i, (s, size))| {
                    let mut m = export::read_maps(&device, &queue, s, *size, deep);
                    m.baked = bakes.get(i).and_then(|b| b.as_ref()).map(|b| export::BakedMaps::new(b, m.size));
                    m
                })
                .collect();
            let _ = tx.send(export::write(&job_plan, &mesh, &maps, &job_done));
        });
        self.export_job = Some(ExportJob { plan, done, result: rx });
    }

    fn poll_export(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.export_job else { return };
        let outcome = match job.result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("The export stopped unexpectedly")),
        };
        let job = self.export_job.take().expect("checked above");
        match outcome {
            Ok(written) => {
                let plan = &job.plan;
                let maps = written.files.saturating_sub(plan.materials.len() + 2);
                let mut what = match plan.materials.len() {
                    1 => format!("{} (drag it into a level) with its model, material and {maps} maps", plan.scene),
                    n => format!("{} (drag it into a level) with its model, {n} materials and {maps} maps", plan.scene),
                };
                // The maps nobody painted aren't written.
                if written.skipped > 0 {
                    what += &format!(", leaving out {} nobody painted{}", written.skipped, if written.removed > 0 { format!(" (and removing {} an earlier export left)", written.removed) } else { String::new() });
                }
                let msg = match (&plan.godot, plan.res_dir()) {
                    (Some(g), Some(res)) => format!("Exported {what} to {res} in {}. Godot picks them up when you switch to it.", g.name),
                    _ => format!("Exported {what} to {}.", home_relative(&plan.dir)),
                };
                self.toast = Some((msg.clone(), self.now));
                self.export_outcome = Some(Ok(msg.clone()));
                self.last_export = Some((msg, self.now));
            }
            Err(e) => {
                log::error!("{e:#}");
                self.toast = Some((format!("{e:#}"), self.now));
                self.export_outcome = Some(Err(format!("{e:#}")));
            }
        }
    }

    /// What the maps pack: the preset of your own picked, or the built-in one.
    fn pack_maps(&self) -> Vec<maps::MapSpec> {
        match self.maps_custom.as_ref().and_then(|n| self.custom_presets.iter().find(|p| &p.name == n)) {
            Some(p) => p.maps.clone(),
            None => self.maps_preset.maps(),
        }
    }

    fn pack_name(&self) -> String {
        match self.maps_custom.as_ref().filter(|n| self.custom_presets.iter().any(|p| &p.name == *n)) {
            Some(n) => n.clone(),
            None => self.maps_preset.name().to_owned(),
        }
    }

    /// The editor for a preset of your own, in the Export panel: its files, each with the
    /// channels packed into it.
    fn preset_editor_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut ed) = self.preset_editor.take() else { return };
        let mut done = false;
        let mut saved: Option<maps::CustomPreset> = None;
        let mut deleted = false;
        widgets::caps_label(ui, if ed.was.is_some() { "Edit preset" } else { "New preset" });
        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut ed.preset.name).hint_text("Name, e.g. Indie shader").desired_width(f32::INFINITY));
        if ed.was.is_none() {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Start from").color(pal().text_3));
                egui::ComboBox::from_id_salt("preset_start").selected_text("choose…").show_ui(ui, |ui| {
                    for p in maps::Preset::ALL {
                        if ui.selectable_label(false, p.name()).clicked() {
                            ed.preset.maps = p.maps();
                        }
                    }
                    for p in maps::examples() {
                        if ui.selectable_label(false, &p.name).clicked() {
                            ed.preset.maps = p.maps;
                        }
                    }
                });
            });
        }
        ui.add_space(4.0);
        let mut remove = None;
        for (i, m) in ed.preset.maps.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(120.0).font(theme::mono(12.0)));
                widgets::chip(ui, "sRGB", &mut m.srgb).on_hover_text("A colour map: kept as sRGB, which is how colour reads in most engines. Leave it off for data (roughness, normals, height)");
                if widgets::icon_action(ui, icons::TRASH, true, 24.0, "Take this map out").clicked() {
                    remove = Some(i);
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (k, c) in m.channels.iter_mut().enumerate() {
                    let label = ["R", "G", "B", "A"].get(k).copied().unwrap_or("");
                    egui::ComboBox::from_id_salt(("preset_channel", i, k)).selected_text(format!("{label} {}", c.short())).width(62.0).show_ui(ui, |ui| {
                        for ch in maps::Ch::ALL {
                            ui.selectable_value(c, ch, ch.label());
                        }
                    });
                }
                if m.channels.len() > 1 && ui.small_button("-").on_hover_text("Take the last channel out").clicked() {
                    m.channels.pop();
                }
                if m.channels.len() < 4 && ui.small_button("+").on_hover_text("Pack another channel into this file").clicked() {
                    m.channels.push(maps::Ch::Zero);
                }
            });
            ui.add_space(4.0);
        }
        if let Some(i) = remove {
            ed.preset.maps.remove(i);
        }
        if ui.small_button("Add a map").clicked() {
            ed.preset.maps.push(maps::MapSpec { name: "map".into(), channels: vec![maps::Ch::Rough], srgb: false });
        }
        if let Some(e) = &ed.error {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(e).color(pal().warn));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, "Save preset", true, 30.0).clicked() {
                match ed.preset.problem() {
                    Some(p) => ed.error = Some(p),
                    None => saved = Some(ed.preset.clone()),
                }
            }
            if widgets::button(ui, "Cancel", false, 30.0).clicked() {
                done = true;
            }
            if let Some(was) = &ed.was
                && widgets::button(ui, "Delete", false, 30.0).on_hover_text(format!("Delete {was} from your presets")).clicked()
            {
                deleted = true;
            }
        });
        if let Some(p) = saved {
            match maps::save_custom(&p, ed.was.as_deref()) {
                Ok(()) => {
                    self.custom_presets = maps::load_custom();
                    self.maps_custom = Some(p.name.clone());
                    self.toast = Some((format!("Saved {} to your export presets.", p.name), self.now));
                    done = true;
                }
                Err(e) => ed.error = Some(format!("{e:#}")),
            }
        }
        if deleted && let Some(was) = ed.was.clone() {
            if let Some(p) = self.custom_presets.iter().find(|p| p.name == was) {
                maps::delete_custom(p);
            }
            self.custom_presets = maps::load_custom();
            if self.maps_custom.as_deref() == Some(was.as_str()) {
                self.maps_custom = None;
            }
            done = true;
        }
        if !done {
            self.preset_editor = Some(ed);
        }
    }

    // ---------------------------------------------------------------- parts

    /// The triangles that show, for the ray casts that skip what's hidden.
    fn shown_slice(&self) -> Option<&[bool]> {
        self.shown.as_ref().map(|v| v.as_slice())
    }

    /// Hide or show parts of the view as [`Self::visibility`] says: what's drawn, and what a
    /// stroke or a pick can reach. The export and the bakes never read this.
    fn apply_visibility(&mut self) {
        let Some(mesh) = &self.mesh else { return };
        self.visibility.trim(mesh);
        let (shown, drawn) = visibility_views(&self.visibility, mesh);
        self.shown = shown;
        self.renderer.set_drawn(drawn);
    }

    /// Whether the next click picks a part, as a tap armed by the command or the key held down:
    /// `Some(true)` to isolate it, `Some(false)` to hide it.
    fn part_pick_wanted(&mut self, ui: &egui::Ui) -> Option<bool> {
        if let Some(p) = self.part_pick.take() {
            return Some(p.isolate);
        }
        ui.input(|i| i.key_down(egui::Key::J).then_some(i.modifiers.shift))
    }

    /// Hide, or show only, the part under `pos` (its material when the model has no parts).
    fn hide_at(&mut self, pos: Pos2, rect: Rect, isolate: bool) {
        let Some(mesh) = self.mesh.clone() else { return };
        let Some(hit) = self.pick(pos, rect) else {
            self.toast = Some(("There's no part there to pick.".into(), self.now));
            return;
        };
        let msg;
        if parts::usable(&mesh) {
            let at = hit.triangle as u32 * 3;
            let part = mesh.parts.partition_point(|p| p.index_start + p.index_count <= at).min(mesh.parts.len() - 1);
            let Some(group) = parts::groups(&mesh).into_iter().find(|g| g.parts.contains(&part)) else { return };
            if isolate {
                if self.visibility.is_isolated_parts(&mesh, &group.parts) {
                    self.visibility.show_all();
                    msg = "Every part is showing.".to_owned();
                } else {
                    self.visibility.isolate_parts(&mesh, &group.parts);
                    msg = format!("Only {} is showing. Tap it with Show only again to bring the rest back.", group.name);
                }
            } else {
                self.visibility.toggle_parts(&group.parts);
                msg = format!("Hid {}. {} brings everything back.", group.name, commands::tip(Cmd::ShowAllParts));
            }
        } else {
            let m = mesh.material_of(hit.triangle);
            let name = mesh.materials.get(m).map_or("it", |m| m.name.as_str()).to_owned();
            if isolate {
                if self.visibility.is_isolated_material(&mesh, m) {
                    self.visibility.show_all();
                    msg = "Every material is showing.".to_owned();
                } else {
                    self.visibility.isolate_material(&mesh, m);
                    msg = format!("Only {name} is showing.");
                }
            } else {
                self.visibility.toggle_material(m);
                msg = format!("Hid {name}. {} brings everything back.", commands::tip(Cmd::ShowAllParts));
            }
        }
        self.apply_visibility();
        self.toast = Some((msg, self.now));
    }

    /// The list of the model's parts and materials, opened from the view bar: an eye to hide
    /// each and a Solo to show only it.
    fn parts_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let Some(mesh) = self.mesh.clone() else {
            self.parts_open = false;
            return;
        };
        let groups = parts::groups(&mesh);
        let mut changed = false;
        let popover = egui::Area::new(egui::Id::unique("parts_popover"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(button.center_top() - egui::vec2(0.0, 18.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    let w = 300.0;
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "Parts");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.parts_open = false;
                            }
                            let clear = self.visibility.is_clear();
                            if ui.add_enabled_ui(!clear, |ui| widgets::button(ui, "Show all", false, 28.0)).inner.on_hover_text(commands::get(Cmd::ShowAllParts).about).clicked() {
                                self.visibility.show_all();
                                changed = true;
                            }
                        });
                    });
                    ui.label(egui::RichText::new("Hiding is only the view: strokes skip hidden parts, and the export still has them all.").color(pal().text_3));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let (mut hide, mut solo) = (self.part_pick.is_some_and(|p| !p.isolate), self.part_pick.is_some_and(|p| p.isolate));
                        if widgets::chip(ui, "Tap to hide", &mut hide).on_hover_text(commands::tip(Cmd::HidePart) + ": " + commands::get(Cmd::HidePart).about).clicked() {
                            self.part_pick = hide.then_some(PartPick { isolate: false });
                        }
                        if widgets::chip(ui, "Tap to show only", &mut solo).on_hover_text(commands::tip(Cmd::IsolatePart) + ": " + commands::get(Cmd::IsolatePart).about).clicked() {
                            self.part_pick = solo.then_some(PartPick { isolate: true });
                        }
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height((ctx.content_rect().height() * 0.5).clamp(160.0, 420.0)).auto_shrink([false, true]).show(ui, |ui| {
                        if mesh.materials.len() > 1 {
                            widgets::caps_label(ui, "Materials");
                            ui.add_space(2.0);
                            for (m, material) in mesh.materials.iter().enumerate() {
                                let hidden = self.visibility.materials.contains(&m);
                                let solo = self.visibility.is_isolated_material(&mesh, m);
                                match parts_row(ui, 0, &material.name, hidden, solo) {
                                    Some(PartClick::Eye) => {
                                        self.visibility.toggle_material(m);
                                        changed = true;
                                    }
                                    Some(PartClick::Solo) => {
                                        if solo {
                                            self.visibility.show_all();
                                        } else {
                                            self.visibility.isolate_material(&mesh, m);
                                        }
                                        changed = true;
                                    }
                                    None => {}
                                }
                            }
                            ui.add_space(8.0);
                        }
                        widgets::caps_label(ui, "Parts");
                        ui.add_space(2.0);
                        if groups.is_empty() {
                            let why = if mesh.materials.len() > 1 { "This model's file doesn't name separate parts; the materials above are what you can hide." } else { "This model is one piece: nothing to hide separately." };
                            ui.label(egui::RichText::new(why).color(pal().text_3));
                        }
                        let mut shown_parents: Vec<String> = Vec::new();
                        for g in &groups {
                            let common = shown_parents.iter().zip(&g.parents).take_while(|(a, b)| a == b).count();
                            shown_parents.truncate(common);
                            for k in common..g.parents.len() {
                                // A node with others under it: one row for the lot.
                                let prefix = &g.parents[..=k];
                                let all: Vec<usize> = groups.iter().filter(|h| h.parents.starts_with(prefix)).flat_map(|h| h.parts.clone()).collect();
                                let hidden = self.visibility.all_hidden(&all);
                                let solo = self.visibility.is_isolated_parts(&mesh, &all);
                                match parts_row(ui, k, &g.parents[k], hidden, solo) {
                                    Some(PartClick::Eye) => {
                                        self.visibility.toggle_parts(&all);
                                        changed = true;
                                    }
                                    Some(PartClick::Solo) => {
                                        if solo {
                                            self.visibility.show_all();
                                        } else {
                                            self.visibility.isolate_parts(&mesh, &all);
                                        }
                                        changed = true;
                                    }
                                    None => {}
                                }
                                shown_parents.push(g.parents[k].clone());
                            }
                            let hidden = self.visibility.all_hidden(&g.parts);
                            let solo = self.visibility.is_isolated_parts(&mesh, &g.parts);
                            match parts_row(ui, g.parents.len(), &g.name, hidden, solo) {
                                Some(PartClick::Eye) => {
                                    self.visibility.toggle_parts(&g.parts);
                                    changed = true;
                                }
                                Some(PartClick::Solo) => {
                                    if solo {
                                        self.visibility.show_all();
                                    } else {
                                        self.visibility.isolate_parts(&mesh, &g.parts);
                                    }
                                    changed = true;
                                }
                                None => {}
                            }
                        }
                    });
                });
            });
        if changed {
            self.apply_visibility();
        }
        let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) && self.part_pick.is_none() {
            // Tapping the model to pick a part keeps the list open beside it.
            if !ctx.input(|i| i.key_down(egui::Key::J)) {
                self.parts_open = false;
            }
        }
    }

    /// The engine's tonemapper: an export setting (it's saved with the project, and the Godot
    /// export writes it into an environment), shown here and in Lighting since it changes how
    /// the model looks in the viewport.
    fn tonemap_picker(&mut self, ui: &mut egui::Ui, salt: &str) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Tonemapper").color(pal().text_2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::ComboBox::from_id_salt(("tonemap", salt)).selected_text(self.export_opts.tonemap.name()).show_ui(ui, |ui| {
                    for t in export::Tonemap::ALL {
                        ui.selectable_value(&mut self.export_opts.tonemap, t, t.name()).on_hover_text(t.about());
                    }
                });
            });
        })
        .response
        .on_hover_text(format!("How bright light is brought into the screen's range. Match your engine's, so what you paint here reads the same there. {}. The Godot export writes it into an environment file to give your WorldEnvironment.", self.export_opts.tonemap.about()));
    }

    /// The things either export can add: deeper height and normal maps, the baked maps, and the tonemapper.
    fn export_extras(&mut self, ui: &mut egui::Ui) {
        self.tonemap_picker(ui, "export");
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            widgets::chip(ui, "16-bit height and normal", &mut self.export_opts.deep)
                .on_hover_text("Write the normal and height maps as 16-bit PNGs, so a smooth curve or a shallow slope doesn't band in steps of 1/255. Blender and Unreal keep all 16 bits; Godot reads them at 8, so it gains nothing there. The files are about twice the size. Not for TGA; EXR is float already.");
            widgets::chip(ui, "Baked maps too", &mut self.export_opts.baked)
                .on_hover_text("Also write the maps baked from the mesh: occlusion, curvature, thickness, world normal and colour ID, for a shader that reads them at runtime. Bake them first, in Mesh maps.");
        });
    }

    fn export_panel(&mut self, ctx: &egui::Context, vp: Rect) {
        let width = 320.0;
        let pos = egui::pos2(vp.right() - 16.0 - width, vp.top() + 16.0);
        egui::Area::new(egui::Id::unique("export panel")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(width - 26.0);
                let tallest = vp.height() - 56.0;
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                egui::ScrollArea::vertical().max_height(tallest).min_scrolled_height(tallest).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new("Export to Godot").font(theme::semibold(14.0)));
                    let Some(mesh) = &self.mesh else {
                        ui.label(egui::RichText::new("Open a model to export it.").color(pal().text_3));
                        return;
                    };
                    let has_uvs = mesh.has_uvs;
                    ui.label(
                        egui::RichText::new("A scene to drag into a level, wearing a Godot material for each texture set (height and all), and the .glb it shows, with the maps inside.")
                            .color(pal().text_2),
                    );
                    panel_divider(ui);

                    widgets::caps_label(ui, "Folder");
                    ui.add_space(4.0);
                    let plan = self.export_dir.as_ref().and_then(|d| self.export_plan(d));
                    let choose = match &plan {
                        Some(plan) => {
                            // Inside a project, the path Godot shows is the one that means something.
                            let (path, note) = match (&plan.godot, plan.res_dir()) {
                                (Some(g), Some(res)) => (res, format!("In {}, a Godot project.", g.name)),
                                _ => (
                                    home_relative(&plan.dir),
                                    "Not inside a Godot project. The materials point at the maps beside them, so keep the files together.".to_owned(),
                                ),
                            };
                            ui.label(egui::RichText::new(path).font(theme::mono(12.0)).color(pal().text)).on_hover_text(plan.dir.display().to_string());
                            ui.add_space(2.0);
                            ui.label(egui::RichText::new(note).color(pal().text_2));
                            ui.add_space(6.0);
                            widgets::button(ui, "Change folder", false, 32.0).clicked()
                        }
                        None => {
                            ui.label(egui::RichText::new("Pick a folder inside your Godot project, and Umber remembers it for next time.").color(pal().text_2));
                            ui.add_space(6.0);
                            widgets::button(ui, "Choose folder", false, 32.0).clicked()
                        }
                    };
                    panel_divider(ui);

                    widgets::caps_label(ui, "Texture size");
                    ui.add_space(6.0);
                    let labels: Vec<(u32, String)> = export::sizes_up_to(self.sets.iter().map(|s| if s.is_live() { export::SIZES[0] } else { s.size }).max().unwrap_or_else(texset::size)).into_iter().map(|s| (s, s.to_string())).collect();
                    let sizes: Vec<(u32, &str)> = labels.iter().map(|(s, l)| (*s, l.as_str())).collect();
                    if !sizes.iter().any(|(s, _)| *s == self.export_size) {
                        self.export_size = sizes.first().map_or(1024, |(s, _)| *s);
                    }
                    widgets::segmented_fill(ui, &mut self.export_size, &sizes, 34.0);
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Pixels along each side of every map. Smaller suits phones and distant props.").color(pal().text_3));
                    // Past what was painted, only live materials have more to give.
                    if self.sets.iter().any(|s| s.is_live() && self.size_for(&s.name) > s.size) {
                        ui.label(egui::RichText::new("Larger than you painted at: materials laid live are drawn again at this size, so they stay sharp; the rest is blended up.").color(pal().text_3));
                    }
                    // With several materials, any of them can have a size of its own.
                    if self.sets.len() > 1 {
                        ui.add_space(4.0);
                        let names: Vec<String> = self.sets.iter().map(|s| s.name.clone()).collect();
                        for name in names {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&name).color(pal().text_2)).truncate());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let mut pick = self.export_sizes.get(&name).copied().unwrap_or(0);
                                    let shown = if pick == 0 { format!("Same ({})", self.export_size) } else { pick.to_string() };
                                    egui::ComboBox::from_id_salt(("export size", &name)).selected_text(shown).width(110.0).show_ui(ui, |ui| {
                                        ui.selectable_value(&mut pick, 0, "Same as the rest");
                                        for (s, l) in &sizes {
                                            ui.selectable_value(&mut pick, *s, *l);
                                        }
                                    });
                                    if pick == 0 {
                                        self.export_sizes.remove(&name);
                                    } else {
                                        self.export_sizes.insert(name.clone(), pick);
                                    }
                                });
                            });
                        }
                    }

                    panel_divider(ui);
                    widgets::caps_label(ui, "Extras");
                    ui.add_space(6.0);
                    self.export_extras(ui);

                    if let Some(plan) = &plan {
                        panel_divider(ui);
                        widgets::caps_label(ui, "Writes");
                        ui.add_space(4.0);
                        for f in plan.files() {
                            ui.label(egui::RichText::new(f).font(theme::mono(12.0)).color(pal().text_2));
                        }
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Then a map each for height, emission, clear coat, sheen, subsurface, anisotropy and see-through, but only the ones you painted; one an earlier export left where nothing is painted now is removed.").color(pal().text_3));
                        if self.export_opts.baked {
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("And, from the mesh, occlusion, curvature, thickness, world normal and colour ID, where they're baked.").color(pal().text_3));
                        }
                    }
                    panel_divider(ui);

                    let job = self.export_job.as_ref().map(|j| j.done.load(Ordering::Relaxed) as f32 / export::total_steps(&j.plan) as f32);
                    let mut go = false;
                    match job {
                        Some(fraction) => {
                            ui.label(egui::RichText::new(format!("Exporting… {}", pct(fraction))).color(pal().text_2));
                            ui.add_space(6.0);
                            let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), Sense::hover());
                            ui.painter().rect_filled(bar, CornerRadius::same(3), pal().track);
                            let done = Rect::from_min_size(bar.min, egui::vec2(bar.width() * fraction.clamp(0.02, 1.0), bar.height()));
                            ui.painter().rect_filled(done, CornerRadius::same(3), pal().accent);
                        }
                        None if !has_uvs => {
                            ui.label(egui::RichText::new("This model has no UVs yet, so its maps wouldn't line up. Unwrap it in the UV workspace first.").color(pal().warn));
                        }
                        None => {
                            let label = if plan.is_some() { "Export" } else { "Choose folder and export" };
                            go = widgets::button_full(ui, label, true, 40.0).clicked();
                            if let Some((msg, at)) = &self.last_export {
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(format!("{} {}", ago(self.now - at), msg)).color(pal().text_3));
                            }
                        }
                    }
                    if choose && self.pick_export_dir().is_some() {
                        // A new folder is a new place; the last export's note belongs to the old one.
                        self.last_export = None;
                    }
                    if go {
                        self.export_to_godot();
                    }
                    panel_divider(ui);
                    self.maps_section(ui, has_uvs);
                });
            });
        });
    }

    /// The Export panel's second half: just the texture maps, packed for an engine.
    fn maps_section(&mut self, ui: &mut egui::Ui, has_uvs: bool) {
        ui.label(egui::RichText::new("For other engines").font(theme::semibold(14.0)));
        ui.label(egui::RichText::new("For Unity, Unreal or anywhere else: the maps packed the way it reads them, at the size above, and the model as .glb or .fbx if you want it.").color(pal().text_2));
        ui.add_space(8.0);
        widgets::caps_label(ui, "Packed for");
        ui.add_space(4.0);
        let mut edit: Option<Option<String>> = None;
        egui::ComboBox::from_id_salt("maps_preset").selected_text(self.pack_name()).width(ui.available_width()).show_ui(ui, |ui| {
            for p in maps::Preset::ALL {
                if ui.selectable_label(self.maps_custom.is_none() && self.maps_preset == p, p.name()).on_hover_text(p.about()).clicked() {
                    self.maps_preset = p;
                    self.maps_custom = None;
                }
            }
            if !self.custom_presets.is_empty() {
                ui.separator();
            }
            for p in self.custom_presets.clone() {
                if ui.selectable_label(self.maps_custom.as_deref() == Some(p.name.as_str()), &p.name).on_hover_text(p.about()).clicked() {
                    self.maps_custom = Some(p.name.clone());
                }
            }
        });
        ui.add_space(4.0);
        let current = self.maps_custom.as_ref().and_then(|n| self.custom_presets.iter().find(|p| &p.name == n)).map(|p| (p.name.clone(), p.about()));
        match &current {
            Some((_, about)) => {
                ui.label(egui::RichText::new(about).color(pal().text_3));
            }
            None => {
                ui.label(egui::RichText::new(self.maps_preset.about()).color(pal().text_3));
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, "New preset…", false, 28.0).on_hover_text("Pack the channels your own way and save it, to pick again any time: RMA, ORM with height in alpha, whatever your shader reads").clicked() {
                edit = Some(None);
            }
            if let Some((name, _)) = &current
                && widgets::button(ui, "Edit this preset", false, 28.0).clicked()
            {
                edit = Some(Some(name.clone()));
            }
        });
        if let Some(which) = edit {
            self.preset_editor = Some(match which.and_then(|n| self.custom_presets.iter().find(|p| p.name == n).cloned()) {
                Some(p) => PresetEditor { was: Some(p.name.clone()), preset: p, error: None },
                None => PresetEditor { was: None, preset: maps::CustomPreset { name: String::new(), maps: maps::examples().remove(0).maps }, error: None },
            });
        }
        if self.preset_editor.is_some() {
            ui.add_space(8.0);
            self.preset_editor_ui(ui);
        }
        ui.add_space(8.0);
        widgets::caps_label(ui, "Format");
        ui.add_space(4.0);
        let formats = maps::Format::ALL.map(|f| (f, f.name()));
        widgets::segmented_fill(ui, &mut self.maps_format, &formats, 32.0);
        if self.maps_format == maps::Format::Exr {
            ui.add_space(2.0);
            ui.label(egui::RichText::new("32-bit float: bigger files, and height keeps every step.").color(pal().text_3));
        }
        ui.add_space(8.0);
        widgets::caps_label(ui, "File names");
        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut self.maps_template).font(theme::mono(12.0)).desired_width(f32::INFINITY))
            .on_hover_text("{model}, {material} and {map} are filled in. With one material, {material} drops out. {udim} puts a UDIM tile's number in, as Mari and Substance name them: {model}_{map}.{udim}");
        ui.add_space(6.0);
        self.export_extras(ui);
        if let Some(mesh) = &self.mesh {
            let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
            let plan = maps::Plan::with_tiles(Path::new(""), &self.maps_template, &mesh.name, &names, &self.pack_maps(), self.maps_format, &self.joined_flags());
            ui.add_space(4.0);
            for (_, _, f) in plan.files.iter().take(6) {
                ui.label(egui::RichText::new(f).font(theme::mono(12.0)).color(pal().text_2));
            }
            if plan.files.len() > 6 {
                ui.label(egui::RichText::new(format!("and {} more", plan.files.len() - 6)).color(pal().text_3));
            }
            ui.label(egui::RichText::new("A map nobody painted (glow, clear coat, sheen, subsurface, anisotropy, see-through, a flat height) isn't written.").color(pal().text_3));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            widgets::chip(ui, "With the model (.glb)", &mut self.maps_with_model)
                .on_hover_text("Write the model beside the maps as a .glb with them inside: Godot and Unreal read it as it is, Unity with its glTF importer");
            widgets::chip(ui, "As .fbx too", &mut self.maps_with_fbx)
                .on_hover_text("Also write the model as an .fbx, in metres, its materials pointing at the colour and normal maps: Unity, Unreal and Godot all import it");
        });
        ui.add_space(8.0);
        match self.maps_job.as_ref().map(|j| j.done.load(Ordering::Relaxed) as f32 / j.plan.files.len().max(1) as f32) {
            Some(fraction) => {
                ui.label(egui::RichText::new(format!("Writing maps… {}", pct(fraction))).color(pal().text_2));
            }
            None => {
                let c = commands::get(Cmd::ExportMaps);
                if ui.add_enabled_ui(has_uvs, |ui| widgets::button_full(ui, "Export maps…", false, 36.0)).inner.on_hover_text(c.about).clicked() {
                    self.export_maps();
                }
            }
        }
    }

    // ---------------------------------------------------------------- open and save

    /// Open a model or a project, asking about unsaved changes first.
    fn open_path(&mut self, path: &Path) {
        if library::is_material_file(path) || material_maker::is_ptex(path) {
            self.offer_material(path);
            return;
        }
        self.practice = None;
        self.tips.remember_folder(path);
        self.replace_work(Pending::Open(path.to_owned()));
    }

    fn open_dialog(&mut self) {
        let mut extensions = vec![project::EXTENSION];
        extensions.extend_from_slice(mesh::SUPPORTED_EXTENSIONS);
        let mut dialog = self.dialog().set_title("Open a model or project").add_filter("Models and Umber projects", &extensions);
        if let Some(dir) = self.start_folder() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_path(&path);
        }
    }

    /// Do `then` now if nothing is unsaved, otherwise ask first.
    fn replace_work(&mut self, then: Pending) {
        if self.unsaved() {
            self.pending = Some((then, false));
        } else {
            self.carry_out(then);
        }
    }

    /// The open work is saved or let go: do what was waiting.
    fn carry_out(&mut self, then: Pending) {
        self.pending = None;
        self.discard_recovery();
        match then {
            Pending::Open(path) => self.open_now(&path),
            Pending::Close => {
                self.closing = true;
                // A copy half written now would come back as unsaved work next time.
                if let Some(job) = self.autosave_job.take() {
                    let _ = job.result.recv();
                    let _ = std::fs::remove_file(&job.path);
                }
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Start reading a model or project on a worker thread; [`Self::poll_opening`] puts it in
    /// once it's read. Opening another meanwhile lets the first go.
    fn open_now(&mut self, path: &Path) {
        self.open_in_background(path, false);
    }

    /// Open a project file, or (`recovered`) unsaved work from the recovery folder.
    fn open_project(&mut self, path: &Path, recovered: bool) {
        self.open_in_background(path, recovered);
    }

    fn open_in_background(&mut self, path: &Path, recovered: bool) {
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = mpsc::channel();
        let (owned, done) = (path.to_owned(), progress.clone());
        let project = project::is_project(path);
        let spawned = std::thread::Builder::new().name("open".into()).spawn(move || {
            let read = if project { project::read(&owned, &done).map(Opened::Project) } else { mesh::load(&owned).map(Opened::Model) };
            let _ = tx.send(read);
        });
        if let Err(e) = spawned {
            self.toast = Some((format!("Couldn't start opening {}: {e}", project::display_name(path)), self.now));
            return;
        }
        self.opening = Some(Opening { path: path.to_owned(), recovered, progress, result: rx, started: std::time::Instant::now(), uploading: None, drawn: Vec::new() });
    }

    /// Put in a model or project once its worker has read it.
    fn poll_opening(&mut self) {
        let Some(job) = &mut self.opening else { return };
        // A read project: some more of it onto the GPU, and once it's all there, in it goes.
        if let Some(up) = &mut job.uploading {
            if !up.step(&self.rs.device, &self.rs.queue, std::time::Duration::from_millis(8)) {
                self.ctx.request_repaint();
                return;
            }
            // A model's own texture waits for the model to be in.
            let next = up.sources().into_iter().find(|s| !matches!(s, Source::Model(_)) && !job.drawn.iter().any(|(d, _)| d == s));
            if let Some(source) = next {
                let t = self.texture_gpu(&source).ok();
                if let Some(job) = &mut self.opening {
                    job.drawn.push((source, t));
                }
                self.ctx.request_repaint();
                return;
            }
            let Some(mut job) = self.opening.take() else { return };
            let Some(up) = job.uploading.take() else { return };
            self.install_project(&mut job, up);
            return;
        }
        let read = match job.result.try_recv() {
            Ok(read) => read,
            Err(mpsc::TryRecvError::Empty) => {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("opening {} stopped part way", project::display_name(&job.path))),
        };
        match read {
            Ok(Opened::Project(loaded)) => {
                // A project keeps the texture size it was made at; the GPU state follows it.
                if loaded.size != texset::size() {
                    texset::set_size(loaded.size);
                    self.rebuild_for_size();
                }
                if let Some(job) = &mut self.opening {
                    job.uploading = Some(loaded.start_upload());
                }
                self.ctx.request_repaint();
            }
            Ok(Opened::Model(mesh)) => {
                let Some(job) = self.opening.take() else { return };
                self.install_model(&job.path, mesh);
            }
            Err(e) => {
                self.opening = None;
                log::error!("{e:#}");
                self.toast = Some((format!("{e:#}"), self.now));
            }
        }
    }

    fn install_model(&mut self, path: &Path, mesh: Mesh) {
        // A model without UVs gets the unwrap card instead.
        let tiles = mesh.materials.iter().filter(|m| mesh::udim_of(&m.name).is_some()).count();
        let note = mesh.has_uvs.then(|| {
            if tiles > 1 {
                format!("Opened {}: its UVs use {tiles} UDIM tiles. They share one stack of layers, a stroke carries on over a border, and Export maps numbers each tile's maps (.1001.png). Export to Godot gives each tile a material, since Godot has no UDIMs.", mesh.name)
            } else {
                format!("Opened {} · {} triangles", mesh.name, fmt_count(mesh.triangle_count()))
            }
        });
        self.set_mesh(mesh);
        self.model_path = Some(path.to_owned());
        self.toast = note.map(|n| (n, self.now));
    }

    fn install_project(&mut self, job: &mut Opening, loaded: project::Uploading) {
        let (path, recovered) = (job.path.as_path(), job.recovered);
        let read = job.started.elapsed();
        let started = std::time::Instant::now();
        let (mesh, settings, sets, placed) = loaded.into_sets(&self.rs.device, &self.rs.queue, &self.compositor);
        self.install(mesh, sets);
        for g in tiles::groups(&self.sets) {
            if tiles::stacks_match(&self.sets, &g) {
                tiles::relink(&mut self.sets, &g);
            } else {
                // Stacks that grew apart (a file edited by hand) can't be told twin from twin.
                g.iter().for_each(|&m| self.sets[m].joined = false);
            }
        }
        // Fills that can be changed again get their textures back, and so do the materials
        // strokes laid, which the view draws live, each drawn once (most already are).
        let mut drawn = std::mem::take(&mut job.drawn);
        let mut draw = |app: &Self, source: &Source| {
            if let Some((_, t)) = drawn.iter().find(|(s, _)| s == source) {
                return t.clone();
            }
            let t = app.texture_gpu(source).ok();
            drawn.push((source.clone(), t.clone()));
            t
        };
        for (si, li, info) in placed {
            let Some(gpu) = draw(self, &info.source) else { continue };
            let origin = self.sets.get(si).map_or([0.0; 2], tiles::origin);
            if let Some(layer) = self.sets.get_mut(si).and_then(|s| s.layers.get_mut(li)) {
                let mut placement = info.placement(gpu);
                placement.origin = origin;
                layer.placed = Some(placement);
                // A fill laid from its settings shows once it has them.
                if let Some(s) = self.sets.get_mut(si) {
                    s.touch();
                }
            }
        }
        for si in 0..self.sets.len() {
            let tables: Vec<_> = self.sets[si].layers.iter().filter_map(|l| l.raster().cloned()).filter(|p| p.live().is_some()).collect();
            for px in &tables {
                px.live().unwrap_or_else(|| unreachable!()).redraw(|source| draw(self, source));
            }
            if !tables.is_empty() {
                self.sets[si].touch();
            }
        }
        log::info!("opened {} in {read:.0?}; the last step took {:.0?}", path.display(), started.elapsed());
        let saved_as = settings.project_path.clone();
        self.apply_settings(settings);
        self.recoverable.retain(|r| r.path != path);
        if recovered {
            // Unsaved until it is saved somewhere real; autosave carries on into the same copy.
            self.project_path = saved_as;
            self.saved_state = u64::MAX;
            self.recovery_path = Some(path.to_owned());
            self.recovery_state = Some(self.history.state());
            self.toast = Some(("Recovered your unsaved work. Save it to keep it (Ctrl+S).".into(), self.now));
        } else {
            self.project_path = Some(path.to_owned());
            self.toast = Some((format!("Opened {}", project::display_name(path)), self.now));
        }
        // Tiles saved as separate materials open as they were; joining them is up to you.
        if !tiles::joinable(&self.sets).is_empty() {
            self.toast = Some(("This project's UDIM tiles are separate materials, each with its own layers. Join them to share one stack, with strokes that carry on over a tile's border.".into(), self.now));
            self.toast_button = Some(("Join tiles", Cmd::JoinTiles, self.now));
        }
    }

    /// The camera, brush, colours, view and export choices a project file brings back.
    fn apply_settings(&mut self, s: project::Settings) {
        if let Some(c) = s.camera {
            self.camera.target = Vec3::from(c.target);
            self.camera.distance = c.distance;
            self.camera.rot = match c.rot {
                Some(q) => glam::Quat::from_array(q).normalize(),
                None => OrbitCamera::level(c.yaw, c.pitch),
            };
            self.nav = Nav::default();
        }
        if let Ok(mut brush) = serde_json::from_value::<BrushSettings>(s.brush) {
            brush.curve = self.brush.curve;
            // A project from before palettes has none of its own: your colours stay put.
            if brush.palette.is_none() {
                brush.palette = self.brush.palette.take();
            }
            self.brush = brush;
        }
        // The project's own settings for each material, over the ones kept in your preferences.
        self.look_key = None;
        if let Some(mut theirs) = s.material_looks.and_then(|v| serde_json::from_value::<Vec<(String, MaterialLook)>>(v).ok()) {
            for mine in std::mem::take(&mut self.looks) {
                if !theirs.iter().any(|(k, _)| *k == mine.0) {
                    theirs.push(mine);
                }
            }
            theirs.truncate(LOOKS_KEPT);
            self.looks = theirs;
        }
        let colour = |c: [u8; 4]| Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3]);
        if let Some(c) = s.primary {
            self.primary = colour(c);
        }
        if let Some(c) = s.secondary {
            self.secondary = colour(c);
        }
        self.active_set = s.active_set.min(self.sets.len().saturating_sub(1));
        if let Some(mode) = ViewMode::ALL.into_iter().find(|m| format!("{m:?}") == s.view_mode) {
            self.view_mode = mode;
        }
        self.light_yaw = s.light_yaw.unwrap_or(self.light_yaw);
        self.light_preset = s.light_preset.unwrap_or(self.light_preset);
        self.env_blur = s.env_blur.unwrap_or(self.env_blur);
        self.env_background = s.env_background.unwrap_or(self.env_background);
        self.shadow = s.shadow.unwrap_or(self.shadow);
        self.bake_pending = s.baked.unwrap_or(false);
        self.high_reach = s.high_reach.unwrap_or(highpoly::DEFAULT_REACH);
        self.high_rays = s.high_rays.unwrap_or_default();
        self.high_cage = s.high_cage.filter(|p| p.is_file()).and_then(|p| self.read_cage(&p).ok());
        if let Some(path) = s.high_poly.filter(|p| p.is_file()) {
            // Baked again once it's read, by bake_pending.
            self.load_high_poly(path, false);
        }
        self.seams = s.seams.iter().map(|[a, b]| unwrap::edge_key(*a, *b)).collect();
        self.pinned = s.pinned.iter().copied().collect();
        self.uv_pins = s.pinned_points.iter().copied().collect();
        if let Some(g) = s.graph.filter(|g| g.output().is_some()) {
            self.graph = g;
        }
        if let Some(path) = s.env_path.filter(|p| p.is_file()) {
            self.load_environment(&path, s.env_on.unwrap_or(true));
        }
        self.exposure = s.exposure.unwrap_or(self.exposure);
        self.visibility = parts::Visibility { parts: s.hidden_parts.iter().copied().collect(), materials: s.hidden_materials.iter().copied().collect() };
        self.apply_visibility();
        self.model_path = s.model_path;
        if s.export_dir.is_some() {
            self.export_dir = s.export_dir;
        }
        self.export_sizes = s.export_sizes.iter().filter(|(_, v)| export::SIZES.contains(v)).cloned().collect();
        if let Some(size) = s.export_size.filter(|s| export::SIZES.contains(s)) {
            self.export_size = size;
        }
        if s.maps_dir.is_some() {
            self.maps_dir = s.maps_dir;
        }
        self.maps_preset = s.maps_preset.unwrap_or(self.maps_preset);
        // A project made with a preset of its own brings it along: one you don't have yet is saved with yours.
        self.maps_custom = None;
        if let Some(p) = s.maps_custom.filter(|p| p.problem().is_none()) {
            if !self.custom_presets.iter().any(|q| q.name == p.name) {
                match maps::save_custom(&p, None) {
                    Ok(()) => self.custom_presets = maps::load_custom(),
                    Err(e) => log::warn!("Couldn't keep the preset {}: {e:#}", p.name),
                }
            }
            self.maps_custom = self.custom_presets.iter().any(|q| q.name == p.name).then_some(p.name);
        }
        self.maps_format = s.maps_format.unwrap_or(self.maps_format);
        self.export_opts = s.export_options.unwrap_or(self.export_opts);
        if let Some(t) = s.maps_template.filter(|t| !t.trim().is_empty()) {
            self.maps_template = t;
        }
    }

    fn settings(&self) -> project::Settings {
        let c = &self.camera;
        project::Settings {
            camera: Some({
                let (yaw, pitch) = c.yaw_pitch();
                project::CameraInfo { target: c.target.into(), distance: c.distance, yaw, pitch, rot: Some(c.rot.to_array()) }
            }),
            brush: serde_json::to_value(&self.brush).unwrap_or_default(),
            material_looks: serde_json::to_value(&self.looks).ok(),
            primary: Some(self.primary.to_array()),
            secondary: Some(self.secondary.to_array()),
            active_set: self.active_set,
            view_mode: format!("{:?}", self.view_mode),
            light_yaw: Some(self.light_yaw),
            light_preset: Some(self.light_preset),
            env_path: self.env_path.clone(),
            env_on: Some(self.env_on),
            env_blur: Some(self.env_blur),
            env_background: Some(self.env_background),
            shadow: Some(self.shadow),
            baked: Some(self.sets.iter().any(|s| s.bakes.is_some())),
            high_poly: self.high_poly.as_ref().map(|h| h.model.path.clone()).or_else(|| self.high_loading.as_ref().map(|l| l.0.clone())),
            high_reach: Some(self.high_reach),
            high_rays: Some(self.high_rays),
            high_cage: self.high_cage.as_ref().map(|c| c.0.clone()),
            seams: self.seams.iter().map(|(a, b)| [a.map(f32::from_bits), b.map(f32::from_bits)]).collect(),
            pinned: {
                let mut p: Vec<usize> = self.pinned.iter().copied().collect();
                p.sort();
                p
            },
            pinned_points: {
                let mut p: Vec<u32> = self.uv_pins.iter().copied().collect();
                p.sort();
                p
            },
            graph: Some(self.graph.clone()),
            exposure: Some(self.exposure),
            hidden_parts: self.visibility.parts.iter().copied().collect(),
            hidden_materials: self.visibility.materials.iter().copied().collect(),
            model_path: self.model_path.clone(),
            export_dir: self.export_dir.clone(),
            export_size: Some(self.export_size),
            export_sizes: {
                let mut v: Vec<(String, u32)> = self.export_sizes.iter().map(|(k, v)| (k.clone(), *v)).collect();
                v.sort();
                v
            },
            maps_dir: self.maps_dir.clone(),
            maps_preset: Some(self.maps_preset),
            maps_custom: self.maps_custom.as_ref().and_then(|n| self.custom_presets.iter().find(|p| &p.name == n)).cloned(),
            maps_format: Some(self.maps_format),
            export_options: Some(self.export_opts),
            maps_template: Some(self.maps_template.clone()),
            project_path: None,
        }
    }

    /// Texture memory the open work holds, for the F3 overlay. Layers shared between the
    /// stack and its undo steps count once, under layers.
    fn memory(&self) -> stats::Memory {
        let mut seen = std::collections::HashSet::new();
        let mut layers = 0;
        for layer in self.sets.iter().flat_map(|s| &s.layers) {
            if let Some(p) = layer.raster() {
                if seen.insert(Rc::as_ptr(p) as usize) {
                    layers += p.bytes();
                }
            }
            if let Some(m) = &layer.mask {
                if seen.insert(Rc::as_ptr(m) as usize) {
                    layers += stats::texture_bytes(&m.texture);
                }
            }
        }
        stats::Memory { layers, maps: self.sets.iter().map(TextureSet::map_bytes).sum(), undo: self.history.gpu_bytes(), undo_ram: self.history.ram_bytes() }
    }

    fn unsaved(&self) -> bool {
        self.mesh.is_some() && self.history.state() != self.saved_state
    }

    /// The project's file name once saved, the model's name before that.
    fn work_name(&self) -> String {
        match (&self.project_path, &self.mesh) {
            (Some(p), _) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            (None, Some(m)) => m.name.clone(),
            (None, None) => String::new(),
        }
    }

    /// Ctrl+S, or with `choose` Ctrl+Shift+S. Returns whether a save is now running.
    fn save(&mut self, choose: bool) -> bool {
        self.set_down_decal();
        if self.mesh.is_none() {
            self.toast = Some(("Open a model first; then there's something to save.".into(), self.now));
            return false;
        }
        if self.save_job.is_some() {
            return true;
        }
        let path = match (&self.project_path, choose) {
            (Some(p), false) => p.clone(),
            _ => match self.pick_save_path() {
                Some(p) => {
                    self.tips.remember_folder(&p);
                    p
                }
                None => return false,
            },
        };
        self.start_save(path, false);
        true
    }

    /// Where Open and Save as start: the folder last opened from or saved to, else the open
    /// work's own folder.
    fn start_folder(&self) -> Option<PathBuf> {
        let own = self.project_path.as_ref().or(self.model_path.as_ref()).and_then(|p| p.parent());
        self.tips.last_folder().or(own).map(Path::to_owned)
    }

    fn pick_save_path(&self) -> Option<PathBuf> {
        // Scripted captures set this, since a save dialog would open on the real desktop.
        if let Some(path) = std::env::var_os("UMBER_SAVE_PATH") {
            return Some(PathBuf::from(path));
        }
        let name = match &self.project_path {
            Some(p) => project::display_name(p),
            None => format!("{}.{}", self.work_name(), project::EXTENSION),
        };
        let dir = self.start_folder();
        let mut dialog = self.dialog().set_title("Save project").add_filter("Umber project", &[project::EXTENSION]).set_file_name(name);
        if let Some(dir) = dir {
            dialog = dialog.set_directory(dir);
        }
        let path = dialog.save_file()?;
        if project::is_project(&path) {
            return Some(path);
        }
        let mut with_ext = path.into_os_string();
        with_ext.push(format!(".{}", project::EXTENSION));
        Some(PathBuf::from(with_ext))
    }

    /// Copy the work on the GPU now, and compress and write it on a worker.
    fn start_save(&mut self, path: PathBuf, recovery: bool) {
        self.end_stroke();
        self.record_stack_changes();
        if self.mesh.is_none() {
            return;
        }
        let sizes = project::staging_sizes(&self.sets);
        let (tx, staging) = mpsc::channel();
        let device = self.rs.device.clone();
        std::thread::spawn(move || {
            let _ = tx.send(project::staging(&device, &sizes));
        });
        // Nothing comes on `result` until the copy's taken and handed to the writer.
        let (_, result) = mpsc::channel();
        let job = SaveJob { path, state: self.history.state(), document: self.document, done: Default::default(), steps: 1, result, staging: Some((staging, recovery)), copying: None };
        if recovery {
            self.autosave_job = Some(job);
        } else {
            self.save_job = Some(job);
        }
    }

    /// Once a save's buffers are made, copy the work into them as it is now (between strokes)
    /// and hand it to a worker to write. A save for work that's since been closed is let go.
    fn advance_saves(&mut self) {
        // An eighth of a gigabyte of copies a frame: about 5 ms of the GPU's time.
        let left = texset::copy_deferred(&self.rs.device, &self.rs.queue, 128 << 20);
        for recovery_slot in [false, true] {
            let slot = if recovery_slot { &mut self.autosave_job } else { &mut self.save_job };
            let Some(mut job) = slot.take() else { continue };
            if job.copying.is_some() {
                if left == 0
                    && let Some(snapshot) = job.copying.take()
                {
                    (job.done, job.steps, job.result) = project::save_in_background(snapshot, job.path.clone());
                }
                *slot = Some(job);
                continue;
            }
            let Some((rx, recovery)) = job.staging.take() else {
                *slot = Some(job);
                continue;
            };
            if job.document != self.document {
                continue;
            }
            let staging = match rx.try_recv() {
                Ok(staging) => Some(staging),
                Err(mpsc::TryRecvError::Disconnected) => None,
                Err(mpsc::TryRecvError::Empty) => {
                    job.staging = Some((rx, recovery));
                    *slot = Some(job);
                    continue;
                }
            };
            if self.stroke.is_some() {
                // Mid-stroke: wait for it to end, so the file has whole strokes.
                let (tx, rx) = mpsc::channel();
                if let Some(staging) = staging {
                    let _ = tx.send(staging);
                }
                job.staging = Some((rx, recovery));
                if recovery_slot { self.autosave_job = Some(job) } else { self.save_job = Some(job) }
                continue;
            }
            self.record_stack_changes();
            let Some(mesh) = &self.mesh else { continue };
            let mut settings = self.settings();
            if recovery {
                settings.project_path = self.project_path.clone();
            }
            job.copying = Some(project::Snapshot::take(&self.rs.device, &self.rs.queue, mesh, &self.sets, settings, staging));
            job.state = self.history.state();
            if recovery_slot {
                self.autosave_job = Some(job);
            } else {
                self.save_job = Some(job);
            }
        }
    }

    fn poll_saves(&mut self, ctx: &egui::Context) {
        self.advance_saves();
        if let Some((job, outcome)) = finished(&mut self.save_job, ctx) {
            match outcome {
                Ok(()) if job.document == self.document => {
                    self.saved_state = job.state;
                    self.project_path = Some(job.path.clone());
                    self.toast = Some((format!("Saved {}", home_relative(&job.path)), self.now));
                    if !self.unsaved() {
                        self.discard_recovery();
                    }
                    if let Some((then, true)) = self.pending.take() {
                        self.carry_out(then);
                    }
                }
                // Work that has since been closed; nothing here to update.
                Ok(()) => {}
                Err(e) => {
                    log::error!("{e:#}");
                    self.toast = Some((format!("Couldn't save: {e:#}"), self.now));
                    // Ask again rather than carry on as if it had saved.
                    if let Some((_, waiting)) = &mut self.pending {
                        *waiting = false;
                    }
                }
            }
        }
        if let Some((job, outcome)) = finished(&mut self.autosave_job, ctx) {
            match outcome {
                Ok(()) if job.document == self.document && self.unsaved() => self.recovery_state = Some(job.state),
                // Saved or let go while it was writing: the copy isn't needed.
                Ok(()) => {
                    let _ = std::fs::remove_file(&job.path);
                }
                Err(e) => log::warn!("couldn't keep a recovery copy: {e:#}"),
            }
        }
    }

    /// Keep a recovery copy of unsaved work: after a short pause in editing, at most every
    /// [`AUTOSAVE_EVERY`] seconds, never mid-stroke.
    /// Keeps the brush settings for the next session, once they've stopped changing for a moment.
    fn remember_brush(&mut self, ctx: &egui::Context) {
        self.brush.dots = Some([self.primary.to_array(), self.secondary.to_array()]);
        let Ok(value) = serde_json::to_value(&self.brush) else { return };
        let current = (value, self.brush.curve);
        match &self.brush_change {
            Some((last, _)) if *last == current => {}
            _ => self.brush_change = Some((current, self.now)),
        }
        let Some(((brush, curve), at)) = &self.brush_change else { return };
        if self.now - at >= BRUSH_SETTLE {
            self.tips.set_brush(brush, *curve);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(BRUSH_SETTLE));
        }
        self.sync_look();
        if let Some(at) = self.looks_change {
            if self.now - at >= BRUSH_SETTLE {
                if let Ok(v) = serde_json::to_value(&self.looks) {
                    self.tips.set_material_looks(&v);
                }
                self.looks_change = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(BRUSH_SETTLE));
            }
        }
    }

    /// What a material is called in `looks` (and among the recent ones): the shelf's own key for
    /// it. `None` for one that isn't kept by name, like a graph being built or a pattern drawn.
    fn look_key_for(&self, source: &Source) -> Option<String> {
        match source {
            Source::Material(m) => Some(format!("starter:{}", m.name())),
            Source::Graph(g) => crate::catalogue::named(g).map(|m| format!("library:{}", m.name)).or_else(|| self.my_materials.iter().find(|m| m.graph == *g).map(|m| format!("mine:{}", m.name))),
            Source::File(p) => Some(self.my_materials.iter().find(|m| m.maps_path().as_ref() == Some(p)).map_or_else(|| format!("file:{}", p.display()), |m| format!("mine:{}", m.name))),
            _ => None,
        }
    }

    /// Keeps what the picked material is painted with (scale, turn, height, glow...) once it's
    /// changed from how picking it left it, so picking it again brings it back.
    fn sync_look(&mut self) {
        let (Some(key), true) = (&self.look_key, self.brush.use_texture) else { return };
        let look = MaterialLook::of(&self.brush);
        match self.looks.iter_mut().find(|(k, _)| k == key) {
            Some((_, kept)) if *kept == look => return,
            Some((_, kept)) => *kept = look,
            None if self.look_base.as_ref() == Some(&look) => return,
            None => {
                self.looks.insert(0, (key.clone(), look));
                self.looks.truncate(LOOKS_KEPT);
            }
        }
        self.looks_change = Some(self.now);
    }

    /// The picked material back to how it starts: what was kept for it is forgotten, and it's
    /// picked again as if for the first time.
    fn reset_material(&mut self) {
        let Some(source) = self.brush.texture.clone() else { return };
        if let Some(key) = self.look_key.take() {
            self.looks.retain(|(k, _)| *k != key);
            self.looks_change = Some(self.now);
        }
        self.brush.texture = None;
        self.pick_texture(source);
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        // The benchmark times its own save; an autosave alongside would muddle it.
        if self.bench.is_some() {
            return;
        }
        let state = self.history.state();
        if state != self.last_change.0 {
            self.last_change = (state, self.now);
        }
        if !self.unsaved() || self.recovery_state == Some(state) || self.autosave_job.is_some() || self.stroke.is_some() || self.closing {
            return;
        }
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let wait = (AUTOSAVE_PAUSE - (self.now - self.last_change.1)).max(AUTOSAVE_EVERY - (self.now - self.last_autosave));
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        let Some(path) = self.recovery_path.clone().or_else(|| project::new_recovery_path(&self.work_name())) else { return };
        self.recovery_path = Some(path.clone());
        self.last_autosave = self.now;
        self.start_save(path, true);
    }

    /// The work is saved or let go: its recovery copy goes.
    fn discard_recovery(&mut self) {
        if self.recovery_state.take().is_some() {
            if let Some(path) = &self.recovery_path {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// "Save changes?" while something waits to replace the open work.
    fn save_changes_modal(&mut self, ctx: &egui::Context) {
        let Some((then, waiting)) = &self.pending else { return };
        let waiting = *waiting;
        let doing = match then {
            Pending::Open(_) => "Opening another file closes this one.",
            Pending::Close => "Umber is closing.",
        };
        let name = self.work_name();
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("save-changes")).frame(theme::panel_frame().inner_margin(Margin::same(24))).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(egui::RichText::new(format!("Save changes to {name}?")).font(theme::semibold(17.0)));
            ui.add_space(6.0);
            let note = if waiting { "Saving…".to_owned() } else { format!("{doing} Changes since the last save are lost if you don't save them.") };
            ui.label(egui::RichText::new(note).color(pal().text_2));
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, if waiting { "Saving…" } else { "Save" }, true, 36.0).clicked() && !waiting {
                    choice = Some(0);
                }
                if widgets::button(ui, "Don't save", false, 36.0).clicked() {
                    choice = Some(1);
                }
                if widgets::button(ui, "Cancel", false, 36.0).clicked() {
                    choice = Some(2);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(2);
        }
        match choice {
            Some(0) => {
                if self.save(false) {
                    if let Some((_, waiting)) = &mut self.pending {
                        *waiting = true;
                    }
                }
            }
            Some(1) => {
                if let Some((then, _)) = self.pending.take() {
                    self.carry_out(then);
                }
            }
            Some(_) => self.pending = None,
            None => {}
        }
    }

    /// The window close button: ask about unsaved work, otherwise tidy up and go.
    fn handle_close(&mut self, ctx: &egui::Context) {
        if self.closing || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        // A decal being placed counts as work, so closing asks about it.
        self.set_down_decal();
        if self.unsaved() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.pending.is_none() {
                self.pending = Some((Pending::Close, false));
            }
        } else {
            self.carry_out(Pending::Close);
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.mesh {
            None => "Umber".to_owned(),
            Some(_) if self.unsaved() => format!("● {} · Umber", self.work_name()),
            Some(_) => format!("{} · Umber", self.work_name()),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf())).collect());
        // Images dropped on a model become layers; anything else is opened.
        // Shared materials go to your materials (asked first), not into the work.
        let (shared, dropped): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| library::is_material_file(p) || material_maker::is_ptex(p));
        for path in &shared {
            self.offer_material(path);
        }
        // A font file dropped on the window becomes the font for lettering.
        let (font_files, dropped): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| crate::fonts::is_font_file(p));
        if let Some(path) = font_files.first() {
            self.use_font_file(path.clone());
        }
        let (images, others): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| is_image(p));
        if let Some(path) = others.first() {
            self.open_path(path);
        } else if !images.is_empty() && self.mesh.is_some() {
            self.import_images(images);
        }
        // Every key comes from the command registry. Only typing in a text field holds back the
        // plain keys and undo (the field has its own); a clicked button or slider also holds
        // egui focus, and must not swallow them.
        let typing = ctx.text_edit_focused();
        // Space is held for navigation, never sent on to the focused button (egui presses it).
        self.space_held = !typing && ctx.input_mut(|i| {
            while i.consume_key(egui::Modifiers::NONE, egui::Key::Space) {}
            i.key_down(egui::Key::Space)
        });
        self.stencil_key(ctx);
        // Undo runs when Ctrl+Z is let go, not pressed, and not at all if the view was dragged
        // while it was held: that drag was a pan. Holding it never repeats.
        let undo_keys = commands::keys(Cmd::Undo);
        let (events, focused) = ctx.input(|i| (i.events.clone(), i.focused));
        let mut pressed: Vec<(egui::Key, egui::Modifiers)> = Vec::new();
        // Clipboard keys come through as keys (see main.rs); a text field being typed in gets
        // them as the clipboard requests it listens for instead.
        if typing {
            for e in &events {
                if let egui::Event::Key { key, pressed: true, modifiers, .. } = e
                    && modifiers.command_only()
                {
                    let cmd = match key {
                        egui::Key::C => Some(egui::ViewportCommand::RequestCopy),
                        egui::Key::X => Some(egui::ViewportCommand::RequestCut),
                        egui::Key::V => Some(egui::ViewportCommand::RequestPaste),
                        _ => None,
                    };
                    if let Some(cmd) = cmd {
                        ctx.send_viewport_cmd(cmd);
                    }
                }
            }
        }
        for e in &events {
            let egui::Event::Key { key, pressed: down, repeat, modifiers, .. } = e else { continue };
            if !typing && let Some(k) = undo_keys.iter().find(|k| k.matches(*key, *modifiers)) && *down {
                if !repeat && self.undo_held.is_none() {
                    self.undo_held = Some(false);
                    self.undo_key = Some(*k);
                }
            } else if !down && self.undo_key.is_some_and(|k| k.key == *key) {
                if let (Some(false), Some(k)) = (self.undo_held.take(), self.undo_key.take()) {
                    let mut m = egui::Modifiers::NONE;
                    m.command = k.ctrl;
                    m.ctrl = k.ctrl;
                    m.shift = k.shift;
                    pressed.push((k.key, m));
                }
            } else if *down && !(*repeat && *key == egui::Key::N) {
                pressed.push((*key, *modifiers));
            }
        }
        let undo_key = self.undo_key.map(|k| k.key);
        if !focused || undo_key.is_some_and(|uk| !ctx.input(|i| i.key_down(uk)) && !events.iter().any(|e| matches!(e, egui::Event::Key { key, .. } if *key == uk))) {
            self.undo_held = None;
            self.undo_key = None;
        }
        for (key, mods) in pressed {
            let Some((cmd, k)) = commands::command_for(key, mods) else { continue };
            let c = commands::get(cmd);
            if typing && (!k.ctrl || matches!(c.cmd, Cmd::Undo | Cmd::Redo | Cmd::Copy | Cmd::Cut | Cmd::Paste | Cmd::SelectAll)) {
                continue;
            }
            // While the palette or the sheet is up, only the keys with Ctrl (and ? to close the sheet) work.
            if (self.palette.open || self.shortcuts_open) && !k.ctrl && c.cmd != Cmd::Shortcuts {
                continue;
            }
            match self.unavailable(c.cmd) {
                None => self.run(c.cmd),
                // Enter and Escape with no decal being placed: nothing to say.
                Some(_) if matches!(c.cmd, Cmd::SetDownDecal | Cmd::RemoveDecal) => {}
                Some(why) => self.toast = Some((format!("{}: {why}.", c.name.trim_end_matches('…')), self.now)),
            }
        }
    }

    // ---------------------------------------------------------------- commands

    /// Why `cmd` can't run right now, in a few plain words, or `None` if it can.
    fn unavailable(&self, cmd: Cmd) -> Option<String> {
        let model = self.mesh.as_ref();
        let no_model = || Some("Open a model first".to_owned());
        let set = self.sets.get(self.active_set);
        let layer = set.and_then(|s| s.layers.get(s.selected));
        match cmd {
            Cmd::Tool(Tool::Blur) if self.mask_mode => Some("Blur softens paint: leave Mask mode first".into()),
            Cmd::SaveColour if self.brush.palette.as_ref().is_some_and(|l| l.contains(&[self.primary.r(), self.primary.g(), self.primary.b()])) => {
                Some("This colour is already in your colours".into())
            }
            Cmd::SaveColour if self.brush.palette.as_ref().is_some_and(|l| l.len() >= palette::MAX) => Some("Your colours are full: drop one first".into()),
            Cmd::ForgetColour if !self.brush.palette.as_ref().is_some_and(|l| l.contains(&[self.primary.r(), self.primary.g(), self.primary.b()])) => {
                Some("This colour isn't in your colours: tap one in the strip first".into())
            }
            Cmd::Save | Cmd::SaveAs if model.is_none() => no_model(),
            Cmd::Save | Cmd::SaveAs if self.save_job.is_some() => Some("Already saving".into()),
            Cmd::Export if model.is_none() => no_model(),
            Cmd::Export if !model.is_some_and(|m| m.has_uvs) => Some("Unwrap it first, so its maps line up".into()),
            Cmd::Export if self.export_job.is_some() => Some("Already exporting".into()),
            Cmd::ExportMaps if model.is_none() => no_model(),
            Cmd::ExportPsd(_) => self.psd_unavailable(false),
            Cmd::ImportPsd(_) => self.psd_unavailable(true),
            Cmd::SaveImage | Cmd::SaveVideo if model.is_none() => no_model(),
            Cmd::SaveImage | Cmd::SaveVideo if self.render_out.job.is_some() => Some("Already rendering".into()),
            Cmd::Bake | Cmd::MarkSeams if model.is_none() => no_model(),
            Cmd::UpdateModel if model.is_none() => Some("Open the model or project to update first".into()),
            Cmd::UpdateModel if !model.is_some_and(|m| m.has_uvs) => Some("Unwrap it first: the paint is found again through its UVs".into()),
            Cmd::UpdateModel if self.remodeling.is_some() => Some("Already updating the model".into()),
            Cmd::FillNewLayer | Cmd::ImportImages if model.is_none() => no_model(),
            Cmd::FillNewLayer | Cmd::ResetMaterial if self.brush.texture.is_none() => Some("Pick a material or texture for the brush first (the colour circles)".into()),
            Cmd::Bake if !model.is_some_and(|m| m.has_uvs) => Some("Unwrap it first: bakes are laid out in the UVs".into()),
            Cmd::ExportMaps if !model.is_some_and(|m| m.has_uvs) => Some("Unwrap it first, so its maps line up".into()),
            Cmd::ExportMaps if self.maps_job.is_some() => Some("Already writing maps".into()),
            Cmd::Undo if self.decal.is_none() && !self.history.can_undo() => Some("Nothing to undo".into()),
            Cmd::SetDownDecal | Cmd::RemoveDecal if self.decal.is_none() => Some("No decal is being placed. Click the model with the Decal tool to place one".into()),
            Cmd::Redo if !self.history.can_redo() => Some("Nothing to redo".into()),
            Cmd::Frame if model.is_none() => no_model(),
            Cmd::PartsPanel | Cmd::HidePart | Cmd::IsolatePart | Cmd::ShowAllParts if model.is_none() => no_model(),
            Cmd::ShowAllParts if self.visibility.is_clear() => Some("Every part is showing already".into()),
            Cmd::NewPaintLayer | Cmd::NewFillLayer | Cmd::NewFilter(_) if set.is_none() => no_model(),
            Cmd::AddMask | Cmd::MaskMode | Cmd::DuplicateLayer | Cmd::RenameLayer | Cmd::DeleteLayer | Cmd::LayerUp | Cmd::LayerDown if set.is_none() => no_model(),
            Cmd::AddMask | Cmd::MaskMode | Cmd::DuplicateLayer | Cmd::RenameLayer | Cmd::DeleteLayer | Cmd::LayerUp | Cmd::LayerDown if layer.is_none() => {
                Some("Select a layer first".into())
            }
            Cmd::AddMask if layer.is_some_and(|l| l.mask.is_some()) => Some("This layer has a mask already".into()),
            Cmd::MergeDown | Cmd::FlattenFolder | Cmd::AlphaLock | Cmd::CopyLayer | Cmd::PasteLayer if set.is_none() => no_model(),
            Cmd::MergeDown | Cmd::FlattenFolder | Cmd::AlphaLock | Cmd::CopyLayer if layer.is_none() => Some("Select a layer first".into()),
            Cmd::MergeDown if set.is_some_and(|s| s.selected == 0) => Some("There's no layer under it to merge into".into()),
            Cmd::MergeDown => set.and_then(|s| s.selected.checked_sub(1).and_then(|l| s.layers.get(l)).zip(s.layers.get(s.selected))).and_then(|(lo, up)| layer_merge::blocker(lo, up)).map(str::to_owned),
            Cmd::FlattenFolder => set.and_then(|s| layer_merge::flatten_blocker(&s.layers, s.selected)).map(str::to_owned),
            Cmd::AlphaLock if !layer.is_some_and(|l| matches!(l.kind, LayerKind::Paint)) => Some("Alpha lock is for paint layers: a fill covers everything already".into()),
            Cmd::StencilAdjust | Cmd::StencilShow if self.stencil_unavailable().is_some() => self.stencil_unavailable(),
            Cmd::EditDecal | Cmd::FlattenDecal if set.is_none() => no_model(),
            Cmd::EditDecal | Cmd::FlattenDecal if !layer.is_some_and(|l| l.decal.is_some()) => Some("The selected layer isn't a decal layer: place one with the Decal tool, with Own layer on".into()),
            Cmd::EditDecal if self.flat.is_some() => Some("Works on the model: stand it back up first (Texture view off)".into()),
            Cmd::PasteLayer if self.layer_clip.is_none() => Some("Nothing copied yet. Copy layer keeps the selected one".into()),
            Cmd::SelectAll | Cmd::Deselect | Cmd::InvertSelection | Cmd::MaskFromSelection if set.is_none() => no_model(),
            Cmd::Deselect | Cmd::InvertSelection | Cmd::MaskFromSelection if !self.sets.iter().any(|s| s.selection.is_some()) => {
                Some("Nothing is selected. The Select tool picks part of the model".into())
            }
            Cmd::MaskFromSelection if layer.is_none() => Some("Select a layer first".into()),
            Cmd::Copy | Cmd::Cut | Cmd::Paste if model.is_none() => no_model(),
            Cmd::Copy | Cmd::Cut | Cmd::Paste | Cmd::Tool(Tool::Decal) if self.flat.is_some() => Some("Works on the model: stand it back up first (Texture view off)".into()),
            Cmd::FlatView | Cmd::SideBySide if model.is_none() => no_model(),
            Cmd::TextureSize(_) | Cmd::MaterialSize(_) if model.is_none() => no_model(),
            Cmd::FlatView | Cmd::SideBySide if !model.is_some_and(|m| m.has_uvs) => Some("Needs UVs to lay the texture out. Unwrap makes them".into()),
            Cmd::Copy | Cmd::Cut if !layer.is_some_and(|l| l.is_paint()) => Some("Copy takes paint from a paint layer; pick one in the layer list".into()),
            Cmd::Paste if self.clipboard.is_none() => Some("Nothing copied yet. Select part of a layer and press Ctrl+C".into()),
            Cmd::NewFolder if set.is_none() => no_model(),
            Cmd::Practice(i) if practice::path(i as usize).is_none() => Some("Its file isn't beside Umber".into()),
            Cmd::MaterialAge(_) | Cmd::MaterialWear(_) if self.layer_starter().is_none() => {
                Some("Select a layer filled with a starter material (from the shelf, with New material layer)".into())
            }
            Cmd::SaveSmartMaterial if !layer.is_some() => Some("Select a folder of layers first".into()),
            Cmd::SaveSmartMask if !layer.is_some_and(|l| l.smart.is_some() && l.mask.is_some()) => Some("Needs a layer with a smart mask: Mask, From…, then Edges, Crevices or another".into()),
            Cmd::Smart(_) | Cmd::Wetness if model.is_none() => no_model(),
            Cmd::Smart(_) if !model.is_some_and(|m| m.has_uvs) => Some("Needs UVs. Unwrap makes them".into()),
            Cmd::MaskFollowsPaint if layer.is_none() => Some("Select a layer first".into()),
            Cmd::MaskFollowsPaint if layer.is_some_and(|l| l.is_folder() || l.filter_settings().is_some()) => Some("Select a paint or fill layer".into()),
            Cmd::MaskFromId | Cmd::MaskFrom(_) if layer.is_none() => Some("Select a layer first".into()),
            Cmd::MaskFromId | Cmd::MaskFrom(_) if !model.is_some_and(|m| m.has_uvs) => Some("Needs UVs. Unwrap makes them".into()),
            Cmd::LeaveFolder if set.is_none() => no_model(),
            Cmd::LeaveFolder if !layer.is_some_and(|l| l.is_folder() || l.in_folder) => Some("The selected layer isn't in a folder".into()),
            Cmd::LayerUp | Cmd::LayerDown if set.is_some_and(|s| texset::move_in_stack(&mut s.layers.clone(), s.selected, cmd == Cmd::LayerUp).is_none()) => {
                Some(if cmd == Cmd::LayerUp { "It's at the top already".into() } else { "It's at the bottom already".into() })
            }
            Cmd::JoinTiles if tiles::joinable(&self.sets).is_empty() => Some("No UDIM tiles are waiting to be joined".into()),
            Cmd::MoveToNewTile | Cmd::PackOverTiles if !model.is_some_and(|m| m.has_uvs) => Some("Needs UVs. Unwrap makes them".into()),
            Cmd::MoveToNewTile | Cmd::PackOverTiles if self.unwrap_job.is_some() => Some("Already working on it".into()),
            Cmd::StraightenIslands | Cmd::PinIslands | Cmd::MatchDensity | Cmd::PackIntoSpace | Cmd::MoveToNewTile if self.picked_islands.is_empty() => Some("Pick an island first: Arrange UV islands, then tap one".into()),
            Cmd::UvRelax | Cmd::UvUnfold | Cmd::UvStraightenStrip if self.solve_job.is_some() => Some("Already working on it".into()),
            Cmd::UvRelax | Cmd::UvUnfold | Cmd::UvStraightenStrip if !self.arranging || !self.uv_anything_picked() => Some("Pick something first: Arrange UV islands, then tap an island, point, edge or face".into()),
            Cmd::UvMakeIsland if !self.arranging || self.uv_pick != uv_edit::Pick::Faces || self.uv_picked.is_empty() => Some("Pick faces first: Arrange UV islands, Faces, then drag over the model".into()),
            Cmd::UvStitch | Cmd::UvSplit if !self.arranging || self.uv_pick != uv_edit::Pick::Edges || self.uv_picked.is_empty() => Some("Pick edges first: Arrange UV islands, Edges, then tap one".into()),
            Cmd::UvPinPoints if !self.arranging || self.uv_pick == uv_edit::Pick::Islands || self.uv_picked.is_empty() => Some("Pick points first: Arrange UV islands, Points, then tap one".into()),
            Cmd::DensityView if !model.is_some_and(|m| m.has_uvs) => Some("Needs UVs to measure. Unwrap makes them".into()),
            Cmd::Unwrap(_) | Cmd::Repack if model.is_none() => no_model(),
            Cmd::Unwrap(_) | Cmd::Repack if self.unwrap_job.is_some() => Some("Already working on it".into()),
            Cmd::Repack if !model.is_some_and(|m| m.has_uvs) => Some("Needs UVs to repack. Unwrap makes them".into()),
            Cmd::Repack if self.uv_health.as_ref().is_some_and(|(s, h, _)| *s == self.active_set && h.unusable()) => {
                Some("Needs UVs to repack. Unwrap makes them".into())
            }
            Cmd::ResetTips if !self.tips.any_hidden() => Some("Every tip is still on".into()),
            Cmd::ResetLighting if !self.lighting_moved() => Some("The lighting is as Umber starts".into()),
            Cmd::History if !self.history.can_undo() && !self.history.can_redo() => Some("Nothing done yet to go back to".into()),
            _ => None,
        }
    }

    /// For commands that choose something: whether it's the current choice.
    fn cmd_on(&self, cmd: Cmd) -> Option<bool> {
        let b = &self.brush;
        Some(match cmd {
            Cmd::Tool(t) => self.tool == t,
            Cmd::SelectShape(shape) => self.tool == Tool::Select && self.brush.select_shape == shape,
            Cmd::ObjectUnit(u) => self.brush.select_unit == u,
            Cmd::FillReach(r) => self.brush.fill_reach == r,
            Cmd::MaskMode => self.mask_mode,
            Cmd::Turntable => self.turntable,
            Cmd::FlatView => self.flat.is_some() && self.split.is_none(),
            Cmd::SideBySide => self.split.is_some(),
            Cmd::MarkSeams => self.marking_seams && self.seam_way == SeamWay::Edges,
            Cmd::SeamLoops => self.marking_seams && self.seam_way == SeamWay::Loops,
            Cmd::ArrangeIslands => self.arranging,
            Cmd::UvPick(i) => self.arranging && self.uv_pick == uv_pick_of(i),
            Cmd::UvBrush(i) => self.arranging && self.uv_brush == Some(uv_brush_of(i)),
            Cmd::DecalWrap => self.brush.decal_wrap,
            Cmd::HideSeams => self.hide_seams,
            Cmd::AcrossSeams => self.brush.across_seams,
            Cmd::DensityView => self.density_view,
            Cmd::SeamTrace => self.marking_seams && self.seam_way == SeamWay::Trace,
            Cmd::TextureSize(i) => {
                let n = texset::SIZES[i as usize % texset::SIZES.len()];
                texset::size() == n && self.sets.iter().all(|s| s.size == n)
            }
            Cmd::MaterialSize(i) => self.sets.get(self.active_set).is_some_and(|s| s.size == texset::SIZES[i as usize % texset::SIZES.len()]),
            Cmd::MaterialAge(i) => self.layer_starter().is_some_and(|st| (st.age - commands::LEVELS[i as usize % 3]).abs() < 0.005),
            Cmd::MaterialWear(i) => self.layer_starter().is_some_and(|st| (st.wear - commands::LEVELS[i as usize % 3]).abs() < 0.005),
            Cmd::UiScale(i) => (self.tips.ui_scale() - UI_SCALES[i as usize % UI_SCALES.len()]).abs() < 0.01,
            Cmd::TogglePanels => self.tips.panels_hidden(),
            Cmd::Parallax => self.parallax,
            Cmd::Occlusion => self.occlusion,
            Cmd::LightTheme(light) => theme::is_light() == light,
            Cmd::Generator => self.generator.is_some(),
            Cmd::PhotoMaterial => self.photo.is_open(),
            Cmd::Mirror(axis) => self.mirror_mask() & axis.bit() != 0,
            Cmd::MirrorCentre => self.picking_mirror_centre,
            Cmd::Light(p) => self.light_preset == p && !(self.env_on && self.renderer.has_environment()),
            Cmd::View(v) => self.view_mode == v,
            Cmd::Wireframe => self.wireframe,
            Cmd::Radial(a) => self.brush.radial_axis == Some(a),
            Cmd::RadialCount(n) => self.brush.radial_axis.is_some() && self.brush.radial_count == n as u32,
            Cmd::Ortho => self.camera.ortho,
            Cmd::Snap(s) => self.camera.snapped() == Some(s),
            Cmd::Workspace(w) => self.workspace == w,
            Cmd::PaintColour if self.tool == Tool::Decal => b.decal_channels[0],
            Cmd::PaintRough if self.tool == Tool::Decal => b.decal_channels[1],
            Cmd::PaintMetal if self.tool == Tool::Decal => b.decal_channels[2],
            Cmd::PaintHeight if self.tool == Tool::Decal => b.decal_channels[3],
            Cmd::PaintColour => b.paint_colour,
            Cmd::PaintRough => b.paint_rough,
            Cmd::PaintMetal => b.paint_metal,
            Cmd::PaintHeight => b.paint_height,
            Cmd::PaintGlow => b.paint_glow,
            Cmd::PaintAlpha => b.paint_alpha,
            Cmd::PaintCoat => b.paint_coat,
            Cmd::PaintSheen => b.paint_sheen,
            Cmd::PaintSubsurface => b.paint_subsurface,
            Cmd::PaintAniso => b.paint_aniso,
            Cmd::PaintTransmission => b.paint_transmission,
            Cmd::BrushTexture => b.use_texture,
            Cmd::ReachAll => b.stroke_reach == Reach::All,
            Cmd::ReachFace => b.stroke_reach == Reach::Face,
            Cmd::Stats => self.stats.open,
            Cmd::YourColours => b.palette_shown,
            Cmd::TurnAbout(p) => self.cam_prefs.pivot == p,
            Cmd::Turning(t) => self.cam_prefs.turning == t,
            Cmd::ZoomToCursor => self.cam_prefs.zoom_to_cursor,
            Cmd::SpinOnFlick => self.cam_prefs.momentum,
            _ => return None,
        })
    }

    fn run(&mut self, cmd: Cmd) {
        if let Some(p) = &mut self.practice {
            p.saw(practice::Done::Cmd(cmd));
        }
        // A decal being placed is set down before anything that changes the work, saves it or
        // sends it anywhere. Undo takes it away instead.
        let keeps_decal = matches!(
            cmd,
            Cmd::Undo
                | Cmd::RemoveDecal
                | Cmd::Tool(Tool::Decal)
                | Cmd::BrushSmaller
                | Cmd::BrushBigger
                | Cmd::SwapColours
                | Cmd::ColourPanel
                | Cmd::PaintColour
                | Cmd::PaintRough
                | Cmd::PaintMetal
                | Cmd::PaintHeight
                | Cmd::PaintGlow
                | Cmd::PaintAlpha
                | Cmd::PaintCoat
                | Cmd::PaintSheen
                | Cmd::PaintSubsurface
                | Cmd::PaintAniso
                | Cmd::DecalPicture
                | Cmd::Frame
                | Cmd::PartsPanel
                | Cmd::HidePart
                | Cmd::IsolatePart
                | Cmd::ShowAllParts
                | Cmd::CameraSettings
                | Cmd::TurnAbout(_)
                | Cmd::Turning(_)
                | Cmd::ZoomToCursor
                | Cmd::SpinOnFlick
                | Cmd::View(_)
                | Cmd::CycleView(_)
                | Cmd::Wireframe
                | Cmd::Snap(_)
                | Cmd::Ortho
                | Cmd::Stats
                | Cmd::YourColours
                | Cmd::SaveColour
                | Cmd::ForgetColour
                | Cmd::Palette
                | Cmd::Shortcuts
        );
        if !keeps_decal {
            self.set_down_decal();
        }
        match cmd {
            Cmd::Open => self.open_dialog(),
            Cmd::UpdateModel => self.update_model_dialog(),
            Cmd::Save => {
                self.save(false);
            }
            Cmd::SaveAs => {
                self.save(true);
            }
            Cmd::Export => self.export_to_godot(),
            Cmd::ExportMaps => self.export_maps(),
            Cmd::ExportPsd(map) => self.export_psd(map),
            Cmd::ImportPsd(map) => self.import_psd(map),
            Cmd::SaveImage => self.render_out.show(RenderKind::Image),
            Cmd::SaveVideo => self.render_out.show(RenderKind::Video),
            Cmd::Bake => self.bake_maps(),
            Cmd::BakeHighPoly => self.choose_high_poly(),
            Cmd::ExportGraphShader => self.export_graph_shader(),
            Cmd::ImportMaterial => self.import_material(),
            Cmd::PhotoMaterial => self.photo_material_toggle(),
            Cmd::BrowseFreeMaterials => {
                self.workspace = Workspace::Materials;
                self.graph_open = false;
                self.mm_open = false;
                self.cc0.materials_open = true;
            }
            Cmd::BrowseFreeHdris => self.cc0.hdri_open = true,
            Cmd::MaterialMakerLibrary => {
                self.workspace = Workspace::Materials;
                self.graph_open = false;
                self.mm_open = true;
            }
            Cmd::ExportMaterial => {
                let name = self.my_materials.iter().find(|m| m.graph == self.graph).map_or_else(|| "My material".to_owned(), |m| m.name.clone());
                self.export_material(library::Saved { name, graph: self.graph.clone(), ..Default::default() });
            }
            Cmd::SaveMaterial => {
                self.workspace = Workspace::Materials;
                self.graph_open = true;
                let name = self.my_materials.iter().find(|m| m.graph == self.graph).map(|m| m.name.clone()).unwrap_or_default();
                self.save_name = Some(name);
                self.focus_save_name = true;
            }
            Cmd::UvPick(i) => {
                if !self.arranging {
                    self.run(Cmd::ArrangeIslands);
                }
                self.set_uv_pick(uv_pick_of(i));
            }
            Cmd::ArrangeIslands => {
                self.arranging = !self.arranging;
                if self.arranging {
                    self.workspace = Workspace::Uv;
                    self.marking_seams = false;
                    if self.flat.is_none() && self.split.is_none() {
                        self.toggle_flat();
                    }
                }
            }
            Cmd::StraightenIslands => self.island_op(IslandOp::Straighten),
            Cmd::UvRelax => self.uv_solve(Solve::Relax),
            Cmd::UvUnfold => self.uv_solve(Solve::Unfold),
            Cmd::UvStraightenStrip => self.uv_solve(Solve::Strip),
            Cmd::UvPinPoints => self.pin_uv_points(),
            Cmd::UvStitch => self.uv_stitch(),
            Cmd::StackIslands => self.stack_islands(),
            Cmd::UvMakeIsland => self.uv_make_island(),
            Cmd::AcrossSeams => self.brush.across_seams = !self.brush.across_seams,
            Cmd::DecalWrap => {
                self.brush.decal_wrap = !self.brush.decal_wrap;
                self.repaint_decal();
            }
            Cmd::SeamsFromHardEdges => self.seams_from_hard_edges(),
            Cmd::UnstackIslands => self.unstack_islands(),
            Cmd::UvBrush(i) => {
                if !self.arranging {
                    self.run(Cmd::ArrangeIslands);
                }
                let b = uv_brush_of(i);
                self.uv_brush = if self.uv_brush == Some(b) { None } else { Some(b) };
            }
            Cmd::UvSplit => self.uv_split(),
            Cmd::PinIslands => self.island_op(IslandOp::Pin),
            Cmd::MatchDensity => self.match_density(),
            Cmd::PackIntoSpace => {
                self.workspace = Workspace::Uv;
                self.pack_into_space();
            }
            Cmd::MoveToNewTile => self.move_to_new_tile(),
            Cmd::HideSeams => {
                self.hide_seams = !self.hide_seams;
                if self.hide_seams {
                    self.unwrap_method = UnwrapMethod::Auto;
                }
                self.workspace = Workspace::Uv;
            }
            Cmd::PackOverTiles => self.pack_over_tiles(),
            Cmd::JoinTiles => self.join_waiting_tiles(),
            Cmd::DensityView => {
                self.density_view = !self.density_view;
                if self.density_view {
                    self.workspace = Workspace::Uv;
                }
            }
            Cmd::SeamLoops | Cmd::SeamTrace => {
                self.seam_way = if cmd == Cmd::SeamLoops { SeamWay::Loops } else { SeamWay::Trace };
                self.marking_seams = true;
                self.arranging = false;
                self.workspace = Workspace::Uv;
            }
            Cmd::MarkSeams => {
                self.seam_way = SeamWay::Edges;
                self.marking_seams = !self.marking_seams;
                self.arranging &= !self.marking_seams;
                if self.marking_seams {
                    self.workspace = Workspace::Uv;
                }
            }
            Cmd::FlatView => self.toggle_flat(),
            Cmd::SideBySide => {
                if self.split.take().is_none() {
                    self.split = Some(Split { layout: None, layout_width: 0.0, active: Pane::Model });
                }
                self.flat = None;
                self.tips.set_side_by_side(self.split.is_some());
            }
            Cmd::TextureSize(i) => self.change_texture_size(texset::SIZES[i as usize % texset::SIZES.len()]),
            Cmd::MaterialSize(i) => self.change_material_size(self.active_set, texset::SIZES[i as usize % texset::SIZES.len()]),
            Cmd::UiScale(i) => {
                let scale = UI_SCALES[i as usize % UI_SCALES.len()];
                self.ctx.set_zoom_factor(scale);
                self.tips.set_ui_scale(scale);
            }
            Cmd::LightTheme(light) => {
                theme::set_light(&self.ctx, light);
                self.tips.set_light_theme(light);
                // Tip and grain pictures are drawn in the panel's ink, so draw them again.
                self.tip_thumbs.clear();
                self.grain_thumbs.clear();
                self.brush_stamp = None;
                self.uv_health = None;
            }
            Cmd::TogglePanels => {
                let hidden = !self.tips.panels_hidden();
                self.tips.set_panels_hidden(hidden);
                if hidden {
                    let key = commands::key_label(Cmd::TogglePanels).unwrap_or_default();
                    self.toast = Some((format!("Panels folded away. {key} brings them back."), self.now));
                }
            }
            Cmd::RadialMenu => {
                self.radial = match self.radial {
                    Some(_) => None,
                    None => Some(self.ctx.input(|i| i.pointer.hover_pos()).unwrap_or(self.view.0.center())),
                };
            }
            Cmd::Generator => {
                self.generator = match self.generator.take() {
                    Some(_) => None,
                    None => Some(match &self.brush.texture {
                        Some(Source::Generated(g)) => g.clone(),
                        _ => generators::Kind::Bricks.starter(),
                    }),
                };
            }
            Cmd::Mirror(axis) => self.toggle_mirror(axis),
            Cmd::MirrorCentre => {
                self.picking_mirror_centre = !self.picking_mirror_centre;
                if self.picking_mirror_centre {
                    if self.mirror_mask() == 0 && self.brush.radial_axis.is_none() {
                        self.toggle_mirror(Axis::X);
                    }
                    self.toast = Some(("Tap the model where the mirrors should cross.".into(), self.now));
                }
            }
            Cmd::MirrorMiddle => {
                self.brush.mirror_centre = None;
                self.picking_mirror_centre = false;
            }
            Cmd::FillNewLayer => self.fill_new_layer(),
            Cmd::ResetMaterial => self.reset_material(),
            Cmd::ImportImages => self.import_dialog(),
            Cmd::Turntable => self.turntable = !self.turntable,
            Cmd::LightingPanel => {
                self.light_open = !self.light_open;
                self.camera_open = false;
                self.parts_open = false;
            }
            Cmd::PartsPanel => {
                self.parts_open = !self.parts_open;
                self.light_open = false;
                self.camera_open = false;
                self.views_open = false;
            }
            Cmd::HidePart | Cmd::IsolatePart => {
                let isolate = cmd == Cmd::IsolatePart;
                self.part_pick = Some(PartPick { isolate });
                let what = if isolate { "show only" } else { "hide" };
                self.toast = Some((format!("Tap the model to {what} the part you tap. Esc changes your mind."), self.now));
            }
            Cmd::ShowAllParts => {
                self.visibility.show_all();
                self.apply_visibility();
                self.toast = Some(("Every part is showing.".into(), self.now));
            }
            Cmd::Light(p) => {
                self.light_preset = p;
                self.env_on = false;
            }
            Cmd::LoadEnvironment => self.open_environment(),
            Cmd::ResetLighting => self.reset_lighting(),
            Cmd::ExportFolder => {
                self.pick_export_dir();
            }
            // Goes through handle_close like the window's close button.
            Cmd::Quit => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Undo if self.decal.is_some() => self.remove_decal(),
            Cmd::Undo => self.undo(),
            Cmd::Redo => self.redo(),
            Cmd::Tool(t) => match self.unavailable(cmd) {
                Some(why) if t == Tool::Blur => self.toast = Some((why, self.now)),
                _ => self.tool = t,
            },
            Cmd::YourColours => self.brush.palette_shown = !self.brush.palette_shown,
            Cmd::SaveColour => self.keep_colour(),
            Cmd::ForgetColour => {
                let c = [self.primary.r(), self.primary.g(), self.primary.b()];
                self.drop_colour(c);
            }
            Cmd::SelectShape(shape) => {
                self.tool = Tool::Select;
                self.brush.select_shape = shape;
                self.lasso = None;
            }
            Cmd::ObjectUnit(unit) => {
                self.tool = Tool::Select;
                self.brush.select_shape = Shape::Object;
                self.brush.select_unit = unit;
            }
            Cmd::FillReach(reach) => {
                self.tool = Tool::Fill;
                self.brush.fill_reach = reach;
            }
            Cmd::SelectAll => self.select_all(),
            Cmd::Deselect => self.deselect(),
            Cmd::InvertSelection => self.invert_selection(),
            Cmd::MaskFromSelection => self.mask_from_selection(),
            Cmd::Copy => self.copy_selection(false),
            Cmd::Cut => self.copy_selection(true),
            Cmd::Paste => self.paste(),
            Cmd::BrushSmaller if self.tool == Tool::Decal => self.brush.decal_size = (self.brush.decal_size / 1.15).max(0.002),
            Cmd::BrushBigger if self.tool == Tool::Decal => self.brush.decal_size = (self.brush.decal_size * 1.15).min(2.0),
            // A seventh smaller or bigger, and at least a whole pixel, so small brushes step 1, 2, 3.
            Cmd::BrushSmaller => self.brush.size = (self.brush.size / 1.15).round().min(self.brush.size.round() - 1.0).max(1.0),
            Cmd::BrushBigger => self.brush.size = (self.brush.size * 1.15).round().max(self.brush.size.round() + 1.0).min(1000.0),
            Cmd::SwapColours => self.swap_dots(),
            Cmd::ColourPanel => {
                self.workspace = Workspace::Paint;
                self.colour_open = true;
            }
            Cmd::BrushTexture => {
                self.workspace = Workspace::Paint;
                self.colour_open = true;
                self.brush.use_texture = true;
                self.sync_brush_texture();
            }
            Cmd::OpenBrushTexture => self.open_brush_texture(),
            Cmd::BrushTip => {
                self.workspace = Workspace::Paint;
                if !self.tool.strokes() {
                    self.tool = Tool::Brush;
                }
                self.tip_open = true;
            }
            Cmd::OpenBrushTip => self.open_brush_tip(),
            Cmd::MaterialTab => {
                self.workspace = Workspace::Paint;
                if !self.tool.strokes() {
                    self.tool = Tool::Brush;
                }
                self.paints_tab = PaintsTab::Material;
                self.colour_was_open = true;
                self.colour_open = true;
            }
            Cmd::BrushPresets => {
                self.workspace = Workspace::Paint;
                if !self.tool.strokes() {
                    self.tool = Tool::Brush;
                }
                self.presets_open = true;
            }
            Cmd::ImportBrushes => self.import_brushes(),
            Cmd::StencilAdjust => {
                self.stencil_adjust = !self.stencil_adjust;
                self.stencil_key = Some((self.now, false));
            }
            Cmd::StencilShow => self.brush.stencil_hidden = !self.brush.stencil_hidden,
            Cmd::DecalPicture => {
                self.workspace = Workspace::Paint;
                self.tool = Tool::Decal;
                self.decal_open = true;
            }
            Cmd::OpenDecal => self.open_decal(),
            Cmd::AddDecals => self.add_decals(),
            Cmd::SetDownDecal => self.set_down_decal(),
            Cmd::RemoveDecal => self.remove_decal(),
            Cmd::ReachAll => self.brush.stroke_reach = Reach::All,
            Cmd::ReachFace => self.brush.stroke_reach = Reach::Face,
            Cmd::PenSettings => {
                // The curve lives in the brush bar, which shows for the painting tools.
                self.workspace = Workspace::Paint;
                if !self.tool.strokes() {
                    self.tool = Tool::Brush;
                }
                self.pen_open = true;
            }
            Cmd::PaintColour | Cmd::PaintRough | Cmd::PaintMetal | Cmd::PaintHeight if self.tool == Tool::Decal => {
                let i = [Cmd::PaintColour, Cmd::PaintRough, Cmd::PaintMetal, Cmd::PaintHeight].iter().position(|c| *c == cmd).unwrap_or(0);
                self.brush.decal_channels[i] = !self.brush.decal_channels[i];
            }
            Cmd::PaintColour => self.brush.paint_colour = !self.brush.paint_colour,
            Cmd::PaintRough => self.brush.paint_rough = !self.brush.paint_rough,
            Cmd::PaintMetal => self.brush.paint_metal = !self.brush.paint_metal,
            Cmd::PaintHeight => self.brush.paint_height = !self.brush.paint_height,
            Cmd::PaintGlow => self.brush.paint_glow = !self.brush.paint_glow,
            Cmd::PaintAlpha => self.brush.paint_alpha = !self.brush.paint_alpha,
            Cmd::PaintCoat => self.brush.paint_coat = !self.brush.paint_coat,
            Cmd::PaintSheen => self.brush.paint_sheen = !self.brush.paint_sheen,
            Cmd::PaintSubsurface => self.brush.paint_subsurface = !self.brush.paint_subsurface,
            Cmd::PaintAniso => self.brush.paint_aniso = !self.brush.paint_aniso,
            Cmd::PaintTransmission => self.brush.paint_transmission = !self.brush.paint_transmission,
            Cmd::NewPaintLayer => self.add_layer(false),
            Cmd::NewFillLayer => self.add_layer(true),
            Cmd::NewFilter(kind) => self.add_filter(kind),
            Cmd::AddMask => self.layer_action(LayerAction::AddMask),
            Cmd::MaskMode if self.mask_mode => self.mask_mode = false,
            Cmd::MaskMode => self.layer_action(LayerAction::AddMask),
            Cmd::DuplicateLayer => self.layer_action(LayerAction::Duplicate),
            Cmd::MergeDown => self.merge_down(),
            Cmd::EditDecal => self.edit_decal(),
            Cmd::FlattenDecal => self.flatten_decal(),
            Cmd::FlattenFolder => self.flatten_folder(),
            Cmd::AlphaLock => self.toggle_alpha_lock(),
            Cmd::CopyLayer => self.copy_layer(),
            Cmd::PasteLayer => self.paste_layer(),
            Cmd::RenameLayer => {
                if let Some(set) = self.sets.get(self.active_set) {
                    if let Some(l) = set.selected_layer() {
                        self.renaming = Some((self.active_set, set.selected, l.name.clone()));
                    }
                }
            }
            Cmd::DeleteLayer => self.layer_action(LayerAction::Delete),
            Cmd::LayerUp => self.layer_action(LayerAction::Up),
            Cmd::LayerDown => self.layer_action(LayerAction::Down),
            Cmd::NewFolder => self.layer_action(LayerAction::NewFolder),
            Cmd::MaskFrom(from) => self.mask_from_bake(from),
            Cmd::MaskFollowsPaint => {
                if let Some(set) = self.sets.get_mut(self.active_set)
                    && let Some(layer) = set.layers.get_mut(set.selected)
                {
                    layer.follows.get_or_insert_with(Default::default);
                    set.touch();
                }
            }
            Cmd::Parallax => self.parallax = !self.parallax,
            Cmd::Occlusion => self.occlusion = !self.occlusion,
            Cmd::Smart(i) => self.apply_smart(i as usize),
            Cmd::SaveSmartMaterial => self.begin_save_smart(smart_recipe::Kind::Material),
            Cmd::SaveSmartMask => self.begin_save_smart(smart_recipe::Kind::Mask),
            Cmd::ImportSmart => self.import_smart(),
            Cmd::MaterialAge(i) | Cmd::MaterialWear(i) => {
                if let Some(mut st) = self.layer_starter() {
                    let level = commands::LEVELS[i as usize % 3];
                    if matches!(cmd, Cmd::MaterialAge(_)) {
                        st.age = level;
                    } else {
                        st.wear = level;
                    }
                    let layer = self.sets.get(self.active_set).map_or(0, |s| s.selected);
                    self.weathering = Some((self.active_set, layer, st));
                    self.poll_weathering();
                }
            }
            Cmd::Practice(i) => self.start_practice(i as usize),
            Cmd::Wetness => self.add_wet_layer(),
            Cmd::MaskFromId => {
                if self.sets.get(self.active_set).is_some_and(|s| s.bakes.is_none()) {
                    self.bake_maps();
                }
                self.picking_id = true;
                self.toast = Some(("Click the part of the model the layer should show on.".into(), self.now));
            }
            Cmd::LeaveFolder => self.layer_action(LayerAction::LeaveFolder),
            Cmd::Frame => {
                if let Some(m) = &self.mesh {
                    let (c, r) = m.bounding_sphere();
                    self.camera.frame(c, r);
                    self.nav = Nav::default();
                }
            }
            Cmd::CameraSettings => self.camera_open = true,
            Cmd::Preferences => self.prefs_open = !self.prefs_open,
            Cmd::History => self.history_open = !self.history_open,
            Cmd::TurnAbout(p) => self.set_cam_prefs(CameraPrefs { pivot: p, ..self.cam_prefs }),
            Cmd::Turning(t) => self.set_cam_prefs(CameraPrefs { turning: t, ..self.cam_prefs }),
            Cmd::ZoomToCursor => self.set_cam_prefs(CameraPrefs { zoom_to_cursor: !self.cam_prefs.zoom_to_cursor, ..self.cam_prefs }),
            Cmd::SpinOnFlick => self.set_cam_prefs(CameraPrefs { momentum: !self.cam_prefs.momentum, ..self.cam_prefs }),
            Cmd::View(v) => {
                self.view_mode = v;
                // The UV workspace always shows the checker, so go where the view applies.
                if self.workspace == Workspace::Uv {
                    self.workspace = Workspace::Paint;
                }
                self.flash_view();
            }
            Cmd::CycleView(back) => {
                self.run(Cmd::View(self.view_mode.step(back)));
            }
            Cmd::Ortho => {
                self.camera.ortho = !self.camera.ortho;
                self.nav.zoom_at = None;
                self.view_flash = Some((if self.camera.ortho { "Orthographic" } else { "Perspective" }.into(), self.now));
            }
            Cmd::Snap(snap) => {
                // Straight along an axis is for drawing straight, so it goes orthographic; the
                // turntable and any spin would only turn it away again.
                self.camera.ortho = true;
                self.turntable = false;
                self.nav.spin = Vec2::ZERO;
                self.nav.zoom_at = None;
                self.camera.snap_to(snap, self.now);
                self.view_flash = Some((format!("{}, orthographic", snap.name()), self.now));
            }
            Cmd::Radial(axis) => {
                self.brush.radial_axis = if self.brush.radial_axis == Some(axis) { None } else { Some(axis) };
                if let Some(a) = self.brush.radial_axis {
                    self.toast = Some((format!("{} copies of each stroke round {}. Pick how many with Radial copies.", self.brush.radial_count, ["X", "Y", "Z"][a.index()]), self.now));
                }
            }
            Cmd::RadialCount(n) => {
                self.brush.radial_count = n as u32;
                if self.brush.radial_axis.is_none() {
                    // The one most things are round: up.
                    self.brush.radial_axis = Some(Axis::Y);
                }
            }
            Cmd::Wireframe => {
                self.wireframe = !self.wireframe;
                self.view_flash = Some((if self.wireframe { "Wireframe on" } else { "Wireframe off" }.into(), self.now));
            }
            Cmd::Workspace(w) => self.workspace = w,
            Cmd::Unwrap(method) => {
                self.unwrap_method = method;
                self.workspace = Workspace::Uv;
                self.start_unwrap(self.chosen_unwrap());
            }
            Cmd::Repack => {
                self.workspace = Workspace::Uv;
                self.start_unwrap(unwrap::Mode::Repack);
            }
            Cmd::Palette => {
                self.shortcuts_open = false;
                self.palette.toggle();
            }
            Cmd::Shortcuts => {
                self.palette.open = false;
                self.shortcuts_open = !self.shortcuts_open;
            }
            Cmd::Stats => {
                self.stats.toggle();
                self.tips.set_stats_open(self.stats.open);
            }
            Cmd::ResetTips => {
                self.tips.reset();
                self.toast = Some(("Tips are back on. Each shows once, the first time it applies.".into(), self.now));
            }
        }
    }

    /// The tooltip for a button that runs `cmd`: its name and key, and why not if it can't run.
    fn tip(&self, cmd: Cmd) -> String {
        match self.unavailable(cmd) {
            Some(why) => format!("{}\n{why}", commands::tip(cmd)),
            None => commands::tip(cmd),
        }
    }

    fn layer_action(&mut self, action: LayerAction) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let (i, n) = (set.selected, set.layers.len());
        if i >= n {
            return;
        }
        // A folder's actions take its layers along.
        let block = if set.layers[i].is_folder() { texset::folder_members(&set.layers, i).start..i + 1 } else { i..i + 1 };
        match action {
            LayerAction::Up | LayerAction::Down => {
                if let Some(to) = texset::move_in_stack(&mut set.layers, i, matches!(action, LayerAction::Up)) {
                    set.selected = to;
                }
            }
            LayerAction::Duplicate => {
                let copies: Vec<Layer> = set.layers[block.clone()].iter().map(|l| l.duplicate(device, queue)).collect();
                let at = block.end;
                set.layers.splice(at..at, copies);
                set.selected = at + block.len() - 1;
            }
            LayerAction::Delete => {
                set.layers.drain(block.clone());
                set.selected = block.start.saturating_sub(1).min(set.layers.len().saturating_sub(1));
            }
            LayerAction::NewFolder => {
                let count = set.layers.iter().filter(|l| l.is_folder()).count() + 1;
                let folder = Layer::folder(format!("Folder {count}"));
                match texset::folder_of(&set.layers, i).or(set.layers[i].is_folder().then_some(i)) {
                    // Folders don't hold folders: a new one goes above the folder it's asked from.
                    Some(h) => {
                        set.layers.insert(h + 1, folder);
                        set.selected = h + 1;
                    }
                    None => {
                        set.layers[i].in_folder = true;
                        set.layers.insert(i + 1, folder);
                        set.selected = i + 1;
                    }
                }
            }
            LayerAction::LeaveFolder => {
                if set.layers[i].is_folder() {
                    for l in &mut set.layers[block.clone()] {
                        l.in_folder = false;
                    }
                    set.layers.remove(i);
                    set.selected = i.saturating_sub(1);
                } else if let Some(h) = texset::folder_of(&set.layers, i) {
                    let mut l = set.layers.remove(i);
                    l.in_folder = false;
                    // Just above the folder, which moved down one.
                    set.layers.insert(h, l);
                    set.selected = h;
                }
            }
            LayerAction::AddMask => {
                let size = set.size;
                let layer = &mut set.layers[i];
                if layer.mask.is_none() {
                    layer.mask = Some(Rc::new(Mask::white(device, queue, size)));
                    if let Some(fo) = &mut layer.follows {
                        fo.within = true;
                    }
                }
                self.mask_mode = true;
                if !self.tool.paints_masks() {
                    self.tool = Tool::Brush;
                }
            }
        }
    }

    fn undo(&mut self) {
        self.end_stroke();
        self.record_stack_changes();
        let Some(mesh) = self.mesh.as_mut().map(Arc::make_mut) else { return };
        let tris = mesh.triangle_count();
        let applied = self.history.undo(&mut self.sets, mesh, &self.rs.device, &self.rs.queue);
        self.after_history(applied, tris);
    }

    fn redo(&mut self) {
        self.end_stroke();
        self.record_stack_changes();
        let Some(mesh) = self.mesh.as_mut().map(Arc::make_mut) else { return };
        let tris = mesh.triangle_count();
        let applied = self.history.redo(&mut self.sets, mesh, &self.rs.device, &self.rs.queue);
        self.after_history(applied, tris);
    }

    /// "Brush on Rust", "Fill on the mask of Rust": a paint step's name in the history list.
    fn step_label(&self, what: &str, set: usize, mask: bool) -> String {
        let layer = self.sets.get(set).and_then(|s| s.layers.get(s.selected)).map(|l| l.name.as_str()).unwrap_or("the layer");
        if mask {
            format!("{what} on the mask of {layer}")
        } else {
            format!("{what} on {layer}")
        }
    }

    /// `tris`: how many triangles the model had before the step.
    fn after_history(&mut self, applied: Option<Applied>, tris: usize) {
        match applied {
            Some(Applied { mesh: true, same_shape, by_hand, keeps_vertices, .. }) => {
                // Back to (or forward to) another version of the model.
                if self.mesh.as_ref().is_some_and(|m| m.triangle_count() != tris) {
                    self.forget_triangle_picks();
                    self.check_uv_trouble();
                }
                self.keep_pins(keeps_vertices);
                self.mesh_to_gpu(same_shape, by_hand)
            }
            Some(Applied { set, .. }) => self.active_set = set,
            None => {}
        }
    }

    // ---------------------------------------------------------------- top bar

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let mut history_button = None;
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, pal().topbar_line));

        ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
            ui.painter().rect_filled(mark, CornerRadius::same(7), pal().accent);
            draw_logo_u(ui.painter(), mark);
            ui.label(egui::RichText::new("Umber").font(theme::semibold(14.0)));
            widgets::vdivider(ui, 18.0);
            if let Some(job) = &self.opening {
                let name = project::display_name(&job.path);
                let f = job.fraction();
                let text = if f > 0.0 { format!("Opening {name} {}", pct(f)) } else { format!("Opening {name}…") };
                ui.spinner();
                ui.label(egui::RichText::new(text).color(pal().text_3));
                return;
            }
            if self.mesh.is_none() {
                ui.label(egui::RichText::new("No model open").color(pal().text_2));
                return;
            }
            let name = ui.label(egui::RichText::new(self.work_name()).color(pal().text_2));
            if let Some(path) = &self.project_path {
                name.on_hover_text(home_relative(path));
            }
            if let Some(job) = &self.remodeling {
                let file = job.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let f = job.fraction();
                let text = if f > 0.0 { format!("Updating to {file} {}", pct(f)) } else { format!("Updating to {file}…") };
                ui.spinner();
                ui.label(egui::RichText::new(text).color(pal().text_3)).on_hover_text("Matching the new version to the old one, so the paint can follow. Keep working meanwhile");
            }
            if let Some(job) = &self.save_job {
                let f = job.done.load(Ordering::Relaxed) as f32 / job.steps.max(1) as f32;
                ui.label(egui::RichText::new(format!("Saving {}", pct(f))).color(pal().text_3));
            } else if self.unsaved() {
                ui.label(egui::RichText::new("●").size(10.0).color(pal().accent)).on_hover_text(format!("Unsaved changes ({} saves)", commands::key_label(Cmd::Save).unwrap_or_default()));
            }
        });

        let labels = ["Paint", "UV", "Materials", "Export"];
        let w = widgets::segmented_width(ui.ctx(), &labels);
        let seg_rect = Rect::from_center_size(rect.center(), egui::vec2(w, 38.0));
        ui.scope_builder(UiBuilder::new().max_rect(seg_rect), |ui| {
            widgets::segmented(
                ui,
                &mut self.workspace,
                &[
                    (Workspace::Paint, labels[0]),
                    (Workspace::Uv, labels[1]),
                    (Workspace::Materials, labels[2]),
                    (Workspace::Export, labels[3]),
                ],
                38.0,
            );
        });

        ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)), |ui| {
            let exporting = self.export_job.as_ref().map(|j| j.done.load(Ordering::Relaxed) as f32 / export::total_steps(&j.plan) as f32);
            let label = match exporting {
                Some(f) => format!("Exporting {}", pct(f)),
                None => "Export to Godot".to_owned(),
            };
            let key = commands::key_label(Cmd::Export).unwrap_or_default();
            let tip = match (self.unavailable(Cmd::Export), &self.export_dir) {
                (Some(why), _) if exporting.is_none() => format!("{why}.\nThen this writes a scene ready for a Godot level, with the model, its materials and maps ({key})"),
                (_, Some(dir)) => format!("Export again to {} ({key})", home_relative(dir)),
                (_, None) => format!("Write a scene ready for a Godot level, with the model, its materials and maps ({key})"),
            };
            if widgets::button(ui, &label, exporting.is_none(), 34.0).on_hover_text(tip).clicked() && exporting.is_none() {
                self.export_to_godot();
            }
            ui.add_space(4.0);
            // Greyed with its reason when there's nothing to list.
            let list = if self.unavailable(Cmd::History).is_some() {
                widgets::icon_action(ui, icons::HISTORY, false, 36.0, &self.tip(Cmd::History))
            } else {
                widgets::icon_button(ui, icons::HISTORY, self.history_open, 36.0, &self.tip(Cmd::History))
            };
            if list.clicked() {
                self.run(Cmd::History);
            }
            history_button = Some(list.rect);
            if widgets::icon_action(ui, icons::REDO, self.history.can_redo(), 36.0, &self.tip(Cmd::Redo)).clicked() {
                self.redo();
            }
            if widgets::icon_action(ui, icons::UNDO, self.history.can_undo(), 36.0, &self.tip(Cmd::Undo)).clicked() {
                self.undo();
            }
            let key = commands::key_label(Cmd::Save).unwrap_or_default();
            let save_tip = match (self.unavailable(Cmd::Save), &self.project_path) {
                (Some(why), _) => format!("Save ({key})\n{why}"),
                (None, Some(p)) => format!("Save to {} ({key})", home_relative(p)),
                (None, None) => format!("Save as a project, layers and all ({key})"),
            };
            let more = save_menu_arrow(ui, self.mesh.is_some());
            let mut chosen = None;
            egui::Popup::menu(&more).show(|ui| {
                if menu_item(ui, "Save", &commands::key_label(Cmd::Save).unwrap_or_default()).clicked() {
                    chosen = Some(Cmd::Save);
                }
                let save_as = format!("To a new file · {}", commands::key_label(Cmd::SaveAs).unwrap_or_default());
                if menu_item(ui, "Save as…", &save_as).clicked() {
                    chosen = Some(Cmd::SaveAs);
                }
            });
            // The arrow sits against Save, as one split button.
            let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 0.0);
            if widgets::icon_action(ui, icons::SAVE, self.mesh.is_some(), 36.0, &save_tip).clicked() {
                chosen = Some(Cmd::Save);
            }
            ui.spacing_mut().item_spacing.x = gap;
            if let Some(cmd) = chosen {
                self.run(cmd);
            }
            // With a model open, Open has an arrow beside it too, for a new version of the model.
            let mut chosen = None;
            if self.mesh.is_some() {
                let more = open_menu_arrow(ui);
                egui::Popup::menu(&more).show(|ui| {
                    if menu_item(ui, "Open…", &format!("A model or project · {}", commands::key_label(Cmd::Open).unwrap_or_default())).clicked() {
                        chosen = Some(Cmd::Open);
                    }
                    let update = menu_item(ui, "Update model…", "A new version, keeping the paint");
                    if update.clicked() {
                        chosen = Some(Cmd::UpdateModel);
                    }
                    if let Some(why) = self.unavailable(Cmd::UpdateModel) {
                        update.on_hover_text(why);
                    }
                });
            }
            let spacing = if self.mesh.is_some() { 0.0 } else { ui.spacing().item_spacing.x };
            let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, spacing);
            if widgets::icon_button(ui, icons::FOLDER_OPEN, false, 36.0, &format!("Open a model or project ({})", commands::key_label(Cmd::Open).unwrap_or_default())).clicked() {
                chosen = Some(Cmd::Open);
            }
            ui.spacing_mut().item_spacing.x = gap;
            if let Some(cmd) = chosen {
                self.run(cmd);
            }
            widgets::vdivider(ui, 18.0);
            let search = format!("Search commands ({})\nType what you want to do; every command is there", commands::key_label(Cmd::Palette).unwrap_or_default());
            if widgets::icon_button(ui, icons::SEARCH, self.palette.open, 36.0, &search).clicked() {
                self.run(Cmd::Palette);
            }
            let gear = widgets::icon_button(ui, icons::SETTINGS, self.prefs_open, 36.0, &self.tip(Cmd::Preferences));
            if gear.clicked() {
                self.run(Cmd::Preferences);
            }
            self.prefs_button = Some(gear.rect);
        });
        if let (true, Some(button)) = (self.prefs_open, self.prefs_button) {
            self.preferences_popover(ui.ctx(), button);
        }
        match history_button {
            Some(button) if self.history_open && self.unavailable(Cmd::History).is_none() => self.history_popover(ui.ctx(), button),
            _ => self.history_open = false,
        }
    }

    /// Every undo step by name, oldest at the top. Click one to go back (or forward) to just
    /// after it; steps undone stay listed, dimmed, until something new is done.
    fn history_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let mut go_to: Option<u64> = None;
        let (done, undone) = self.history.steps();
        let current = self.history.state();
        let base = self.history.base();
        let first = if self.history.trimmed() { "Older steps let go" } else { "Opened" };
        let rows: Vec<(u64, String, bool)> = std::iter::once((base, first.to_owned(), false))
            .chain(done.iter().map(|(id, l)| (*id, l.to_string(), false)))
            .chain(undone.iter().map(|(id, l)| (*id, l.to_string(), true)))
            .collect();
        let saved = self.saved_state;
        let popover = egui::Area::new(egui::Id::unique("history_popover"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(button.center_bottom() + egui::vec2(0.0, 10.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(280.0);
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "History");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.history_open = false;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(380.0).stick_to_bottom(true).show(ui, |ui| {
                        for (id, label, is_undone) in &rows {
                            let here = *id == current;
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
                            let p = ui.painter();
                            if here {
                                p.rect_filled(rect, CornerRadius::same(7), pal().accent_soft_bg);
                            } else if resp.hovered() {
                                p.rect_filled(rect, CornerRadius::same(7), pal().hover);
                            }
                            let colour = if here {
                                pal().accent_soft_text
                            } else if *is_undone {
                                pal().text_3
                            } else {
                                pal().text
                            };
                            p.text(rect.left_center() + egui::vec2(10.0, 0.0), Align2::LEFT_CENTER, label, theme::medium(13.0), colour);
                            if *id == saved {
                                p.text(rect.right_center() - egui::vec2(10.0, 0.0), Align2::RIGHT_CENTER, "saved", theme::mono(11.0), pal().text_3);
                            }
                            let tip = if here {
                                "Where the work is now".to_owned()
                            } else if *is_undone {
                                "Redo up to here".to_owned()
                            } else {
                                "Undo back to here".to_owned()
                            };
                            if resp.on_hover_text(tip).clicked() && !here {
                                go_to = Some(*id);
                            }
                        }
                    });
                    ui.add_space(4.0);
                    hint(ui, "Doing something new clears the dimmed steps.");
                });
            });
        if let Some(id) = go_to {
            self.go_to_state(id);
        }
        let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.history_open = false;
        }
    }

    /// Undo or redo until the work is in state `id`.
    fn go_to_state(&mut self, id: u64) {
        let (done, undone) = self.history.steps();
        let back = id == self.history.base() || done.iter().any(|(d, _)| *d == id);
        let forward = undone.iter().any(|(d, _)| *d == id);
        let limit = done.len() + undone.len() + 1;
        for _ in 0..limit {
            if self.history.state() == id {
                break;
            }
            match (back, forward) {
                (true, _) => self.undo(),
                (_, true) => self.redo(),
                _ => break,
            }
        }
    }

    /// Preferences, from the gear in the top bar: every choice here is an ordinary command
    /// (in the palette and the shortcut sheet too), gathered where people look for settings.
    fn preferences_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let mut run: Option<Cmd> = None;
        let popover = egui::Area::new(egui::Id::unique("preferences_popover"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(button.center_bottom() + egui::vec2(0.0, 10.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    let w = 330.0;
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "Preferences");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.prefs_open = false;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    let row = |ui: &mut egui::Ui, label: &str| {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(label).color(pal().text_2));
                    };

                    row(ui, "Interface");
                    let mut light = theme::is_light();
                    if widgets::segmented_fill(ui, &mut light, &[(false, "Dark"), (true, "Light")], 30.0) {
                        run = Some(Cmd::LightTheme(light));
                    }
                    ui.add_space(4.0);
                    row(ui, "Size");
                    let mut scale = UI_SCALES.iter().position(|s| (self.tips.ui_scale() - s).abs() < 0.01).unwrap_or(1) as u8;
                    if widgets::segmented_fill(ui, &mut scale, &[(0, "Small"), (1, "Normal"), (2, "Large"), (3, "Extra large")], 30.0) {
                        run = Some(Cmd::UiScale(scale));
                    }
                    ui.add_space(4.0);
                    let mut hidden = self.tips.panels_hidden();
                    if widgets::chip(ui, "Hide the panels", &mut hidden).on_hover_text(self.tip(Cmd::TogglePanels)).clicked() {
                        run = Some(Cmd::TogglePanels);
                    }
                    ui.add_space(10.0);
                    // The rest open their own panels, so Preferences steps aside for them.
                    for (cmd, label) in [
                        (Cmd::PenSettings, "Pen pressure…"),
                        (Cmd::CameraSettings, "Camera…"),
                        (Cmd::Shortcuts, "Keys…"),
                        (Cmd::ResetTips, "Show tips again"),
                    ] {
                        let why = self.unavailable(cmd);
                        let r = ui.add_enabled_ui(why.is_none(), |ui| widgets::button_full(ui, label, false, 32.0)).inner;
                        let r = match &why {
                            Some(why) => r.on_disabled_hover_text(format!("{}\n{why}", commands::get(cmd).about)),
                            None => r.on_hover_text(self.tip(cmd)),
                        };
                        if r.clicked() {
                            run = Some(cmd);
                            self.prefs_open = cmd == Cmd::ResetTips;
                        }
                    }
                });
            });
        if let Some(cmd) = run {
            self.run(cmd);
        }
        let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.prefs_open = false;
        }
    }

    // ---------------------------------------------------------------- viewport

    /// The viewport: the model, or its texture laid flat, or the two side by side.
    fn viewport(&mut self, ui: &mut egui::Ui) -> Rect {
        let full = ui.max_rect();
        self.view_full = full;
        if self.split.is_none() {
            let response = ui.allocate_rect(full, Sense::click_and_drag());
            return self.viewport_pane(ui, full, response);
        }
        // The line between the halves: dragged, it follows the pen; double-clicked, it goes
        // back to the middle.
        // Each half keeps room to work in beside the tool rail and the side panel.
        let cover = self.right_cover();
        let (least, most) = (full.left() + 92.0 + 240.0, full.right() - cover - 240.0);
        let at = full.left() + full.width() * self.tips.split_at().unwrap_or(0.5);
        let x = if least < most { at.clamp(least, most) } else { full.center().x }.round();
        let model = Rect::from_min_max(full.min, egui::pos2(x, full.bottom()));
        let layout = Rect::from_min_max(egui::pos2(x, full.top()), full.max);
        let (pos, down, pressed) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_down(), i.pointer.any_pressed()));
        // The half under the pen is worked in, unless something started in the other is still
        // going: a stroke, a drag, a turn.
        let busy = self.stroke.is_some()
            || self.uv_drag.is_some()
            || self.uv_box.is_some()
            || self.nav.dragging
            || self.seam_drag.is_some()
            || self.seam_trace.is_some()
            || self.marquee.is_some()
            || self.lasso.is_some()
            || self.fill_drag.is_some()
            || self.split_dragging;
        if (!down || pressed) && !busy
            && let Some(p) = pos
        {
            let pane = if p.x < x { Pane::Model } else { Pane::Layout };
            if let Some(split) = self.split.as_mut()
                && split.active != pane
            {
                split.active = pane;
                self.hover_island = None;
            }
        }
        let Some(split) = self.split.as_mut() else { return full };
        if let Some((offset, _)) = split.layout.as_mut()
            && split.layout_width > 0.0
        {
            // The middle of what shows moves by half as much as the line does.
            offset.x += (layout.width() - split.layout_width) * 0.5;
        }
        split.layout_width = layout.width();
        let (cols, rows) = self.tile_extent();
        let Some(split) = self.split.as_mut() else { return full };
        let fitted = *split.layout.get_or_insert_with(|| {
            // Fitted into what the side panel leaves showing, with every tile of the material.
            let w = (layout.width() - cover).max(layout.width() * 0.5);
            let across = ((w - 80.0) / cols).min((layout.height() - 80.0) / rows).max(100.0);
            (egui::vec2((w - across * cols) * 0.5, (layout.height() - across * rows) * 0.5 + (rows - 1.0) * across), across)
        });
        let active = split.active;
        // Both halves take part in hit-testing every frame, so the first tap in either lands.
        let model_resp = ui.interact(model, egui::Id::unique("model half"), Sense::click_and_drag());
        let layout_resp = ui.interact(layout, egui::Id::unique("layout half"), Sense::click_and_drag());
        match active {
            Pane::Model => {
                self.flat = None;
                self.viewport_pane(ui, model, model_resp);
                self.side_pane(ui, layout, Some(fitted));
            }
            Pane::Layout => {
                self.flat = Some(fitted);
                self.viewport_pane(ui, layout, layout_resp);
                if let (Some(split), Some(f)) = (self.split.as_mut(), self.flat) {
                    split.layout = Some(f);
                }
                self.side_pane(ui, model, None);
            }
        }
        self.split_line(ui, full, x);
        full
    }

    /// How much of the viewport's right side a panel covers.
    fn right_cover(&self) -> f32 {
        if self.workspace != Workspace::Paint || !self.tips.panels_hidden() { 336.0 } else { 0.0 }
    }

    /// The line between the model and the layout, with a grip to drag it by.
    fn split_line(&mut self, ui: &mut egui::Ui, full: Rect, x: f32) {
        let hit = Rect::from_center_size(egui::pos2(x, full.center().y), egui::vec2(12.0, full.height()));
        let resp = ui.interact(hit, egui::Id::unique("split line"), Sense::click_and_drag()).on_hover_text("Drag to resize. Double-click to put it back in the middle");
        let live = resp.hovered() || resp.dragged();
        if live {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        self.split_dragging = resp.dragged();
        if resp.dragged()
            && let Some(at) = resp.interact_pointer_pos()
        {
            self.tips.set_split_at(Some(((at.x - full.left()) / full.width().max(1.0)).clamp(0.1, 0.9)), false);
        }
        if resp.drag_stopped() {
            let at = self.tips.split_at();
            self.tips.set_split_at(at, true);
        }
        if resp.double_clicked() {
            self.tips.set_split_at(None, true);
        }
        let p = ui.painter();
        p.rect_filled(Rect::from_min_max(egui::pos2(x - 1.0, full.top()), egui::pos2(x + 1.0, full.bottom())), CornerRadius::ZERO, if live { pal().accent } else { pal().panel_line });
        let grip = Rect::from_center_size(egui::pos2(x, full.center().y), egui::vec2(6.0, 40.0));
        p.rect_filled(grip, CornerRadius::same(3), if live { pal().accent } else { pal().track });
    }

    /// The half of a split view that isn't being worked in, drawn as it stands: the model if
    /// `flat` is none, else the texture laid flat there.
    fn side_pane(&mut self, ui: &egui::Ui, rect: Rect, flat: Option<(Vec2, f32)>) {
        let ppp = ui.ctx().pixels_per_point();
        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let worked_in = std::mem::replace(&mut self.flat, flat);
        let drawing = std::time::Instant::now();
        let params = self.frame_params(rect);
        let tex = self.renderer.render_side(&self.rs, size, &params);
        self.stats.cpu("Drawing the other half", drawing.elapsed());
        ui.painter().image(tex, rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        self.uv_overlays(&ui.painter_at(rect), rect, None, false);
        self.tile_labels(&ui.painter_at(rect), rect);
        self.flat = worked_in;
    }

    /// What the renderer needs to draw `rect` as things stand.
    fn frame_params(&mut self, rect: Rect) -> FrameParams {
        let aspect = rect.width() / rect.height().max(1.0);
        let islands = self.island_tint.is_some() && self.shows_islands();
        let density = self.density_map.is_some() && self.shows_density();
        FrameParams {
            view: self.camera.view(),
            proj: self.camera.projection(aspect),
            eye: self.camera.eye(),
            light: self.lighting(),
            view_mode: if self.workspace == Workspace::Uv { ViewMode::UvCheck } else { self.view_mode },
            flat: self.flat_params(rect),
            tiles: self.flat_tiles(),
            overlay: match (self.mask_mode, self.mask_alone) {
                _ if self.picking_id && self.id_preview.is_some() => Overlay::Tint,
                (false, _) if self.shows_bake() => Overlay::Alone,
                (false, _) if density => Overlay::Density,
                (false, _) if islands => Overlay::Islands,
                (false, _) if self.view_mode == ViewMode::Stretch => Overlay::Heat,
                (false, _) => Overlay::Off,
                (true, false) => Overlay::Tint,
                (true, true) => Overlay::Alone,
            },
            relief: if self.parallax { self.model_size() * 0.04 } else { 0.0 },
            occlusion: self.occlusion,
            wireframe: if self.wireframe { self.wire_opacity } else { 0.0 },
        }
    }

    /// The view's name low in the viewport: a moment, then it fades, so you can always
    /// tell which view you stepped to without a label taking room.
    fn draw_view_flash(&mut self, ui: &egui::Ui, rect: Rect) {
        let Some((text, at)) = &self.view_flash else { return };
        let age = (self.now - at) as f32;
        const HOLD: f32 = 1.4;
        const FADE: f32 = 0.5;
        if age > HOLD + FADE {
            self.view_flash = None;
            return;
        }
        let alpha = (1.0 - (age - HOLD) / FADE).clamp(0.0, 1.0);
        ui.ctx().request_repaint();
        let painter = ui.painter_at(rect);
        let galley = painter.layout_no_wrap(text.clone(), theme::semibold(15.0), pal().text.gamma_multiply(alpha));
        let pad = egui::vec2(12.0, 7.0);
        // Centred in the room between the tool rail and the panels, above the view bar's toasts.
        let size = galley.size() + pad * 2.0;
        let r = Rect::from_min_size(egui::pos2((rect.left() + 92.0 + rect.right() - 352.0) * 0.5 - size.x * 0.5, rect.bottom() - 150.0 - size.y), size);
        painter.rect_filled(r, CornerRadius::same(8), Color32::from_black_alpha((170.0 * alpha) as u8));
        painter.galley(r.min + pad, galley, Color32::WHITE);
    }

    /// Whether a map baked from the model is shown on it, in grey.
    fn shows_bake(&self) -> bool {
        self.view_mode.is_bake() && self.workspace != Workspace::Uv && !self.mask_mode && !self.picking_id
    }

    /// The baked map the view is on, for each texture set: the bake's own, or a flat dark grey
    /// where a set hasn't been baked. Made again only when the view or a bake changes.
    fn bake_view_masks(&mut self) -> Vec<(usize, Rc<Mask>, bool)> {
        let mode = self.view_mode;
        let key: Vec<usize> = self.sets.iter().map(|s| s.bakes.as_ref().map_or(0, |b| Rc::as_ptr(b) as usize)).collect();
        if !self.bake_view.as_ref().is_some_and(|(m, k, _)| *m == mode && *k == key) {
            let (device, queue) = (&self.rs.device, &self.rs.queue);
            let masks = self
                .sets
                .iter()
                .map(|set| match &set.bakes {
                    Some(b) => {
                        let grey = match mode {
                            ViewMode::Curvature => &b.curvature,
                            ViewMode::Thickness => &b.thickness,
                            _ => &b.ao,
                        };
                        Rc::new(Mask::upload_grey(device, queue, b.size, grey))
                    }
                    None => Rc::new(Mask::upload_grey(device, queue, 2, &[40; 4])),
                })
                .collect();
            self.bake_view = Some((mode, key, masks));
        }
        let masks = self.bake_view.as_ref().map(|(.., m)| m.as_slice()).unwrap_or_default();
        masks.iter().enumerate().map(|(i, m)| (i, m.clone(), false)).collect()
    }

    /// Name the view low in the viewport for a moment, and say if a bake is missing.
    fn flash_view(&mut self) {
        let mut name = self.view_mode.name().to_owned();
        if self.view_mode.is_bake() && self.sets.iter().all(|s| s.bakes.is_none()) {
            name.push_str(": not baked yet (Bake, in the material panel)");
        }
        self.view_flash = Some((name, self.now));
    }

    /// Whether islands are coloured by their density: asked for, in the UV workspace, with no
    /// mask being shown.
    fn shows_density(&self) -> bool {
        self.density_view && self.workspace == Workspace::Uv && !self.mask_mode && !self.picking_id && self.mesh.as_ref().is_some_and(|m| m.has_uvs)
    }

    /// Each island's density against the whole material's, as a map over the texture.
    fn density_overlay(&mut self) -> Option<Rc<Mask>> {
        if !self.shows_density() {
            return None;
        }
        let key = (self.mesh_generation, self.active_set);
        if let Some((k, m)) = &self.density_map
            && *k == key
        {
            return Some(m.clone());
        }
        let tris = self.material_triangles();
        let islands = self.islands()?;
        let mesh = self.mesh.as_ref()?;
        let size = self.sets.get(self.active_set)?.size.min(1024);
        let overall = unwrap::density_of(mesh, tris.iter().copied());
        let values = unwrap::density_values(mesh, &tris, &islands, overall);
        let rgba = unwrap::triangle_map(mesh, &values, size);
        let m = Rc::new(Mask::upload(&self.rs.device, &self.rs.queue, size, &rgba));
        self.density_map = Some((key, m.clone()));
        Some(m)
    }

    /// Every triangle of the active material.
    fn material_triangles(&self) -> Vec<usize> {
        self.renderer.mesh_draw(self.active_set).map_or_else(Vec::new, |d| d.ranges.iter().flat_map(|r| (r.start / 3) as usize..(r.end / 3) as usize).collect())
    }

    /// Bring the picked islands to the density of the one picked first, or with just one
    /// picked, to the rest of the material's.
    fn match_density(&mut self) {
        let (Some(islands), Some(mesh)) = (self.islands(), self.mesh.as_deref().cloned()) else { return };
        let picked = self.picked_triangles();
        let target = match self.picked_first.filter(|f| self.picked_islands.contains(f) && self.picked_islands.len() > 1) {
            Some(first) => unwrap::density_of(&mesh, picked.iter().copied().filter(|t| islands[*t] == first)),
            None => {
                let rest: Vec<usize> = self.material_triangles().into_iter().filter(|t| !self.picked_islands.contains(&islands[*t])).collect();
                unwrap::density_of(&mesh, rest)
            }
        };
        if target > 0.0 {
            self.island_op(IslandOp::Density(target));
        }
    }

    /// Whether picked and hovered islands are lit up: in the UV workspace, when nothing else
    /// is being shown over the model.
    fn shows_islands(&self) -> bool {
        self.workspace == Workspace::Uv
            && !self.mask_mode
            && !self.picking_id
            && (!self.picked_islands.is_empty() || self.hover_island.is_some() || self.uv_picked.iter().chain(self.uv_hover.iter()).any(|e| matches!(e, uv_edit::Element::Face(_))))
    }

    /// The picked islands (1) and the one under the pen (0.5) as a map over the texture.
    fn island_tint_map(&mut self) -> Option<Rc<Mask>> {
        if !self.shows_islands() {
            return None;
        }
        let mut picked: Vec<u32> = self.picked_islands.iter().copied().collect();
        picked.sort_unstable();
        // Picked faces light up like picked islands, and the one under the pen like the island
        // under it.
        let faces = |e: &uv_edit::Element| if let uv_edit::Element::Face(t) = e { Some(*t as usize) } else { None };
        let topo = self.uv_topology();
        let face_tris = |list: Vec<usize>| -> Vec<usize> {
            let mut out: Vec<usize> = list.into_iter().flat_map(|t| topo.as_ref().map(|g| g.face(t).collect::<Vec<_>>()).unwrap_or_default()).collect();
            out.sort_unstable();
            out
        };
        let picked_faces = face_tris(self.uv_picked.iter().filter_map(faces).collect());
        let hover_face = face_tris(self.uv_hover.iter().filter_map(faces).collect());
        let key = (self.mesh_generation, self.active_set, picked, self.hover_island, picked_faces, hover_face);
        if let Some((k, m)) = &self.island_tint
            && *k == key
        {
            return Some(m.clone());
        }
        let islands = self.islands()?;
        let mesh = self.mesh.as_ref()?;
        let draw = self.renderer.mesh_draw(self.active_set)?;
        let size = self.sets.get(self.active_set)?.size.min(1024);
        let mut tris = Vec::new();
        for r in &draw.ranges {
            for t in (r.start / 3) as usize..(r.end / 3) as usize {
                let Some(i) = islands.get(t) else { continue };
                if key.2.binary_search(i).is_ok() || key.4.binary_search(&t).is_ok() {
                    tris.push((t, 255));
                } else if key.3 == Some(*i) || key.5.binary_search(&t).is_ok() {
                    tris.push((t, 128));
                }
            }
        }
        let rgba = unwrap::triangle_map(mesh, &tris, size);
        let m = Rc::new(Mask::upload(&self.rs.device, &self.rs.queue, size, &rgba));
        self.island_tint = Some((key, m.clone()));
        Some(m)
    }

    /// The pane worked in: the model, or the texture laid flat if [`Self::flat`] is set.
    fn viewport_pane(&mut self, ui: &mut egui::Ui, rect: Rect, response: egui::Response) -> Rect {
        let ppp = ui.ctx().pixels_per_point();
        self.view = (rect, ppp);

        // Navigation: right, middle or a pen's extra button drag turns the model, Shift pans. For
        // pen-only use, holding Alt or Space turns a left drag into one too (Huion's driver can
        // send Space from a pen button), and holding Ctrl+Z (another of its pen buttons) pans.
        let (shift, alt, space) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt, self.space_held));
        let undo_held = self.undo_held.is_some();
        let hand = alt || space || undo_held;
        let delta = response.drag_delta();
        let nav_drag = response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
            || response.dragged_by(egui::PointerButton::Extra1)
            || response.dragged_by(egui::PointerButton::Extra2)
            || (hand && self.stroke.is_none() && response.dragged_by(egui::PointerButton::Primary));
        // Shift or a held Ctrl+Z moves instead of turning. So do Space with Alt or a right, middle
        // or extra button, for a pen whose driver can send two buttons at once.
        let other_button = response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
            || response.dragged_by(egui::PointerButton::Extra1)
            || response.dragged_by(egui::PointerButton::Extra2);
        let pan = shift || undo_held || (space && (alt || other_button));
        let (now, dt, hover, pressed_any) =
            ui.input(|i| (i.time, i.stable_dt.min(0.05), i.pointer.hover_pos(), i.pointer.any_pressed()));
        // A snapped view swings round; taking hold of the view stops it where it is.
        if self.camera.snapping() {
            if nav_drag {
                self.camera.cancel_snap();
            } else if self.camera.tick(now) {
                ui.ctx().request_repaint();
            }
        }
        if pressed_any && response.hovered() {
            // Touching the view again catches a spinning model.
            self.nav.spin = Vec2::ZERO;
        }
        if let Some((offset, across)) = self.flat.as_mut() {
            // Laid flat, any navigation drag slides the texture and scrolling zooms where the
            // pointer is.
            if nav_drag {
                if let Some(dragged) = self.undo_held.as_mut() {
                    *dragged = true;
                }
                *offset += delta;
            }
            if response.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    let k = (scroll / 300.0).exp();
                    let at = hover.map_or(rect.center() - rect.min, |p| p - rect.min);
                    let new = (*across * k).clamp(64.0, 40000.0);
                    *offset = at - (at - *offset) * (new / *across);
                    *across = new;
                }
            }
        } else if nav_drag {
            if let Some(dragged) = self.undo_held.as_mut() {
                *dragged = true;
            }
            if !self.nav.dragging {
                let origin = ui.input(|i| i.pointer.press_origin()).or(hover);
                self.start_nav(origin, rect);
            }
            if delta != Vec2::ZERO {
                if pan {
                    self.camera.pan(delta.x, delta.y, rect.height(), self.nav.depth);
                } else {
                    self.camera.turn(delta.x, delta.y, self.nav.pivot, self.cam_prefs.turning);
                }
                self.nav.zoom_at = None;
            }
            self.nav.recent.push((now, if pan { Vec2::ZERO } else { delta }));
            self.nav.recent.retain(|(t, _)| now - t < FLICK_WINDOW);
        } else if self.nav.dragging {
            self.nav.dragging = false;
            if self.cam_prefs.momentum {
                self.nav.spin = flick(&self.nav.recent, now);
            }
            self.nav.recent.clear();
        }
        if self.turntable && !self.nav.dragging && self.flat.is_none() {
            // One turn every twelve seconds, round the model's middle (not wherever the view
            // was moved or turned to).
            let mesh = &self.mesh;
            let target = self.camera.target;
            let centre = *self.turntable_centre.get_or_insert_with(|| mesh.as_ref().map_or(target, |m| m.bounding_sphere().0));
            self.camera.orbit(dt * std::f32::consts::TAU / 12.0, centre);
            self.nav.zoom_at = None;
            ui.ctx().request_repaint();
        }
        if !self.nav.dragging && self.nav.spin != Vec2::ZERO {
            let step = self.nav.spin * dt;
            self.camera.turn(step.x, step.y, self.nav.pivot, self.cam_prefs.turning);
            self.nav.spin *= (-dt * SPIN_DECAY).exp();
            if self.nav.spin.length() < 12.0 {
                self.nav.spin = Vec2::ZERO;
            }
            self.nav.zoom_at = None;
            ui.ctx().request_repaint();
        }
        if response.hovered() && self.flat.is_none() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if self.stencil_scroll(scroll) {
                // The wheel scaled the stencil instead.
            } else if scroll != 0.0 {
                let towards = if self.cam_prefs.zoom_to_cursor { hover.map(|p| self.zoom_anchor(p, rect)) } else { None };
                self.camera.zoom(scroll / 50.0, towards);
            }
        }

        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let aspect = rect.width() / rect.height().max(1.0);
        let (view, proj) = (self.camera.view(), self.camera.projection(aspect));

        // The brush, fill and picker. Painting happens before compositing, so a dab shows up
        // in the same frame it was laid.
        let in_paint = self.workspace == Workspace::Paint && self.mesh.is_some();
        if in_paint {
            // Made ahead on a thread of their own, so the first stroke has them.
            let _ = self.tile_boxes(self.active_set);
        }
        let (primary_down, pressed, origin, moves) = ui.input(|i| {
            let moves: Vec<Pos2> =
                i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }).collect();
            (i.pointer.primary_down(), i.pointer.primary_pressed(), i.pointer.press_origin(), moves)
        });
        if self.part_pick.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.part_pick = None;
        }
        if self.stroke.is_some() && (!primary_down || !in_paint) {
            // With Steady and Catch up, the brush finishes the stroke to where the pen lifted.
            if in_paint && self.brush.steady > 0.005 && self.brush.catch_up {
                let cam = self.brush_view(rect, size);
                if !moves.is_empty() {
                    self.stroke_frame(&moves, rect, ppp, &cam);
                }
                if let Some(st) = self.stroke.as_mut()
                    && st.pointer != st.lazy
                {
                    let to = st.pointer;
                    st.lazy = to;
                    self.stroke_frame(&[to], rect, ppp, &cam);
                }
            }
            self.end_stroke();
        }
        let cam = self.brush_view(rect, size);
        let has_uvs = self.mesh.as_ref().is_some_and(|m| m.has_uvs);
        let painting = std::time::Instant::now();
        // The View projection's stencil, taken by its handles or while N is held, is moved and
        // not painted with.
        self.stencil_drag_frame(ui.input(|i| i.pointer.latest_pos()), primary_down);
        let stencil_press = in_paint && pressed && !hand && response.hovered() && self.stroke.is_none() && origin.is_some_and(|o| {
            let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            self.stencil_press(o, shift, ctrl)
        });
        if stencil_press || self.stencil_drag.is_some() {
            ui.ctx().request_repaint();
        } else if in_paint && pressed && !hand && response.hovered() && self.stroke.is_none() && !has_uvs {
            self.no_uv_offer_dismissed = false;
            self.toast = Some(("This model has no UVs yet, so there's nowhere for paint to go. Auto-unwrap it first.".into(), self.now));
        } else if in_paint && pressed && !hand && response.hovered() && self.stroke.is_none() && !self.colour_open && !self.tip_open && !self.presets_open && !self.decal_open && self.radial.is_none() {
            if let Some(origin) = origin {
                let part_tap = self.part_pick_wanted(ui);
                let ctrl = ui.input(|i| i.modifiers.command);
                match self.tool {
                    _ if part_tap.is_some() => self.hide_at(origin, rect, part_tap == Some(true)),
                    _ if self.picking_id => {
                        self.picking_id = false;
                        self.mask_from_id_at(origin, rect);
                    }
                    _ if self.picking_mirror_centre => {
                        match self.surface_at(origin, rect) {
                            Some((at, ..)) => {
                                self.brush.mirror_centre = Some(at.to_array());
                                self.picking_mirror_centre = false;
                                self.toast = Some(("The mirrors cross here now. Middle puts them back.".into(), self.now));
                            }
                            None => self.toast = Some(("Tap on the model to put the mirrors' centre there.".into(), self.now)),
                        }
                    }
                    Tool::Clone if ctrl => {
                        self.clone_from = Some(origin);
                        self.toast = Some(("Cloning from here. Paint somewhere else to copy it.".into(), self.now));
                    }
                    // Shift+click carries on from where the last stroke ended, in a straight line.
                    t if t.strokes() && shift && self.flat.is_none() && let Some(from) = self.stroke_end.and_then(|w| self.to_screen(rect)(w)) => {
                        if self.begin_stroke(from, rect) {
                            self.stroke_frame(&[from], rect, ppp, &cam);
                            if let Some(st) = self.stroke.as_mut() {
                                // The line goes all the way, Steady or not.
                                st.lazy = origin;
                            }
                            self.stroke_frame(&[origin], rect, ppp, &cam);
                        }
                    }
                    t if t.strokes() => {
                        if self.begin_stroke(origin, rect) {
                            self.stroke_frame(&[origin], rect, ppp, &cam);
                        }
                    }
                    // Shift fills the whole material at once; otherwise a click or a dragged box
                    // fills once it's let go.
                    Tool::Fill if shift => self.fill_at(origin, rect, true, &cam),
                    Tool::Fill => self.fill_drag = Some((origin, origin, false)),
                    Tool::Gradient => {
                        if self.begin_stroke(origin, rect) {
                            self.stroke_frame(&[origin], rect, ppp, &cam);
                        }
                    }
                    Tool::Picker => self.pick_at(origin, rect),
                    Tool::Decal if self.flat.is_some() => {
                        self.toast = Some(("Decals go on the model: Tab stands it back up.".into(), self.now));
                    }
                    Tool::Decal => self.decal_press(origin, rect),
                    Tool::Select => {
                        let ctrl = ui.input(|i| i.modifiers.command);
                        let combine = self.select_combine(shift, ctrl);
                        if self.select_press(origin, rect, combine) {
                            self.stroke_frame(&[origin], rect, ppp, &cam);
                        }
                    }
                    t if t.later() => self.toast = Some((format!("{} comes later, with smart layers.", t.name()), self.now)),
                    _ => {}
                }
            }
        } else if self.stroke.is_some() {
            self.stroke_frame(&moves, rect, ppp, &cam);
        }
        if self.decal.is_some() && self.flat.is_none() {
            self.decal_frame(hover, primary_down, shift, rect);
        }
        // Arranging the layout: a tap picks the island, point, edge or face under it (Shift adds
        // or takes away), on the model or in the layout. In the layout, dragging what's picked
        // moves it, the box round it turns and scales it, and a drag from empty space picks
        // what the box it draws takes in.
        let arrange_mode = self.workspace == Workspace::Uv && self.arranging && self.mesh.is_some();
        if arrange_mode && pressed && !hand && response.hovered()
            && let Some(o) = origin
        {
            let ctrl = ui.input(|i| i.modifiers.command);
            if self.uv_brush.is_some() && self.flat.is_some() {
                self.uv_brush_press(o, rect);
            } else {
                self.uv_press(o, rect, shift, ctrl);
                // Faces on the model: a drag paints more of them in (Ctrl takes them away).
                if self.uv_pick == uv_edit::Pick::Faces && self.flat.is_none() {
                    self.face_painting = Some(ctrl);
                }
            }
        }
        if let Some(away) = self.face_painting {
            if primary_down && arrange_mode && self.flat.is_none() {
                self.paint_faces(hover, rect, away);
            } else {
                self.face_painting = None;
            }
        }
        if self.uv_brush_stroke.is_some() {
            if primary_down && arrange_mode && self.flat.is_some() {
                self.uv_brush_frame(hover, rect);
                // Relax and Pinch keep working while the pen holds still.
                ui.ctx().request_repaint();
            } else {
                self.uv_brush_release();
            }
        }
        if self.uv_drag.is_some() || self.uv_box.is_some() {
            if primary_down && arrange_mode && self.flat.is_some() {
                self.uv_drag_frame(hover, rect, shift);
            } else {
                self.uv_release(rect);
            }
        }
        // Marking seams in the UV workspace: a tap toggles the edge nearest the pointer; a drag
        // marks the edges running along it (with Ctrl, clears them).
        let seam_mode = self.workspace == Workspace::Uv && self.marking_seams && self.mesh.is_some() && self.flat.is_none();
        if seam_mode && pressed && !hand && response.hovered()
            && let Some(o) = origin
        {
            let ctrl = ui.input(|i| i.modifiers.command);
            match self.seam_way {
                SeamWay::Edges => self.seam_drag = Some((o, ctrl, false)),
                SeamWay::Loops => {
                    // The loop through the edge tapped, marked or cleared as one.
                    let g = self.edge_graph();
                    let not_diagonal = |e: &unwrap::Edge| g.as_ref().is_none_or(|g| !g.is_diagonal(*e));
                    if let (Some(e), Some(g)) = (self.edge_near_where(o, rect, not_diagonal), g.clone()) {
                        let ring = g.edge_loop(e);
                        let clear = ctrl || self.seams.contains(&e);
                        for e in ring {
                            if clear {
                                self.seams.remove(&e);
                            } else {
                                self.seams.insert(e);
                            }
                        }
                    }
                }
                SeamWay::Trace => {
                    if let Some((at, ..)) = self.surface_at(o, rect) {
                        self.seam_trace = Some((vec![at], ctrl));
                    }
                }
            }
        }
        // Tracing: a point every so often along the drag; let go and the edges between them,
        // drawn to the model's creases, are marked.
        if let Some((pts, clearing)) = self.seam_trace.take() {
            let mut pts = pts;
            if let Some(h) = hover
                && let Some((at, ..)) = self.surface_at(h, rect)
                && pts.last().is_none_or(|l| (*l - at).length() > self.model_size() * 0.04)
            {
                pts.push(at);
            }
            if primary_down && seam_mode {
                self.seam_trace = Some((pts, clearing));
            } else if let Some(g) = self.edge_graph() {
                for w in pts.windows(2) {
                    for e in g.trace(w[0], w[1]) {
                        if clearing {
                            self.seams.remove(&e);
                        } else {
                            self.seams.insert(e);
                        }
                    }
                }
            }
        }
        if let Some((last, clearing, moved)) = self.seam_drag {
            let mut prev = last;
            let mut moved = moved;
            for p in moves.iter().copied() {
                if (p - prev).length() < 6.0 {
                    continue;
                }
                moved = true;
                if let Some(e) = self.edge_along(prev, p, rect, self.seam_last) {
                    if clearing {
                        self.seams.remove(&e);
                    } else {
                        self.seams.insert(e);
                    }
                    self.seam_last = Some(e);
                }
                prev = p;
            }
            if !primary_down || !seam_mode {
                if !moved
                    && let Some(e) = self.edge_near(last, rect)
                    && !self.seams.remove(&e)
                {
                    self.seams.insert(e);
                }
                self.seam_drag = None;
                self.seam_last = None;
            } else {
                self.seam_drag = Some((prev, clearing, moved));
            }
        }
        if self.marquee.is_some() {
            self.marquee_frame(hover, primary_down && in_paint, rect, ppp, &cam);
        }
        if self.lasso.is_some() {
            if self.tool == Tool::Select {
                self.lasso_frame(ui, hover, primary_down && in_paint, rect, ppp);
            } else {
                self.lasso = None;
            }
        }
        if let Some((from, to, whole)) = self.fill_drag {
            if primary_down && in_paint && self.tool == Tool::Fill {
                self.fill_drag = Some((from, hover.unwrap_or(to), whole));
            } else {
                self.fill_drag = None;
                let r = Rect::from_two_pos(from, to);
                if self.tool == Tool::Fill {
                    if r.width() < 4.0 && r.height() < 4.0 {
                        self.fill_at(from, rect, whole, &cam);
                    } else {
                        self.fill_boxed(r, rect, ppp, &cam);
                    }
                }
            }
        }
        self.stats.cpu("Painting", painting.elapsed());

        let compositing = std::time::Instant::now();
        // While a stroke paints, only the tiles it reached are composited again.
        let (own, others) = self.stroke_marks();
        for (i, set) in self.sets.iter_mut().enumerate() {
            self.compositor.painting = others.iter().find(|(s, _)| *s == i).map(|(_, m)| m.clone()).or_else(|| own.clone());
            self.compositor.update(&self.rs.device, &self.rs.queue, set);
        }
        self.compositor.painting = None;
        // Painting under a blur, sharpen or warp: one more frame once the stroke is over, to
        // composite all of it again.
        if self.sets.iter().any(|s| self.compositor.patchy(s)) {
            ui.ctx().request_repaint();
        }
        self.compositor.keep_sizes(self.sets.iter().map(|s| s.size));
        self.stats.cpu("Compositing layers", compositing.elapsed());
        self.update_id_preview(hover.filter(|p| rect.contains(*p)), rect);
        // The island under the pen, lit up on the model and the layout alike.
        if self.workspace == Workspace::Uv && self.mesh.is_some() && !self.marking_seams {
            let over = hover.filter(|p| rect.contains(*p) && response.hovered() && self.uv_drag.is_none() && self.uv_box.is_none());
            if over != self.island_hover_at {
                self.island_hover_at = over;
                if self.arranging && self.uv_pick != uv_edit::Pick::Islands {
                    self.hover_island = None;
                    self.uv_hover = over.and_then(|h| self.uv_element_at(h, rect));
                } else {
                    self.uv_hover = None;
                    self.hover_island = over.and_then(|h| self.island_at(h, rect));
                }
            }
        } else {
            self.hover_island = None;
            self.uv_hover = None;
            self.island_hover_at = None;
        }
        let islands = self.island_tint_map();
        if islands.is_none() {
            self.island_tint = None;
        }
        let density = self.density_overlay();
        let params = self.frame_params(rect);
        let stretch = (self.view_mode == ViewMode::Stretch && !self.mask_mode).then(|| self.stretch_overlay()).flatten();
        let baked = if self.shows_bake() { self.bake_view_masks() } else { Vec::new() };
        let shown = if let (true, Some((_, m))) = (self.picking_id, &self.id_preview) {
            Some((self.active_set, m, false))
        } else if self.mask_mode {
            self.sets.get(self.active_set).and_then(|s| s.selected_layer()).and_then(|l| l.mask.as_ref().map(|m| (self.active_set, m, l.mask_invert)))
        } else if let Some(m) = density.as_ref() {
            Some((self.active_set, m, false))
        } else if let Some(m) = islands.as_ref() {
            Some((self.active_set, m, false))
        } else {
            stretch.as_ref().map(|m| (self.active_set, m, false))
        };
        // A baked map is shown on every set; anything else on the active one.
        let overlays: Vec<(usize, &Rc<Mask>, bool)> = if baked.is_empty() { shown.into_iter().collect() } else { baked.iter().map(|(i, m, inv)| (*i, m, *inv)).collect() };
        self.renderer.sync(&self.rs.device, &self.sets, &overlays);
        let drawing = std::time::Instant::now();
        let tex = self.renderer.render(&self.rs, size, &params);
        if self.bench.is_some() {
            self.bench_frame = Some((params.clone(), size));
        }
        self.stats.cpu("Drawing the model", drawing.elapsed());
        self.stats.draws = self.renderer.draw_counts();
        ui.painter().image(tex, rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        self.draw_view_flash(ui, rect);

        if let Some((a, b, combine)) = self.marquee {
            let r = Rect::from_two_pos(a, b);
            let p = ui.painter_at(rect);
            let shape = |stroke: Stroke| match self.brush.select_shape {
                Shape::Ellipse => egui::Shape::ellipse_stroke(r.center(), r.size() * 0.5, stroke),
                _ => egui::Shape::rect_stroke(r, CornerRadius::ZERO, stroke, egui::StrokeKind::Middle),
            };
            p.add(shape(Stroke::new(3.0, Color32::from_black_alpha(170))));
            let colour = match combine {
                Combine::Remove => Color32::from_rgb(0xf0, 0x9a, 0x8a),
                _ => Color32::WHITE,
            };
            p.add(shape(Stroke::new(1.2, colour)));
        }
        if let Some((a, b, _)) = self.fill_drag
            && a.distance(b) >= 4.0
        {
            let p = ui.painter_at(rect);
            let r = Rect::from_two_pos(a, b);
            p.add(egui::Shape::rect_stroke(r, CornerRadius::ZERO, Stroke::new(3.0, Color32::from_black_alpha(170)), egui::StrokeKind::Middle));
            p.add(egui::Shape::rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.2, pal().accent), egui::StrokeKind::Middle));
        }
        if let Some(l) = &self.lasso {
            let p = ui.painter_at(rect);
            let mut outline = l.points.clone();
            if l.shape == Shape::Magnetic {
                outline.extend(l.live.iter().skip(1));
            } else if l.shape == Shape::Polygon
                && let Some(h) = hover
            {
                outline.push(h);
            }
            let colour = match l.combine {
                Combine::Remove => Color32::from_rgb(0xf0, 0x9a, 0x8a),
                _ => Color32::WHITE,
            };
            if outline.len() >= 2 {
                p.add(egui::Shape::line(outline.clone(), Stroke::new(3.0, Color32::from_black_alpha(170))));
                p.add(egui::Shape::line(outline.clone(), Stroke::new(1.2, colour)));
                // How it will close.
                if let (Some(&first), Some(&last)) = (outline.first(), outline.last()) {
                    p.extend(egui::Shape::dashed_line(&[last, first], Stroke::new(1.0, colour.gamma_multiply(0.7)), 5.0, 4.0));
                }
            }
            if let Some(&first) = l.points.first() {
                let near = l.points.len() >= 3 && hover.is_some_and(|h| h.distance(first) < 9.0);
                p.circle_stroke(first, if near { 7.0 } else { 4.0 }, Stroke::new(3.0, Color32::from_black_alpha(170)));
                p.circle_stroke(first, if near { 7.0 } else { 4.0 }, Stroke::new(1.2, if near { pal().accent } else { colour }));
            }
        }
        self.uv_overlays(&ui.painter_at(rect), rect, hover.filter(|_| response.hovered()), seam_mode);
        self.tile_labels(&ui.painter_at(rect), rect);
        // Where the Clone stamp copies from: the spot chosen, and while painting, the spot
        // that's being copied now.
        if in_paint && self.tool == Tool::Clone
            && let Some(from) = self.clone_from
        {
            let p = ui.painter_at(rect);
            let now_from = match (&self.stroke, hover) {
                (Some(st), Some(at)) => st.paint.source.map(|o| at - egui::vec2(o[0], o[1]) / ppp).unwrap_or(from),
                _ => from,
            };
            for (c, w) in [(Color32::from_black_alpha(170), 3.0), (Color32::WHITE, 1.2)] {
                p.circle_stroke(now_from, 9.0, Stroke::new(w, c));
                p.line_segment([now_from - egui::vec2(14.0, 0.0), now_from + egui::vec2(14.0, 0.0)], Stroke::new(w, c));
                p.line_segment([now_from - egui::vec2(0.0, 14.0), now_from + egui::vec2(0.0, 14.0)], Stroke::new(w, c));
            }
        }
        // Where the mirrors cross, once it's been moved off the middle: a diamond, with a short
        // line along each mirrored axis.
        if in_paint
            && self.brush.mirror_centre.is_some()
            && (self.mirror_mask() != 0 || self.brush.radial_axis.is_some())
            && let Some(at) = (self.to_screen(rect))(self.mirror_centre())
        {
            let p = ui.painter_at(rect);
            let to_screen = self.to_screen(rect);
            let size = self.model_size() * 0.08;
            for (c, w) in [(Color32::from_black_alpha(170), 3.5), (pal().accent, 1.5)] {
                for axis in [Axis::X, Axis::Y, Axis::Z] {
                    if self.mirror_mask() & axis.bit() != 0 || self.brush.radial_axis == Some(axis) {
                        let mut d = Vec3::ZERO;
                        d[axis.index()] = size;
                        if let (Some(a), Some(b)) = (to_screen(self.mirror_centre() - d), to_screen(self.mirror_centre() + d)) {
                            p.line_segment([a, b], Stroke::new(w, c));
                        }
                    }
                }
                let r = 6.0;
                let pts = vec![at + egui::vec2(0.0, -r), at + egui::vec2(r, 0.0), at + egui::vec2(0.0, r), at + egui::vec2(-r, 0.0)];
                p.add(egui::Shape::closed_line(pts, Stroke::new(w, c)));
            }
        }
        // The axis the copies turn round: a faint line through the middle, so it's plain what
        // the symmetry is about.
        if in_paint && let Some(axis) = self.brush.radial_axis {
            let to_screen = self.to_screen(rect);
            let mut d = Vec3::ZERO;
            d[axis.index()] = self.model_size() * 0.6;
            if let (Some(a), Some(b)) = (to_screen(self.mirror_centre() - d), to_screen(self.mirror_centre() + d)) {
                let p = ui.painter_at(rect);
                p.line_segment([a, b], Stroke::new(3.0, Color32::from_black_alpha(60)));
                p.line_segment([a, b], Stroke::new(1.0, pal().accent.gamma_multiply(0.55)));
            }
        }
        if in_paint && self.tool == Tool::Select && self.brush.select_shape != Shape::Quick && response.hovered() && !hand {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        if in_paint {
            self.stencil_overlay(ui, rect);
        }
        let stencil_cursor = hover.filter(|_| in_paint && !hand && response.hovered()).and_then(|p| self.stencil_hover(p));
        // Brush cursor: outer ring is the full size, inner ring shows the hardness falloff.
        let quick = self.tool == Tool::Select && self.brush.select_shape == Shape::Quick;
        let painting = self.workspace == Workspace::Paint && self.mesh.is_some() && (self.tool.shows_brush_cursor() || quick);
        if hand && response.hovered() {
            ui.ctx().set_cursor_icon(if nav_drag { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
        } else if let Some(icon) = stencil_cursor.filter(|_| !nav_drag) {
            ui.ctx().set_cursor_icon(icon);
        } else if painting && !nav_drag {
            if let Some(pos) = response.hover_pos() {
                self.brush_cursor(ui.painter(), pos);
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            }
        } else if self.workspace == Workspace::Paint && self.mesh.is_some() && !nav_drag && response.hovered() {
            let grip = if self.tool == Tool::Decal { self.decal_hover_grip(hover, rect) } else { None };
            ui.ctx().set_cursor_icon(match grip {
                Some(decal::Grip::Move) => egui::CursorIcon::Move,
                Some(decal::Grip::Corner(i)) if i % 2 == 0 => egui::CursorIcon::ResizeNwSe,
                Some(decal::Grip::Corner(_)) => egui::CursorIcon::ResizeNeSw,
                Some(decal::Grip::Turn) => if primary_down { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab },
                None => egui::CursorIcon::Crosshair,
            });
        }
        if self.workspace == Workspace::Paint && self.tool == Tool::Gradient {
            self.gradient_overlay(ui.painter());
        }
        if self.workspace == Workspace::Paint && self.tool == Tool::Decal && self.mesh.is_some() && self.flat.is_none() {
            let ghost_at = if hand || nav_drag || !response.hovered() || self.decal_open { None } else { hover };
            self.decal_overlay(ui.painter(), rect, ghost_at);
        }

        // While turning, a small brass dot marks what the model turns about.
        if self.nav.dragging && !pan && self.mesh.is_some() {
            let clip = proj * view * self.nav.pivot.extend(1.0);
            if clip.w > 0.0 {
                let ndc = clip.truncate() / clip.w;
                let at = egui::pos2(rect.left() + (ndc.x + 1.0) * 0.5 * rect.width(), rect.top() + (1.0 - ndc.y) * 0.5 * rect.height());
                let p = ui.painter();
                p.circle_filled(at, 5.0, Color32::from_black_alpha(140));
                p.circle_filled(at, 3.5, pal().accent);
            }
        }

        if ui.ctx().input(|i| !i.raw.hovered_files.is_empty()) {
            ui.painter().rect_stroke(rect.shrink(8.0), CornerRadius::same(16), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
        }
        rect
    }

    /// With the tiles of a UDIM material side by side in the flat view: each tile's number at its
    /// lower corner and a line where it ends, so you can see where a stroke crosses from one into the next.
    fn tile_labels(&self, p: &egui::Painter, rect: Rect) {
        let (Some((offset, across)), true) = (self.flat, self.flat_tiled()) else { return };
        let tiles_here = self.flat_tiles();
        if tiles_here.len() < 2 {
            return;
        }
        let line = Stroke::new(1.0, Color32::from_white_alpha(70));
        for (set, code) in tiles_here {
            let o = tiles::origin(&self.sets[set]);
            let min = rect.min + offset + Vec2::new(o[0], o[1]) * across;
            let tile = Rect::from_min_size(min, Vec2::splat(across));
            p.rect_stroke(tile, CornerRadius::ZERO, line, egui::StrokeKind::Inside);
            let label = (1001 + code).to_string();
            let galley = p.layout_no_wrap(label, theme::mono(12.0), Color32::from_white_alpha(200));
            let at = tile.left_bottom() + Vec2::new(10.0, -galley.size().y - 10.0);
            p.rect_filled(Rect::from_min_size(at - Vec2::new(4.0, 2.0), galley.size() + Vec2::new(8.0, 4.0)), CornerRadius::same(3), Color32::from_black_alpha(130));
            p.galley(at, galley, Color32::WHITE);
        }
    }

    /// Over the model or the layout in the UV workspace: seams in red on the model, with the
    /// edge a tap would mark and any trace being drawn; on the layout every island outlined
    /// faintly, picked ones in brass (moved along with a drag), pinned ones dashed blue.
    /// `hover` is the pen, when it's over this view.
    fn uv_overlays(&mut self, p: &egui::Painter, rect: Rect, hover: Option<Pos2>, seam_mode: bool) {
        if self.workspace != Workspace::Uv || self.mesh.is_none() {
            return;
        }
        if let Some((offset, across)) = self.flat {
            // A UV brush: its ring under the pen.
            if self.arranging
                && self.uv_brush.is_some()
                && let Some(h) = hover
            {
                p.circle_stroke(h, self.uv_brush_size, Stroke::new(3.0, Color32::from_black_alpha(90)));
                p.circle_stroke(h, self.uv_brush_size, Stroke::new(1.5, pal().accent));
            }
            let picked: std::collections::HashSet<usize> = self.picked_triangles().into_iter().collect();
            let outline = self.island_outline();
            let elements = self.arranging && self.uv_pick != uv_edit::Pick::Islands;
            let topo = if self.arranging { self.uv_topology() } else { None };
            let twins = if self.arranging && self.uv_pick == uv_edit::Pick::Edges && !self.uv_picked.is_empty() { self.uv_twins() } else { None };
            let active = elements.then(|| self.uv_active());
            let weights = (elements && self.uv_soft && !self.uv_picked.is_empty()).then(|| self.uv_weights());
            let handles = if self.arranging && self.uv_box.is_none() { self.uv_handles(rect) } else { None };
            // While a drag is under way, the points it moves are drawn where it takes them.
            let mut shown: std::collections::HashMap<u32, glam::Vec2> = self.uv_drag.as_ref().map(|d| d.moved.iter().copied().collect()).unwrap_or_default();
            if let Some(s) = &self.uv_brush_stroke {
                shown.extend(s.at.iter().map(|(p, q)| (*p, *q)));
            }
            let (Some(mesh), Some(outline)) = (self.mesh.as_ref(), outline) else { return };
            let flat = |q: glam::Vec2| rect.min + offset + Vec2::new(q.x, q.y) * across;
            let point_uv = |p: u32| -> glam::Vec2 {
                match (&topo, shown.get(&p)) {
                    (_, Some(q)) => *q,
                    (Some(t), None) => t.uv(mesh, p),
                    (None, None) => glam::Vec2::ZERO,
                }
            };
            let at = |v: u32| -> Pos2 {
                match &topo {
                    Some(t) if !shown.is_empty() => flat(point_uv(t.point_of[v as usize])),
                    _ => flat(glam::Vec2::from(mesh.vertices[v as usize].uv)),
                }
            };
            let pt = |p: u32| flat(point_uv(p));
            // Picking points, edges or faces, the edges inside the islands show faintly, so
            // there's something to aim at. Edges too short to see are left out.
            if let (Some(t), Some(active)) = (&topo, &active) {
                let clip = rect.expand(2.0);
                let mut wire = egui::Mesh::default();
                let faint = Color32::from_rgba_unmultiplied(40, 36, 30, 80);
                for (i, e) in t.edges.iter().enumerate() {
                    if t.border[i] || !active.get(e[2] as usize).copied().unwrap_or(false) {
                        continue;
                    }
                    let (a, b) = (pt(e[0]), pt(e[1]));
                    if (!clip.contains(a) && !clip.contains(b)) || (a - b).length_sq() < 4.0 {
                        continue;
                    }
                    line_quad(&mut wire, a, b, 1.0, faint);
                }
                p.add(egui::Shape::mesh(wire));
            }
            let mut lit = Vec::new();
            for &(a, b, t) in outline.iter() {
                if picked.contains(&t) && !elements {
                    lit.push((a, b));
                } else if self.pinned.contains(&t) {
                    p.extend(egui::Shape::dashed_line(&[at(a), at(b)], Stroke::new(2.0, Color32::from_rgb(0x70, 0xb0, 0xe8)), 6.0, 4.0));
                } else {
                    p.line_segment([at(a), at(b)], Stroke::new(1.0, Color32::from_rgba_unmultiplied(40, 36, 30, 170)));
                }
            }
            for (a, b) in lit {
                p.line_segment([at(a), at(b)], Stroke::new(2.5, pal().accent));
            }
            if let Some(t) = &topo {
                // Soft pick: the points that follow part of the way, fainter the less they move.
                if let Some(w) = &weights {
                    for &(q, k) in w.iter().filter(|(_, k)| *k < 1.0) {
                        p.circle_filled(pt(q), 2.5, pal().accent.gamma_multiply(0.25 + 0.75 * k));
                    }
                }
                // Pinned points: small blue squares, one per point however many vertices it has.
                let mut shown_pins = std::collections::HashSet::new();
                for &v in &self.uv_pins {
                    if let Some(&q) = t.point_of.get(v as usize)
                        && shown_pins.insert(q)
                    {
                        let at = pt(q);
                        if rect.expand(4.0).contains(at) {
                            p.rect_filled(egui::Rect::from_center_size(at, egui::vec2(7.0, 7.0)), 1.0, Color32::from_black_alpha(150));
                            p.rect_filled(egui::Rect::from_center_size(at, egui::vec2(5.0, 5.0)), 1.0, Color32::from_rgb(0x70, 0xb0, 0xe8));
                        }
                    }
                }
                // A picked edge on an island's outline: its other side across the seam, where a
                // stitch would bring it from.
                if let Some(twins) = &twins {
                    for e in &self.uv_picked {
                        if let uv_edit::Element::Edge(a, b) = *e
                            && let Some(i) = t.edge_index(t.point_of[a as usize], t.point_of[b as usize])
                            && let Some(&j) = twins.get(&i)
                        {
                            let ends = [pt(t.edges[j][0]), pt(t.edges[j][1])];
                            p.extend(egui::Shape::dashed_line(&ends, Stroke::new(3.0, pal().accent.gamma_multiply(0.8)), 5.0, 3.0));
                        }
                    }
                }
                let hover = Color32::from_rgba_unmultiplied(255, 220, 120, 220);
                let picked_els = self.uv_picked.iter().map(|e| (*e, pal().accent));
                for (e, colour) in picked_els.chain(self.uv_hover.filter(|_| self.uv_drag.is_none()).map(|e| (e, hover))) {
                    match e {
                        uv_edit::Element::Point(v) => {
                            p.circle(pt(t.point_of[v as usize]), 4.0, colour, Stroke::new(1.0, Color32::from_black_alpha(160)));
                        }
                        uv_edit::Element::Edge(a, b) => {
                            let ends = [pt(t.point_of[a as usize]), pt(t.point_of[b as usize])];
                            p.line_segment(ends, Stroke::new(5.0, Color32::from_black_alpha(110)));
                            p.line_segment(ends, Stroke::new(3.0, colour));
                        }
                        // Faces are lit up in the texture; their outline is drawn below.
                        uv_edit::Element::Face(_) => {}
                    }
                }
                // The outline of the picked faces, and of the face under the pen: the sides that
                // only one of them has, so a patch of faces shows as one shape.
                let corner = |tri: usize, k: usize| t.point_of[mesh.indices[tri * 3 + k] as usize];
                let sides = |faces: &mut dyn Iterator<Item = u32>| {
                    let mut count: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::new();
                    for f in faces {
                        let tris: Vec<usize> = t.face(f as usize).collect();
                        for &tri in &tris {
                            for k in 0..3 {
                                let (a, b) = (corner(tri, k), corner(tri, (k + 1) % 3));
                                let diagonal = tris.iter().any(|o| *o != tri && (0..3).any(|j| corner(*o, j) == a) && (0..3).any(|j| corner(*o, j) == b));
                                if !diagonal {
                                    *count.entry((a.min(b), a.max(b))).or_default() += 1;
                                }
                            }
                        }
                    }
                    count.into_iter().filter(|(_, n)| *n == 1).map(|(e, _)| e).collect::<Vec<_>>()
                };
                let face_of = |e: &uv_edit::Element| if let uv_edit::Element::Face(f) = e { Some(*f) } else { None };
                let picked_sides = sides(&mut self.uv_picked.iter().filter_map(face_of));
                let hover_sides = sides(&mut self.uv_hover.iter().filter(|_| self.uv_drag.is_none()).filter_map(face_of));
                for (list, colour) in [(picked_sides, pal().accent), (hover_sides, hover)] {
                    for (a, b) in list {
                        p.line_segment([pt(a), pt(b)], Stroke::new(4.0, Color32::from_black_alpha(110)));
                        p.line_segment([pt(a), pt(b)], Stroke::new(2.0, colour));
                    }
                }
            }
            if let Some(h) = handles {
                let light = Color32::from_rgb(0xf4, 0xf2, 0xee);
                let shadow = Stroke::new(3.0, Color32::from_black_alpha(110));
                p.add(egui::Shape::closed_line(h.corners.to_vec(), shadow));
                p.add(egui::Shape::closed_line(h.corners.to_vec(), Stroke::new(1.5, light)));
                p.line_segment([h.top, h.knob], shadow);
                p.line_segment([h.top, h.knob], Stroke::new(1.5, light));
                if h.corners_show {
                    for c in h.corners {
                        p.rect(Rect::from_center_size(c, Vec2::splat(9.0)), CornerRadius::same(2), light, Stroke::new(1.0, Color32::from_black_alpha(160)), egui::StrokeKind::Outside);
                    }
                }
                for (i, s) in h.sides.into_iter().enumerate() {
                    if if i % 2 == 0 { h.top_bottom } else { h.left_right } {
                        p.rect(Rect::from_center_size(s, Vec2::splat(7.0)), CornerRadius::same(2), light, Stroke::new(1.0, Color32::from_black_alpha(160)), egui::StrokeKind::Outside);
                    }
                }
                p.circle(h.knob, 6.0, pal().accent, Stroke::new(1.5, Color32::from_black_alpha(160)));
                p.circle(h.centre, 2.5, light, Stroke::new(1.0, Color32::from_black_alpha(160)));
            }
            if let Some((a, b, _, remove)) = self.uv_box {
                let r = Rect::from_two_pos(a, b);
                let colour = if remove { Color32::from_rgba_unmultiplied(220, 220, 220, 220) } else { Color32::from_rgba_unmultiplied(255, 220, 120, 230) };
                p.rect_filled(r, CornerRadius::ZERO, colour.gamma_multiply(0.08));
                let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                p.extend(egui::Shape::dashed_line(&c, Stroke::new(1.5, colour), 6.0, 4.0));
            }
            return;
        }
        let screen = self.to_screen(rect);
        // Points and edges picked on the model, where they aren't hidden behind it.
        if self.arranging
            && self.uv_pick != uv_edit::Pick::Islands
            && (!self.uv_picked.is_empty() || self.uv_hover.is_some())
            && let Some(bvh) = self.model_bvh()
            && let Some(mesh) = self.mesh.as_ref()
        {
            let camera = &self.camera;
            let seen = |w: Vec3| {
                let (from, dir, dist) = camera.sight(w);
                dist > 0.0 && bvh.nearest(from, dir, dist - (dist * 1e-3).max(1e-5)).is_none()
            };
            let pos = |v: u32| Vec3::from(mesh.vertices[v as usize].pos);
            let hover = Color32::from_rgba_unmultiplied(255, 220, 120, 220);
            for (e, colour) in self.uv_picked.iter().map(|e| (*e, pal().accent)).chain(self.uv_hover.map(|e| (e, hover))).take(5000) {
                match e {
                    uv_edit::Element::Point(v) => {
                        if let Some(s) = screen(pos(v)).filter(|_| seen(pos(v))) {
                            p.circle(s, 4.0, colour, Stroke::new(1.0, Color32::from_black_alpha(160)));
                        }
                    }
                    uv_edit::Element::Edge(a, b) => {
                        if let (Some(sa), Some(sb)) = (screen(pos(a)), screen(pos(b)))
                            && seen((pos(a) + pos(b)) * 0.5)
                        {
                            p.line_segment([sa, sb], Stroke::new(5.0, Color32::from_black_alpha(110)));
                            p.line_segment([sa, sb], Stroke::new(3.0, colour));
                        }
                    }
                    uv_edit::Element::Face(_) => {}
                }
            }
        }
        let line = |a: [u32; 3], b: [u32; 3]| (screen(Vec3::from(a.map(f32::from_bits))), screen(Vec3::from(b.map(f32::from_bits))));
        for (a, b) in &self.seams {
            if let (Some(a), Some(b)) = line(*a, *b) {
                p.line_segment([a, b], Stroke::new(3.0, Color32::from_rgb(0xe0, 0x40, 0x30)));
            }
        }
        if seam_mode
            && self.seam_trace.is_none()
            && let Some((a, b)) = hover.and_then(|h| self.edge_near(h, rect))
            && let (Some(a), Some(b)) = line(a, b)
        {
            p.line_segment([a, b], Stroke::new(4.0, Color32::from_rgba_unmultiplied(255, 220, 120, 200)));
        }
        // A trace being drawn, as a dashed guide until it's let go and snaps to the edges.
        if let Some((pts, clearing)) = &self.seam_trace {
            let shown: Vec<Pos2> = pts.iter().filter_map(|w| screen(*w)).chain(hover).collect();
            let colour = if *clearing { Color32::from_rgba_unmultiplied(200, 200, 200, 200) } else { Color32::from_rgba_unmultiplied(255, 220, 120, 220) };
            for w in shown.windows(2) {
                p.extend(egui::Shape::dashed_line(&[w[0], w[1]], Stroke::new(2.5, colour), 8.0, 5.0));
            }
        }
    }

    /// Change how the camera moves, and remember it. Going back to turntable turning stands
    /// a tipped model upright again.
    fn set_cam_prefs(&mut self, prefs: CameraPrefs) {
        if prefs.turning == Turning::Turntable && self.cam_prefs.turning == Turning::Free {
            self.camera.make_level();
        }
        if !prefs.momentum {
            self.nav.spin = Vec2::ZERO;
        }
        self.cam_prefs = prefs;
        self.tips.set_camera(prefs);
    }

    /// A turn or pan begins at `at`: choose what it turns about and how deep the grabbed point is.
    fn start_nav(&mut self, at: Option<Pos2>, rect: Rect) {
        let centre = self.mesh.as_ref().map_or(self.camera.target, |m| m.bounding_sphere().0);
        let grabbed = at.and_then(|p| {
            let (origin, dir) = self.ray(p, rect);
            self.mesh.as_ref()?.raycast_shown(origin, dir, self.shown_slice()).map(|h| origin + dir * h.t)
        });
        self.nav.pivot = match self.cam_prefs.pivot {
            Pivot::Cursor => grabbed.unwrap_or(centre),
            Pivot::Centre => centre,
        };
        self.nav.depth = grabbed.map(|g| self.camera.depth_of(g)).filter(|d| *d > 0.0).unwrap_or(self.camera.distance);
        self.nav.dragging = true;
        self.nav.spin = Vec2::ZERO;
        self.nav.recent.clear();
    }

    /// What the scroll wheel zooms towards at `at`: the model under the cursor, or failing that
    /// a point as deep as the middle of the view. Zooming keeps that point under the cursor, so
    /// the answer holds until the cursor or the camera moves.
    fn zoom_anchor(&mut self, at: Pos2, rect: Rect) -> Vec3 {
        if let Some((p, w)) = self.nav.zoom_at {
            if p.distance(at) < 0.5 {
                return w;
            }
        }
        let (origin, dir) = self.ray(at, rect);
        let hit = self.mesh.as_ref().and_then(|m| m.raycast_shown(origin, dir, self.shown_slice())).map(|h| origin + dir * h.t);
        let eye = self.camera.eye();
        let w = hit.unwrap_or_else(|| {
            // The point on this ray as deep as the middle of the view.
            let first = self.camera.distance - (origin - eye).dot(self.camera.forward());
            origin + dir * (first / dir.dot(self.camera.forward()).max(1e-3))
        });
        self.nav.zoom_at = Some((at, w));
        w
    }

    /// Outer ring is the brush at full pressure. While the pen is down, a filled disc shows the
    /// size and strength the current pressure gives. Tilt flattens the ring into an ellipse.
    fn brush_cursor(&self, p: &egui::Painter, pos: Pos2) {
        let pen = self.pen.status();
        let r = self.brush.size * 0.5;
        let light = Color32::from_rgb(0xf4, 0xf2, 0xee);
        // With Steady, the ring is where the brush is, on a string the pen pulls along.
        let pos = match &self.stroke {
            Some(st) if self.brush.steady > 0.005 => {
                if (st.lazy - pos).length() > 1.0 {
                    p.line_segment([st.lazy, pos], Stroke::new(3.0, Color32::from_black_alpha(90)));
                    p.line_segment([st.lazy, pos], Stroke::new(1.2, light));
                    p.circle(pos, 3.0, light, Stroke::new(1.0, Color32::from_black_alpha(120)));
                }
                st.lazy
            }
            _ => pos,
        };

        let (axis, squash) = self.tilt_shape(&pen);
        let ellipse = |radius: f32| -> Vec<Pos2> {
            let perp = axis.rot90();
            (0..64)
                .map(|i| {
                    let a = i as f32 / 64.0 * std::f32::consts::TAU;
                    pos + axis * (a.cos() * radius * squash) + perp * (a.sin() * radius)
                })
                .collect()
        };

        if pen.active && pen.sample.touching {
            let k = self.brush.curve.apply(pen.sample.pressure);
            let size_k = if self.brush.pen_size { k } else { 1.0 };
            let alpha_k = if self.brush.pen_opacity { k } else { 1.0 };
            let fill = Color32::from_rgba_unmultiplied(0xc9, 0xa0, 0x63, (40.0 + 120.0 * alpha_k * self.brush.opacity) as u8);
            p.add(egui::Shape::convex_polygon(ellipse(r * size_k), fill, Stroke::NONE));
        }
        p.add(egui::Shape::closed_line(ellipse(r + 1.0), Stroke::new(1.0, Color32::from_black_alpha(120))));
        p.add(egui::Shape::closed_line(ellipse(r), Stroke::new(1.5, light)));
        if self.brush.hardness < 0.95 && r * self.brush.hardness > 3.0 {
            p.add(egui::Shape::closed_line(ellipse(r * self.brush.hardness), Stroke::new(1.0, light.gamma_multiply(0.35))));
        }
        p.circle_filled(pos, 1.5, light);
    }


    /// Tilt squashes the dab across the direction the pen leans: (axis, squash).
    fn tilt_shape(&self, pen: &crate::pen::PenStatus) -> (Vec2, f32) {
        if self.brush.pen_tilt && pen.active {
            let t = Vec2::from(pen.sample.tilt);
            let lean = t.length().min(1.0);
            (if lean > 0.02 { t / t.length() } else { Vec2::X }, 1.0 - 0.6 * lean)
        } else {
            (Vec2::X, 1.0)
        }
    }

    // ---------------------------------------------------------------- painting

    /// The ray from the camera through a point of the viewport: where it starts on the near
    /// plane, and its direction.
    fn ray(&self, pos: Pos2, rect: Rect) -> (Vec3, Vec3) {
        let x = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let y = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
        let inv = (self.camera.projection(rect.width() / rect.height().max(1.0)) * self.camera.view()).inverse();
        let near = inv.project_point3(glam::Vec3::new(x, y, 0.0));
        let far = inv.project_point3(glam::Vec3::new(x, y, 1.0));
        (near, (far - near).normalize())
    }

    /// The mesh under a point of the viewport.
    fn pick(&self, pos: Pos2, rect: Rect) -> Option<mesh::Hit> {
        if let Some((offset, across)) = self.flat {
            let uv = (pos - rect.min - offset) / across;
            return self.uv_hit(glam::Vec2::new(uv.x, uv.y));
        }
        let (origin, dir) = self.ray(pos, rect);
        self.mesh.as_ref()?.raycast_shown(origin, dir, self.shown_slice())
    }

    /// The triangle of the active material whose UVs cover `uv`, as if it had been clicked. With
    /// tiles laid side by side that is any tile of the active material, where `uv` falls in it.
    fn uv_hit(&self, uv: glam::Vec2) -> Option<mesh::Hit> {
        let mesh = self.mesh.as_ref()?;
        let shown = self.shown_slice();
        let sets = if self.flat_tiled() { tiles::group(&self.sets, self.active_set) } else { vec![self.active_set] };
        for set in sets {
            let uv = uv - glam::Vec2::from(self.flat_origin(set));
            let draw = self.renderer.mesh_draw(set)?;
            for r in &draw.ranges {
                for tri in (r.start / 3)..(r.end / 3) {
                    if shown.is_some_and(|s| !s[tri as usize]) {
                        continue;
                    }
                    let idx = &mesh.indices[tri as usize * 3..tri as usize * 3 + 3];
                    let [a, b, c] = [0, 1, 2].map(|k| glam::Vec2::from(mesh.vertices[idx[k] as usize].uv));
                    let (v0, v1, v2) = (b - a, c - a, uv - a);
                    let den = v0.perp_dot(v1);
                    if den.abs() < 1e-12 {
                        continue;
                    }
                    let s = v2.perp_dot(v1) / den;
                    let t = v0.perp_dot(v2) / den;
                    if s >= 0.0 && t >= 0.0 && s + t <= 1.0 {
                        return Some(mesh::Hit { triangle: tri as usize, t: 0.0, bary: [1.0 - s - t, s, t] });
                    }
                }
            }
        }
        None
    }

    /// Make the material under `pos` the one being painted, when the model has several.
    fn activate_set_at(&mut self, pos: Pos2, rect: Rect) -> Option<mesh::Hit> {
        let hit = self.pick(pos, rect);
        if let (Some(h), Some(mesh)) = (&hit, &self.mesh) {
            let before = self.active_set;
            self.active_set = mesh.material_of(h.triangle).min(self.sets.len().saturating_sub(1));
            // Another tile of the same material shows the same stack, with the same layer chosen.
            if before != self.active_set && self.sets.get(before).is_some_and(|b| b.joined) && tiles::group(&self.sets, before).contains(&self.active_set) {
                let selected = self.sets[before].selected;
                let now = &mut self.sets[self.active_set];
                now.selected = selected.min(now.layers.len().saturating_sub(1));
            }
        }
        hit
    }

    /// What the brush lays down, before the tool decides on mode and target.
    /// The axes mirrored, as a mask (x 1, y 2, z 4), counting an older single-axis setting.
    fn mirror_mask(&self) -> u8 {
        self.brush.mirror_axes | self.brush.mirror.map_or(0, Axis::bit)
    }

    /// Where the mirrors cross: the point picked on the model, or its middle.
    fn mirror_centre(&self) -> Vec3 {
        if let Some(c) = self.brush.mirror_centre {
            return Vec3::from(c);
        }
        self.mesh.as_ref().map_or(Vec3::ZERO, |m| {
            let (lo, hi) = m.bounds();
            (lo + hi) * 0.5
        })
    }

    fn toggle_mirror(&mut self, axis: Axis) {
        self.brush.mirror_axes = self.mirror_mask() ^ axis.bit();
        self.brush.mirror = None;
    }

    fn paint_values(&self) -> brush::Paint {
        let c = self.primary;
        let b = &self.brush;
        brush::Paint {
            mode: brush::Mode::Paint,
            colour: [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0],
            material: [b.rough, b.metal, b.height],
            channels: [b.paint_colour, b.paint_rough, b.paint_metal, b.paint_height],
            glow: b.paint_glow.then_some(b.glow),
            alpha: b.paint_alpha.then_some(b.alpha),
            coat: b.paint_coat.then_some(b.coat),
            sheen: b.paint_sheen.then_some(b.sheen),
            subsurface: b.paint_subsurface.then_some(b.subsurface),
            aniso: b.paint_aniso.then_some(b.aniso),
            transmission: b.paint_transmission.then_some(b.transmission),
            hardness: b.hardness,
            fill_opacity: b.opacity,
            texture: self.texture_paint(),
            stamped: self.brush_stamp.as_ref().is_some_and(|(t, _)| *t == b.tip && *t != brush_tip::Tip::Round),
            grain: (b.dynamics.grain != Grain::None && b.dynamics.grain == self.brush_grain).then(|| brush::GrainPaint {
                tile: Projection::Surface.tile(self.model_size(), 1.0) * 0.5 * b.dynamics.grain_scale,
                depth: b.dynamics.grain_depth,
            }),
            decal: false,
            square: false,
            source: None,
            smear: false,
            blur: None,
            gradient: None,
            mirror: self.symmetry(),
        }
    }

    /// The mirrors and the turn round an axis, as the brush wants them: `None` for neither.
    fn symmetry(&self) -> Option<(u32, [f32; 3])> {
        let radial = self.brush.radial_axis.map(|a| (a.index(), self.brush.radial_count));
        let mask = brush::symmetry_mask(self.mirror_mask() as u32, radial);
        (mask != 0).then(|| (mask, self.mirror_centre().to_array()))
    }

    /// How the brush sees the work: through the camera, or the texture laid flat.
    fn brush_view(&self, rect: Rect, size: [u32; 2]) -> brush::View {
        if let Some((offset, across)) = self.flat {
            let (w, h) = (rect.width().max(1.0), rect.height().max(1.0));
            // UV (u, v) lands at offset + (u, v) * across points; in clip space x runs right and y up.
            let view_proj = glam::Mat4::from_cols(
                glam::Vec4::new(2.0 * across / w, 0.0, 0.0, 0.0),
                glam::Vec4::new(0.0, -2.0 * across / h, 0.0, 0.0),
                glam::Vec4::new(0.0, 0.0, 1.0, 0.0),
                glam::Vec4::new(2.0 * offset.x / w - 1.0, 1.0 - 2.0 * offset.y / h, 0.0, 1.0),
            );
            return brush::View { view_proj, eye: Vec3::ZERO, size, along: None, flat: true };
        }
        let view_proj = self.camera.projection(rect.width() / rect.height().max(1.0)) * self.camera.view();
        // Without perspective every pixel looks the same way, as a decal does.
        brush::View { view_proj, eye: self.camera.eye(), size, along: self.camera.ortho.then(|| -self.camera.forward()), flat: false }
    }

    /// How many UDIM tiles across and up the active material's tiles reach, to fit in the flat view.
    fn tile_extent(&self) -> (f32, f32) {
        let (mut cols, mut rows) = (1.0f32, 1.0f32);
        if self.workspace == Workspace::Paint {
            for i in tiles::group(&self.sets, self.active_set) {
                let o = tiles::origin(&self.sets[i]);
                (cols, rows) = (cols.max(o[0] + 1.0), rows.max(1.0 - o[1]));
            }
        }
        (cols, rows)
    }

    /// Whether the texture laid flat shows the tiles of a material side by side, as they lie
    /// in UDIM space: while painting. (The UV workspace edits one tile's layout at a time.)
    fn flat_tiled(&self) -> bool {
        self.flat.is_some() && self.workspace == Workspace::Paint
    }

    /// Where tile `set` lies in the flat view, in UV space: right and down in Umber's v.
    fn flat_origin(&self, set: usize) -> [f32; 2] {
        if self.flat_tiled() { self.sets.get(set).map_or([0.0; 2], tiles::origin) } else { [0.0; 2] }
    }

    /// The sets the flat view lays out, with their tiles: those that share the active one's stack.
    fn flat_tiles(&self) -> Vec<(usize, u32)> {
        if !self.flat_tiled() {
            return Vec::new();
        }
        let group = tiles::group(&self.sets, self.active_set);
        if group.len() < 2 {
            return Vec::new();
        }
        group.into_iter().filter_map(|i| Some((i, tiles::tile_of(&self.sets[i])? - 1001))).collect()
    }

    /// The texture laid flat for `rect`, as the renderer wants it: clip-space corner and size.
    fn flat_params(&self, rect: Rect) -> Option<(usize, [f32; 4])> {
        let (offset, across) = self.flat?;
        let (w, h) = (rect.width().max(1.0), rect.height().max(1.0));
        Some((self.active_set, [2.0 * offset.x / w - 1.0, 1.0 - 2.0 * offset.y / h, 2.0 * across / w, -2.0 * across / h]))
    }

    /// Lay the texture flat, fitted to the view, or stand the model back up.
    /// With the model and layout side by side, the half under the pen goes full size.
    fn toggle_flat(&mut self) {
        if let Some(split) = self.split.take() {
            self.tips.set_side_by_side(false);
            self.flat = None;
            if split.active == Pane::Model {
                return;
            }
        } else if self.flat.is_some() {
            self.flat = None;
            return;
        }
        self.set_down_decal();
        let rect = self.view_full;
        // The tiles of a joined material side by side, all in view.
        let (cols, rows) = self.tile_extent();
        let across = ((rect.width() - 120.0) / cols).min((rect.height() - 120.0) / rows).max(100.0);
        self.flat = Some((egui::vec2((rect.width() - across * cols) * 0.5, (rect.height() - across * rows) * 0.5 + (rows - 1.0) * across), across));
    }

    /// Every triangle's UV island, made once per layout.
    fn islands(&mut self) -> Option<Rc<Vec<u32>>> {
        if let Some((generation, i)) = &self.island_of
            && *generation == self.mesh_generation
        {
            return Some(i.clone());
        }
        let i = Rc::new(self.mesh.as_ref()?.uv_islands());
        self.island_of = Some((self.mesh_generation, i.clone()));
        Some(i)
    }

    /// Every island's outline in the active material: the edges only one triangle uses.
    fn island_outline(&mut self) -> Option<Rc<Vec<(u32, u32, usize)>>> {
        if let Some((generation, set, o)) = &self.island_outline
            && *generation == self.mesh_generation
            && *set == self.active_set
        {
            return Some(o.clone());
        }
        let mesh = self.mesh.as_ref()?;
        let draw = self.renderer.mesh_draw(self.active_set)?;
        let mut count: std::collections::HashMap<(u32, u32), (u32, usize)> = std::collections::HashMap::new();
        for r in &draw.ranges {
            for t in (r.start / 3) as usize..(r.end / 3) as usize {
                for c in 0..3 {
                    let (a, b) = (mesh.indices[t * 3 + c], mesh.indices[t * 3 + (c + 1) % 3]);
                    count.entry((a.min(b), a.max(b))).or_insert((0, t)).0 += 1;
                }
            }
        }
        let o: Rc<Vec<(u32, u32, usize)>> = Rc::new(count.into_iter().filter(|(_, (n, _))| *n == 1).map(|((a, b), (_, t))| (a, b, t)).collect());
        self.island_outline = Some((self.mesh_generation, self.active_set, o.clone()));
        Some(o)
    }

    /// The island under `pos` in the texture view.
    fn island_at(&mut self, pos: Pos2, rect: Rect) -> Option<u32> {
        let hit = self.pick(pos, rect)?;
        self.islands()?.get(hit.triangle).copied()
    }

    /// Triangles of the picked islands, in the active material.
    fn picked_triangles(&mut self) -> Vec<usize> {
        let Some(islands) = self.islands() else { return Vec::new() };
        let Some(draw) = self.renderer.mesh_draw(self.active_set) else { return Vec::new() };
        let mut out = Vec::new();
        for r in &draw.ranges {
            for t in (r.start / 3) as usize..(r.end / 3) as usize {
                if islands.get(t).is_some_and(|i| self.picked_islands.contains(i)) {
                    out.push(t);
                }
            }
        }
        out
    }

    /// The layout's points, edges and faces, made once per layout.
    fn uv_topology(&mut self) -> Option<Rc<uv_edit::Topology>> {
        if let Some((generation, t)) = &self.uv_topology
            && *generation == self.mesh_generation
        {
            return Some(t.clone());
        }
        let islands = self.islands()?;
        let t = Rc::new(uv_edit::Topology::new(self.mesh.as_ref()?, &islands));
        self.uv_topology = Some((self.mesh_generation, t.clone()));
        Some(t)
    }

    /// Which triangles are in the active material.
    fn uv_active(&mut self) -> Rc<Vec<bool>> {
        if let Some((generation, set, a)) = &self.uv_active
            && *generation == self.mesh_generation
            && *set == self.active_set
        {
            return a.clone();
        }
        let n = self.mesh.as_deref().map_or(0, Mesh::triangle_count);
        let mut a = vec![false; n];
        for t in self.material_triangles() {
            if t < n {
                a[t] = true;
            }
        }
        let a = Rc::new(a);
        self.uv_active = Some((self.mesh_generation, self.active_set, a.clone()));
        a
    }

    /// Where `pos` is in the layout, 0 to 1 across the texture, when it's laid flat.
    fn layout_uv(&self, pos: Pos2, rect: Rect) -> Option<glam::Vec2> {
        let (offset, across) = self.flat?;
        let uv = (pos - rect.min - offset) / across;
        Some(glam::Vec2::new(uv.x, uv.y))
    }

    /// Texels across the active material's texture.
    fn texels_across(&self) -> f32 {
        self.sets.get(self.active_set).map_or_else(texset::size, |s| s.size) as f32
    }

    /// The point, edge or face under `pos`, in the layout or on the model, in the active
    /// material.
    fn uv_element_at(&mut self, pos: Pos2, rect: Rect) -> Option<uv_edit::Element> {
        let topo = self.uv_topology()?;
        let active = self.uv_active();
        let pick = self.uv_pick;
        if let (Some(uv), Some((_, across))) = (self.layout_uv(pos, rect), self.flat) {
            let reach = 12.0 / across;
            let mesh = self.mesh.as_ref()?;
            return match pick {
                uv_edit::Pick::Islands => None,
                uv_edit::Pick::Points => topo.point_near(mesh, &active, uv, reach),
                uv_edit::Pick::Edges => topo.edge_near(mesh, &active, uv, reach * 0.75),
                uv_edit::Pick::Faces => self.uv_hit(uv).map(|h| topo.face_of(h.triangle)),
            };
        }
        let hit = self.pick(pos, rect).filter(|h| active.get(h.triangle).copied().unwrap_or(false))?;
        topo.on_triangle(self.mesh.as_ref()?, pick, hit.triangle, hit.bary)
    }

    /// The points a move takes all the way: the picked islands', or the picked points, edges
    /// and faces'.
    fn uv_moving(&mut self) -> std::collections::BTreeSet<u32> {
        let Some(topo) = self.uv_topology() else { return Default::default() };
        if self.uv_pick == uv_edit::Pick::Islands {
            let tris = self.picked_triangles();
            let Some(mesh) = self.mesh.as_ref() else { return Default::default() };
            return tris.iter().flat_map(|t| (0..3).map(move |k| mesh.indices[t * 3 + k])).map(|v| topo.point_of[v as usize]).collect();
        }
        let Some(mesh) = self.mesh.as_ref() else { return Default::default() };
        topo.points(mesh, &self.uv_picked)
    }

    /// How much each point follows a move of what's picked, worked out again only when the
    /// pick, the layout or soft pick's reach changes.
    fn uv_weights(&mut self) -> Rc<Vec<(u32, f32)>> {
        let islands_mode = self.uv_pick == uv_edit::Pick::Islands;
        let soft = if self.uv_soft && !islands_mode { self.uv_soft_reach } else { 0.0 };
        let mut islands: Vec<u32> = if islands_mode { self.picked_islands.iter().copied().collect() } else { Vec::new() };
        islands.sort_unstable();
        let picked: Vec<uv_edit::Element> = if islands_mode { Vec::new() } else { self.uv_picked.iter().copied().collect() };
        let key = (self.mesh_generation, self.active_set, self.uv_pick, picked, islands, soft.to_bits());
        if let Some((k, w)) = &self.uv_weights
            && *k == key
        {
            return w.clone();
        }
        let moving = self.uv_moving();
        let w = match (self.uv_topology(), self.mesh.as_ref()) {
            (Some(topo), Some(mesh)) => topo.weights(mesh, &moving, soft),
            _ => Vec::new(),
        };
        let w = Rc::new(w);
        self.uv_weights = Some((key, w.clone()));
        w
    }

    /// The box round the points that move all the way, in the layout, and how many there are.
    fn uv_bounds(&mut self) -> Option<(glam::Vec2, glam::Vec2, usize)> {
        let w = self.uv_weights();
        let topo = self.uv_topology()?;
        let mesh = self.mesh.as_ref()?;
        let full: Vec<glam::Vec2> = w.iter().filter(|(_, k)| *k >= 1.0).map(|(p, _)| topo.uv(mesh, *p)).collect();
        if full.is_empty() {
            return None;
        }
        let (lo, hi) = uv_edit::bounds(&full);
        Some((lo, hi, full.len()))
    }

    /// The box round what's picked in the layout as it lands on screen, while there's more
    /// than one point in it to turn or scale.
    fn uv_handles(&mut self, rect: Rect) -> Option<UvHandles> {
        let (offset, across) = self.flat?;
        let (lo, hi, xf) = match &self.uv_drag {
            Some(d) if d.boxed => (d.lo, d.hi, d.xf),
            Some(_) => return None,
            None => match self.uv_bounds()? {
                (lo, hi, n) if n >= 2 => (lo, hi, uv_edit::Xform::default()),
                _ => return None,
            },
        };
        let flat = |q: glam::Vec2| rect.min + offset + Vec2::new(q.x, q.y) * across;
        let screen = |p: glam::Vec2| flat(xf.apply(p));
        let corners = uv_edit::corners(lo, hi).map(screen);
        let sides = uv_edit::sides(lo, hi).map(screen);
        let centre = screen((lo + hi) * 0.5);
        let top = sides[0];
        let out = top - centre;
        let dir = if out.length() > 1e-3 { out / out.length() } else { Vec2::new(0.0, -1.0) };
        let size = (hi - lo) * across;
        Some(UvHandles {
            corners,
            sides,
            knob: top + dir * 26.0,
            top,
            centre,
            corners_show: size.max_element() > 10.0,
            top_bottom: size.x > 36.0 && size.y > 4.0,
            left_right: size.y > 36.0 && size.x > 4.0,
            area: Rect::from_min_max(flat(lo), flat(hi)),
        })
    }

    /// A press while arranging: the box's handles first, then whatever's under the pen, then
    /// the inside of the box, then a box to pick with.
    fn uv_press(&mut self, o: Pos2, rect: Rect, shift: bool, ctrl: bool) {
        use uv_edit::{Grip, Pick};
        let flat = self.flat.is_some();
        let grip = if flat { self.uv_handles(rect).and_then(|h| h.grip_at(o)) } else { None };
        if let Some(g) = grip.filter(|g| *g != Grip::Move && !shift && !ctrl) {
            self.uv_start_drag(g, o, rect);
            return;
        }
        let toggled = shift || ctrl;
        let inside = flat && grip == Some(Grip::Move) && !toggled;
        if self.uv_pick == Pick::Islands {
            match self.island_at(o, rect) {
                Some(i) if ctrl => {
                    self.picked_islands.remove(&i);
                }
                Some(i) if shift => {
                    if !self.picked_islands.remove(&i) {
                        self.picked_islands.insert(i);
                    }
                }
                Some(i) => {
                    if !self.picked_islands.contains(&i) {
                        self.picked_islands = [i].into_iter().collect();
                        self.picked_first = Some(i);
                    }
                    if flat {
                        self.uv_start_drag(Grip::Move, o, rect);
                    }
                }
                None if inside => self.uv_start_drag(Grip::Move, o, rect),
                None if flat => self.uv_box = Some((o, o, shift, ctrl)),
                None if !toggled => self.picked_islands.clear(),
                None => {}
            }
            if self.picked_first.is_none_or(|f| !self.picked_islands.contains(&f)) {
                self.picked_first = self.picked_islands.iter().min().copied();
            }
            return;
        }
        match self.uv_element_at(o, rect) {
            Some(e) if ctrl => {
                self.uv_picked.remove(&e);
            }
            Some(e) if shift => {
                if !self.uv_picked.remove(&e) {
                    self.uv_picked.insert(e);
                }
            }
            Some(e) => {
                if !self.uv_picked.contains(&e) {
                    self.uv_picked = [e].into_iter().collect();
                }
                if flat {
                    self.uv_start_drag(Grip::Move, o, rect);
                }
            }
            None if inside => self.uv_start_drag(Grip::Move, o, rect),
            None if flat => self.uv_box = Some((o, o, shift, ctrl)),
            None if !toggled => self.uv_picked.clear(),
            None => {}
        }
    }

    fn uv_start_drag(&mut self, grip: uv_edit::Grip, o: Pos2, rect: Rect) {
        let (Some(from), Some((lo, hi, n))) = (self.layout_uv(o, rect), self.uv_bounds()) else { return };
        self.uv_drag = Some(UvDrag { grip, from, lo, hi, pressed: o, boxed: n >= 2, xf: uv_edit::Xform::default(), moved: Vec::new() });
    }

    /// The pen moved while dragging in the layout: work out where the picked points go now.
    fn uv_drag_frame(&mut self, now: Option<Pos2>, rect: Rect, shift: bool) {
        let Some(now) = now else { return };
        if let Some(b) = self.uv_box.as_mut() {
            b.1 = now;
            return;
        }
        let Some(to) = self.layout_uv(now, rect) else { return };
        let size = self.texels_across();
        let islands = self.uv_pick == uv_edit::Pick::Islands;
        let snap = self.uv_snap;
        let w = self.uv_weights();
        let (Some(topo), Some(d), Some(mesh)) = (self.uv_topology(), self.uv_drag.as_ref(), self.mesh.as_ref()) else { return };
        let still = d.grip == uv_edit::Grip::Move && (now - d.pressed).length() < 3.0;
        let mut xf = if still { uv_edit::Xform::default() } else { uv_edit::drag(d.grip, d.lo, d.hi, d.from, to, shift) };
        if snap && islands && d.grip == uv_edit::Grip::Move {
            xf.shift = uv_edit::snap_shift(d.lo, xf.shift, size);
        }
        let moved = if xf.is_identity() { Vec::new() } else { topo.moved(mesh, &w, &xf, (snap && !islands).then_some(size)) };
        if let Some(d) = self.uv_drag.as_mut() {
            d.xf = xf;
            d.moved = moved;
        }
    }

    /// The pen pressed in the layout with a UV brush on: gather the points it can move.
    fn uv_brush_press(&mut self, o: Pos2, rect: Rect) {
        let (Some(kind), Some(start)) = (self.uv_brush, self.layout_uv(o, rect)) else { return };
        let (Some(topo), Some(mesh)) = (self.uv_topology(), self.mesh.as_deref().cloned()) else { return };
        let active = self.uv_active();
        let mut can = vec![false; topo.point_count()];
        for t in 0..mesh.triangle_count() {
            if active.get(t).copied().unwrap_or(false) {
                for k in 0..3 {
                    can[topo.point_of[mesh.indices[t * 3 + k] as usize] as usize] = true;
                }
            }
        }
        let points: Vec<(u32, glam::Vec2)> = (0..topo.point_count() as u32)
            .filter(|&p| can[p as usize] && !topo.vertices(p).iter().any(|v| self.uv_pins.contains(v)))
            .map(|p| (p, topo.uv(&mesh, p)))
            .collect();
        let reach = self.uv_brush_size / self.flat.map_or(1.0, |f| f.1);
        let k = 0.25 + 0.75 * self.pressure();
        let grab = if kind == uv_edit::UvBrush::Grab {
            points.iter().enumerate().map(|(i, (_, q))| (i, uv_edit::brush_falloff(q.distance(start), reach) * k)).filter(|(_, w)| *w > 0.0).collect()
        } else {
            Vec::new()
        };
        let neighbours = (kind == uv_edit::UvBrush::Relax).then(|| Rc::new(topo.neighbours()));
        self.uv_brush_stroke = Some(UvBrushStroke { kind, start, points, grab, at: Default::default(), neighbours });
    }

    /// The pen moved, or stayed down, with a UV brush stroke under way.
    fn uv_brush_frame(&mut self, now: Option<Pos2>, rect: Rect) {
        let (Some(now), Some(across)) = (now.and_then(|n| self.layout_uv(n, rect)), self.flat.map(|f| f.1)) else { return };
        let reach = self.uv_brush_size / across;
        let strength = self.uv_brush_strength * self.pressure();
        let Some(s) = self.uv_brush_stroke.as_mut() else { return };
        match s.kind {
            uv_edit::UvBrush::Grab => {
                let shift = now - s.start;
                for &(i, w) in &s.grab {
                    let (p, q) = s.points[i];
                    s.at.insert(p, q + shift * w);
                }
            }
            kind => {
                let cur = |at: &std::collections::HashMap<u32, glam::Vec2>, p: u32, q: glam::Vec2| at.get(&p).copied().unwrap_or(q);
                let mut next = Vec::new();
                for &(p, q) in &s.points {
                    let here = cur(&s.at, p, q);
                    let w = uv_edit::brush_falloff(here.distance(now), reach) * strength;
                    if w <= 0.0 {
                        continue;
                    }
                    let to = if kind == uv_edit::UvBrush::Pinch {
                        here + (now - here) * (w * 0.08)
                    } else {
                        let Some(n) = &s.neighbours else { continue };
                        let around = &n[p as usize];
                        if around.is_empty() {
                            continue;
                        }
                        // The neighbours as the stroke has them; those it can't move stay put.
                        let mid = around
                            .iter()
                            .map(|&o| s.at.get(&o).copied().or_else(|| s.points.binary_search_by_key(&o, |e| e.0).ok().map(|i| s.points[i].1)).unwrap_or(here))
                            .sum::<glam::Vec2>()
                            / around.len() as f32;
                        here + (mid - here) * (w * 0.5)
                    };
                    next.push((p, to));
                }
                s.at.extend(next);
            }
        }
    }

    /// The pen lifted from a UV brush stroke: what it moved goes into the layout.
    fn uv_brush_release(&mut self) {
        let Some(s) = self.uv_brush_stroke.take() else { return };
        let moved: Vec<(u32, glam::Vec2)> = s.at.into_iter().filter(|(p, q)| s.points.binary_search_by_key(p, |e| e.0).ok().is_none_or(|i| s.points[i].1 != *q)).collect();
        if moved.is_empty() {
            return;
        }
        let what = match s.kind {
            uv_edit::UvBrush::Grab => "Grab",
            uv_edit::UvBrush::Relax => "Relax",
            uv_edit::UvBrush::Pinch => "Pinch",
        };
        let n = moved.len();
        self.apply_uv_moves_said(&moved, format!("{what} brush moved {n} point{}.", if n == 1 { "" } else { "s" }), true);
    }

    /// The pen lifted: pick what the box took in, or put the moved points into the layout.
    fn uv_release(&mut self, rect: Rect) {
        if let Some((start, end, add, remove)) = self.uv_box.take() {
            self.uv_box_pick(start, end, add, remove, rect);
            return;
        }
        let Some(d) = self.uv_drag.take() else { return };
        if d.xf.is_identity() || d.moved.is_empty() {
            return;
        }
        let what = match d.grip {
            uv_edit::Grip::Move => "Moved",
            uv_edit::Grip::Turn => "Turned",
            _ => "Scaled",
        };
        self.apply_uv_moves(&d.moved, what);
    }

    /// Pick what's wholly inside the box dragged from `start` to `end`: add to the pick with
    /// Shift, take away with Ctrl. A box too small to mean anything is a tap on empty space.
    fn uv_box_pick(&mut self, start: Pos2, end: Pos2, add: bool, remove: bool, rect: Rect) {
        let toggled = add || remove;
        if (end - start).length() < 4.0 {
            if !toggled {
                self.picked_islands.clear();
                self.uv_picked.clear();
            }
            return;
        }
        let (Some(a), Some(b)) = (self.layout_uv(start, rect), self.layout_uv(end, rect)) else { return };
        let (lo, hi) = (a.min(b), a.max(b));
        if self.uv_pick == uv_edit::Pick::Islands {
            let Some(islands) = self.islands() else { return };
            let tris = self.material_triangles();
            let Some(mesh) = self.mesh.as_ref() else { return };
            let mut whole: std::collections::HashMap<u32, bool> = std::collections::HashMap::new();
            for t in tris {
                let inside = (0..3).all(|k| {
                    let q = glam::Vec2::from(mesh.vertices[mesh.indices[t * 3 + k] as usize].uv);
                    q.cmpge(lo).all() && q.cmple(hi).all()
                });
                *whole.entry(islands[t]).or_insert(true) &= inside;
            }
            if !toggled {
                self.picked_islands.clear();
            }
            for (i, _) in whole.into_iter().filter(|(_, w)| *w) {
                if remove {
                    self.picked_islands.remove(&i);
                } else {
                    self.picked_islands.insert(i);
                }
            }
            if self.picked_first.is_none_or(|f| !self.picked_islands.contains(&f)) {
                self.picked_first = self.picked_islands.iter().min().copied();
            }
            return;
        }
        let (Some(topo), active) = (self.uv_topology(), self.uv_active()) else { return };
        let Some(mesh) = self.mesh.as_ref() else { return };
        let got = topo.inside(mesh, &active, self.uv_pick, lo, hi);
        if !toggled {
            self.uv_picked.clear();
        }
        for e in got {
            if remove {
                self.uv_picked.remove(&e);
            } else {
                self.uv_picked.insert(e);
            }
        }
    }

    /// Put moved points into the layout, carrying the paint with them, as one undo step.
    fn apply_uv_moves(&mut self, moved: &[(u32, glam::Vec2)], what: &str) {
        self.apply_uv_moves_as(moved, what, true);
    }

    /// As [`Self::apply_uv_moves`]; `by_hand` false when points may now meet others (a stitch),
    /// so the layout's points are worked out again.
    fn apply_uv_moves_as(&mut self, moved: &[(u32, glam::Vec2)], what: &str, by_hand: bool) {
        let picked = self.uv_pick_summary();
        let picked = if picked.starts_with('0') { String::new() } else { format!(" {picked}") };
        self.apply_uv_moves_said(moved, format!("{what}{picked}."), by_hand);
    }

    /// As [`Self::apply_uv_moves_as`], saying `said` in the toast and the history.
    fn apply_uv_moves_said(&mut self, moved: &[(u32, glam::Vec2)], said: String, by_hand: bool) {
        let (Some(topo), Some(mesh)) = (self.uv_topology(), self.mesh.as_deref().cloned()) else { return };
        let mut uvs: Vec<glam::Vec2> = mesh.vertices.iter().map(|v| glam::Vec2::from(v.uv)).collect();
        topo.write(&mut uvs, moved);
        let old_uv: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.uv).collect();
        let mut out = mesh;
        for (v, uv) in out.vertices.iter_mut().zip(&uvs) {
            v.uv = uv.to_array();
        }
        mesh::compute_tangents(&mut out.vertices, &out.indices);
        self.apply_layout(unwrap::Unwrapped { mesh: out, old_uv }, said, by_hand);
    }

    /// The triangles Relax, Unfold and Straighten strip work on: the picked islands, the picked
    /// faces, or the faces round the picked points and edges. `whole` widens it to their islands.
    fn uv_solve_triangles(&mut self, whole: bool) -> Vec<usize> {
        if self.uv_pick == uv_edit::Pick::Islands {
            return self.picked_triangles();
        }
        let (Some(topo), Some(mesh)) = (self.uv_topology(), self.mesh.as_deref().cloned()) else { return Vec::new() };
        let active = self.uv_active();
        let mut out: Vec<usize> = if self.uv_pick == uv_edit::Pick::Faces {
            self.uv_picked.iter().filter_map(|e| if let uv_edit::Element::Face(f) = e { Some(*f as usize) } else { None }).flat_map(|f| topo.face(f).collect::<Vec<_>>()).collect()
        } else {
            let points = topo.points(&mesh, &self.uv_picked);
            (0..mesh.triangle_count())
                .filter(|&t| active.get(t).copied().unwrap_or(false) && (0..3).any(|k| points.contains(&topo.point_of[mesh.indices[t * 3 + k] as usize])))
                .collect()
        };
        if whole && let Some(islands) = self.islands() {
            let which: std::collections::HashSet<u32> = out.iter().map(|&t| islands[t]).collect();
            out = (0..mesh.triangle_count()).filter(|&t| active.get(t).copied().unwrap_or(false) && which.contains(&islands[t])).collect();
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Relax, unfold or straighten what's picked, island by island, as one undo step that
    /// carries the paint along.
    fn uv_solve(&mut self, how: Solve) {
        let tris = self.uv_solve_triangles(how == Solve::Unfold);
        let (Some(topo), Some(mesh), Some(islands)) = (self.uv_topology(), self.mesh.as_deref().cloned(), self.islands()) else { return };
        if tris.is_empty() {
            return;
        }
        let started = std::time::Instant::now();
        let fallback = unwrap::density_of(&mesh, 0..mesh.triangle_count()).max(1e-6);
        let mut groups: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
        for &t in &tris {
            groups.entry(islands[t]).or_default().push(t);
        }
        // Points shared with faces outside what's being relaxed hold it to the rest.
        let inside: std::collections::HashSet<usize> = tris.iter().copied().collect();
        let mut held = vec![false; topo.point_count()];
        if how == Solve::Relax {
            for t in 0..mesh.triangle_count() {
                if !inside.contains(&t) {
                    for k in 0..3 {
                        held[topo.point_of[mesh.indices[t * 3 + k] as usize] as usize] = true;
                    }
                }
            }
        }
        let pinned = |p: u32| topo.vertices(p).iter().any(|v| self.uv_pins.contains(v));
        let moved = Vec::new();
        let mut straightened = 0;
        let mut work = Vec::new();
        for group in groups.values() {
            let region = uv_solve::Region::new(&mesh, &topo, group, fallback);
            if how == Solve::Strip {
                // The grid first, then whatever it couldn't reach relaxed in round it.
                let grid = uv_solve::straighten_strip(&mesh, &topo, group, region.scale);
                if grid.is_empty() {
                    continue;
                }
                straightened += 1;
                let at: std::collections::HashMap<u32, glam::Vec2> = grid.into_iter().collect();
                let start: Vec<glam::Vec2> = region.points.iter().zip(&region.uv).map(|(p, uv)| at.get(p).copied().unwrap_or(*uv)).collect();
                let keep: Vec<bool> = region.points.iter().map(|p| at.contains_key(p)).collect();
                work.push((region, keep, Some(start)));
                continue;
            }
            let keep: Vec<bool> = region.points.iter().map(|&p| (how == Solve::Relax && held[p as usize]) || pinned(p)).collect();
            work.push((region, keep, None));
        }
        if !work.is_empty() {
            if self.solve_job.is_some() {
                return;
            }
            let (send, result) = mpsc::channel();
            std::thread::spawn(move || {
                let mut moved = Vec::new();
                for (region, keep, start) in work {
                    let new = if how == Solve::Unfold {
                        region.unfold(&keep, 12)
                    } else {
                        let mut uv = start.unwrap_or_else(|| region.uv.clone());
                        if keep.iter().any(|k| !k) {
                            region.relax(&mut uv, &keep, 12);
                        }
                        uv
                    };
                    moved.extend(region.points.iter().zip(new.iter().zip(&region.uv)).filter(|(_, (n, o))| n.distance_squared(**o) > 0.0).map(|(&p, (n, _))| (p, *n)));
                }
                let _ = send.send(moved);
            });
            self.solve_job = Some(SolveJob { how, result, generation: self.mesh_generation, started, strips: straightened });
            return;
        }
        self.finish_solve(how, moved, straightened);
    }

    /// Put in what Relax or Unfold worked out, once it's ready.
    fn poll_solve(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.solve_job else { return };
        let moved = match job.result.try_recv() {
            Ok(moved) => moved,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        let job = self.solve_job.take().expect("checked");
        log::info!("{:?}: {:.0} ms", job.how, job.started.elapsed().as_secs_f64() * 1000.0);
        if job.generation != self.mesh_generation {
            return;
        }
        self.finish_solve(job.how, moved, job.strips);
    }

    fn finish_solve(&mut self, how: Solve, moved: Vec<(u32, glam::Vec2)>, straightened: usize) {
        if moved.is_empty() {
            self.toast = Some((
                match how {
                    Solve::Strip => "Straighten strip needs four-sided faces: pick a run of them, like a belt or a trim.".into(),
                    _ => "Nothing to move: every point there is pinned or held by the faces round it.".into(),
                },
                self.now,
            ));
            return;
        }
        let what = match how {
            Solve::Relax => "Relaxed",
            Solve::Unfold => "Unfolded",
            Solve::Strip => "Straightened",
        };
        let what = if how == Solve::Strip && straightened > 1 { format!("{what} {straightened} strips in") } else { what.to_owned() };
        self.apply_uv_moves(&moved, &what);
    }

    /// After the mesh changed: point pins hold while its vertices are numbered as before (those
    /// still there), and go when an unwrap numbers them afresh.
    fn keep_pins(&mut self, keeps_vertices: bool) {
        let n = self.mesh.as_ref().map_or(0, |m| m.vertices.len() as u32);
        if keeps_vertices {
            self.uv_pins.retain(|v| *v < n);
        } else {
            self.uv_pins.clear();
        }
    }

    fn uv_twins(&mut self) -> Option<Rc<std::collections::HashMap<usize, usize>>> {
        if let Some((generation, t)) = &self.uv_twins
            && *generation == self.mesh_generation
        {
            return Some(t.clone());
        }
        let topo = self.uv_topology()?;
        let t = Rc::new(uv_cut::twins(self.mesh.as_ref()?, &topo));
        self.uv_twins = Some((self.mesh_generation, t.clone()));
        Some(t)
    }

    fn model_neighbours(&mut self) -> Option<Rc<uv_cut::Neighbours>> {
        if let Some((generation, n)) = &self.model_neighbours
            && *generation == self.mesh_generation
        {
            return Some(n.clone());
        }
        let n = Rc::new(uv_cut::Neighbours::new(self.mesh.as_ref()?));
        self.model_neighbours = Some((self.mesh_generation, n.clone()));
        Some(n)
    }

    /// Paint faces into the pick (or `away`, out of it) where the pen is over the model: the
    /// face under it and those round it within half the brush size on screen, stopping at
    /// creases.
    fn paint_faces(&mut self, pos: Option<Pos2>, rect: Rect, away: bool) {
        let Some(pos) = pos else { return };
        let active = self.uv_active();
        let Some(hit) = self.pick(pos, rect).filter(|h| active.get(h.triangle).copied().unwrap_or(false)) else { return };
        let (Some(topo), Some(near), Some(mesh)) = (self.uv_topology(), self.model_neighbours(), self.mesh.as_ref()) else { return };
        let corner = |k: usize| Vec3::from(mesh.vertices[mesh.indices[hit.triangle * 3 + k] as usize].pos);
        let centre = corner(0) * hit.bary[0] + corner(1) * hit.bary[1] + corner(2) * hit.bary[2];
        let per_px = self.camera.world_per_point((centre - self.camera.eye()).length(), rect.height());
        let reach = self.uv_brush_size * 0.5 * per_px;
        // About 40 degrees: a box's edge stops it, a smooth curve doesn't.
        for t in near.region(mesh, hit.triangle, centre, reach, 0.766, &active) {
            let e = topo.face_of(t);
            if away {
                self.uv_picked.remove(&e);
            } else {
                self.uv_picked.insert(e);
            }
        }
    }

    /// The picked faces made an island of their own: cut out along their outline, joined across
    /// any seams inside them, and laid flat about where they were.
    fn uv_make_island(&mut self) {
        let (Some(topo), Some(mesh)) = (self.uv_topology(), self.mesh.as_deref().cloned()) else { return };
        let set: std::collections::HashSet<usize> =
            self.uv_picked.iter().filter_map(|e| if let uv_edit::Element::Face(f) = e { Some(*f as usize) } else { None }).flat_map(|f| topo.face(f).collect::<Vec<_>>()).collect();
        if set.is_empty() {
            return;
        }
        let mut tris: Vec<usize> = set.iter().copied().collect();
        tris.sort_unstable();
        // Seams round it, so Unwrap keeps it apart; none inside it, so it stays whole.
        let key = |t: usize, k: usize| mesh.vertices[mesh.indices[t * 3 + k] as usize].pos;
        let mut sides: std::collections::HashMap<unwrap::Edge, u32> = Default::default();
        for &t in &tris {
            for k in 0..3 {
                *sides.entry(unwrap::edge_key(key(t, k), key(t, (k + 1) % 3))).or_default() += 1;
            }
        }
        for (e, n) in sides {
            if n == 1 {
                self.seams.insert(e);
            } else {
                self.seams.remove(&e);
            }
        }
        let scale = unwrap::density_of(&mesh, tris.iter().copied()).max(1e-6);
        let (out, old_uv) = uv_cut::make_island(&mesh, &tris, scale);
        let n = tris.len();
        self.apply_layout(
            unwrap::Unwrapped { mesh: out, old_uv },
            format!("Made an island of {n} triangle{}, laid flat where they were and picked; Pack into space finds it room of its own.", if n == 1 { "" } else { "s" }),
            false,
        );
        // Picked as an island, ready to move or pack.
        self.set_uv_pick(uv_edit::Pick::Islands);
        if let Some(islands) = self.islands() {
            self.picked_islands = [islands[tris[0]]].into_iter().collect();
            self.picked_first = Some(islands[tris[0]]);
        }
    }

    /// Mark seams along the model's hard edges.
    fn seams_from_hard_edges(&mut self) {
        let Some(mesh) = self.mesh.as_ref() else { return };
        let (edges, shading) = unwrap::hard_edges(mesh, 60.0);
        let before = self.seams.len();
        self.seams.extend(edges);
        let n = self.seams.len() - before;
        let s = if n == 1 { "" } else { "s" };
        self.toast = Some((
            match (n, shading) {
                (0, _) => "No hard edges left to mark.".into(),
                (_, true) => format!("Marked {n} seam{s} where the shading breaks. Unwrap with Auto to cut there."),
                (_, false) => format!("The shading is smooth all over, so marked {n} seam{s} along edges sharper than 60°. Unwrap with Auto to cut there."),
            },
            self.now,
        ));
    }

    /// Stand-ins that carry a stroke in the flat view over each seam of material `set`: the
    /// faces across it, laid beside it as far as a tenth of the texture out. Made once per
    /// layout.
    fn seam_stand_ins(&mut self, set: usize) -> Option<SeamStandIns> {
        let size = self.sets.get(set)?.size;
        if let Some((generation, s, n, made)) = &self.seam_stand_ins
            && *generation == self.mesh_generation
            && *s == set
            && *n == size
        {
            return made.clone();
        }
        let topo = self.uv_topology()?;
        let mesh = self.mesh.as_ref()?;
        let mut active = vec![false; mesh.triangle_count()];
        for r in &self.renderer.mesh_draw(set)?.ranges {
            for t in (r.start / 3) as usize..(r.end / 3) as usize {
                active[t] = true;
            }
        }
        let corners = uv_cut::seam_ghosts(mesh, &topo, &active, 0.1);
        let made = (!corners.is_empty()).then(|| {
            let buffer = eframe::egui_wgpu::wgpu::util::DeviceExt::create_buffer_init(
                &self.rs.device,
                &eframe::egui_wgpu::wgpu::util::BufferInitDescriptor { label: Some("across seams"), contents: bytemuck::cast_slice(&corners), usage: eframe::egui_wgpu::wgpu::BufferUsages::VERTEX },
            );
            (Rc::new(buffer), corners.len() as u32, Rc::new(brush::TileBoxes::of_corners(size, &corners)))
        });
        self.seam_stand_ins = Some((self.mesh_generation, set, size, made.clone()));
        made
    }

    /// Where each tile of material `set`'s texture lies on the model (see
    /// [`brush::TileBoxes`]), made once per layout and size on a thread of its own: `None`
    /// until then, and strokes copy every tile they paint into.
    fn tile_boxes(&mut self, set: usize) -> Option<Rc<brush::TileBoxes>> {
        let size = self.sets.get(set)?.size;
        let generation = self.mesh_generation;
        self.tile_boxes.retain(|(g, ..)| *g == generation);
        if let Some((.., job)) = self.tile_boxes.iter_mut().find(|(_, s, n, _)| *s == set && *n == size) {
            if let TileBoxesJob::Making(rx) = job {
                *job = TileBoxesJob::Made(Rc::new(rx.try_recv().ok()?));
            }
            let TileBoxesJob::Made(b) = job else { return None };
            return Some(b.clone());
        }
        let mesh = self.mesh.clone()?;
        let ranges = self.renderer.mesh_draw(set)?.ranges;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(brush::TileBoxes::of_mesh(size, &mesh, &ranges));
        });
        self.tile_boxes.push((generation, set, size, TileBoxesJob::Making(rx)));
        None
    }

    /// The picked edges, as the layout points at their ends.
    fn picked_edge_points(&mut self) -> Vec<(u32, u32)> {
        let Some(topo) = self.uv_topology() else { return Vec::new() };
        self.uv_picked
            .iter()
            .filter_map(|e| if let uv_edit::Element::Edge(a, b) = e { Some((topo.point_of[*a as usize], topo.point_of[*b as usize])) } else { None })
            .collect()
    }

    /// Stitch the picked border edges: the island across each seam comes over and joins.
    fn uv_stitch(&mut self) {
        let edges = self.picked_edge_points();
        let (Some(topo), Some(mesh), Some(islands)) = (self.uv_topology(), self.mesh.as_deref().cloned(), self.islands()) else { return };
        let done = uv_cut::stitch(&mesh, &topo, &islands, &edges);
        if done.moved.is_empty() {
            self.toast = Some(("Stitch joins an island's edge to the one across its seam: pick an edge on an island's outline.".into(), self.now));
            return;
        }
        for (a, b) in &done.closed {
            self.seams.remove(&unwrap::edge_key(*a, *b));
        }
        self.uv_picked.clear();
        self.apply_uv_moves_as(&done.moved, "Stitched", false);
    }

    /// Cut the layout along the picked edges.
    fn uv_split(&mut self) {
        let edges = self.picked_edge_points();
        let size = self.texels_across();
        let (Some(topo), Some(mesh), Some(islands)) = (self.uv_topology(), self.mesh.as_deref().cloned(), self.islands()) else { return };
        let Some((out, old_uv)) = uv_cut::split(&mesh, &topo, &islands, &edges, 4.0 / size.max(1.0)) else {
            self.toast = Some(("Split cuts along edges inside an island: pick some that aren't on its outline.".into(), self.now));
            return;
        };
        for &(a, b) in &edges {
            let pos = |p: u32| mesh.vertices[topo.vertices(p)[0] as usize].pos;
            self.seams.insert(unwrap::edge_key(pos(a), pos(b)));
        }
        let n = edges.len();
        self.uv_picked.clear();
        self.apply_layout(unwrap::Unwrapped { mesh: out, old_uv }, format!("Split along {n} edge{}.", if n == 1 { "" } else { "s" }), false);
    }

    /// The islands Stack and Unstack look at: the picked ones when two or more are, otherwise
    /// every island in the material (so one picked island gathers everything its shape).
    fn stack_candidates(&mut self) -> std::collections::HashSet<u32> {
        if self.picked_islands.len() >= 2 {
            return self.picked_islands.iter().copied().collect();
        }
        let Some(islands) = self.islands() else { return Default::default() };
        let tris = self.material_triangles();
        tris.into_iter().map(|t| islands[t]).collect()
    }

    /// The stacks as they stand, by triangles: each first island's and its stacked copies'.
    fn stacks(&mut self) -> Vec<(Vec<usize>, Vec<Vec<usize>>)> {
        let (Some(islands), Some(mesh)) = (self.islands(), self.mesh.as_deref().cloned()) else { return Vec::new() };
        let all: std::collections::HashSet<u32> = islands.iter().copied().collect();
        let tris_of = |i: u32| (0..islands.len()).filter(|&t| islands[t] == i).collect::<Vec<_>>();
        uv_stack::alike(&mesh, &islands, &all, None)
            .into_iter()
            .filter_map(|g| {
                let members: Vec<Vec<usize>> = g[1..].iter().filter(|m| uv_stack::stacked(&mesh, m)).map(|m| tris_of(m.island)).collect();
                (!members.is_empty()).then(|| (tris_of(g[0].island), members))
            })
            .collect()
    }

    /// Lay islands the same shape as each other on top of one another, sharing texels and the
    /// first one's paint.
    fn stack_islands(&mut self) {
        let which = self.stack_candidates();
        let lead = self.picked_first.filter(|f| self.picked_islands.contains(f));
        let (Some(islands), Some(mesh)) = (self.islands(), self.mesh.as_deref().cloned()) else { return };
        let groups = uv_stack::alike(&mesh, &islands, &which, lead);
        let (out, old_uv, n) = uv_stack::stack(&mesh, &groups);
        if n == 0 {
            self.toast = Some((
                if groups.is_empty() { "No islands here are the same shape as each other.".into() } else { "They're stacked already.".into() },
                self.now,
            ));
            return;
        }
        let stacks = groups.len();
        self.apply_layout(
            unwrap::Unwrapped { mesh: out, old_uv },
            format!("Stacked {n} island{} on {stacks} other{}: they share texels and paint now. Repack keeps them stacked; Unstack spreads them out.", if n == 1 { "" } else { "s" }, if stacks == 1 { "" } else { "s" }),
            false,
        );
    }

    /// Spread stacked islands out again, each copy into space of its own with the paint it
    /// had.
    fn unstack_islands(&mut self) {
        let which = self.stack_candidates();
        let (Some(islands), Some(mesh)) = (self.islands(), self.mesh.as_deref().cloned()) else { return };
        let copies: std::collections::HashSet<u32> =
            uv_stack::alike(&mesh, &islands, &which, None).iter().flat_map(|g| g[1..].iter().filter(|m| uv_stack::stacked(&mesh, m)).map(|m| m.island)).collect();
        if copies.is_empty() {
            self.toast = Some(("Nothing here is stacked.".into(), self.now));
            return;
        }
        // Everything repacked, these copies set free, other stacks kept.
        self.unstacking = (0..islands.len()).filter(|&t| copies.contains(&islands[t])).collect();
        self.start_unwrap_pinned(unwrap::Mode::Repack, self.pinned.clone(), false);
    }

    /// Pin the picked points, or unpin them if they all are.
    fn pin_uv_points(&mut self) {
        let (Some(topo), Some(mesh)) = (self.uv_topology(), self.mesh.as_deref().cloned()) else { return };
        let points = topo.points(&mesh, &self.uv_picked);
        if points.is_empty() {
            return;
        }
        let all = points.iter().all(|&p| topo.vertices(p).iter().any(|v| self.uv_pins.contains(v)));
        for &p in &points {
            for v in topo.vertices(p) {
                if all {
                    self.uv_pins.remove(v);
                } else {
                    self.uv_pins.insert(*v);
                }
            }
        }
        let n = points.len();
        let s = if n == 1 { "" } else { "s" };
        self.toast = Some((
            if all { format!("Unpinned {n} point{s}: Relax and Unfold can move them again.") } else { format!("Pinned {n} point{s}: Relax and Unfold leave them where they are.") },
            self.now,
        ));
    }

    /// What's picked, in words: "3 islands", "1 point".
    fn uv_pick_summary(&self) -> String {
        let (n, one, many) = match self.uv_pick {
            uv_edit::Pick::Islands => (self.picked_islands.len(), "island", "islands"),
            uv_edit::Pick::Points => (self.uv_picked.len(), "point", "points"),
            uv_edit::Pick::Edges => (self.uv_picked.len(), "edge", "edges"),
            uv_edit::Pick::Faces => (self.uv_picked.len(), "face", "faces"),
        };
        format!("{n} {}", if n == 1 { one } else { many })
    }

    fn uv_anything_picked(&self) -> bool {
        if self.uv_pick == uv_edit::Pick::Islands { !self.picked_islands.is_empty() } else { !self.uv_picked.is_empty() }
    }

    /// Turn and scale what's picked by the amounts typed in the panel: islands each about their
    /// own middle, points, edges and faces about the middle of them all.
    fn uv_turn_scale(&mut self, turn: f32, scale: f32) {
        if self.uv_pick == uv_edit::Pick::Islands {
            self.island_op(IslandOp::TurnScale(turn, scale));
            return;
        }
        let what = if scale == 1.0 { "Turned" } else if turn == 0.0 { "Scaled" } else { "Turned and scaled" };
        let Some((lo, hi, _)) = self.uv_bounds() else { return };
        let xf = uv_edit::Xform { pivot: (lo + hi) * 0.5, turn, scale: glam::Vec2::splat(scale), ..Default::default() };
        let size = self.texels_across();
        let w = self.uv_weights();
        let (Some(topo), Some(mesh)) = (self.uv_topology(), self.mesh.as_ref()) else { return };
        let moved = topo.moved(mesh, &w, &xf, self.uv_snap.then_some(size));
        self.apply_uv_moves(&moved, what);
    }

    /// Pick islands, points, edges or faces from now on. What was picked of the other kind is
    /// let go.
    fn set_uv_pick(&mut self, pick: uv_edit::Pick) {
        if pick != self.uv_pick {
            self.uv_pick = pick;
            self.uv_picked.clear();
            self.uv_hover = None;
            self.hover_island = None;
            self.island_hover_at = None;
            self.uv_drag = None;
            self.uv_box = None;
        }
    }

    /// Move the picked islands' UVs through `f` (given each island's triangles, so it can work
    /// per island) and carry the paint with them.
    fn reshape_islands(&mut self, what: &str, tail: &str, f: impl Fn(&[usize], &Mesh, &mut [glam::Vec2])) {
        let tris = self.picked_triangles();
        let (Some(mesh), Some(islands)) = (self.mesh.as_deref().cloned(), self.islands()) else { return };
        if tris.is_empty() {
            return;
        }
        let mut uvs: Vec<glam::Vec2> = mesh.vertices.iter().map(|v| glam::Vec2::from(v.uv)).collect();
        let mut by_island: std::collections::HashMap<u32, Vec<usize>> = std::collections::HashMap::new();
        for &t in &tris {
            by_island.entry(islands[t]).or_default().push(t);
        }
        for group in by_island.values() {
            f(group, &mesh, &mut uvs);
        }
        let old_uv: Vec<[f32; 2]> = mesh.vertices.iter().map(|v| v.uv).collect();
        let mut out = mesh.clone();
        for (v, uv) in out.vertices.iter_mut().zip(&uvs) {
            v.uv = uv.to_array();
        }
        mesh::compute_tangents(&mut out.vertices, &out.indices);
        let n = by_island.len();
        self.apply_layout(unwrap::Unwrapped { mesh: out, old_uv }, format!("{what} {n} island{}{tail}.", if n == 1 { "" } else { "s" }), true);
    }

    /// The part of the UV panel that turns and scales what's picked by typed amounts, with
    /// snapping, soft pick, and how to work the layout by hand.
    fn uv_shape_section(&mut self, ui: &mut egui::Ui) {
        use uv_edit::Pick;
        let any = self.uv_anything_picked();
        let mut turn = false;
        let mut scale = false;
        ui.add_space(6.0);
        ui.add_enabled_ui(any, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if widgets::button(ui, "Turn", false, 30.0).on_hover_text("Turn what's picked by the angle beside it, clockwise; a minus turns it the other way").clicked() {
                    turn = true;
                }
                ui.add(egui::DragValue::new(&mut self.uv_turn_by).range(-360.0..=360.0).speed(1.0).suffix("°").max_decimals(1));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::DragValue::new(&mut self.uv_scale_by).range(1.0..=1000.0).speed(1.0).suffix("%").max_decimals(1));
                    if widgets::button(ui, "Scale", false, 30.0).on_hover_text("Scale what's picked to the size beside it: 50% is half as big, 200% twice").clicked() {
                        scale = true;
                    }
                });
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            widgets::chip(ui, "Snap to texels", &mut self.uv_snap).on_hover_text(if self.uv_pick == Pick::Islands {
                "Moved islands land with their corner on a texel corner, so pixel art and trims stay crisp"
            } else {
                "Moved points land on texel corners, so edges line up with the pixels for crisp pixel art and trims"
            });
            if self.uv_pick != Pick::Islands {
                widgets::chip(ui, "Soft", &mut self.uv_soft).on_hover_text("The points round what's picked, in the same island, follow part of the way, less the further off they are");
                if self.uv_soft {
                    let mut pct = self.uv_soft_reach * 100.0;
                    if ui.add(egui::DragValue::new(&mut pct).range(1.0..=50.0).speed(0.2).suffix("%").max_decimals(1)).on_hover_text("How far soft pick reaches, as a share of the texture's width").changed() {
                        self.uv_soft_reach = pct / 100.0;
                    }
                }
            }
        });
        ui.add_space(4.0);
        let mut solve = None;
        let mut pin = false;
        let mut cut = None;
        let mut make_island = false;
        ui.add_enabled_ui(any, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                if widgets::button(ui, "Relax", false, 30.0).on_hover_text(commands::get(Cmd::UvRelax).about).clicked() {
                    solve = Some(Solve::Relax);
                }
                if widgets::button(ui, "Unfold", false, 30.0).on_hover_text(commands::get(Cmd::UvUnfold).about).clicked() {
                    solve = Some(Solve::Unfold);
                }
                if widgets::button(ui, "Straighten strip", false, 30.0).on_hover_text(commands::get(Cmd::UvStraightenStrip).about).clicked() {
                    solve = Some(Solve::Strip);
                }
                if self.uv_pick == Pick::Faces && widgets::button(ui, "Make island", false, 30.0).on_hover_text(commands::get(Cmd::UvMakeIsland).about).clicked() {
                    make_island = true;
                }
                if self.uv_pick == Pick::Edges {
                    if widgets::button(ui, "Stitch", false, 30.0).on_hover_text(commands::get(Cmd::UvStitch).about).clicked() {
                        cut = Some(true);
                    }
                    if widgets::button(ui, "Split", false, 30.0).on_hover_text(commands::get(Cmd::UvSplit).about).clicked() {
                        cut = Some(false);
                    }
                }
                if self.uv_pick != Pick::Islands {
                    let all = self.uv_topology().zip(self.mesh.as_deref().cloned()).is_some_and(|(t, m)| {
                        let pts = t.points(&m, &self.uv_picked);
                        !pts.is_empty() && pts.iter().all(|&p| t.vertices(p).iter().any(|v| self.uv_pins.contains(v)))
                    });
                    if widgets::button(ui, if all { "Unpin" } else { "Pin" }, false, 30.0).on_hover_text(commands::get(Cmd::UvPinPoints).about).clicked() {
                        pin = true;
                    }
                }
            });
        });
        if let Some(how) = solve {
            self.uv_solve(how);
        }
        if pin {
            self.pin_uv_points();
        }
        if make_island {
            self.uv_make_island();
        }
        match cut {
            Some(true) => self.uv_stitch(),
            Some(false) => self.uv_split(),
            None => {}
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(egui::RichText::new("Brush").color(pal().text_2)).on_hover_text("Work the layout with the pen instead of picking: drag over it and the points under the brush move, harder the more you press");
            for (b, label, i) in [(uv_edit::UvBrush::Grab, "Grab", 0u8), (uv_edit::UvBrush::Relax, "Relax", 1), (uv_edit::UvBrush::Pinch, "Pinch", 2)] {
                let mut on = self.uv_brush == Some(b);
                if widgets::chip(ui, label, &mut on).on_hover_text(commands::get(Cmd::UvBrush(i)).about).clicked() {
                    self.uv_brush = on.then_some(b);
                }
            }
        });
        if self.uv_brush.is_some() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(egui::RichText::new("Size").color(pal().text_3));
                ui.add(egui::DragValue::new(&mut self.uv_brush_size).range(8.0..=400.0).speed(1.0).suffix(" px").max_decimals(0)).on_hover_text("How wide the brush is on screen, so it covers the same part of what you see at any zoom");
                ui.label(egui::RichText::new("Strength").color(pal().text_3));
                let mut pct = self.uv_brush_strength * 100.0;
                if ui.add(egui::DragValue::new(&mut pct).range(1.0..=100.0).speed(0.5).suffix("%").max_decimals(0)).on_hover_text("How hard Relax and Pinch work each moment the pen is down").changed() {
                    self.uv_brush_strength = pct / 100.0;
                }
            });
        }
        let k = self.uv_pick;
        let what = match k {
            Pick::Islands => "an island",
            Pick::Points => "a point",
            Pick::Edges => "an edge",
            Pick::Faces => "a face",
        };
        let pinned = match k {
            Pick::Islands => " Pinned islands, dashed blue, stay put when you Unwrap or Repack.",
            Pick::Faces => " On the model, drag to paint faces in (Ctrl takes them out; it stops at creases), then Make island lays them out on their own. Pinned points, blue squares, stay put when you Relax or Unfold.",
            _ => " Pinned points, blue squares, stay put when you Relax or Unfold.",
        };
        if let Some(b) = self.uv_brush {
            let does = match b {
                uv_edit::UvBrush::Grab => "drags the points under it along",
                uv_edit::UvBrush::Relax => "evens out the points it passes over",
                uv_edit::UvBrush::Pinch => "draws the points it passes over in toward the pen",
            };
            hint(ui, &format!("Drag over the texture view: the brush {does}, more in the middle and the harder you press. Pinned points stay put. Tap the brush again to go back to picking."));
        } else {
            hint(
                ui,
                &format!(
                    "Tap {what} on the model or in the texture view to pick it (Shift picks more, Ctrl takes away), or drag a box round several in the texture view. Drag them to move them; the box's corners and sides scale them and its knob turns them (Shift: stretch freely, or turn in steps of 15°).{pinned}"
                ),
            );
        }
        if turn || scale {
            let t = if turn { self.uv_turn_by.to_radians() } else { 0.0 };
            let s = if scale { self.uv_scale_by / 100.0 } else { 1.0 };
            self.uv_turn_scale(t, s);
        }
    }

    fn island_op(&mut self, op: IslandOp) {
        // Each island's corners, and the middle of their box.
        fn corners(group: &[usize], mesh: &Mesh) -> Vec<usize> {
            let mut v: Vec<usize> = group.iter().flat_map(|t| (0..3).map(move |c| mesh.indices[t * 3 + c] as usize)).collect();
            v.sort_unstable();
            v.dedup();
            v
        }
        fn middle(vs: &[usize], uvs: &[glam::Vec2]) -> glam::Vec2 {
            let (lo, hi) = vs.iter().fold((glam::Vec2::splat(f32::MAX), glam::Vec2::splat(f32::MIN)), |(lo, hi), &v| (lo.min(uvs[v]), hi.max(uvs[v])));
            (lo + hi) * 0.5
        }
        match op {
            IslandOp::TurnScale(turn, k) => {
                let what = if k == 1.0 { "Turned" } else if turn == 0.0 { "Scaled" } else { "Turned and scaled" };
                let r = glam::Vec2::from_angle(turn);
                self.reshape_islands(what, "", move |group, mesh, uvs| {
                    let vs = corners(group, mesh);
                    let c = middle(&vs, uvs);
                    for v in vs {
                        uvs[v] = c + r.rotate((uvs[v] - c) * k);
                    }
                });
            }
            IslandOp::Turn => self.reshape_islands("Turned", "", |group, mesh, uvs| {
                let vs = corners(group, mesh);
                let c = middle(&vs, uvs);
                for v in vs {
                    let q = uvs[v] - c;
                    uvs[v] = c + glam::Vec2::new(-q.y, q.x);
                }
            }),
            IslandOp::Flip => self.reshape_islands("Flipped", "", |group, mesh, uvs| {
                let vs = corners(group, mesh);
                let c = middle(&vs, uvs);
                for v in vs {
                    uvs[v].x = 2.0 * c.x - uvs[v].x;
                }
            }),
            IslandOp::Straighten => self.reshape_islands("Straightened", "", |group, mesh, uvs| {
                let vs = corners(group, mesh);
                let pts: Vec<glam::Vec2> = vs.iter().map(|&v| uvs[v]).collect();
                let turn = glam::Vec2::from_angle(-unwrap::straighten_angle(&pts));
                let c = middle(&vs, uvs);
                for v in vs {
                    uvs[v] = c + turn.rotate(uvs[v] - c);
                }
            }),
            IslandOp::Density(target) => {
                let px = target * self.sets.get(self.active_set).map_or_else(texset::size, |s| s.size) as f32;
                let tail = format!(" to {} px/m. Repack fits them back together without overlaps", px.round());
                self.reshape_islands("Scaled", &tail, |group, mesh, uvs| {
                    let d = unwrap::density_of(mesh, group.iter().copied());
                    if d <= 0.0 {
                        return;
                    }
                    let k = target / d;
                    let vs = corners(group, mesh);
                    let c = middle(&vs, uvs);
                    for v in vs {
                        uvs[v] = c + (uvs[v] - c) * k;
                    }
                });
            }
            IslandOp::Pin => {
                let tris = self.picked_triangles();
                let all = tris.iter().all(|t| self.pinned.contains(t));
                for t in tris {
                    if all {
                        self.pinned.remove(&t);
                    } else {
                        self.pinned.insert(t);
                    }
                }
                self.toast = Some((
                    if all { "Unpinned: Unwrap and Repack can move them again.".into() } else { "Pinned: Unwrap and Repack leave them where they are and fit the rest round them.".into() },
                    self.now,
                ));
            }
        }
    }

    /// The model's triangles in a tree for quick ray tests, made once per model.
    fn model_bvh(&mut self) -> Option<Rc<highpoly::Bvh>> {
        if let Some((generation, b)) = &self.model_bvh
            && *generation == self.mesh_generation
        {
            return Some(b.clone());
        }
        let b = Rc::new(highpoly::Bvh::build(self.mesh.as_ref()?));
        self.model_bvh = Some((self.mesh_generation, b.clone()));
        Some(b)
    }

    /// The model's edges as a graph, made once per model.
    fn edge_graph(&mut self) -> Option<Rc<unwrap::EdgeGraph>> {
        if let Some((generation, g)) = &self.edge_graph
            && *generation == self.mesh_generation
        {
            return Some(g.clone());
        }
        let g = Rc::new(unwrap::EdgeGraph::new(self.mesh.as_ref()?));
        self.edge_graph = Some((self.mesh_generation, g.clone()));
        Some(g)
    }

    /// While drawing a seam from `from` to `to`: the edge under `to` that runs most nearly the
    /// same way, if it's close.
    fn edge_along(&self, from: Pos2, to: Pos2, rect: Rect, after: Option<unwrap::Edge>) -> Option<unwrap::Edge> {
        let hit = self.pick(to, rect)?;
        let mesh = self.mesh.as_ref()?;
        let screen = self.to_screen(rect);
        let dir = (to - from).normalized();
        let v = [0, 1, 2].map(|c| mesh.vertices[mesh.indices[hit.triangle * 3 + c] as usize].pos);
        (0..3)
            .filter_map(|c| {
                let (a, b) = (v[c], v[(c + 1) % 3]);
                let (sa, sb) = (screen(Vec3::from(a))?, screen(Vec3::from(b))?);
                let ab = sb - sa;
                let t = ((to - sa).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                let d = (sa + ab * t - to).length();
                let along = ab.normalized().dot(dir).abs();
                let e = unwrap::edge_key(a, b);
                // Edges joining on to the last one marked keep the seam in one line.
                let joins = after.is_some_and(|l| l.0 == e.0 || l.0 == e.1 || l.1 == e.0 || l.1 == e.1);
                (d < 18.0 && along > 0.75).then_some((d - along * 30.0 - if joins { 20.0 } else { 0.0 }, e))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, e)| e)
    }

    /// The edge of the triangle under `pos` nearest it on screen, if within a short reach.
    fn edge_near(&self, pos: Pos2, rect: Rect) -> Option<unwrap::Edge> {
        self.edge_near_where(pos, rect, |_| true)
    }

    /// [`Self::edge_near`], of the edges `keep` allows.
    fn edge_near_where(&self, pos: Pos2, rect: Rect, keep: impl Fn(&unwrap::Edge) -> bool) -> Option<unwrap::Edge> {
        let hit = self.pick(pos, rect)?;
        let mesh = self.mesh.as_ref()?;
        let screen = self.to_screen(rect);
        let v = [0, 1, 2].map(|c| mesh.vertices[mesh.indices[hit.triangle * 3 + c] as usize].pos);
        (0..3)
            .filter_map(|c| {
                let (a, b) = (v[c], v[(c + 1) % 3]);
                let (sa, sb) = (screen(Vec3::from(a))?, screen(Vec3::from(b))?);
                let ab = sb - sa;
                let t = ((pos - sa).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                Some(((sa + ab * t - pos).length(), unwrap::edge_key(a, b)))
            })
            .filter(|(d, e)| *d < 24.0 && keep(e))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, e)| e)
    }

    /// The active material's UV stretch as a map, worked out once per layout.
    fn stretch_overlay(&mut self) -> Option<Rc<Mask>> {
        let key = (self.mesh_generation, self.active_set);
        if let Some((k, m)) = &self.stretch_map
            && *k == key
        {
            return Some(m.clone());
        }
        let mesh = self.mesh.as_ref()?;
        let draw = self.renderer.mesh_draw(self.active_set)?;
        let size = self.sets.get(self.active_set)?.size;
        let rgba = unwrap::stretch_map(mesh, &draw.ranges, size);
        let m = Rc::new(Mask::upload(&self.rs.device, &self.rs.queue, size, &rgba));
        self.stretch_map = Some((key, m.clone()));
        Some(m)
    }

    /// How the model is lit this frame.
    fn lighting(&mut self) -> Lighting {
        if self.floor.2 != self.mesh_generation
            && let Some(m) = &self.mesh
        {
            let (lo, hi) = m.bounds();
            let size = hi - lo;
            let centre = Vec3::new((lo.x + hi.x) * 0.5, lo.y - size.y.max(1e-3) * 0.002, (lo.z + hi.z) * 0.5);
            self.floor = (centre, size.x.max(size.z) * 1.1 + size.length() * 0.05, self.mesh_generation);
        }
        Lighting {
            preset: self.light_preset,
            yaw: self.light_yaw,
            exposure: self.exposure,
            tonemap: self.export_opts.tonemap,
            env: self.env_on && self.renderer.has_environment(),
            blur: self.env_blur,
            background: self.env_background,
            shadow: self.shadow,
            floor: (self.floor.0, self.floor.1),
        }
    }

    /// Light the model with an HDR (or EXR) panorama.
    /// Start decoding an HDR panorama on a worker; [`Self::poll_environment`] lights the
    /// model with it (or just keeps it, if `use_it` is false) once it's read.
    fn load_environment(&mut self, path: &Path, use_it: bool) {
        let (tx, rx) = mpsc::channel();
        let owned = path.to_owned();
        let spawned = std::thread::Builder::new().name("environment".into()).spawn(move || {
            let loaded = image::open(&owned).map(|img| {
                let img = img.to_rgba32f();
                // Wider than 2048 adds nothing a viewport can show, and costs memory and time.
                if img.width() > 2048 {
                    let h = (2048 * img.height() / img.width()).max(1);
                    image::imageops::resize(&img, 2048, h, image::imageops::FilterType::Triangle)
                } else {
                    img
                }
            });
            let _ = tx.send(loaded.map_err(|e| e.to_string()));
        });
        if spawned.is_ok() {
            self.env_loading = Some((path.to_owned(), use_it, rx));
        }
    }

    fn poll_environment(&mut self) {
        let Some((path, use_it, rx)) = &self.env_loading else { return };
        let loaded = match rx.try_recv() {
            Ok(loaded) => loaded,
            Err(mpsc::TryRecvError::Empty) => {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("it stopped part way".into()),
        };
        let (path, use_it) = (path.clone(), *use_it);
        self.env_loading = None;
        match loaded {
            Ok(img) => {
                self.renderer.set_environment(&self.rs, Some((img.width(), img.height(), img.as_raw())));
                self.env_path = Some(path);
                self.env_on = use_it;
            }
            Err(e) => {
                self.toast = Some((format!("Couldn't use {} as an environment: {e}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()), self.now));
            }
        }
    }

    fn open_environment(&mut self) {
        let start = self.env_path.as_ref().and_then(|p| p.parent().map(Path::to_owned));
        let mut dialog = self.dialog().set_title("Light the model with which environment?").add_filter("HDR panorama", &["hdr", "exr"]);
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        // Captures preset the file, since the dialog would open on the real desktop.
        let path = std::env::var_os("UMBER_ENV_FILE").map(PathBuf::from).or_else(|| dialog.pick_file());
        if let Some(path) = path {
            self.load_environment(&path, true);
        }
    }

    /// The view as painted, unlit, for clone and smudge.
    fn source_view(&mut self, rect: Rect) -> eframe::egui_wgpu::wgpu::TextureView {
        let ppp = self.view.1;
        let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        let aspect = rect.width() / rect.height().max(1.0);
        let params = FrameParams {
            view: self.camera.view(),
            proj: self.camera.projection(aspect),
            eye: self.camera.eye(),
            light: self.lighting(),
            view_mode: ViewMode::Colour,
            flat: self.flat_params(rect),
            tiles: self.flat_tiles(),
            overlay: Overlay::Off,
            relief: 0.0,
            occlusion: false,
            wireframe: 0.0,
        };
        for set in &mut self.sets {
            self.compositor.update(&self.rs.device, &self.rs.queue, set);
        }
        self.renderer.render_source(&self.rs, size, &params)
    }

    /// The length of the model's bounding box diagonal, 1 with no model.
    fn model_size(&self) -> f32 {
        self.mesh.as_ref().map_or(1.0, |m| {
            let (lo, hi) = m.bounds();
            (hi - lo).length()
        })
    }

    /// How the brush texture is laid on, when the brush paints with one.
    /// The live material `paint` lays on a paint layer (see crate::live): its id there, the
    /// layer given one if it hasn't, or 0 for plain colour or a texture the view can't draw live.
    fn live_id(&self, pixels: &texset::PaintPixels, paint: &brush::Paint) -> u32 {
        let laying = matches!(paint.mode, brush::Mode::Paint | brush::Mode::Fill) && !paint.decal && paint.source.is_none() && paint.blur.is_none() && paint.gradient.is_none();
        let (Some(t), Some((source, ..)), true) = (paint.texture, &self.brush_texture, laying) else { return 0 };
        let st = crate::live::Stroked { source: source.clone(), texture: self.brush_engine.texture(), paint: t, height: paint.material[2] };
        if st.gpu().is_none() {
            return 0;
        }
        pixels.ensure_live(&self.rs.device).id_of(st)
    }

    fn texture_paint(&self) -> Option<brush::TexturePaint> {
        let b = &self.brush;
        let loaded = self.brush_texture.as_ref().is_some_and(|(s, _, _)| Some(s) == b.texture.as_ref());
        if !b.use_texture || !loaded {
            return None;
        }
        let size = self.mesh.as_ref().map_or(1.0, |m| {
            let (lo, hi) = m.bounds();
            (hi - lo).length()
        });
        Some(brush::TexturePaint {
            projection: b.projection,
            tile: b.projection.tile(size, self.ctx.pixels_per_point()) * b.texture_scale,
            rotation: b.texture_turn.to_radians(),
            // From the view, the picture is placed by its middle (see crate::stencil).
            offset: if b.projection == Projection::View { self.stencil().offset() } else { [0.0; 2] },
            break_up: b.texture_break_up,
        })
    }

    /// A starter material's maps: its graph drawn on the GPU at 2048, the same as any graph;
    /// drawn the old way on the CPU if the GPU can't.
    fn starter_pixels(&self, st: materials::Starter) -> brush_texture::Pixels {
        if self.starters_on_gpu()
            && let Some(px) = self.graph_gpu.borrow_mut().render(&self.rs.device, &self.rs.queue, &crate::starters::aged(st), 2048)
        {
            return px;
        }
        materials::pixels(st)
    }

    /// A source drawn and loaded onto the GPU to paint with. Starters and graphs are drawn there
    /// and stay there, mips and all; everything else is drawn on the CPU and uploaded.
    fn texture_gpu(&self, source: &Source) -> anyhow::Result<brush_texture::GpuTexture> {
        match self.graph_on_gpu(source) {
            Some((gpu, _)) => Ok(gpu),
            None => Ok(brush_texture::GpuTexture::upload(&self.rs.device, &self.rs.queue, &self.texture_pixels(source)?)),
        }
    }

    /// [`Self::texture_gpu`] with what picking it needs: what it brought, and a small copy of its
    /// colour (only that much is read back from the GPU).
    fn texture_chosen(&self, source: &Source) -> anyhow::Result<brush_texture::Chosen> {
        let Some((gpu, colour)) = self.graph_on_gpu(source) else {
            return Ok(brush_texture::Chosen::upload(&self.rs.device, &self.rs.queue, &self.texture_pixels(source)?));
        };
        let level = colour.mip_level_count().saturating_sub(8);
        let n = (colour.width() >> level).max(1);
        let rgba = texset::read_levels(&self.rs.device, &self.rs.queue, &[&colour], level, 4).pop().expect("one");
        let found = match source {
            Source::Graph(g) => g.found(),
            Source::Material(m) => crate::starters::aged(*m).found(),
            _ => unreachable!("only graphs and starters are drawn on the GPU"),
        };
        Ok(brush_texture::Chosen { gpu, found, small: crate::mesh::Image { width: n, height: n, rgba } })
    }

    /// A starter or a graph drawn at 2048 on the GPU and left there, with its colour texture;
    /// `None` for anything else, or one the GPU can't draw.
    fn graph_on_gpu(&self, source: &Source) -> Option<(brush_texture::GpuTexture, eframe::egui_wgpu::wgpu::Texture)> {
        if !self.starters_on_gpu() {
            return None;
        }
        let aged;
        let g = match source {
            Source::Material(m) => {
                aged = crate::starters::aged(*m);
                &aged
            }
            Source::Graph(g) => g,
            _ => return None,
        };
        self.graph_gpu.borrow_mut().render_texture(&self.rs.device, &self.rs.queue, g, 2048)
    }

    /// Whether starters are drawn from their graphs on the GPU (`UMBER_GRAPH_CPU=1` says no).
    fn starters_on_gpu(&self) -> bool {
        std::env::var_os("UMBER_GRAPH_CPU").is_none()
    }

    /// The pixels of a brush texture source.
    fn texture_pixels(&self, source: &Source) -> anyhow::Result<brush_texture::Pixels> {
        match source {
            Source::Pattern(p) => Ok(brush_texture::pattern(*p)),
            Source::Material(m) => Ok(self.starter_pixels(*m)),
            Source::Generated(g) => Ok(generators::pixels(g)),
            // Drawn on the GPU at 2048, sharp up close; on the CPU at 512 if it can't be.
            // UMBER_GRAPH_CPU=1 draws on the CPU, to compare.
            Source::Graph(g) => Ok(if std::env::var_os("UMBER_GRAPH_CPU").is_some() { None } else { self.graph_gpu.borrow_mut().render(&self.rs.device, &self.rs.queue, g, 2048) }.unwrap_or_else(|| g.render(512))),
            Source::Model(i) => {
                let img = self.mesh.as_ref().and_then(|m| m.materials.get(*i)).and_then(|m| m.base_color_texture.clone());
                img.map(|i| brush_texture::Pixels::from_image((*i).clone())).ok_or_else(|| anyhow::anyhow!("the model has no texture there"))
            }
            Source::File(path) => brush_texture::load_file(path),
        }
    }

    /// A source's maps for its ball on the shelf, which is drawn from them at 256: a library
    /// material's graph at 512, not the 2048 it's painted with, since drawing and reading back
    /// 2048 held each frame a ball was drawn in up for 20 to 60 ms.
    fn ball_pixels(&self, source: &Source) -> Option<brush_texture::Pixels> {
        match source {
            Source::Graph(g) => {
                let size = std::env::var("UMBER_BALL_GRAPH_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(BALL_GRAPH_SIZE);
                Some(self.graph_gpu.borrow_mut().render(&self.rs.device, &self.rs.queue, g, size).unwrap_or_else(|| g.render(size.min(512))))
            }
            _ => self.ready_pixels(source),
        }
    }

    /// Paint with `source`, picked from the popover or the shelf: a different one starts
    /// unturned at its own scale, so a turn and scale set for the last (denim at -65°, a
    /// quarter size) don't carry over and lay watermelon's stripes slanted and tiny.
    ///
    /// One that was painted with before comes back with the settings it had (its scale, turn,
    /// height, glow and the rest); the brush's size and opacity stay as they are.
    fn pick_texture(&mut self, source: Source) {
        if self.brush.texture.as_ref() != Some(&source) {
            // The one being left keeps what it was set to.
            self.sync_look();
            let kept = self.look_key_for(&source).and_then(|key| {
                let at = self.looks.iter().position(|(k, _)| *k == key)?;
                // Used now, so the ones used longest ago are the ones to go.
                let entry = self.looks.remove(at);
                self.looks.insert(0, entry.clone());
                Some(entry.1)
            });
            match kept {
                Some(look) => {
                    self.brush.texture_turn = look.turn;
                    self.brush.texture_scale = look.scale;
                    self.brush.texture_break_up = look.break_up;
                    self.pending_look = Some(look);
                }
                None => {
                    self.brush.texture_turn = 0.0;
                    self.brush.texture_scale = 1.0;
                    self.brush.texture_break_up = match &source {
                        Source::Material(m) => !crate::starters::aged(*m).regular(),
                        Source::Graph(g) => !g.regular(),
                        _ => false,
                    };
                }
            }
        }
        self.choose_texture(source.clone());
        // On the shelf's recent row from now, if it's one the shelf has.
        if self.brush.texture.as_ref() == Some(&source)
            && let Some(key) = self.look_key.clone().filter(|k| !k.starts_with("file:"))
        {
            self.tips.remember_material(&key, RECENT_KEPT);
        }
    }

    /// Paint with `source` from now on.
    fn choose_texture(&mut self, source: Source) {
        let px = self.texture_chosen(&source);
        self.choose_texture_pixels(source, px);
    }

    /// [`Self::choose_texture`] with it already drawn.
    fn choose_texture_pixels(&mut self, source: Source, px: anyhow::Result<brush_texture::Chosen>) {
        let kept = self.pending_look.take();
        match px {
            Ok(px) => {
                // Say what a texture set brought, when it's newly picked, and switch on the
                // channels its maps paint; or, for one painted with before, bring its own
                // settings back instead.
                if let Some(look) = kept.filter(|_| self.brush.texture.as_ref() != Some(&source)) {
                    look.apply(&mut self.brush);
                    if !px.found.is_empty() {
                        let name = self.my_materials.iter().find(|m| m.maps_path().map(Source::File).as_ref() == Some(&source)).map_or_else(|| source.name(&[]), |m| m.name.clone());
                        self.toast = Some((format!("Painting with {name}: {}. Its settings from last time are back; the reset button puts them as they start.", px.found.join(", ")), self.now));
                    }
                } else if !px.found.is_empty() && self.brush.texture.as_ref() != Some(&source) {
                    // One of your map materials goes by its own name, not its colour map's file.
                    let name = self.my_materials.iter().find(|m| m.maps_path().map(Source::File).as_ref() == Some(&source)).map_or_else(|| source.name(&[]), |m| m.name.clone());
                    let b = &mut self.brush;
                    let height = px.found.iter().any(|f| f.starts_with("height"));
                    let (mut on, mut off) = (Vec::new(), Vec::new());
                    let see_through = px.found.contains(&"transmission");
                    for (has, flag, label) in [(height, &mut b.paint_height, "Height"), (px.gpu.maps[0], &mut b.paint_rough, "Rough"), (px.gpu.maps[1], &mut b.paint_metal, "Metal")] {
                        if has && !*flag {
                            *flag = true;
                            on.push(label);
                        }
                    }
                    // The effects follow the material: on with the maps it has, which scale the
                    // slider (so it goes to full), and off without them, so alpha cut away or
                    // glass left on from the last one doesn't hide this one.
                    let [glow, sheen, sss, cut] = px.gpu.fx;
                    // Transmission is the texture's alpha, not the slider scaled: its slider stays.
                    let mut slider_kept = b.transmission;
                    for (has, flag, value, label) in [
                        (see_through, &mut b.paint_transmission, &mut slider_kept, "Transmission"),
                        (glow, &mut b.paint_glow, &mut b.glow, "Glow"),
                        (sheen, &mut b.paint_sheen, &mut b.sheen, "Sheen"),
                        (sss, &mut b.paint_subsurface, &mut b.subsurface, "Subsurface"),
                        (cut, &mut b.paint_alpha, &mut b.alpha, "Alpha"),
                    ] {
                        if has && !*flag {
                            *flag = true;
                            *value = 1.0;
                            on.push(label);
                        } else if !has && *flag {
                            *flag = false;
                            off.push(label);
                        }
                    }
                    let list = |l: &[&str]| match l.len() {
                        1 => l[0].to_owned(),
                        n => format!("{} and {}", l[..n - 1].join(", "), l[n - 1]),
                    };
                    let mut switched = String::new();
                    if !on.is_empty() {
                        switched += &format!(" Switched on {}.", list(&on));
                    }
                    if !off.is_empty() {
                        switched += &format!(" Switched off {}, which it doesn't have.", list(&off));
                    }
                    self.toast = Some((format!("Painting with {name}: {}.{switched}", px.found.join(", ")), self.now));
                }
                self.brush_engine.set_texture(&px.gpu);
                let thumb = self.ctx.load_texture("brush texture", brush_texture::thumbnail(&px.small, 64), egui::TextureOptions::LINEAR);
                if let Source::File(path) = &source {
                    self.tips.remember_texture(path, true);
                }
                self.stencil_tex = Some(self.make_stencil_texture(&source, &px.small));
                self.brush_texture = Some((source.clone(), thumb, self.mesh_generation));
                self.look_key = self.look_key_for(&source);
                self.brush.texture = Some(source);
                self.brush.use_texture = true;
                self.look_base = Some(MaterialLook::of(&self.brush));
            }
            Err(e) => {
                let name = source.name(self.mesh.as_ref().map_or(&[], |m| &m.materials));
                if let Source::File(path) = &source {
                    self.tips.remember_texture(path, path.exists());
                }
                self.toast = Some((format!("Couldn't paint with {name}: {e}"), self.now));
                if self.brush.texture.as_ref() == Some(&source) {
                    self.brush.texture = None;
                    self.brush.use_texture = false;
                }
            }
        }
    }

    /// Load the brush texture the settings ask for, if it isn't already (after opening a
    /// project, say).
    fn sync_brush_texture(&mut self) {
        if !self.brush.use_texture {
            return;
        }
        match self.brush.texture.clone() {
            None => self.choose_texture(Source::Pattern(brush_texture::Pattern::Bricks)),
            // The model's own textures change with the model.
            Some(src)
                if self.brush_texture.as_ref().is_none_or(|(s, _, generation)| {
                    *s != src || (matches!(s, Source::Model(_)) && *generation != self.mesh_generation)
                }) =>
            {
                self.choose_texture(src)
            }
            Some(src) => {
                // A project just opened with the same one already loaded.
                if self.look_key.is_none() {
                    self.look_key = self.look_key_for(&src);
                    self.look_base = Some(MaterialLook::of(&self.brush));
                }
            }
        }
    }

    fn open_brush_texture(&mut self) {
        let start = self.tips.recent_textures().first().and_then(|p| p.parent()).map(Path::to_owned);
        let mut dialog = self.dialog().set_title("Paint with an image").add_filter("Images", &["png", "jpg", "jpeg"]);
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.choose_texture(Source::File(path));
            self.workspace = Workspace::Paint;
            self.colour_open = true;
        }
    }

    /// Put the brush's tip and grain on the GPU when they've changed (after picking one, or
    /// opening a project). A tip image that can't be read falls back to the round tip.
    fn sync_brush_tip(&mut self) {
        let tip = self.brush.tip.clone();
        if self.brush_stamp.as_ref().is_none_or(|(t, _)| *t != tip) {
            match brush_tip::stamp(&tip) {
                Ok(stamp) => {
                    let (device, queue) = (&self.rs.device, &self.rs.queue);
                    self.brush_engine.set_stamp(device, queue, stamp.as_ref());
                    let thumb = self.tip_thumb(&tip);
                    if let brush_tip::Tip::File(path) = &tip {
                        self.tips.remember_stamp(path, true);
                    }
                    if let Some(thumb) = thumb {
                        self.brush_stamp = Some((tip, thumb));
                    }
                }
                Err(e) => {
                    if let brush_tip::Tip::File(path) = &tip {
                        self.tips.remember_stamp(path, path.exists());
                    }
                    self.toast = Some((format!("Couldn't use {} as a brush tip: {e}", tip.name()), self.now));
                    self.brush.tip = brush_tip::Tip::Round;
                }
            }
        }
        let grain = self.brush.dynamics.grain;
        if self.brush_grain != grain {
            let img = brush_tip::grain(grain);
            self.brush_engine.set_grain(&self.rs.device, &self.rs.queue, img.as_ref());
            self.brush_grain = grain;
        }
    }

    /// Stamp with `tip` from now on, with the spacing, scatter and grain it's best used with.
    fn choose_tip(&mut self, tip: brush_tip::Tip) {
        if tip != self.brush.tip {
            let keep_scale = self.brush.dynamics.grain_scale;
            self.brush.dynamics = brush_tip::Dynamics { grain_scale: keep_scale, ..tip.suggested() };
            self.brush.tip = tip;
        }
        self.sync_brush_tip();
    }

    fn open_brush_tip(&mut self) {
        let start = self.tips.recent_stamps().first().and_then(|p| p.parent()).map(Path::to_owned);
        let mut dialog = self.dialog().set_title("Use an image as the brush tip").add_filter("Images", &["png", "jpg", "jpeg"]);
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.choose_tip(brush_tip::Tip::File(path));
            self.workspace = Workspace::Paint;
            if !self.tool.strokes() {
                self.tool = Tool::Brush;
            }
            self.tip_open = true;
        }
    }

    /// The picker's thumbnail for a tip, made the first time it's asked for.
    fn tip_thumb(&mut self, tip: &brush_tip::Tip) -> Option<egui::TextureHandle> {
        if let Some((_, t)) = self.tip_thumbs.iter().find(|(t, _)| t == tip) {
            return Some(t.clone());
        }
        let img = match brush_tip::stamp(tip).ok()? {
            Some(stamp) => brush_tip::thumbnail(&stamp, 64),
            None => brush_tip::round_thumbnail(64),
        };
        let t = self.ctx.load_texture("tip thumb", img, egui::TextureOptions::LINEAR);
        self.tip_thumbs.push((tip.clone(), t.clone()));
        Some(t)
    }

    /// Every texture the picker offers: patterns, the model's own, then recent images.
    fn texture_choices(&self) -> Vec<Source> {
        let mut out: Vec<Source> = materials::Material::ALL.into_iter().map(|m| Source::Material(m.into())).collect();
        out.extend(brush_texture::Pattern::ALL.into_iter().map(Source::Pattern));
        if let Some(mesh) = &self.mesh {
            out.extend(mesh.materials.iter().enumerate().filter(|(_, m)| m.base_color_texture.is_some()).map(|(i, _)| Source::Model(i)));
        }
        out.extend(self.tips.recent_textures().iter().cloned().map(Source::File));
        out
    }

    /// Each library material's shelf ball, saved one picture apiece, for looking them over.
    fn library_balls(&mut self, dir: &std::path::Path) {
        let only = std::env::var("UMBER_LIBRARY_ONLY").unwrap_or_default().to_lowercase();
        let light = self.lighting();
        for m in crate::catalogue::all() {
            if !only.is_empty() && !only.split(',').any(|o| o.trim() == m.folder.to_lowercase()) {
                continue;
            }
            let Some(px) = self.ball_pixels(&Source::Graph(m.graph.clone())) else { continue };
            let img = self.renderer.render_preview(&self.rs, &px, &light, 256);
            let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| {
                let a = c.a() as u32;
                let mix = |k: u32, v: u8| ((v as u32 * 255 + k * (255 - a)) / 255).min(255) as u8;
                [mix(30, c.r()), mix(27, c.g()), mix(24, c.b()), 255]
            }).collect();
            let sub = dir.join(&m.folder);
            let _ = std::fs::create_dir_all(&sub);
            if let Some(out) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, rgba) {
                let _ = out.save(sub.join(format!("{}.png", m.name)));
            }
        }
    }

    /// The picker's thumbnail for `source`, made the first time it's asked for.
    fn preview_sheet(&mut self, out: &str) {
        // Each starter twice: drawn by its Rust code, then from its graph on the GPU, so any
        // that drift show up side by side.
        let (cell, cols) = (192u32, 8u32);
        let all = materials::Material::ALL;
        let rows = (all.len() as u32 * 2).div_ceil(cols);
        let mut sheet = image::RgbaImage::from_pixel(cell * cols, (cell + 20) * rows, image::Rgba([30, 27, 24, 255]));
        let light = self.lighting();
        for (i, m) in all.iter().enumerate() {
            let rust = materials::pixels(*m);
            let graph = self.graph_gpu.borrow_mut().render(&self.rs.device, &self.rs.queue, &crate::starters::graph(*m), 2048).unwrap_or_else(|| rust.clone());
            for (k, px) in [rust, graph].iter().enumerate() {
                let img = self.renderer.render_preview(&self.rs, px, &light, cell);
                let n = i as u32 * 2 + k as u32;
                let (ox, oy) = ((n % cols) * cell, (n / cols) * (cell + 20));
                for y in 0..cell {
                    for x in 0..cell {
                        let c = img.pixels[(y * cell + x) as usize];
                        let a = c.a() as u32;
                        let bg = [30u32, 27, 24];
                        let mix = |k: usize, v: u8| ((v as u32 * 255 + bg[k] * (255 - a)) / 255).min(255) as u8;
                        sheet.put_pixel(ox + x, oy + y, image::Rgba([mix(0, c.r()), mix(1, c.g()), mix(2, c.b()), 255]));
                    }
                }
            }
        }
        if let Err(e) = sheet.save(out) {
            log::warn!("couldn't save the preview sheet: {e}");
        }
    }

    /// A source's pixels for a thumbnail: starter materials are drawn on a worker, so this is
    /// `None` (and the UI checks back shortly) until they're ready.
    fn ready_pixels(&self, source: &Source) -> Option<brush_texture::Pixels> {
        match source {
            Source::Material(m) => {
                let px = materials::pixels_ready(*m);
                if px.is_none() {
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                px
            }
            _ => self.texture_pixels(source).ok(),
        }
    }

    /// A material as it looks lit, on a sphere, for the shelf; `None` until it's rendered (a
    /// few each frame), when the flat thumbnail stands in.
    fn material_preview(&mut self, source: &Source) -> Option<egui::TextureHandle> {
        if self.previews_light != self.env_path {
            self.previews.clear();
            self.previews_light = self.env_path.clone();
        }
        if let Some((_, t)) = self.previews.iter().find(|(s, _)| s == source) {
            return Some(t.clone());
        }
        if self.previews_this_frame >= 3 {
            self.ctx.request_repaint();
            return None;
        }
        let light = self.lighting();
        // A starter's ball was very likely rendered in an earlier session, under this light.
        let key = self.preview_key(source, &light);
        if let Some(img) = key.as_deref().and_then(crate::disk_cache::load) {
            let img = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
            let t = self.ctx.load_texture("material preview", img, egui::TextureOptions::LINEAR);
            self.previews.push((source.clone(), t.clone()));
            return Some(t);
        }
        let px = self.ball_pixels(source)?;
        self.previews_this_frame += 1;
        let img = self.renderer.render_preview(&self.rs, &px, &light, ball_pixels());
        if let Some(key) = &key
            && let Some(rgba) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect())
        {
            crate::disk_cache::store(key, &rgba);
        }
        let t = self.ctx.load_texture("material preview", img, egui::TextureOptions::LINEAR);
        self.previews.push((source.clone(), t.clone()));
        Some(t)
    }

    /// Draw the shelf's balls ahead of time, into the disk cache, so the shelf is whole the first
    /// time it's opened instead of filling in over a minute or more. One ball a frame, only while
    /// nothing is being painted or dragged and the shelf isn't open (it draws its own then); the
    /// starters' maps are drawn on their worker meanwhile. Under a new light it starts again.
    /// `all_now` draws one after another without waiting, for UMBER_BAKE_SHELF. Returns whether
    /// every ball is drawn.
    fn bake_shelf(&mut self, all_now: bool) -> bool {
        // Under the light it will have once the environment it starts with has loaded.
        if self.env_loading.is_some() {
            return false;
        }
        let starters = materials::Material::ALL.len();
        let total = starters + library_sources().len();
        let light = self.lighting();
        let light_key = format!("{:?} {} {} {} {:?} {:?}", light.preset, light.yaw, light.exposure, light.env, self.env_path, light.tonemap);
        if light_key != self.shelf_bake_light {
            self.shelf_bake_light = light_key;
            self.shelf_bake = 0;
            self.shelf_ahead = false;
        }
        if self.shelf_bake >= total {
            return true;
        }
        // Each ball holds the frame up for tens of milliseconds, so only while the pointer rests:
        // drawn under a moving brush they made it lag behind the pen.
        let busy = self.ctx.input(|i| i.pointer.any_down() || i.pointer.time_since_last_movement() < 0.75);
        if !all_now && (self.workspace == Workspace::Materials || self.stroke.is_some() || busy) {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return false;
        }
        // Balls kept from an earlier session are only looked for, which is quick.
        while self.shelf_bake < total {
            let i = self.shelf_bake;
            let source = if i < starters { Source::Material(materials::Material::ALL[i].into()) } else { library_sources()[i - starters].clone() };
            let Some(key) = self.preview_key(&source, &light) else {
                self.shelf_bake += 1;
                continue;
            };
            if crate::disk_cache::has(&key) {
                self.shelf_bake += 1;
                continue;
            }
            let px = match &source {
                Source::Material(m) if all_now => Some(materials::pixels(*m)),
                Source::Material(m) => {
                    // Every starter still to draw goes on the worker's list at once, so it
                    // keeps drawing while the balls are rendered here.
                    for m in &materials::Material::ALL[i..] {
                        let _ = materials::pixels_ready(*m);
                    }
                    materials::pixels_ready(*m)
                }
                _ => {
                    if !self.shelf_ahead {
                        // Their shaders compiled on a worker meanwhile, so each ball here costs
                        // drawing it, not compiling too.
                        let graphs = library_sources()[i - starters..]
                            .iter()
                            .filter_map(|s| match s {
                                Source::Graph(g) if self.preview_key(s, &light).is_some_and(|k| !crate::disk_cache::has(&k)) => Some(g.clone()),
                                _ => None,
                            })
                            .collect();
                        self.graph_gpu.borrow_mut().compile_ahead(&self.rs.device, graphs);
                        self.shelf_ahead = true;
                    }
                    self.ball_pixels(&source)
                }
            };
            let Some(px) = px else {
                // Its maps are still being drawn.
                self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return false;
            };
            let img = self.renderer.render_preview(&self.rs, &px, &light, ball_pixels());
            if let Some(rgba) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect()) {
                crate::disk_cache::store(&key, &rgba);
            }
            self.shelf_bake += 1;
            if !all_now {
                self.ctx.request_repaint();
                return false;
            }
        }
        true
    }

    /// What a starter material's ball on the shelf depends on, as a key for the disk cache;
    /// `None` for anything else, which is drawn each session.
    fn preview_key(&self, source: &Source, light: &Lighting) -> Option<String> {
        let what = match source {
            Source::Material(st) if st.fresh() => st.name().to_owned(),
            // A library material by what its graph is, so a changed one is drawn afresh.
            Source::Graph(g) => {
                let m = crate::catalogue::named(g)?;
                let mut h = std::hash::DefaultHasher::new();
                std::hash::Hash::hash(&format!("{:?}", m.graph), &mut h);
                format!("library {} {:016x}", m.name, std::hash::Hasher::finish(&h))
            }
            _ => return None,
        };
        let env = match (&self.env_path, light.env) {
            (Some(p), true) => crate::disk_cache::file_key(p),
            _ => "rig".into(),
        };
        Some(format!("ball {what} {} {:?} {} {} {:?} {env}", ball_pixels(), light.preset, light.yaw, light.exposure, light.tonemap))
    }

    fn texture_thumb(&mut self, source: &Source) -> Option<egui::TextureHandle> {
        if self.thumbs_generation != self.mesh_generation {
            self.texture_thumbs.retain(|(s, _)| !matches!(s, Source::Model(_)));
            self.thumbs_generation = self.mesh_generation;
        }
        if let Some((_, t)) = self.texture_thumbs.iter().find(|(s, _)| s == source) {
            return Some(t.clone());
        }
        let key = match source {
            Source::Material(st) if st.fresh() => Some(format!("thumb {} 96", st.name())),
            _ => None,
        };
        let img = match key.as_deref().and_then(crate::disk_cache::load) {
            Some(img) => egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()),
            None => {
                let px = self.ready_pixels(source)?;
                let img = brush_texture::thumbnail(&px.colour, 96);
                if let Some(key) = &key
                    && let Some(rgba) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect())
                {
                    crate::disk_cache::store(key, &rgba);
                }
                img
            }
        };
        let t = self.ctx.load_texture("texture thumb", img, egui::TextureOptions::LINEAR);
        self.texture_thumbs.push((source.clone(), t.clone()));
        Some(t)
    }

    /// Get the selected layer ready for the current tool, adding a mask when it needs one (a
    /// fill layer or folder can't be painted on: that's a toast offering a paint layer). Returns whether the stroke paints the mask, and what it lays down.
    fn prepare_layer(&mut self) -> Option<(bool, brush::Paint)> {
        let now = self.now;
        let base = self.paint_values();
        let set = self.sets.get_mut(self.active_set)?;
        let is_paint = set.selected_layer().is_some_and(|l| l.is_paint());
        let was_folder = set.selected_layer().is_some_and(Layer::is_folder);
        let folder_name = set.selected_layer().map(|l| l.name.clone()).unwrap_or_default();
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let ensure_mask = |set: &mut TextureSet| {
            let size = set.size;
            let layer = set.layers.get_mut(set.selected)?;
            if layer.mask.is_none() {
                layer.mask = Some(Rc::new(Mask::white(device, queue, size)));
            }
            Some(())
        };
        if self.mask_mode {
            ensure_mask(set)?;
            return match self.tool {
                // On a mask the eraser hides, as it does everywhere else.
                Tool::Eraser => Some((true, brush::Paint { colour: [0.0; 3], texture: None, ..base })),
                Tool::Brush | Tool::Smudge | Tool::Clone | Tool::Fill | Tool::Gradient | Tool::Decal => {
                    let grey = 0.2126 * base.colour[0] + 0.7152 * base.colour[1] + 0.0722 * base.colour[2];
                    Some((true, brush::Paint { colour: [grey; 3], ..base }))
                }
                _ => None,
            };
        }
        // Painted on now, so its texture can't be laid again without wiping that.
        if is_paint
            && matches!(self.tool, Tool::Brush | Tool::Smudge | Tool::Blur | Tool::Clone | Tool::Fill | Tool::Gradient | Tool::Decal | Tool::Eraser)
            && let Some(layer) = set.layers.get_mut(set.selected)
        {
            layer.unplace(device, queue);
            // A decal kept on it becomes plain paint, so the two never disagree about what's there.
            if layer.decal.take().is_some() {
                self.toast = Some((format!("{} is plain paint now, since you painted on it. Undo brings the decal back.", layer.name), now));
            }
        }
        match self.tool {
            // A fill layer or a folder has no paint of its own: say so and offer a paint layer,
            // rather than making one the person didn't ask for.
            Tool::Brush | Tool::Smudge | Tool::Blur | Tool::Clone | Tool::Fill | Tool::Gradient | Tool::Decal if !is_paint => {
                let msg = if was_folder {
                    format!("{folder_name} is a folder, which holds layers rather than paint. Pick a paint layer, or add one.")
                } else {
                    let what = if set.selected_layer().is_some_and(|l| l.filter_settings().is_some()) { "a filter" } else { "a fill layer" };
                    format!("You can't paint on {what}. Pick a paint layer, or add one above it.")
                };
                self.toast = Some((msg, now));
                self.toast_button = Some(("New paint layer", Cmd::NewPaintLayer, now));
                None
            }
            Tool::Brush | Tool::Smudge | Tool::Blur | Tool::Clone | Tool::Fill | Tool::Gradient | Tool::Decal => Some((false, base)),
            Tool::Eraser if is_paint => Some((false, brush::Paint { mode: brush::Mode::Erase, texture: None, ..base })),
            Tool::Eraser => {
                ensure_mask(set)?;
                let what = if was_folder { "a folder" } else { "a fill layer" };
                self.toast = Some((format!("Erasing {what} paints its mask, so Mask mode ({}) can bring it back.", commands::key_label(Cmd::MaskMode).unwrap_or_default()), now));
                Some((true, brush::Paint { colour: [0.0; 3], texture: None, ..base }))
            }
            _ => None,
        }
    }

    /// Start a stroke on the selected layer of the material under `pos`.
    fn begin_stroke(&mut self, pos: Pos2, rect: Rect) -> bool {
        if self.sets.len() > 1 {
            self.activate_set_at(pos, rect);
        }
        // Anything changed before the stroke is its own undo step, and so is a layer or mask
        // the stroke had to add.
        if self.tool == Tool::Clone && self.clone_from.is_none() {
            let key = commands::key_label(Cmd::Tool(Tool::Clone)).unwrap_or_default();
            self.toast = Some((format!("Ctrl+click where to clone from first, then paint ({key} is the Clone stamp)."), self.now));
            return false;
        }
        self.record_stack_changes();
        let Some((mask, mut paint)) = self.prepare_layer() else { return false };
        self.record_stack_changes();
        // Clone and smudge paint what the view shows, unlit; clone from where Ctrl+click
        // chose, smudge from just behind the brush as it moves.
        if matches!(self.tool, Tool::Clone | Tool::Smudge | Tool::Blur) {
            let source = self.source_view(rect);
            self.brush_engine.set_source(Some(&source));
            let ppp = self.view.1;
            let offset = match (self.tool, self.clone_from) {
                (Tool::Clone, Some(from)) => (pos - from) * ppp,
                _ => Vec2::ZERO,
            };
            // Blur is the same picture, averaged round each point, as wide as its slider says.
            let blur = (self.tool == Tool::Blur).then(|| blur_radius(self.brush.blur) * ppp);
            paint = brush::Paint { source: Some([offset.x, offset.y]), smear: self.tool == Tool::Smudge, blur, texture: None, channels: [true, false, false, false], ..paint };
        }

        let set = self.active_set;
        let Some(layer) = self.sets[set].selected_layer() else { return false };
        let laid = self.paint_for_set(&paint, set);
        let live = layer.pixels().filter(|_| !mask).map_or(0, |p| self.live_id(p, &laid));
        let locked = layer.alpha_lock && !mask;
        let target = match (mask, &layer.mask, layer.pixels()) {
            (true, Some(m), _) => brush::Target::Mask(m),
            (false, _, Some(p)) => brush::Target::Layer(p),
            _ => return false,
        };
        if !layer.visible {
            self.toast = Some((format!("{} is hidden, so you won't see this stroke until you show it.", layer.name), self.now));
        }
        let selection = self.sets[set].selection.as_ref().map(|s| s.mask.view());
        self.brush_engine.set_selection(selection);
        self.brush_engine.begin(&self.rs.device, &self.rs.queue, target);
        self.brush_engine.set_live(live);
        self.brush_engine.set_locked(locked);
        // Under way from the first stroke, for the frames after.
        let _ = self.tile_boxes(set);
        let pressure = self.pressure();
        let one_face = self.brush.stroke_reach == Reach::Face;
        let face = if one_face { self.pick(pos, rect).map(|hit| hit.triangle) } else { None };
        let only = face.and_then(|t| self.face_triangles(t, set));
        let finding_face = one_face && only.is_none();
        // A new pattern of scatter for every stroke.
        let jitter = brush_tip::Jitter::new((self.now * 1000.0) as u32 ^ (pos.x.to_bits() >> 3));
        let across = if self.brush.across_seams && self.flat.is_some() && only.is_none() && paint.source.is_none() { self.seam_stand_ins(set) } else { None };
        let siblings = self.begin_siblings(set, mask, &paint, one_face.then_some(face));
        self.stroke = Some(StrokeState { set, mask, paint, last: pos, next: 0.0, pressure, only, finding_face, jitter, heading: Vec2::ZERO, lazy: pos, pointer: pos, across, siblings });
        true
    }

    /// The other tiles of the material under way, begun on the same layer of each, so a stroke
    /// that crosses a tile border carries on into the next tile's texture. `face`: keeping to one
    /// face (and the triangle that chose it, once it has).
    fn begin_siblings(&mut self, set: usize, mask: bool, paint: &brush::Paint, face: Option<Option<usize>>) -> Vec<Sibling> {
        let mut out = Vec::new();
        // A selection is a shape on one tile's texture: strokes stay in the tile it is on.
        if self.sets[set].selection.is_some() {
            return out;
        }
        for s in tiles::group(&self.sets, set).into_iter().filter(|&s| s != set) {
            let selected = self.sets[set].selected;
            self.sets[s].selected = selected.min(self.sets[s].layers.len().saturating_sub(1));
            let only = match face {
                Some(Some(t)) => match self.face_triangles(t, s) {
                    Some(only) => Some(only),
                    None => continue,
                },
                _ => None,
            };
            let _ = self.tile_boxes(s);
            let laid = self.paint_for_set(paint, s);
            let Some(layer) = self.sets[s].selected_layer() else { continue };
            let live = layer.pixels().filter(|_| !mask).map_or(0, |p| self.live_id(p, &laid));
            let locked = layer.alpha_lock && !mask;
            let target = match (mask, &layer.mask, layer.pixels()) {
                (true, Some(m), _) => brush::Target::Mask(m),
                (false, _, Some(p)) => brush::Target::Layer(p),
                _ => continue,
            };
            let selection = self.sets[s].selection.as_ref().map(|x| x.mask.view());
            let mut slot = self.spare_slots.pop().unwrap_or_else(|| brush::StrokeSlot::new(&self.rs.device));
            self.brush_engine.swap_slot(&mut slot);
            self.brush_engine.set_selection(selection);
            self.brush_engine.begin(&self.rs.device, &self.rs.queue, target);
            self.brush_engine.set_live(live);
            self.brush_engine.set_locked(locked);
            self.brush_engine.swap_slot(&mut slot);
            out.push(Sibling { set: s, slot, only });
        }
        out
    }

    /// `cam`, the view of the whole texture laid flat or of the model, as it paints tile `set`:
    /// in the flat view the tiles lie side by side, so each starts where its UDIM tile does.
    fn cam_for(&self, cam: &brush::View, set: usize) -> brush::View {
        let o = self.flat_origin(set);
        if !cam.flat || o == [0.0; 2] {
            return *cam;
        }
        brush::View { view_proj: cam.view_proj * glam::Mat4::from_translation(glam::Vec3::new(o[0], o[1], 0.0)), ..*cam }
    }

    /// `paint` as it lays a texture tiled over the UVs in tile `set`: carried on from the tile
    /// before, not started again.
    fn paint_for_set(&self, paint: &brush::Paint, set: usize) -> brush::Paint {
        let o = self.sets.get(set).map_or([0.0; 2], tiles::origin);
        match paint.texture {
            Some(t) if o != [0.0; 2] && t.projection == Projection::Uv => {
                let (cs, sn, tile) = (t.rotation.cos(), t.rotation.sin(), t.tile.max(1e-6));
                let v = [o[0] / tile, o[1] / tile];
                let offset = [t.offset[0] - (v[0] * cs - v[1] * sn), t.offset[1] - (v[0] * sn + v[1] * cs)];
                brush::Paint { texture: Some(brush::TexturePaint { offset, ..t }), ..*paint }
            }
            _ => *paint,
        }
    }

    /// An index buffer of the triangles in `set` on the same face as `triangle`, and its
    /// index count.
    fn face_triangles(&mut self, triangle: usize, set: usize) -> Option<(wgpu::Buffer, u32)> {
        let mesh = self.mesh.as_ref()?;
        let draw = self.renderer.mesh_draw(set)?;
        Self::face_index_buffer(mesh, &mut self.faces, self.brush.edge_angle, triangle, &draw.ranges, &self.rs.device)
    }

    /// [`Self::face_triangles`] for callers already holding the mesh and its draw ranges.
    fn face_index_buffer(
        mesh: &Mesh,
        cache: &mut Option<(f32, Vec<u32>)>,
        angle: f32,
        triangle: usize,
        ranges: &[std::ops::Range<u32>],
        device: &wgpu::Device,
    ) -> Option<(wgpu::Buffer, u32)> {
        if cache.as_ref().is_none_or(|(a, _)| *a != angle) {
            *cache = Some((angle, mesh.faces(angle)));
        }
        let faces = &cache.as_ref()?.1;
        let face = *faces.get(triangle)?;
        let mut indices = Vec::new();
        for r in ranges {
            for tri in (r.start / 3)..(r.end / 3) {
                if faces[tri as usize] == face {
                    indices.extend_from_slice(&mesh.indices[tri as usize * 3..tri as usize * 3 + 3]);
                }
            }
        }
        if indices.is_empty() {
            return None;
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("one face"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        Some((buffer, indices.len() as u32))
    }

    /// Pen pressure through the curve, or full pressure for a mouse.
    fn pressure(&self) -> f32 {
        let pen = self.pen.status();
        if pen.active { self.brush.curve.apply(pen.sample.pressure) } else { 1.0 }
    }

    /// The gradient the pointer has dragged out so far, from where it went down.
    fn gradient_paint(&self, rect: Rect, ppp: f32) -> Option<brush::Paint> {
        let st = self.stroke.as_ref()?;
        let to_view = |p: Pos2| [(p.x - rect.left()) * ppp, (p.y - rect.top()) * ppp];
        let colour = |c: Color32| [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0];
        let mut colour_to = colour(self.secondary);
        if st.mask {
            // A mask takes the grey of each end.
            colour_to = [0.2126 * colour_to[0] + 0.7152 * colour_to[1] + 0.0722 * colour_to[2]; 3];
        }
        let gradient = brush::Gradient {
            from: to_view(st.last),
            to: to_view(st.pointer),
            radial: self.brush.gradient_radial,
            colour_to,
            fade: self.brush.gradient_fade,
        };
        Some(brush::Paint { gradient: Some(gradient), stamped: false, grain: None, texture: None, mirror: None, channels: [self.brush.paint_colour, false, false, false], ..st.paint })
    }

    /// Drag the gradient's far end to the pointer: the whole view's worth is laid afresh each
    /// time (one dab as big as the view, so the tiles it paints are the ones in sight), so you
    /// see it as it will be, and lifting the pen keeps it as one step.
    fn gradient_frame(&mut self, points: &[Pos2], rect: Rect, ppp: f32, cam: &brush::View) {
        let Some(&end) = points.last() else { return };
        let Some(st) = self.stroke.as_mut() else { return };
        if end == st.pointer && st.next > 0.0 {
            return;
        }
        st.pointer = end;
        // Not far enough from where it went down to say which way it runs.
        if (end - st.last).length() < 2.0 {
            return;
        }
        st.next = 1.0;
        let Some(paint) = self.gradient_paint(rect, ppp) else { return };
        let Some(st) = self.stroke.as_ref() else { return };
        let set = st.set;
        let diagonal = (rect.width().powi(2) + rect.height().powi(2)).sqrt() * ppp;
        let dab = brush::Dab {
            center: [rect.width() * 0.5 * ppp, rect.height() * 0.5 * ppp],
            axis: [1.0, 0.0],
            radius: diagonal,
            squash: 1.0,
            strength: self.brush.opacity,
            flow: 1.0,
            turn: [1.0, 0.0],
            _pad: [0.0; 2],
        };
        let boxes = self.tile_boxes(set);
        if let Some(mut draw) = self.renderer.paint_draw(set) {
            draw.reach = boxes.as_deref();
            self.brush_engine.restart(&self.rs.device, &self.rs.queue);
            self.brush_engine.paint(&self.rs.device, &self.rs.queue, &draw, &self.cam_for(cam, set), &self.paint_for_set(&paint, set), &[dab]);
            let layer = self.sets[set].selected;
            self.sets[set].paint_touch(layer);
        }
        // Laid over the other tiles of the material too, so it runs on across the borders.
        let mut siblings = self.stroke.as_mut().map(|st| std::mem::take(&mut st.siblings)).unwrap_or_default();
        for sib in &mut siblings {
            let boxes = self.tile_boxes(sib.set);
            if let Some(mut draw) = self.renderer.paint_draw(sib.set) {
                draw.reach = boxes.as_deref();
                self.brush_engine.swap_slot(&mut sib.slot);
                self.brush_engine.restart(&self.rs.device, &self.rs.queue);
                self.brush_engine.paint(&self.rs.device, &self.rs.queue, &draw, &self.cam_for(cam, sib.set), &self.paint_for_set(&paint, sib.set), &[dab]);
                self.brush_engine.swap_slot(&mut sib.slot);
                let layer = self.sets[sib.set].selected;
                self.sets[sib.set].paint_touch(layer);
            }
        }
        if let Some(st) = self.stroke.as_mut() {
            st.siblings = siblings;
        }
    }

    /// While a gradient is being dragged: its line from where it went down, and a ring round
    /// that point out to the far end when it runs in rings.
    fn gradient_overlay(&self, painter: &egui::Painter) {
        let Some(st) = self.stroke.as_ref().filter(|_| self.tool == Tool::Gradient) else { return };
        if (st.pointer - st.last).length() < 2.0 {
            return;
        }
        let (a, b) = (st.last, st.pointer);
        let halo = Stroke::new(3.5, Color32::from_black_alpha(150));
        let line = Stroke::new(1.5, Color32::WHITE);
        if self.brush.gradient_radial {
            painter.circle_stroke(a, (b - a).length(), Stroke::new(1.0, Color32::from_white_alpha(120)));
        }
        painter.line_segment([a, b], halo);
        painter.line_segment([a, b], line);
        for (at, colour) in [(a, self.primary), (b, if self.brush.gradient_fade { Color32::TRANSPARENT } else { self.secondary })] {
            painter.circle_filled(at, 7.0, Color32::from_black_alpha(150));
            painter.circle_filled(at, 5.5, Color32::WHITE);
            painter.circle_filled(at, 4.0, colour);
        }
    }

    /// Lay dabs along the pointer's path since last frame.
    fn stroke_frame(&mut self, points: &[Pos2], rect: Rect, ppp: f32, cam: &brush::View) {
        if self.tool == Tool::Gradient {
            return self.gradient_frame(points, rect, ppp, cam);
        }
        // Steady: the brush follows the pen on a string, moving only once the pen pulls it
        // taut, so a wobble shorter than the string never reaches the paint.
        let reach = self.brush.steady.clamp(0.0, 1.0) * STEADY_REACH;
        let steadied: Vec<Pos2>;
        let points = match self.stroke.as_mut() {
            Some(st) if reach > 0.0 => {
                steadied = points
                    .iter()
                    .filter_map(|&p| {
                        st.pointer = p;
                        let d = p - st.lazy;
                        let l = d.length();
                        if l == 0.0 {
                            return Some(p);
                        }
                        (l > reach).then(|| {
                            st.lazy += d * ((l - reach) / l);
                            st.lazy
                        })
                    })
                    .collect();
                &steadied[..]
            }
            _ => points,
        };
        // Smudge carries what was there when the stroke began from just behind the brush, the
        // way it's heading, so it smears without picking its own smear back up.
        if self.tool == Tool::Smudge
            && let (Some(last), Some(st)) = (points.last(), self.stroke.as_mut())
        {
            let moved = (*last - st.last) * ppp;
            if moved.length() > 0.5 {
                let radius = self.brush.size * 0.5 * ppp;
                let reach = moved.normalized() * radius * 1.2;
                st.paint.source = Some([reach.x, reach.y]);
            }
        }
        // Keeping to one face: the first point that lands on the model chooses it, and until
        // then nothing is painted.
        if let Some((true, set)) = self.stroke.as_ref().map(|st| (st.finding_face, st.set)) {
            let hit = points.iter().find_map(|p| self.pick(*p, rect));
            let found = hit.as_ref().and_then(|hit| self.face_triangles(hit.triangle, set));
            if let (Some(only), Some(hit)) = (found, hit) {
                // The same face in the other tiles it reaches into.
                let others: Vec<usize> = self.stroke.as_ref().map(|st| st.siblings.iter().map(|s| s.set).collect()).unwrap_or_default();
                let faces: Vec<_> = others.into_iter().map(|s| (s, self.face_triangles(hit.triangle, s))).collect();
                if let Some(st) = self.stroke.as_mut() {
                    st.only = Some(only);
                    st.finding_face = false;
                    for (s, f) in faces {
                        if let Some(sib) = st.siblings.iter_mut().find(|x| x.set == s) {
                            sib.only = f;
                        }
                    }
                    // Tiles the face isn't in are left alone.
                    st.siblings.retain(|x| x.only.is_some());
                }
            }
        }
        let pen = self.pen.status();
        let (axis, squash) = self.tilt_shape(&pen);
        // The way the pen leans, to turn the tip by, when it leans enough to tell.
        let lean = Vec2::from(pen.sample.tilt);
        let lean = (pen.active && lean.length() > 0.08).then(|| lean.angle());
        let p1 = self.pressure();
        let b = &self.brush;
        let Some(st) = &mut self.stroke else { return };
        let p0 = st.pressure;
        let size_k = |k: f32| if b.pen_size { k } else { 1.0 };
        let alpha_k = |k: f32| if b.pen_opacity { k } else { 1.0 };
        let dy = b.dynamics;
        let gap = dy.spacing.clamp(MIN_SPACING, 2.0);
        let spacing = |k: f32| (b.size * size_k(k) * gap).max(0.5);
        // Flow is what one pass of the brush over a texel lays down, so it's shared out over
        // the dabs that cover it. A texel near the middle of a stroke sits under about
        // 1 / spacing dabs; giving each a big flat share would show every dab as a ring.
        let flow = 1.0 - (1.0 - b.flow.clamp(0.0, 1.0)).powf(gap.min(0.5) * 2.0);

        let mut total = 0.0;
        let mut prev = st.last;
        for p in points {
            total += (*p - prev).length();
            prev = *p;
        }
        let mut dabs = Vec::new();
        let mut travelled = 0.0;
        let mut from = st.last;
        for &p in points {
            let seg = p - from;
            let len = seg.length();
            if len > 0.5 {
                // Smoothed, so a shaky hand doesn't twist tips that follow the stroke.
                let dir = seg / len;
                st.heading = if st.heading == Vec2::ZERO { dir } else { (st.heading * 0.7 + dir * 0.3).normalized() };
            }
            let mut d = st.next;
            while d <= len {
                if dy.follow && st.heading == Vec2::ZERO {
                    // No direction yet to turn the tip to: wait for the pen to move.
                    d = d.max(len);
                    break;
                }
                let at = if len > 0.0 { from + seg * (d / len) } else { from };
                let k = if total > 0.0 { p0 + (p1 - p0) * ((travelled + d) / total) } else { p1 };
                let j = &mut st.jitter;
                let size = b.size * size_k(k);
                let shrink = 1.0 - dy.size_jitter.clamp(0.0, 1.0) * j.next();
                // Scatter anywhere in a disc around the path.
                let (a, r) = (j.next() * std::f32::consts::TAU, j.next().sqrt() * dy.scatter * size);
                let at = at + Vec2::angled(a) * r;
                let mut angle = dy.angle.to_radians() + dy.angle_jitter.clamp(0.0, 1.0) * j.signed() * std::f32::consts::PI;
                if dy.follow && st.heading != Vec2::ZERO {
                    angle += st.heading.angle();
                }
                if dy.tilt
                    && let Some(lean) = lean
                {
                    angle += lean;
                }
                let fade = 1.0 - dy.opacity_jitter.clamp(0.0, 1.0) * j.next();
                dabs.push(Dab {
                    center: [(at.x - rect.left()) * ppp, (at.y - rect.top()) * ppp],
                    axis: [axis.x, axis.y],
                    radius: size * 0.5 * shrink * ppp,
                    squash,
                    strength: b.opacity * alpha_k(k) * fade,
                    flow,
                    turn: [angle.cos(), angle.sin()],
                    _pad: [0.0; 2],
                });
                d += spacing(k);
            }
            st.next = d - len;
            travelled += len;
            from = p;
        }
        st.last = from;
        st.pressure = p1;
        if dabs.is_empty() || st.finding_face {
            return;
        }
        let (set, paint) = (st.set, st.paint);
        let boxes = self.tile_boxes(set);
        let Some(st) = self.stroke.as_ref() else { return };
        let only = st.only.as_ref().map(|(b, n)| (b, *n));
        let (cam_set, paint_set) = (self.cam_for(cam, set), self.paint_for_set(&paint, set));
        if let Some(mut draw) = self.renderer.paint_draw(set) {
            draw.only = only;
            draw.stand_ins = st.across.as_ref().map(|(b, n, _)| (&**b, *n));
            draw.stand_in_reach = st.across.as_ref().map(|(.., r)| &**r);
            draw.reach = boxes.as_deref();
            self.brush_engine.paint(&self.rs.device, &self.rs.queue, &draw, &cam_set, &paint_set, &dabs);
            let layer = self.sets[set].selected;
            self.sets[set].paint_touch(layer);
        }
        // Over a tile's border the stroke goes on into the next tile's texture.
        let mut siblings = self.stroke.as_mut().map(|st| std::mem::take(&mut st.siblings)).unwrap_or_default();
        for sib in &mut siblings {
            let boxes = self.tile_boxes(sib.set);
            let (cam_s, paint_s) = (self.cam_for(cam, sib.set), self.paint_for_set(&paint, sib.set));
            if let Some(mut draw) = self.renderer.paint_draw(sib.set) {
                draw.only = sib.only.as_ref().map(|(b, n)| (b, *n));
                draw.reach = boxes.as_deref();
                self.brush_engine.swap_slot(&mut sib.slot);
                self.brush_engine.paint(&self.rs.device, &self.rs.queue, &draw, &cam_s, &paint_s, &dabs);
                self.brush_engine.swap_slot(&mut sib.slot);
                let layer = self.sets[sib.set].selected;
                self.sets[sib.set].paint_touch(layer);
            }
        }
        if let Some(st) = self.stroke.as_mut() {
            st.siblings = siblings;
        }
    }

    /// Where a stroke over several tiles has got to on each, and each tile's tiles marked this
    /// frame, for the compositor to blend again (see [`BrushEngine::frame_marks`]).
    fn stroke_marks(&mut self) -> (Option<(u32, wgpu::Buffer)>, Vec<(usize, (u32, wgpu::Buffer))>) {
        let own = if self.stroke.is_some() || self.quick.is_some() { self.brush_engine.frame_marks() } else { None };
        let mut others = Vec::new();
        if let Some(st) = self.stroke.as_mut() {
            for sib in &mut st.siblings {
                self.brush_engine.swap_slot(&mut sib.slot);
                if let Some(m) = self.brush_engine.frame_marks() {
                    others.push((sib.set, m));
                }
                self.brush_engine.swap_slot(&mut sib.slot);
            }
        }
        (own, others)
    }

    /// Let the other tiles' stroke go: put them back as they were, or end them, handing back
    /// what undoing each takes.
    fn end_siblings(&mut self, siblings: Vec<Sibling>, cancel: bool) -> Vec<Change> {
        let mut changes = Vec::new();
        for mut sib in siblings {
            self.brush_engine.swap_slot(&mut sib.slot);
            if cancel {
                self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
            } else if let Some(tiles) = self.brush_engine.end(&self.rs.device, &self.rs.queue) {
                changes.push(Change::Pixels { set: sib.set, tiles });
            }
            self.brush_engine.swap_slot(&mut sib.slot);
            if let Some(s) = self.sets.get_mut(sib.set) {
                s.touch();
            }
            self.spare_slots.push(sib.slot);
        }
        changes
    }

    /// Finish the stroke and keep it as one undo step.
    fn end_stroke(&mut self) {
        let Some(mut st) = self.stroke.take() else { return };
        let siblings = std::mem::take(&mut st.siblings);
        // A gradient that was only tapped never ran anywhere: nothing to keep.
        if self.tool == Tool::Gradient && st.next == 0.0 {
            self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
            self.end_siblings(siblings, true);
            return;
        }
        if let Some(p) = &mut self.practice {
            p.saw(practice::Done::Stroke);
        }
        // Where it ended on the model, for Shift+click to carry on from in a straight line.
        self.stroke_end = self.surface_at(st.last, self.view.0).map(|(at, ..)| at).filter(|_| self.flat.is_none());
        if let Some((set, scratch, combine)) = self.quick.take() {
            self.brush_engine.end(&self.rs.device, &self.rs.queue);
            self.finish_quick(set, &scratch, combine);
            return;
        }
        let tiles = self.brush_engine.end(&self.rs.device, &self.rs.queue);
        let mut steps: Vec<Change> = tiles.into_iter().map(|tiles| Change::Pixels { set: st.set, tiles }).collect();
        steps.extend(self.end_siblings(siblings, false));
        let label = self.step_label(self.tool.name(), st.set, st.mask);
        match steps.len() {
            0 => return,
            1 => self.history.push_as(label, steps.pop().expect("one step")),
            // A stroke over a tile's border is one step, though it painted both tiles.
            _ => self.history.push_as(label, Change::Group(steps)),
        }
        // Once over, all of it: padding past island edges reaches beyond the tiles painted.
        if let Some(s) = self.sets.get_mut(st.set) {
            s.touch();
        }
        if !st.mask && st.paint.mode == brush::Mode::Paint && st.paint.channels[0] {
            for set in tiles::group(&self.sets, st.set) {
                let set = &mut self.sets[set];
                if let Some(layer) = set.layers.get_mut(set.selected) {
                    layer.swatch.get_or_insert(self.primary);
                }
            }
        }
    }

    /// Fill what's under `pos` on the selected paint layer: the unit the Fill tool is set to
    /// (a UV island, a face, a triangle, a quad or a mesh part), or with `whole`, the whole
    /// material.
    fn fill_at(&mut self, pos: Pos2, rect: Rect, whole: bool, cam: &brush::View) {
        let Some(hit) = self.activate_set_at(pos, rect) else { return };
        let members = if whole { None } else { Some(self.unit_members(&[hit.triangle], self.brush.fill_reach)) };
        self.fill_triangles(members, cam);
    }

    /// Fill every unit the Fill tool is set to that has a triangle showing inside `boxed` (in
    /// points), on the selected paint layer: a marquee of triangles, quads, parts or islands.
    fn fill_boxed(&mut self, boxed: Rect, rect: Rect, ppp: f32, cam: &brush::View) {
        let seeds = self.visible_in(boxed, rect, ppp);
        if seeds.is_empty() {
            return;
        }
        // The material the box starts on is the one that's worked in.
        if let Some(mesh) = &self.mesh
            && let Some(&first) = seeds.first()
        {
            let set = mesh.material_of(first as usize);
            if set != self.active_set && set < self.sets.len() {
                self.active_set = set;
            }
        }
        let members = self.unit_members(&seeds.iter().map(|&t| t as usize).collect::<Vec<_>>(), self.brush.fill_reach);
        self.fill_triangles(Some(members), cam);
    }

    /// The triangles showing inside `boxed` (in points), nearest only, as the camera sees them
    /// now.
    fn visible_in(&self, boxed: Rect, rect: Rect, ppp: f32) -> Vec<u32> {
        let Some(mesh) = &self.mesh else { return Vec::new() };
        let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        let aspect = rect.width() / rect.height().max(1.0);
        let ids = crate::pick::triangle_buffer(mesh, self.camera.projection(aspect) * self.camera.view(), size);
        let r = (boxed.translate(-rect.min.to_vec2())) * ppp;
        crate::pick::triangles_in(&ids, size, [r.min.x, r.min.y, r.max.x, r.max.y])
    }

    /// Every triangle of the units (as `reach` cuts them up) the `seeds` are in: a flag for
    /// each triangle of the mesh.
    fn unit_members(&mut self, seeds: &[usize], reach: Reach) -> Vec<bool> {
        let Some(mesh) = &self.mesh else { return Vec::new() };
        let tris = mesh.triangle_count();
        let mut out = vec![false; tris];
        let by = |labels: &[u32], out: &mut Vec<bool>| {
            let wanted: std::collections::HashSet<u32> = seeds.iter().filter_map(|&t| labels.get(t).copied()).collect();
            for (t, l) in labels.iter().enumerate() {
                out[t] = wanted.contains(l);
            }
        };
        match reach {
            Reach::Triangle => seeds.iter().filter(|&&t| t < tris).for_each(|&t| out[t] = true),
            Reach::Quad => {
                for &t in seeds.iter().filter(|&&t| t < tris) {
                    out[t] = true;
                    if let Some(p) = mesh.quad_partner(t) {
                        out[p] = true;
                    }
                }
            }
            Reach::Part => by(&mesh.parts(), &mut out),
            Reach::Face => {
                let angle = self.brush.edge_angle;
                if self.faces.as_ref().is_none_or(|(a, _)| *a != angle) {
                    self.faces = Some((angle, mesh.faces(angle)));
                }
                if let Some((_, faces)) = &self.faces {
                    by(faces, &mut out);
                }
            }
            Reach::All => {
                let islands = self.islands.get_or_insert_with(|| mesh.uv_islands());
                by(islands, &mut out);
            }
        }
        out
    }

    /// Fill the triangles flagged in `members` (all of the material with `None`) on the selected
    /// paint layer, or its mask in mask mode: in every tile of a UDIM material, so a fill covers
    /// all of it.
    fn fill_triangles(&mut self, members: Option<Vec<bool>>, cam: &brush::View) {
        self.record_stack_changes();
        let Some((mask, paint)) = self.prepare_layer() else { return };
        self.record_stack_changes();
        let first = self.active_set;
        // A selection is a shape on one tile's texture: the fill stays in it.
        let group = if self.sets[first].selection.is_some() { vec![first] } else { tiles::group(&self.sets, first) };
        let mut steps = Vec::new();
        for set in group {
            steps.extend(self.fill_in_set(set, &members, cam, mask, &paint));
        }
        let label = self.step_label("Fill", first, self.mask_mode);
        match steps.len() {
            0 => {}
            1 => self.history.push_as(label, steps.pop().expect("one step")),
            _ => self.history.push_as(label, Change::Group(steps)),
        }
    }

    /// [`Self::fill_triangles`] on one tile, as a step to keep.
    fn fill_in_set(&mut self, set: usize, members: &Option<Vec<bool>>, cam: &brush::View, mask: bool, paint: &brush::Paint) -> Option<Change> {
        let boxes = self.tile_boxes(set);
        let (Some(mesh), Some(mut draw)) = (&self.mesh, self.renderer.mesh_draw(set)) else { return None };
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        draw.reach = boxes.as_deref();

        let island_buffer;
        let island_boxes;
        let draw = if let Some(members) = members {
            let mut indices = Vec::new();
            for r in &draw.ranges {
                for tri in (r.start / 3)..(r.end / 3) {
                    if members.get(tri as usize).copied().unwrap_or(false) {
                        indices.extend_from_slice(&mesh.indices[tri as usize * 3..tri as usize * 3 + 3]);
                    }
                }
            }
            if indices.is_empty() {
                return None;
            }
            island_buffer = eframe::egui_wgpu::wgpu::util::DeviceExt::create_buffer_init(
                device,
                &eframe::egui_wgpu::wgpu::util::BufferInitDescriptor {
                    label: Some("fill triangles"),
                    contents: bytemuck::cast_slice(&indices),
                    usage: eframe::egui_wgpu::wgpu::BufferUsages::INDEX,
                },
            );
            island_boxes = brush::TileBoxes::new(self.sets[set].size, &mesh.vertices, indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]));
            #[allow(clippy::single_range_in_vec_init)] // One range, in a list of them.
            brush::MeshDraw { vertices: draw.vertices, indices: &island_buffer, ranges: vec![0..indices.len() as u32], only: None, stand_ins: None, reach: Some(&island_boxes), stand_in_reach: None, occluders: draw.occluders.clone(), long_z: draw.long_z }
        } else {
            draw
        };
        let paint = self.paint_for_set(paint, set);
        let cam = self.cam_for(cam, set);
        let layer = self.sets[set].selected_layer()?;
        let live = layer.pixels().filter(|_| !mask).map_or(0, |p| self.live_id(p, &paint));
        let locked = layer.alpha_lock && !mask;
        let target = match (mask, &layer.mask, layer.pixels()) {
            (true, Some(m), _) => brush::Target::Mask(m),
            (false, _, Some(p)) => brush::Target::Layer(p),
            _ => return None,
        };
        self.brush_engine.set_selection(self.sets[set].selection.as_ref().map(|s| s.mask.view()));
        self.brush_engine.begin(device, queue, target);
        self.brush_engine.set_live(live);
        self.brush_engine.set_locked(locked);
        self.brush_engine.paint(device, queue, &draw, &cam, &brush::Paint { mode: brush::Mode::Fill, ..paint }, &[]);
        let step = self.brush_engine.end(device, queue).map(|tiles| Change::Pixels { set, tiles });
        self.sets[set].touch();
        if !mask && paint.channels[0] {
            let s = &mut self.sets[set];
            if let Some(layer) = s.layers.get_mut(s.selected) {
                layer.swatch.get_or_insert(self.primary);
            }
        }
        step
    }

    /// Pick up the colour and material under `pos`, as the stack shows them.
    fn pick_at(&mut self, pos: Pos2, rect: Rect) {
        let Some(hit) = self.activate_set_at(pos, rect) else { return };
        let (Some(mesh), Some(set)) = (&self.mesh, self.sets.get(self.active_set)) else { return };
        let uv = mesh.uv_at(&hit);
        let texel = |v: f32| ((v.rem_euclid(1.0) * set.size as f32) as u32).min(set.size - 1);
        let (x, y) = (texel(uv.x), texel(uv.y));
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        // In mask mode the picker takes the mask's grey, to paint more of it.
        if self.mask_mode
            && let Some(mask) = set.selected_layer().and_then(|l| l.mask.as_ref())
        {
            let g = texset::read_texel(device, queue, &mask.texture, x, y, 1)[0];
            self.primary = Color32::from_gray(g);
            self.brush.use_texture = false;
            return;
        }
        let [color, mat, _] = set.output_textures();
        let c = texset::read_texel(device, queue, color, x, y, 4);
        let m = texset::read_texel(device, queue, mat, x, y, 8);
        self.primary = Color32::from_rgb(c[0], c[1], c[2]);
        // Picking up a colour means painting with it.
        self.brush.use_texture = false;
        self.brush.rough = texset::f16_to_f32(m[0], m[1]);
        self.brush.metal = texset::f16_to_f32(m[2], m[3]);
        self.brush.height = texset::f16_to_f32(m[4], m[5]);
    }

    // ---------------------------------------------------------------- selections

    /// What a new pick does to the selection: Shift adds, Ctrl takes away, otherwise the
    /// brush bar's choice.
    fn select_combine(&self, shift: bool, ctrl: bool) -> Combine {
        if shift && ctrl {
            Combine::Intersect
        } else if shift {
            Combine::Add
        } else if ctrl {
            Combine::Remove
        } else {
            self.brush.select_combine
        }
    }

    /// A press with the Select tool. Returns whether it started a stroke (quick select).
    fn select_press(&mut self, pos: Pos2, rect: Rect, combine: Combine) -> bool {
        match self.brush.select_shape {
            Shape::Rectangle | Shape::Ellipse | Shape::Object => {
                self.marquee = Some((pos, pos, combine));
                false
            }
            Shape::Wand => {
                self.wand_at(pos, rect, combine);
                false
            }
            Shape::Quick => self.begin_quick(pos, rect, combine),
            Shape::Lasso => {
                self.lasso = Some(Lasso { shape: Shape::Lasso, combine, points: vec![pos], fixed: 1, live: Vec::new(), live_for: None, last_click: (0.0, pos) });
                false
            }
            Shape::Polygon | Shape::Magnetic => {
                self.lasso_click(pos, rect, combine);
                false
            }
        }
    }

    /// A click of a polygon or magnetic lasso: the first starts it, the next add a corner, and
    /// a click on the first corner (or a double click) closes it.
    fn lasso_click(&mut self, pos: Pos2, rect: Rect, combine: Combine) {
        let shape = self.brush.select_shape;
        let ppp = self.view.1;
        let now = self.now;
        let Some(l) = self.lasso.as_mut() else {
            self.lasso = Some(Lasso { shape, combine, points: vec![pos], fixed: 1, live: Vec::new(), live_for: None, last_click: (now, pos) });
            if shape == Shape::Magnetic {
                self.refresh_magnet(rect, ppp);
            }
            return;
        };
        let (when, was) = l.last_click;
        l.last_click = (now, pos);
        let closes = l.points.len() >= 3 && (pos.distance(l.points[0]) < 9.0 || (now - when < 0.4 && pos.distance(was) < 6.0));
        if closes {
            self.finish_lasso(rect, ppp);
            return;
        }
        if l.shape == Shape::Magnetic && !l.live.is_empty() {
            let live = std::mem::take(&mut l.live);
            l.points.extend(live.into_iter().skip(1));
        } else {
            l.points.push(pos);
        }
        l.fixed = l.points.len();
        l.live_for = None;
    }

    /// Work out how much each pixel of the view looks like an edge, for a magnetic lasso to
    /// follow: the shading, and where one piece of the model gives way to another or to the
    /// background. Again if the camera has moved since.
    fn refresh_magnet(&mut self, rect: Rect, ppp: f32) {
        let view = self.camera.projection(rect.width() / rect.height().max(1.0)) * self.camera.view();
        let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        if self.magnet.as_ref().is_some_and(|m| m.view == view && m.size == size) {
            return;
        }
        let Some(mesh) = &self.mesh else { return };
        let ids = crate::pick::triangle_buffer(mesh, view, size);
        let pieces = mesh.parts();
        let islands = mesh.uv_islands();
        // What a pixel shows: nothing, or a piece and its UV island, so a seam counts as an edge too.
        let shows: Vec<u32> = ids.iter().map(|&t| if t == crate::pick::NONE { 0 } else { 1 + pieces[t as usize].wrapping_mul(7919) ^ islands[t as usize].wrapping_mul(104729) }).collect();
        let params = self.frame_params(rect);
        self.renderer.sync(&self.rs.device, &self.sets, &[]);
        let rgba = self.renderer.render_offscreen(&self.rs, size, &params, Some(Color32::from_gray(128)));
        self.renderer.release_offscreen(&self.rs);
        let edge = selection::edge_strength(&rgba, &shows, size[0] as usize, size[1] as usize);
        self.magnet = Some(Magnet { edge, size, view });
    }

    /// Follow a lasso being drawn: a freehand one grows while the pen is down and closes when
    /// it lifts; a polygon or magnetic one takes Enter to close, Backspace to take back a corner
    /// and Esc to give up.
    fn lasso_frame(&mut self, ui: &egui::Ui, hover: Option<Pos2>, down: bool, rect: Rect, ppp: f32) {
        let (esc, enter, back) = ui.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Backspace)));
        if esc {
            self.lasso = None;
            return;
        }
        let Some(shape) = self.lasso.as_ref().map(|l| l.shape) else { return };
        match shape {
            Shape::Lasso => {
                if down {
                    if let (Some(h), Some(l)) = (hover, self.lasso.as_mut())
                        && l.points.last().is_none_or(|p| p.distance(h) > 2.0)
                    {
                        l.points.push(h);
                    }
                } else {
                    self.finish_lasso(rect, ppp);
                }
            }
            _ => {
                if enter {
                    self.finish_lasso(rect, ppp);
                    return;
                }
                if back
                    && let Some(l) = self.lasso.as_mut()
                {
                    if l.points.len() <= 1 {
                        self.lasso = None;
                        return;
                    }
                    // A magnetic corner takes its snapped line with it: back to the last one clicked.
                    l.points.pop();
                    if let Some(i) = l.points.iter().rposition(|p| *p == l.last_click.1) {
                        l.points.truncate(i + 1);
                    }
                    l.fixed = l.points.len();
                    l.live.clear();
                    l.live_for = None;
                }
                if shape == Shape::Magnetic {
                    self.refresh_magnet(rect, ppp);
                    self.magnet_follow(hover, rect, ppp);
                }
            }
        }
    }

    /// The magnetic line from the last click to the pointer.
    fn magnet_follow(&mut self, hover: Option<Pos2>, rect: Rect, ppp: f32) {
        let (Some(h), Some(m), Some(l)) = (hover, self.magnet.as_ref(), self.lasso.as_mut()) else { return };
        let px = |p: Pos2| {
            let v = (p - rect.min) * ppp;
            [v.x.round() as i32, v.y.round() as i32]
        };
        let to = px(h);
        if l.live_for == Some(to) {
            return;
        }
        l.live_for = Some(to);
        let from = l.points.last().copied().unwrap_or(h);
        let path = selection::snap_path(&m.edge, m.size[0] as usize, m.size[1] as usize, px(from), to, 48);
        l.live = path.into_iter().map(|p| rect.min + egui::vec2(p[0] as f32, p[1] as f32) / ppp).collect();
    }

    /// Close the lasso (a magnetic one snaps its last stretch back to the start) and select what
    /// it holds.
    fn finish_lasso(&mut self, rect: Rect, ppp: f32) {
        let Some(mut l) = self.lasso.take() else { return };
        if l.shape == Shape::Magnetic
            && let (Some(m), Some(&last), Some(&first)) = (self.magnet.as_ref(), l.points.last(), l.points.first())
        {
            let px = |p: Pos2| {
                let v = (p - rect.min) * ppp;
                [v.x.round() as i32, v.y.round() as i32]
            };
            let path = selection::snap_path(&m.edge, m.size[0] as usize, m.size[1] as usize, px(last), px(first), 48);
            l.points.extend(path.into_iter().skip(1).map(|p| rect.min + egui::vec2(p[0] as f32, p[1] as f32) / ppp));
        }
        if l.points.len() < 3 {
            // A click that went nowhere lets go of the selection, as the marquee does.
            if l.combine == Combine::New {
                self.deselect();
            }
            return;
        }
        let pts: Vec<[f32; 2]> = l.points.iter().map(|p| [(p.x - rect.min.x) * ppp, (p.y - rect.min.y) * ppp]).collect();
        let step = 2.0;
        // A strip a little taller than its step, so neighbours overlap and never leave a seam.
        let height = step * 2.0;
        let dabs: Vec<Dab> = selection::polygon_spans(&pts, step)
            .into_iter()
            .map(|s| Dab { center: [(s.x0 + s.x1) * 0.5, s.y], axis: [1.0, 0.0], radius: height * 0.5, squash: (s.x1 - s.x0) / height, strength: 1.0, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] })
            .collect();
        let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        let cam = self.brush_view(rect, size);
        self.select_by_dabs(&dabs, true, l.combine, &cam);
    }

    /// Follow a rectangle, ellipse or object box being dragged, and select with it once let go.
    fn marquee_frame(&mut self, hover: Option<Pos2>, down: bool, rect: Rect, ppp: f32, cam: &brush::View) {
        let Some((from, to, combine)) = self.marquee else { return };
        if down {
            let to = hover.unwrap_or(to);
            self.marquee = Some((from, to, combine));
            return;
        }
        self.marquee = None;
        let r = Rect::from_two_pos(from, to);
        let object = self.brush.select_shape == Shape::Object;
        if r.width() < 3.0 && r.height() < 3.0 {
            if object {
                // A tap picks the piece under it.
                self.object_select(&[], from, rect, combine);
            } else if combine == Combine::New {
                // A click without a drag lets go of the selection, as in other painting apps.
                self.deselect();
            }
            return;
        }
        if object {
            let seeds = self.visible_in(r, rect, ppp);
            self.object_select(&seeds, from, rect, combine);
            return;
        }
        let (w, h) = (r.width() * ppp, r.height() * ppp);
        let c = (r.center() - rect.min) * ppp;
        let dab = Dab { center: [c.x, c.y], axis: [1.0, 0.0], radius: (h * 0.5).max(1.0), squash: w / h.max(1.0), strength: 1.0, flow: 1.0, turn: [1.0, 0.0], _pad: [0.0; 2] };
        self.select_by_dabs(&[dab], self.brush.select_shape == Shape::Rectangle, combine, cam);
    }

    /// Select what `dabs` (rectangles or ellipses in view pixels) cover on the model, as every
    /// material's selection, as one undo step.
    fn select_by_dabs(&mut self, dabs: &[Dab], square: bool, combine: Combine, cam: &brush::View) {
        let paint = brush::Paint {
            mode: brush::Mode::Paint,
            colour: [1.0; 3],
            material: [0.5; 3],
            channels: [true; 4],
            glow: None,
            alpha: None,
            coat: None,
            sheen: None,
            subsurface: None,
            aniso: None,
            transmission: None,
            hardness: 0.98,
            fill_opacity: 1.0,
            texture: None,
            stamped: false,
            grain: None,
            decal: false,
            square,
            source: None,
            smear: false,
            blur: None,
            gradient: None,
            mirror: None,
        };
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        self.brush_engine.set_selection(None);
        let mut shapes = Vec::new();
        for i in 0..self.sets.len() {
            let Some(draw) = self.renderer.mesh_draw(i) else { continue };
            if draw.ranges.is_empty() {
                continue;
            }
            let scratch = Mask::black(device, queue, self.sets[i].size);
            self.brush_engine.begin(device, queue, brush::Target::Mask(&scratch));
            self.brush_engine.paint(device, queue, &draw, cam, &paint, dabs);
            self.brush_engine.end(device, queue);
            let (_, px) = scratch.read_rgba(device, queue);
            shapes.push((i, px.chunks_exact(4).map(|c| c[0]).collect()));
        }
        self.commit_selection(shapes, combine);
    }

    /// Select whole pieces of the model: the units the Object select is set to that the `seeds`
    /// (triangles) are in, or with none, the one under `at`. A colour ID takes every part the
    /// bake gave that ID, on the material under `at`.
    fn object_select(&mut self, seeds: &[u32], at: Pos2, rect: Rect, combine: Combine) {
        let hit = self.pick(at, rect);
        if seeds.is_empty() && hit.is_none() {
            if combine == Combine::New {
                self.deselect();
            }
            return;
        }
        let unit = self.brush.select_unit;
        if unit == selection::Unit::ColourId {
            let Some(hit) = hit else { return };
            let Some(mesh) = &self.mesh else { return };
            let set = mesh.material_of(hit.triangle);
            let Some(s) = self.sets.get(set) else { return };
            let Some(bakes) = s.bakes.as_ref() else {
                self.toast = Some(("Colour IDs come from a bake. Bake from a high-poly model in the UV workspace first.".into(), self.now));
                return;
            };
            let uv = mesh.uv_at(&hit);
            let n = bakes.size as usize;
            let (x, y) = ((uv.x.rem_euclid(1.0) * n as f32) as usize, (uv.y.rem_euclid(1.0) * n as f32) as usize);
            let id = bakes.ids[y.min(n - 1) * n + x.min(n - 1)];
            if id == highpoly::NO_ID {
                self.toast = Some(("No colour ID there. Bake again from Mesh maps in the UV workspace.".into(), self.now));
                return;
            }
            let shape = selection::from_ids(&bakes.ids, id);
            self.active_set = set;
            self.commit_selection(vec![(set, shape)], combine);
            return;
        }
        let reach = match unit {
            selection::Unit::Part => Reach::Part,
            selection::Unit::Island => Reach::All,
            _ => Reach::Face,
        };
        let seeds: Vec<usize> = if seeds.is_empty() { hit.iter().map(|h| h.triangle).collect() } else { seeds.iter().map(|&t| t as usize).collect() };
        let members = self.unit_members(&seeds, reach);
        let Some(mesh) = &self.mesh else { return };
        let mut by_set: Vec<Vec<[[f32; 2]; 3]>> = vec![Vec::new(); self.sets.len()];
        for (t, _) in members.iter().enumerate().filter(|(_, m)| **m) {
            let set = mesh.material_of(t);
            if let Some(list) = by_set.get_mut(set) {
                let idx = &mesh.indices[t * 3..t * 3 + 3];
                list.push([0, 1, 2].map(|k| mesh.vertices[idx[k] as usize].uv));
            }
        }
        let shapes: Vec<(usize, Vec<u8>)> = by_set
            .into_iter()
            .enumerate()
            .filter(|(_, l)| !l.is_empty())
            .map(|(i, l)| (i, selection::triangles_mask(l.into_iter(), self.sets[i].size as usize)))
            .collect();
        if let Some(first) = shapes.first() {
            self.active_set = first.0;
        }
        self.commit_selection(shapes, combine);
    }

    /// Select the colour under `pos`: the area of it joined to there, or with Contiguous off,
    /// everywhere it's found on that material.
    fn wand_at(&mut self, pos: Pos2, rect: Rect, combine: Combine) {
        let Some(hit) = self.activate_set_at(pos, rect) else {
            if combine == Combine::New {
                self.deselect();
            }
            return;
        };
        let (Some(mesh), Some(set)) = (&self.mesh, self.sets.get(self.active_set)) else { return };
        let uv = mesh.uv_at(&hit);
        let size = set.size as usize;
        let texel = |v: f32| ((v.rem_euclid(1.0) * size as f32) as usize).min(size - 1);
        let at = texel(uv.y) * size + texel(uv.x);
        let (_, colours) = texset::read_level(&self.rs.device, &self.rs.queue, set.output_textures()[0], 0, 4);
        let reference = [colours[at * 4], colours[at * 4 + 1], colours[at * 4 + 2]];
        let shape = selection::similar(&colours, size, &[at], reference, self.brush.similarity, self.brush.contiguous);
        self.commit_selection(vec![(self.active_set, shape)], combine);
    }

    /// Start a quick select stroke: it paints a map of its own, and grows from there once let go.
    fn begin_quick(&mut self, pos: Pos2, rect: Rect, combine: Combine) -> bool {
        if self.sets.len() > 1 {
            self.activate_set_at(pos, rect);
        }
        let set = self.active_set;
        if set >= self.sets.len() {
            return false;
        }
        let scratch = Rc::new(Mask::black(&self.rs.device, &self.rs.queue, self.sets[set].size));
        self.brush_engine.set_selection(None);
        self.brush_engine.begin(&self.rs.device, &self.rs.queue, brush::Target::Mask(&scratch));
        let paint = brush::Paint { mode: brush::Mode::Paint, colour: [1.0; 3], texture: None, grain: None, stamped: false, decal: false, square: false, ..self.paint_values() };
        let pressure = self.pressure();
        let jitter = brush_tip::Jitter::new((self.now * 1000.0) as u32 ^ (pos.x.to_bits() >> 3));
        self.stroke = Some(StrokeState { set, mask: true, paint, last: pos, next: 0.0, pressure, only: None, finding_face: false, jitter, heading: Vec2::ZERO, lazy: pos, pointer: pos, across: None, siblings: Vec::new() });
        self.quick = Some((set, scratch, combine));
        true
    }

    /// Grow a finished quick select stroke out over the colours like the ones it covered.
    fn finish_quick(&mut self, set: usize, scratch: &Mask, combine: Combine) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let (size, px) = scratch.read_rgba(device, queue);
        let seeds: Vec<usize> = px.chunks_exact(4).enumerate().filter(|(_, c)| c[0] > 20).map(|(i, _)| i).collect();
        let Some(s) = self.sets.get(set) else { return };
        if seeds.is_empty() {
            return;
        }
        let (_, colours) = texset::read_level(device, queue, s.output_textures()[0], 0, 4);
        let reference = selection::average(&colours, &seeds);
        let shape = selection::similar(&colours, size as usize, &seeds, reference, self.brush.similarity, true);
        self.commit_selection(vec![(set, shape)], combine);
    }

    /// Lay new shapes (per texture set) onto the selection as one undo step, feathered. Sets
    /// with no shape count as having picked nothing. If nothing is left selected anywhere,
    /// there's no selection at all and painting reaches everywhere again.
    fn commit_selection(&mut self, shapes: Vec<(usize, Vec<u8>)>, combine: Combine) {
        let mut by_set: Vec<Option<Vec<u8>>> = vec![None; self.sets.len()];
        for (i, mut s) in shapes {
            let Some(size) = self.sets.get(i).map(|set| set.size as usize) else { continue };
            selection::feather(&mut s, size, self.brush.feather);
            if let Some(slot) = by_set.get_mut(i) {
                *slot = Some(s);
            }
        }
        let results: Vec<Option<Vec<u8>>> = self
            .sets
            .iter()
            .zip(&by_set)
            .map(|(set, shape)| {
                let base = set.selection.as_ref().map(|s| s.bytes.as_slice());
                let size = set.size as usize;
                match (shape, combine, base) {
                    // Adding or taking away nothing leaves a selection as it is.
                    (None, Combine::Add | Combine::Remove, Some(_)) => None,
                    (None, _, _) => Some(selection::combine(base, &vec![0; size * size], combine)),
                    (Some(s), _, _) => Some(selection::combine(base, s, combine)),
                }
            })
            .collect();
        let empty = results.iter().zip(&self.sets).all(|(r, set)| match r {
            Some(b) => b.iter().all(|&v| v < 8),
            None => set.selection.as_ref().is_none_or(Selection::is_empty),
        });
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let mut steps = Vec::new();
        for (i, r) in results.into_iter().enumerate() {
            let new = match r {
                _ if empty => None,
                Some(mut b) => {
                    if let Some(padding) = self.sets[i].padding_map(device, queue) {
                        selection::pad(&mut b, &padding, self.sets[i].size as usize);
                    }
                    Some(Selection::upload(device, queue, b))
                }
                None => continue,
            };
            if new.is_none() && self.sets[i].selection.is_none() {
                continue;
            }
            let before = std::mem::replace(&mut self.sets[i].selection, new);
            steps.push(Change::Selection { set: i, before });
        }
        if !steps.is_empty() {
            self.history.push(Change::Group(steps));
        }
    }

    fn deselect(&mut self) {
        let steps: Vec<Change> = self
            .sets
            .iter_mut()
            .enumerate()
            .filter_map(|(i, s)| s.selection.take().map(|before| Change::Selection { set: i, before: Some(before) }))
            .collect();
        if !steps.is_empty() {
            self.history.push(Change::Group(steps));
        }
    }

    fn select_all(&mut self) {
        let shapes = self.sets.iter().enumerate().map(|(i, s)| (i, vec![255u8; (s.size * s.size) as usize])).collect();
        let feather = std::mem::take(&mut self.brush.feather);
        self.commit_selection(shapes, Combine::New);
        self.brush.feather = feather;
    }

    fn invert_selection(&mut self) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let mut steps = Vec::new();
        for (i, s) in self.sets.iter_mut().enumerate() {
            let inverted = match &s.selection {
                Some(sel) => sel.bytes.iter().map(|&v| 255 - v).collect(),
                // Elsewhere everything was selected, so now nothing is.
                None => vec![0u8; (s.size * s.size) as usize],
            };
            let before = s.selection.replace(Selection::upload(device, queue, inverted));
            steps.push(Change::Selection { set: i, before });
        }
        self.history.push(Change::Group(steps));
    }

    /// Bake occlusion, curvature, thickness and normals for every material.
    fn bake_maps(&mut self) {
        self.bake_then(None);
    }

    /// Start baking every set's mesh maps, on the GPU and then a worker, so the screen never
    /// waits for them; `then` runs once they're in (with others waiting, if a bake's already on
    /// its way).
    fn bake_then(&mut self, then: Option<Box<dyn FnOnce(&mut UmberApp)>>) {
        if let Some(b) = &mut self.baking
            && b.generation == self.mesh_generation
        {
            b.then.extend(then);
            return;
        }
        let kit = match (&self.bake_kit, self.bake_kit_coming.take()) {
            (Some(kit), _) => kit.clone(),
            (None, coming) => {
                let kit = std::sync::Arc::new(coming.and_then(|rx| rx.recv().ok()).unwrap_or_else(|| bake::Kit::new(&self.rs.device)));
                self.bake_kit = Some(kit.clone());
                kit
            }
        };
        let Some(mesh) = self.mesh.as_ref() else { return };
        let started = std::time::Instant::now();
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let mut jobs = Vec::new();
        for i in 0..self.sets.len() {
            let Some(draw) = self.renderer.mesh_draw(i) else { continue };
            if draw.ranges.is_empty() {
                continue;
            }
            let (lo, hi) = mesh.bounds();
            let high = self.high_poly.as_deref().map(|h| bake::FromHigh {
                model: &h.model,
                vertices: &h.vertices,
                indices: &h.indices,
                reach: (hi - lo).length() * self.high_reach,
                cage: self.high_cage.as_ref().map(|c| &*c.1).filter(|c| highpoly::cage_fits(mesh, c)),
                rays: self.high_rays,
            });
            let size = self.sets[i].size;
            jobs.push((i, size, bake::start(&kit, device, queue, mesh, draw.vertices, draw.indices, &draw.ranges, self.sets[i].padding_texture(), size, high)));
        }
        self.baking = Some(Baking { generation: self.mesh_generation, started, jobs, then: then.into_iter().collect() });
    }

    /// Move a bake along, and once it's in, give each set its maps and do what waited on them.
    /// A bake for a mesh or texture size that's since changed is let go.
    fn poll_baking(&mut self) {
        let Some(b) = &mut self.baking else { return };
        if b.generation != self.mesh_generation {
            self.baking = None;
            return;
        }
        self.ctx.request_repaint();
        let mut all = true;
        for (_, _, job) in &mut b.jobs {
            all &= job.poll(&self.rs.device, &self.rs.queue);
        }
        if !all {
            return;
        }
        let Some(b) = self.baking.take() else { return };
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        for (i, size, job) in b.jobs {
            let bakes = job.finish(device, queue);
            if let Some(set) = self.sets.get_mut(i).filter(|s| s.size == size) {
                set.bakes = Some(Rc::new(bakes));
                set.touch();
            }
        }
        // Smart masks read the bakes, so they're worked out again from the new ones.
        for i in 0..self.sets.len() {
            self.refresh_smart_set(i);
        }
        log::info!("baked mesh maps in {:.2}s", b.started.elapsed().as_secs_f32());
        let missed = self.sets.iter().filter_map(|s| s.bakes.as_ref()?.high.as_ref().map(|h| h.missed)).fold(0.0f32, f32::max);
        let text = match &self.high_poly {
            Some(_) if missed > 0.02 => format!(
                "Baked from {}, but {:.0}% of the model found nothing of it within reach: raise Reach in Mesh maps, or check the two line up.",
                self.high_poly.as_ref().map(|h| h.model.name()).unwrap_or_default(),
                missed * 100.0
            ),
            Some(h) => format!("Baked the normal map, occlusion, curvature and thickness from {}.", h.model.name()),
            None => "Baked occlusion, curvature and thickness. A layer's mask can come from them: From… beside Mask.".into(),
        };
        self.toast = Some((text, self.now));
        for then in b.then {
            then(self);
        }
    }

    // ---------------------------------------------------------------- update the model

    /// Ask for a changed version of the model (a new bevel, UVs moved in Blender), then read
    /// it and match it to this one on a worker; [`Self::poll_remodeling`] puts it in with the
    /// paint carried over.
    fn update_model_dialog(&mut self) {
        if let Some(why) = self.unavailable(Cmd::UpdateModel) {
            self.toast = Some((why, self.now));
            return;
        }
        let start = self.model_path.as_ref().and_then(|p| p.parent().map(Path::to_owned)).or_else(|| self.start_folder());
        let mut dialog = self.dialog().set_title("Update to which version of the model?").add_filter("3D model", mesh::SUPPORTED_EXTENSIONS);
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        // Captures preset the file, since the dialog would open on the real desktop.
        let path = std::env::var_os("UMBER_UPDATE_MODEL_FILE").map(PathBuf::from).or_else(|| dialog.pick_file());
        if let Some(path) = path {
            self.start_remodel(path);
        }
    }

    fn start_remodel(&mut self, path: PathBuf) {
        let Some(old) = self.mesh.as_deref().cloned() else { return };
        // Whatever the file holds now is what's being brought in.
        if let Some(watch) = self.model_watch.as_mut().filter(|w| w.path() == path) {
            watch.acknowledge();
        }
        let sizes: Vec<u32> = self.sets.iter().map(|s| s.size).collect();
        let (progress, total) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let (p, done, all) = (path.clone(), progress.clone(), total.clone());
        let spawned = std::thread::Builder::new().name("update model".into()).spawn(move || {
            let started = std::time::Instant::now();
            let result = mesh::load(&p).map_err(|e| format!("{e:#}")).and_then(|new| {
                if !new.has_uvs {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    return Err(format!("{name} has no UVs, so the paint has nowhere to go. Unwrap it in Blender first, or open it on its own and use Auto."));
                }
                let tris = new.triangle_count();
                let r = remodel::remodel(&old, new, &sizes, &done, &all);
                log::info!("matched {} ({tris} triangles) to the old model in {:.2}s", p.display(), started.elapsed().as_secs_f32());
                Ok(r)
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            self.toast = Some((format!("Couldn't start updating the model: {e}"), self.now));
            return;
        }
        self.remodeling = Some(Remodeling {
            path,
            document: self.document,
            generation: self.mesh_generation,
            progress,
            total,
            result: rx,
            started: std::time::Instant::now(),
        });
    }

    /// Put the new version of the model in once its worker has matched it.
    fn poll_remodeling(&mut self) {
        let Some(job) = &self.remodeling else { return };
        if job.document != self.document {
            self.remodeling = None;
            return;
        }
        let result = match job.result.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("the update stopped part way".into()),
        };
        let Some(job) = self.remodeling.take() else { return };
        if job.generation != self.mesh_generation {
            self.toast = Some(("The UVs changed while the new version was being matched, so it wasn't put in. Update the model again to bring it in.".into(), self.now));
            return;
        }
        match result {
            Ok(done) => self.apply_remodel(&job.path, done, job.started),
            Err(e) => {
                log::error!("{e}");
                self.toast = Some((format!("Couldn't update the model: {e}"), self.now));
            }
        }
    }

    /// Swap the model for its new version: each material's stack carries on, every layer's
    /// paint and mask fetched texel by texel from where it was, in one undo step. Mesh maps
    /// that were baked are baked again.
    fn apply_remodel(&mut self, path: &Path, done: remodel::Remodeled, started: std::time::Instant) {
        if self.decal.is_some() {
            self.set_down_decal();
        }
        self.end_stroke();
        self.record_stack_changes();
        let Some(old_name) = self.mesh.as_ref().map(|m| m.name.clone()) else { return };
        let mut mesh = done.mesh;
        // It's the same model, so it keeps its name (and with it the names of exported files).
        mesh.name = old_name;
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let (mut covered, mut found) = (0usize, 0usize);
        let mut fresh = Vec::new();
        let mut sets = Vec::with_capacity(mesh.materials.len());
        for (material, lookup) in mesh.materials.iter().zip(&done.lookups) {
            if let Some((l, src)) = lookup.as_ref().and_then(|l| Some((l, self.sets.get(l.source)?))) {
                let layers = self.compositor.transfer_by_lookup(device, queue, src, l);
                let mut set = self.compositor.set_with(device, material.name.clone(), layers, src.selected, l.size);
                set.baked_ao = src.baked_ao;
                set.glass = src.glass;
                if let Some(n) = self.export_sizes.get(&src.name).copied() {
                    self.export_sizes.entry(material.name.clone()).or_insert(n);
                }
                covered += l.covered;
                found += l.found;
                sets.push(set);
                continue;
            }
            // Nothing of the old model under it: a part that's all new, set up as opening does.
            fresh.push(material.name.clone());
            let mut set = self.compositor.new_set(device, queue, material, texset::size());
            if !set.layers.iter().any(|l| l.kind == LayerKind::Paint) {
                set.layers.push(Layer::paint(device, "Paint layer 1", set.size));
                set.selected = set.layers.len() - 1;
                set.committed = set.layers.clone();
            }
            sets.push(set);
        }
        let used: Vec<usize> = done.lookups.iter().flatten().map(|l| l.source).collect();
        let dropped: Vec<String> = self.sets.iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, s)| s.name.clone()).collect();
        let rebake = self.sets.iter().any(|s| s.bakes.is_some()) || self.high_poly.is_some();
        let old_sets = std::mem::replace(&mut self.sets, sets);
        let Some(old) = self.mesh.replace(Arc::new(mesh)).map(Arc::unwrap_or_clone) else { return };
        self.check_uv_trouble();
        self.forget_triangle_picks();
        // The whole list of sets swaps back on undo, since the materials may not line up.
        self.history.push_as("Updated the model", Change::Mesh { mesh: Box::new(old), stacks: Vec::new(), by_hand: false, tail: old_sets });
        self.keep_pins(false);
        self.mesh_to_gpu(false, false);
        self.model_path = Some(path.to_owned());
        log::info!("updated the model to {} in {:.2}s, {found} of {covered} texels found paint", path.display(), started.elapsed().as_secs_f32());

        let file = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let share = if covered == 0 { 1.0 } else { found as f32 / covered as f32 };
        let mut text = if share >= 0.995 {
            format!("Updated to {file}: the paint followed onto all of it.")
        } else {
            format!("Updated to {file}: the paint followed onto {} of it. The rest is new, or moved too far to match, so it's left for you to paint.", pct(share))
        };
        match fresh.len() {
            0 => {}
            1 => text += &format!(" {} is new: it starts with an empty paint layer.", fresh[0]),
            _ => text += &format!(" {} are new: each starts with an empty paint layer.", fresh.join(", ")),
        }
        match dropped.len() {
            0 => {}
            1 => text += &format!(" {} isn't in the new version, so its paint isn't either.", dropped[0]),
            _ => text += &format!(" {} aren't in the new version, so their paint isn't either.", dropped.join(", ")),
        }
        text += " Ctrl+Z puts the old model back.";
        if rebake {
            self.toast = Some((format!("{text} Baking the mesh maps again…"), self.now));
            self.bake_then(Some(Box::new(move |app: &mut UmberApp| {
                app.toast = Some((format!("{text} The mesh maps are baked again."), app.now));
            })));
        } else {
            self.toast = Some((text, self.now));
        }
    }

    /// Let go of anything kept by triangle number, after the model's triangles changed.
    fn forget_triangle_picks(&mut self) {
        self.pinned.clear();
        self.picked_islands.clear();
        self.picked_first = None;
        self.uv_picked.clear();
        self.uv_drag = None;
        self.uv_box = None;
        self.restack.clear();
        self.unstacking.clear();
        self.active_set = self.active_set.min(self.sets.len().saturating_sub(1));
    }

    /// Ask for a high-poly model, then read it on a worker thread and bake from it.
    fn choose_high_poly(&mut self) {
        let start = self.high_poly.as_ref().and_then(|h| h.model.path.parent().map(Path::to_owned)).or_else(|| self.tips.last_folder().map(Path::to_owned));
        let mut dialog = self.dialog().set_title("Bake from which high-poly model?").add_filter("3D model", mesh::SUPPORTED_EXTENSIONS);
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        // Captures preset the file, since the dialog would open on the real desktop.
        let path = std::env::var_os("UMBER_HIGHPOLY_FILE").map(PathBuf::from).or_else(|| dialog.pick_file());
        if let Some(path) = path {
            self.load_high_poly(path, true);
        }
    }

    fn load_high_poly(&mut self, path: PathBuf, then_bake: bool) {
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let r = HighPoly::load(&p).map_err(|e| format!("{e:#}"));
            if let Ok(h) = &r {
                log::info!("read high-poly {} ({} triangles) in {:.2}s", p.display(), h.mesh.triangle_count(), started.elapsed().as_secs_f32());
            }
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.high_loading = Some((path, rx, then_bake));
    }

    /// A high-poly model finished reading: put it on the GPU, and bake if that was asked for.
    fn poll_high_poly(&mut self, ctx: &egui::Context) {
        let Some((path, rx, then_bake)) = &self.high_loading else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("the reader stopped".into()),
        };
        let (path, then_bake) = (path.clone(), *then_bake);
        self.high_loading = None;
        match result {
            Ok(model) => {
                let device = &self.rs.device;
                use wgpu::util::DeviceExt;
                let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("high-poly vertices"),
                    contents: bytemuck::cast_slice(&model.mesh.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("high-poly indices"),
                    contents: bytemuck::cast_slice(&model.mesh.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
                self.high_poly = Some(Rc::new(HighGpu { model, vertices, indices }));
                if then_bake {
                    self.bake_maps();
                }
            }
            Err(e) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.toast = Some((format!("Couldn't read {name} as a high-poly model: {e}"), self.now));
            }
        }
    }

    /// Read a cage for the high-poly bake: this model with its vertices pushed out, the same
    /// triangles in the same order.
    fn read_cage(&self, path: &Path) -> Result<(PathBuf, Rc<Mesh>), String> {
        let cage = mesh::load_with(path, false).map_err(|e| format!("{e:#}"))?;
        if let Some(m) = &self.mesh
            && !highpoly::cage_fits(m, &cage)
        {
            return Err(format!(
                "it has {} triangles and the model has {}. A cage is the model with its vertices pushed out: the same triangles in the same order",
                fmt_count(cage.triangle_count()),
                fmt_count(m.triangle_count())
            ));
        }
        Ok((path.to_path_buf(), Rc::new(cage)))
    }

    fn choose_cage(&mut self) {
        let start = self.high_poly.as_ref().and_then(|h| h.model.path.parent().map(Path::to_owned));
        let mut dialog = self.dialog().set_title("Which model is the cage?").add_filter("3D model", mesh::SUPPORTED_EXTENSIONS);
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        // Captures preset the file, since the dialog would open on the real desktop.
        let Some(path) = std::env::var_os("UMBER_CAGE_FILE").map(PathBuf::from).or_else(|| dialog.pick_file()) else { return };
        match self.read_cage(&path) {
            Ok(cage) => {
                self.high_cage = Some(cage);
                self.bake_maps();
            }
            Err(e) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.toast = Some((format!("Can't use {name} as a cage: {e}"), self.now));
            }
        }
    }

    /// The selected layer gets a mask from the model's shape: its edges, crevices or thin
    /// parts. Bakes first if there's nothing baked yet.
    fn mask_from_bake(&mut self, from: bake::MaskFrom) {
        self.mask_from_recipe(smart_mask::MaskRecipe::new(from));
    }

    /// The selected layer gets a smart mask made by `recipe`: see [`Self::mask_from_bake`].
    fn mask_from_recipe(&mut self, recipe: smart_mask::MaskRecipe) {
        if self.sets.get(self.active_set).is_some_and(|s| s.bakes.is_none()) {
            // Once baked, on the layer chosen now (if it still is).
            let (set, layer) = (self.active_set, self.sets[self.active_set].selected);
            self.bake_then(Some(Box::new(move |app: &mut UmberApp| {
                if app.active_set == set && app.sets.get(set).is_some_and(|s| s.selected == layer && s.bakes.is_some()) {
                    app.mask_from_recipe(recipe);
                }
            })));
            return;
        }
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let Some(bakes) = set.bakes.clone() else { return };
        let size = set.size;
        let Some(layer) = set.layers.get_mut(set.selected) else { return };
        // Kept as a recipe, so its sliders can change it later (see smart_mask.rs).
        let made = recipe.evaluate(&bakes.inputs());
        layer.mask = Some(Rc::new(Mask::upload_grey(device, queue, size, &made)));
        layer.smart = Some(smart_mask::SmartMask { recipe, last: Some(Rc::new(made)) });
        layer.mask_invert = false;
        set.touch();
    }

    /// Work out the smart mask of layer `index` in texture set `set` again from its recipe,
    /// keeping what's been painted on the mask.
    fn refresh_smart(&mut self, set: usize, index: usize) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(s) = self.sets.get_mut(set) else { return };
        let Some(bakes) = s.bakes.clone() else { return };
        let size = s.size;
        let Some(layer) = s.layers.get_mut(index) else { return };
        let (Some(sm), Some(mask)) = (layer.smart.as_mut(), layer.mask.clone()) else { return };
        let generated = sm.recipe.evaluate(&bakes.inputs());
        let (_, current) = texset::read_level(device, queue, &mask.texture, 0, 1);
        // With nothing known of the last result (a project just opened), what's there is the
        // recipe's own unless it differs a lot.
        let made = match &sm.last {
            Some(last) => smart_mask::with_paint(&generated, last, &current),
            None => smart_mask::with_paint(&generated, &generated, &current),
        };
        layer.mask = Some(Rc::new(Mask::upload_grey(device, queue, size, &made)));
        sm.last = Some(Rc::new(generated));
        s.touch();
    }

    /// Make the stack changes since the last step one undo step, the tiles of a joined UDIM
    /// material following the one that changed (see [`tiles::mirror`]).
    fn record_stack_changes(&mut self) {
        self.mirror_tiles();
        self.history.record_stack_changes(&mut self.sets);
    }

    /// [`Self::record_stack_changes`], under a name of its own for the step.
    fn record_stack_named(&mut self, label: String) {
        self.mirror_tiles();
        self.history.record_stack_named(&mut self.sets, label);
    }

    /// Bring the other tiles of any joined material whose stack changed into line with it.
    fn mirror_tiles(&mut self) {
        if !self.sets.iter().any(|s| s.joined) {
            return;
        }
        // The same layer is chosen in every tile.
        let selected = self.sets.get(self.active_set).map_or(0, |s| s.selected);
        for g in tiles::group(&self.sets, self.active_set) {
            if let Some(set) = self.sets.get_mut(g) {
                set.selected = selected.min(set.layers.len().saturating_sub(1));
            }
        }
        for from in tiles::changed(&self.sets, self.active_set) {
            let stale = tiles::mirror(&mut self.sets, from, &self.rs.device, &self.rs.queue);
            for (set, layer) in stale {
                self.refresh_smart(set, layer);
            }
        }
    }

    /// Work out every smart mask of a texture set again (its bakes are new).
    fn refresh_smart_set(&mut self, set: usize) {
        let layers: Vec<usize> = self.sets.get(set).map(|s| s.layers.iter().enumerate().filter(|(_, l)| l.smart.is_some()).map(|(i, _)| i).collect()).unwrap_or_default();
        for i in layers {
            self.refresh_smart(set, i);
        }
    }

    /// Once a frame: redo a smart mask whose sliders moved, at most every tenth of a second
    /// while a slider is held, and at once when it's let go.
    fn step_smart_refresh(&mut self) {
        let Some((set, index)) = self.smart_dirty else { return };
        let held = self.ctx.input(|i| i.pointer.any_down());
        if held && self.now - self.smart_last < 0.1 {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        self.smart_dirty = None;
        self.smart_last = self.now;
        self.refresh_smart(set, index);
    }

    /// The colour ID under `pos` on the model, in the selected material's bakes.
    fn id_at(&self, pos: Pos2, rect: Rect) -> Option<u16> {
        let hit = self.pick(pos, rect)?;
        let mesh = self.mesh.as_ref()?;
        if mesh.material_of(hit.triangle) != self.active_set {
            return None;
        }
        let uv = mesh.uv_at(&hit);
        let bakes = self.sets.get(self.active_set)?.bakes.as_ref()?;
        let n = bakes.size as usize;
        let (x, y) = ((uv.x.rem_euclid(1.0) * n as f32) as usize, (uv.y.rem_euclid(1.0) * n as f32) as usize);
        Some(bakes.ids[y.min(n - 1) * n + x.min(n - 1)]).filter(|&id| id != highpoly::NO_ID)
    }

    /// While picking a colour ID: a mask of the part under the pointer, made again only when
    /// the pointer moves onto another part.
    fn update_id_preview(&mut self, hover: Option<Pos2>, rect: Rect) {
        if !self.picking_id {
            self.id_preview = None;
            return;
        }
        let Some(id) = hover.and_then(|p| self.id_at(p, rect)) else {
            self.id_preview = None;
            return;
        };
        if self.id_preview.as_ref().is_some_and(|(i, _)| *i == id) {
            return;
        }
        let Some(set) = self.sets.get(self.active_set) else { return };
        let Some(bakes) = &set.bakes else { return };
        let rgba: Vec<u8> = bakes.ids.iter().flat_map(|&v| if v == id { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
        let mask = Mask::upload(&self.rs.device, &self.rs.queue, set.size, &rgba);
        self.id_preview = Some((id, Rc::new(mask)));
    }

    /// The selected layer gets a mask that shows it wherever the colour ID is the same as at
    /// `pos` on the model.
    fn mask_from_id_at(&mut self, pos: Pos2, rect: Rect) {
        self.id_preview = None;
        let Some(hit) = self.pick(pos, rect) else {
            self.toast = Some(("That missed the model. Colour ID… in From… to try again.".into(), self.now));
            return;
        };
        let Some(mesh) = &self.mesh else { return };
        if mesh.material_of(hit.triangle) != self.active_set {
            self.toast = Some(("That's on another material. Pick it in Layers first, then try again.".into(), self.now));
            return;
        }
        let uv = mesh.uv_at(&hit);
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let Some(bakes) = set.bakes.clone() else { return };
        let n = bakes.size as usize;
        let (x, y) = ((uv.x.rem_euclid(1.0) * n as f32) as usize, (uv.y.rem_euclid(1.0) * n as f32) as usize);
        let id = bakes.ids[y.min(n - 1) * n + x.min(n - 1)];
        if id == highpoly::NO_ID {
            self.toast = Some(("No colour ID there. Bake again from Mesh maps in the UV workspace.".into(), self.now));
            return;
        }
        let size = set.size;
        let Some(layer) = set.layers.get_mut(set.selected) else { return };
        let rgba: Vec<u8> = bakes.ids.iter().flat_map(|&v| if v == id { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
        layer.mask = Some(Rc::new(Mask::upload(device, queue, size, &rgba)));
        layer.mask_invert = false;
        set.touch();
        let [r, g, b] = highpoly::id_colour(id);
        let share = bakes.ids.iter().filter(|&&v| v == id).count() as f32 / bakes.ids.iter().filter(|&&v| v != highpoly::NO_ID).count().max(1) as f32;
        log::info!("mask from colour ID {id} (#{r:02x}{g:02x}{b:02x}), {:.0}% of the material", share * 100.0);
        self.toast = Some((format!("Masked to that part ({} of the material).", pct(share)), self.now));
    }

    /// Start keeping the selected folder (or the selected layer's smart mask) as a smart
    /// material (or mask) of your own: asks for a name first, and says what it leaves out.
    fn begin_save_smart(&mut self, kind: smart_recipe::Kind) {
        let Some(s) = self.sets.get(self.active_set) else { return };
        let Some(layer) = s.layers.get(s.selected) else { return };
        let made = match kind {
            smart_recipe::Kind::Material => {
                let unit = texset::stack_units(&s.layers).into_iter().find(|u| u.contains(&s.selected));
                let name = unit.and_then(|u| s.layers.get(u.end - 1)).map_or(layer.name.clone(), |l| l.name.clone());
                smart_recipe::recipe_from_stack(&name, &s.layers, s.selected)
            }
            smart_recipe::Kind::Mask => {
                let name = layer.smart.as_ref().map_or_else(|| "Smart mask".to_owned(), |sm| format!("{} mask", sm.recipe.from.name()));
                smart_recipe::mask_recipe_of(&name, layer).map(|r| (r, Vec::new()))
            }
        };
        match made {
            Some((mut r, left_out)) => {
                r.name = smart_recipe::free_name(&r.name, &self.saved_smart);
                self.smart_saving = Some((r, left_out));
            }
            None => {
                let why = match kind {
                    smart_recipe::Kind::Material => "Nothing in that folder can be kept: hand-painted layers, filters and image-file fills don't travel to another model. Fill layers with a material do.",
                    smart_recipe::Kind::Mask => "That layer has no smart mask to keep. Mask, From… makes one.",
                };
                self.toast = Some((why.into(), self.now));
            }
        }
    }

    /// The window that names a smart material or mask about to be kept.
    fn smart_save_modal(&mut self, ctx: &egui::Context) {
        let Some((recipe, left_out)) = &mut self.smart_saving else { return };
        let mut choice = None;
        let what = if recipe.kind == smart_recipe::Kind::Mask { "Smart Mask" } else { "Smart Material" };
        let modal = egui::Modal::new(egui::Id::unique("save-smart")).frame(theme::panel_frame().inner_margin(Margin::same(24))).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(egui::RichText::new(format!("Save as {what}")).font(theme::semibold(17.0)));
            ui.add_space(6.0);
            let n = recipe.parts.len();
            let note = match recipe.kind {
                smart_recipe::Kind::Mask => "Keeps the generator and its sliders. It goes on the Materials shelf, ready for any model.".to_owned(),
                smart_recipe::Kind::Material => format!("Keeps {n} layer{} with their materials, blend modes and smart masks. It goes on the Materials shelf, ready for any model.", if n == 1 { "" } else { "s" }),
            };
            ui.label(egui::RichText::new(note).color(pal().text_2));
            if !left_out.is_empty() {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("Left out, since it can't move to another model's UVs: {}.", left_out.join(", "))).color(pal().text_2));
            }
            ui.add_space(10.0);
            let edit = ui.add(egui::TextEdit::singleline(&mut recipe.name).desired_width(f32::INFINITY).hint_text("Name"));
            if !edit.has_focus() && !edit.lost_focus() {
                edit.request_focus();
            }
            let named = !recipe.name.trim().is_empty();
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && named {
                choice = Some(true);
            }
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui.add_enabled_ui(named, |ui| widgets::button(ui, "Save", true, 36.0)).inner.clicked() {
                    choice = Some(true);
                }
                if widgets::button(ui, "Cancel", false, 36.0).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                if let Some((mut r, _)) = self.smart_saving.take() {
                    r.name = r.name.trim().to_owned();
                    match smart_recipe::save(&r) {
                        Ok(()) => {
                            self.toast = Some((format!("Saved {}. It's on the Materials shelf under Smart materials.", r.name), self.now));
                            self.saved_smart = smart_recipe::load();
                        }
                        Err(e) => self.toast = Some((format!("Couldn't save it: {e}"), self.now)),
                    }
                }
            }
            Some(false) => self.smart_saving = None,
            None => {}
        }
    }

    /// Smart materials and masks from `.umbersmart` files, kept like your own.
    fn import_smart(&mut self) {
        let dialog = self.dialog().set_title("Import smart materials or masks").add_filter("Umber smart material or mask", &[smart_recipe::EXTENSION]);
        let preset = std::env::var("UMBER_IMPORT_FILES").ok().map(|v| v.split(':').map(PathBuf::from).collect::<Vec<_>>());
        let Some(paths) = preset.or_else(|| dialog.pick_files()) else { return };
        let (mut got, mut failed) = (Vec::new(), Vec::new());
        for p in paths {
            match std::fs::read(&p).map_err(anyhow::Error::from).and_then(|b| smart_recipe::parse(&b)) {
                Ok(mut r) => {
                    r.name = smart_recipe::free_name(&r.name, &self.saved_smart);
                    if smart_recipe::save(&r).is_ok() {
                        got.push(r.name.clone());
                        self.saved_smart.push(r);
                    }
                }
                Err(e) => failed.push(format!("{}: {e}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
            }
        }
        self.saved_smart = smart_recipe::load();
        let text = match (got.len(), failed.first()) {
            (0, Some(f)) => format!("Couldn't read {f}"),
            (0, None) => return,
            (_, None) => format!("Added {} to the shelf.", got.join(", ")),
            (_, Some(f)) => format!("Added {}; couldn't read {f}", got.join(", ")),
        };
        self.toast = Some((text, self.now));
    }

    /// Write a saved smart material or mask to a file to share.
    fn export_smart(&mut self, index: usize) {
        let Some(r) = self.saved_smart.get(index) else { return };
        let dialog = self.dialog().set_title("Share smart material").add_filter("Umber smart material or mask", &[smart_recipe::EXTENSION]).set_file_name(format!("{}.{}", r.name, smart_recipe::EXTENSION));
        let Some(path) = std::env::var("UMBER_EXPORT_FILE").ok().map(PathBuf::from).or_else(|| dialog.save_file()) else { return };
        let text = smart_recipe::export_text(r);
        match text.and_then(|t| Ok(std::fs::write(&path, t)?)) {
            Ok(()) => self.toast = Some((format!("Saved {} to share.", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), self.now)),
            Err(e) => self.toast = Some((format!("Couldn't write it: {e}"), self.now)),
        }
    }

    /// A smart material: its materials filled into new layers, each masked from the bakes,
    /// all in a folder above the selected layer (or its folder), as one undo step.
    fn apply_smart(&mut self, index: usize) {
        if let Some(r) = smart_recipe::builtin(index) {
            self.apply_recipe(Rc::new(r));
        }
    }

    /// A smart material (built in, or one of yours): see [`Self::apply_smart`].
    fn apply_recipe(&mut self, recipe: Rc<smart_recipe::Recipe>) {
        if recipe.kind == smart_recipe::Kind::Mask {
            self.apply_smart_mask(&recipe);
            return;
        }
        if recipe.parts.iter().any(|p| p.mask.is_some()) && self.sets.get(self.active_set).is_some_and(|s| s.bakes.is_none()) {
            // Its masks come from the bakes: lay it once they're in.
            let set = self.active_set;
            self.bake_then(Some(Box::new(move |app: &mut UmberApp| {
                if app.active_set == set && app.sets.get(set).is_some_and(|s| s.bakes.is_some()) {
                    app.apply_recipe(recipe);
                }
            })));
            return;
        }
        if self.smart_job.is_some() {
            return;
        }
        self.set_down_decal();
        self.end_stroke();
        self.record_stack_changes();
        let from = self.history.undo_len();
        let set = self.active_set;
        // Above the selected layer, or above the folder it's in.
        let (start, folder_unit_end) = {
            let Some(s) = self.sets.get(set) else { return };
            let sel = s.selected.min(s.layers.len().saturating_sub(1));
            let end = texset::stack_units(&s.layers).into_iter().find(|u| u.contains(&sel)).map_or(s.layers.len(), |u| u.end);
            (s.layers.len(), end)
        };
        // Each part fills at full strength, every channel, whatever the brush is set to.
        let b = &self.brush;
        let kept = (b.texture.clone(), b.use_texture, b.opacity, [b.paint_colour, b.paint_rough, b.paint_metal, b.paint_height]);
        let kept_place = (b.projection, b.texture_scale, b.texture_turn, b.texture_break_up);
        self.smart_job = Some(SmartJob { recipe, kept_place, set, from, start, folder_unit_end, kept, made: Vec::new() });
        self.step_smart();
    }

    /// A smart mask on the selected layer: its recipe, worked out from the bakes.
    fn apply_smart_mask(&mut self, recipe: &smart_recipe::Recipe) {
        let Some(part) = recipe.parts.first() else { return };
        let Some(mask) = part.mask else { return };
        if self.sets.get(self.active_set).is_some_and(|s| s.bakes.is_none()) {
            let (set, layer) = (self.active_set, self.sets[self.active_set].selected);
            let again = recipe.clone();
            self.bake_then(Some(Box::new(move |app: &mut UmberApp| {
                if app.active_set == set && app.sets.get(set).is_some_and(|s| s.selected == layer && s.bakes.is_some()) {
                    app.apply_smart_mask(&again);
                }
            })));
            return;
        }
        self.record_stack_changes();
        self.mask_from_recipe(mask);
        let s = &mut self.sets[self.active_set];
        if let Some(l) = s.layers.get_mut(s.selected) {
            l.mask_invert = part.invert;
        }
        self.record_stack_changes();
        self.toast = Some((format!("{} is the mask of the selected layer now. Its sliders are under Mask.", recipe.name), self.now));
    }

    /// Lay the next part of a smart material, one a frame so the screen keeps drawing, and
    /// gather them into a folder after the last.
    fn step_smart(&mut self) {
        let Some(job) = self.smart_job.take() else { return };
        let recipe = job.recipe.clone();
        let SmartJob { set, from, start, folder_unit_end, ref kept, kept_place, .. } = job;
        if set >= self.sets.len() {
            return;
        }
        if let Some(part) = recipe.parts.get(job.made.len()) {
            let mut job = job;
            self.brush.opacity = 1.0;
            (self.brush.paint_colour, self.brush.paint_rough, self.brush.paint_metal, self.brush.paint_height) = (true, true, true, true);
            self.active_set = set;
            let mut swatch = None;
            match &part.look {
                Some(smart_recipe::Look::Material { source, projection, scale, turn, break_up }) => {
                    (self.brush.projection, self.brush.texture_scale, self.brush.texture_turn, self.brush.texture_break_up) = (*projection, *scale, *turn, *break_up);
                    // Drawn once: its average colour is the layer's picture in the list, and it's
                    // loaded onto the GPU now, so the fill lays the material rather than plain colour.
                    let px = self.texture_chosen(source);
                    swatch = px.as_ref().ok().map(brush_texture::Chosen::mean);
                    self.choose_texture_pixels(source.clone(), px);
                    self.fill_new_layer();
                }
                Some(smart_recipe::Look::Colour { colour, rough, metal, height, channels }) => {
                    let s = &mut self.sets[set];
                    let at = (s.selected + 1).min(s.layers.len());
                    s.layers.insert(at, Layer::fill(part.name.clone(), smart_recipe::fill_of(*colour, *rough, *metal, *height, *channels)));
                    s.selected = at;
                    s.touch();
                    swatch = Some(Color32::from_rgb(colour[0], colour[1], colour[2]));
                }
                None => {}
            }
            if let Some(mask) = part.mask {
                self.mask_from_recipe(mask);
            }
            let s = &mut self.sets[set];
            match s.layers.get_mut(s.selected) {
                Some(l) => {
                    l.name = part.name.clone();
                    l.opacity = part.opacity;
                    l.blend = part.blend_mode();
                    l.visible = part.visible;
                    l.adjust = part.adjust;
                    l.follows = part.follows;
                    l.mask_invert = part.invert && l.mask.is_some();
                    l.swatch = swatch;
                    job.made.push(s.selected);
                }
                // A part that couldn't be laid: stop, leaving what was.
                None => job.made.push(usize::MAX),
            }
            self.smart_job = Some(job);
            self.ctx.request_repaint();
            return;
        }
        (self.brush.texture, self.brush.use_texture, self.brush.opacity) = (kept.0.clone(), kept.1, kept.2);
        [self.brush.paint_colour, self.brush.paint_rough, self.brush.paint_metal, self.brush.paint_height] = kept.3;
        (self.brush.projection, self.brush.texture_scale, self.brush.texture_turn, self.brush.texture_break_up) = kept_place;
        // Gather them into a folder, in the order made, just above where they started.
        let mut made = job.made;
        let s = &mut self.sets[set];
        if made.len() != recipe.parts.len() || made.contains(&usize::MAX) || start == 0 && s.layers.is_empty() {
            self.record_stack_changes();
            return;
        }
        made.sort_unstable();
        let mut layers: Vec<Layer> = made.iter().rev().map(|&i| s.layers.remove(i)).collect();
        layers.reverse();
        for l in &mut layers {
            l.in_folder = true;
        }
        layers.push(Layer::folder(recipe.name.clone()));
        let at = folder_unit_end.min(s.layers.len());
        let n = layers.len();
        s.layers.splice(at..at, layers);
        s.selected = at + n - 1;
        s.touch();
        self.record_stack_changes();
        self.history.merge_since(from, format!("Smart material {}", recipe.name));
        self.toast = Some((format!("Added {} as a folder of {} layers. Each can be changed, masks and all.", recipe.name, recipe.parts.len()), self.now));
    }

    /// A layer for painting wetness: multiplied over what's under it, so a mid grey darkens the
    /// colour and a low roughness makes it glossy, as wet things are. The brush is set to paint
    /// just those two.
    fn add_wet_layer(&mut self) {
        self.set_down_decal();
        self.end_stroke();
        self.add_layer(false);
        let set = self.active_set;
        let Some(s) = self.sets.get_mut(set) else { return };
        let Some(layer) = s.layers.get_mut(s.selected) else { return };
        layer.name = "Wet".into();
        layer.blend = BlendMode::Multiply;
        self.primary = Color32::from_gray(150);
        let b = &mut self.brush;
        (b.paint_colour, b.paint_rough, b.paint_metal, b.paint_height) = (true, true, false, false);
        (b.paint_glow, b.paint_alpha, b.paint_coat) = (false, false, false);
        b.rough = 0.08;
        b.use_texture = false;
        self.tool = Tool::Brush;
        self.toast = Some(("Added Wet: paint where it's wet, and it goes darker and glossier. The layer's opacity makes it damp rather than soaked.".into(), self.now));
    }

    /// The selected layer gets a mask that shows it only where the selection is.
    fn mask_from_selection(&mut self) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let Some(sel) = set.selection.clone() else { return };
        let size = set.size;
        let Some(layer) = set.layers.get_mut(set.selected) else { return };
        let rgba: Vec<u8> = sel.bytes.iter().flat_map(|&v| [v, v, v, 255]).collect();
        layer.mask = Some(Rc::new(Mask::upload(device, queue, size, &rgba)));
        layer.mask_invert = false;
        set.touch();
    }

    // ---------------------------------------------------------------- copy and paste

    /// Take what you can see of the selection (or the whole layer, with none) on the selected
    /// paint layer, as a picture with its height, roughness and metal, ready to paste. With
    /// `cut`, clear it from the layer as well.
    fn copy_selection(&mut self, cut: bool) {
        self.set_down_decal();
        let (rect, ppp) = self.view;
        let set = self.active_set;
        let light = self.lighting();
        let Some(s) = self.sets.get(set) else { return };
        let Some(pixels) = s.selected_layer().and_then(|l| l.pixels().cloned()) else { return };
        let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        let aspect = rect.width() / rect.height().max(1.0);
        let params = FrameParams {
            view: self.camera.view(),
            proj: self.camera.projection(aspect),
            eye: self.camera.eye(),
            light,
            view_mode: ViewMode::Lit,
            flat: None,
            tiles: Vec::new(),
            overlay: Overlay::Off,
            relief: 0.0,
            occlusion: false,
            wireframe: 0.0,
        };
        let uvs = self.renderer.uvs_on_screen(&self.rs, size, &params);
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let n = s.size as usize;
        let selected = s.selection.as_ref().map(|x| x.bytes.clone());
        let (_, colour) = texset::read_level(device, queue, &pixels.color, 0, 4);
        let (_, mat) = texset::read_level(device, queue, &pixels.mat, 0, 8);
        let (_, cov) = texset::read_level(device, queue, &pixels.cov, 0, 4);
        let texel = |uv: [f32; 2]| {
            let t = |v: f32| ((v.rem_euclid(1.0) * n as f32) as usize).min(n - 1);
            t(uv[1]) * n + t(uv[0])
        };
        // How much of each pixel comes along: selected, and painted in some channel.
        let weight = |p: &Option<([f32; 2], usize)>| -> Option<(usize, f32)> {
            let (uv, on) = (*p)?;
            if on != set {
                return None;
            }
            let t = texel(uv);
            let sel = selected.as_ref().map_or(1.0, |b| b[t] as f32 / 255.0);
            let painted = colour[t * 4 + 3].max(cov[t * 4]).max(cov[t * 4 + 1]).max(cov[t * 4 + 2]) as f32 / 255.0;
            let k = sel * painted;
            (k > 0.004).then_some((t, k))
        };
        let w = size[0] as usize;
        let (mut lo, mut hi) = ([usize::MAX; 2], [0usize; 2]);
        for (i, p) in uvs.iter().enumerate() {
            if weight(p).is_some() {
                let (x, y) = (i % w, i / w);
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x), hi[1].max(y)];
            }
        }
        if lo[0] == usize::MAX {
            let what = if selected.is_some() { "the selection, where you can see it" } else { "this layer, where you can see it" };
            self.toast = Some((format!("Nothing is painted in {what}, so there's nothing to copy."), self.now));
            return;
        }
        let (bw, bh) = (hi[0] - lo[0] + 1, hi[1] - lo[1] + 1);
        let f16 = |b: &[u8]| texset::f16_to_f32(b[0], b[1]);
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut rgba = vec![0u8; bw * bh * 4];
        let mut surface = vec![0u8; bw * bh * 4];
        let mut channels = [false; 4];
        for y in 0..bh {
            for x in 0..bw {
                let o = (y * bw + x) * 4;
                surface[o..o + 4].copy_from_slice(&[128, 128, 0, 255]);
                let Some((t, k)) = weight(&uvs[(lo[1] + y) * w + lo[0] + x]) else { continue };
                rgba[o..o + 3].copy_from_slice(&colour[t * 4..t * 4 + 3]);
                rgba[o + 3] = byte(k);
                let m = &mat[t * 8..t * 8 + 8];
                let c = &cov[t * 4..t * 4 + 4];
                surface[o] = if c[2] > 0 { byte(f16(&m[4..6])) } else { 128 };
                surface[o + 1] = byte(f16(&m[0..2]));
                surface[o + 2] = byte(f16(&m[2..4]));
                channels[0] |= colour[t * 4 + 3] > 0;
                channels[1] |= c[0] > 0;
                channels[2] |= c[1] > 0;
                channels[3] |= c[2] > 0;
            }
        }
        // Its size on the model: pixels to model units at the depth of its middle.
        let centre = rect.min + egui::vec2((lo[0] + bw / 2) as f32, (lo[1] + bh / 2) as f32) / ppp;
        let depth_at = self
            .surface_at(centre, rect)
            .map(|(p, ..)| p)
            .or_else(|| uvs.iter().position(|p| weight(p).is_some()).and_then(|i| self.surface_at(rect.min + egui::vec2((i % w) as f32, (i / w) as f32) / ppp, rect).map(|(p, ..)| p)))
            .unwrap_or(self.camera.target);
        let vp = params.proj * params.view;
        let ndc = vp.project_point3(depth_at);
        let inv = vp.inverse();
        let one_px = (inv.project_point3(ndc + glam::Vec3::new(2.0 / size[0] as f32, 0.0, 0.0)) - inv.project_point3(ndc)).length();
        let span = bw.max(bh) as f32 * one_px;
        let image = |rgba| mesh::Image { width: bw as u32, height: bh as u32, rgba };
        let px = brush_texture::Pixels { colour: image(rgba), height: image(surface), effects: None, rough_map: channels[1], metal_map: channels[2], found: vec!["colour", "height", "roughness", "metal"] };
        let source = decal::copy(px);
        self.clipboard = Some(Clipboard { source, size: span, at: centre, channels });
        let key = commands::key_label(Cmd::Paste).unwrap_or_default();
        if cut {
            self.clear_selected(set);
            self.toast = Some((format!("Cut. {key} puts it back where it was, ready to drag somewhere else."), self.now));
        } else {
            self.toast = Some((format!("Copied what you can see of it. {key} pastes a copy over it, ready to drag somewhere else."), self.now));
        }
    }

    /// Erase everything selected on the selected layer of `set`, as one undo step.
    fn clear_selected(&mut self, set: usize) {
        self.record_stack_changes();
        let boxes = self.tile_boxes(set);
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let Some(s) = self.sets.get(set) else { return };
        let Some(pixels) = s.selected_layer().and_then(|l| l.pixels().cloned()) else { return };
        let Some(mut draw) = self.renderer.mesh_draw(set) else { return };
        draw.reach = boxes.as_deref();
        let sel = self.sets[set].selected;
        if let Some(layer) = self.sets[set].layers.get_mut(sel) {
            layer.unplace(device, queue);
        }
        let s = &self.sets[set];
        let cam = brush::View { view_proj: glam::Mat4::IDENTITY, eye: glam::Vec3::ZERO, size: [1, 1], along: None, flat: false };
        self.brush_engine.set_selection(s.selection.as_ref().map(|x| x.mask.view()));
        self.brush_engine.begin(device, queue, brush::Target::Layer(&pixels));
        let paint = brush::Paint { mode: brush::Mode::Clear, channels: [true; 4], fill_opacity: 1.0, ..self.paint_values() };
        self.brush_engine.paint(device, queue, &draw, &cam, &paint, &[]);
        if let Some(tiles) = self.brush_engine.end(device, queue) {
            let label = self.step_label("Deleted the selection", set, false);
            self.history.push_as(label, Change::Pixels { set, tiles });
        }
        self.sets[set].touch();
    }

    /// Put down what was copied, over the spot it came from, as a decal laid on from the view:
    /// drag, size and turn it, then set it down.
    fn paste(&mut self) {
        let Some(clip) = &self.clipboard else { return };
        let (source, size, at, channels) = (clip.source.clone(), clip.size, clip.at, clip.channels);
        self.set_down_decal();
        // The piece goes wherever it's dragged, so the selection it came from lets go.
        self.deselect();
        let back = if self.tool == Tool::Decal { Tool::Brush } else { self.tool };
        self.tool = Tool::Decal;
        let model = self.model_size();
        let b = &mut self.brush;
        b.decal = source;
        b.decal_size = (size / model).clamp(0.002, 2.0);
        b.decal_turn = 0.0;
        b.decal_from_view = true;
        b.decal_count = 1;
        b.decal_size_varies = 0.0;
        b.decal_turn_varies = 0.0;
        b.decal_opacity = 1.0;
        b.decal_depth = 1.0;
        b.decal_channels = channels;
        self.sync_decal_picture();
        let (rect, _) = self.view;
        self.decal_classic = true;
        self.place_decal(at, rect, false);
        if self.decal.is_none() {
            // Where it came from has turned out of view: put it in the middle instead.
            self.place_decal(rect.center(), rect, false);
        }
        self.decal_classic = false;
        self.pasting = self.decal.is_some().then_some(back);
        let set_down = commands::key_label(Cmd::SetDownDecal).unwrap_or_default();
        self.toast = Some((format!("Drag it where you want it, a corner to size it, the knob to turn it. {set_down} sets it down, Esc takes it away."), self.now));
    }

    // ---------------------------------------------------------------- decals

    /// Where a point on the model lands on screen, in points, with the camera as it is now.
    fn to_screen(&self, rect: Rect) -> impl Fn(Vec3) -> Option<Pos2> + use<> {
        let vp = self.camera.projection(rect.width() / rect.height().max(1.0)) * self.camera.view();
        move |w: Vec3| {
            let c = vp * w.extend(1.0);
            if c.w <= 1e-6 {
                return None;
            }
            let ndc = c.truncate() / c.w;
            Some(egui::pos2(rect.left() + (ndc.x + 1.0) * 0.5 * rect.width(), rect.top() + (1.0 - ndc.y) * 0.5 * rect.height()))
        }
    }

    /// The surface point under `pos` and its normal, turned to face the camera.
    fn surface_at(&self, pos: Pos2, rect: Rect) -> Option<(Vec3, Vec3, mesh::Hit)> {
        let (origin, dir) = self.ray(pos, rect);
        let mesh = self.mesh.as_ref()?;
        let hit = mesh.raycast_shown(origin, dir, self.shown_slice())?;
        let n = mesh.normal_at(&hit);
        Some((origin + dir * hit.t, if n.dot(dir) > 0.0 { -n } else { n }, hit))
    }

    /// Load the decal picture the settings ask for, if it isn't already. One that can't be read
    /// falls back to the rivet.
    fn sync_decal_picture(&mut self) {
        let source = self.brush.decal.clone();
        if self.decal_picture.as_ref().is_some_and(|(s, _, _, _)| *s == source) {
            return;
        }
        match decal::pixels(&source) {
            Ok(px) => {
                let gpu = brush_texture::GpuTexture::upload(&self.rs.device, &self.rs.queue, &px);
                self.brush_engine.set_decal(&gpu);
                let thumb = self.ctx.load_texture("decal picture", decal::thumbnail(&px.colour, 64), egui::TextureOptions::LINEAR);
                let aspect = px.colour.width as f32 / px.colour.height.max(1) as f32;
                let height = px.found.iter().any(|f| f.starts_with("height"));
                if let decal::Source::File(path) = &source {
                    self.tips.remember_decal(path, true);
                }
                self.decal_picture = Some((source, thumb, aspect, height));
            }
            Err(e) => {
                if let decal::Source::File(path) = &source {
                    self.tips.remember_decal(path, path.exists());
                }
                // A piece copied in an earlier session is simply gone.
                if !matches!(source, decal::Source::Pasted(_)) {
                    self.toast = Some((format!("Couldn't place {} as a decal: {e}", source.name()), self.now));
                }
                self.brush.decal = decal::Source::default();
                if source != self.brush.decal {
                    self.sync_decal_picture();
                }
            }
        }
    }

    /// Place `source` from now on.
    fn choose_decal(&mut self, source: decal::Source) {
        if source == self.brush.decal {
            return;
        }
        self.brush.decal = source.clone();
        self.sync_decal_picture();
        // Say what a texture set brought.
        if let (Some((s, ..)), decal::Source::File(_)) = (&self.decal_picture, &source)
            && *s == source
            && let Ok(px) = decal::pixels(&source)
            && !px.found.is_empty()
        {
            let name = match &source {
                decal::Source::File(p) => self.decal_packs.iter().flat_map(|k| &k.decals).find(|e| e.path == *p).map(|e| e.name.clone()),
                _ => None,
            };
            self.toast = Some((format!("Placing {}: {}.", name.unwrap_or_else(|| source.name()), px.found.join(", ")), self.now));
        }
    }

    /// Pick a folder of decals and add it to Your decals, on a worker thread.
    fn add_decals(&mut self) {
        if self.decal_import.is_some() {
            return;
        }
        // Captures preset the folder, since the dialog would open on the real desktop.
        let folder = std::env::var_os("UMBER_DECALS_DIR").map(PathBuf::from).or_else(|| {
            let mut dialog = self.dialog().set_title("Add a folder of decals");
            if let Some(dir) = self.tips.recent_decals().first().and_then(|p| p.parent()).and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            dialog.pick_folder()
        });
        let Some(folder) = folder else { return };
        let progress = decal_library::Progress::default();
        let p = progress.clone();
        let ctx = self.ctx.clone();
        let job = std::thread::spawn(move || {
            let r = decal_library::import(&folder, &p);
            ctx.request_repaint();
            r
        });
        self.decal_import = Some((progress, job));
    }

    /// While a pack is being added, say how far along; when it's done, show it in the picker.
    fn poll_decal_import(&mut self) {
        let Some((progress, job)) = &self.decal_import else { return };
        if !job.is_finished() {
            let (done, total) = (progress.done.load(std::sync::atomic::Ordering::Relaxed), progress.total.load(std::sync::atomic::Ordering::Relaxed));
            let msg = if total == 0 { "Looking for decals…".to_owned() } else { format!("Adding decals: {done} of {total}…") };
            self.toast = Some((msg, self.now));
            self.ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        let Some((_, job)) = self.decal_import.take() else { return };
        self.decal_packs = decal_library::packs();
        self.toast = Some((
            match job.join() {
                Ok(Ok(r)) if r.added == 0 && r.failed.is_empty() => "Found no decals in that folder: it needs texture sets or see-through pictures.".to_owned(),
                Ok(Ok(r)) => {
                    let failed = match r.failed.len() {
                        0 => String::new(),
                        1 => format!(" Couldn't read {}: {}.", r.failed[0].0, r.failed[0].1),
                        n => format!(" Couldn't read {n} of them (first {}: {}).", r.failed[0].0, r.failed[0].1),
                    };
                    format!(
                        "Added {} decals as {} in the decal picker, {:.0} MB from {}.{failed}",
                        r.added,
                        r.pack,
                        r.bytes_out as f64 / 1e6,
                        if r.bytes_in > 1_000_000_000 { format!("{:.1} GB", r.bytes_in as f64 / 1e9) } else { format!("{:.0} MB", r.bytes_in as f64 / 1e6) }
                    )
                }
                Ok(Err(e)) => format!("Couldn't add the decals: {e:#}"),
                Err(_) => "Adding the decals stopped unexpectedly.".to_owned(),
            },
            self.now,
        ));
    }

    fn open_decal(&mut self) {
        let start = self.tips.recent_decals().first().and_then(|p| p.parent()).map(Path::to_owned);
        let mut dialog = self.dialog().set_title("Place an image as a decal").add_filter("Images", &["png", "jpg", "jpeg"]);
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.workspace = Workspace::Paint;
            self.tool = Tool::Decal;
            self.choose_decal(decal::Source::File(path));
        }
    }

    /// The picker's thumbnail for a decal picture, made the first time it's asked for.
    fn decal_thumb(&mut self, source: &decal::Source) -> Option<egui::TextureHandle> {
        if let Some((_, t)) = self.decal_thumbs.iter().find(|(s, _)| s == source) {
            return Some(t.clone());
        }
        // A few new ones a frame, so opening a picker with a big pack in it doesn't stall.
        if self.thumb_budget.0 != self.now {
            self.thumb_budget = (self.now, 0);
        }
        if self.thumb_budget.1 >= 6 {
            self.ctx.request_repaint();
            return None;
        }
        self.thumb_budget.1 += 1;
        // A kept decal's colour carries its own see-through parts: no need to read the rest.
        let colour = match source {
            decal::Source::File(p) if self.decal_packs.iter().any(|k| k.decals.iter().any(|e| e.path == *p)) => crate::texture_set::read(p, None).ok()?,
            _ => decal::preview_pixels(source).ok()?.colour,
        };
        let t = self.ctx.load_texture("decal thumb", decal::thumbnail(&colour, 96), egui::TextureOptions::LINEAR);
        self.decal_thumbs.push((source.clone(), t.clone()));
        Some(t)
    }

    /// What a decal lays down: the picture, with its own channels and the brush's material
    /// values where the picture has no map. Height only comes from a picture that has some.
    fn decal_paint(&self) -> brush::Paint {
        let mut channels = self.brush.decal_channels;
        channels[3] &= self.decal_has_height();
        let base = self.paint_values();
        // The shader scales a picture's bumps by how far the height is from flat (0.5).
        let material = [base.material[0], base.material[1], 0.5 + self.brush.decal_depth * 0.5];
        brush::Paint { mode: brush::Mode::Paint, channels, material, texture: None, stamped: false, grain: None, decal: true, ..base }
    }

    fn decal_has_height(&self) -> bool {
        self.decal_picture.as_ref().is_some_and(|(.., h)| *h)
    }

    /// Which channels the decal paints.
    fn decal_channel_toggles(&mut self, ui: &mut egui::Ui) {
        widgets::caps_label(ui, "Paints");
        let has_height = self.decal_has_height();
        let c = &mut self.brush.decal_channels;
        widgets::chip(ui, "Colour", &mut c[0]).on_hover_text("The decal paints its colours");
        widgets::chip(ui, "Rough", &mut c[1]).on_hover_text("The decal paints roughness: from its roughness map, or the Roughness slider");
        widgets::chip(ui, "Metal", &mut c[2]).on_hover_text("The decal paints metalness: from its metal map, or the Metalness slider");
        ui.add_enabled_ui(has_height, |ui| widgets::chip(ui, "Height", &mut c[3]))
            .inner
            .on_hover_text("The decal paints its bumps")
            .on_disabled_hover_text("This picture has no height map. Pick any map of a texture set to bring its height");
    }

    /// A decal's placement with its size and turn as the settings now give them.
    fn decal_placed(&self, st: &DecalState) -> decal::Placed {
        let b = &self.brush;
        let aspect = self.decal_picture.as_ref().map_or(1.0, |(_, _, a, _)| *a);
        decal::Placed { size: self.model_size() * b.decal_size * st.size_k, turn: b.decal_turn.to_radians() + st.turn_j, aspect, ..st.at }
    }

    /// The handles of the decal being placed, on screen.
    fn decal_handles(&self, rect: Rect) -> Option<decal::Handles> {
        let st = self.decal.as_ref()?;
        let b = &self.brush;
        decal::Handles::new(&self.decal_placed(st).span(b.decal_count, b.decal_gap), self.to_screen(rect))
    }

    /// What a press at `pos` would take hold of on the decal being placed.
    fn decal_hover_grip(&self, pos: Option<Pos2>, rect: Rect) -> Option<decal::Grip> {
        if let Some((grip, ..)) = self.decal.as_ref().and_then(|st| st.grip) {
            return Some(grip);
        }
        self.decal_handles(rect)?.grip_at(pos?)
    }

    /// A press with the Decal tool: take hold of the decal being placed, or set it down and
    /// place a new one under the pointer, which follows the pointer until it lets go.
    fn decal_press(&mut self, pos: Pos2, rect: Rect) {
        if let (Some(grip), Some(st)) = (self.decal_handles(rect).and_then(|h| h.grip_at(pos)), self.decal.as_ref()) {
            let placed = self.decal_placed(st);
            if let Some(st) = self.decal.as_mut() {
                st.grip = Some((grip, pos, placed, grip == decal::Grip::Move));
            }
            return;
        }
        // A click away from a pasted piece sets it down, rather than pasting another.
        if self.pasting.is_some() && self.decal.is_some() {
            self.set_down_decal();
            return;
        }
        self.place_decal(pos, rect, true);
    }

    /// Set down the decal being placed and place a new one at `pos`, following the pointer
    /// while it stays down when `follow` is set.
    fn place_decal(&mut self, pos: Pos2, rect: Rect, follow: bool) {
        self.set_down_decal();
        if self.sets.len() > 1 {
            self.activate_set_at(pos, rect);
        }
        let Some((point, normal, _)) = self.surface_at(pos, rect) else { return };
        self.sync_decal_picture();
        self.record_stack_changes();
        // Its own layer, which keeps it to change later; not for a piece pasted, which goes on the
        // layer it's pasted into, nor when painting a mask.
        let own = self.brush.decal_own_layer && !self.decal_classic && !self.mask_mode;
        if own {
            self.add_decal_layer();
        }
        let Some((mask, _)) = self.prepare_layer() else { return };
        self.record_stack_changes();
        let set = self.active_set;
        let Some(layer) = self.sets[set].selected_layer() else { return };
        let Some(target) = Painted::of(layer, mask) else { return };
        let locked = layer.alpha_lock && !mask;
        if !layer.visible {
            self.toast = Some((format!("{} is hidden, so you won't see this decal until you show it.", layer.name), self.now));
        }
        self.brush_engine.set_selection(self.sets[set].selection.as_ref().map(|s| s.mask.view()));
        self.brush_engine.begin(&self.rs.device, &self.rs.queue, target.target());
        self.brush_engine.set_locked(locked);
        let siblings = self.begin_decal_tiles(set, mask, Vec::new());
        let b = &self.brush;
        let mut j = brush_tip::Jitter::new((self.now * 1000.0) as u32 ^ (pos.x.to_bits() >> 3) ^ pos.y.to_bits());
        let size_k = 1.0 - b.decal_size_varies.clamp(0.0, 0.9) * j.next();
        let turn_j = b.decal_turn_varies.clamp(0.0, 1.0) * j.signed() * std::f32::consts::PI;
        let normal = self.decal_facing(pos, rect, normal);
        let at = decal::Placed::new(point, normal, self.camera.rot * Vec3::Y, 1.0, 0.0, 1.0);
        let mut st = DecalState { set, target, document: self.document, generation: self.mesh_generation, at, size_k, turn_j, painted: None, grip: None, smart: own, edit: None, siblings };
        if follow {
            st.grip = Some((decal::Grip::Move, pos, self.decal_placed(&st), false));
        }
        self.decal = Some(st);
    }

    /// Each frame with a decal being placed: follow a drag on it, and paint it afresh when it or
    /// its settings changed.
    fn decal_frame(&mut self, hover: Option<Pos2>, down: bool, shift: bool, rect: Rect) {
        let Some(st) = self.decal.as_ref() else { return };
        if let Some((grip, from, was, tap)) = st.grip {
            if !down {
                if let Some(st) = self.decal.as_mut() {
                    st.grip = None;
                }
                // A tap inside it stamps another there, so rows can be close together.
                if tap {
                    self.place_decal(from, rect, false);
                }
            } else if let Some(pos) = hover {
                if tap && pos.distance(from) > 4.0
                    && let Some((.., t)) = self.decal.as_mut().and_then(|st| st.grip.as_mut())
                {
                    *t = false;
                }
                if tap && pos.distance(from) <= 4.0 {
                    self.repaint_decal();
                    return;
                }
                let screen = self.to_screen(rect);
                let centre = screen(was.at).unwrap_or(from);
                match grip {
                    decal::Grip::Move => {
                        // Laid from the view, it keeps facing the way it was laid as it slides.
                        let from_view = self.brush.decal_from_view;
                        if let Some((point, normal, _)) = self.surface_at(centre + (pos - from), rect)
                            && let Some(st) = self.decal.as_mut()
                        {
                            st.at = was.moved_to(point, if from_view { was.normal } else { normal });
                        }
                    }
                    decal::Grip::Corner(_) => {
                        let k = (pos - centre).length() / (from - centre).length().max(1.0);
                        let size_k = self.decal.as_ref().map_or(1.0, |s| s.size_k);
                        let size = was.size * k / (self.model_size() * size_k).max(1e-6);
                        self.brush.decal_size = size.clamp(0.002, 2.0);
                    }
                    decal::Grip::Turn => {
                        let delta = (pos - centre).angle() - (from - centre).angle();
                        // Screen angles run clockwise; seen from behind, the turn runs the other way.
                        let facing = was.normal.dot(self.camera.towards_eye(was.at)) >= 0.0;
                        let turn = was.turn + if facing { -delta } else { delta };
                        let turn_j = self.decal.as_ref().map_or(0.0, |s| s.turn_j);
                        let mut deg = (turn - turn_j).to_degrees();
                        if shift {
                            // Shift keeps to steps of 15 degrees.
                            deg = (deg / 15.0).round() * 15.0;
                        }
                        self.brush.decal_turn = (deg + 180.0).rem_euclid(360.0) - 180.0;
                    }
                }
            }
        }
        self.repaint_decal();
    }

    /// Paint the decal being placed afresh, if it or what it paints changed since last time.
    fn repaint_decal(&mut self) {
        let Some(st) = self.decal.as_ref() else { return };
        let placed = self.decal_placed(st);
        let paint = self.decal_paint();
        let strength = self.brush.decal_opacity.clamp(0.0, 1.0);
        let picture = self.decal_picture.as_ref().map_or_else(decal::Source::default, |(s, ..)| s.clone());
        let (count, gap) = (self.brush.decal_count.clamp(1, MAX_DECAL_ROW), self.brush.decal_gap);
        let now = Some((placed, paint, strength, picture, count, gap, self.brush.decal_wrap));
        if st.painted == now {
            return;
        }
        let set = st.set;
        let copies = self.decal_row(&placed);
        // Wrapping round edges: each copy paints only through its faces unfolded into its plane.
        let near = if self.brush.decal_wrap { self.model_neighbours() } else { None };
        let size = self.sets[set].size;
        let prepared: Vec<(brush::View, Option<(wgpu::Buffer, u32, brush::TileBoxes)>)> = copies
            .into_iter()
            .map(|copy| {
                let view = copy.view(self.model_size() * 2.0);
                let wrapped = near.as_ref().zip(self.mesh.as_ref()).and_then(|(near, mesh)| {
                    let reach = copy.size.max(1e-4);
                    let hit = mesh.raycast_shown(copy.at + copy.normal * reach, -copy.normal, self.shown_slice()).filter(|h| h.t < reach * 2.0)?;
                    let corners = copy.wrapped(mesh, near, hit.triangle, DECAL_WRAP_ANGLE);
                    let buffer = eframe::egui_wgpu::wgpu::util::DeviceExt::create_buffer_init(
                        &self.rs.device,
                        &eframe::egui_wgpu::wgpu::util::BufferInitDescriptor { label: Some("decal wrapped"), contents: bytemuck::cast_slice(&corners), usage: eframe::egui_wgpu::wgpu::BufferUsages::VERTEX },
                    );
                    Some((buffer, corners.len() as u32, brush::TileBoxes::of_corners(size, &corners)))
                });
                (view, wrapped)
            })
            .collect();
        self.brush_engine.restart(&self.rs.device, &self.rs.queue);
        self.lay_decal(set, &prepared, &paint, strength);
        let mut tiles_of = self.decal.as_mut().map(|st| std::mem::take(&mut st.siblings)).unwrap_or_default();
        for tile in &mut tiles_of {
            self.brush_engine.swap_slot(&mut tile.slot);
            self.brush_engine.restart(&self.rs.device, &self.rs.queue);
            self.lay_decal(tile.set, &prepared, &paint, strength);
            self.brush_engine.swap_slot(&mut tile.slot);
        }
        if let Some(st) = self.decal.as_mut() {
            st.siblings = tiles_of;
            st.painted = now;
        }
    }

    /// The copies of a decal laid on the texture of tile `set`, on top of what the stroke in the
    /// engine has already been restarted for.
    fn lay_decal(&mut self, set: usize, prepared: &[(brush::View, Option<(wgpu::Buffer, u32, brush::TileBoxes)>)], paint: &brush::Paint, strength: f32) {
        let boxes = self.tile_boxes(set);
        let paint = self.paint_for_set(paint, set);
        if let Some(mut draw) = self.renderer.paint_draw(set) {
            draw.reach = boxes.as_deref();
            let (device, queue) = (&self.rs.device, &self.rs.queue);
            for (view, wrapped) in prepared {
                match wrapped {
                    Some((buffer, n, reach)) => {
                        let only_wrapped = brush::MeshDraw { vertices: draw.vertices, indices: draw.indices, ranges: Vec::new(), only: None, stand_ins: Some((buffer, *n)), reach: None, stand_in_reach: Some(reach), occluders: draw.occluders.clone(), long_z: draw.long_z };
                        self.brush_engine.paint(device, queue, &only_wrapped, view, &paint, &[decal::Placed::dab(strength)]);
                    }
                    None => self.brush_engine.paint(device, queue, &draw, view, &paint, &[decal::Placed::dab(strength)]),
                }
            }
            self.sets[set].touch();
        }
    }

    /// The other tiles of the material a decal is set down on, each begun on the same layer as
    /// the first. `olds`: for a decal being edited, the paint each tile's layer held, in the
    /// order of the tiles.
    fn begin_decal_tiles(&mut self, set: usize, mask: bool, olds: Vec<Option<Rc<texset::PaintPixels>>>) -> Vec<DecalTile> {
        let mut out = Vec::new();
        if self.sets[set].selection.is_some() {
            return out;
        }
        for (k, s) in tiles::group(&self.sets, set).into_iter().filter(|&s| s != set).enumerate() {
            let selected = self.sets[set].selected;
            self.sets[s].selected = selected.min(self.sets[s].layers.len().saturating_sub(1));
            let Some(layer) = self.sets[s].selected_layer() else { continue };
            let Some(target) = Painted::of(layer, mask) else { continue };
            let locked = layer.alpha_lock && !mask;
            let mut slot = self.spare_slots.pop().unwrap_or_else(|| brush::StrokeSlot::new(&self.rs.device));
            self.brush_engine.swap_slot(&mut slot);
            self.brush_engine.set_selection(None);
            self.brush_engine.begin(&self.rs.device, &self.rs.queue, target.target());
            self.brush_engine.set_locked(locked);
            self.brush_engine.swap_slot(&mut slot);
            out.push(DecalTile { set: s, slot, old: olds.get(k).cloned().flatten() });
        }
        out
    }

    /// Finish the decal on the other tiles: what each took, as steps to undo, or put back.
    fn end_decal_tiles(&mut self, tiles_of: Vec<DecalTile>, cancel: bool) -> Vec<Change> {
        let mut steps = Vec::new();
        for mut tile in tiles_of {
            self.brush_engine.swap_slot(&mut tile.slot);
            if cancel {
                self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
            } else if let Some(tiles) = self.brush_engine.end(&self.rs.device, &self.rs.queue) {
                steps.push(Change::Pixels { set: tile.set, tiles });
            }
            self.brush_engine.swap_slot(&mut tile.slot);
            if let Some(s) = self.sets.get_mut(tile.set) {
                s.touch();
            }
            self.spare_slots.push(tile.slot);
        }
        steps
    }

    /// Which way a decal laid at `pos` faces: out of the surface, or back towards the viewer.
    fn decal_facing(&self, pos: Pos2, rect: Rect, surface: Vec3) -> Vec3 {
        if self.brush.decal_from_view { -self.ray(pos, rect).1.normalize_or(-surface) } else { surface }
    }

    /// Every copy in the row a decal heads, each set down on the surface under where it would
    /// sit. A copy past the edge of the model is left out.
    fn decal_row(&self, placed: &decal::Placed) -> Vec<decal::Placed> {
        let b = &self.brush;
        let count = b.decal_count.clamp(1, MAX_DECAL_ROW);
        if count == 1 {
            return vec![*placed];
        }
        let Some(mesh) = self.mesh.as_ref() else { return vec![*placed] };
        let reach = placed.size.max(self.model_size() * 0.05);
        placed
            .row(count, b.decal_gap)
            .into_iter()
            .filter_map(|offset| {
                let from = placed.at + offset + placed.normal * reach;
                let hit = mesh.raycast_shown(from, -placed.normal, self.shown_slice())?;
                if hit.t > reach * 2.0 {
                    return None;
                }
                let n = mesh.normal_at(&hit);
                let n = if n.dot(placed.normal) < 0.0 { -n } else { n };
                Some(placed.moved_to(from - placed.normal * hit.t, if b.decal_from_view { placed.normal } else { n }))
            })
            .collect()
    }

    /// Keep the decal being placed as it is now, as one undo step. A pasted piece goes back to
    /// the tool that was in use before.
    fn set_down_decal(&mut self) {
        let Some(mut st) = self.decal.take() else { return };
        let laid = self.brush_engine.end(&self.rs.device, &self.rs.queue);
        let painted = laid.is_some();
        let from = self.history.undo_len();
        let label = self.step_label("Decal", st.set, self.mask_mode);
        let mut steps: Vec<Change> = laid.into_iter().map(|tiles| Change::Pixels { set: st.set, tiles }).collect();
        steps.extend(self.end_decal_tiles(std::mem::take(&mut st.siblings), false));
        match steps.len() {
            0 => {}
            1 => self.history.push_as(label.clone(), steps.pop().expect("one step")),
            _ => self.history.push_as(label.clone(), Change::Group(steps)),
        }
        // On a layer of its own it's kept to change, if it painted anything (or was being
        // edited, and so is still that decal). The paint and the keeping are one undo step.
        if st.smart && (painted || st.edit.is_some()) {
            self.keep_decal_object(&st);
            self.record_stack_changes();
            self.history.merge_since(from, label);
        }
        if let Some(tool) = self.pasting.take() {
            self.tool = tool;
        }
    }

    /// Take away the decal being placed, leaving the layer as it was.
    fn remove_decal(&mut self) {
        let Some(mut st) = self.decal.take() else { return };
        if let Some(tool) = self.pasting.take() {
            self.tool = tool;
        }
        self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
        self.end_decal_tiles(std::mem::take(&mut st.siblings), true);
        let set = st.set;
        // The layer made for it goes too; one being edited gets its decal back.
        self.drop_decal_layer(st);
        if let Some(set) = self.sets.get_mut(set) {
            set.touch();
        }
    }

    /// Mask mode ends when the selected layer has no mask: another layer was picked, the mask
    /// was removed or undone, or the work changed.
    fn settle_mask_mode(&mut self) {
        if self.mask_mode && !self.sets.get(self.active_set).and_then(|s| s.selected_layer()).is_some_and(|l| l.mask.is_some()) {
            self.mask_mode = false;
        }
    }

    /// Set the decal down once something else happens: another tool, workspace, layer or
    /// material, or new work. On work that's gone, it's simply dropped.
    fn settle_decal(&mut self) {
        let Some(st) = self.decal.as_ref() else { return };
        if st.document != self.document || st.generation != self.mesh_generation {
            let gone = self.decal.take().map(|mut st| std::mem::take(&mut st.siblings)).unwrap_or_default();
            self.brush_engine.cancel(&self.rs.device, &self.rs.queue);
            self.end_decal_tiles(gone, true);
            return;
        }
        let same_layer = self.active_set == st.set
            && self.sets.get(st.set).and_then(|s| s.selected_layer()).is_some_and(|l| st.target.is(l, self.mask_mode));
        if self.tool != Tool::Decal || self.workspace != Workspace::Paint || !same_layer || self.unwrap_job.is_some() {
            if self.tool != Tool::Decal {
                // Another tool was picked: keep it rather than going back to the one before.
                self.pasting = None;
            }
            self.set_down_decal();
        }
    }

    /// The decal being placed, outlined with its handles, and a faint picture of the next one
    /// under the pointer at `ghost`.
    fn decal_overlay(&mut self, p: &egui::Painter, rect: Rect, ghost: Option<Pos2>) {
        let light = Color32::from_rgb(0xf4, 0xf2, 0xee);
        let shadow = Stroke::new(3.0, Color32::from_black_alpha(110));
        let handles = self.decal_handles(rect);
        if let Some(h) = &handles {
            p.add(egui::Shape::closed_line(h.corners.to_vec(), shadow));
            p.add(egui::Shape::closed_line(h.corners.to_vec(), Stroke::new(1.5, light)));
            p.line_segment([h.top, h.knob], shadow);
            p.line_segment([h.top, h.knob], Stroke::new(1.5, light));
            for c in h.corners {
                let r = Rect::from_center_size(c, Vec2::splat(9.0));
                p.rect(r, CornerRadius::same(2), light, Stroke::new(1.0, Color32::from_black_alpha(160)), egui::StrokeKind::Outside);
            }
            p.circle(h.knob, 6.0, pal().accent, Stroke::new(1.5, Color32::from_black_alpha(160)));
            p.circle(h.centre, 2.5, light, Stroke::new(1.0, Color32::from_black_alpha(160)));
        }

        // The next decal, faintly, where a click would put it.
        let Some(pos) = ghost else { return };
        if handles.is_some_and(|h| h.grip_at(pos).is_some()) || self.decal.as_ref().is_some_and(|s| s.grip.is_some()) {
            return;
        }
        self.sync_decal_picture();
        let key = self.camera.projection(rect.width() / rect.height().max(1.0)) * self.camera.view();
        let placed = match self.decal_ghost {
            Some((at, k, placed)) if at == pos && k == key => placed,
            _ => {
                let b = &self.brush;
                let aspect = self.decal_picture.as_ref().map_or(1.0, |(_, _, a, _)| *a);
                let placed = self.surface_at(pos, rect).map(|(point, normal, _)| {
                    let normal = self.decal_facing(pos, rect, normal);
                    decal::Placed::new(point, normal, self.camera.rot * Vec3::Y, self.model_size() * b.decal_size, b.decal_turn.to_radians(), aspect)
                });
                self.decal_ghost = Some((pos, key, placed));
                placed
            }
        };
        let (Some(placed), Some((_, thumb, aspect, _))) = (placed, &self.decal_picture) else { return };
        // The thumbnail fits the picture in a square: use just the picture's part of it.
        let (u, v) = if *aspect >= 1.0 { (0.5, 0.5 / aspect) } else { (0.5 * aspect, 0.5) };
        let uvs = [egui::pos2(0.5 - u, 0.5 - v), egui::pos2(0.5 + u, 0.5 - v), egui::pos2(0.5 + u, 0.5 + v), egui::pos2(0.5 - u, 0.5 + v)];
        let mut mesh = egui::Mesh::with_texture(thumb.id());
        let tint = Color32::from_white_alpha(150);
        // A row's copies drawn flat beside it: close enough to aim by.
        let b = &self.brush;
        for offset in placed.row(b.decal_count.clamp(1, MAX_DECAL_ROW), b.decal_gap) {
            let copy = decal::Placed { at: placed.at + offset, ..placed };
            let Some(h) = decal::Handles::new(&copy, self.to_screen(rect)) else { continue };
            let first = mesh.vertices.len() as u32;
            for (c, uv) in h.corners.iter().zip(uvs) {
                mesh.vertices.push(egui::epaint::Vertex { pos: *c, uv, color: tint });
            }
            mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
        p.add(egui::Shape::mesh(mesh));
        let span = placed.span(b.decal_count.clamp(1, MAX_DECAL_ROW), b.decal_gap);
        let Some(h) = decal::Handles::new(&span, self.to_screen(rect)) else { return };
        p.add(egui::Shape::closed_line(h.corners.to_vec(), Stroke::new(1.0, light.gamma_multiply(0.5))));
    }

    // ---------------------------------------------------------------- floating panels

    fn tool_rail(&mut self, ctx: &egui::Context, vp: Rect) {
        let resp = egui::Area::new(egui::Id::unique("tool_rail")).order(Order::Foreground).fixed_pos(vp.min + Vec2::splat(16.0)).show(ctx, |ui| {
            theme::panel_frame().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.vertical_centered(|ui| {
                    // On a short screen (an 8 inch tablet) the tools go two across, so the rail
                    // never runs off the bottom.
                    let room = vp.height() - 32.0 - 140.0;
                    let fit = ((room / 48.0).floor() as usize).clamp(5, Tool::ALL.len());
                    let rows = Tool::ALL.len().div_ceil(Tool::ALL.len().div_ceil(fit));
                    ui.horizontal_top(|ui| {
                        for column in Tool::ALL.chunks(rows) {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for &tool in column {
                                    let tip = format!("{}\n{}", commands::tip(Cmd::Tool(tool)), commands::get(Cmd::Tool(tool)).about);
                                    // On press, not release: a pen tap that slides a little still lands.
                                    if widgets::tapped(&widgets::icon_button(ui, tool.icon(), self.tool == tool, 44.0, &tip)) {
                                        match self.unavailable(Cmd::Tool(tool)) {
                                            Some(why) if tool == Tool::Blur => self.toast = Some((why, self.now)),
                                            _ => self.tool = tool,
                                        }
                                    }
                                }
                            });
                        }
                    });
                    ui.add_space(4.0);
                    let (line, _) = ui.allocate_exact_size(egui::vec2(32.0, 1.0), Sense::hover());
                    ui.painter().rect_filled(line, CornerRadius::ZERO, pal().panel_line);
                    ui.add_space(4.0);
                    let (puck, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
                    let p = ui.painter();
                    let back = puck.max - Vec2::splat(15.0);
                    p.circle(back, 11.0, self.secondary, Stroke::new(2.0, pal().panel));
                    if let Some(thumb) = self.back_dot_thumb() {
                        let r = Rect::from_center_size(back, Vec2::splat(22.0));
                        egui::Image::new((thumb.id(), r.size())).corner_radius(11).paint_at(ui, r);
                        ui.painter().circle_stroke(back, 12.5, Stroke::new(1.0, pal().swatch_ring));
                    }
                    let p = ui.painter();
                    let front = puck.min + Vec2::splat(17.0);
                    p.circle(front, 13.0, self.primary, Stroke::new(2.0, pal().panel));
                    if let (true, Some((_, thumb, _))) = (self.brush.use_texture, &self.brush_texture) {
                        let r = Rect::from_center_size(front, Vec2::splat(26.0));
                        egui::Image::new((thumb.id(), r.size())).corner_radius(13).paint_at(ui, r);
                    }
                    p.circle_stroke(front, 14.5, Stroke::new(1.0, pal().swatch_ring));
                    if resp.on_hover_text("Colour").clicked() {
                        self.colour_open = !self.colour_open;
                    }
                    let tip = format!("{}\n{}", commands::tip(Cmd::SwapColours), commands::get(Cmd::SwapColours).about);
                    if widgets::tapped(&widgets::icon_button(ui, icons::SWAP, false, 28.0, &tip)) {
                        self.run(Cmd::SwapColours);
                    }
                });
            });
        });
        self.rail_right = resp.response.rect.right() - vp.left();
        if self.colour_open {
            // Beside the rail, just under the brush bar (which can be two rows tall).
            let pos = egui::pos2(resp.response.rect.right() + 8.0, vp.top() + 120.0);
            let popover = egui::Area::new(egui::Id::unique("colour_popover")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    let w = 220.0;
                    ui.set_width(w);
                    // The picker sizes itself from the slider width.
                    ui.spacing_mut().slider_width = w;
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "Brush paints");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.colour_open = false;
                            }
                        });
                    });
                    // Three tabs for the front dot: its colour, its texture, and the material's
                    // quick adjustments (see `dots`). Colour and Texture are what the brush paints
                    // with; Material is where either is adjusted.
                    if !self.colour_was_open {
                        self.paints_tab = self.opening_tab();
                    }
                    self.colour_was_open = true;
                    let before = self.paints_tab;
                    widgets::segmented_fill(ui, &mut self.paints_tab, &[(PaintsTab::Colour, "Colour"), (PaintsTab::Texture, "Texture"), (PaintsTab::Material, "Material")], 30.0);
                    if self.paints_tab != before && self.paints_tab != PaintsTab::Material {
                        self.brush.use_texture = self.paints_tab == PaintsTab::Texture;
                        self.sync_brush_texture();
                    }
                    ui.add_space(8.0);
                    match self.paints_tab {
                        PaintsTab::Colour => {
                            widgets::colour_picker(ui, &mut self.primary, w);
                        }
                        PaintsTab::Texture => self.texture_picker(ui, w),
                        PaintsTab::Material => self.material_tab(ui, w),
                    }
                });
            });
            // A press anywhere else closes it (the rail is left alone, so the colour circles
            // still toggle it). The viewport doesn't paint with that press.
            let press = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
            if press.is_some_and(|p| !popover.response.rect.contains(p) && !resp.response.rect.contains(p)) {
                self.colour_open = false;
            }
        } else {
            self.colour_was_open = false;
        }
    }

    /// The Texture side of the colour popover: what to paint with, and how it lies on.
    fn texture_picker(&mut self, ui: &mut egui::Ui, w: f32) {
        let materials: Vec<mesh::Material> = self.mesh.as_ref().map(|m| m.materials.clone()).unwrap_or_default();
        let cols = 4;
        let gap = 6.0;
        let side = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        // A filter by name, and by what kind of thing it is ("metal", "wood"), forgiving typos.
        let filter_id = egui::Id::unique("texture filter");
        let mut filter = ui.data(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let edit = egui::TextEdit::singleline(&mut filter).hint_text("Filter: rust, wood, bricks…").desired_width(w - 34.0).min_size(egui::vec2(0.0, 26.0));
            ui.add(edit);
            if !filter.is_empty() && widgets::icon_button(ui, icons::X, false, 26.0, "Clear the filter").clicked() {
                filter.clear();
            }
        });
        ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
        ui.add_space(4.0);
        let mut choices: Vec<Option<Source>> = self
            .texture_choices()
            .into_iter()
            .filter(|src| {
                let name = src.name(&materials);
                let mut text: Vec<&str> = vec![name.as_str()];
                match src {
                    Source::Material(m) => text.extend_from_slice(m.material.tags()),
                    Source::Pattern(_) => text.push("pattern"),
                    Source::Model(_) => text.push("model"),
                    Source::File(_) => text.extend_from_slice(&["image", "file"]),
                    _ => {}
                }
                commands::loosely_matches(&filter, &text)
            })
            .map(Some)
            .collect();
        // The last tile opens an image file.
        choices.push(None);
        let mut chosen = None;
        let mut open = false;
        // Materials first, under their own heading, then patterns and images.
        let split = choices.iter().take_while(|c| matches!(c, Some(Source::Material(_)))).count();
        let (mats, rest) = choices.split_at(split);
        egui::ScrollArea::vertical().id_salt("texture grid").max_height(side * 3.6 + 60.0).auto_shrink([false, true]).show(ui, |ui| {
        if mats.is_empty() && rest.len() == 1 {
            ui.label(egui::RichText::new("Nothing matches. The tile below opens an image instead.").color(pal().text_3).size(12.0));
        }
        for (heading, group) in [("Materials", mats), ("Patterns and images", rest)] {
        if group.is_empty() {
            continue;
        }
        widgets::caps_label(ui, heading);
        ui.add_space(2.0);
        for row in group.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for choice in row {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                    let p = ui.painter_at(rect.expand(2.0));
                    match choice {
                        Some(src) => {
                            match self.texture_thumb(src) {
                                Some(t) => {
                                    egui::Image::new((t.id(), rect.size())).corner_radius(8).paint_at(ui, rect);
                                }
                                None => {
                                    p.rect_filled(rect, CornerRadius::same(8), pal().raised);
                                }
                            }
                            let on = self.brush.texture.as_ref() == Some(src);
                            if on {
                                p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                            } else if resp.hovered() {
                                p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                            }
                            if widgets::tapped(&resp.on_hover_text(src.name(&materials))) {
                                chosen = Some(src.clone());
                            }
                        }
                        None => {
                            let fill = if resp.hovered() { pal().raised } else { pal().seg_bg };
                            p.rect_filled(rect, CornerRadius::same(8), fill);
                            p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
                            p.text(rect.center(), Align2::CENTER_CENTER, icons::IMAGE_PLUS, theme::icon_font(20.0), pal().icon);
                            let tip = format!("{}\n{}", commands::get(Cmd::OpenBrushTexture).name, commands::get(Cmd::OpenBrushTexture).about);
                            if resp.on_hover_text(tip).clicked() {
                                open = true;
                            }
                        }
                    }
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        ui.add_space(4.0);
        }
        });
        if let Some(src) = chosen {
            self.pick_texture(src);
            // Picked, the popover's done: it sits over the model.
            self.colour_open = false;
        }
        if open {
            self.open_brush_texture();
        }
        if let Some(src) = &self.brush.texture {
            let name = src.name(&materials);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&name).color(pal().text_2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let c = commands::get(Cmd::FillNewLayer);
                    if widgets::button(ui, "Fill a new layer", false, 26.0).on_hover_text(c.about).clicked() {
                        self.run(Cmd::FillNewLayer);
                    }
                    let c = commands::get(Cmd::ResetMaterial);
                    if widgets::icon_action(ui, icons::RESET, true, 28.0, c.about).clicked() {
                        self.run(Cmd::ResetMaterial);
                    }
                });
            });
        }
        ui.add_space(8.0);

        widgets::caps_label(ui, "Lay it on");
        let options: Vec<(Projection, &str)> = Projection::ALL.iter().map(|p| (*p, p.name())).collect();
        widgets::segmented_fill(ui, &mut self.brush.projection, &options, 28.0);
        ui.add(egui::Label::new(egui::RichText::new(self.brush.projection.about()).color(pal().text_3).size(12.0)).wrap());
        ui.add_space(6.0);
        if self.brush.projection == Projection::View {
            self.stencil_controls(ui, w);
        }
        ui.add_space(4.0);
        // How big and which way it lies, and how much of each channel it paints, are the
        // Material tab's.
        hint(ui, "Scale, turn and the rest are in the Material tab");
    }

    /// Your colours: a strip of swatches under the brush bar that stays put while you paint.
    /// A tap picks one to paint with (Shift, or the pen's barrel button, sets the back colour
    /// the gradient ends on instead), and the button at the end keeps the colour you're on, or
    /// drops it when it's already there.
    fn colour_strip(&mut self, ctx: &egui::Context, vp: Rect) {
        if !self.brush.palette_shown {
            return;
        }
        let bar = self.brush_bar_rect;
        let (left, top, width) = if bar.is_positive() { (bar.left(), bar.bottom() + 6.0, bar.width()) } else { (vp.left() + (self.rail_right + 14.0).max(92.0), vp.top() + 100.0, 420.0) };
        let list = self.brush.palette.clone().unwrap_or_default();
        let now = [self.primary.r(), self.primary.g(), self.primary.b()];
        let (mut pick, mut back, mut drop, mut toggle) = (None, None, None, false);
        egui::Area::new(egui::Id::unique("colour_strip")).order(Order::Foreground).fixed_pos(egui::pos2(left, top)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_max_width(width);
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(icons::PALETTE.to_string()).font(theme::icon_font(15.0)).color(pal().text_3));
                    if list.is_empty() {
                        hint(ui, "Keep colours here to paint with again");
                    }
                    for &c in &list {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        let p = ui.painter();
                        p.rect_filled(rect, CornerRadius::same(8), Color32::from_rgb(c[0], c[1], c[2]));
                        let (ring, w) = if c == now { (pal().accent, 2.0) } else if resp.hovered() { (pal().text, 1.5) } else { (pal().swatch_ring, 1.0) };
                        p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(w, ring), egui::StrokeKind::Inside);
                        let shift = ui.input(|i| i.modifiers.shift);
                        if widgets::tapped(&resp) {
                            if shift { back = Some(c) } else { pick = Some(c) }
                        }
                        if resp.secondary_clicked() {
                            drop = Some(c);
                        }
                        resp.on_hover_text(format!("{}\nTap to paint with it; Shift+tap sets the back colour; right-click drops it", palette::hex(c)));
                    }
                    let kept = list.contains(&now);
                    let (icon, tip) = if kept {
                        (icons::MINUS, "Drop this colour from your colours")
                    } else if list.len() >= palette::MAX {
                        (icons::PLUS, "Your colours are full: drop one first (right-click it)")
                    } else {
                        (icons::PLUS, "Keep this colour in your colours")
                    };
                    if widgets::tapped(&widgets::icon_button(ui, icon, false, 26.0, tip)) {
                        toggle = true;
                    }
                });
            });
        });
        if let Some(c) = pick {
            self.primary = Color32::from_rgb(c[0], c[1], c[2]);
            // Picking a colour means painting with it, not with a texture.
            self.brush.use_texture = false;
        }
        if let Some(c) = back {
            self.secondary = Color32::from_rgb(c[0], c[1], c[2]);
        }
        if let Some(c) = drop {
            self.drop_colour(c);
        }
        if toggle {
            self.run(if list.contains(&now) { Cmd::ForgetColour } else { Cmd::SaveColour });
        }
    }

    /// Keep the colour being painted with in your colours.
    fn keep_colour(&mut self) {
        let c = [self.primary.r(), self.primary.g(), self.primary.b()];
        let list = self.brush.palette.get_or_insert_with(Vec::new);
        if palette::add(list, c) {
            self.toast = Some((format!("Kept {} in your colours", palette::hex(c)), self.now));
        } else if list.contains(&c) {
            self.toast = Some(("That colour is already in your colours".into(), self.now));
        } else {
            self.toast = Some(("Your colours are full: right-click one to drop it first".into(), self.now));
        }
    }

    fn drop_colour(&mut self, colour: palette::Colour) {
        if let Some(list) = self.brush.palette.as_mut() {
            palette::remove(list, colour);
        }
    }

    fn brush_bar(&mut self, ctx: &egui::Context, vp: Rect) {
        // Fits between the tool rail and the layers panel.
        let left = (self.rail_right + 14.0).max(92.0);
        let max_w = (vp.width() - left - 352.0 - 16.0 - 28.0).max(240.0);
        let bar = egui::Area::new(egui::Id::unique("brush_bar")).order(Order::Foreground).fixed_pos(vp.min + egui::vec2(left, 16.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                // One row when it fits, otherwise the pen and channel toggles drop to a second row,
                // and on a small screen each row wraps rather than running under the layers panel.
                let one_row = max_w >= 1640.0;
                ui.set_max_width(max_w);
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                let strokes = self.tool.strokes();
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(self.tool.name()).font(theme::medium(13.0)));
                    widgets::vdivider(ui, 24.0);
                    match self.tool {
                        t if t.strokes() => {
                            self.tip_button(ui);
                            self.presets_button(ui);
                            widgets::caps_label(ui, "Size");
                            widgets::size_slider(ui, &mut self.brush.size, 1.0, 500.0, 110.0);
                            slider_with_value(ui, "Opacity", &mut self.brush.opacity, BrushSettings::default().opacity, 0.0..=1.0, 80.0, pct, "");
                            slider_with_value(ui, "Flow", &mut self.brush.flow, BrushSettings::default().flow, 0.0..=1.0, 64.0, pct, "");
                            let round = self.brush.tip == brush_tip::Tip::Round;
                            ui.add_enabled_ui(round, |ui| {
                                ui.horizontal(|ui| slider_with_value(ui, "Hardness", &mut self.brush.hardness, BrushSettings::default().hardness, 0.0..=1.0, 64.0, pct, ""))
                                    .response
                                    .on_disabled_hover_text("Only the round tip has a hardness; shaped tips bring their own edge");
                            });
                            if t == Tool::Clone {
                                widgets::vdivider(ui, 24.0);
                                hint(ui, if self.clone_from.is_some() { "Ctrl+click to clone from somewhere else" } else { "Ctrl+click where to clone from" });
                            }
                            if t == Tool::Smudge {
                                widgets::vdivider(ui, 24.0);
                                hint(ui, "Drags the paint along; flow sets how far it carries");
                            }
                            if t == Tool::Blur {
                                slider_with_value(ui, "Soften", &mut self.brush.blur, BrushSettings::default().blur, 0.0..=1.0, 80.0, pct, "");
                            }
                            if one_row {
                                widgets::vdivider(ui, 24.0);
                                self.brush_toggles(ui);
                            }
                        }
                        Tool::Fill => {
                            slider_with_value(ui, "Opacity", &mut self.brush.opacity, BrushSettings::default().opacity, 0.0..=1.0, 80.0, pct, "");
                            widgets::vdivider(ui, 24.0);
                            self.channel_toggles(ui);
                            widgets::vdivider(ui, 24.0);
                            self.reach_controls(ui, true);
                            widgets::vdivider(ui, 24.0);
                            hint(ui, "Click, or drag a box over several; Shift+click fills the whole material");
                        }
                        Tool::Gradient => self.gradient_controls(ui),
                        Tool::Picker => hint(ui, "Click the model to pick up its colour and material"),
                        Tool::Decal => self.decal_controls(ui, one_row),
                        Tool::Select => {
                            self.select_shape_controls(ui);
                            if one_row {
                                widgets::vdivider(ui, 24.0);
                                self.select_options(ui);
                            }
                        }
                        _ => hint(ui, "Comes later, with smart layers"),
                    }
                });
                if self.tool == Tool::Select && !one_row {
                    ui.horizontal(|ui| self.select_options(ui));
                }
                if strokes && !one_row {
                    ui.horizontal_wrapped(|ui| self.brush_toggles(ui));
                }
                if self.tool == Tool::Decal && !one_row {
                    ui.horizontal(|ui| self.decal_actions(ui));
                }
            });
        });
        self.brush_bar_rect = bar.response.rect;
    }

    /// The Gradient tool: a band or rings, to the back colour or out to nothing, how strong.
    fn gradient_controls(&mut self, ui: &mut egui::Ui) {
        let shapes = [(false, "Band"), (true, "Rings")];
        widgets::segmented(ui, &mut self.brush.gradient_radial, &shapes, 28.0);
        // What it will look like, front colour to back (or to nothing), on a checker so a
        // fade shows.
        let (rect, _) = ui.allocate_exact_size(egui::vec2(72.0, 20.0), Sense::hover());
        let p = ui.painter_at(rect);
        let steps = 24;
        let (a, z) = (self.primary, self.secondary);
        let lerp = |x: u8, y: u8, t: f32| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
        for i in 0..steps {
            let t = (i as f32 + 0.5) / steps as f32;
            let cell = Rect::from_min_max(egui::pos2(rect.left() + rect.width() * i as f32 / steps as f32, rect.top()), egui::pos2(rect.left() + rect.width() * (i + 1) as f32 / steps as f32, rect.bottom()));
            if self.brush.gradient_fade {
                let back = if (i / 2) % 2 == 0 { Color32::from_gray(70) } else { Color32::from_gray(110) };
                p.rect_filled(cell, CornerRadius::ZERO, back);
                p.rect_filled(cell, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), ((1.0 - t) * 255.0) as u8));
            } else {
                p.rect_filled(cell, CornerRadius::ZERO, Color32::from_rgb(lerp(a.r(), z.r(), t), lerp(a.g(), z.g(), t), lerp(a.b(), z.b(), t)));
            }
        }
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, pal().swatch_ring), egui::StrokeKind::Inside);
        widgets::chip(ui, "Fade out", &mut self.brush.gradient_fade).on_hover_text("End in see-through paint instead of the back colour");
        slider_with_value(ui, "Opacity", &mut self.brush.opacity, BrushSettings::default().opacity, 0.0..=1.0, 80.0, pct, "");
        widgets::vdivider(ui, 24.0);
        hint(ui, "Drag across the model, front colour to back");
    }

    /// The Select tool's shapes, and what a new pick does to the selection.
    fn select_shape_controls(&mut self, ui: &mut egui::Ui) {
        let b = &mut self.brush;
        let shapes = [
            (Shape::Rectangle, "Rectangle"),
            (Shape::Ellipse, "Ellipse"),
            (Shape::Lasso, "Freehand lasso"),
            (Shape::Polygon, "Polygonal lasso"),
            (Shape::Magnetic, "Magnetic lasso"),
            (Shape::Wand, "Magic wand"),
            (Shape::Quick, "Quick select"),
            (Shape::Object, "Object select"),
        ]
        .map(|(s, n)| (s, n, commands::get(Cmd::SelectShape(s)).about));
        let before = b.select_shape;
        choice_menu(ui, "Shape", &mut b.select_shape, &shapes);
        if b.select_shape == Shape::Object {
            let units = selection::Unit::ALL.map(|u| (u, u.name(), commands::get(Cmd::ObjectUnit(u)).about));
            choice_menu(ui, "Takes", &mut b.select_unit, &units);
        }
        widgets::vdivider(ui, 24.0);
        widgets::segmented(ui, &mut b.select_combine, &[(Combine::New, "New"), (Combine::Add, "Add"), (Combine::Remove, "Subtract"), (Combine::Intersect, "Intersect")], 30.0);
        if b.select_shape != before {
            self.lasso = None;
        }
    }

    /// Feather, and for the wand and quick select how alike colours must be.
    fn select_options(&mut self, ui: &mut egui::Ui) {
        let b = &mut self.brush;
        slider_with_value(ui, "Feather", &mut b.feather, 0.0, 0.0..=64.0, 80.0, |v| format!("{v:.0}px"), "Soften the edge of each new pick by this many texels, so paint fades out at it");
        if matches!(b.select_shape, Shape::Wand | Shape::Quick) {
            slider_with_value(ui, "Similarity", &mut b.similarity, BrushSettings::default().similarity, 0.5..=1.0, 80.0, pct, "How alike a colour must be to join in: lower takes in more");
        }
        if b.select_shape == Shape::Wand {
            widgets::chip(ui, "Contiguous", &mut b.contiguous).on_hover_text("Only the area joined to where you click; off takes that colour everywhere on the material");
        }
        if b.select_shape == Shape::Quick {
            widgets::caps_label(ui, "Size");
            widgets::size_slider(ui, &mut b.size, 1.0, 500.0, 80.0);
        }
        widgets::vdivider(ui, 24.0);
        let key = |c| commands::key_label(c).unwrap_or_default();
        let how = match b.select_shape {
            Shape::Polygon => "Click the corners; click the first one, double-click or Enter closes. Backspace takes one back, Esc gives up. ",
            Shape::Magnetic => "Click along the outline and it snaps to edges. Click the start, double-click or Enter closes. Backspace takes one back. ",
            Shape::Lasso => "Draw round it and let go. ",
            Shape::Object => "Click a piece, or drag a box over several. ",
            _ => "",
        };
        hint(ui, &format!("{how}Shift adds, Ctrl takes away, Shift+Ctrl keeps what's in both, {} lets go", key(Cmd::Deselect)));
    }

    /// The Decal tool's row of the brush bar: picture, size, turn, opacity, then what it
    /// paints and what to do with the one being placed (on a second row when narrow).
    fn decal_controls(&mut self, ui: &mut egui::Ui, one_row: bool) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), pal().raised);
        if let Some((_, thumb, _, _)) = &self.decal_picture {
            let inner = rect.shrink(3.0);
            egui::Image::new((thumb.id(), inner.size())).paint_at(ui, inner);
        }
        let line = if self.decal_open { Stroke::new(2.0, pal().accent) } else if resp.hovered() { Stroke::new(1.0, pal().text_3) } else { Stroke::new(1.0, pal().panel_line) };
        p.rect_stroke(rect, CornerRadius::same(8), line, egui::StrokeKind::Inside);
        let tip = format!("Decal: {}\n{}", self.brush.decal.name(), commands::get(Cmd::DecalPicture).about);
        if widgets::tapped(&resp.on_hover_text(tip)) {
            self.decal_open = !self.decal_open;
        }
        if self.decal_open {
            self.decal_popover(ui.ctx(), rect);
        }
        // Size moves in doublings, so a rivet and a whole-side logo are both easy to reach.
        let b = &mut self.brush;
        let mut doublings = b.decal_size.max(0.002).log2();
        slider_with_value(ui, "Size", &mut doublings, BrushSettings::default().decal_size.log2(), -8.0..=0.0, 110.0, |v| pct(v.exp2()), "Across its longer side, as a share of the model's size. Drag a corner to size it on the model");
        b.decal_size = doublings.exp2();
        slider_with_value(ui, "Turn", &mut b.decal_turn, 0.0, -180.0..=180.0, 80.0, |v| format!("{v:.0}°"), "Drag the knob above it to turn it on the model; Shift keeps to steps of 15°");
        slider_with_value(ui, "Opacity", &mut b.decal_opacity, 1.0, 0.0..=1.0, 64.0, pct, "");
        if one_row {
            widgets::vdivider(ui, 24.0);
            self.decal_actions(ui);
        }
    }

    /// What the decal paints, and setting down or removing the one being placed.
    fn decal_actions(&mut self, ui: &mut egui::Ui) {
        self.decal_channel_toggles(ui);
        widgets::vdivider(ui, 24.0);
        if self.decal.is_some() {
            let set_down = commands::get(Cmd::SetDownDecal);
            if widgets::button(ui, "Set down", true, 28.0).on_hover_text(format!("{}\n{}", commands::tip(Cmd::SetDownDecal), set_down.about)).clicked() {
                self.run(Cmd::SetDownDecal);
            }
            let remove = commands::get(Cmd::RemoveDecal);
            if widgets::button(ui, "Remove", false, 28.0).on_hover_text(format!("{}\n{}", commands::tip(Cmd::RemoveDecal), remove.about)).clicked() {
                self.run(Cmd::RemoveDecal);
            }
            hint(ui, "Drag it, a corner or the knob to move, size and turn it. Tap to stamp another");
        } else {
            hint(ui, "Click the model to place it, and keep clicking to stamp more");
        }
    }

    /// Decal pictures, recent decal images, a tile that opens another, and how each new one
    /// varies.
    fn decal_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let w = 296.0;
        let popover = egui::Area::new(egui::Id::unique("decal_popover")).order(Order::Foreground).fixed_pos(button.left_bottom() + egui::vec2(-14.0, 18.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Decal");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                            self.decal_open = false;
                        }
                        // How decals are laid, not which picture: that stays.
                        let b = &mut self.brush;
                        let d = BrushSettings::default();
                        let now = (b.decal_depth, b.decal_count, b.decal_gap, b.decal_from_view, b.decal_wrap, b.decal_size_varies, b.decal_turn_varies);
                        let start = (d.decal_depth, d.decal_count, d.decal_gap, d.decal_from_view, d.decal_wrap, d.decal_size_varies, d.decal_turn_varies);
                        if widgets::reset_all(ui, now != start, "how decals are laid") {
                            (b.decal_depth, b.decal_count, b.decal_gap, b.decal_from_view, b.decal_wrap, b.decal_size_varies, b.decal_turn_varies) = start;
                        }
                    });
                });
                self.decal_grid(ui, w);
                // Lettering: numbers, labels and warnings, in the brush's colour.
                widgets::caps_label(ui, "Lettering");
                ui.add_space(2.0);
                let mut place_text = false;
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::multiline(&mut self.decal_text).hint_text("A-113, DANGER, 07, 🔥…").desired_rows(1).desired_width(w - 70.0).min_size(egui::vec2(0.0, 28.0)));
                    place_text |= r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
                    place_text |= ui.add_enabled_ui(!self.decal_text.trim().is_empty(), |ui| widgets::button(ui, "Use", true, 28.0)).inner.on_hover_text("Place this lettering, in the brush colour").clicked();
                });
                let before = self.decal_text_style;
                widgets::segmented_fill(ui, &mut self.decal_text_style, &decal::TextStyle::ALL.map(|s| (s, s.name())), 28.0);
                let restyled = before != self.decal_text_style && matches!(self.brush.decal, decal::Source::Text { .. });
                let refont = self.font_row(ui, w) && matches!(self.brush.decal, decal::Source::Text { .. });
                if (place_text || restyled || refont) && !self.decal_text.trim().is_empty() {
                    let c = self.primary;
                    self.choose_decal(decal::Source::Text { text: self.decal_text.trim().to_owned(), style: self.decal_text_style, colour: [c.r(), c.g(), c.b()], font: self.decal_font.clone() });
                }
                ui.add_space(4.0);
                ui.label(egui::RichText::new(self.brush.decal.name()).color(pal().text_2));
                hint(ui, "A PNG with a see-through background places just its shape. Pick any map of a texture set and its height, roughness and metal come too");
                ui.add_space(6.0);
                let b = &mut self.brush;
                if self.decal_picture.as_ref().is_some_and(|(.., h)| *h) {
                    widgets::caps_label(ui, "Bumps");
                    ui.add_space(2.0);
                    row_slider(ui, "Depth", &mut b.decal_depth, 1.0, 0.0..=2.0, w, pct).on_hover_text("How deep its bumps go: 100% as the picture has them, 0% flat");
                    ui.add_space(4.0);
                }
                widgets::caps_label(ui, "In a row");
                ui.add_space(2.0);
                let mut count = b.decal_count.clamp(1, MAX_DECAL_ROW) as f32;
                row_slider(ui, "Copies", &mut count, 1.0, 1.0..=MAX_DECAL_ROW as f32, w, |v| format!("{v:.0}"))
                    .on_hover_text("Lay copies side by side along its width, like a row of rivets down a seam. Turn it to turn the row");
                b.decal_count = count.round() as u32;
                if b.decal_count > 1 {
                    row_slider(ui, "Gap", &mut b.decal_gap, 1.0, 0.0..=6.0, w, pct).on_hover_text("The space between copies, as a share of one's width");
                }
                ui.add_space(4.0);
                widgets::caps_label(ui, "Laid on");
                ui.add_space(2.0);
                widgets::segmented_fill(ui, &mut b.decal_from_view, &[(false, "Facing out"), (true, "From the view")], 28.0);
                hint(ui, if b.decal_from_view {
                    "Projected the way you're looking, so it carries over edges and curves as you see it"
                } else {
                    "Lies flat on the surface where you click, whichever way you're looking"
                });
                ui.add_space(2.0);
                widgets::chip(ui, "Own layer", &mut b.decal_own_layer).on_hover_text("Each decal goes on a layer of its own, which keeps it to move, turn, size, retype or change later (Edit decal) until you flatten it. Off sets it down as paint on the selected layer");
                widgets::chip(ui, "Wrap round edges", &mut b.decal_wrap)
                    .on_hover_text("Bend it over edges where the faces meet smoothly, like a sticker on a rounded corner, instead of stretching it down the far side. It stops at sharp edges");
                ui.add_space(4.0);
                widgets::caps_label(ui, "Each new one varies");
                ui.add_space(2.0);
                row_slider(ui, "Size", &mut b.decal_size_varies, 0.0, 0.0..=0.9, w, pct).on_hover_text("How much smaller each decal you place can come out");
                row_slider(ui, "Turn", &mut b.decal_turn_varies, 0.0, 0.0..=1.0, w, pct).on_hover_text("How far each decal you place can turn; 100% turns each one any way");
            });
        });
        // A press anywhere else closes it; the picture button toggles it itself.
        let press = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.decal_open = false;
        }
    }

    fn decal_grid(&mut self, ui: &mut egui::Ui, w: f32) {
        let cols = 5;
        let gap = 6.0;
        let side = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        // Your own pictures first, with the way to add one, then the built-ins by kind.
        let mut yours: Vec<Option<decal::Source>> = self.tips.recent_decals().iter().cloned().map(|p| Some(decal::Source::File(p))).collect();
        yours.extend([None, None]);
        let mut sections: Vec<(String, Vec<Option<decal::Source>>)> = vec![("Your pictures".to_owned(), yours)];
        // Your packs, then the built-ins by kind.
        for pack in &self.decal_packs {
            sections.push((pack.name.clone(), pack.decals.iter().map(|e| Some(decal::Source::File(e.path.clone()))).collect()));
        }
        for g in decal::Group::ALL {
            sections.push((g.name().to_owned(), decal::Kind::ALL.into_iter().filter(|k| k.group() == g).map(|k| Some(decal::Source::BuiltIn(k))).collect()));
        }
        let names: std::collections::HashMap<PathBuf, String> =
            self.decal_packs.iter().flat_map(|k| k.decals.iter().map(|e| (e.path.clone(), e.name.clone()))).collect();
        let mut chosen = None;
        let mut open = false;
        let mut add_pack = false;
        let mut remove_pack = None;
        egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
            for (heading, choices) in &sections {
                widgets::caps_label(ui, heading);
                ui.add_space(2.0);
                for row in choices.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for choice in row {
                            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                            let p = ui.painter_at(rect.expand(2.0));
                            match choice {
                                Some(src) => {
                                    p.rect_filled(rect, CornerRadius::same(8), pal().raised);
                                    if let Some(t) = self.decal_thumb(src) {
                                        let inner = rect.shrink(side * 0.08);
                                        egui::Image::new((t.id(), inner.size())).paint_at(ui, inner);
                                    }
                                    if self.brush.decal == *src {
                                        p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                                    } else if resp.hovered() {
                                        p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                                    }
                                    let name = match src {
                                        decal::Source::File(p) => names.get(p).cloned().unwrap_or_else(|| src.name()),
                                        _ => src.name(),
                                    };
                                    let resp = resp.on_hover_text(name);
                                    if widgets::tapped(&resp) {
                                        chosen = Some(src.clone());
                                    }
                                    let removable = match src {
                                        decal::Source::File(p) => self.decal_packs.iter().any(|k| !k.bundled && k.decals.iter().any(|e| e.path == *p)),
                                        _ => false,
                                    };
                                    if removable {
                                        resp.context_menu(|ui| {
                                            if ui.button(format!("Remove the {heading} pack")).clicked() {
                                                remove_pack = Some(heading.clone());
                                                ui.close();
                                            }
                                        });
                                    }
                                }
                                None => {
                                    let fill = if resp.hovered() { pal().raised } else { pal().seg_bg };
                                    p.rect_filled(rect, CornerRadius::same(8), fill);
                                    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
                                    // The last tile adds a whole folder of decals; the one before, one picture.
                                    let folder = choices.last().is_some_and(|l| std::ptr::eq(l, choice));
                                    let (icon, cmd) = if folder { (icons::FOLDER_OPEN, Cmd::AddDecals) } else { (icons::IMAGE_PLUS, Cmd::OpenDecal) };
                                    p.text(rect.center(), Align2::CENTER_CENTER, icon, theme::icon_font(20.0), pal().icon);
                                    let c = commands::get(cmd);
                                    if resp.on_hover_text(format!("{}\n{}", c.name, c.about)).clicked() {
                                        if folder {
                                            add_pack = true;
                                        } else {
                                            open = true;
                                        }
                                    }
                                }
                            }
                        }
                    });
                    ui.add_space(gap - ui.spacing().item_spacing.y);
                }
                ui.add_space(4.0);
            }
        });
        if let Some(src) = chosen {
            self.choose_decal(src);
        }
        if open {
            self.open_decal();
        }
        if add_pack {
            self.add_decals();
        }
        if let Some(name) = remove_pack
            && let Some(pack) = self.decal_packs.iter().find(|k| k.name == name).cloned()
        {
            match decal_library::remove_pack(&pack) {
                Ok(()) => self.toast = Some((format!("Removed the {name} pack."), self.now)),
                Err(e) => self.toast = Some((format!("Couldn't remove {name}: {e:#}"), self.now)),
            }
            self.decal_packs = decal_library::packs();
        }
    }

    /// The tip's picture at the start of the brush bar; it opens the tip popover.
    fn tip_button(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), pal().raised);
        if let Some((_, thumb)) = &self.brush_stamp {
            egui::Image::new((thumb.id(), rect.size())).corner_radius(8).paint_at(ui, rect.shrink(1.0));
        }
        let line = if self.tip_open { Stroke::new(2.0, pal().accent) } else if resp.hovered() { Stroke::new(1.0, pal().text_3) } else { Stroke::new(1.0, pal().panel_line) };
        p.rect_stroke(rect, CornerRadius::same(8), line, egui::StrokeKind::Inside);
        let tip = format!("Brush tip: {}\n{}", self.brush.tip.name(), commands::get(Cmd::BrushTip).about);
        if widgets::tapped(&resp.on_hover_text(tip)) {
            self.tip_open = !self.tip_open;
        }
        if self.tip_open {
            self.tip_popover(ui.ctx(), rect);
        }
    }

    /// Tip shapes, how dabs vary along the stroke, and the grain.
    fn tip_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let w = 296.0;
        let popover = egui::Area::new(egui::Id::unique("tip_popover")).order(Order::Foreground).fixed_pos(button.left_bottom() + egui::vec2(-14.0, 18.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Brush tip");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                            self.tip_open = false;
                        }
                        let suggested = self.brush.tip.suggested();
                        if widgets::reset_all(ui, self.brush.dynamics != suggested, "this tip's spacing, scatter and grain") {
                            self.brush.dynamics = suggested;
                        }
                    });
                });
                self.tip_grid(ui, w);
                ui.label(egui::RichText::new(self.brush.tip.name()).color(pal().text_2));
                hint(ui, "Picking a tip sets the spacing, scatter and grain that suit it");
                ui.add_space(6.0);

                let s = self.brush.tip.suggested();
                let d = &mut self.brush.dynamics;
                widgets::caps_label(ui, "Along the stroke");
                ui.add_space(2.0);
                row_slider(ui, "Spacing", &mut d.spacing, s.spacing, MIN_SPACING..=1.5, w, pct)
                    .on_hover_text("The gap between dabs, as a share of the brush size. Wide gaps leave a trail of separate marks");
                row_slider(ui, "Scatter", &mut d.scatter, s.scatter, 0.0..=1.5, w, pct).on_hover_text("How far dabs stray from the line you draw");
                row_slider(ui, "Angle", &mut d.angle, s.angle, -180.0..=180.0, w, |v| format!("{v:.0}°"));
                ui.horizontal(|ui| {
                    ui.add_space(96.0);
                    widgets::chip(ui, "Follows the stroke", &mut d.follow)
                        .on_hover_text("Turn the tip with the stroke's direction, so a flat tip stays side-on as you curve");
                    widgets::chip(ui, "Pen lean", &mut d.tilt)
                        .on_hover_text("Turn the tip the way the pen leans, like a flat nib or a chisel marker");
                });
                ui.add_space(4.0);
                widgets::caps_label(ui, "Each dab varies");
                ui.add_space(2.0);
                row_slider(ui, "Size", &mut d.size_jitter, s.size_jitter, 0.0..=1.0, w, pct).on_hover_text("How much smaller a dab can come out");
                row_slider(ui, "Angle", &mut d.angle_jitter, s.angle_jitter, 0.0..=1.0, w, pct).on_hover_text("How far a dab can turn; 100% turns each one any way");
                row_slider(ui, "Opacity", &mut d.opacity_jitter, s.opacity_jitter, 0.0..=1.0, w, pct).on_hover_text("How much fainter a dab can come out");
                ui.add_space(4.0);

                widgets::caps_label(ui, "Grain");
                ui.add_space(2.0);
                self.grain_tiles(ui, w);
                let s = self.brush.tip.suggested();
                let d = &mut self.brush.dynamics;
                if d.grain != Grain::None {
                    ui.add_space(4.0);
                    row_slider(ui, "Depth", &mut d.grain_depth, s.grain_depth, 0.0..=1.0, w, pct)
                        .on_hover_text("How bare the grain's low points stay. Press harder, or raise opacity, to fill them");
                    let mut doublings = d.grain_scale.max(1e-3).log2();
                    row_slider(ui, "Scale", &mut doublings, s.grain_scale.max(1e-3).log2(), -3.0..=3.0, w, |v| format!("×{:.2}", v.exp2()));
                    d.grain_scale = doublings.exp2();
                }
            });
        });
        // A press anywhere else closes it; the tip button toggles it itself.
        let press = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.tip_open = false;
        }
    }

    /// A tile for each grain, showing it, and None.
    fn grain_tiles(&mut self, ui: &mut egui::Ui, w: f32) {
        let gap = 6.0;
        let side = ((w - gap * (Grain::ALL.len() as f32 - 1.0)) / Grain::ALL.len() as f32).floor();
        let mut chosen = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for g in Grain::ALL {
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                let p = ui.painter_at(rect.expand(2.0));
                p.rect_filled(rect, CornerRadius::same(8), if g == Grain::None && !resp.hovered() { pal().seg_bg } else { pal().raised });
                match self.grain_thumb(g) {
                    Some(t) => {
                        egui::Image::new((t.id(), rect.size())).corner_radius(8).paint_at(ui, rect.shrink(2.0));
                    }
                    None => {
                        p.text(rect.center(), Align2::CENTER_CENTER, "None", egui::FontId::proportional(12.0), pal().text_2);
                    }
                }
                if self.brush.dynamics.grain == g {
                    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                } else if resp.hovered() {
                    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                }
                if widgets::tapped(&resp.on_hover_text(g.name())) {
                    chosen = Some(g);
                }
            }
        });
        if let Some(g) = chosen {
            self.brush.dynamics.grain = g;
        }
        if self.brush.dynamics.grain != Grain::None {
            ui.label(egui::RichText::new(self.brush.dynamics.grain.name()).color(pal().text_2));
        }
    }

    /// The picker's picture of a grain, made the first time it's asked for. None for no grain.
    fn grain_thumb(&mut self, g: Grain) -> Option<egui::TextureHandle> {
        if let Some((_, t)) = self.grain_thumbs.iter().find(|(q, _)| *q == g) {
            return Some(t.clone());
        }
        let img = brush_tip::grain(g)?;
        let t = self.ctx.load_texture("grain thumb", brush_tip::thumbnail(&img, 96), egui::TextureOptions::LINEAR);
        self.grain_thumbs.push((g, t.clone()));
        Some(t)
    }

    /// Built-in tips, recent tip images, and a tile that opens another.
    fn tip_grid(&mut self, ui: &mut egui::Ui, w: f32) {
        let cols = 5;
        let gap = 6.0;
        let side = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        let mut choices: Vec<Option<brush_tip::Tip>> = brush_tip::Tip::built_in().into_iter().map(Some).collect();
        choices.extend(self.tips.recent_stamps().iter().cloned().map(|p| Some(brush_tip::Tip::File(p))));
        choices.push(None);
        let mut chosen = None;
        let mut open = false;
        for row in choices.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for choice in row {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                    let p = ui.painter_at(rect.expand(2.0));
                    match choice {
                        Some(tip) => {
                            p.rect_filled(rect, CornerRadius::same(8), pal().raised);
                            if let Some(t) = self.tip_thumb(tip) {
                                // Inset, so a tip that fills its square still reads as a shape.
                                let inner = rect.shrink(side * 0.1);
                                egui::Image::new((t.id(), inner.size())).paint_at(ui, inner);
                            }
                            if self.brush.tip == *tip {
                                p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                            } else if resp.hovered() {
                                p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                            }
                            if widgets::tapped(&resp.on_hover_text(tip.name())) {
                                chosen = Some(tip.clone());
                            }
                        }
                        None => {
                            let fill = if resp.hovered() { pal().raised } else { pal().seg_bg };
                            p.rect_filled(rect, CornerRadius::same(8), fill);
                            p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
                            p.text(rect.center(), Align2::CENTER_CENTER, icons::IMAGE_PLUS, theme::icon_font(20.0), pal().icon);
                            let c = commands::get(Cmd::OpenBrushTip);
                            if resp.on_hover_text(format!("{}\n{}", c.name, c.about)).clicked() {
                                open = true;
                            }
                        }
                    }
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        if let Some(tip) = chosen {
            self.choose_tip(tip);
        }
        if open {
            self.open_brush_tip();
        }
    }

    fn brush_toggles(&mut self, ui: &mut egui::Ui) {
        widgets::caps_label(ui, "Pen");
        let pen = self.pen.status();
        let live = (pen.active && pen.sample.touching).then_some(pen.sample.pressure);
        let thumb = widgets::pressure_curve(ui, egui::vec2(36.0, 28.0), &self.brush.curve, live);
        let tip = match (&pen.device, &pen.problem) {
            (Some(name), _) => format!("Pressure curve\n{name}"),
            (None, Some(problem)) => format!("Pressure curve\nNo pen: {problem}"),
            (None, None) => "Pressure curve".to_owned(),
        };
        let anchor = thumb.rect.left_bottom() + egui::vec2(-12.0, 18.0);
        if thumb.on_hover_text(tip).clicked() {
            self.pen_open = !self.pen_open;
            ui.ctx().request_repaint();
        }
        if self.pen_open {
            self.pen_popover(ui.ctx(), anchor);
        }
        widgets::chip(ui, "Size", &mut self.brush.pen_size).on_hover_text("Pen pressure changes brush size");
        widgets::chip(ui, "Opacity", &mut self.brush.pen_opacity).on_hover_text("Pen pressure changes opacity");
        widgets::chip(ui, "Tilt", &mut self.brush.pen_tilt).on_hover_text("Pen tilt flattens the brush");
        widgets::vdivider(ui, 24.0);
        if self.mask_mode {
            hint(ui, "Dark hides the layer, light shows it");
        } else {
            self.channel_toggles(ui);
        }
        widgets::vdivider(ui, 24.0);
        self.reach_controls(ui, false);
        widgets::vdivider(ui, 24.0);
        let mask = self.mirror_mask();
        let mut on = mask != 0;
        let tip = format!("{}\nPaint the other side too, mirrored across the model's middle or a point you pick", commands::tip(Cmd::Mirror(Axis::X)));
        if widgets::chip(ui, "Mirror", &mut on).on_hover_text(tip).clicked() {
            self.brush.mirror_axes = if on { Axis::X.bit() } else { 0 };
            self.brush.mirror = None;
            self.picking_mirror_centre &= on;
        }
        if mask != 0 {
            // Any of the three, together: X and Z paint four ways.
            for axis in [Axis::X, Axis::Y, Axis::Z] {
                let mut lit = mask & axis.bit() != 0;
                let label = ["X", "Y", "Z"][axis.index()];
                if widgets::chip(ui, label, &mut lit).on_hover_text(commands::get(Cmd::Mirror(axis)).about).clicked() {
                    self.toggle_mirror(axis);
                }
            }
            let mut picking = self.picking_mirror_centre;
            let label = if self.brush.mirror_centre.is_some() { "Centre: picked" } else { "Centre: middle" };
            if widgets::chip(ui, label, &mut picking).on_hover_text(commands::get(Cmd::MirrorCentre).about).clicked() {
                self.run(Cmd::MirrorCentre);
            }
            if self.brush.mirror_centre.is_some() && widgets::button(ui, "Middle", false, 28.0).on_hover_text(commands::get(Cmd::MirrorMiddle).about).clicked() {
                self.run(Cmd::MirrorMiddle);
            }
        }
        // Radial: copies of the stroke turned round an axis, with the mirrors if they're on.
        let mut radial = self.brush.radial_axis.is_some();
        let tip = "Paint copies of each stroke turned round an axis, like the spokes of a wheel, a gear or a barrel's hoops";
        if widgets::chip(ui, "Radial", &mut radial).on_hover_text(tip).clicked() {
            self.run(Cmd::Radial(self.brush.radial_axis.unwrap_or(Axis::Y)));
        }
        if let Some(on) = self.brush.radial_axis {
            for axis in [Axis::X, Axis::Y, Axis::Z] {
                let mut lit = on == axis;
                if widgets::chip(ui, ["X", "Y", "Z"][axis.index()], &mut lit).on_hover_text(commands::get(Cmd::Radial(axis)).about).clicked() {
                    self.brush.radial_axis = Some(axis);
                }
            }
            for n in [3u8, 4, 6, 8, 12] {
                let mut lit = self.brush.radial_count == n as u32;
                if widgets::chip(ui, &format!("{n}x"), &mut lit).on_hover_text(commands::get(Cmd::RadialCount(n)).about).clicked() {
                    self.run(Cmd::RadialCount(n));
                }
            }
        }
    }

    /// Whether strokes (or fills) reach everything under them or keep to one face.
    fn reach_controls(&mut self, ui: &mut egui::Ui, fill: bool) {
        widgets::caps_label(ui, if fill { "Fills" } else { "Paints on" });
        let b = &mut self.brush;
        let reach = if fill {
            let options = Reach::FILLS.map(|(r, n, _)| (r, n, commands::get(Cmd::FillReach(r)).about));
            choice_menu(ui, "", &mut b.fill_reach, &options);
            &mut b.fill_reach
        } else {
            widgets::segmented(ui, &mut b.stroke_reach, &[(Reach::All, "Everything"), (Reach::Face, "One face")], 30.0);
            &mut b.stroke_reach
        };
        if *reach == Reach::Face {
            slider_with_value(ui, "Edge", &mut b.edge_angle, BrushSettings::default().edge_angle, 5.0..=90.0, 64.0, |v| format!("{v:.0}°"), "Where one face ends: a bend sharper than this. Lower keeps to flatter parts; higher follows rounder ones");
        } else if !fill && self.flat.is_some() {
            widgets::chip(ui, "Across seams", &mut b.across_seams).on_hover_text(commands::get(Cmd::AcrossSeams).about);
        }
    }

    /// Which channels the brush and fill paint.
    fn channel_toggles(&mut self, ui: &mut egui::Ui) {
        widgets::caps_label(ui, "Paints");
        widgets::chip(ui, "Colour", &mut self.brush.paint_colour).on_hover_text("This brush paints base colour");
        widgets::chip(ui, "Rough", &mut self.brush.paint_rough).on_hover_text("This brush paints roughness");
        widgets::chip(ui, "Metal", &mut self.brush.paint_metal).on_hover_text("This brush paints metalness");
        widgets::chip(ui, "Height", &mut self.brush.paint_height).on_hover_text("This brush paints height (bumps)");
        // The effects in one chip that names those on, so the bar stays short on a small tablet.
        let b = &self.brush;
        let on: Vec<&str> = [
            (b.paint_glow, "Glow"),
            (b.paint_alpha, "Alpha"),
            (b.paint_coat, "Coat"),
            (b.paint_sheen, "Sheen"),
            (b.paint_subsurface, "Subsurface"),
            (b.paint_aniso, "Anisotropy"),
            (b.paint_transmission, "Transmission"),
        ]
            .into_iter()
            .filter_map(|(o, n)| o.then_some(n))
            .collect();
        let label = if on.is_empty() { "Effects".to_owned() } else { format!("Effects: {}", on.join(", ")) };
        let mut lit = !on.is_empty();
        let r = widgets::chip(ui, &label, &mut lit).on_hover_text("Glow, alpha, clear coat, sheen, subsurface, anisotropy and transmission: what else the brush paints");
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(300.0);
            for (cmd, label) in [
                (Cmd::PaintGlow, "Glow: light of its own colour"),
                (Cmd::PaintAlpha, "Alpha: cut parts away"),
                (Cmd::PaintCoat, "Coat: a glossy varnish"),
                (Cmd::PaintSheen, "Sheen: the soft rim of cloth"),
                (Cmd::PaintSubsurface, "Subsurface: light passing into skin, wax, leaves"),
                (Cmd::PaintAniso, "Anisotropy: brushed metal, hair, satin"),
                (Cmd::PaintTransmission, "Transmission: glass, water, frosted plastic"),
            ] {
                let b = &mut self.brush;
                let flag = match cmd {
                    Cmd::PaintGlow => &mut b.paint_glow,
                    Cmd::PaintAlpha => &mut b.paint_alpha,
                    Cmd::PaintCoat => &mut b.paint_coat,
                    Cmd::PaintSheen => &mut b.paint_sheen,
                    Cmd::PaintSubsurface => &mut b.paint_subsurface,
                    Cmd::PaintTransmission => &mut b.paint_transmission,
                    _ => &mut b.paint_aniso,
                };
                ui.checkbox(flag, label).on_hover_text(commands::get(cmd).about);
            }
            if self.brush.paint_transmission {
                self.glass_controls(ui);
            }
            ui.label(egui::RichText::new("How much of each: Brush paints, beside the colour").color(pal().text_3).size(12.0));
        });
    }

    /// What the Effects chip shows once Transmission is on: a few starting points, and how the
    /// material bends light and how thick it is (the colour painted is the tint, and Rough
    /// makes it frosted or murky).
    fn glass_controls(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        widgets::caps_label(ui, "See-through starting points");
        // Tint, roughness, transmission, IOR and depth for each: the brush takes the first three.
        const STARTS: [(&str, [u8; 3], f32, f32, f32, f32); 6] = [
            ("Clear glass", [236, 246, 242], 0.03, 1.0, 1.5, 0.05),
            ("Water", [200, 228, 240], 0.02, 1.0, 1.33, 0.3),
            ("Frosted plastic", [240, 244, 246], 0.55, 0.9, 1.5, 0.03),
            ("Green bottle", [70, 140, 90], 0.04, 1.0, 1.5, 0.05),
            ("Tea", [196, 112, 44], 0.05, 0.9, 1.33, 0.25),
            ("Milk", [246, 243, 234], 0.6, 0.55, 1.33, 0.15),
        ];
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            for (n, start) in STARTS.iter().enumerate() {
                if ui.small_button(start.0).on_hover_text("Set the brush colour, roughness and transmission, and this material's bend and depth").clicked() {
                    chosen = Some(n);
                }
            }
        });
        if let Some(n) = chosen {
            let (_, c, rough, trans, ior, depth) = STARTS[n];
            self.primary = Color32::from_rgb(c[0], c[1], c[2]);
            let b = &mut self.brush;
            (b.paint_colour, b.paint_rough, b.rough, b.paint_transmission, b.transmission) = (true, true, rough, true, trans);
            if let Some(set) = self.sets.get_mut(self.active_set) {
                set.glass = texset::Glass { ior, depth };
            }
        }
        if let Some(set) = self.sets.get_mut(self.active_set) {
            ui.horizontal(|ui| {
                ui.add_sized([70.0, 18.0], egui::Label::new("Bend (IOR)"));
                ui.add(egui::Slider::new(&mut set.glass.ior, texset::Glass::IOR_RANGE).fixed_decimals(2).show_value(true))
                    .on_hover_text("How much light bends going in: water 1.33, glass 1.5, diamond 2.4. This material's, not the brush's.");
            });
            ui.horizontal(|ui| {
                ui.add_sized([70.0, 18.0], egui::Label::new("Depth"));
                ui.add(egui::Slider::new(&mut set.glass.depth, texset::Glass::DEPTH_RANGE).fixed_decimals(2).show_value(true))
                    .on_hover_text("How thick it is, against the model's size: 0 is a thin pane that bends nothing, more bends and tints more. This material's, not the brush's.");
            });
        }
        ui.label(egui::RichText::new("The colour you paint is the tint: green for bottle glass, amber for tea").color(pal().text_3).size(12.0));
    }

    /// Pressure curve settings, opened from the curve thumbnail in the brush bar.
    fn pen_popover(&mut self, ctx: &egui::Context, pos: Pos2) {
        let pen = self.pen.status();
        egui::Area::new(egui::Id::unique("pen_popover")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(240.0);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Pen pressure");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                            self.pen_open = false;
                        }
                        let b = &mut self.brush;
                        let d = BrushSettings::default();
                        if widgets::reset_all(ui, b.curve != d.curve || b.steady != d.steady || b.catch_up != d.catch_up, "pen pressure") {
                            (b.curve, b.steady, b.catch_up) = (d.curve, d.steady, d.catch_up);
                        }
                    });
                });
                let live = (pen.active && pen.sample.touching).then_some(pen.sample.pressure);
                widgets::pressure_curve(ui, egui::vec2(240.0, 140.0), &self.brush.curve, live);
                ui.add_space(6.0);
                labelled_slider(ui, "Softness", &mut self.brush.curve.softness, 0.0, -1.0..=1.0, 240.0, |v| {
                    match v {
                        v if v < -0.05 => format!("Firm {:.0}", -v * 100.0),
                        v if v > 0.05 => format!("Soft {:.0}", v * 100.0),
                        _ => "Even".to_owned(),
                    }
                });
                labelled_slider(ui, "Lightest touch", &mut self.brush.curve.minimum, 0.0, 0.0..=0.8, 240.0, pct);
                labelled_slider(ui, "Steady", &mut self.brush.steady, 0.0, 0.0..=1.0, 240.0, |v| if v < 0.005 { "Off".to_owned() } else { pct(v) })
                    .on_hover_text("The brush trails the pen on a string, so a shaky hand still draws a smooth line. More is steadier, and lags further behind");
                if self.brush.steady > 0.005 {
                    ui.checkbox(&mut self.brush.catch_up, "Catch up at the end")
                        .on_hover_text("When the pen lifts, finish the stroke to where the pen is, rather than where the string left the brush");
                }
                let status = match (&pen.device, &pen.problem) {
                    (Some(name), _) if pen.active => {
                        format!("{name}\n{} levels · pressure {:.0}%", pen.levels, pen.sample.pressure * 100.0)
                    }
                    (Some(name), _) => format!("{name}\n{} levels · touch the pen to the tablet", pen.levels),
                    (None, Some(problem)) => format!("No pen: {problem}"),
                    (None, None) => "Looking for a pen…".to_owned(),
                };
                ui.label(egui::RichText::new(status).font(theme::mono(11.0)).color(pal().text_3));
            });
        });
    }

    fn layers_panel(&mut self, ctx: &egui::Context, vp: Rect) {
        let width = 320.0;
        let pos = egui::pos2(vp.right() - 16.0 - width, vp.top() + 16.0);
        egui::Area::new(egui::Id::unique("layers")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(width - 26.0);
                // Two parts, each scrolling on its own: the layers on top, never scrolled away,
                // with room for 5 to 10 of them as the window allows, and the chosen layer's
                // properties below them in the rest.
                let bottom = ui.ctx().content_rect().bottom() - 16.0 - 12.0;
                self.layers_header(ui);
                ui.add_space(6.0);
                let top = ui.cursor().top();
                // The divider under the list can be dragged; until it is, the list takes room
                // for 5 to 10 rows. Either way the properties keep room for a few settings.
                let (least, most) = (54.0 * 2.0 + 10.0, (bottom - top - 190.0).max(54.0 * 2.0 + 10.0));
                let list = match self.tips.layer_list_height() {
                    Some(h) => h.clamp(least, most),
                    None => 54.0 * ((bottom - top - 330.0) / 54.0).floor().clamp(5.0, 10.0) + 10.0,
                };
                let space = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), list));
                // An area only offers last frame's height, so each part is offered its room outright.
                ui.scope_builder(UiBuilder::new().max_rect(space), |ui| {
                    no_scroll_backing(ui);
                    self.layer_list(ui, list);
                });
                if self.sets.get(self.active_set).and_then(TextureSet::selected_layer).is_some() {
                    let drag = drag_divider(ui);
                    if drag.dragged() {
                        // The divider follows the pen, so the list ends where it is.
                        if let Some(at) = drag.interact_pointer_pos() {
                            self.tips.set_layer_list_height(Some((at.y - 8.0 - top).clamp(least, most)), false);
                        }
                    }
                    if drag.drag_stopped() {
                        self.tips.set_layer_list_height(Some(list), true);
                    }
                    if drag.double_clicked() {
                        self.tips.set_layer_list_height(None, true);
                    }
                    if self.layer_properties_header(ui) {
                        ui.add_space(6.0);
                        let room = (bottom - ui.cursor().top()).max(120.0);
                        let space = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), room));
                        ui.scope_builder(UiBuilder::new().max_rect(space), |ui| {
                            no_scroll_backing(ui);
                            egui::ScrollArea::vertical().id_salt("layer_properties").max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                                self.layer_properties(ui);
                            });
                        });
                    }
                }
            });
        });
    }

    /// Title, the material being shown (a menu when the model has several) and the add button.
    fn layers_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new("Layers").font(theme::semibold(14.0)));
                let name = self.sets.get(self.active_set).map(|s| s.name.as_str()).unwrap_or("No material");
                // The tiles of a UDIM material are one material with one list of layers.
                let tiles_of = tiles::group(&self.sets, self.active_set);
                let name = match (tiles_of.len() > 1, tiles::parts(name)) {
                    (true, Some((base, _))) => format!("{base} · {} tiles", tiles_of.len()),
                    _ => name.to_owned(),
                };
                let sub = format!("{name} · {} px", self.sets.get(self.active_set).map_or_else(texset::size, |s| s.size));
                if self.sets.len() > 1 {
                    // One painted widget, so the whole line (text and chevron) takes the click.
                    let galley = ui.painter().layout_no_wrap(sub, egui::FontId::proportional(12.0), pal().text_3);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(galley.size().x + 18.0, galley.size().y.max(16.0)), Sense::click());
                    let colour = if resp.hovered() { pal().text } else { pal().text_3 };
                    ui.painter().galley(egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5), galley, colour);
                    ui.painter().text(
                        egui::pos2(rect.right() - 6.0, rect.center().y),
                        Align2::CENTER_CENTER,
                        icons::CHEVRON_DOWN,
                        theme::icon_font(12.0),
                        colour,
                    );
                    let resp = resp.on_hover_text("Switch material");
                    egui::Popup::menu(&resp).show(|ui| {
                        // A material whose tiles share a stack is listed once, as its first tile.
                        let mut shown = Vec::new();
                        for (i, set) in self.sets.iter().enumerate() {
                            let group = tiles::group(&self.sets, i);
                            if group.first() != Some(&i) {
                                continue;
                            }
                            let label = match tiles::parts(&set.name) {
                                Some((base, _)) if group.len() > 1 => format!("{base} ({} tiles)", group.len()),
                                _ => set.name.clone(),
                            };
                            shown.push((i, group.contains(&self.active_set), label));
                        }
                        for (i, on, label) in shown {
                            if ui.selectable_label(on, label).clicked() && !on {
                                self.active_set = i;
                            }
                        }
                    });
                } else {
                    ui.label(egui::RichText::new(sub).color(pal().text_3).size(12.0));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let resp = widgets::icon_action(ui, icons::PLUS, !self.sets.is_empty(), 34.0, "Add a layer or folder");
                let mut add = None;
                let mut add_folder = false;
                let mut add_wet = false;
                let mut add_filter = None;
                egui::Popup::menu(&resp).show(|ui| {
                    if menu_item(ui, "Paint layer", "Empty, for the brush to paint on").clicked() {
                        add = Some(false);
                    }
                    if menu_item(ui, "Fill layer", "One colour and material everywhere").clicked() {
                        add = Some(true);
                    }
                    if menu_item(ui, "Wet layer", "Paint wetness: darker and glossier where you paint").clicked() {
                        add_wet = true;
                    }
                    ui.menu_button("Filter", |ui| {
                        for kind in texset::FilterKind::ALL {
                            if menu_item(ui, kind.name(), kind.about()).clicked() {
                                add_filter = Some(kind);
                            }
                        }
                    })
                    .response
                    .on_hover_text("Change what's under it: blur, sharpen, levels, hue, warp. Its settings stay editable");
                    let key = commands::key_label(Cmd::NewFolder).unwrap_or_default();
                    if menu_item(ui, "Folder", &format!("Holds the selected layer; its eye, opacity and mask work on all it holds · {key}")).clicked() {
                        add_folder = true;
                    }
                });
                if let Some(fill) = add {
                    self.add_layer(fill);
                }
                if add_folder {
                    self.run(Cmd::NewFolder);
                }
                if add_wet {
                    self.run(Cmd::Wetness);
                }
                if let Some(kind) = add_filter {
                    self.run(Cmd::NewFilter(kind));
                }
            });
        });
    }

    /// Each image becomes a layer of its own, laid along the UVs once across the square, the way
    /// a texture made for this model fits it. A texture set's maps come in together as one.
    fn import_images(&mut self, paths: Vec<PathBuf>) {
        let mut seen = std::collections::HashSet::new();
        let keep: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| match crate::texture_set::find_set(p).and_then(|_| crate::texture_set::classify(p)) {
                Some((_, key)) => seen.insert((p.parent().map(Path::to_owned), key)),
                None => true,
            })
            .collect();
        let (projection, scale, turn, texture) = (self.brush.projection, self.brush.texture_scale, self.brush.texture_turn, self.brush.texture.clone());
        let mut added = 0;
        for path in &keep {
            self.brush.projection = Projection::Uv;
            self.brush.texture_scale = 4.0;
            self.brush.texture_turn = 0.0;
            self.choose_texture(Source::File(path.clone()));
            if self.brush.texture.as_ref() == Some(&Source::File(path.clone())) {
                self.fill_new_layer();
                added += 1;
            }
        }
        // The brush goes back to how it was.
        (self.brush.projection, self.brush.texture_scale, self.brush.texture_turn) = (projection, scale, turn);
        if let Some(t) = texture {
            self.choose_texture(t);
        }
        if added > 0 {
            self.workspace = Workspace::Paint;
            self.colour_open = false;
            self.toast = Some((format!("Added {added} image{} as layers, laid along the UVs.", if added == 1 { "" } else { "s" }), self.now));
        }
    }

    fn import_dialog(&mut self) {
        let start = self.tips.recent_textures().first().and_then(|p| p.parent()).map(Path::to_owned).or_else(|| self.start_folder());
        let mut dialog = self.dialog().set_title("Add images as layers").add_filter("Images", &IMAGE_EXTS);
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        // Captures preset the files, since the dialog would open on the real desktop.
        let preset = std::env::var("UMBER_IMPORT_FILES").ok().map(|v| v.split(':').map(PathBuf::from).collect::<Vec<_>>());
        if let Some(paths) = preset.or_else(|| dialog.pick_files()) {
            self.import_images(paths);
        }
    }

    /// A new paint layer filled with the brush texture (a material, pattern or image), laid
    /// on the way the brush lays it; inside the selection if there is one.
    fn fill_new_layer(&mut self) {
        let Some(source) = self.brush.texture.clone() else { return };
        // The brush holds it once chosen; only a file or the model's own texture can have
        // gone since. Anything else isn't drawn again just to check.
        if matches!(source, Source::File(_) | Source::Model(_)) && self.texture_pixels(&source).is_err() {
            return;
        }
        self.set_down_decal();
        self.end_stroke();
        self.brush.use_texture = true;
        self.sync_brush_tip();
        self.record_stack_changes();
        let names: Vec<mesh::Material> = self.mesh.as_ref().map(|m| m.materials.clone()).unwrap_or_default();
        let set = self.active_set;
        let (rect, ppp) = self.view;
        let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        let cam = self.brush_view(rect, size);
        let paint = brush::Paint { mode: brush::Mode::Fill, ..self.paint_values() };
        // Laid over everything (not inside a selection), it can be moved, sized and turned again.
        let origin = self.sets.get(set).map_or([0.0; 2], tiles::origin);
        let placement = self.sets.get(set).filter(|s| s.selection.is_none()).and_then(|_| paint.texture).map(|t| texset::Placement {
            source: source.clone(),
            texture: self.brush_engine.texture(),
            paint,
            view: cam,
            base_tile: t.tile / self.brush.texture_scale.max(1e-6),
            scale: self.brush.texture_scale,
            turn: self.brush.texture_turn,
            offset: [0.0; 2],
            origin,
        });
        // A texture tiled across the UVs, with nothing but colour, roughness, metalness and
        // height, is kept as its settings and laid by the compositor: it takes no video memory
        // until something needs its pixels.
        // UMBER_LAZY_OFF makes every fill pixels, to compare.
        if let Some(placed) = placement.clone().filter(|p| p.lays_from_settings() && std::env::var_os("UMBER_LAZY_OFF").is_none())
            && self.renderer.mesh_draw(set).is_some()
            && let Some(s) = self.sets.get(set)
        {
            let lazy = self.compositor.lazy_fill(s.size);
            self.insert_layer(Layer::fill_lazy(source.name(&names), lazy, placed));
            self.record_stack_changes();
            self.sets[set].touch();
            return;
        }
        self.add_layer(false);
        let Some(s) = self.sets.get_mut(set) else { return };
        let Some(layer) = s.layers.get_mut(s.selected) else { return };
        layer.name = source.name(&names);
        if layer.pixels().is_none() {
            return;
        }
        self.record_stack_changes();
        // Laid on every tile of a UDIM material, so the picture carries on across the borders.
        let group = if self.sets[set].selection.is_some() { vec![set] } else { tiles::group(&self.sets, set) };
        let mut steps = Vec::new();
        for tile in group {
            let Some(pixels) = self.sets[tile].selected_layer().and_then(|l| l.pixels().cloned()) else { continue };
            let boxes = self.tile_boxes(tile);
            let (device, queue) = (&self.rs.device, &self.rs.queue);
            let Some(mut draw) = self.renderer.mesh_draw(tile) else { continue };
            draw.reach = boxes.as_deref();
            self.brush_engine.set_selection(self.sets[tile].selection.as_ref().map(|x| x.mask.view()));
            self.brush_engine.begin(device, queue, brush::Target::Layer(&pixels));
            self.brush_engine.paint(device, queue, &draw, &self.cam_for(&cam, tile), &self.paint_for_set(&paint, tile), &[]);
            steps.extend(self.brush_engine.end(device, queue).map(|tiles| Change::Pixels { set: tile, tiles }));
            self.sets[tile].touch();
        }
        let label = self.step_label("Fill", set, false);
        match steps.len() {
            0 => {}
            1 => self.history.push_as(label, steps.pop().expect("one step")),
            _ => self.history.push_as(label, Change::Group(steps)),
        }
        if let Some(placed) = placement {
            let s = &mut self.sets[set];
            if let Some(layer) = s.layers.get_mut(s.selected) {
                layer.placed = Some(placed);
            }
        }
    }

    /// The selected layer's fill source, when it has a placement.
    fn placed_source(&self) -> Option<Source> {
        self.sets.get(self.active_set)?.selected_layer()?.placed.as_ref().map(|p| p.source.clone())
    }

    /// The selected layer's starter material, as last asked for.
    fn layer_starter(&self) -> Option<materials::Starter> {
        let set = self.sets.get(self.active_set)?;
        if let Some((s, l, st)) = self.weathering
            && (s, l) == (self.active_set, set.selected)
        {
            return Some(st);
        }
        match set.selected_layer()?.placed.as_ref()?.source {
            Source::Material(st) => Some(st),
            _ => None,
        }
    }

    /// Lay a starter material's new age, wear or material on the layer it was asked for, once
    /// the worker has drawn it.
    fn poll_weathering(&mut self) {
        let Some((set, layer, starter)) = self.weathering else { return };
        let still = set == self.active_set && self.sets.get(set).is_some_and(|s| s.selected == layer && s.layers.get(layer).is_some_and(|l| l.placed.is_some()));
        if !still {
            self.weathering = None;
            self.weathering_asked.clear();
            return;
        }
        if self.weathering_asked.last() != Some(&starter) {
            self.weathering_asked.push(starter);
        }
        if self.starters_on_gpu() || materials::ready(starter) {
            if self.relay_from(Source::Material(starter)) {
                self.weathering = None;
                self.weathering_asked.clear();
            }
            return;
        }
        self.ctx.request_repaint_after(std::time::Duration::from_millis(30));
        // The newest drawn on the way there, if it isn't laid already.
        if let Some(i) = self.weathering_asked.iter().rposition(|s| materials::is_drawn(*s)) {
            let st = self.weathering_asked[i];
            if self.placed_source() == Some(Source::Material(st)) || self.relay_from(Source::Material(st)) {
                self.weathering_asked.drain(..=i);
            }
        }
    }

    /// Fill the selected layer again from `source` (a changed pattern, graph or material),
    /// keeping its placement. While a control is held it lays at most every 0.1 s, and the
    /// changes so far are one undo step. False when it waited for that.
    fn relay_from(&mut self, source: Source) -> bool {
        let held = self.ctx.input(|i| i.pointer.any_down());
        if held && self.now - self.live_relaid < 0.1 {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return false;
        }
        let Ok(gpu) = self.texture_gpu(&source) else { return true };
        let set = self.active_set;
        let Some(s) = self.sets.get_mut(set) else { return true };
        let sel = s.selected;
        let Some(placed) = s.layers.get_mut(sel).and_then(|l| l.placed.as_mut()) else { return true };
        let before = placed.clone();
        let was = std::mem::replace(&mut placed.source, source.clone());
        placed.texture = gpu;
        // Named after what fills it, unless it has a name of its own (a smart material's part).
        let names: Vec<mesh::Material> = self.mesh.as_ref().map(|m| m.materials.clone()).unwrap_or_default();
        if let Some(layer) = self.sets[set].layers.get_mut(sel)
            && layer.name == was.name(&names)
        {
            layer.name = source.name(&names);
        }
        let first = !self.placing;
        self.relay_placed(first.then_some(before));
        self.placing = held;
        self.live_relaid = self.now;
        true
    }

    /// Lay the selected layer's texture again with its placement as it is now, in place of
    /// what's there. While a slider is held, every change after the first is one undo step:
    /// the first is given the placement from before, so undo puts that back with the pixels.
    fn relay_placed(&mut self, first: Option<texset::Placement>) {
        let set = self.active_set;
        // A fill laid from its settings has nothing to lay again: it is a different fill now, which
        // the undo history finds as a change to the stack, and the compositor lays as it is.
        if let Some(s) = self.sets.get_mut(set)
            && let Some(layer) = s.layers.get_mut(s.selected)
            && layer.awaits_pixels()
        {
            if layer.placed.as_ref().is_some_and(|p| p.lays_from_settings()) {
                layer.laid_again();
                s.touch();
                return;
            }
            // What it is filled with now can't be laid from settings: it gets pixels of its own to lay it into.
            layer.set_pixels(Some(Rc::new(texset::PaintPixels::new(&self.rs.device, s.size))));
        }
        let Some(s) = self.sets.get(set) else { return };
        let Some(layer) = s.selected_layer() else { return };
        let (Some(placed), Some(_)) = (layer.placed.clone(), layer.pixels()) else { return };
        self.mirror_tiles();
        let brush_texture = self.brush_engine.texture();
        self.brush_engine.set_texture(&placed.texture);
        self.brush_engine.set_selection(None);
        if first.is_some() {
            self.history.record_stack_changes(&mut self.sets);
        }
        // Every tile of a UDIM material is laid again, each reading the picture on from the tile
        // before it.
        let mut before_steps = Vec::new();
        for tile in tiles::group(&self.sets, set) {
            let here = texset::Placement { origin: tiles::origin(&self.sets[tile]), ..placed.clone() };
            let (selected, tile_size) = (self.sets[tile].selected, self.sets[tile].size);
            let Some(layer) = self.sets[tile].layers.get_mut(selected) else { continue };
            layer.placed = Some(here.clone());
            if layer.awaits_pixels() {
                layer.set_pixels(Some(Rc::new(texset::PaintPixels::new(&self.rs.device, tile_size))));
            }
            let Some(pixels) = self.sets[tile].selected_layer().and_then(|l| l.pixels().cloned()) else { continue };
            let boxes = self.tile_boxes(tile);
            let Some(mut draw) = self.renderer.mesh_draw(tile) else { continue };
            draw.reach = boxes.as_deref();
            let (device, queue) = (&self.rs.device, &self.rs.queue);
            let texture = here.laid();
            let clear = brush::Paint { mode: brush::Mode::Clear, channels: [true; 4], fill_opacity: 1.0, texture: None, ..placed.paint };
            let fill = brush::Paint { texture, ..placed.paint };
            // Two strokes, since a stroke lays over how the layer was when it began. Undo swaps
            // tiles back, so the first one's (the layer before) covers both.
            self.brush_engine.begin(device, queue, brush::Target::Layer(&pixels));
            self.brush_engine.paint(device, queue, &draw, &placed.view, &clear, &[]);
            let tiles = self.brush_engine.end(device, queue);
            self.brush_engine.begin(device, queue, brush::Target::Layer(&pixels));
            self.brush_engine.paint(device, queue, &draw, &placed.view, &fill, &[]);
            self.brush_engine.end(device, queue);
            before_steps.extend(tiles.map(|tiles| Change::Pixels { set: tile, tiles }));
            self.sets[tile].touch();
        }
        if let Some(before) = first
            && !before_steps.is_empty()
        {
            let label = self.step_label("Placed the picture", set, false);
            let layer = self.sets[set].selected;
            before_steps.push(Change::Placed { set, layer, placed: Box::new(Some(before)) });
            self.history.push_as(label, Change::Group(before_steps));
        }
        self.brush_engine.set_texture(&brush_texture);
        self.brush_engine.set_selection(self.sets[set].selection.as_ref().map(|x| x.mask.view()));
        self.sets[set].touch();
    }

    /// A filter layer of `kind` above the selected layer, selected so its settings show.
    fn add_filter(&mut self, kind: texset::FilterKind) {
        self.insert_layer(Layer::filter(texset::Filter::new(kind)));
    }

    fn add_layer(&mut self, fill: bool) {
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let count = set.layers.iter().filter(|l| if fill { matches!(l.kind, LayerKind::Fill(_)) } else { l.kind == LayerKind::Paint }).count() + 1;
        let layer = if fill {
            Layer::fill(
                format!("Fill layer {count}"),
                Fill {
                    colour: self.primary,
                    rough: 0.5,
                    metal: 0.0,
                    height: 0.5,
                    channels: Channels { colour: true, rough: false, metal: false, height: false },
                },
            )
        } else {
            Layer::paint(&self.rs.device, format!("Paint layer {count}"), set.size)
        };
        self.insert_layer(layer);
    }

    /// `layer` into the stack above the selected one (or at the top of the selected folder),
    /// and selected.
    fn insert_layer(&mut self, mut layer: Layer) {
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let sel = set.selected.min(set.layers.len());
        // A closed folder opens to show what's added to it.
        if let Some(h) = set.layers.get(sel).filter(|l| l.is_folder()).map(|_| sel).or_else(|| texset::folder_of(&set.layers, sel)) {
            set.layers[h].collapsed = false;
        }
        let at = match set.layers.get(sel) {
            // On a folder: inside it, at the top.
            Some(l) if l.is_folder() => {
                layer.in_folder = true;
                sel
            }
            Some(l) => {
                layer.in_folder = l.in_folder;
                sel + 1
            }
            None => 0,
        };
        set.layers.insert(at, layer);
        set.selected = at;
    }

    /// The stack, top layer first.
    fn layer_list(&mut self, ui: &mut egui::Ui, height: f32) {
        if self.sets.get(self.active_set).is_none() {
            ui.label(egui::RichText::new("Open a model to add layers.").color(pal().text_3));
            return;
        }
        // What the right-click menu offers, with why not: it works on the layer clicked, which
        // the click selects.
        let menu: Vec<(Cmd, Option<String>)> = [Cmd::EditDecal, Cmd::FlattenDecal, Cmd::MergeDown, Cmd::FlattenFolder, Cmd::AlphaLock, Cmd::DuplicateLayer, Cmd::CopyLayer, Cmd::PasteLayer, Cmd::RenameLayer, Cmd::DeleteLayer]
            .into_iter()
            .map(|c| (c, self.unavailable(c)))
            .collect();
        let mut run_cmd = None;
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let mut select = None;
        let mask_mode = self.mask_mode;
        let active = self.active_set;
        let renaming = &mut self.renaming;
        if renaming.as_ref().is_some_and(|(s, l, _)| *s != active || *l >= set.layers.len()) {
            *renaming = None;
        }
        let drag_id = egui::Id::unique("layer_drag");
        // The layer being dragged, in this material.
        let mut dragging: Option<usize> = ui.ctx().data(|d| d.get_temp::<(usize, usize)>(drag_id)).filter(|(s, l)| *s == active && *l < set.layers.len()).map(|(_, l)| l);
        let mut drop_at: Option<usize> = None;
        let mut rows: Vec<(usize, Rect)> = Vec::new();
        egui::ScrollArea::vertical().id_salt("layer_list").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for i in (0..set.layers.len()).rev() {
                let folder = texset::folder_of(&set.layers, i);
                if folder.is_some_and(|h| set.layers[h].collapsed) {
                    continue;
                }
                let selected = i == set.selected;
                let sub = if set.layers[i].is_folder() {
                    let count = match texset::folder_members(&set.layers, i).len() {
                        0 => "Folder · empty".to_owned(),
                        1 => "Folder · 1 layer".to_owned(),
                        n => format!("Folder · {n} layers"),
                    };
                    let l = &set.layers[i];
                    if l.blends_alone { format!("{count} · {}", l.blend.name()) } else { count }
                } else {
                    set.layers[i].kind_label()
                };
                let edit = renaming.as_mut().filter(|(_, l, _)| *l == i).map(|(_, _, name)| name);
                let out = layer_row(ui, i, &mut set.layers[i], selected, selected && mask_mode, folder.is_some(), &sub, edit, dragging == Some(i));
                rows.push((i, out.rect));
                match out.click {
                    RowClick::Row => select = Some((i, false)),
                    RowClick::Mask => select = Some((i, true)),
                    RowClick::Rename => {
                        select = Some((i, false));
                        *renaming = Some((active, i, set.layers[i].name.clone()));
                    }
                    RowClick::Renamed => {
                        if let Some((_, _, name)) = renaming.take() {
                            let name = name.trim();
                            if !name.is_empty() {
                                set.layers[i].name = name.to_owned();
                            }
                        }
                    }
                    RowClick::KeepName => *renaming = None,
                    RowClick::None => {}
                }
                if out.resp.secondary_clicked() && i != set.selected {
                    select = Some((i, false));
                }
                let is_folder = set.layers[i].is_folder();
                out.resp.context_menu(|ui| {
                    for (cmd, why) in &menu {
                        // Merge belongs to layers and flatten to folders: the other is no use here.
                        if (*cmd == Cmd::FlattenFolder) != is_folder && matches!(cmd, Cmd::FlattenFolder | Cmd::MergeDown | Cmd::AlphaLock) {
                            continue;
                        }
                        if matches!(cmd, Cmd::EditDecal | Cmd::FlattenDecal) && set.layers[i].decal.is_none() {
                            continue;
                        }
                        let on = why.is_none();
                        let label = if *cmd == Cmd::AlphaLock && set.layers[i].alpha_lock { "Alpha lock: on".to_owned() } else { commands::get(*cmd).name.to_owned() };
                        let b = ui.add_enabled(on, egui::Button::new(label));
                        if let Some(why) = why {
                            b.on_disabled_hover_text(why);
                        } else if b.clicked() {
                            run_cmd = Some(*cmd);
                            ui.close();
                        }
                    }
                });
                match out.drag {
                    RowDrag::Started => {
                        dragging = Some(i);
                        select = Some((i, false));
                        ui.ctx().data_mut(|d| d.insert_temp(drag_id, (active, i)));
                    }
                    RowDrag::Dropped => drop_at = Some(i),
                    RowDrag::None => {}
                }
            }
            if let (Some(from), Some(pointer)) = (dragging, ui.ctx().pointer_latest_pos()) {
                let clip = ui.clip_rect();
                // The list follows the pointer to its edges.
                let near = 28.0;
                if pointer.y < clip.top() + near {
                    ui.scroll_with_delta(egui::vec2(0.0, 14.0));
                    ui.ctx().request_repaint();
                } else if pointer.y > clip.bottom() - near {
                    ui.scroll_with_delta(egui::vec2(0.0, -14.0));
                    ui.ctx().request_repaint();
                }
                if let Some((gap, line_y, rect)) = layer_gap(&set.layers, &rows, pointer.y) {
                    let x = rect.x_range();
                    let colour = pal().accent;
                    ui.painter().hline(x, line_y, Stroke::new(3.0, colour));
                    ui.painter().circle_filled(egui::pos2(x.min + 3.0, line_y), 4.0, colour);
                    if drop_at.is_some() {
                        let gap = Some(gap);
                        let moved = gap.and_then(|g| texset::move_to_gap(&mut set.layers, from, g));
                        if let Some(to) = moved {
                            set.selected = to;
                        }
                    }
                }
                // What's being carried, by the pointer.
                let ghost = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, egui::Id::unique("layer_drag_ghost")));
                let name = set.layers.get(from).map_or("", |l| l.name.as_str());
                let galley = ghost.layout_no_wrap(name.to_owned(), theme::medium(13.0), pal().text);
                let r = Rect::from_min_size(pointer + egui::vec2(14.0, 8.0), galley.size() + egui::vec2(20.0, 12.0));
                ghost.rect(r, CornerRadius::same(8), pal().raised, Stroke::new(1.0, pal().accent), egui::StrokeKind::Inside);
                ghost.galley(r.min + egui::vec2(10.0, 6.0), galley, pal().text);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    dragging = None;
                    drop_at = None;
                }
            }
        });
        if drop_at.is_some() || dragging.is_none() {
            ui.ctx().data_mut(|d| d.remove::<(usize, usize)>(drag_id));
        }
        if let Some((i, mask)) = select {
            let toggle = mask && i == set.selected;
            set.selected = i;
            // The row paints the layer, its badge the mask.
            self.mask_mode = if toggle { !self.mask_mode } else { mask };
            if self.mask_mode && !self.tool.paints_masks() {
                self.tool = Tool::Brush;
            }
        }
        if let Some(cmd) = run_cmd {
            self.run(cmd);
        }
    }

    /// Settings for the selected layer: order, blend mode, opacity, and a fill layer's values.
    /// The Layer properties heading: the chosen layer's name and kind, and moving, copying and
    /// deleting it. False when one of those ran, so its properties wait a frame.
    fn layer_properties_header(&mut self, ui: &mut egui::Ui) -> bool {
        let mut action = None;
        // The layer's name: its kind is already on its row in the list.
        let layer = self.sets.get(self.active_set).and_then(TextureSet::selected_layer);
        let sub = layer.map(|l| l.name.clone());
        let in_folder = layer.is_some_and(|l| l.in_folder || l.is_folder());
        let buttons = if in_folder { 5.0 } else { 4.0 };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // The buttons beside it keep their room; a long name is cut short.
                ui.set_max_width(ui.available_width() - buttons * 32.0 - 4.0);
                ui.label(egui::RichText::new("Layer properties").font(theme::semibold(14.0)));
                if let Some(sub) = sub {
                    ui.add(egui::Label::new(egui::RichText::new(sub).color(pal().text_3).size(12.0)).truncate());
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // Out of a folder, only offered where there's a folder to come out of.
                let out = in_folder.then_some((icons::FOLDER_OUT, Cmd::LeaveFolder));
                for (icon, cmd) in [
                    Some((icons::TRASH, Cmd::DeleteLayer)),
                    Some((icons::COPY, Cmd::DuplicateLayer)),
                    out,
                    Some((icons::ARROW_DOWN, Cmd::LayerDown)),
                    Some((icons::ARROW_UP, Cmd::LayerUp)),
                ]
                .into_iter()
                .flatten()
                {
                    let ok = self.unavailable(cmd).is_none();
                    if widgets::icon_action(ui, icon, ok, 30.0, &self.tip(cmd)).clicked() {
                        action = Some(cmd);
                    }
                }
            });
        });
        // Putting layers together, and keeping paint inside its shape.
        let is_paint = layer.is_some_and(|l| matches!(l.kind, LayerKind::Paint));
        let is_folder = layer.is_some_and(|l| l.is_folder());
        let locked = layer.is_some_and(|l| l.alpha_lock);
        let is_decal = layer.is_some_and(|l| l.decal.is_some());
        if is_paint || is_folder || layer.is_some_and(|l| matches!(l.kind, LayerKind::Fill(_))) {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if is_decal {
                    // A decal or lettering on its own layer: still in hand until flattened.
                    for (label, cmd) in [("Edit decal", Cmd::EditDecal), ("Flatten", Cmd::FlattenDecal)] {
                        let why = self.unavailable(cmd);
                        let resp = ui.add_enabled_ui(why.is_none(), |ui| widgets::button(ui, label, cmd == Cmd::EditDecal, 28.0)).inner;
                        if why.is_some() {
                            resp.on_disabled_hover_text(self.tip(cmd));
                        } else if resp.on_hover_text(commands::tip(cmd)).clicked() {
                            action = Some(cmd);
                        }
                    }
                } else if is_paint {
                    let mut on = locked;
                    if widgets::chip(ui, "Alpha lock", &mut on).on_hover_text(self.tip(Cmd::AlphaLock)).clicked() {
                        action = Some(Cmd::AlphaLock);
                    }
                }
                let (label, cmd) = if is_folder { ("Flatten folder", Cmd::FlattenFolder) } else { ("Merge down", Cmd::MergeDown) };
                let why = self.unavailable(cmd);
                let resp = ui.add_enabled_ui(why.is_none(), |ui| widgets::button(ui, label, false, 28.0)).inner;
                if why.is_some() {
                    resp.on_disabled_hover_text(self.tip(cmd));
                } else if resp.on_hover_text(commands::tip(cmd)).clicked() {
                    action = Some(cmd);
                }
            });
        }
        match action {
            Some(cmd) => {
                self.run(cmd);
                false
            }
            None => true,
        }
    }

    fn layer_properties(&mut self, ui: &mut egui::Ui) {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let asked = self.weathering;
        let graph_asked = self.graph_aged.clone();
        let mut graph_aged_new: Option<graph::Graph> = None;
        let set_index = self.active_set;
        let Some(set) = self.sets.get_mut(self.active_set) else { return };
        let i = set.selected;
        let set_size = set.size;
        ui.add_space(2.0);
        let w = ui.available_width();
        let Some(layer) = set.layers.get_mut(i) else { return };
        let folder = layer.is_folder();
        let filter_layer = layer.filter_settings().is_some();
        if let LayerKind::Filter(f) = &mut layer.kind {
            // Another kind of filter, keeping the layer (its mask, opacity and place).
            let mut kind = f.kind;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Filter").color(pal().text_2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("filter_kind").selected_text(kind.name()).width(150.0).show_ui(ui, |ui| {
                        for k in texset::FilterKind::ALL {
                            ui.selectable_value(&mut kind, k, k.name()).on_hover_text(k.about());
                        }
                    });
                });
            });
            if kind != f.kind {
                if layer.name == f.kind.name() {
                    layer.name = kind.name().to_owned();
                }
                *f = texset::Filter::new(kind);
            }
        }
        // A filter has no blend of its own: it changes what's under it.
        if !filter_layer {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Blend").color(pal().text_2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if folder {
                        // Pass through, or put together first and laid on with a blend of its own.
                        let label = if layer.blends_alone { layer.blend.name() } else { "Pass through" };
                        egui::ComboBox::from_id_salt("folder_blend").selected_text(label).width(150.0).show_ui(ui, |ui| {
                            if ui.selectable_label(!layer.blends_alone, "Pass through").on_hover_text("Each layer in the folder blends with what's under the folder, as it would outside it").clicked() {
                                layer.blends_alone = false;
                            }
                            for mode in BlendMode::ALL {
                                if ui.selectable_label(layer.blends_alone && layer.blend == mode, mode.name()).on_hover_text("The folder's layers are put together first, then laid on what's under it like one layer").clicked() {
                                    layer.blends_alone = true;
                                    layer.blend = mode;
                                }
                            }
                        });
                        return;
                    }
                    egui::ComboBox::from_id_salt("blend_mode").selected_text(layer.blend.name()).width(150.0).show_ui(ui, |ui| {
                        for mode in BlendMode::ALL {
                            ui.selectable_value(&mut layer.blend, mode, mode.name());
                        }
                    });
                });
            });
        }
        ui.add_space(4.0);
        labelled_slider(ui, "Opacity", &mut layer.opacity, 1.0, 0.0..=1.0, w, pct);
        // Colour adjustments, folded away until wanted; open by themselves when in use. A
        // folder has them only when it blends as one, over all it holds.
        let adjustable = (!folder || layer.blends_alone) && !filter_layer;
        let adjusting = adjustable && (self.adjust_open || !layer.adjust.is_identity());
        if adjustable {
            ui.horizontal(|ui| {
                let mut open = adjusting;
                if widgets::chip(ui, "Adjust colour", &mut open).on_hover_text("Hue, saturation, brightness, contrast and levels of what this layer paints").clicked() {
                    self.adjust_open = open;
                    if !open {
                        layer.adjust = texset::Adjust::default();
                    }
                }
                if !layer.adjust.is_identity() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, "Reset", false, 26.0).on_hover_text("Back to the colours as painted").clicked() {
                            layer.adjust = texset::Adjust::default();
                        }
                    });
                }
            });
            if adjusting {
                let a = &mut layer.adjust;
                row_slider(ui, "Hue", &mut a.hue, 0.0, -0.5..=0.5, w, |v| format!("{:+.0}°", v * 360.0));
                row_slider(ui, "Saturation", &mut a.saturation, 1.0, 0.0..=2.0, w, pct);
                row_slider(ui, "Brightness", &mut a.brightness, 0.0, -0.5..=0.5, w, |v| format!("{:+.0}%", v * 100.0));
                row_slider(ui, "Contrast", &mut a.contrast, 1.0, 0.0..=2.0, w, pct);
                row_slider(ui, "Shadows", &mut a.shadows, 0.0, 0.0..=0.95, w, pct).on_hover_text("This and darker becomes black");
                // On a doubling scale, so 1 sits in the middle.
                let mut t = a.midtones.max(0.25).log2() * 0.5;
                if row_slider(ui, "Midtones", &mut t, 0.0, -1.0..=1.0, w, |t| format!("{:.2}", 4f32.powf(t)))
                    .on_hover_text("Lift (above 1) or deepen (below 1) the tones between")
                    .changed()
                {
                    a.midtones = 4f32.powf(t);
                }
                row_slider(ui, "Highlights", &mut a.highlights, 1.0, 0.05..=1.0, w, pct).on_hover_text("This and lighter becomes white");
                ui.add_space(4.0);
            }
        }
        // A layer filled with a picture or material: move, size and turn it again.
        let mut relay = false;
        // A pattern or graph to change what the layer is filled with.
        let mut edit_live: Option<Source> = None;
        // A starter material at a new age, wear or material, drawn on a worker.
        let mut weather: Option<materials::Starter> = None;
        // How it was filled before the sliders below move it, for undo.
        let placed_was = layer.placed.clone();
        if let Some(pl) = &mut layer.placed {
            match pl.source.clone() {
                Source::Generated(g) => {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(format!("Filled with {}", g.name().to_lowercase())).color(pal().text_2));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::button(ui, "Edit pattern", false, 26.0).on_hover_text("Open the pattern generator on this layer: what you change is laid on it as you go").clicked() {
                                edit_live = Some(Source::Generated(g.clone()));
                            }
                        });
                    });
                }
                Source::Graph(g) => {
                    let g = graph_asked.clone().unwrap_or(g);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Filled from the material graph").color(pal().text_2));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::button(ui, "Edit in graph", false, 26.0).on_hover_text("Open the material graph on this layer: what you change is laid on it as you go").clicked() {
                                edit_live = Some(Source::Graph(g.clone()));
                            }
                        });
                    });
                    // A graph with a Weather node in it (every starter's has one) offers its age and wear here.
                    if let Some((age, wear)) = crate::starters::weather_of(&g) {
                        let (mut a, mut wr) = (age, wear);
                        row_slider(ui, "Age", &mut a, 0.0, 0.0..=1.0, w, pct).on_hover_text("How old it is: tarnish, rust, patina, lichen, fading and grime creep in from the low spots");
                        row_slider(ui, "Wear", &mut wr, 0.0, 0.0..=1.0, w, pct).on_hover_text("How worn it is: scratches, chips, scuffs, and high spots rubbed smooth or through the paint");
                        if (a, wr) != (age, wear) {
                            let mut aged = g.clone();
                            crate::starters::set_weather(&mut aged, a, wr);
                            graph_aged_new = Some(aged);
                        }
                    }
                }
                Source::Material(laid) => {
                    // What's being drawn shows, so the sliders don't jump back while it is.
                    let mut st = asked.filter(|(s, l, _)| (*s, *l) == (set_index, i)).map_or(laid, |(_, _, st)| st);
                    let was = st;
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Material").color(pal().text_2));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("layer material").selected_text(st.name()).width(150.0).height(360.0).show_ui(ui, |ui| {
                                for other in materials::Material::ALL {
                                    if ui.selectable_label(other == st.material, other.name()).clicked() {
                                        st.material = other;
                                    }
                                }
                            });
                        });
                    });
                    row_slider(ui, "Age", &mut st.age, 0.0, 0.0..=1.0, w, pct).on_hover_text("How old it is: tarnish, rust, patina, lichen, fading and grime creep in from the low spots");
                    row_slider(ui, "Wear", &mut st.wear, 0.0, 0.0..=1.0, w, pct).on_hover_text("How worn it is: scratches, chips, scuffs, and high spots rubbed smooth or through the paint");
                    if st != was {
                        weather = Some(st);
                    }
                    if widgets::button(ui, "Edit in graph", false, 26.0).on_hover_text("Open how this starter is made in the material graph: change a step, then save your own from it").clicked() {
                        edit_live = Some(Source::Graph(crate::starters::aged(st)));
                    }
                }
                _ => {}
            }
            // The size it was first laid at.
            let first = pl.paint.texture.map_or(1.0, |t| t.tile / pl.base_tile);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Placement").color(pal().text_2));
                if pl.scale != first || pl.turn != 0.0 || pl.offset != [0.0; 2] {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, "Reset", false, 26.0).on_hover_text("Back to how it was first laid").clicked() {
                            (pl.scale, pl.turn, pl.offset) = (first, 0.0, [0.0; 2]);
                            relay = true;
                        }
                    });
                }
            });
            // Size on a doubling scale about the first size, so halving and doubling are the
            // same distance.
            let mut doublings = (pl.scale / first).max(1e-3).log2();
            if row_slider(ui, "Size", &mut doublings, 0.0, -3.0..=3.0, w, |d| format!("{:.2}×", d.exp2())).changed() {
                pl.scale = first * doublings.exp2();
                relay = true;
            }
            relay |= row_slider(ui, "Turn", &mut pl.turn, 0.0, -180.0..=180.0, w, |v| format!("{v:.0}°")).changed();
            relay |= row_slider(ui, "Across", &mut pl.offset[0], 0.0, -0.5..=0.5, w, pct).on_hover_text("Shift it across").changed();
            relay |= row_slider(ui, "Up", &mut pl.offset[1], 0.0, -0.5..=0.5, w, pct).on_hover_text("Shift it up").changed();
            ui.add_space(4.0);
        }
        let mut mask_mode = None;
        let selection = set.selection.as_ref().map(|s| s.bytes.clone());
        // A mask made from a bake (or from the selection, with None), once the layer is let go.
        let mut mask_from: Option<Option<bake::MaskFrom>> = None;
        let mut pick_id = false;
        let mut saved_mask: Option<usize> = None;
        let mut follow = false;
        let mask_key = commands::key_label(Cmd::MaskMode).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Mask").color(pal().text_2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if layer.mask.is_some() {
                    if widgets::icon_action(ui, icons::TRASH, true, 28.0, "Remove the mask").clicked() {
                        layer.mask = None;
                        layer.smart = None;
                    }
                    widgets::chip(ui, "Invert", &mut layer.mask_invert).on_hover_text("Swap what the mask hides and shows");
                    let mut on = self.mask_mode;
                    if widgets::chip(ui, "Edit", &mut on)
                        .on_hover_text(format!("Mask mode ({mask_key}): every tool paints the mask, and the model shows what it hides"))
                        .clicked()
                    {
                        mask_mode = Some(on);
                    }
                } else if widgets::button(ui, "Add mask", false, 28.0)
                    .on_hover_text(format!("Hide parts of this layer by painting its mask in Mask mode ({mask_key})"))
                    .clicked()
                {
                    layer.mask = Some(Rc::new(Mask::white(device, queue, set_size)));
                    // All white, it would show everywhere beside a mask following the paint.
                    if let Some(fo) = &mut layer.follows {
                        fo.within = true;
                    }
                    mask_mode = Some(true);
                }
                ui.menu_button("From…", |ui| {
                    ui.set_min_width(200.0);
                    for from in bake::MaskFrom::ALL {
                        if ui.button(from.name()).on_hover_text(from.about()).clicked() {
                            mask_from = Some(Some(from));
                            ui.close();
                        }
                    }
                    for (i, r) in self.saved_smart.iter().enumerate().filter(|(_, r)| r.kind == smart_recipe::Kind::Mask) {
                        if ui.button(format!("{} (yours)", r.name)).on_hover_text("One of your saved smart masks").clicked() {
                            saved_mask = Some(i);
                            ui.close();
                        }
                    }
                    if !layer.is_folder() && layer.filter_settings().is_none() && ui.button("The paint under it").on_hover_text(commands::get(Cmd::MaskFollowsPaint).about).clicked() {
                        follow = true;
                        ui.close();
                    }
                    if ui.button("Colour ID…").on_hover_text("Click a part of the model: the mask shows the layer on everything with the same colour ID (the high-poly model's materials or pieces, or this model's pieces)").clicked() {
                        pick_id = true;
                        ui.close();
                    }
                    if selection.is_some() && ui.button("Selection").on_hover_text(commands::get(Cmd::MaskFromSelection).about).clicked() {
                        mask_from = Some(None);
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Make the mask from the model's shape (edges, crevices, thin parts, what faces up, what's low down), the paint under the layer, a colour ID, or the selection");
            });
        });
        if follow {
            layer.follows.get_or_insert_with(Default::default);
        }
        if let Some(fo) = &mut layer.follows {
            follows_settings(ui, fo, layer.mask.is_some(), w);
            if fo.amount < 0.0 {
                layer.follows = None;
            }
        }
        let mut smart_changed = false;
        let mut smart_baked = false;
        let mut save_smart_mask = false;
        let mut save_smart_folder = false;
        if let Some(sm) = &mut layer.smart
            && layer.mask.is_some()
        {
            let (changed, bake_in, save) = smart_mask_settings(ui, &mut sm.recipe, w);
            smart_changed = changed;
            smart_baked = bake_in;
            save_smart_mask = save;
        }
        if layer.is_folder() {
            ui.horizontal(|ui| {
                if widgets::button(ui, "Save as Smart Material…", false, 28.0).on_hover_text(commands::get(Cmd::SaveSmartMaterial).about).clicked() {
                    save_smart_folder = true;
                }
            });
            ui.add_space(4.0);
        }
        if smart_baked {
            layer.smart = None;
        }
        if save_smart_mask {
            self.pending_smart_save = Some(smart_recipe::Kind::Mask);
        }
        if save_smart_folder {
            self.pending_smart_save = Some(smart_recipe::Kind::Material);
        }
        if smart_changed {
            self.smart_dirty = Some((self.active_set, i));
        }
        if let Some(on) = mask_mode {
            self.mask_mode = on;
            if on && !self.tool.paints_masks() {
                self.tool = Tool::Brush;
            }
        }
        ui.add_space(4.0);

        if let LayerKind::Filter(f) = &mut layer.kind {
            filter_settings(ui, f, w);
        }
        if let LayerKind::Fill(f) = &mut layer.kind {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                widgets::chip(ui, "Colour", &mut f.channels.colour).on_hover_text("This layer sets base colour");
                widgets::chip(ui, "Rough", &mut f.channels.rough).on_hover_text("This layer sets roughness");
                widgets::chip(ui, "Metal", &mut f.channels.metal).on_hover_text("This layer sets metalness");
                widgets::chip(ui, "Height", &mut f.channels.height).on_hover_text("This layer sets height (bumps)");
            });
            ui.add_space(6.0);
            if f.channels.colour {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Colour").color(pal().text_2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::colour_button(ui, &mut f.colour);
                    });
                });
                ui.add_space(4.0);
            }
            if f.channels.rough {
                labelled_slider(ui, "Roughness", &mut f.rough, 0.5, 0.0..=1.0, w, |v| format!("{v:.2}"));
            }
            if f.channels.metal {
                labelled_slider(ui, "Metalness", &mut f.metal, 0.0, 0.0..=1.0, w, |v| format!("{v:.2}"));
            }
            if f.channels.height {
                labelled_slider(ui, "Height", &mut f.height, 0.5, 0.0..=1.0, w, |v| {
                    if (v - 0.5).abs() < 0.005 { "Flat".to_owned() } else { format!("{:+.2}", v - 0.5) }
                });
            }
        }
        match mask_from {
            Some(None) => self.mask_from_selection(),
            Some(Some(from)) => self.run(Cmd::MaskFrom(from)),
            None => {}
        }
        if pick_id {
            self.run(Cmd::MaskFromId);
        }
        if let Some(r) = saved_mask.and_then(|i| self.saved_smart.get(i).cloned()) {
            self.apply_smart_mask(&r);
        }
        if relay {
            let first = !self.placing;
            self.relay_placed(placed_was.filter(|_| first));
        }
        if let Some(st) = weather {
            self.weathering = Some((self.active_set, i, st));
            self.poll_weathering();
        }
        if let Some(g) = graph_aged_new {
            // With the graph open on this layer, the open graph is what's laid, so the change goes there.
            if self.graph_open && self.live_layer {
                self.graph = g;
            } else {
                self.graph_aged = Some(g);
            }
        }
        if let Some(g) = self.graph_aged.clone() {
            if self.relay_from(Source::Graph(g)) {
                self.graph_aged = None;
            } else {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
        }
        match edit_live {
            Some(Source::Generated(g)) => {
                self.generator = Some(g);
                self.live_layer = true;
            }
            Some(Source::Graph(g)) => {
                // A layer filled with a starter becomes one filled from its graph, keeping its name.
                if !matches!(self.placed_source(), Some(Source::Graph(_))) {
                    let name = self.sets.get(self.active_set).and_then(|s| s.selected_layer()).map(|l| l.name.clone());
                    self.relay_from(Source::Graph(g.clone()));
                    if let Some(set) = self.sets.get_mut(self.active_set)
                        && let (Some(name), Some(layer)) = (name, set.layers.get_mut(set.selected))
                    {
                        layer.name = name;
                    }
                }
                self.graph = g;
                self.graph_open = true;
                self.workspace = Workspace::Materials;
                self.live_layer = true;
            }
            _ => {}
        }
        // Held through a drawing still on its way, so it lands in the same undo step.
        self.placing = (relay || self.placing) && (ui.input(|i| i.pointer.any_down()) || self.weathering.is_some() || self.graph_aged.is_some());
    }

    // ---------------------------------------------------------------- UV workspace

    /// UV health of the active material, and the buttons that fix what it finds.
    fn uv_panel(&mut self, ctx: &egui::Context, vp: Rect) {
        let width = 320.0;
        let pos = egui::pos2(vp.right() - 16.0 - width, vp.top() + 16.0);
        egui::Area::new(egui::Id::unique("uv panel")).order(Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                // On short screens the unwrap controls scroll into view rather than off the edge.
                let tallest = vp.height() - 56.0;
                ui.set_width(width - 26.0);
                // A bar of its own, not floating over the numbers on the right.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                egui::ScrollArea::vertical().max_height(tallest).min_scrolled_height(tallest).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new("UV health").font(theme::semibold(14.0)));
                    let Some(mesh) = &self.mesh else {
                        ui.label(egui::RichText::new("Open a model to check its UVs.").color(pal().text_3));
                        return;
                    };
                    let set = self.active_set.min(self.sets.len().saturating_sub(1));
                    if self.sets.len() > 1 {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                            for (i, s) in self.sets.iter().enumerate() {
                                let mut on = i == set;
                                if widgets::chip(ui, &s.name, &mut on).clicked() {
                                    self.active_set = i;
                                }
                            }
                        });
                    } else {
                        let (name, size) = self.sets.first().map_or(("", texset::size()), |s| (s.name.as_str(), s.size));
                        ui.label(egui::RichText::new(format!("{name} · {size} px")).color(pal().text_3).size(12.0));
                    }
                    ui.add_space(8.0);

                    if self.uv_health.as_ref().is_none_or(|(s, ..)| *s != set) {
                        let health = unwrap::health(mesh, set);
                        let texture = ctx.load_texture("uv coverage", coverage_image(&health), egui::TextureOptions::NEAREST);
                        self.uv_health = Some((set, health, texture));
                    }
                    let (_, health, texture) = self.uv_health.as_ref().expect("just filled");

                    // The layout itself: islands in brass, overlaps in red.
                    let side = ui.available_width();
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(6), pal().seg_bg);
                    for k in 1..4 {
                        let t = k as f32 / 4.0;
                        let line = Stroke::new(1.0, pal().grid);
                        p.vline(rect.left() + rect.width() * t, rect.y_range(), line);
                        p.hline(rect.x_range(), rect.top() + rect.height() * t, line);
                    }
                    p.image(texture.id(), rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
                    p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
                    ui.add_space(8.0);

                    let none_or = |v: f32, cut: f32| if v < cut { "none".to_owned() } else { pct(v) };
                    let rows: [(&str, String, bool, &str); 6] = [
                        ("Texture used", pct(health.used), health.used < 0.3 && !health.unusable(), "Share of the texture square the islands cover"),
                        ("Overlap", none_or(health.overlap, 0.0005), health.overlap >= 0.005, "Texels more than one part of the model shares: paint there lands in both places"),
                        (
                            "Stretch",
                            if health.stretch < 1.01 { "none".into() } else { format!("{:.0}%", (health.stretch - 1.0) * 100.0) },
                            health.stretch > 1.25,
                            "How much a round dab gets squashed on average, by surface area",
                        ),
                        (
                            "Texel density",
                            format!("{} px/m", fmt_count((health.density * self.sets.get(set).map_or_else(texset::size, |s| s.size) as f32).round() as usize)),
                            health.density_spread > 2.0,
                            "Texels per metre (per model unit) at the texture size",
                        ),
                        ("Outside 0–1", none_or(health.outside, 0.001), health.outside >= 0.001, "UV area past the edge of the texture, where it repeats"),
                        ("Islands", fmt_count(health.islands), false, "Separate pieces of the layout"),
                    ];
                    for (label, value, warn, tip) in rows {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(label).color(pal().text_2)).on_hover_text(tip);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(egui::RichText::new(value).font(theme::mono(12.0)).color(if warn { pal().warn } else { pal().text }));
                            });
                        });
                    }
                    ui.horizontal(|ui| {
                        let mut on = self.density_view;
                        if widgets::chip(ui, "Density", &mut on).on_hover_text(commands::get(Cmd::DensityView).about).clicked() {
                            self.density_view = on;
                        }
                        if self.density_view {
                            ui.label(egui::RichText::new("blue fewer texels, red more").color(pal().text_3).size(12.0));
                        }
                    });
                    panel_divider(ui);
                    for line in uv_advice(health) {
                        ui.label(egui::RichText::new(line).color(pal().text_2));
                        ui.add_space(2.0);
                    }
                    ui.add_space(8.0);

                    let busy = self.unwrap_job.is_some();
                    let unusable = health.unusable() || !mesh.has_uvs;
                    let mut start = None;
                    panel_divider(ui);
                    widgets::caps_label(ui, "Unwrap");
                    ui.add_space(6.0);
                    widgets::segmented_fill(ui, &mut self.unwrap_method, &UnwrapMethod::ALL, 34.0);
                    let axes: &[(UnwrapAxis, &str)] = match self.unwrap_method {
                        UnwrapMethod::Planar => &[(UnwrapAxis::View, "View"), (UnwrapAxis::X, "X"), (UnwrapAxis::Y, "Y"), (UnwrapAxis::Z, "Z")],
                        UnwrapMethod::Cylinder | UnwrapMethod::Sphere => &[(UnwrapAxis::X, "X"), (UnwrapAxis::Y, "Y"), (UnwrapAxis::Z, "Z")],
                        UnwrapMethod::Auto | UnwrapMethod::Box => &[],
                    };
                    if !axes.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let planar = self.unwrap_method == UnwrapMethod::Planar;
                            let (label, tip) = if planar {
                                ("From", "Which way to look at the model. View uses the camera as it is now.")
                            } else {
                                ("Around", "The axis the model is wrapped around: Y is up.")
                            };
                            ui.label(egui::RichText::new(label).color(pal().text_2)).on_hover_text(tip);
                            // Right-aligned, with the choices still reading left to right.
                            let labels: Vec<&str> = axes.iter().map(|a| a.1).collect();
                            ui.add_space(ui.available_width() - widgets::segmented_width(ui.ctx(), &labels));
                            let axis = if planar { &mut self.planar_axis } else { &mut self.round_axis };
                            widgets::segmented(ui, axis, axes, 30.0);
                        });
                    }
                    if self.unwrap_method == UnwrapMethod::Auto {
                        ui.add_space(6.0);
                        widgets::chip(ui, "Hide seams", &mut self.hide_seams).on_hover_text(commands::get(Cmd::HideSeams).about);
                    }
                    ui.add_space(6.0);
                    let about = if self.unwrap_method == UnwrapMethod::Auto && self.hide_seams {
                        "Cuts in creases, underneath and round the back, away from where you're looking now, so a player won't see the seams."
                    } else {
                        self.unwrap_method.about()
                    };
                    ui.label(egui::RichText::new(about).color(pal().text_3).size(12.0));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let unwrap_tip = if busy { "Already working on it" } else { "Lay the model out again from scratch, the way chosen above" };
                        let resp = ui.add_enabled_ui(!busy, |ui| widgets::button(ui, "Unwrap", unusable, 36.0)).inner;
                        if resp.on_hover_text(unwrap_tip).on_disabled_hover_text(unwrap_tip).clicked() {
                            start = Some(self.chosen_unwrap());
                        }
                        let repack_tip = if unusable {
                            "Needs UVs to repack. Unwrap makes them."
                        } else if busy {
                            "Already working on it"
                        } else {
                            "Keep every island's shape and lay them out tighter"
                        };
                        let resp = ui.add_enabled_ui(!busy && !unusable, |ui| widgets::button(ui, "Repack", !unusable && health.used < 0.3, 36.0)).inner;
                        if resp.on_hover_text(repack_tip).on_disabled_hover_text(repack_tip).clicked() {
                            start = Some(unwrap::Mode::Repack);
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Padding").color(pal().text_2))
                            .on_hover_text("Texels left between islands, so paint at one's edge doesn't bleed into the next as the texture gets smaller in the distance. Auto leaves about 6 at 2K");
                        let choices = [(None, "Auto"), (Some(2), "2"), (Some(4), "4"), (Some(8), "8"), (Some(16), "16")];
                        let labels: Vec<&str> = choices.iter().map(|c| c.1).collect();
                        ui.add_space(ui.available_width() - widgets::segmented_width(ui.ctx(), &labels));
                        widgets::segmented(ui, &mut self.pack_padding, &choices, 30.0);
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        widgets::chip(ui, "Keep orientation", &mut self.keep_orientation)
                            .on_hover_text("Unwrap and Repack leave islands facing the way they do, for wood grain, fabric and trims that have to run one way");
                    });
                    ui.add_space(6.0);
                    hint(ui, "Paint moves to the new layout, and Ctrl+Z undoes it.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::chip(ui, "Mark seams", &mut self.marking_seams)
                            .on_hover_text("Click edges on the model to mark where Auto unwrap must cut; click again to clear one")
                            .clicked()
                            && self.marking_seams
                        {
                            self.arranging = false;
                        }
                        if !self.seams.is_empty() {
                            ui.label(egui::RichText::new(format!("{} marked", self.seams.len())).color(pal().text_3));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::button(ui, "Clear", false, 26.0).on_hover_text("Take every seam away").clicked() {
                                    self.seams.clear();
                                }
                            });
                        }
                    });
                    ui.horizontal(|ui| {
                        let mut on = self.arranging;
                        if widgets::chip(ui, "Arrange islands", &mut on).on_hover_text(commands::get(Cmd::ArrangeIslands).about).clicked() {
                            self.run(Cmd::ArrangeIslands);
                        }
                        if let Some(job) = &self.solve_job {
                            ui.label(egui::RichText::new(match job.how { Solve::Relax => "Relaxing…", Solve::Unfold => "Unfolding…", Solve::Strip => "Straightening…" }).color(pal().text_3));
                        } else if self.uv_anything_picked() {
                            ui.label(egui::RichText::new(format!("{} picked", self.uv_pick_summary())).color(pal().text_3));
                        }
                    });
                    if self.arranging {
                        let mut pick = self.uv_pick;
                        widgets::segmented(ui, &mut pick, &[(uv_edit::Pick::Islands, "Islands"), (uv_edit::Pick::Points, "Points"), (uv_edit::Pick::Edges, "Edges"), (uv_edit::Pick::Faces, "Faces")], 30.0);
                        self.set_uv_pick(pick);
                        ui.add_space(6.0);
                    }
                    if self.arranging && self.uv_pick == uv_edit::Pick::Islands {
                        let mut op = None;
                        let mut pack_into = false;
                        let mut tiles: Option<Cmd> = None;
                        let mut stacking = None;
                        ui.add_enabled_ui(!self.picked_islands.is_empty(), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                if widgets::button(ui, "Straighten", false, 30.0).on_hover_text(commands::get(Cmd::StraightenIslands).about).clicked() {
                                    op = Some(IslandOp::Straighten);
                                }
                                if widgets::button(ui, "Turn 90°", false, 30.0).on_hover_text("Turn each picked island a quarter turn").clicked() {
                                    op = Some(IslandOp::Turn);
                                }
                                if widgets::button(ui, "Flip", false, 30.0).on_hover_text("Mirror each picked island left to right").clicked() {
                                    op = Some(IslandOp::Flip);
                                }
                                let all_pinned = !self.picked_islands.is_empty() && { let t = self.picked_triangles(); !t.is_empty() && t.iter().all(|t| self.pinned.contains(t)) };
                                if widgets::button(ui, if all_pinned { "Unpin" } else { "Pin" }, false, 30.0).on_hover_text(commands::get(Cmd::PinIslands).about).clicked() {
                                    op = Some(IslandOp::Pin);
                                }
                                if widgets::button(ui, "Pack into space", false, 30.0).on_hover_text(commands::get(Cmd::PackIntoSpace).about).clicked() {
                                    pack_into = true;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            if widgets::button(ui, "Stack alike", false, 30.0).on_hover_text(commands::get(Cmd::StackIslands).about).clicked() {
                                stacking = Some(true);
                            }
                            if widgets::button(ui, "Unstack", false, 30.0).on_hover_text(commands::get(Cmd::UnstackIslands).about).clicked() {
                                stacking = Some(false);
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            if widgets::button(ui, "Move to new tile", false, 30.0).on_hover_text(commands::get(Cmd::MoveToNewTile).about).clicked() {
                                tiles = Some(Cmd::MoveToNewTile);
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            if widgets::button(ui, "Pack over", false, 30.0).on_hover_text(commands::get(Cmd::PackOverTiles).about).clicked() {
                                tiles = Some(Cmd::PackOverTiles);
                            }
                            widgets::segmented(ui, &mut self.tiles_over, &[(2, "2"), (3, "3"), (4, "4")], 30.0);
                            ui.label(egui::RichText::new("tiles").color(pal().text_3));
                        });
                        ui.add_space(6.0);
                        let size = self.sets.get(self.active_set).map_or_else(texset::size, |s| s.size) as f32;
                        let picked = self.picked_triangles();
                        let now = self.mesh.as_ref().map_or(0.0, |m| unwrap::density_of(m, picked.iter().copied())) * size;
                        let mut density = None;
                        let mut matching = false;
                        ui.add_enabled_ui(!self.picked_islands.is_empty(), |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let label = if picked.is_empty() { "Density".to_owned() } else { format!("{} px/m", fmt_count(now.round() as usize)) };
                                ui.label(egui::RichText::new(label).color(pal().text_2)).on_hover_text("Texels per metre of the picked islands, at this material's texture size");
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::button(ui, "Set", false, 30.0).on_hover_text("Scale the picked islands to the density typed beside it").clicked() {
                                        density = Some(self.density_target / size);
                                    }
                                    ui.add(egui::DragValue::new(&mut self.density_target).range(1.0..=100_000.0).speed(4.0).suffix(" px/m").max_decimals(0))
                                        .on_hover_text("A density many games keep to everywhere, such as 512 px/m");
                                    if widgets::button(ui, "Match", false, 30.0).on_hover_text(commands::get(Cmd::MatchDensity).about).clicked() {
                                        matching = true;
                                    }
                                });
                            });
                        });
                        if let Some(d) = density {
                            op = Some(IslandOp::Density(d));
                        }
                        if let Some(op) = op {
                            self.island_op(op);
                        }
                        if matching {
                            self.match_density();
                        }
                        if pack_into {
                            self.pack_into_space();
                        }
                        if let Some(cmd) = tiles {
                            self.run(cmd);
                        }
                        match stacking {
                            Some(true) => self.stack_islands(),
                            Some(false) => self.unstack_islands(),
                            None => {}
                        }
                    }
                    if self.arranging {
                        self.uv_shape_section(ui);
                    }
                    if self.marking_seams {
                        widgets::segmented(ui, &mut self.seam_way, &[(SeamWay::Edges, "Edges"), (SeamWay::Loops, "Loops"), (SeamWay::Trace, "Trace")], 30.0);
                        hint(
                            ui,
                            match self.seam_way {
                                SeamWay::Edges => "Tap an edge, or draw along edges, to mark a seam where a piece should come away; Ctrl clears. Then Unwrap with Auto.",
                                SeamWay::Loops => "Tap an edge to mark the whole loop it's part of, going round as straight as the model allows; tap a marked one (or Ctrl+tap) to clear it.",
                                SeamWay::Trace => "Draw roughly where the seam goes: it follows the model's edges, keeping to creases. Ctrl+draw clears.",
                            },
                        );
                        if widgets::button(ui, "From hard edges", false, 30.0).on_hover_text(commands::get(Cmd::SeamsFromHardEdges).about).clicked() {
                            self.seams_from_hard_edges();
                        }
                    }
                    if let Some(mode) = start {
                        self.start_unwrap(mode);
                    }
                    panel_divider(ui);
                    self.bakes_section(ui, unusable);
                    panel_divider(ui);
                    widgets::caps_label(ui, "Texture size");
                    ui.add_space(4.0);
                    let sizes = texset::SIZES.map(|s| (s, size_label(s)));
                    if self.sets.len() > 1 {
                        // Each material at a size of its own: a crate at 512 beside a hero at 4K.
                        for i in 0..self.sets.len() {
                            let (name, now) = (self.sets[i].name.clone(), self.sets[i].size);
                            let mut pick = now;
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&name).color(if i == self.active_set { pal().text } else { pal().text_2 })).truncate());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    egui::ComboBox::from_id_salt(("material size", i)).selected_text(size_label(now)).width(70.0).show_ui(ui, |ui| {
                                        for (s, l) in &sizes {
                                            ui.selectable_value(&mut pick, *s, *l);
                                        }
                                    });
                                });
                            });
                            if pick != now {
                                self.change_material_size(i, pick);
                            }
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("All").color(pal().text_2));
                            let mut n = if self.sets.iter().all(|s| s.size == self.sets[0].size) { self.sets[0].size } else { 0 };
                            if widgets::segmented_fill(ui, &mut n, &sizes, 28.0) {
                                self.change_texture_size(n);
                            }
                        });
                        ui.add_space(2.0);
                        hint(ui, "Texels along each side of each material's layers. Give small props less and the hero more: about 16 MB a paint layer at 1K, 64 MB at 2K, 1 GB at 8K.");
                    } else {
                        let mut n = self.sets.first().map_or_else(texset::size, |s| s.size);
                        if widgets::segmented_fill(ui, &mut n, &sizes, 32.0) {
                            self.change_texture_size(n);
                        }
                        ui.add_space(2.0);
                        hint(ui, "Texels along each side of every layer. Bigger shows finer detail and takes more memory: about 64 MB a paint layer at 2K, 1 GB at 8K.");
                    }
                });
            });
        });
    }

    /// Mesh maps: bake them, see them, and choose whether occlusion darkens the material.
    fn bakes_section(&mut self, ui: &mut egui::Ui, unusable: bool) {
        widgets::caps_label(ui, "Mesh maps");
        ui.add_space(4.0);
        let set = self.active_set;
        let bakes = self.sets.get(set).and_then(|s| s.bakes.clone());
        match &bakes {
            None => hint(ui, "Occlusion, curvature and thickness, worked out from the model's shape. They darken crevices in the material and make masks for worn edges and grime."),
            Some(b) => {
                // Thumbnails, made once per bake.
                let key = Rc::as_ptr(b) as usize;
                if self.bake_thumbs.as_ref().is_none_or(|(k, _)| *k != key) {
                    let thumb = |grey: &dyn Fn(usize) -> [u8; 3]| {
                        let n = b.size as usize;
                        let step = n / 96;
                        let px: Vec<Color32> = (0..96 * 96).map(|i| {
                            let [r, g, bl] = grey((i / 96) * step * n + (i % 96) * step);
                            Color32::from_rgb(r, g, bl)
                        }).collect();
                        self.ctx.load_texture("bake thumb", egui::ColorImage::new([96, 96], px), egui::TextureOptions::LINEAR)
                    };
                    let mut thumbs = vec![
                        ("Occlusion", thumb(&|i| [b.ao[i]; 3])),
                        ("Curvature", thumb(&|i| [b.curvature[i]; 3])),
                        ("Thickness", thumb(&|i| [b.thickness[i]; 3])),
                        ("Colour ID", thumb(&|i| highpoly::id_colour(b.ids[i]))),
                        match &b.high {
                            Some(h) => ("Normal map", thumb(&|i| [h.normal_map[i * 4], h.normal_map[i * 4 + 1], h.normal_map[i * 4 + 2]])),
                            None => ("Normals", thumb(&|i| [b.normal[i * 3], b.normal[i * 3 + 1], b.normal[i * 3 + 2]])),
                        },
                    ];
                    if let Some(h) = &b.high {
                        thumbs.push(("Height", thumb(&|i| [h.height[i]; 3])));
                    }
                    self.bake_thumbs = Some((key, thumbs));
                }
                if let Some((_, thumbs)) = &self.bake_thumbs {
                    let side = ((ui.available_width() - 6.0 * (thumbs.len() - 1) as f32) / thumbs.len() as f32).floor();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (name, t) in thumbs {
                            ui.add(egui::Image::new((t.id(), Vec2::splat(side))).corner_radius(6)).on_hover_text(*name);
                        }
                    });
                }
                ui.add_space(4.0);
                if let Some(s) = self.sets.get_mut(set) {
                    let before = s.baked_ao;
                    widgets::chip(ui, "Occlusion in the material", &mut s.baked_ao).on_hover_text("Darken creases and corners in the material and its exported maps");
                    if before != s.baked_ao {
                        s.touch();
                    }
                }
            }
        }
        ui.add_space(8.0);
        self.high_poly_rows(ui, bakes.as_deref());
        ui.add_space(6.0);
        let label = if bakes.is_some() { "Bake again" } else { "Bake" };
        let tip = commands::get(Cmd::Bake).about;
        if ui.add_enabled_ui(!unusable, |ui| widgets::button(ui, label, bakes.is_none(), 34.0)).inner.on_hover_text(tip).clicked() {
            self.bake_maps();
        }
    }

    /// The high-poly model bakes come from: choose one, see which, set how far the rays reach.
    fn high_poly_rows(&mut self, ui: &mut egui::Ui, bakes: Option<&bake::Bakes>) {
        if let Some((path, ..)) = &self.high_loading {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.horizontal(|ui| {
                ui.spinner();
                hint(ui, &format!("Reading {name}…"));
            });
            return;
        }
        let Some(h) = self.high_poly.clone() else {
            let tip = commands::get(Cmd::BakeHighPoly).about;
            if widgets::button(ui, "From a high-poly model…", false, 30.0).on_hover_text(tip).clicked() {
                self.choose_high_poly();
            }
            return;
        };
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(h.model.name()).color(pal().text)).truncate())
                .on_hover_text(h.model.path.display().to_string());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_action(ui, icons::X, true, 24.0, "Bake from this model alone").clicked() {
                    self.high_poly = None;
                }
            });
        });
        ui.horizontal(|ui| {
            hint(ui, &format!("High-poly · {} triangles", fmt_count(h.model.mesh.triangle_count())));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, "Change…", false, 24.0).on_hover_text("Bake from another high-poly model").clicked() {
                    self.choose_high_poly();
                }
            });
        });
        // Reach runs from 0.2% to 10% of the model's size, evenly by ratio.
        let (lo, hi) = (0.002f32, 0.1f32);
        let mut t = (self.high_reach / lo).ln() / (hi / lo).ln();
        let width = ui.available_width();
        let r = labelled_slider(ui, "Reach", &mut t, (highpoly::DEFAULT_REACH / lo).ln() / (hi / lo).ln(), 0.0..=1.0, width, |t| {
            let v = lo * (hi / lo).powf(t) * 100.0;
            if v < 1.0 { format!("{v:.1}%") } else { format!("{v:.0}%") }
        })
        .on_hover_text("How far either side of this model's surface the rays look for the high-poly one, as a share of its size. Too little leaves gaps; too much catches nearby parts");
        if r.changed() {
            self.high_reach = lo * (hi / lo).powf(t);
        }
        if let Some(m) = bakes.and_then(|b| b.high.as_ref()).map(|h| h.missed).filter(|&m| m > 0.02) {
            ui.label(egui::RichText::new(format!("{:.0}% of the model found nothing within reach.", m * 100.0)).color(pal().warn).size(12.0));
        }
        ui.add_space(4.0);
        self.ray_rows(ui, &h, bakes);
    }

    /// How the high-poly rays are cast: part to part by name, along averaged normals, from a
    /// cage, and how many a texel. They take effect on the next bake.
    fn ray_rows(&mut self, ui: &mut egui::Ui, h: &HighGpu, bakes: Option<&bake::Bakes>) {
        let names = h.model.named_parts();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            widgets::chip(ui, "Match parts by name", &mut self.high_rays.match_names)
                .on_hover_text("Each part of this model only bakes from the high-poly part with the same name, so close-together parts don't print on each other. Name them Finger_low and Finger_high (or .001 copies); parts with no match bake from all of it");
            let mut averaged = self.high_rays.averaged;
            if widgets::chip(ui, "Averaged normals", &mut averaged)
                .on_hover_text("Rays run along normals averaged where corners meet, so they don't part at hard edges. Off, they follow the model's own normals")
                .changed()
            {
                self.high_rays.averaged = averaged;
            }
        });
        if self.high_rays.match_names {
            let text = match bakes.and_then(|b| b.high.as_ref()).map(|b| b.matched) {
                Some((m, of)) if of > 0 => Some(format!("{m} of {of} parts matched by name")),
                _ if names == 0 => Some("The high-poly model's parts aren't named apart yet: it bakes as one".to_owned()),
                _ => None,
            };
            if let Some(text) = text {
                hint(ui, &text);
            }
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            hint(ui, "Anti-aliasing");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut samples = self.high_rays.samples;
                if widgets::segmented(ui, &mut samples, &[(1, "1x"), (4, "4x"), (16, "16x")], 28.0) {
                    self.high_rays.samples = samples;
                }
            });
        });
        ui.horizontal(|ui| {
            match self.high_cage.clone() {
                Some((path, cage)) => {
                    let fits = self.mesh.as_ref().is_none_or(|m| highpoly::cage_fits(m, &cage));
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let colour = if fits { pal().text } else { pal().warn };
                    ui.add(egui::Label::new(egui::RichText::new(format!("Cage: {name}")).color(colour).size(12.0)).truncate())
                        .on_hover_text(if fits { path.display().to_string() } else { "This cage no longer has the model's triangles, so it's left out".to_owned() });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_action(ui, icons::X, true, 24.0, "Bake without the cage").clicked() {
                            self.high_cage = None;
                        }
                    });
                }
                None => {
                    if widgets::button(ui, "Add a cage…", false, 24.0)
                        .on_hover_text("A copy of this model with its vertices pushed out past the detail, the same triangles in the same order. Rays start on it, so thin or crowded parts can't be missed or caught by a neighbour")
                        .clicked()
                    {
                        self.choose_cage();
                    }
                }
            }
        });
    }

    /// The offer to unwrap a model that arrived without UVs, and progress while one runs.
    fn unwrap_card(&mut self, ctx: &egui::Context, vp: Rect) {
        let Some(mesh) = &self.mesh else { return };
        let job = self.unwrap_job.as_ref().map(|j| (j.mode, j.progress.clone()));
        if job.is_none() && ((mesh.has_uvs && self.uv_trouble.is_none()) || self.no_uv_offer_dismissed) {
            return;
        }
        let trouble = if mesh.has_uvs { self.uv_trouble.clone() } else { None };
        let name = mesh.name.clone();
        egui::Area::new(egui::Id::unique("unwrap card"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            // Below the brush bar, centred in the free space like the view bar.
            .fixed_pos(egui::pos2((vp.left() + 92.0 + vp.right() - 352.0) * 0.5, vp.top() + 120.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
                    ui.set_width(380.0);
                    match job {
                        Some((mode, progress)) => {
                            let title = mode.doing();
                            ui.label(egui::RichText::new(format!("{title} {name}…")).font(theme::semibold(14.0)));
                            ui.add_space(8.0);
                            let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), Sense::hover());
                            ui.painter().rect_filled(bar, CornerRadius::same(3), pal().track);
                            let done = Rect::from_min_size(bar.min, egui::vec2(bar.width() * progress.fraction().clamp(0.02, 1.0), bar.height()));
                            ui.painter().rect_filled(done, CornerRadius::same(3), pal().accent);
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(pct(progress.fraction())).font(theme::mono(12.0)).color(pal().text_3));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::button(ui, "Cancel", false, 32.0).clicked() {
                                        progress.cancel();
                                    }
                                });
                            });
                        }
                        None => {
                            let (title, body) = match &trouble {
                                Some(why) => (
                                    format!("{name}'s UVs can't take paint everywhere"),
                                    format!("{why} Auto-unwrap gives every part its own place; it's one undo step."),
                                ),
                                None => (
                                    format!("{name} has no UVs"),
                                    "Paint is stored in a texture, so every part of the model needs a place on it. Auto-unwrap lays it out for you.".to_owned(),
                                ),
                            };
                            ui.label(egui::RichText::new(title).font(theme::semibold(14.0)));
                            ui.add_space(2.0);
                            ui.label(egui::RichText::new(body).color(pal().text_2));
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if widgets::button(ui, "Auto-unwrap", true, 36.0).clicked() {
                                    self.start_unwrap(unwrap::Mode::Unwrap);
                                }
                                if widgets::button(ui, "More ways", false, 36.0)
                                    .on_hover_text("Planar, box, cylinder and sphere layouts, in the UV workspace")
                                    .clicked()
                                {
                                    self.workspace = Workspace::Uv;
                                    self.no_uv_offer_dismissed = true;
                                }
                                let keep = if trouble.is_some() { "Keep these UVs" } else { "Not now" };
                                if widgets::button(ui, keep, false, 36.0).clicked() {
                                    self.no_uv_offer_dismissed = true;
                                }
                            });
                        }
                    }
                });
            });
    }

    /// A small gizmo low on the left of the view: the three axes as the camera sees them. Tap
    /// the end of one to look straight along it (X right and left, Y top and bottom, Z front
    /// and back); the bright end is the view you're in. The label under it says orthographic or
    /// perspective, and flips it.
    fn view_gizmo(&mut self, ctx: &egui::Context, vp: Rect) {
        if self.mesh.is_none() || self.flat.is_some() || self.split.is_some() || self.workspace != Workspace::Paint {
            return;
        }
        const R: f32 = 32.0;
        let size = egui::vec2(104.0, 132.0);
        let mut snap = None;
        let mut ortho = false;
        egui::Area::new(egui::Id::unique("view_gizmo"))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(egui::pos2(vp.left() + 100.0, vp.bottom() - 16.0))
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let centre = rect.center_top() + egui::vec2(0.0, 56.0);
                let painter = ui.painter_at(rect);
                painter.circle_filled(centre, R + 18.0, Color32::from_black_alpha(46));
                let inv = self.camera.rot.inverse();
                let now_at = self.camera.snapped();
                let hover = ui.input(|i| i.pointer.hover_pos());
                // Each end of each axis where the camera sees it: right and up on screen, nearer the viewer in z.
                let mut ends: Vec<(camera::Snap, Vec3, Pos2)> = camera::Snap::ALL
                    .into_iter()
                    .map(|sn| {
                        let d = inv * sn.towards_camera();
                        (sn, d, centre + egui::vec2(d.x, -d.y) * R)
                    })
                    .collect();
                ends.sort_by(|a, b| a.1.z.total_cmp(&b.1.z));
                let letter = |sn: camera::Snap| match sn {
                    camera::Snap::Right | camera::Snap::Left => "X",
                    camera::Snap::Top | camera::Snap::Bottom => "Y",
                    _ => "Z",
                };
                let colour = |sn: camera::Snap| match sn {
                    camera::Snap::Right | camera::Snap::Left => Color32::from_rgb(214, 104, 96),
                    camera::Snap::Top | camera::Snap::Bottom => Color32::from_rgb(132, 190, 110),
                    _ => Color32::from_rgb(104, 150, 220),
                };
                let nearest = hover.and_then(|h| ends.iter().filter(|e| e.2.distance(h) < 14.0).min_by(|a, b| a.2.distance(h).total_cmp(&b.2.distance(h))).map(|e| e.0));
                for (sn, d, at) in &ends {
                    let positive = matches!(sn, camera::Snap::Front | camera::Snap::Right | camera::Snap::Top);
                    let c = colour(*sn);
                    // Farther ends sit back, dimmer.
                    let depth = 0.6 + 0.4 * (d.z * 0.5 + 0.5);
                    if positive {
                        painter.line_segment([centre, *at], Stroke::new(2.0, c.gamma_multiply(depth * 0.8)));
                    }
                    let lit = nearest == Some(*sn) || now_at == Some(*sn);
                    let r = if positive { 9.5 } else { 6.5 };
                    if positive {
                        painter.circle_filled(*at, r, if lit { pal().accent } else { c.gamma_multiply(depth * 0.85) });
                        painter.text(*at, Align2::CENTER_CENTER, letter(*sn), theme::semibold(11.0), if lit { pal().ground } else { Color32::from_black_alpha(200) });
                    } else {
                        painter.circle_filled(*at, r, if lit { pal().accent } else { c.gamma_multiply(depth * 0.35) });
                        painter.circle_stroke(*at, r, Stroke::new(1.0, c.gamma_multiply(depth * 0.7)));
                    }
                }
                if let Some(sn) = nearest {
                    let at = ends.iter().find(|e| e.0 == sn).map_or(centre, |e| e.2);
                    painter.text(at + egui::vec2(0.0, -17.0), Align2::CENTER_CENTER, sn.name(), theme::medium(11.0), pal().text);
                }
                // Tapping an end snaps there. Its own area, so a tap never paints the model under it.
                let hit = ui.interact(rect, egui::Id::unique("view_gizmo_hit"), Sense::click());
                if hit.clicked() {
                    snap = hit.interact_pointer_pos().and_then(|h| ends.iter().filter(|e| e.2.distance(h) < 14.0).min_by(|a, b| a.2.distance(h).total_cmp(&b.2.distance(h))).map(|e| e.0));
                }
                let label = if self.camera.ortho { "Ortho" } else { "Persp" };
                let lr = Rect::from_center_size(rect.center_bottom() - egui::vec2(0.0, 12.0), egui::vec2(54.0, 20.0));
                let l = ui.interact(lr, egui::Id::unique("view_gizmo_proj"), Sense::click()).on_hover_text(format!("{}: click to switch", commands::tip(Cmd::Ortho)));
                let on = self.camera.ortho;
                painter.rect(lr, CornerRadius::same(6), if l.hovered() { pal().raised } else { Color32::from_black_alpha(70) }, Stroke::new(1.0, if on { pal().accent_soft_line } else { pal().track }), egui::StrokeKind::Inside);
                painter.text(lr.center(), Align2::CENTER_CENTER, label, theme::medium(11.0), if on { pal().accent_soft_text } else { pal().text_2 });
                ortho = l.clicked();
            });
        if let Some(sn) = snap {
            self.run(Cmd::Snap(sn));
        }
        if ortho {
            self.run(Cmd::Ortho);
        }
    }

    fn view_bar(&mut self, ctx: &egui::Context, vp: Rect) {
        self.view_gizmo(ctx, vp);
        // Centre in the space left free between the tool rail and the layers panel.
        let free_center_x = (vp.left() + 92.0 + vp.right() - 352.0) * 0.5;
        let mut camera_button = None;
        let mut light_button = None;
        let mut views_button = None;
        let mut parts_button = None;
        egui::Area::new(egui::Id::unique("view_bar"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(free_center_x, vp.bottom() - 16.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin { left: 16, right: 6, top: 5, bottom: 5 }).show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        let status = match &self.mesh {
                            Some(m) => format!("{} tris · {} verts", fmt_count(m.triangle_count()), fmt_count(m.vertices.len())),
                            None => "No model".into(),
                        };
                        ui.label(egui::RichText::new(status).font(theme::mono(12.0)).color(pal().text_3));
                        ui.add_space(6.0);
                        let before = self.view_mode;
                        widgets::segmented(ui, &mut self.view_mode, &[(ViewMode::Lit, "Lit"), (ViewMode::Colour, "Colour")], 36.0);
                        if self.view_mode != before {
                            self.flash_view();
                        }
                        // Every other view: one map on its own, a bake, the checks, the wireframe.
                        let other = !matches!(self.view_mode, ViewMode::Lit | ViewMode::Colour);
                        let mut on = other || self.views_open || self.wireframe;
                        let label = if other { self.view_mode.name() } else { "Views" };
                        let tip = format!("{}: roughness, metal, height and the other maps on their own, the checks and the wireframe", commands::tip(Cmd::CycleView(false)));
                        let b = widgets::chip(ui, label, &mut on).on_hover_text(tip);
                        if b.clicked() {
                            self.views_open = !self.views_open;
                            self.camera_open = false;
                            self.light_open = false;
                            self.parts_open = false;
                        }
                        views_button = Some(b.rect);
                        widgets::vdivider(ui, 18.0);
                        let mut flat = self.flat.is_some() && self.split.is_none();
                        let flat_tip = format!("{}: {}", commands::tip(Cmd::FlatView), commands::get(Cmd::FlatView).about);
                        if widgets::chip(ui, "Flat", &mut flat).on_hover_text(flat_tip).clicked() {
                            self.run(Cmd::FlatView);
                        }
                        let mut split = self.split.is_some();
                        let split_tip = format!("{}: {}", commands::tip(Cmd::SideBySide), commands::get(Cmd::SideBySide).about);
                        if widgets::chip(ui, "Both", &mut split).on_hover_text(split_tip).clicked() {
                            self.run(Cmd::SideBySide);
                        }
                        let tip = "Camera: how dragging turns the model and how scrolling zooms";
                        let b = widgets::icon_button(ui, icons::ROTATE_3D, self.camera_open, 36.0, tip);
                        if b.clicked() {
                            self.camera_open = !self.camera_open;
                            self.light_open = false;
                            self.views_open = false;
                            self.parts_open = false;
                        }
                        camera_button = Some(b.rect);
                        let l = widgets::icon_button(ui, icons::SUN, self.light_open, 36.0, &self.tip(Cmd::LightingPanel));
                        if l.clicked() {
                            self.light_open = !self.light_open;
                            self.camera_open = false;
                            self.views_open = false;
                            self.parts_open = false;
                        }
                        light_button = Some(l.rect);
                        let hiding = !self.visibility.is_clear();
                        let b = widgets::icon_button(ui, icons::BOX, self.parts_open || hiding, 36.0, &self.tip(Cmd::PartsPanel));
                        if b.clicked() {
                            self.run(Cmd::PartsPanel);
                        }
                        parts_button = Some(b.rect);
                    });
                });
            });
        if let (true, Some(button)) = (self.views_open, views_button) {
            self.views_popover(ctx, button);
        }
        if let (true, Some(button)) = (self.camera_open, camera_button) {
            self.camera_popover(ctx, button);
        }
        if let (true, Some(button)) = (self.light_open, light_button) {
            self.light_popover(ctx, button);
        }
        if let (true, Some(button)) = (self.parts_open, parts_button) {
            self.parts_popover(ctx, button);
        }
    }

    /// How the model is lit, opened from the view bar: a rig or an environment image, the
    /// floor shadow and the turntable.
    fn light_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let mut load = false;
        let mut browse = false;
        let mut pick_env: Option<PathBuf> = None;
        let popover = egui::Area::new(egui::Id::unique("light_popover"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(button.center_top() - egui::vec2(0.0, 18.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    let w = 280.0;
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "Lighting");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.light_open = false;
                            }
                            if widgets::reset_all(ui, self.lighting_moved(), "lighting") {
                                self.reset_lighting();
                            }
                        });
                    });
                    let with_env = self.env_on && self.renderer.has_environment();
                    ui.add_enabled_ui(!with_env, |ui| {
                        let presets = LightPreset::ALL.map(|p| (p, p.name()));
                        widgets::segmented_fill(ui, &mut self.light_preset, &presets, 30.0);
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(self.light_preset.about()).color(pal().text_3));
                    });
                    ui.add_space(6.0);
                    let mut deg = self.light_yaw.to_degrees().rem_euclid(360.0);
                    if labelled_slider(ui, "Light rotation", &mut deg, LIGHT_YAW.to_degrees(), 0.0..=360.0, w, |v| format!("{v:.0}°")).changed() {
                        self.light_yaw = deg.to_radians();
                    }
                    labelled_slider(ui, "Exposure", &mut self.exposure, 1.0, 0.25..=3.0, w, |v| format!("{v:.2}"));
                    self.tonemap_picker(ui, "lighting");
                    panel_divider(ui);
                    widgets::caps_label(ui, "Environment");
                    ui.add_space(4.0);
                    if let Some((path, ..)) = &self.env_loading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(egui::RichText::new(format!("Loading {}…", project::display_name(path))).color(pal().text_3));
                        });
                    }
                    match self.env_path.clone().filter(|_| self.renderer.has_environment()) {
                        Some(path) => {
                            ui.horizontal(|ui| {
                                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                let whose = crate::cc0::hdri_credit(&path).map(|c| format!("\nby {c}")).unwrap_or_default();
                                ui.label(egui::RichText::new(name).font(theme::mono(12.0)).color(pal().text)).on_hover_text(format!("{}{whose}", path.display()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::icon_action(ui, icons::TRASH, true, 26.0, "Stop using it").clicked() {
                                        self.renderer.set_environment(&self.rs, None);
                                        self.env_path = None;
                                        self.env_on = false;
                                    }
                                    if widgets::icon_action(ui, icons::FOLDER_OPEN, true, 26.0, "Load another").clicked() {
                                        load = true;
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                widgets::chip(ui, "Light with it", &mut self.env_on).on_hover_text("Light the model from the image instead of the rig above");
                                widgets::chip(ui, "Show behind", &mut self.env_background).on_hover_text("See the image behind the model");
                            });
                            labelled_slider(ui, "Background blur", &mut self.env_blur, ENV_BLUR, 0.0..=1.0, w, pct);
                        }
                        None => {
                            ui.label(egui::RichText::new("Light the model from an HDR panorama (.hdr or .exr), the way a game scene would.").color(pal().text_3));
                            ui.add_space(4.0);
                            load = widgets::button(ui, "Load HDRI…", false, 30.0).clicked();
                        }
                    }
                    // Ones that come with Umber, a tap away.
                    if let Some(dir) = bundled_environments() {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Or").color(pal().text_3));
                            for (file, label, about) in [("studio.hdr", "Studio", "A photo studio: soft boxes, even light"), ("forest.hdr", "Forest", "Daylight through trees, green and dappled"), ("night.hdr", "Night", "A golf course under a moonless sky: dark, with distant lamps")] {
                                let path = dir.join(file);
                                let on = self.env_path.as_ref() == Some(&path);
                                let mut lit = on;
                                if widgets::chip(ui, label, &mut lit).on_hover_text(about).clicked() && !on {
                                    pick_env = Some(path);
                                }
                            }
                        });
                    }
                    ui.add_space(4.0);
                    browse = widgets::button(ui, "Browse free HDRIs…", false, 30.0).on_hover_text(commands::get(Cmd::BrowseFreeHdris).about).clicked();
                    panel_divider(ui);
                    labelled_slider(ui, "Floor shadow", &mut self.shadow, FLOOR_SHADOW, 0.0..=1.0, w, pct);
                    ui.add_space(4.0);
                    let key = commands::key_label(Cmd::Turntable).unwrap_or_default();
                    ui.horizontal(|ui| {
                        widgets::chip(ui, &format!("Turntable  {key}"), &mut self.turntable).on_hover_text("Turn the model slowly round, to look it over");
                        widgets::chip(ui, "Contact shading", &mut self.occlusion).on_hover_text(commands::get(Cmd::Occlusion).about);
                    });
                });
            });
        if load {
            self.open_environment();
        }
        if browse {
            self.cc0.hdri_open = true;
            self.light_open = false;
        }
        if let Some(path) = pick_env {
            self.load_environment(&path, true);
        }
        let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.light_open = false;
        }
    }

    /// Whether any lighting setting is off from how Umber starts.
    fn lighting_moved(&self) -> bool {
        self.light_preset != LightPreset::Studio
            || self.light_yaw != LIGHT_YAW
            || self.exposure != 1.0
            || self.env_on
            || self.env_blur != ENV_BLUR
            || !self.env_background
            || self.shadow != FLOOR_SHADOW
            || !self.occlusion
    }

    /// Lighting as Umber starts: the Studio rig, no environment lighting (a loaded image stays
    /// loaded, a tap from use again), the floor shadow and contact shading as they were.
    fn reset_lighting(&mut self) {
        self.light_preset = LightPreset::Studio;
        self.light_yaw = LIGHT_YAW;
        self.exposure = 1.0;
        self.env_on = false;
        self.env_blur = ENV_BLUR;
        self.env_background = true;
        self.shadow = FLOOR_SHADOW;
        self.occlusion = true;
    }

    /// How the camera moves, opened from the view bar.
    /// Every way of seeing the model, opened from the view bar: the maps on their own, what was
    /// baked, the checks, and the wireframe over any of them.
    fn views_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let mut pick = None;
        let popover = egui::Area::new(egui::Id::unique("views_popover"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(button.center_top() - egui::vec2(0.0, 18.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "Views");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.views_open = false;
                            }
                        });
                    });
                    let groups: [(&str, &[ViewMode]); 4] = [
                        ("Shading", &[ViewMode::Lit, ViewMode::Colour, ViewMode::Normals]),
                        ("Maps, one at a time", &[ViewMode::Roughness, ViewMode::Metal, ViewMode::Height, ViewMode::Occlusion, ViewMode::Glow, ViewMode::Alpha]),
                        ("Baked from the model", &[ViewMode::Curvature, ViewMode::Thickness, ViewMode::BakedOcclusion]),
                        ("Checks", &[ViewMode::UvCheck, ViewMode::Stretch]),
                    ];
                    for (name, modes) in groups {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(name).color(pal().text_2).size(12.0));
                        ui.horizontal_wrapped(|ui| {
                            for &m in modes {
                                let mut on = self.view_mode == m;
                                let tip = format!("{}: {}", commands::tip(Cmd::View(m)), commands::get(Cmd::View(m)).about);
                                if widgets::chip(ui, m.name(), &mut on).on_hover_text(tip).clicked() {
                                    pick = Some(m);
                                }
                            }
                        });
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let tip = format!("{}: {}", commands::tip(Cmd::Wireframe), commands::get(Cmd::Wireframe).about);
                        if widgets::chip(ui, "Wireframe", &mut self.wireframe).on_hover_text(tip).clicked() {
                            self.view_flash = None;
                        }
                        ui.add_enabled_ui(self.wireframe, |ui| {
                            widgets::track_slider(ui, &mut self.wire_opacity, 0.1..=1.0, 140.0).on_hover_text("How strongly the edges show");
                        });
                    });
                    ui.add_space(6.0);
                    let how = format!("{} steps through the views, {} shows the wireframe.", commands::key_label(Cmd::CycleView(false)).unwrap_or_default(), commands::key_label(Cmd::Wireframe).unwrap_or_default());
                    ui.label(egui::RichText::new(how).color(pal().text_3).size(11.5));
                });
            });
        if let Some(m) = pick {
            self.run(Cmd::View(m));
        }
        let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.views_open = false;
        }
    }

    fn camera_popover(&mut self, ctx: &egui::Context, button: Rect) {
        let mut prefs = self.cam_prefs;
        let mut snap = None;
        let mut toggle_ortho = false;
        let popover = egui::Area::new(egui::Id::unique("camera_popover"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(button.center_top() - egui::vec2(0.0, 18.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                    let w = 260.0;
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        widgets::caps_label(ui, "Camera");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked() {
                                self.camera_open = false;
                            }
                            if widgets::reset_all(ui, prefs != CameraPrefs::default(), "the camera") {
                                prefs = CameraPrefs::default();
                            }
                        });
                    });
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new("Turns about").color(pal().text_2).size(12.0));
                    widgets::segmented_fill(ui, &mut prefs.pivot, &[(Pivot::Cursor, "What you grab"), (Pivot::Centre, "Model centre")], 30.0);
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Turning").color(pal().text_2).size(12.0));
                    widgets::segmented_fill(ui, &mut prefs.turning, &[(Turning::Turntable, "Up stays up"), (Turning::Free, "Free")], 30.0);
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Look straight along").color(pal().text_2).size(12.0));
                    ui.horizontal_wrapped(|ui| {
                        for sn in camera::Snap::ALL {
                            let mut on = self.camera.snapped() == Some(sn);
                            let tip = format!("{}: {}", commands::tip(Cmd::Snap(sn)), commands::get(Cmd::Snap(sn)).about);
                            if widgets::chip(ui, sn.name(), &mut on).on_hover_text(tip).clicked() {
                                snap = Some(sn);
                            }
                        }
                        let mut ortho = self.camera.ortho;
                        let tip = format!("{}: {}", commands::tip(Cmd::Ortho), commands::get(Cmd::Ortho).about);
                        if widgets::chip(ui, "Orthographic", &mut ortho).on_hover_text(tip).clicked() {
                            toggle_ortho = true;
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        widgets::chip(ui, "Zoom to cursor", &mut prefs.zoom_to_cursor)
                            .on_hover_text("Scrolling zooms towards what's under the cursor");
                        widgets::chip(ui, "Spin on a flick", &mut prefs.momentum)
                            .on_hover_text("Let go mid-drag and the model turns on for a moment, then settles");
                    });
                    ui.add_space(6.0);
                    let how = "Right-drag, or Space+drag, turns. Shift, or both pen buttons, moves it instead. Scroll zooms.";
                    ui.label(egui::RichText::new(how).color(pal().text_3).size(11.5));
                });
            });
        if prefs != self.cam_prefs {
            self.set_cam_prefs(prefs);
        }
        if let Some(sn) = snap {
            self.run(Cmd::Snap(sn));
        }
        if toggle_ortho {
            self.run(Cmd::Ortho);
        }
        let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        if press.is_some_and(|p| !popover.response.rect.contains(p) && !button.contains(p)) {
            self.camera_open = false;
        }
    }

    fn welcome(&mut self, ctx: &egui::Context, vp: Rect) {
        // Something on its way in: say so, rather than offering to open something else.
        if let Some(job) = &self.opening {
            let name = project::display_name(&job.path);
            let f = job.fraction();
            egui::Area::new(egui::Id::unique("welcome")).order(Order::Foreground).pivot(Align2::CENTER_CENTER).fixed_pos(vp.center()).show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::same(28)).show(ui, |ui| {
                    ui.set_width(380.0);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(format!("Opening {name}")).font(theme::semibold(18.0)));
                        if f > 0.0 {
                            ui.add_space(2.0);
                            ui.label(egui::RichText::new(pct(f)).font(theme::mono(12.0)).color(pal().text_3));
                        }
                    });
                });
            });
            return;
        }
        egui::Area::new(egui::Id::unique("welcome")).order(Order::Foreground).pivot(Align2::CENTER_CENTER).fixed_pos(vp.center()).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(28)).show(ui, |ui| {
                ui.set_width(380.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(icons::BOX).font(theme::icon_font(34.0)).color(pal().accent));
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Open a model to start painting").font(theme::semibold(18.0)));
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new("Drop a model or an .umber project anywhere in this window.").color(pal().text_3));
                    ui.add_space(16.0);
                    if widgets::button(ui, "Open model…", true, 40.0).clicked() {
                        self.open_dialog();
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(commands::key_label(Cmd::Open).unwrap_or_default()).font(theme::mono(11.0)).color(pal().text_3));
                    ui.add_space(14.0);
                    ui.label(egui::RichText::new("or try a shape").color(pal().text_3).size(12.0));
                    ui.add_space(4.0);
                    // Measured, so the pair sits exactly on the card's centre line.
                    let gap = 8.0;
                    let w = widgets::button_width(ui.ctx(), "Sphere") + gap + widgets::button_width(ui.ctx(), "Cube");
                    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::hover());
                    let centred = Rect::from_center_size(row.center(), egui::vec2(w, 34.0));
                    ui.scope_builder(UiBuilder::new().max_rect(centred).layout(Layout::left_to_right(Align::Center)), |ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        if widgets::button(ui, "Sphere", false, 34.0).clicked() {
                            self.practice = None;
                            self.set_mesh(mesh::sphere(96, 48));
                        }
                        if widgets::button(ui, "Cube", false, 34.0).clicked() {
                            self.practice = None;
                            self.set_mesh(mesh::cube());
                        }
                    });
                    if practice::dir().is_some() {
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new("or practise, step by step").color(pal().text_3).size(12.0));
                        ui.add_space(4.0);
                        // Three to a row, each row centred, so it fits a small tablet's card.
                        for row in practice::MODELS.chunks(3).enumerate() {
                            let (r, models) = row;
                            let gap = 8.0;
                            let w = models.iter().map(|m| widgets::button_width(ui.ctx(), m.name)).sum::<f32>() + gap * (models.len() - 1) as f32;
                            let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::hover());
                            let centred = Rect::from_center_size(line.center(), egui::vec2(w, 34.0));
                            ui.scope_builder(UiBuilder::new().max_rect(centred).layout(Layout::left_to_right(Align::Center)), |ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (k, m) in models.iter().enumerate() {
                                    if widgets::button(ui, m.name, false, 34.0).on_hover_text(m.teaches).clicked() {
                                        self.start_practice(r * 3 + k);
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    }
                    self.recovery_list(ui);
                });
            });
        });
    }

    /// Unsaved work an earlier Umber left behind (it closed without saving, or crashed).
    fn recovery_list(&mut self, ui: &mut egui::Ui) {
        if self.recoverable.is_empty() {
            return;
        }
        ui.add_space(10.0);
        panel_divider(ui);
        ui.label(egui::RichText::new("Unsaved work from last time").color(pal().text_3).size(12.0));
        ui.add_space(4.0);
        let (mut recover, mut discard) = (None, None);
        for (i, r) in self.recoverable.iter().take(3).enumerate() {
            let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::hover());
            ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.label(egui::RichText::new(icons::HISTORY).font(theme::icon_font(16.0)).color(pal().accent));
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(egui::RichText::new(&r.name).color(pal().text)).truncate());
                    let age = r.modified.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0);
                    ui.label(egui::RichText::new(when(age)).color(pal().text_3).size(11.5));
                });
            });
            ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)), |ui| {
                if widgets::icon_action(ui, icons::X, true, 30.0, "Throw this away").clicked() {
                    discard = Some(i);
                }
                if widgets::button(ui, "Recover", false, 30.0).on_hover_text(home_relative(&r.path)).clicked() {
                    recover = Some(r.path.clone());
                }
            });
        }
        if let Some(i) = discard {
            let gone = self.recoverable.remove(i);
            let _ = std::fs::remove_file(&gone.path);
        }
        if let Some(path) = recover {
            self.open_project(&path, true);
        }
    }

    /// Whether the material library is up: the Materials workspace, with none of the screens
    /// opened from it (graph, free materials, Material Maker) over it.
    fn library_showing(&self) -> bool {
        self.workspace == Workspace::Materials && self.mesh.is_some() && !self.graph_open && !self.cc0.materials_open && !self.mm_open
    }

    fn workspace_placard(&mut self, ctx: &egui::Context, vp: Rect) {
        if self.workspace == Workspace::Materials {
            if self.graph_open {
                self.graph_editor(ctx, vp);
            } else if self.cc0.materials_open {
                if let Some(action) = self.cc0.show_materials(ctx, vp, &self.my_materials) {
                    self.cc0_action(action);
                }
            } else if self.mm_open {
                self.mm_browser(ctx, vp);
            } else {
                self.material_library(ctx, vp);
                return;
            }
            // Esc closes the screen that's up, back to painting, unless it's for a text box, a
            // menu, or a name being typed. (The shelf does the same in its own code.)
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ctx.memory(|m| m.focused().is_none()) && !ctx.any_popup_open() && self.save_name.is_none() && !self.palette.open {
                self.leave_materials();
            }
        }
    }

    /// Closes the graph editor, the free materials or the Material Maker library, whichever is up,
    /// and goes back to painting. A graph wired to a layer lets go of it, as Done does.
    fn leave_materials(&mut self) {
        if self.graph_open && self.live_layer {
            self.live_layer = false;
            self.placing = false;
        }
        self.graph_open = false;
        self.cc0.materials_open = false;
        self.mm_open = false;
        self.workspace = Workspace::Paint;
    }

    /// Read a shared material and ask whether to add it to your materials.
    fn offer_material(&mut self, path: &Path) {
        if material_maker::is_ptex(path) {
            self.offered_ptex.push(path.to_owned());
            return;
        }
        match library::read_file(path) {
            Ok(m) => self.offered_materials.push(m),
            Err(e) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.toast = Some((format!("Couldn't read {name}: {e:#}"), self.now));
            }
        }
    }

    /// Add a shared material to your materials, under a name that isn't taken.
    fn add_material(&mut self, m: library::Saved) -> String {
        let name = library::free_name(&m.name, &self.my_materials);
        let saved = library::Saved { name: name.clone(), graph: m.graph, tags: m.tags, folder: String::new(), maps: None, credit: None };
        let msg = match library::save(&saved) {
            Ok(()) => format!("Added {name} to your materials (Materials workspace, under Yours)."),
            Err(e) => format!("Couldn't add {name}: {e:#}"),
        };
        self.my_materials = library::load();
        msg
    }

    fn import_material(&mut self) {
        let preset = std::env::var_os("UMBER_MATERIAL_IMPORT").map(PathBuf::from);
        let picked = preset.or_else(|| {
            let mut dialog = self
                .dialog()
                .set_title("Import a material")
                .add_filter("Materials (Umber, Material Maker, or a texture set's colour map)", &[library::EXTENSION, material_maker::EXTENSION, "png", "jpg", "jpeg", "tga"]);
            if let Some(dir) = self.start_folder() {
                dialog = dialog.set_directory(dir);
            }
            dialog.pick_file()
        });
        let Some(path) = picked else { return };
        // Picking it is the asking: it goes straight in.
        if material_maker::is_ptex(&path) {
            self.draw_ptex(&path);
            return;
        }
        if is_image(&path) {
            self.import_maps(&path);
            return;
        }
        match library::read_file(&path) {
            Ok(m) => {
                let msg = self.add_material(m);
                self.toast = Some((msg, self.now));
            }
            Err(e) => self.toast = Some((format!("Couldn't import it: {e:#}"), self.now)),
        }
    }

    /// A texture set (Material Maker's exported maps, or any set) kept as one of your
    /// materials, by any one of its maps.
    fn import_maps(&mut self, picked: &Path) {
        let set = crate::texture_set::find_set(picked);
        let mut files: Vec<PathBuf> = match &set {
            Some(s) => [&s.colour, &s.height, &s.rough, &s.gloss, &s.metal, &s.arm, &s.opacity].into_iter().flatten().cloned().chain(s.normal.iter().map(|(p, _)| p.clone())).collect(),
            None => vec![picked.to_owned()],
        };
        files.dedup();
        let colour = set.as_ref().and_then(|s| s.colour.clone()).unwrap_or_else(|| picked.to_owned());
        let name = {
            let stem = colour.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let base = crate::texture_set::classify(&colour).map(|(_, k)| k).unwrap_or(stem);
            material_maker::tidy_name(Path::new(&base))
        };
        self.toast = Some((
            match library::add_maps(&name, &files, &colour, &self.my_materials) {
                Ok(m) => format!("Added {} to your materials ({} maps), under Yours in the Materials workspace.", m.name, files.len()),
                Err(e) => format!("Couldn't add those maps: {e:#}"),
            },
            self.now,
        ));
        self.my_materials = library::load();
    }

    /// Have Material Maker draw a .ptex to maps, on a worker, then keep them as one of your
    /// materials. Asks where Material Maker is the first time.
    fn draw_ptex(&mut self, ptex: &Path) {
        if self.mm_job.is_some() {
            self.toast = Some(("Material Maker is still drawing the last one.".into(), self.now));
            return;
        }
        let program = material_maker::find(library::material_maker().as_deref()).or_else(|| {
            let picked = self.dialog().set_title("Where is Material Maker? (Umber asks it to draw .ptex materials)").pick_file()?;
            let _ = library::set_material_maker(&picked);
            Some(picked)
        });
        let Some(program) = program else {
            self.toast = Some((
                "Umber needs Material Maker to draw .ptex materials (free, from github.com/RodZill4/material-maker). Or export maps from it and import those.".into(),
                self.now,
            ));
            return;
        };
        let name = material_maker::tidy_name(ptex);
        let (ptex, ctx) = (ptex.to_owned(), self.ctx.clone());
        let out = std::env::temp_dir().join(format!("umber-material-maker-{}-{}", std::process::id(), self.now as u64));
        let size = texset::size().min(2048);
        let job = std::thread::spawn(move || {
            let r = material_maker::export(&program, &ptex, &out, size);
            ctx.request_repaint();
            r
        });
        self.toast = Some((format!("Material Maker is drawing {name}…"), self.now));
        self.mm_job = Some((name, vec!["material maker".into()], None, job));
    }

    /// Have Material Maker draw shared material `m` from its website, then keep it, credited.
    fn draw_online(&mut self, m: &material_maker::Online) {
        if self.mm_job.is_some() {
            self.toast = Some(("Material Maker is still drawing the last one.".into(), self.now));
            return;
        }
        let program = material_maker::find(library::material_maker().as_deref()).or_else(|| {
            let picked = self.dialog().set_title("Where is Material Maker? (Umber asks it to draw materials)").pick_file()?;
            let _ = library::set_material_maker(&picked);
            Some(picked)
        });
        let Some(program) = program else {
            self.toast = Some(("Umber needs Material Maker to draw these (free, from github.com/RodZill4/material-maker).".into(), self.now));
            return;
        };
        let (id, ctx) = (m.id, self.ctx.clone());
        let out = std::env::temp_dir().join(format!("umber-material-maker-{}-{id}", std::process::id()));
        let size = texset::size().min(2048);
        let job = std::thread::spawn(move || {
            let r = material_maker::export_online(&program, id, &out, size);
            ctx.request_repaint();
            r
        });
        let mut tags = vec!["material maker".to_owned(), m.license.to_lowercase()];
        tags.extend(m.tags.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty() && t.len() < 20).take(4));
        let credit = Some(format!("{}, {}", m.author, m.license));
        self.toast = Some((format!("Material Maker is drawing {}…", m.name), self.now));
        self.mm_job = Some((m.name.clone(), tags, credit, job));
    }

    /// Material Maker's online library: search it, filter by licence, and add one to your
    /// materials.
    fn mm_browser(&mut self, ctx: &egui::Context, vp: Rect) {
        // The list, fetched on a worker the first time.
        if self.mm_list.is_none() && self.mm_list_job.is_none() {
            let ctx = self.ctx.clone();
            self.mm_list_job = Some(std::thread::spawn(move || {
                let r = material_maker::library();
                ctx.request_repaint();
                r
            }));
        }
        if self.mm_list_job.as_ref().is_some_and(|j| j.is_finished())
            && let Some(job) = self.mm_list_job.take()
        {
            self.mm_list = Some(match job.join() {
                Ok(Ok(list)) => Ok(Rc::new(list)),
                Ok(Err(e)) => Err(format!("{e:#}")),
                Err(_) => Err("fetching the list stopped unexpectedly".into()),
            });
        }
        // Thumbnails are fetched one after another on a worker of their own.
        if self.mm_fetch.is_none() {
            let (send, recv) = mpsc::channel::<u32>();
            let recv = std::sync::Arc::new(std::sync::Mutex::new(recv));
            // Four at a time: quick to fill a screen, gentle on the site.
            for _ in 0..4 {
                let (recv, ctx) = (recv.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    loop {
                        let next = recv.lock().ok().and_then(|r| r.recv().ok());
                        let Some(id) = next else { break };
                        let _ = material_maker::thumbnail(id);
                        ctx.request_repaint();
                    }
                });
            }
            self.mm_fetch = Some(send);
        }
        let width = (vp.width() - 92.0 - 352.0 - 32.0).clamp(320.0, 760.0);
        let (mut back, mut close, mut more, mut add) = (false, false, false, None);
        let list = self.mm_list.clone();
        let query = self.mm_search.trim().to_lowercase();
        egui::Area::new(egui::Id::unique("material maker")).order(Order::Foreground).fixed_pos(vp.min + egui::vec2(92.0, 16.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Material Maker library").font(theme::semibold(15.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::icon_button(ui, icons::X, false, 32.0, "Close, back to painting (Esc)").clicked();
                        back = widgets::button(ui, "Your shelf", false, 28.0).on_hover_text("Back to the Materials shelf").clicked();
                    });
                });
                ui.label(egui::RichText::new("Materials people have shared at materialmaker.org. Pick one and Material Maker draws it (it needs to be installed); it goes on your shelf, credited.").color(pal().text_2));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ui.add(egui::TextEdit::singleline(&mut self.mm_search).hint_text("Search by name, tag or author").desired_width(220.0).min_size(egui::vec2(0.0, 26.0))).changed() {
                        self.mm_shown = 48;
                    }
                    for (key, label, about) in [("", "Any licence", "Everything shared"), ("CC0", "CC0", "Free for anything, no credit needed"), ("CC-BY", "CC-BY", "Free to use; credit the author where you ship it")] {
                        let mut on = self.mm_licence == key;
                        if widgets::chip(ui, label, &mut on).on_hover_text(about).clicked() {
                            self.mm_licence = key.to_owned();
                            self.mm_shown = 48;
                        }
                    }
                });
                ui.add_space(8.0);
                let all = match &list {
                    None => {
                        ui.label(egui::RichText::new("Fetching the list from materialmaker.org…").color(pal().text_3));
                        return;
                    }
                    Some(Err(e)) => {
                        ui.label(egui::RichText::new(format!("Couldn't get the list: {e}.")).color(pal().text_2));
                        return;
                    }
                    Some(Ok(all)) => all.clone(),
                };
                let found: Vec<&material_maker::Online> = all
                    .iter()
                    .filter(|m| self.mm_licence.is_empty() || m.license == self.mm_licence)
                    .filter(|m| query.is_empty() || m.name.to_lowercase().contains(&query) || m.tags.to_lowercase().contains(&query) || m.author.to_lowercase().contains(&query))
                    .collect();
                let cols = ((width + 10.0) / 98.0).floor().max(3.0) as usize;
                let side = ((width - 10.0 * (cols as f32 - 1.0)) / cols as f32).floor();
                let mut budget = 8;
                egui::ScrollArea::vertical().max_height((vp.height() - 300.0).max(240.0)).auto_shrink([false, true]).show(ui, |ui| {
                    ui.label(egui::RichText::new(format!("{} found", found.len())).color(pal().text_3));
                    for row in found.iter().take(self.mm_shown).collect::<Vec<_>>().chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            for m in row {
                                ui.vertical(|ui| {
                                    ui.set_width(side);
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                                    ui.painter().rect_filled(rect, CornerRadius::same(10), pal().raised);
                                    // Its thumbnail: from the cache when there, otherwise asked for once.
                                    if !self.mm_thumbs.contains_key(&m.id) {
                                        let cached = material_maker::cache_dir().map(|d| d.join("material-maker").join(format!("material_{}.webp", m.id)));
                                        if let Some(path) = cached.filter(|p| p.exists()) {
                                            if budget > 0 {
                                                budget -= 1;
                                                let t = image::open(&path).ok().map(|img| {
                                                    let img = img.to_rgba8();
                                                    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                                                    self.ctx.load_texture("mm thumb", ci, egui::TextureOptions::LINEAR)
                                                });
                                                self.mm_thumbs.insert(m.id, t);
                                            }
                                        } else if self.mm_asked.insert(m.id)
                                            && let Some(f) = &self.mm_fetch
                                        {
                                            let _ = f.send(m.id);
                                        }
                                    }
                                    if let Some(Some(t)) = self.mm_thumbs.get(&m.id) {
                                        egui::Image::new((t.id(), rect.size())).corner_radius(10).paint_at(ui, rect);
                                    }
                                    let on = self.mm_picked == Some(m.id);
                                    if on {
                                        ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                                    } else if resp.hovered() {
                                        ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                                    }
                                    ui.add(egui::Label::new(egui::RichText::new(&m.name).color(if on { pal().text } else { pal().text_2 }).size(12.0)).truncate());
                                    if widgets::tapped(&resp.on_hover_text(format!("{}\nby {} · {}", m.name, m.author, m.license))) {
                                        self.mm_picked = Some(m.id);
                                    }
                                });
                            }
                        });
                        ui.add_space(6.0);
                    }
                    if found.len() > self.mm_shown && widgets::button(ui, "Show more", false, 30.0).clicked() {
                        more = true;
                    }
                });
                if budget == 0 {
                    ui.ctx().request_repaint();
                }
                ui.add_space(6.0);
                // The one picked: who made it, what its licence asks, and the way to add it.
                let picked = self.mm_picked.and_then(|id| all.iter().find(|m| m.id == id).cloned());
                ui.horizontal(|ui| match &picked {
                    Some(m) => {
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(format!("{} by {}", m.name, m.author)).color(pal().text));
                            ui.label(egui::RichText::new(format!("{}: {}", m.license, m.licence_note())).color(pal().text_3).size(12.0));
                            if !m.description.trim().is_empty() {
                                ui.add(egui::Label::new(egui::RichText::new(m.description.trim()).color(pal().text_3).size(12.0)).truncate());
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let busy = self.mm_job.is_some();
                            if ui.add_enabled_ui(!busy, |ui| widgets::button(ui, if busy { "Drawing…" } else { "Add to my materials" }, true, 34.0)).inner.clicked() {
                                add = Some(m.clone());
                            }
                        });
                    }
                    None => {
                        ui.label(egui::RichText::new("Tap one to see who made it and what its licence asks.").color(pal().text_3));
                    }
                });
            });
        });
        if more {
            self.mm_shown += 48;
        }
        if back {
            self.mm_open = false;
        }
        if close {
            self.leave_materials();
        }
        if let Some(m) = add {
            self.draw_online(&m);
        }
    }

    fn poll_material_maker(&mut self) {
        let Some((name, _, _, job)) = &self.mm_job else { return };
        if !job.is_finished() {
            self.toast = Some((format!("Material Maker is drawing {name}…"), self.now));
            self.ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }
        let Some((name, tags, credit, job)) = self.mm_job.take() else { return };
        match job.join() {
            Ok(Ok(maps)) => {
                let colour = material_maker::colour_map(&maps).unwrap_or_else(|| maps[0].clone());
                self.toast = Some((
                    match library::add_maps_with(&name, &maps, &colour, &self.my_materials, tags, credit) {
                        Ok(m) => format!("Added {} from Material Maker to your materials, under Yours in the Materials workspace.", m.name),
                        Err(e) => format!("Couldn't keep {name}: {e:#}"),
                    },
                    self.now,
                ));
                if let Some(dir) = colour.parent() {
                    let _ = std::fs::remove_dir_all(dir);
                }
                self.my_materials = library::load();
            }
            Ok(Err(e)) => self.toast = Some((format!("Material Maker couldn't draw {name}: {e:#}"), self.now)),
            Err(_) => self.toast = Some(("Drawing it stopped unexpectedly.".into(), self.now)),
        }
    }

    /// Put away what the free-asset downloads have finished: a material onto your shelf with
    /// its credit, an HDRI as the light.
    fn poll_cc0(&mut self) {
        for event in self.cc0.poll() {
            match event {
                cc0_browser::Event::Material { asset, colour, maps } => {
                    let msg = match library::add_maps_with(&asset.name, &maps, &colour, &self.my_materials, asset.shelf_tags(), Some(asset.credit())) {
                        Ok(m) => format!("Added {} to your materials, credited to {}.", m.name, asset.author),
                        Err(e) => format!("Couldn't keep {}: {e:#}", asset.name),
                    };
                    self.toast = Some((msg, self.now));
                    self.my_materials = library::load();
                }
                cc0_browser::Event::Hdri { asset, path } => {
                    self.load_environment(&path, true);
                    // Closed, so the model it lights isn't hidden behind the picker.
                    self.cc0.hdri_open = false;
                    self.toast = Some((format!("Lighting the model with {}, by {}.", asset.name, asset.author), self.now));
                }
                cc0_browser::Event::Failed(msg) => self.toast = Some((msg, self.now)),
            }
        }
    }

    fn cc0_action(&mut self, action: cc0_browser::Action) {
        match action {
            cc0_browser::Action::Shelf => self.cc0.materials_open = false,
            cc0_browser::Action::Leave => self.leave_materials(),
            cc0_browser::Action::Close => self.cc0.hdri_open = false,
            cc0_browser::Action::Paint(name) => {
                if let Some(path) = self.my_materials.iter().find(|m| m.name == name).and_then(|m| m.maps_path()) {
                    self.pick_texture(Source::File(path));
                    self.cc0.materials_open = false;
                    self.colour_open = false;
                    self.workspace = Workspace::Paint;
                    self.tool = Tool::Brush;
                }
            }
        }
    }

    /// "Add to your materials?" for each Material Maker material dropped or opened.
    fn offered_ptex_modal(&mut self, ctx: &egui::Context) {
        if !self.offered_materials.is_empty() {
            return;
        }
        let Some(path) = self.offered_ptex.first().cloned() else { return };
        let name = material_maker::tidy_name(&path);
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("offered-ptex")).frame(theme::panel_frame().inner_margin(Margin::same(24))).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(egui::RichText::new(format!("Add {name} to your materials?")).font(theme::semibold(17.0)));
            ui.add_space(4.0);
            ui.label(egui::RichText::new("It's a Material Maker material: Material Maker draws its maps (a few seconds), then it goes on the Materials shelf under Yours, for every project. The work you have open doesn't change.").color(pal().text_2));
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, "Add to my materials", true, 36.0).clicked() {
                    choice = Some(true);
                }
                if widgets::button(ui, "Cancel", false, 36.0).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        if let Some(add) = choice {
            let p = self.offered_ptex.remove(0);
            if add {
                self.draw_ptex(&p);
            }
        }
    }

    /// Write `m` to a .umbermat file to share.
    fn export_material(&mut self, m: library::Saved) {
        let file = format!("{}.{}", m.name.trim().replace(['/', '\\'], "-"), library::EXTENSION);
        let preset = std::env::var_os("UMBER_MATERIAL_EXPORT").map(PathBuf::from).map(|d| d.join(&file));
        let picked = preset.or_else(|| {
            let mut dialog = self.dialog().set_title(format!("Export {} to share", m.name)).set_file_name(&file).add_filter("Umber materials", &[library::EXTENSION]);
            if let Some(dir) = self.start_folder() {
                dialog = dialog.set_directory(dir);
            }
            dialog.save_file()
        });
        let Some(mut path) = picked else { return };
        if !library::is_material_file(&path) {
            path.set_extension(library::EXTENSION);
        }
        self.toast = Some((
            match library::export(&m, &path) {
                Ok(()) => format!("Wrote {} to {}. Dropping it on Umber adds it to someone's materials.", m.name, home_relative(&path)),
                Err(e) => format!("Couldn't write it: {e:#}"),
            },
            self.now,
        ));
    }

    /// Tags or a folder for one of your materials.
    fn retag_modal(&mut self, ctx: &egui::Context) {
        let Some((name, mut text, folder)) = self.retagging.clone() else { return };
        let mut done = None;
        let folders: Vec<String> = {
            let mut f: Vec<String> = self.my_materials.iter().map(|m| m.folder.clone()).filter(|f| !f.is_empty()).collect();
            f.sort();
            f.dedup();
            f
        };
        let modal = egui::Modal::new(egui::Id::unique("retag")).frame(theme::panel_frame().inner_margin(Margin::same(20))).show(ctx, |ui| {
            ui.set_width(360.0);
            let title = if folder { format!("Which folder is {name} in?") } else { format!("Tags for {name}") };
            ui.label(egui::RichText::new(title).font(theme::semibold(16.0)));
            ui.add_space(4.0);
            let note = if folder { "Your materials are shown in their folders under Yours. Leave it empty for none." } else { "Words to find it by, with commas between: metal, worn, sci-fi. They show as filters on the shelf." };
            ui.label(egui::RichText::new(note).color(pal().text_2));
            ui.add_space(10.0);
            let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(if folder { "Folder" } else { "metal, worn" }).desired_width(f32::INFINITY));
            if ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                done = Some(true);
            }
            if folder && !folders.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for f in &folders {
                        if widgets::button(ui, f, false, 26.0).clicked() {
                            text = f.clone();
                        }
                    }
                });
            }
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, "Done", true, 34.0).clicked() {
                    done = Some(true);
                }
                if widgets::button(ui, "Cancel", false, 34.0).clicked() {
                    done = Some(false);
                }
            });
        });
        if modal.should_close() && done.is_none() {
            done = Some(false);
        }
        match done {
            None => self.retagging = Some((name, text, folder)),
            Some(keep) => {
                self.retagging = None;
                if keep && let Some(mut m) = self.my_materials.iter().find(|m| m.name == name).cloned() {
                    if folder {
                        m.folder = text.trim().to_owned();
                    } else {
                        m.tags = library::parse_tags(&text);
                    }
                    if let Err(e) = library::save(&m) {
                        self.toast = Some((format!("Couldn't change {name}: {e:#}"), self.now));
                    }
                    self.my_materials = library::load();
                }
            }
        }
    }

    /// "Add to your materials?" for each shared material dropped or opened.
    fn offered_material_modal(&mut self, ctx: &egui::Context) {
        let Some(m) = self.offered_materials.first().cloned() else { return };
        if self.thumb_for_offer.as_ref().is_none_or(|(g, _)| *g != m.graph) {
            let px = m.graph.render(96);
            let t = self.ctx.load_texture("offered material", brush_texture::thumbnail(&px.colour, 96), egui::TextureOptions::LINEAR);
            self.thumb_for_offer = Some((m.graph.clone(), t));
        }
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("offered-material")).frame(theme::panel_frame().inner_margin(Margin::same(24))).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                if let Some((_, t)) = &self.thumb_for_offer {
                    ui.add(egui::Image::new((t.id(), Vec2::splat(72.0))).corner_radius(10));
                }
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(format!("Add {} to your materials?", m.name)).font(theme::semibold(17.0)));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("It goes on the Materials shelf under Yours, for every project. The work you have open doesn't change.").color(pal().text_2));
                });
            });
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, "Add to my materials", true, 36.0).clicked() {
                    choice = Some(true);
                }
                if widgets::button(ui, "Cancel", false, 36.0).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        if let Some(add) = choice {
            let m = self.offered_materials.remove(0);
            if add {
                let msg = self.add_material(m);
                self.toast = Some((msg, self.now));
            }
        }
    }

    /// The graph as a Godot shader and material, in a folder chosen (starting at the export
    /// folder, so it lands in the Godot project).
    fn export_graph_shader(&mut self) {
        let start = self.export_dir.clone().or_else(|| self.maps_dir.clone());
        let mut dialog = self.dialog().set_title("Write the material's Godot shader to which folder?");
        if let Some(s) = start {
            dialog = dialog.set_directory(s);
        }
        let dir = match std::env::var_os("UMBER_SHADER_DIR") {
            Some(d) => PathBuf::from(d),
            None => match dialog.pick_folder() {
                Some(d) => d,
                None => return,
            },
        };
        let name = self.mesh.as_ref().map(|m| Path::new(&m.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).unwrap_or_default();
        let name = if name.is_empty() { "material".to_owned() } else { format!("{name} material") };
        // A graph too big for a shader to redo asks which of its settings stay live.
        let choices = self.graph.shader_live_choices();
        if self.graph.shader_is_big() && !choices.is_empty() {
            self.shader_live = Some((dir, name, choices.into_iter().map(|(n, what)| (n, what, true)).collect()));
            return;
        }
        self.write_shader(&dir, &name, None);
    }

    /// Write the graph's Godot shader at the project's map size, with `live` of a big graph's
    /// nodes keeping their settings (all of them when `None`).
    fn write_shader(&mut self, dir: &Path, name: &str, live: Option<Vec<usize>>) {
        if self.shader_job.is_some() {
            self.toast = Some(("Still writing the last Godot shader.".to_owned(), self.now));
            return;
        }
        let mut opts = graph::ShaderOptions::new(texset::size());
        opts.live = live;
        opts.relief = self.mesh.as_ref().map(|m| export::relief_scale(m.as_ref())).filter(|r| *r > 0.0);
        let (graph, dir, name, ctx) = (self.graph.clone(), dir.to_owned(), name.to_owned(), self.ctx.clone());
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("shader".into()).spawn(move || {
            let msg = match graph.write_godot_shader(&dir, &name, &opts) {
                Ok(files) => format!("Wrote a Godot shader, its material and {} pictures at {} px to {}.", files.len().saturating_sub(2), opts.size, home_relative(&dir)),
                Err(e) => format!("Couldn't write the shader: {e:#}"),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
        match spawned {
            Ok(_) => {
                self.shader_job = Some(rx);
                self.toast = Some((format!("Writing the Godot shader at {} px…", texset::size()), self.now));
            }
            Err(e) => self.toast = Some((format!("Couldn't start writing the shader: {e}"), self.now)),
        }
    }

    /// Tell what a finished shader write came to.
    fn poll_shader_job(&mut self) {
        if let Some(rx) = &self.shader_job {
            if let Ok(msg) = rx.try_recv() {
                self.toast = Some((msg, self.now));
                self.shader_job = None;
            }
        }
    }

    /// "Which settings stay live in Godot?" for a graph too big for a shader to redo: the rest is
    /// drawn into pictures.
    fn shader_live_modal(&mut self, ctx: &egui::Context) {
        let Some((_, _, choices)) = &mut self.shader_live else { return };
        let mut go = None;
        let modal = egui::Modal::new(egui::Id::unique("shader-live")).frame(theme::panel_frame().inner_margin(Margin::same(24))).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new("Which settings stay live in Godot?").font(theme::semibold(17.0)));
            ui.add_space(4.0);
            ui.label(egui::RichText::new("This material has too many parts for a shader to redo, so most of it goes as pictures. The ticked ones stay settings you can change in Godot's Inspector.").color(pal().text_2));
            ui.add_space(12.0);
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for (_, what, on) in choices.iter_mut() {
                    ui.checkbox(on, what.as_str());
                }
            });
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, "Write shader", true, 36.0).clicked() {
                    go = Some(true);
                }
                if widgets::button(ui, "Cancel", false, 36.0).clicked() {
                    go = Some(false);
                }
            });
        });
        if modal.should_close() && go.is_none() {
            go = Some(false);
        }
        if let Some(write) = go {
            if let Some((dir, name, choices)) = self.shader_live.take() {
                if write {
                    let live = choices.iter().filter(|c| c.2).map(|c| c.0).collect();
                    self.write_shader(&dir, &name, Some(live));
                }
            }
        }
    }

    /// The material graph: nodes wired into a material, previewed, then painted or filled.
    fn graph_editor(&mut self, ctx: &egui::Context, vp: Rect) {
        if self.graph_preview.as_ref().is_none_or(|(g, _)| *g != self.graph) {
            let px = self.graph.render(96);
            let t = self.ctx.load_texture("graph preview", brush_texture::thumbnail(&px.colour, 96), egui::TextureOptions::LINEAR);
            self.graph_preview = Some((self.graph.clone(), t));
        }
        let area = Rect::from_min_max(vp.min + egui::vec2(92.0, 16.0), egui::pos2(vp.right() - 352.0 - 16.0, vp.bottom() - 80.0));
        let (mut back, mut paint, mut fill, mut add, mut remove) = (false, false, false, None, None);
        let mut close = false;
        // Wired to the selected layer's graph fill, changes go straight onto it.
        self.live_layer &= matches!(self.placed_source(), Some(Source::Graph(_)));
        let live = self.live_layer;
        let layer_name = self.sets.get(self.active_set).and_then(|s| s.selected_layer()).map(|l| l.name.clone()).unwrap_or_default();
        let mut shader = false;
        let mut tidy = false;
        let (mut save_open, mut save_now, mut save_cancel) = (false, false, false);
        let mut connect = None;
        let mut unplug = None;
        egui::Area::new(egui::Id::unique("graph editor")).order(Order::Middle).fixed_pos(area.min).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(area.width() - 24.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Material graph").font(theme::semibold(15.0)));
                    ui.add_space(8.0);
                    // Every kind of node, by what it does, in one menu that has room to grow.
                    ui.menu_button(egui::RichText::new("Add node").font(theme::medium(13.0)), |ui| {
                        let palette = graph::Node::palette();
                        for group in ["Inputs", "Generators", "Adjust", "Combine", "Maths", "Surface"] {
                            ui.label(egui::RichText::new(group).color(pal().text_3).size(12.0));
                            for (k, n) in palette.iter().enumerate().filter(|(_, n)| n.group() == group) {
                                if ui.button(n.name()).clicked() {
                                    add = Some(k);
                                    ui.close();
                                }
                            }
                        }
                    });
                    if widgets::button(ui, "Tidy up", false, 26.0).on_hover_text("Lay the nodes out in columns, each after what feeds it, and bring them back into view").clicked() {
                        tidy = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::icon_button(ui, icons::X, false, 32.0, "Close, back to painting (Esc)").clicked();
                        back = widgets::button(ui, "Library", false, 26.0).on_hover_text("Back to the starter materials").clicked();
                    });
                });
                ui.add_space(6.0);
                let canvas_h = (area.height() - 120.0).max(240.0);
                let (canvas, background) = ui.allocate_exact_size(egui::vec2(ui.available_width(), canvas_h), Sense::drag());
                ui.painter().rect_filled(canvas, CornerRadius::same(10), pal().seg_bg);
                // Dragging the background moves the whole graph about, so a big one can be got round.
                let pan_id = egui::Id::NULL.with("graph pan");
                let mut pan = ui.data(|d| d.get_temp::<Vec2>(pan_id)).unwrap_or_default();
                if background.dragged() {
                    pan += background.drag_delta();
                }
                ui.data_mut(|d| d.insert_temp(pan_id, pan));
                let origin = canvas.min.to_vec2() + egui::vec2(10.0, 10.0) + pan;
                // The nodes live in a ui of their own over the canvas, so a graph bigger than it
                // doesn't make the panel bigger.
                let mut nodes_ui = ui.new_child(egui::UiBuilder::new().max_rect(canvas));
                nodes_ui.set_clip_rect(canvas.intersect(ui.clip_rect()));
                // Socket positions as laid out this frame: (node, slot, is_output) -> point.
                let mut sockets: Vec<((usize, usize, bool), Pos2, graph::Kind)> = Vec::new();
                let hover = ui.input(|i| i.pointer.hover_pos());
                for i in 0..self.graph.nodes.len() {
                    let at = Pos2::new(self.graph.nodes[i].at[0], self.graph.nodes[i].at[1]) + origin;
                    let w = 170.0;
                    let node = self.graph.nodes[i].node.clone();
                    let body = nodes_ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, egui::vec2(w, 400.0))), |ui| {
                        ui.set_width(w);
                        egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, if node == graph::Node::Output { pal().accent_soft_line } else { pal().panel_line })).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                            ui.set_width(w - 20.0);
                            let (head, head_resp) = ui.allocate_exact_size(egui::vec2(w - 20.0, 20.0), Sense::drag());
                            ui.painter().text(head.left_center(), Align2::LEFT_CENTER, node.name(), theme::medium(13.0), pal().text);
                            if node != graph::Node::Output {
                                let x = Rect::from_center_size(head.right_center() - egui::vec2(8.0, 0.0), Vec2::splat(16.0));
                                let xr = ui.interact(x, ui.scope_id().with(("graph_x", i)), Sense::click());
                                ui.painter().text(x.center(), Align2::CENTER_CENTER, icons::X, theme::icon_font(11.0), if xr.hovered() { pal().text } else { pal().text_3 });
                                if xr.on_hover_text("Remove this node").clicked() {
                                    remove = Some(i);
                                }
                            }
                            if head_resp.dragged() {
                                let d = head_resp.drag_delta();
                                self.graph.nodes[i].at[0] += d.x;
                                self.graph.nodes[i].at[1] += d.y;
                            }
                            for (k, (name, kind)) in node.inputs().iter().enumerate() {
                                let (row, _) = ui.allocate_exact_size(egui::vec2(w - 20.0, 18.0), Sense::hover());
                                ui.painter().text(row.left_center() + egui::vec2(6.0, 0.0), Align2::LEFT_CENTER, *name, egui::FontId::proportional(12.0), pal().text_2);
                                sockets.push(((i, k, false), row.left_center() - egui::vec2(10.0, 0.0), *kind));
                            }
                            for (k, (name, kind)) in node.outputs().iter().enumerate() {
                                let (row, _) = ui.allocate_exact_size(egui::vec2(w - 20.0, 18.0), Sense::hover());
                                ui.painter().text(row.right_center() - egui::vec2(6.0, 0.0), Align2::RIGHT_CENTER, *name, egui::FontId::proportional(12.0), pal().text_2);
                                sockets.push(((i, k, true), row.right_center() + egui::vec2(10.0, 0.0), *kind));
                            }
                            // Settings.
                            match &mut self.graph.nodes[i].node {
                                graph::Node::Colour(c) => {
                                    let mut col = Color32::from_rgb(c[0], c[1], c[2]);
                                    if widgets::colour_button(ui, &mut col) {
                                        *c = [col.r(), col.g(), col.b()];
                                    }
                                }
                                graph::Node::Value(v) => {
                                    ui.add(egui::Slider::new(v, 0.0..=1.0).show_value(true));
                                }
                                graph::Node::Noise { scale, detail, seed } => {
                                    ui.add(egui::Slider::new(scale, 1..=32).text("size"));
                                    ui.add(egui::Slider::new(detail, 1..=8).text("detail"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Levels { low, high, mid } => {
                                    ui.add(egui::Slider::new(low, 0.0..=1.0).text("low"));
                                    ui.add(egui::Slider::new(high, 0.0..=1.0).text("high"));
                                    ui.add(egui::Slider::new(mid, 0.2..=5.0).logarithmic(true).text("middle"));
                                }
                                graph::Node::Pattern(g) => {
                                    let mut kind = g.kind;
                                    egui::ComboBox::from_id_salt(("graph_pattern", i)).selected_text(kind.name()).width(w - 24.0).show_ui(ui, |ui| {
                                        for k in generators::Kind::ALL {
                                            ui.selectable_value(&mut kind, k, k.name());
                                        }
                                    });
                                    if kind != g.kind {
                                        *g = kind.starter();
                                    }
                                    let mut count = g.count as f32;
                                    ui.add(egui::Slider::new(&mut count, 1.0..=32.0).text("across"));
                                    g.count = count.round() as u32;
                                }
                                graph::Node::Material(m) => {
                                    egui::ComboBox::from_id_salt(("graph_material", i)).selected_text(m.name()).width(w - 24.0).show_ui(ui, |ui| {
                                        for k in materials::Material::ALL {
                                            ui.selectable_value(m, k, k.name());
                                        }
                                    });
                                }
                                graph::Node::Output => {
                                    if let Some((_, t)) = &self.graph_preview {
                                        ui.add(egui::Image::new((t.id(), Vec2::splat(96.0))).corner_radius(6));
                                    }
                                }
                                graph::Node::Mix | graph::Node::Invert => {}
                                graph::Node::Voronoi { scale, seed } => {
                                    ui.add(egui::Slider::new(scale, 1..=32).text("cells"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Blend(mode) => {
                                    egui::ComboBox::from_id_salt(("graph_blend", i)).selected_text(mode.name()).width(w - 24.0).show_ui(ui, |ui| {
                                        for k in graph::BlendMode::ALL {
                                            ui.selectable_value(mode, k, k.name());
                                        }
                                    });
                                }
                                graph::Node::Warp { amount } => {
                                    ui.add(egui::Slider::new(amount, 0.0..=1.0).text("amount"));
                                }
                                graph::Node::Blur { radius } => {
                                    ui.add(egui::Slider::new(radius, 0.0..=0.05).text("radius"));
                                }
                                graph::Node::Colourise { dark, light } => {
                                    ui.horizontal(|ui| {
                                        for c in [dark, light] {
                                            let mut col = Color32::from_rgb(c[0], c[1], c[2]);
                                            if widgets::colour_button(ui, &mut col) {
                                                *c = [col.r(), col.g(), col.b()];
                                            }
                                        }
                                    });
                                }
                                graph::Node::Streaks { scale, stretch, angle, seed } => {
                                    ui.add(egui::Slider::new(scale, 1..=32).text("size"));
                                    ui.add(egui::Slider::new(stretch, 1.0..=24.0).text("stretch"));
                                    ui.add(egui::Slider::new(angle, -90.0..=90.0).text("angle"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Scratches { count, length, seed } => {
                                    ui.add(egui::Slider::new(count, 5..=400).text("count"));
                                    ui.add(egui::Slider::new(length, 0.02..=0.5).text("length"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Emboss { strength } | graph::Node::NormalMap { strength } => {
                                    ui.add(egui::Slider::new(strength, 0.0..=4.0).text("strength"));
                                }
                                graph::Node::HeightBlend { contrast } => {
                                    ui.add(egui::Slider::new(contrast, 0.0..=0.5).text("softness"));
                                }
                                graph::Node::Weave { count, seed } => {
                                    ui.add(egui::Slider::new(count, 2..=64).text("threads"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Truchet { count, width, seed } => {
                                    ui.add(egui::Slider::new(count, 1..=32).text("across"));
                                    ui.add(egui::Slider::new(width, 0.02..=0.5).text("width"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Fibres { count, length, seed } => {
                                    ui.add(egui::Slider::new(count, 10..=400).text("count"));
                                    ui.add(egui::Slider::new(length, 0.05..=1.0).text("length"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::SlopeBlur { length } => {
                                    ui.add(egui::Slider::new(length, 0.0..=0.2).text("length"));
                                }
                                graph::Node::Edges { width } => {
                                    ui.add(egui::Slider::new(width, 0.001..=0.05).text("width"));
                                }
                                graph::Node::Scatter { count, size, jitter, seed } => {
                                    ui.add(egui::Slider::new(count, 1..=24).text("across"));
                                    ui.add(egui::Slider::new(size, 0.1..=1.0).text("size"));
                                    ui.add(egui::Slider::new(jitter, 0.0..=1.0).text("jitter"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Maths { op, b } => {
                                    egui::ComboBox::from_id_salt(("graph_maths", i)).selected_text(op.name()).width(w - 24.0).show_ui(ui, |ui| {
                                        for k in graph::MathOp::ALL {
                                            ui.selectable_value(op, k, k.name());
                                        }
                                    });
                                    ui.add(egui::DragValue::new(b).speed(0.01).prefix("B "));
                                }
                                graph::Node::Smoothstep { from, to } => {
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(from).speed(0.005).prefix("from "));
                                        ui.add(egui::DragValue::new(to).speed(0.005).prefix("to "));
                                    });
                                }
                                graph::Node::Sum { base, weights } => {
                                    ui.add(egui::DragValue::new(base).speed(0.005).prefix("start "));
                                    ui.horizontal_wrapped(|ui| {
                                        for (k, wt) in weights.iter_mut().enumerate() {
                                            ui.add(egui::DragValue::new(wt).speed(0.005).prefix(format!("{} x ", ["A", "B", "C", "D", "E", "F"][k])));
                                        }
                                    });
                                }
                                graph::Node::Lines { cells, wobble, seed, turn } => {
                                    ui.add(egui::Slider::new(cells, 1..=640).logarithmic(true).text("lines"));
                                    ui.add(egui::Slider::new(wobble, 0.0..=0.5).text("wobble"));
                                    ui.horizontal_wrapped(|ui| {
                                        for t in turn.iter_mut() {
                                            ui.add(egui::DragValue::new(t).speed(0.01));
                                        }
                                    });
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Cells { scale, seed } => {
                                    ui.add(egui::Slider::new(scale, 1..=256).logarithmic(true).text("cells"));
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Waves { ramp, across, down } => {
                                    ui.checkbox(ramp, "Ramps, not waves");
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(across).speed(0.1).prefix("across "));
                                        ui.add(egui::DragValue::new(down).speed(0.1).prefix("down "));
                                    });
                                }
                                graph::Node::Twill { count, over, under, flip, seed } => {
                                    ui.add(egui::Slider::new(count, 2..=256).logarithmic(true).text("threads"));
                                    ui.add(egui::Slider::new(over, 1..=4).text("over"));
                                    ui.add(egui::Slider::new(under, 1..=4).text("under"));
                                    ui.checkbox(flip, "Other way");
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                                graph::Node::Soften { radius } => {
                                    ui.add(egui::Slider::new(radius, 0.0..=0.05).text("reach"));
                                }
                                graph::Node::Weather { rules, age, wear, .. } => {
                                    ui.add(egui::Slider::new(age, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).text("age"));
                                    ui.add(egui::Slider::new(wear, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).text("wear"));
                                    egui::CollapsingHeader::new("Rules").id_salt(("graph_weather", i)).show(ui, |ui| {
                                        ui.add(egui::Slider::new(&mut rules.dull, 0.0..=0.5).text("dulls"));
                                        ui.add(egui::Slider::new(&mut rules.fade, 0.0..=1.0).text("fades"));
                                        ui.add(egui::Slider::new(&mut rules.reach, 0.0..=1.0).text("film reach"));
                                        ui.add(egui::Slider::new(&mut rules.patches, 1..=32).text("patches"));
                                        ui.add(egui::Slider::new(&mut rules.grime, 0.0..=1.0).text("grime"));
                                        ui.add(egui::Slider::new(&mut rules.polish, 0.0..=1.0).text("polish"));
                                        ui.add(egui::Slider::new(&mut rules.chips, 0..=40).text("chips"));
                                        ui.add(egui::Slider::new(&mut rules.flatten, 0.0..=1.0).text("flattens"));
                                        ui.checkbox(&mut rules.under_rusts, "What's under rusts");
                                    });
                                }
                                graph::Node::Finish { seed } => {
                                    if widgets::button(ui, "Shuffle", false, 22.0).clicked() {
                                        *seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                                    }
                                }
                            }
                        });
                    });
                    let _ = body;
                }
                // Sockets and wires.
                let p = ui.painter_at(canvas);
                let wire = |a: Pos2, b: Pos2, c: Color32| {
                    let dx = ((b.x - a.x).abs() * 0.5).max(40.0);
                    p.add(egui::epaint::CubicBezierShape::from_points_stroke([a, a + egui::vec2(dx, 0.0), b - egui::vec2(dx, 0.0), b], false, Color32::TRANSPARENT, Stroke::new(2.0, c)));
                };
                let pos_of = |key: (usize, usize, bool)| sockets.iter().find(|(k, ..)| *k == key).map(|(_, p, _)| *p);
                for l in &self.graph.links {
                    if let (Some(a), Some(b)) = (pos_of((l.from.0, l.from.1, true)), pos_of((l.to.0, l.to.1, false))) {
                        wire(a, b, pal().accent);
                    }
                }
                for (key, at, kind) in &sockets {
                    let fill = if *kind == graph::Kind::Colour { Color32::from_rgb(0xd8, 0x9a, 0x50) } else { Color32::from_rgb(0x9a, 0xa4, 0xb0) };
                    p.circle(*at, 5.0, fill, Stroke::new(1.5, pal().panel));
                    let r = ui.interact(Rect::from_center_size(*at, Vec2::splat(16.0)), ui.scope_id().with(("socket", key.0, key.1, key.2)), Sense::drag());
                    if r.drag_started() {
                        if key.2 {
                            self.graph_wire = Some((key.0, key.1));
                        } else if let Some(l) = self.graph.links.iter().find(|l| l.to == (key.0, key.1)).copied() {
                            // Dragging off an input picks its wire back up.
                            unplug = Some((key.0, key.1));
                            self.graph_wire = Some(l.from);
                        }
                    }
                }
                if let Some(from) = self.graph_wire {
                    if let (Some(a), Some(h)) = (pos_of((from.0, from.1, true)), hover) {
                        wire(a, h, pal().text_2);
                    }
                    if ui.input(|i| !i.pointer.primary_down()) {
                        if let Some(h) = hover
                            && let Some((key, ..)) = sockets.iter().find(|(k, at, _)| !k.2 && (*at - h).length() < 12.0)
                        {
                            connect = Some((from, (key.0, key.1)));
                        }
                        self.graph_wire = None;
                    }
                }
                // Below the canvas, whatever the nodes did to the layout.
                let row = Rect::from_min_size(egui::pos2(canvas.left(), canvas.bottom() + 8.0), egui::vec2(canvas.width(), 34.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
                    ui.horizontal(|ui| {
                        if live {
                            back |= widgets::button(ui, "Done", true, 32.0).clicked();
                            ui.label(egui::RichText::new(format!("Changes go on {layer_name}")).color(pal().text_2));
                        } else {
                            paint = widgets::button(ui, "Paint with it", false, 32.0).clicked();
                            fill = widgets::button(ui, "Fill a new layer", true, 32.0).on_hover_text(commands::get(Cmd::FillNewLayer).about).clicked();
                        }
                        if self.save_name.is_none() {
                            hint(ui, "Drag from an output to an input to wire them; drag a wire off an input to unplug it.");
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::button(ui, "Export as Godot shader…", false, 32.0).on_hover_text(commands::get(Cmd::ExportGraphShader).about).clicked() {
                                shader = true;
                            }
                            match &mut self.save_name {
                                None => {
                                    if widgets::button(ui, "Save to library…", false, 32.0).on_hover_text("Keep this material on the Materials shelf, in every project").clicked() {
                                        save_open = true;
                                    }
                                }
                                Some(name) => {
                                    if widgets::button(ui, "Cancel", false, 32.0).clicked() {
                                        save_cancel = true;
                                    }
                                    let ok = !name.trim().is_empty();
                                    if ui.add_enabled_ui(ok, |ui| widgets::button(ui, "Save", true, 32.0)).inner.clicked() {
                                        save_now = true;
                                    }
                                    let r = ui.add(egui::TextEdit::singleline(name).hint_text("Name it").desired_width(200.0).min_size(egui::vec2(0.0, 28.0)));
                                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && ok {
                                        save_now = true;
                                    }
                                    if self.focus_save_name {
                                        r.request_focus();
                                        self.focus_save_name = false;
                                    }
                                }
                            }
                        });
                    });
                });
                ui.allocate_space(egui::vec2(canvas.width(), 34.0));
            });
        });
        if tidy {
            self.graph.arrange();
            ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with("graph pan"), Vec2::ZERO));
        }
        if let Some(to) = unplug {
            self.graph.links.retain(|l| l.to != to);
        }
        if let Some((from, to)) = connect {
            self.graph.connect(from, to);
        }
        if let Some(k) = add {
            let n = graph::Node::palette().swap_remove(k);
            let count = self.graph.nodes.len() as f32;
            self.graph.nodes.push(graph::Placed { node: n, at: [40.0 + 24.0 * (count % 6.0), 340.0 + 10.0 * (count % 4.0)] });
        }
        if let Some(i) = remove {
            self.graph.remove(i);
        }
        if live && self.graph.output().is_some() && self.placed_source() != Some(Source::Graph(self.graph.clone())) {
            self.relay_from(Source::Graph(self.graph.clone()));
        }
        if back {
            self.graph_open = false;
            if live {
                self.live_layer = false;
                self.placing = false;
                self.workspace = Workspace::Paint;
            }
        }
        if close {
            self.leave_materials();
        }
        if shader {
            self.export_graph_shader();
        }
        if save_open {
            // Offer the name it was saved under, if this graph came off the shelf.
            let name = self.my_materials.iter().find(|m| m.graph == self.graph).map(|m| m.name.clone()).unwrap_or_default();
            self.save_name = Some(name);
            self.focus_save_name = true;
        }
        if save_cancel {
            self.save_name = None;
        }
        if save_now && let Some(name) = self.save_name.take() {
            let old = self.my_materials.iter().find(|m| m.name.trim() == name.trim()).cloned().unwrap_or_default();
            let saved = library::Saved { name: name.trim().to_owned(), graph: self.graph.clone(), tags: old.tags, folder: old.folder, maps: None, credit: None };
            let msg = match library::save(&saved) {
                Ok(()) => format!("Saved {} to your materials.", saved.name),
                Err(e) => format!("Couldn't save the material: {e:#}"),
            };
            self.my_materials = library::load();
            self.toast = Some((msg, self.now));
        }
        if paint || fill {
            self.choose_texture(Source::Graph(self.graph.clone()));
            if fill {
                self.fill_new_layer();
            } else {
                self.workspace = Workspace::Paint;
                self.tool = Tool::Brush;
            }
        }
    }

    /// The Materials workspace: the starter materials as big swatches, to paint with or fill
    /// a layer with, and the way to the pattern generator.
    fn material_library(&mut self, ctx: &egui::Context, vp: Rect) {
        let names: Vec<mesh::Material> = self.mesh.as_ref().map(|m| m.materials.clone()).unwrap_or_default();
        let (mut chosen, mut paint, mut fill, mut generator, mut photo) = (None, false, false, false, false);
        let (mut edit, mut forget, mut share) = (None, None, None);
        let mut close = false;
        // Tags or a folder to change: the material's name, the text, and whether it's the folder.
        let mut retag: Option<(String, String, bool)> = None;
        let mut smart: Option<Cmd> = None;
        let (mut saved_apply, mut saved_export, mut saved_delete, mut import_smart): (Option<usize>, Option<usize>, Option<usize>, bool) = (None, None, None, false);
        // The whole view, less the frame's margin on each side.
        let width = (vp.width() - 48.0).max(320.0);
        // How wide the panel came out last frame: a row of buttons can push it past `width`,
        // and the header lays out first, so the close button goes by this to sit at the edge.
        let wide_id = egui::Id::unique("material library width");
        let wide = ctx.data(|d| d.get_temp::<f32>(wide_id)).unwrap_or(width).max(width);
        egui::Area::new(egui::Id::unique("material library")).order(Order::Foreground).fixed_pos(vp.min).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(24)).corner_radius(0).stroke(egui::Stroke::NONE).shadow(egui::Shadow::NONE).show(ui, |ui| {
                ui.set_width(width);
                ui.set_min_height(vp.height() - 48.0);
                ui.allocate_ui_with_layout(egui::vec2(wide, 28.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(wide);
                    ui.label(egui::RichText::new("Materials").font(theme::semibold(15.0)));
                    // How big the balls are, drawn again at the new size as it moves.
                    ui.add_space(16.0);
                    widgets::track_slider(ui, &mut self.brush.shelf_ball, BALL_SIDE_RANGE, 90.0).on_hover_text("How big the material balls are, 32 to 128 px across");
                    ui.add_sized([40.0, 18.0], egui::Label::new(egui::RichText::new(format!("{:.0} px", self.brush.shelf_ball)).font(theme::mono(12.0))));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::icon_button(ui, icons::X, false, 28.0, "Close, back to painting (Esc)").clicked();
                        photo = widgets::button(ui, "Material from a photo…", false, 28.0).on_hover_text(commands::get(Cmd::PhotoMaterial).about).clicked();
                        let mut tab = 0;
                        if widgets::segmented(ui, &mut tab, &[(0, "Shelf"), (1, "Browse")], 28.0) && tab == 1 {
                            self.cc0.materials_open = true;
                        }
                    });
                });
                ui.label(egui::RichText::new("Each paints its colour, height, roughness and metal at once. Pick one to paint with it; right-click one to fill a new layer with it.").color(pal().text_2));
                ui.add_space(10.0);
                // Smart materials: a folder of these, masked from the model's shape.
                widgets::caps_label(ui, "Smart materials");
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    for (i, recipe) in crate::smart::ALL.iter().enumerate() {
                        let cmd = Cmd::Smart(i as u8);
                        let ok = self.unavailable(cmd).is_none();
                        let tip = format!("{}. Added as a folder of layers above the selected one, each masked from the model's shape", recipe.about);
                        let r = ui.add_enabled_ui(ok, |ui| widgets::button(ui, recipe.name, false, 30.0)).inner;
                        let r = if ok { r.on_hover_text(tip) } else { r.on_disabled_hover_text(self.tip(cmd)) };
                        if r.clicked() {
                            smart = Some(cmd);
                        }
                    }
                    // Your own, on the same shelf: click to lay one, right-click to share or delete it.
                    for (i, recipe) in self.saved_smart.iter().enumerate() {
                        let masks = recipe.kind == smart_recipe::Kind::Mask;
                        let has_layer = self.sets.get(self.active_set).is_some_and(|s| s.selected_layer().is_some());
                        let cmd = Cmd::Smart(0);
                        let why = if self.mesh.is_none() {
                            Some("Open a model first".to_owned())
                        } else if masks && !has_layer {
                            Some("Select a layer first: this is a mask for one".to_owned())
                        } else {
                            self.unavailable(cmd).filter(|_| !masks)
                        };
                        let label = if masks { format!("{} (mask)", recipe.name) } else { recipe.name.clone() };
                        let r = ui.add_enabled_ui(why.is_none(), |ui| widgets::button(ui, &label, false, 30.0)).inner;
                        let tip = if masks {
                            "Your smart mask. Click to make it the selected layer's mask; right-click to share or delete it".to_owned()
                        } else {
                            format!("Your smart material, {} layer{}. Added as a folder above the selected one; right-click to share or delete it", recipe.parts.len(), if recipe.parts.len() == 1 { "" } else { "s" })
                        };
                        let r = match &why {
                            None => r.on_hover_text(tip),
                            Some(w) => r.on_disabled_hover_text(w.clone()),
                        };
                        if r.clicked() {
                            saved_apply = Some(i);
                        }
                        r.context_menu(|ui| {
                            if ui.button("Share as a file…").clicked() {
                                saved_export = Some(i);
                                ui.close();
                            }
                            if ui.button("Delete").clicked() {
                                saved_delete = Some(i);
                                ui.close();
                            }
                        });
                    }
                    if widgets::button(ui, "Import…", false, 30.0).on_hover_text(commands::get(Cmd::ImportSmart).about).clicked() {
                        import_smart = true;
                    }
                });
                ui.add_space(10.0);
                // Find one: by name or tag, or narrowed to favourites or a tag.
                let tags: Vec<String> = {
                    let mut t: Vec<String> = materials::Material::ALL.iter().flat_map(|m| m.tags().iter().map(|s| s.to_string())).collect();
                    t.extend(self.my_materials.iter().flat_map(|m| m.tags.iter().cloned()));
                    t.extend(crate::catalogue::all().iter().flat_map(|m| m.tags.iter().cloned()));
                    t.sort();
                    t.dedup();
                    t
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    ui.add(egui::TextEdit::singleline(&mut self.shelf_search).hint_text("Search materials").desired_width(170.0).min_size(egui::vec2(0.0, 26.0)));
                    let mut all = self.shelf_filter.is_empty();
                    if widgets::chip(ui, "All", &mut all).clicked() {
                        self.shelf_filter.clear();
                    }
                    let mut fav = self.shelf_filter == "★";
                    if widgets::chip(ui, "★ Favourites", &mut fav).on_hover_text("Right-click a material to make it a favourite").clicked() {
                        self.shelf_filter = if fav { "★".into() } else { String::new() };
                    }
                    for t in &tags {
                        let mut on = self.shelf_filter == *t;
                        if widgets::chip(ui, t, &mut on).clicked() {
                            self.shelf_filter = if on { t.clone() } else { String::new() };
                        }
                    }
                });
                ui.add_space(8.0);
                // Every material as a tile, sorted into sections.
                struct Tile {
                    key: String,
                    name: String,
                    /// Borrowed for the library's, so a long library isn't copied every frame.
                    src: std::borrow::Cow<'static, Source>,
                    tags: Vec<String>,
                    mine: Option<library::Saved>,
                    starter: Option<materials::Material>,
                    /// One of the library that comes with Umber.
                    lib: Option<&'static library::Saved>,
                }
                let mut tiles: Vec<Tile> = materials::Material::ALL
                    .iter()
                    .map(|m| Tile {
                        key: format!("starter:{}", m.name()),
                        name: m.name().to_owned(),
                        src: std::borrow::Cow::Owned(Source::Material((*m).into())),
                        tags: m.tags().iter().map(|t| t.to_string()).collect(),
                        mine: None,
                        starter: Some(*m),
                        lib: None,
                    })
                    .collect();
                tiles.extend(crate::catalogue::all().iter().zip(library_sources()).map(|(m, src)| Tile {
                    key: format!("library:{}", m.name),
                    name: m.name.clone(),
                    src: std::borrow::Cow::Borrowed(src),
                    tags: m.tags.clone(),
                    mine: None,
                    starter: None,
                    lib: Some(m),
                }));
                tiles.extend(self.my_materials.iter().map(|m| Tile {
                    key: format!("mine:{}", m.name),
                    name: m.name.clone(),
                    src: std::borrow::Cow::Owned(m.maps_path().map_or_else(|| Source::Graph(m.graph.clone()), Source::File)),
                    tags: m.tags.clone(),
                    mine: Some(m.clone()),
                    starter: None,
                    lib: None,
                }));
                let query = self.shelf_search.trim().to_lowercase();
                let filter = self.shelf_filter.clone();
                let favourites = self.favourites.clone();
                let shown = |t: &Tile| {
                    // From the start of a word, so "rus" finds rust but not brushed steel, and
                    // forgiving a typo in a longer word.
                    let mut text: Vec<&str> = vec![t.name.as_str()];
                    text.extend(t.tags.iter().map(|g| g.as_str()));
                    let words_match = query.is_empty() || commands::loosely_matches(&query, &text);
                    let filter_match = filter.is_empty() || (filter == "★" && favourites.contains(&t.key)) || t.tags.contains(&filter);
                    words_match && filter_match
                };
                let narrowed = !query.is_empty() || !filter.is_empty();
                // Each section's heading, its tiles, and whether it folds (the library's do, so a
                // long library stays out of the way until it's wanted).
                let mut sections: Vec<(String, Vec<&Tile>)> = Vec::new();
                let mut folding: Vec<String> = Vec::new();
                if narrowed {
                    let found: Vec<&Tile> = tiles.iter().filter(|t| shown(t)).collect();
                    sections.push((if found.is_empty() { "Nothing matches".to_owned() } else { format!("Found {}", found.len()) }, found));
                } else {
                    // The last ones painted with, across projects, for going back to one without
                    // looking for it (two rows of them, cut to fit below).
                    let recent: Vec<&Tile> = self.tips.recent_materials().iter().filter_map(|k| tiles.iter().find(|t| t.key == *k)).collect();
                    if !recent.is_empty() {
                        sections.push(("Recent".into(), recent));
                    }
                    let favs: Vec<&Tile> = tiles.iter().filter(|t| favourites.contains(&t.key)).collect();
                    if !favs.is_empty() {
                        sections.push(("Favourites".into(), favs));
                    }
                    sections.push(("Starters".into(), tiles.iter().filter(|t| t.starter.is_some()).collect()));
                    for g in crate::catalogue::groups() {
                        sections.push((g.to_owned(), tiles.iter().filter(|t| t.lib.is_some_and(|m| m.folder == g)).collect()));
                        folding.push(g.to_owned());
                    }
                    let mut folders: Vec<String> = self.my_materials.iter().map(|m| m.folder.clone()).collect();
                    folders.sort();
                    folders.dedup();
                    for f in folders {
                        let here: Vec<&Tile> = tiles.iter().filter(|t| t.mine.as_ref().is_some_and(|m| m.folder == f)).collect();
                        sections.push((if f.is_empty() { "Yours".to_owned() } else { format!("Yours: {f}") }, here));
                    }
                }
                let (gap, ball) = (ball_gap(), BALL_SIDE * ball_scale());
                let cols = ((width + gap) / (ball + gap)).floor().max(3.0) as usize;
                let side = ((width - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                // Names don't fit under a small ball; the hover has it.
                let named = side >= 64.0;
                if let Some(recent) = sections.iter_mut().find(|s| s.0 == "Recent") {
                    recent.1.truncate(cols * 2);
                }
                let mut star = None;
                // Down to the foot of the view from wherever the tags end, less the row of
                // buttons under it, so the shelf never grows past it and gets pushed up over the
                // workspace switcher.
                let room = vp.bottom() - 24.0 - 56.0 - ui.cursor().top();
                egui::ScrollArea::vertical().max_height(room.max(160.0)).auto_shrink([false, true]).show(ui, |ui| {
                    for (heading, list) in &sections {
                        if folding.contains(heading) {
                            let open = self.shelf_open.contains(heading);
                            // One row to click: the chevron, the heading, how many are in it.
                            let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::click());
                            let hot = r.hovered();
                            let p = ui.painter();
                            let chevron = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
                            p.text(rect.left_center() + egui::vec2(6.0, 0.0), Align2::CENTER_CENTER, chevron, theme::icon_font(13.0), if hot { pal().text } else { pal().text_3 });
                            let name = p.text(rect.left_center() + egui::vec2(18.0, 0.0), Align2::LEFT_CENTER, heading, theme::medium(13.0), if hot { pal().text } else { pal().text_2 });
                            p.text(name.right_center() + egui::vec2(8.0, 1.0), Align2::LEFT_CENTER, list.len().to_string(), egui::FontId::proportional(12.0), pal().text_3);
                            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !self.shelf_open.remove(heading) {
                                self.shelf_open.insert(heading.clone());
                            }
                            if !open {
                                ui.add_space(6.0);
                                continue;
                            }
                        } else {
                            ui.label(egui::RichText::new(heading).font(theme::medium(13.0)).color(pal().text_2));
                        }
                        ui.add_space(4.0);
                        for row in list.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for t in row {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 3.0;
                                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                                        // Rendered on a sphere, lit as the model is; the flat
                                        // swatch until that's ready.
                                        if let Some(tex) = self.material_preview(&t.src) {
                                            ui.painter().rect_filled(rect, CornerRadius::same(10), pal().seg_bg);
                                            egui::Image::new((tex.id(), rect.size())).paint_at(ui, rect);
                                        } else if let Some(tex) = self.texture_thumb(&t.src) {
                                            egui::Image::new((tex.id(), rect.size())).corner_radius(10).paint_at(ui, rect);
                                        } else {
                                            // Still being drawn.
                                            ui.painter().rect_filled(rect, CornerRadius::same(10), pal().seg_bg);
                                        }
                                        let on = self.brush.texture.as_ref() == Some(&*t.src);
                                        if on {
                                            ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                                        } else if resp.hovered() {
                                            ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                                        }
                                        let fav = favourites.contains(&t.key);
                                        if fav {
                                            ui.painter().text(rect.right_top() + egui::vec2(-8.0, 8.0), Align2::RIGHT_TOP, "★", egui::FontId::proportional(15.0), pal().accent);
                                        }
                                        if named {
                                            ui.add(egui::Label::new(egui::RichText::new(&t.name).color(if on { pal().text } else { pal().text_2 }).size(12.0)).truncate());
                                        }
                                        let mut hover = if t.tags.is_empty() { t.name.clone() } else { format!("{}\n{}", t.name, t.tags.join(", ")) };
                                        if let Some(c) = t.mine.as_ref().and_then(|m| m.credit.as_ref()) {
                                            hover.push_str(&format!("\nby {c}"));
                                        }
                                        let resp = resp.on_hover_text(format!("{hover}\nClick to paint with it. Right-click (or hold) to fill a new layer, favourite, share and more"));
                                        // Picked, it's straight to painting with it: the shelf
                                        // covers the model, so staying here looked like nothing happened.
                                        if widgets::tapped(&resp) {
                                            chosen = Some(t.src.clone().into_owned());
                                            paint = true;
                                        }
                                        resp.context_menu(|ui| {
                                            if ui.button("Fill a new layer with it").clicked() {
                                                chosen = Some(t.src.clone().into_owned());
                                                fill = true;
                                                ui.close();
                                            }
                                            if ui.button(if fav { "Remove from favourites" } else { "Add to favourites" }).clicked() {
                                                star = Some(t.key.clone());
                                                ui.close();
                                            }
                                            if t.mine.as_ref().is_none_or(|m| m.maps.is_none()) && ui.button("Export to share…").clicked() {
                                                share = Some(match (&t.mine, t.starter) {
                                                    (Some(m), _) => m.clone(),
                                                    (None, None) if let Some(m) = t.lib => library::Saved { folder: String::new(), ..m.clone() },
                                                    (None, Some(m)) => library::Saved {
                                                        name: m.name().to_owned(),
                                                        graph: crate::starters::graph(m),
                                                        tags: t.tags.clone(),
                                                        ..Default::default()
                                                    },
                                                    _ => return,
                                                });
                                                ui.close();
                                            }
                                            if let Some(m) = t.starter {
                                                ui.separator();
                                                if ui.button("Edit in the graph").on_hover_text("Open how it's made; saving puts your own copy under Yours and leaves the starter as it is").clicked() {
                                                    edit = Some(crate::starters::graph(m));
                                                    ui.close();
                                                }
                                            }
                                            if let Some(m) = t.lib {
                                                ui.separator();
                                                if ui.button("Edit in the graph").on_hover_text("Open how it's made; saving puts your own copy under Yours and leaves this one as it is").clicked() {
                                                    edit = Some(m.graph.clone());
                                                    ui.close();
                                                }
                                            }
                                            if let Some(m) = &t.mine {
                                                ui.separator();
                                                if m.maps.is_none() && ui.button("Edit in the graph").clicked() {
                                                    edit = Some(m.graph.clone());
                                                    ui.close();
                                                }
                                                if ui.button("Tags…").clicked() {
                                                    retag = Some((m.name.clone(), m.tags.join(", "), false));
                                                    ui.close();
                                                }
                                                if ui.button("Move to a folder…").clicked() {
                                                    retag = Some((m.name.clone(), m.folder.clone(), true));
                                                    ui.close();
                                                }
                                                if ui.button("Remove from your materials").clicked() {
                                                    forget = Some(m.name.clone());
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                }
                            });
                            ui.add_space(6.0);
                        }
                        ui.add_space(4.0);
                    }
                });
                if let Some(key) = star {
                    if !self.favourites.remove(&key) {
                        self.favourites.insert(key);
                    }
                    if let Err(e) = library::set_favourites(&self.favourites) {
                        self.toast = Some((format!("Couldn't keep your favourites: {e:#}"), self.now));
                    }
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let picked = self.brush.texture.clone().filter(|s| matches!(s, Source::Material(_) | Source::Graph(_)) || self.my_materials.iter().any(|m| m.maps_path().map(Source::File).as_ref() == Some(s)));
                    ui.add_enabled_ui(picked.is_some(), |ui| {
                        paint |= widgets::button(ui, "Paint with it", false, 34.0).clicked();
                        fill |= widgets::button(ui, "Fill a new layer", true, 34.0).on_hover_text(commands::get(Cmd::FillNewLayer).about).clicked();
                    });
                    if let Some(p) = &picked {
                        let saved = match p {
                            Source::Graph(g) => self.my_materials.iter().find(|m| m.graph == *g).or_else(|| crate::catalogue::named(g)).map(|m| m.name.clone()),
                            Source::File(_) => self.my_materials.iter().find(|m| m.maps_path().map(Source::File).as_ref() == Some(p)).map(|m| m.name.clone()),
                            _ => None,
                        };
                        ui.label(egui::RichText::new(saved.unwrap_or_else(|| p.name(&names))).color(pal().text_3));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        generator = widgets::button(ui, "Pattern generator…", false, 34.0).on_hover_text(commands::get(Cmd::Generator).about).clicked();
                        if widgets::button(ui, "Build your own…", false, 34.0).on_hover_text("Wire noise, patterns and materials together in the material graph").clicked() {
                            self.graph_open = true;
                        }
                        if widgets::button(ui, "Material Maker…", false, 34.0).on_hover_text(commands::get(Cmd::MaterialMakerLibrary).about).clicked() {
                            self.mm_open = true;
                        }
                    });
                });
                ctx.data_mut(|d| d.insert_temp(wide_id, ui.min_rect().width()));
            });
        });
        if let Some(src) = chosen {
            self.pick_texture(src);
            self.colour_open = false;
        }
        if fill {
            self.fill_new_layer();
            // To see it filled: the shelf covers the model.
            self.workspace = Workspace::Paint;
        }
        if paint {
            self.workspace = Workspace::Paint;
            self.tool = Tool::Brush;
        }
        // Esc closes it too, unless it's for the search box or a menu.
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ctx.memory(|m| m.focused().is_none()) && !ctx.any_popup_open() && self.retagging.is_none() && !self.palette.open;
        if close || esc {
            self.workspace = Workspace::Paint;
        }
        if generator {
            self.workspace = Workspace::Paint;
            self.run(Cmd::Generator);
        }
        if photo {
            self.run(Cmd::PhotoMaterial);
        }
        if let Some(g) = edit {
            self.graph = g;
            self.graph_open = true;
        }
        if let Some(m) = share {
            self.export_material(m);
        }
        if retag.is_some() {
            self.retagging = retag;
        }
        if let Some(cmd) = smart {
            self.run(cmd);
            // To see the folder it adds: the shelf covers the model.
            self.workspace = Workspace::Paint;
        }
        if let Some(i) = saved_apply
            && let Some(r) = self.saved_smart.get(i).cloned()
        {
            self.apply_recipe(Rc::new(r));
            self.workspace = Workspace::Paint;
        }
        if let Some(i) = saved_export {
            self.export_smart(i);
        }
        if let Some(i) = saved_delete
            && let Some(r) = self.saved_smart.get(i)
        {
            smart_recipe::delete(&r.name);
            self.saved_smart = smart_recipe::load();
        }
        if import_smart {
            self.import_smart();
        }
        if let Some(name) = forget {
            if let Err(e) = library::remove(&name) {
                self.toast = Some((format!("Couldn't remove {name}: {e:#}"), self.now));
            }
            self.my_materials = library::load();
        }
    }

    /// The one tip that applies now and hasn't been seen, below the brush bar.
    fn tips(&mut self, ctx: &egui::Context, vp: Rect) {
        // A practice model's steps take the tip's place.
        if self.practice.is_some() {
            return;
        }
        let Some(mesh) = &self.mesh else { return };
        // The unwrap offer and modal surfaces come first.
        if self.unwrap_job.is_some() || ((!mesh.has_uvs || self.uv_trouble.is_some()) && !self.no_uv_offer_dismissed) || self.palette.open || self.shortcuts_open || self.pending.is_some() {
            return;
        }
        let on_fill = self.sets.get(self.active_set).and_then(|s| s.selected_layer()).is_some_and(|l| !l.is_paint());
        let tip = match self.workspace {
            Workspace::Paint if self.tips.wants(Tip::Start) => Tip::Start,
            Workspace::Paint if self.tool == Tool::Eraser && on_fill => Tip::EraseFill,
            Workspace::Paint if self.mask_mode => Tip::Mask,
            Workspace::Paint if self.tool == Tool::Select => Tip::Select,
            Workspace::Uv => Tip::Uv,
            Workspace::Export => Tip::Export,
            _ => return,
        };
        if !self.tips.wants(tip) {
            return;
        }
        let x = match self.workspace {
            // Centred in the space the panels leave: the UV and export panels are narrower.
            Workspace::Uv | Workspace::Export => (vp.left() + 92.0 + vp.right() - 336.0) * 0.5,
            _ => (vp.left() + 92.0 + vp.right() - 352.0) * 0.5,
        };
        let top = if self.workspace == Workspace::Paint { vp.top() + 120.0 } else { vp.top() + 16.0 };
        help::tip_card(ctx, egui::pos2(x, top), tip, &mut self.tips);
    }

    /// Open practice model `i` and start its steps.
    fn start_practice(&mut self, i: usize) {
        let Some(path) = practice::path(i) else { return };
        self.replace_work(Pending::Open(path));
        self.practice = Some(Progress::start(i));
    }

    /// The practice model's current step, over the view where tips show.
    fn practice_card(&mut self, ctx: &egui::Context, vp: Rect) {
        let Some(mut p) = self.practice else { return };
        if self.mesh.is_none() || self.opening.is_some() || self.palette.open || self.pending.is_some() || self.workspace != Workspace::Paint {
            return;
        }
        let model = &practice::MODELS[p.model];
        let total = model.steps.len();
        let mut run = None;
        let mut leave = false;
        let x = (vp.left() + 92.0 + vp.right() - 352.0) * 0.5;
        egui::Area::new(egui::Id::unique("practice card"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(egui::pos2(x, vp.top() + 120.0))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin { left: 16, right: 12, top: 12, bottom: 10 }).show(ui, |ui| {
                    ui.set_width(400.0);
                    ui.horizontal(|ui| {
                        let heading = if p.finished() { format!("{}: done", model.name) } else { format!("{}: step {} of {}", model.name, p.step + 1, total) };
                        ui.label(egui::RichText::new(heading).font(theme::medium(13.0)).color(pal().text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(egui::RichText::new(crate::icons::X).font(theme::icon_font(14.0))).frame(false)).on_hover_text("Leave the steps (the model stays)").clicked() {
                                leave = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let text = match p.current() {
                        Some(s) => s.text,
                        None => "Well done. Try another practice model from the start screen or the command palette, or keep painting this one.",
                    };
                    ui.label(egui::RichText::new(text).color(pal().text_2));
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new(model.credit).color(pal().text_3).size(11.0));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            match p.current() {
                                None => {
                                    if widgets::button(ui, "Finish", true, 30.0).clicked() {
                                        leave = true;
                                    }
                                }
                                Some(s) => {
                                    if let Some(cmd) = s.cmd {
                                        let label = commands::get(cmd).name.trim_end_matches('…');
                                        if widgets::button(ui, label, true, 30.0).on_hover_text(commands::get(cmd).about).clicked() {
                                            run = Some(cmd);
                                        }
                                    }
                                    let next = if s.done == practice::Done::Next { "Next" } else { "Skip" };
                                    if widgets::button(ui, next, s.cmd.is_none(), 30.0).clicked() {
                                        p.next();
                                    }
                                }
                            }
                            if p.step > 0 && widgets::button(ui, "Back", false, 30.0).clicked() {
                                p.back();
                            }
                        });
                    });
                });
            });
        self.practice = (!leave).then_some(p);
        if let Some(cmd) = run {
            self.run(cmd);
        }
    }

    /// While in mask mode: whose mask is being painted, how it shows, and a way out.
    fn mask_banner(&mut self, ctx: &egui::Context, vp: Rect) {
        if !self.mask_mode || self.workspace != Workspace::Paint {
            return;
        }
        let Some(name) = self.sets.get(self.active_set).and_then(|s| s.selected_layer()).map(|l| l.name.clone()) else { return };
        let mut done = false;
        egui::Area::new(egui::Id::unique("mask banner"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2((vp.left() + 92.0 + vp.right() - 352.0) * 0.5, vp.bottom() - 16.0 - 48.0 - 10.0))
            .show(ctx, |ui| {
                theme::panel_frame()
                    .fill(pal().accent_soft_bg)
                    .stroke(Stroke::new(1.0, pal().accent_soft_line))
                    .inner_margin(Margin { left: 14, right: 6, top: 5, bottom: 5 })
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label(egui::RichText::new(icons::MASK).font(theme::icon_font(16.0)).color(pal().accent));
                            ui.label(egui::RichText::new(format!("Mask of {name}")).font(theme::medium(13.0)).color(pal().accent_soft_text));
                            ui.add_space(4.0);
                            widgets::segmented(ui, &mut self.mask_alone, &[(false, "Over paint"), (true, "Mask alone")], 32.0);
                            let key = commands::key_label(Cmd::MaskMode).unwrap_or_default();
                            done = widgets::button(ui, &format!("Done  {key}"), false, 32.0).on_hover_text("Leave mask mode and paint the layer again").clicked();
                        });
                    });
            });
        if done {
            self.mask_mode = false;
        }
    }

    /// The tool wheel: every tool in a ring round where it was opened, and undo and redo in
    /// the middle. A tap picks one; a tap outside, Q or Esc closes it.
    fn radial_menu(&mut self, ctx: &egui::Context) {
        let Some(centre) = self.radial else { return };
        let radius = 92.0;
        let item = 26.0;
        // Opened near an edge, the wheel moves in so all of it is on the window.
        // The name of the tool under the pointer shows below the ring, so leave room for it.
        let half = radius + item + 8.0;
        let below = 26.0;
        let screen = ctx.content_rect();
        let room = Rect::from_min_max(screen.min + Vec2::splat(half), screen.max - Vec2::new(half, half + below));
        let centre = if room.is_positive() { room.clamp(centre) } else { screen.center() };
        let tools = Tool::ALL;
        let mut picked = None;
        let mut act = None;
        let resp = egui::Area::new(egui::Id::unique("radial")).order(Order::Foreground).fixed_pos(centre - Vec2::splat(half)).show(ctx, |ui| {
            let size = Vec2::new(half * 2.0, half * 2.0 + below);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let p = ui.painter_at(rect);
            p.circle_filled(centre, radius + item + 4.0, pal().panel.gamma_multiply(0.92));
            p.circle_stroke(centre, radius + item + 4.0, Stroke::new(1.0, pal().panel_line));
            let hover = ui.input(|i| i.pointer.hover_pos());
            let mut label = None;
            for (k, tool) in tools.iter().enumerate() {
                let a = k as f32 / tools.len() as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                let at = centre + Vec2::angled(a) * radius;
                let r = Rect::from_center_size(at, Vec2::splat(item * 2.0));
                let resp = ui.interact(r, ui.scope_id().with(("radial", k)), Sense::click());
                let on = self.tool == *tool;
                let hot = resp.hovered() || hover.is_some_and(|h| r.contains(h));
                let fill = if on { pal().accent } else if hot { pal().raised } else { pal().seg_bg };
                p.circle_filled(at, item, fill);
                p.text(at, Align2::CENTER_CENTER, tool.icon(), theme::icon_font(20.0), if on { pal().on_accent } else { pal().icon });
                if hot {
                    label = Some(tool.name());
                }
                if widgets::tapped(&resp) {
                    picked = Some(*tool);
                }
            }
            for (k, (icon, cmd)) in [(icons::UNDO, Cmd::Undo), (icons::REDO, Cmd::Redo)].into_iter().enumerate() {
                let at = centre + Vec2::new(if k == 0 { -22.0 } else { 22.0 }, 0.0);
                let r = Rect::from_center_size(at, Vec2::splat(36.0));
                let resp = ui.interact(r, ui.scope_id().with(("radial_mid", k)), Sense::click());
                p.circle_filled(at, 17.0, if resp.hovered() { pal().raised } else { pal().seg_bg });
                p.text(at, Align2::CENTER_CENTER, icon, theme::icon_font(16.0), pal().icon);
                if resp.hovered() {
                    label = Some(commands::get(cmd).name);
                }
                if widgets::tapped(&resp) {
                    act = Some(cmd);
                }
            }
            if let Some(l) = label {
                p.text(centre + Vec2::new(0.0, radius + item + 20.0), Align2::CENTER_CENTER, l, theme::medium(13.0), pal().text);
            }
        });
        if let Some(tool) = picked {
            self.run(Cmd::Tool(tool));
            self.radial = None;
        }
        if let Some(cmd) = act {
            self.run(cmd);
        }
        let outside = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten())
            .is_some_and(|p| (p - centre).length() > radius + item + 4.0);
        if outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.radial = None;
        }
        let _ = resp;
    }

    /// The pattern generator: pick a pattern, tune it, and paint or fill a layer with it.
    fn generator_panel(&mut self, ctx: &egui::Context, vp: Rect) {
        let Some(mut g) = self.generator.clone() else { return };
        if self.generator_preview.as_ref().is_none_or(|(p, _)| *p != g) {
            let px = generators::pixels(&g);
            let t = self.ctx.load_texture("pattern preview", brush_texture::thumbnail(&px.colour, 160), egui::TextureOptions::LINEAR);
            self.generator_preview = Some((g.clone(), t));
        }
        let (mut paint, mut fill, mut close) = (false, false, false);
        // Wired to the selected layer's pattern fill, changes go straight onto it.
        self.live_layer &= matches!(self.placed_source(), Some(Source::Generated(_)));
        let live = self.live_layer;
        let layer_name = self.sets.get(self.active_set).and_then(|s| s.selected_layer()).map(|l| l.name.clone()).unwrap_or_default();
        egui::Area::new(egui::Id::unique("generator")).order(Order::Foreground).fixed_pos(vp.min + egui::vec2(92.0, 180.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
                let w = 300.0;
                ui.set_width(w);
                ui.horizontal(|ui| {
                    widgets::caps_label(ui, "Pattern generator");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::icon_button(ui, icons::X, false, 28.0, "Close").clicked();
                        // Back to this kind's starter, keeping its layout.
                        let start = generators::Generator { seed: g.seed, ..g.kind.starter() };
                        if widgets::reset_all(ui, g != start, "this pattern") {
                            g = start;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for k in generators::Kind::ALL {
                        let mut on = g.kind == k;
                        if widgets::chip(ui, k.name(), &mut on).clicked() && g.kind != k {
                            g = k.starter();
                        }
                    }
                });
                ui.add_space(6.0);
                if let Some((_, t)) = &self.generator_preview {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Image::new((t.id(), Vec2::splat(160.0))).corner_radius(8));
                    });
                }
                ui.add_space(6.0);
                let s = g.kind.starter();
                let mut count = g.count as f32;
                row_slider(ui, "Across", &mut count, s.count as f32, 1.0..=32.0, w, |v| format!("{v:.0}"));
                g.count = count.round().max(1.0) as u32;
                let gap_label = match g.kind {
                    generators::Kind::Stripes | generators::Kind::Dots | generators::Kind::Chevron | generators::Kind::Waves => "Gap",
                    generators::Kind::Grating => "Bars",
                    generators::Kind::Perforated => "Holes",
                    _ => "Joints",
                };
                // Tread plate has no joints to size.
                if g.kind != generators::Kind::TreadPlate {
                    row_slider(ui, gap_label, &mut g.gap, s.gap, 0.0..=0.9, w, pct);
                }
                row_slider(ui, "Variation", &mut g.variation, s.variation, 0.0..=1.0, w, pct);
                row_slider(ui, "Raised", &mut g.bevel, s.bevel, 0.0..=1.0, w, pct);
                row_slider(ui, "Roughness", &mut g.rough, s.rough, 0.0..=1.0, w, |v| format!("{v:.2}"));
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Colours").color(pal().text_2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, "Shuffle", false, 26.0).on_hover_text("Lay the pieces out differently").clicked() {
                            g.seed = g.seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) >> 8;
                        }
                        let mut b = Color32::from_rgb(g.joint[0], g.joint[1], g.joint[2]);
                        if widgets::colour_button(ui, &mut b) {
                            g.joint = [b.r(), b.g(), b.b()];
                        }
                        let mut a = Color32::from_rgb(g.colour[0], g.colour[1], g.colour[2]);
                        if widgets::colour_button(ui, &mut a) {
                            g.colour = [a.r(), a.g(), a.b()];
                        }
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if live {
                        ui.label(egui::RichText::new(format!("Changes go on {layer_name}")).color(pal().text_2));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close |= widgets::button(ui, "Done", true, 32.0).clicked();
                        });
                    } else {
                        paint = widgets::button(ui, "Paint with it", false, 32.0).on_hover_text("Make it the brush's texture").clicked();
                        fill = widgets::button(ui, "Fill a new layer", true, 32.0).on_hover_text(commands::get(Cmd::FillNewLayer).about).clicked();
                    }
                });
            });
        });
        if live && self.placed_source() != Some(Source::Generated(g.clone())) {
            self.relay_from(Source::Generated(g.clone()));
        }
        if close {
            self.live_layer = false;
            self.placing = false;
        }
        self.generator = if close { None } else { Some(g.clone()) };
        if paint || fill {
            self.choose_texture(Source::Generated(g));
            if fill {
                self.fill_new_layer();
            }
        }
    }

    // ---------------------------------------------------------------- other programs

    /// Look after the file the model came from, and what other programs have sent.
    fn poll_bridge(&mut self, ctx: &egui::Context) {
        let watched = self.model_watch.as_ref().map(|w| w.path().to_owned());
        if watched != self.model_path {
            self.model_watch = self.model_path.as_deref().filter(|p| p.is_file()).map(|p| bridge::ModelWatch::new(ctx, p));
        }
        if let Some(watch) = &mut self.model_watch {
            watch.poll(ctx);
        }
        if let Some(bridge) = &mut self.bridge {
            self.sends.extend(bridge.poll());
        }
        // One at a time, and not while the last is still being read or a question is up.
        if !self.sends.is_empty() && self.opening.is_none() && self.remodeling.is_none() && self.pending.is_none() {
            let send = self.sends.remove(0);
            self.carry_out_send(ctx, send);
        }
    }

    /// A model sent from Blender or another program: update the open one with it, or open it.
    fn carry_out_send(&mut self, ctx: &egui::Context, send: bridge::Request) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        let same = self.model_path.as_deref().is_some_and(|p| p == send.file || std::fs::canonicalize(p).ok() == std::fs::canonicalize(&send.file).ok());
        let update = match send.mode {
            bridge::Mode::Open => false,
            bridge::Mode::Update => self.mesh.is_some(),
            bridge::Mode::Auto => same,
        };
        if !update {
            self.open_path(&send.file);
        } else if let Some(why) = self.unavailable(Cmd::UpdateModel) {
            self.toast = Some((why, self.now));
        } else {
            self.start_remodel(send.file);
        }
    }

    /// The quiet bar offered when the model's file has changed on disk.
    fn model_changed_banner(&mut self, ctx: &egui::Context, vp: Rect) {
        if !self.model_watch.as_ref().is_some_and(|w| w.changed()) || self.unavailable(Cmd::UpdateModel).is_some() || self.pending.is_some() || self.opening.is_some() {
            return;
        }
        let Some(path) = self.model_watch.as_ref().map(|w| w.path().to_owned()) else { return };
        let (mut update, mut dismiss) = (false, false);
        egui::Area::new(egui::Id::unique("model changed"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            // Just above the view bar, and above a message or the mask bar if one is there.
            .fixed_pos(egui::pos2((vp.left() + 92.0 + vp.right() - 352.0) * 0.5, vp.bottom() - 16.0 - 48.0 - 10.0 - if self.mask_mode { 52.0 } else { 0.0 } - if self.toast.is_some() { 52.0 } else { 0.0 }))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin { left: 14, right: 6, top: 5, bottom: 5 }).show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(egui::RichText::new(icons::BOX).font(theme::icon_font(16.0)).color(pal().text_3));
                        ui.label(egui::RichText::new("Model changed: Update?").font(theme::medium(13.0)).color(pal().text))
                            .on_hover_text(format!("{} was saved again. Update brings the new shape in and moves your paint with it; Ctrl+Z puts it back", path.display()));
                        ui.add_space(4.0);
                        update = widgets::button(ui, "Update", true, 30.0).on_hover_text("Update model…, with this file").clicked();
                        dismiss = widgets::icon_action(ui, icons::X, true, 28.0, "Not now").clicked();
                    });
                });
            });
        if update {
            self.start_remodel(path);
        } else if dismiss && let Some(w) = &mut self.model_watch {
            w.acknowledge();
        }
    }

    // ---------------------------------------------------------------- umber --export

    /// `umber --export`: once the project is open, written out, and reported.
    pub fn export_from_command_line(&mut self, what: crate::cli::Export) {
        // Nobody's there to send anything.
        self.bridge = None;
        self.cli_export = Some(CliExport { what, started: std::time::Instant::now(), writing: false });
    }

    fn finish_command_line(&mut self, outcome: Result<String, String>) -> ! {
        match outcome {
            Ok(msg) => {
                println!("{msg}");
                std::process::exit(0);
            }
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(1);
            }
        }
    }

    /// Step `umber --export` along: wait for the project and its bakes, start the export, wait for it.
    fn drive_command_line(&mut self, ctx: &egui::Context) {
        let Some(cli) = self.cli_export.as_ref() else { return };
        // A hidden window gets frames only while something asks for them.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        if cli.started.elapsed() > std::time::Duration::from_secs(30 * 60) {
            self.finish_command_line(Err("The export took more than half an hour, so it was stopped.".into()));
        }
        if cli.writing {
            if self.export_job.is_none()
                && self.maps_job.is_none()
                && let Some(outcome) = self.export_outcome.take()
            {
                self.finish_command_line(outcome);
            }
            return;
        }
        if self.opening.is_some() {
            return;
        }
        if self.mesh.is_none() {
            let why = self.toast.as_ref().map(|t| t.0.clone()).unwrap_or_else(|| format!("Couldn't open {}", cli.what.project.display()));
            self.finish_command_line(Err(why));
        }
        // The project's mesh bakes are made again on opening; the maps should include them.
        if self.bake_pending || self.baking.is_some() || self.high_loading.is_some() {
            return;
        }
        let what = &cli.what;
        let Some(project) = self.project_path.clone() else { return };
        let beside = project.parent().map(Path::to_owned).unwrap_or_default();
        if !self.mesh.as_ref().is_some_and(|m| m.has_uvs) {
            self.finish_command_line(Err("This model has no UVs, so its maps wouldn't line up. Unwrap it in Umber first.".into()));
        }
        self.export_outcome = None;
        match what.preset.clone() {
            None => {
                let dir = what.out.clone().or_else(|| self.export_dir.clone()).unwrap_or_else(|| beside.join("export"));
                self.export_dir = Some(dir.clone());
                self.start_export(dir);
            }
            Some(name) => {
                if let Some(custom) = self.custom_presets.iter().find(|p| p.name.eq_ignore_ascii_case(&name)) {
                    self.maps_custom = Some(custom.name.clone());
                } else if let Some(preset) = crate::cli::find_preset(&name) {
                    (self.maps_preset, self.maps_custom) = (preset, None);
                } else {
                    let mut known: Vec<String> = maps::Preset::ALL.iter().map(|p| p.name().to_owned()).collect();
                    known.extend(self.custom_presets.iter().map(|p| p.name.clone()));
                    self.finish_command_line(Err(format!("No maps preset called {name}. Try one of: {}.", known.join(", "))));
                }
                let dir = what.out.clone().or_else(|| self.maps_dir.clone()).unwrap_or_else(|| beside.join("maps"));
                self.export_maps_to(dir);
            }
        }
        if self.export_job.is_none() && self.maps_job.is_none() {
            let why = self.toast.as_ref().map(|t| t.0.clone()).unwrap_or_else(|| "The export didn't start.".into());
            self.finish_command_line(Err(why));
        }
        if let Some(cli) = &mut self.cli_export {
            cli.writing = true;
        }
    }

    fn toast(&mut self, ctx: &egui::Context, vp: Rect, now: f64) {
        let Some((msg, at)) = &self.toast else { return };
        let button = self.toast_button.filter(|b| b.2 == *at);
        // One with a button stays long enough to reach for it.
        if now - at > if button.is_some() { 9.0 } else { 6.0 } {
            self.toast = None;
            self.toast_button = None;
            return;
        }
        let mut pressed = None;
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        // One line when the room between the tool rail and the panels allows it.
        let room = (vp.right() - 352.0 - vp.left() - 92.0 - 32.0).max(240.0);
        egui::Area::new(egui::Id::unique("toast"))
            .order(Order::Tooltip)
            // Centred just above the view bar, so it never covers it on narrow windows.
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2((vp.left() + 92.0 + vp.right() - 352.0) * 0.5, vp.bottom() - 16.0 - 48.0 - 10.0 - if self.mask_mode { 52.0 } else { 0.0 }))
            .show(ctx, |ui| {
                theme::panel_frame().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_max_width(room);
                    match button {
                        Some((label, cmd, _)) => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.label(egui::RichText::new(icons::WARN).font(theme::icon_font(16.0)).color(pal().warn));
                                ui.add(egui::Label::new(egui::RichText::new(msg).color(pal().text)).wrap());
                                if widgets::button(ui, label, true, 30.0).clicked() {
                                    pressed = Some(cmd);
                                }
                            });
                        }
                        None => {
                            ui.label(egui::RichText::new(msg).color(pal().text));
                        }
                    }
                });
            });
        if let Some(cmd) = pressed {
            self.toast = None;
            self.toast_button = None;
            self.run(cmd);
        }
    }
}

impl eframe::App for UmberApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        pal().ground.to_normalized_gamma_f32()
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(bench) = &mut self.bench {
            raw.events.append(&mut bench.events);
        }
    }

    fn on_exit(&mut self) {
        // A change made just before closing, still inside its settling time.
        if let Ok(brush) = serde_json::to_value(&self.brush) {
            self.tips.set_brush(&brush, self.brush.curve);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
        if self.parent.is_none() {
            if let (Ok(w), Ok(d)) = (frame.window_handle(), frame.display_handle()) {
                self.parent = Some(Parent { window: w.as_raw(), display: d.as_raw() });
            }
        }
        self.pen.attach_window(&*frame);
        self.pen.pump();
        self.stats.begin_frame(frame.info().cpu_usage);
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.now = now;
        self.handle_close(&ctx);
        if self.pending.is_none() && !help::capturing_key(&ctx) {
            self.handle_shortcuts(&ctx);
        }
        self.poll_unwrap(&ctx);
        self.poll_solve(&ctx);
        self.poll_decal_import();
        self.poll_material_maker();
        self.poll_cc0();
        self.poll_export(&ctx);
        self.poll_maps(&ctx);
        self.poll_psd(&ctx);
        self.poll_saves(&ctx);
        self.poll_opening();
        self.poll_remodeling();
        self.poll_bridge(&ctx);
        self.drive_command_line(&ctx);
        self.poll_environment();
        self.sync_brush_tip();
        self.pen.feed_touches(&ctx);
        self.settle_mask_mode();
        self.settle_decal();
        self.poll_high_poly(&ctx);
        self.poll_weathering();
        self.previews_this_frame = 0;
        let stroke_short = std::mem::take(&mut self.brush_engine.short_of_memory);
        if GPU_TROUBLE.lock().unwrap_or_else(|p| p.into_inner()).take().is_some() || stroke_short {
            self.toast = Some((
                "Video memory is full, so that last change may not have gone through. Save your work, then a smaller texture size (or fewer layers) will give it room.".into(),
                now,
            ));
        }
        if let Some(mut bench) = self.bench.take() {
            if bench.tick(self, &ctx) {
                self.bench = Some(bench);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        // UMBER_PREVIEW_SHEET=out.png: every starter material as a ball, in one picture, then
        // close. For looking materials over at a useful size.
        if let Ok(out) = std::env::var("UMBER_PREVIEW_SHEET") {
            self.preview_sheet(&out);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // UMBER_LIBRARY_BALLS=dir: each library material's shelf ball as dir/<group>/<name>.png
        // (just the groups in UMBER_LIBRARY_ONLY, comma separated, if given), then close.
        // UMBER_BAKE_SHELF=1: draw every shelf ball into the disk cache, then close (for
        // scripts/install.sh, so the first start has them all).
        if std::env::var_os("UMBER_BAKE_SHELF").is_some() {
            static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let started = *STARTED.get_or_init(std::time::Instant::now);
            if self.bake_shelf(true) {
                log::info!("drew the shelf in {:.1} s", started.elapsed().as_secs_f32());
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if let Ok(dir) = std::env::var("UMBER_LIBRARY_BALLS") {
            self.library_balls(std::path::Path::new(&dir));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.bake_pending && self.high_loading.is_none() && self.mesh.as_ref().is_some_and(|m| m.has_uvs) && self.renderer.mesh_draw(0).is_some() {
            self.bake_pending = false;
            self.bake_maps();
        }
        self.poll_baking();
        self.step_smart_refresh();
        set_ball_side(self.brush.shelf_ball);
        self.bake_shelf(false);
        self.step_smart();
        self.take_out_trash();
        self.poll_uv_trouble();
        self.poll_resize();
        if self.tool == Tool::Decal {
            self.sync_decal_picture();
        }

        egui::Panel::top("top_bar")
            .exact_size(52.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(pal().topbar).inner_margin(Margin::symmetric(16, 0)))
            .show(ui, |ui| self.top_bar(ui));

        let vp = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal().viewport))
            .show(ui, |ui| self.viewport(ui))
            .inner;

        let panels = !self.tips.panels_hidden();
        // Under the rail's colour popover, which opens over it.
        if self.workspace == Workspace::Paint && panels && self.mesh.is_some() {
            self.colour_strip(&ctx, vp);
        }
        // The material library is a screen of its own, over the whole view: nothing of the
        // painting screen shows round it.
        let library = self.library_showing();
        if !library {
            self.tool_rail(&ctx, vp);
        }
        if self.workspace == Workspace::Paint && panels {
            self.brush_bar(&ctx, vp);
        }
        if self.workspace == Workspace::Uv {
            self.uv_panel(&ctx, vp);
        } else if self.workspace == Workspace::Export {
            self.export_panel(&ctx, vp);
        } else if panels && !library {
            self.layers_panel(&ctx, vp);
        }
        self.radial_menu(&ctx);
        if !library {
            self.view_bar(&ctx, vp);
        }
        self.mask_banner(&ctx, vp);
        if self.workspace == Workspace::Paint {
            self.generator_panel(&ctx, vp);
        }
        self.photo_panel(&ctx, vp);
        if self.mesh.is_none() {
            self.welcome(&ctx, vp);
        } else {
            self.workspace_placard(&ctx, vp);
            self.unwrap_card(&ctx, vp);
            self.model_changed_banner(&ctx, vp);
        }
        if self.cc0.hdri_open
            && let Some(action) = self.cc0.show_hdris(&ctx, vp)
        {
            self.cc0_action(action);
        }
        self.stats.show(&ctx, vp);
        self.tips(&ctx, vp);
        self.practice_card(&ctx, vp);
        // Not over the shortcut sheet, where it would cover the bottom rows.
        if !self.shortcuts_open {
            self.toast(&ctx, vp, now);
        }
        let chosen = {
            let (mut palette, mut sheet) = (std::mem::take(&mut self.palette), self.shortcuts_open);
            let state = |cmd| help::CmdState { reason: self.unavailable(cmd), on: self.cmd_on(cmd) };
            let from_palette = palette.show(&ctx, &state);
            let (from_sheet, rebound) = help::shortcut_sheet(&ctx, &mut sheet);
            if rebound {
                self.tips.set_bindings(commands::saved_bindings());
            }
            (self.palette, self.shortcuts_open) = (palette, sheet);
            from_palette.or(from_sheet)
        };
        if let Some(cmd) = chosen {
            if self.unavailable(cmd).is_none() {
                self.run(cmd);
            }
        }
        self.render_out_ui(&ctx);
        self.save_changes_modal(&ctx);
        if let Some(kind) = self.pending_smart_save.take() {
            self.begin_save_smart(kind);
        }
        self.smart_save_modal(&ctx);
        self.offered_material_modal(&ctx);
        self.shader_live_modal(&ctx);
        self.poll_shader_job();
        self.offered_ptex_modal(&ctx);
        self.retag_modal(&ctx);

        // Anything the panels changed becomes one undo step once the pointer lets go.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.record_stack_changes();
        }
        self.history.settle(&self.rs.device, &self.rs.queue);
        self.autosave(&ctx);
        self.remember_brush(&ctx);
        self.update_title(&ctx);
        if self.stats.open {
            self.stats.memory = self.memory();
        }
        self.stats.end_frame(&self.rs.device, &self.rs.queue);
    }
}

// ---------------------------------------------------------------- helpers

/// Set when the GPU ran out of memory, for the next frame to say so.
static GPU_TROUBLE: std::sync::Mutex<Option<()>> = std::sync::Mutex::new(None);

/// Umber's window, handed to file pickers so the desktop keeps them above it.
#[derive(Clone, Copy)]
struct Parent {
    window: raw_window_handle::RawWindowHandle,
    display: raw_window_handle::RawDisplayHandle,
}

impl raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // Safety: the window lives as long as the app, which owns this.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.window) })
    }
}

impl raw_window_handle::HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        // Safety: as above.
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.display) })
    }
}

impl UmberApp {
    /// A file dialog that opens over Umber's window.
    fn dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new();
        match &self.parent {
            Some(p) => dialog.set_parent(p),
            None => dialog,
        }
    }
}

/// Take a save job off its slot once it has finished.
fn finished(slot: &mut Option<SaveJob>, ctx: &egui::Context) -> Option<(SaveJob, anyhow::Result<()>)> {
    let job = slot.as_ref()?;
    if job.staging.is_some() || job.copying.is_some() {
        ctx.request_repaint();
        return None;
    }
    let outcome = match job.result.try_recv() {
        Ok(outcome) => outcome,
        Err(mpsc::TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return None;
        }
        Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("the save stopped unexpectedly")),
    };
    slot.take().map(|job| (job, outcome))
}

/// A compact slider for a bar: label, track, value, with `about` and the way back to its
/// default in the tooltip. Too tight for the reset arrow, so a double-click goes back instead.
#[allow(clippy::too_many_arguments)]
fn slider_with_value(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    default: f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
    fmt: impl Fn(f32) -> String,
    about: &str,
) -> egui::Response {
    let back = format!("Double-click the slider for {}", fmt(default));
    let tip = if about.is_empty() { back } else { format!("{about}\n\n{back}") };
    ui.scope(|ui| {
        widgets::caps_label(ui, label);
        let mut r = widgets::track_slider(ui, value, range, width);
        take_default(&mut r, false, value, default);
        let text = egui::RichText::new(fmt(*value)).font(theme::mono(12.0));
        ui.add_sized([44.0, 20.0], egui::Label::new(text));
    })
    .response
    .on_hover_text(tip)
}

/// A mask following the paint under the layer: what it reads, where it shows, and how. Taking
/// it off sets the amount below 0.
/// A smart mask's sliders: the ones that matter always, the rest under More. Whether any moved,
/// and whether it was asked to stop being live (keep the mask as it is, as paint).
fn smart_mask_settings(ui: &mut egui::Ui, r: &mut smart_mask::MaskRecipe, w: f32) -> (bool, bool, bool) {
    let d = smart_mask::MaskRecipe::new(r.from);
    let mut changed = false;
    let mut bake_in = false;
    let mut save = false;
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Smart mask").color(pal().text_2))
            .on_hover_text("Made from the model's shape and worked out again as you change these, or when the model is baked again. What you paint on the mask stays on top");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if widgets::button(ui, "Keep as paint", false, 26.0).on_hover_text("Stop it being live: the mask stays as it is now, to paint on like any other").clicked() {
                bake_in = true;
            }
            let was = r.from;
            egui::ComboBox::from_id_salt("smart_from").selected_text(r.from.name()).width(100.0).show_ui(ui, |ui| {
                for f in bake::MaskFrom::ALL {
                    ui.selectable_value(&mut r.from, f, f.name()).on_hover_text(f.about());
                }
            });
            changed |= r.from != was;
        });
    });
    let pct = |v: f32| format!("{:+.0}%", v * 100.0);
    changed |= row_slider(ui, "Amount", &mut r.amount, d.amount, -1.0..=1.0, w, pct).on_hover_text("How much of the layer shows: up for more, down for less").changed();
    changed |= row_slider(ui, "Contrast", &mut r.contrast, d.contrast, 0.25..=6.0, w, |v| format!("{v:.1}")).on_hover_text("How hard the edge between shown and hidden is").changed();
    changed |= row_slider(ui, "Spread", &mut r.spread, d.spread, 0.0..=64.0, w, |v| format!("{v:.0} px")).on_hover_text("Grow the mask outwards and soften it").changed();
    changed |= row_slider(ui, "Breakup", &mut r.breakup, d.breakup, 0.0..=1.0, w, |v| format!("{:.0}%", v * 100.0)).on_hover_text("Noise that roughens the edge, so wear isn't a clean line").changed();
    let more = ui.collapsing("More", |ui| {
        if r.breakup > 0.0 {
            changed |= row_slider(ui, "Grain size", &mut r.breakup_scale, d.breakup_scale, 2.0..=64.0, w, |v| format!("{v:.0}")).on_hover_text("Blobs of the noise across the texture: lower is bigger").changed();
            ui.horizontal(|ui| {
                if widgets::button(ui, "New noise", false, 26.0).on_hover_text("Roughen it a different way").clicked() {
                    r.seed = r.seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    changed = true;
                }
            });
        }
        changed |= row_slider(ui, "Black", &mut r.levels[0], 0.0, 0.0..=0.95, w, |v| format!("{:.0}%", v * 100.0)).on_hover_text("Levels: everything darker than this is hidden").changed();
        changed |= row_slider(ui, "White", &mut r.levels[1], 1.0, 0.05..=1.0, w, |v| format!("{:.0}%", v * 100.0)).on_hover_text("Levels: everything lighter than this is fully shown").changed();
        changed |= row_slider(ui, "Midtones", &mut r.levels[2], 1.0, 0.3..=3.0, w, |v| format!("{v:.2}")).on_hover_text("Levels: above 1 lifts the greys").changed();
        changed |= row_slider(ui, "Blur", &mut r.blur, d.blur, 0.0..=32.0, w, |v| format!("{v:.0} px")).on_hover_text("Soften the finished mask").changed();
        ui.horizontal(|ui| {
            if widgets::button(ui, "Save as Smart Mask…", false, 26.0).on_hover_text(commands::get(Cmd::SaveSmartMask).about).clicked() {
                save = true;
            }
        });
    });
    let _ = more;
    ui.add_space(4.0);
    (changed, bake_in, save)
}

fn follows_settings(ui: &mut egui::Ui, fo: &mut texset::Follows, has_mask: bool, w: f32) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Follows").color(pal().text_2))
            .on_hover_text("The mask follows what's painted under the layer, live: paint a dent and the wear goes round it");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if widgets::icon_action(ui, icons::TRASH, true, 28.0, "Stop following the paint under it").clicked() {
                fo.amount = -1.0;
            }
            let read = fo.read;
            egui::ComboBox::from_id_salt("follow_shape").selected_text(fo.shape.name(read)).width(84.0).show_ui(ui, |ui| {
                for s in texset::FollowShape::ALL {
                    ui.selectable_value(&mut fo.shape, s, s.name(read)).on_hover_text(s.about(read));
                }
            });
            egui::ComboBox::from_id_salt("follow_read").selected_text(fo.read.name()).width(92.0).show_ui(ui, |ui| {
                for r in texset::FollowRead::ALL {
                    ui.selectable_value(&mut fo.read, r, r.name());
                }
            });
        });
    });
    let d = texset::Follows::default();
    if matches!(fo.shape, texset::FollowShape::Edges | texset::FollowShape::Hollows) {
        row_slider(ui, "Width", &mut fo.width, d.width, 1.0..=48.0, w, |v| format!("{v:.0} px")).on_hover_text("How far round it looks for rims and hollows");
    }
    row_slider(ui, "Amount", &mut fo.amount, d.amount, 0.0..=1.0, w, |v| format!("{:.0}%", v * 100.0)).on_hover_text("How much of it shows");
    row_slider(ui, "Softness", &mut fo.softness, d.softness, 0.0..=1.0, w, |v| format!("{:.0}%", v * 100.0)).on_hover_text("How gently it fades in");
    if has_mask {
        ui.horizontal(|ui| {
            widgets::chip(ui, "Only inside the mask", &mut fo.within)
                .on_hover_text("Show it only where the layer's own mask does too. Otherwise it shows where either does");
        });
    }
    ui.add_space(4.0);
}

fn labelled_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    default: f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
    fmt: impl Fn(f32) -> String,
) -> egui::Response {
    let moved = slider_moved(*value, default, &range);
    let tip = back_to(&fmt(default));
    let reset = ui
        .horizontal(|ui| {
            ui.label(egui::RichText::new(label).color(pal().text_2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let reset = widgets::reset_dot(ui, moved, &tip);
                ui.label(egui::RichText::new(fmt(*value)).font(theme::mono(12.0)));
                reset
            })
            .inner
        })
        .inner;
    let mut r = widgets::track_slider(ui, value, range, width);
    take_default(&mut r, reset, value, default);
    ui.add_space(4.0);
    r
}

/// A filter layer's own settings, under its mask.
fn filter_settings(ui: &mut egui::Ui, f: &mut texset::Filter, w: f32) {
    use texset::FilterKind as K;
    ui.add_space(2.0);
    if f.kind != K::HueSaturation {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            widgets::chip(ui, "Colour", &mut f.channels.colour).on_hover_text("The filter changes base colour");
            widgets::chip(ui, "Rough", &mut f.channels.rough).on_hover_text("The filter changes roughness");
            widgets::chip(ui, "Metal", &mut f.channels.metal).on_hover_text("The filter changes metalness");
            widgets::chip(ui, "Height", &mut f.channels.height).on_hover_text("The filter changes height (bumps)");
        });
        ui.add_space(6.0);
    }
    let texels = "In texels of a 2048 texture: it scales with the set, so it looks the same at any size";
    match f.kind {
        K::Blur => {
            labelled_slider(ui, "Radius", &mut f.radius, 8.0, 0.5..=64.0, w, |v| format!("{v:.1}")).on_hover_text(texels);
        }
        K::Sharpen => {
            labelled_slider(ui, "Radius", &mut f.radius, 2.0, 0.5..=16.0, w, |v| format!("{v:.1}")).on_hover_text(format!("How wide the detail it sharpens. {texels}"));
            labelled_slider(ui, "Amount", &mut f.amount, 1.0, 0.0..=4.0, w, pct);
        }
        K::Levels => {
            let [shadows, highlights, midtones] = &mut f.levels;
            row_slider(ui, "Shadows", shadows, 0.0, 0.0..=0.95, w, pct).on_hover_text("This and darker becomes black (or smooth, bare, low)");
            // On a doubling scale, so 1 sits in the middle.
            let mut t = midtones.max(0.25).log2() * 0.5;
            if row_slider(ui, "Midtones", &mut t, 0.0, -1.0..=1.0, w, |t| format!("{:.2}", 4f32.powf(t)))
                .on_hover_text("Lift (above 1) or deepen (below 1) the values between")
                .changed()
            {
                *midtones = 4f32.powf(t);
            }
            row_slider(ui, "Highlights", highlights, 1.0, 0.05..=1.0, w, pct).on_hover_text("This and lighter becomes white (or rough, metal, high)");
        }
        K::HueSaturation => {
            let [hue, saturation, brightness] = &mut f.hsv;
            row_slider(ui, "Hue", hue, 0.0, -0.5..=0.5, w, |v| format!("{:+.0}°", v * 360.0));
            row_slider(ui, "Saturation", saturation, 1.0, 0.0..=2.0, w, pct);
            row_slider(ui, "Brightness", brightness, 0.0, -0.5..=0.5, w, |v| format!("{:+.0}%", v * 100.0));
        }
        K::Warp => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let mut noise = !f.by_height;
                if widgets::chip(ui, "By noise", &mut noise).on_hover_text("Push it about in smooth random blobs").clicked() {
                    f.by_height = false;
                }
                let mut height = f.by_height;
                if widgets::chip(ui, "Along height", &mut height).on_hover_text("Push it downhill off the painted bumps, so it follows dents and ridges").clicked() {
                    f.by_height = true;
                }
                if !f.by_height {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, "New noise", false, 26.0).on_hover_text("Another noise of the same size").clicked() {
                            f.seed = f.seed.wrapping_add(1);
                        }
                    });
                }
            });
            ui.add_space(6.0);
            labelled_slider(ui, "Amount", &mut f.amount, 16.0, 0.0..=128.0, w, |v| format!("{v:.0}")).on_hover_text(format!("How far it pushes. {texels}"));
            if !f.by_height {
                labelled_slider(ui, "Size", &mut f.scale, 8.0, 1.0..=64.0, w, |v| format!("{v:.0}")).on_hover_text("How many blobs across the texture: more makes a finer wobble");
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let mut paint = !f.masks_too;
                if widgets::chip(ui, "Paint only", &mut paint).on_hover_text("Each layer's paint moves and its mask stays, so worn edges and grime stay where they are").clicked() {
                    f.masks_too = false;
                }
                let mut all = f.masks_too;
                if widgets::chip(ui, "Masks too", &mut all).on_hover_text("Everything under it moves, masks and all").clicked() {
                    f.masks_too = true;
                }
            });
        }
    }
}

/// A slider on one row: label, track, value. For popovers with several.
pub(crate) fn row_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    default: f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
    fmt: impl Fn(f32) -> String,
) -> egui::Response {
    let moved = slider_moved(*value, default, &range);
    let tip = back_to(&fmt(default));
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(88.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(88.0);
            ui.label(egui::RichText::new(label).color(pal().text_2));
        });
        let mut r = widgets::track_slider(ui, value, range, width - 88.0 - 56.0 - 24.0 - 3.0 * ui.spacing().item_spacing.x);
        ui.add_sized([56.0, 20.0], egui::Label::new(egui::RichText::new(fmt(*value)).font(theme::mono(12.0))).halign(Align::RIGHT));
        let reset = widgets::reset_dot(ui, moved, &tip);
        take_default(&mut r, reset, value, default);
        r
    })
    .inner
}

/// Whether a slider's value is far enough off its default to offer the way back.
fn slider_moved(value: f32, default: f32, range: &std::ops::RangeInclusive<f32>) -> bool {
    (value - default).abs() > (range.end() - range.start()).abs() * 1e-3
}

fn back_to(default: &str) -> String {
    format!("Back to {default} (or double-click the slider)")
}

/// The reset arrow was tapped, or the track double-clicked: the value goes back to its default.
fn take_default(r: &mut egui::Response, reset: bool, value: &mut f32, default: f32) {
    if (reset || r.double_clicked()) && *value != default {
        *value = default;
        r.mark_changed();
    }
}

/// A quiet line of help text in a bar.
/// A button showing the current choice that opens a list of all of them, each with what it does
/// in its hover; for a choice with too many options to sit in the bar side by side. Whether
/// the choice changed.
fn choice_menu<T: PartialEq + Copy>(ui: &mut egui::Ui, caption: &str, value: &mut T, options: &[(T, &str, &str)]) -> bool {
    let now = options.iter().find(|o| o.0 == *value).map_or("", |o| o.1);
    let label = if caption.is_empty() { format!("{now} \u{25be}") } else { format!("{caption}: {now} \u{25be}") };
    let mut lit = true;
    let r = widgets::chip(ui, &label, &mut lit);
    let mut changed = false;
    egui::Popup::menu(&r).show(|ui| {
        ui.set_min_width(220.0);
        for (v, name, about) in options {
            if ui.selectable_label(*value == *v, *name).on_hover_text(*about).clicked() {
                *value = *v;
                changed = true;
                ui.close();
            }
        }
    });
    changed
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(pal().text_3).size(12.0));
}

/// A path with the home folder shown as ~.
fn home_relative(path: &Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if path.starts_with(&home) && path != home => {
            format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display())
        }
        _ => path.display().to_string(),
    }
}

/// "Just now", "2 min ago", for the line under a button that has done its thing.
fn ago(seconds: f64) -> String {
    match seconds {
        s if s < 60.0 => "Just now.".to_owned(),
        s if s < 3600.0 => format!("{} min ago.", (s / 60.0) as u32),
        s => format!("{} h ago.", (s / 3600.0) as u32),
    }
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
fn when(seconds: f64) -> String {
    match seconds {
        s if s < 60.0 => "just now".to_owned(),
        s if s < 3600.0 => format!("{} min ago", (s / 60.0) as u32),
        s if s < 86400.0 => format!("{} h ago", (s / 3600.0) as u32),
        s if s < 172800.0 => "yesterday".to_owned(),
        s => format!("{} days ago", (s / 86400.0) as u32),
    }
}

/// What the next tap on the model does to the part it lands on.
#[derive(Clone, Copy)]
struct PartPick {
    isolate: bool,
}

/// What a click on a row of the Parts list was on.
enum PartClick {
    Eye,
    Solo,
}

/// One row of the Parts list: the eye, the name (dimmed while hidden), a Solo. Tall enough for a pen.
fn parts_row(ui: &mut egui::Ui, indent: usize, name: &str, hidden: bool, solo: bool) -> Option<PartClick> {
    let mut click = None;
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.add_space(indent as f32 * 14.0);
        let (icon, tip) = if hidden { (icons::EYE_OFF, "Show it") } else { (icons::EYE, "Hide it") };
        if widgets::icon_action(ui, icon, true, 28.0, tip).clicked() {
            click = Some(PartClick::Eye);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut on = solo;
            if widgets::chip(ui, "Solo", &mut on).on_hover_text("Show only this; again to bring the rest back").clicked() {
                click = Some(PartClick::Solo);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let colour = if hidden { pal().text_3 } else { pal().text };
                ui.add(egui::Label::new(egui::RichText::new(name).color(colour)).truncate());
            });
        });
    });
    click
}

/// The triangles that show with these hidden (`None` when nothing is), and the index ranges
/// the viewport draws.
fn visibility_views(v: &parts::Visibility, mesh: &Mesh) -> (Option<Arc<Vec<bool>>>, Option<Vec<(std::ops::Range<u32>, usize)>>) {
    if v.is_clear() {
        return (None, None);
    }
    (Some(Arc::new(v.shown(mesh))), Some(v.drawn(mesh)))
}

/// A preset of your own being made or changed in the Export panel.
struct PresetEditor {
    /// Its name when it was opened, to replace that file if it's renamed; `None` for a new one.
    was: Option<String>,
    preset: maps::CustomPreset,
    error: Option<String>,
}

fn pct(v: f32) -> String {
    // Small shares keep a decimal, so 0.4 % doesn't read as none.
    if v > 0.0 && v < 0.0995 { format!("{:.1}%", v * 100.0) } else { format!("{:.0}%", v * 100.0) }
}

/// A scroll bar that shows only its handle, so the values along the right edge of a panel
/// stay readable while it scrolls.
fn no_scroll_backing(ui: &mut egui::Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.0;
    scroll.interact_background_opacity = 0.0;
}

/// A divider that can be dragged up and down, with a grip in its middle that shows when the
/// pen is over it.
fn drag_divider(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 17.0), Sense::click_and_drag());
    let resp = resp.on_hover_text("Drag to resize. Double-click to reset");
    let live = resp.hovered() || resp.dragged();
    if live {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    let y = rect.top() + 8.0;
    let line = Rect::from_min_max(egui::pos2(rect.left(), y), egui::pos2(rect.right(), y + 1.0));
    ui.painter().rect_filled(line, CornerRadius::ZERO, if live { pal().accent } else { pal().panel_line });
    let grip = Rect::from_center_size(egui::pos2(rect.center().x, y + 0.5), egui::vec2(32.0, 4.0));
    ui.painter().rect_filled(grip, CornerRadius::same(2), if live { pal().accent } else { pal().track });
    resp
}

fn panel_divider(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, CornerRadius::ZERO, pal().panel_line);
    ui.add_space(8.0);
}

/// A menu entry with a one-line explanation under it.
/// The narrow arrow beside Save that opens Save and Save as.
fn save_menu_arrow(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 36.0), if enabled { Sense::click() } else { Sense::hover() });
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(8), pal().raised);
    }
    let fg = match (enabled, hovered) {
        (false, _) => pal().icon_off,
        (true, true) => pal().text,
        (true, false) => pal().icon,
    };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icons::CHEVRON_DOWN, theme::icon_font(13.0), fg);
    resp.on_hover_text(format!("Save as… ({})", commands::key_label(Cmd::SaveAs).unwrap_or_default()))
}

fn open_menu_arrow(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 36.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(8), pal().raised);
    }
    let fg = if hovered { pal().text } else { pal().icon };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icons::CHEVRON_DOWN, theme::icon_font(13.0), fg);
    resp.on_hover_text("Open, or update the model to a new version and keep the paint")
}

fn menu_item(ui: &mut egui::Ui, title: &str, detail: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(240.0, 44.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), pal().raised);
    }
    p.text(rect.left_top() + egui::vec2(10.0, 13.0), Align2::LEFT_CENTER, title, theme::medium(13.0), pal().text);
    p.text(rect.left_top() + egui::vec2(10.0, 31.0), Align2::LEFT_CENTER, detail, egui::FontId::proportional(12.0), pal().text_3);
    resp
}

/// One row in the layer stack. Returns true when the row was clicked.
/// What a layer's row did with the pointer, beside being clicked.
enum RowDrag {
    None,
    /// Picked up.
    Started,
    /// Let go (wherever the pointer is; the list says where that means).
    Dropped,
}

struct RowOut {
    click: RowClick,
    resp: egui::Response,
    rect: Rect,
    drag: RowDrag,
}

/// Which gap between layers the pointer is at, for dropping a dragged layer: the gap's number
/// (see [`texset::move_to_gap`]), where to draw its line, and the row beside it. `rows` run top
/// to bottom, as drawn.
fn layer_gap(layers: &[Layer], rows: &[(usize, Rect)], y: f32) -> Option<(usize, f32, Rect)> {
    let (last, rect) = *rows.last()?;
    for &(i, r) in rows {
        if y < r.center().y {
            return Some((i + 1, r.top() - 1.0, r));
        }
        if y <= r.bottom() + 1.0 {
            // Under a closed folder is under all of its layers.
            let gap = if layers[i].is_folder() && layers[i].collapsed { texset::folder_members(layers, i).start } else { i };
            return Some((gap, r.bottom() + 1.0, r));
        }
    }
    let gap = if layers[last].is_folder() && layers[last].collapsed { texset::folder_members(layers, last).start } else { last };
    Some((gap, rect.bottom() + 1.0, rect))
}

/// What was clicked on a layer's row.
#[derive(PartialEq)]
enum RowClick {
    None,
    Row,
    /// Its mask badge: select the layer and paint its mask.
    Mask,
    /// Double-clicked: start typing its name.
    Rename,
    /// Enter, or clicked away: the typed name goes in.
    Renamed,
    /// Escape: the name stays as it was.
    KeepName,
}

/// One layer in the list. `masking` is set while its mask is being painted.
/// `edit` is the name being typed, while this layer is being renamed.
#[allow(clippy::too_many_arguments)]
fn layer_row(ui: &mut egui::Ui, index: usize, layer: &mut Layer, selected: bool, masking: bool, indent: bool, sub: &str, edit: Option<&mut String>, lifted: bool) -> RowOut {
    let (mut rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 54.0), Sense::click_and_drag());
    let full = rect;
    if indent {
        // A folder's layers sit in from its heading, with a line down to show what's inside.
        let line_x = rect.left() + 9.0;
        ui.painter().vline(line_x, rect.y_range().shrink(2.0), Stroke::new(2.0, pal().panel_line));
        rect.min.x += 18.0;
    }
    let p = ui.painter_at(rect.expand(1.0));
    if lifted {
        // Being carried: the row stays where it was, dimmed.
        p.rect_filled(rect, CornerRadius::same(10), pal().hover);
    } else if selected {
        p.rect(rect, CornerRadius::same(10), pal().raised, Stroke::new(1.0, pal().selected_line), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), pal().hover);
    }
    let thumb = Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), Vec2::splat(38.0));
    let mut toggled = false;
    if layer.is_folder() {
        // The folder's picture opens and closes it.
        let t = ui.interact(thumb, ui.scope_id().with(("layer_folder", index)), Sense::click());
        p.rect_filled(thumb, CornerRadius::same(7), if t.hovered() { pal().seg_on } else { pal().seg_bg });
        let icon = if layer.collapsed { icons::FOLDER } else { icons::FOLDER_OPEN };
        p.text(thumb.center(), Align2::CENTER_CENTER, icon, theme::icon_font(18.0), if t.hovered() { pal().text } else { pal().icon });
        if t.on_hover_text(if layer.collapsed { "Open the folder" } else { "Close the folder" }).clicked() {
            layer.collapsed = !layer.collapsed;
            toggled = true;
        }
    } else if layer.filter_settings().is_some() {
        p.rect_filled(thumb, CornerRadius::same(7), pal().seg_bg);
        p.text(thumb.center(), Align2::CENTER_CENTER, icons::FILTER, theme::icon_font(18.0), pal().icon);
    } else {
        match layer.thumb_colour() {
            Some(c) => {
                p.rect_filled(thumb, CornerRadius::same(7), c);
            }
            None => empty_thumb(&p, thumb),
        }
    }
    if let LayerKind::Fill(_) = layer.kind {
        let badge = Rect::from_min_size(thumb.right_bottom() - Vec2::splat(15.0), Vec2::splat(15.0));
        p.rect_filled(badge, CornerRadius::same(4), pal().panel);
        p.text(badge.center(), Align2::CENTER_CENTER, icons::FILL, theme::icon_font(10.0), pal().icon);
    }
    if let Some(d) = &layer.decal {
        let badge = Rect::from_min_size(thumb.right_bottom() - Vec2::splat(15.0), Vec2::splat(15.0));
        p.rect_filled(badge, CornerRadius::same(4), pal().panel);
        p.text(badge.center(), Align2::CENTER_CENTER, if d.is_text() { icons::TYPE } else { icons::DECAL }, theme::icon_font(10.0), pal().icon);
    } else if layer.alpha_lock {
        let badge = Rect::from_min_size(thumb.right_bottom() - Vec2::splat(15.0), Vec2::splat(15.0));
        p.rect_filled(badge, CornerRadius::same(4), pal().panel);
        p.text(badge.center(), Align2::CENTER_CENTER, icons::LOCK, theme::icon_font(10.0), pal().accent);
    }
    let x = thumb.right() + 10.0;
    let name_color = if layer.visible { pal().text } else { pal().text_3 };
    let mut mask_clicked = false;
    let badge_w = if layer.mask.is_some() {
        let r = Rect::from_center_size(egui::pos2(rect.right() - 90.0, rect.center().y), Vec2::splat(26.0));
        let b = ui.interact(r, ui.scope_id().with(("layer_mask", index)), Sense::click());
        if masking {
            p.rect(r, CornerRadius::same(7), pal().accent_soft_bg, Stroke::new(1.0, pal().accent_soft_line), egui::StrokeKind::Inside);
        } else if b.hovered() {
            p.rect_filled(r, CornerRadius::same(7), pal().seg_on);
        }
        let colour = if masking { pal().accent } else if b.hovered() { pal().text } else { pal().icon };
        p.text(r.center(), Align2::CENTER_CENTER, icons::MASK, theme::icon_font(15.0), colour);
        let tip = if masking { "Painting this mask. Click to paint the layer again" } else { "This layer has a mask. Click to paint it" };
        mask_clicked = b.on_hover_text(tip).clicked();
        30.0
    } else {
        0.0
    };
    let name_w = rect.right() - 92.0 - badge_w - x;
    let mut edited = None;
    if let Some(buf) = edit {
        let r = Rect::from_min_size(egui::pos2(x - 4.0, rect.top() + 7.0), egui::vec2(name_w + 4.0, 22.0));
        let id = ui.scope_id().with(("layer_name", index));
        // A child ui of its own, so the field sits over the row without pushing the rows below down.
        let mut field = ui.new_child(egui::UiBuilder::new().max_rect(r));
        let te = field.add_sized(r.size(), egui::TextEdit::singleline(buf).id(id).font(theme::medium(13.0)).margin(egui::vec2(3.0, 2.0)));
        if !te.has_focus() && !te.lost_focus() && ui.data(|d| d.get_temp::<bool>(id).is_none()) {
            // Just started: take the keys, with the whole name chosen so typing replaces it.
            te.request_focus();
            ui.data_mut(|d| d.insert_temp(id, true));
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(buf.chars().count()))));
                st.store(ui.ctx(), id);
            }
        }
        if te.lost_focus() {
            ui.data_mut(|d| d.remove::<bool>(id));
            edited = Some(if ui.input(|i| i.key_pressed(egui::Key::Escape)) { RowClick::KeepName } else { RowClick::Renamed });
        }
    } else {
    let name = ui.fonts_mut(|f| {
        let galley = f.layout_no_wrap(layer.name.clone(), theme::medium(13.0), name_color);
        if galley.size().x <= name_w { galley } else {
            let mut job = egui::text::LayoutJob::simple_singleline(layer.name.clone(), theme::medium(13.0), name_color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
            f.layout_job(job)
        }
    });
    p.galley(egui::pos2(x, rect.top() + 18.0 - name.size().y * 0.5), name, name_color);
    }
    p.text(egui::pos2(x, rect.top() + 36.0), Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.0), pal().text_3);

    let eye_rect = Rect::from_center_size(egui::pos2(rect.right() - 22.0, rect.center().y), Vec2::splat(32.0));
    let eye = ui.interact(eye_rect, ui.scope_id().with(("layer_eye", index)), Sense::click());
    let eye_icon = if layer.visible { icons::EYE } else { icons::EYE_OFF };
    p.text(eye_rect.center(), Align2::CENTER_CENTER, eye_icon, theme::icon_font(16.0), if eye.hovered() { pal().text } else { pal().icon });
    if eye.on_hover_text(if layer.visible { "Hide layer" } else { "Show layer" }).clicked() {
        layer.visible = !layer.visible;
    }
    p.text(
        egui::pos2(eye_rect.left() - 4.0, rect.center().y),
        Align2::RIGHT_CENTER,
        pct(layer.opacity),
        theme::mono(12.0),
        pal().text_2,
    );
    let click = if let Some(e) = edited {
        e
    } else if mask_clicked {
        RowClick::Mask
    } else if resp.double_clicked() && !toggled {
        RowClick::Rename
    } else if resp.clicked() && !toggled {
        RowClick::Row
    } else {
        RowClick::None
    };
    let drag = if toggled || mask_clicked {
        RowDrag::None
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        RowDrag::Started
    } else if resp.drag_stopped() {
        RowDrag::Dropped
    } else {
        RowDrag::None
    };
    RowOut { click, resp, rect: full, drag }
}

/// Checkerboard for a layer with nothing painted yet.
fn empty_thumb(p: &egui::Painter, r: Rect) {
    p.rect_filled(r, CornerRadius::same(7), pal().checker_a);
    let cell = r.width() / 4.0;
    for y in 0..4 {
        for x in 0..4 {
            if (x + y) % 2 == 0 {
                let c = Rect::from_min_size(r.min + egui::vec2(x as f32 * cell, y as f32 * cell), Vec2::splat(cell));
                p.rect_filled(c.intersect(r.shrink(0.5)), CornerRadius::ZERO, pal().checker_b);
            }
        }
    }
    p.rect_stroke(r, CornerRadius::same(7), Stroke::new(1.0, pal().panel_line), egui::StrokeKind::Inside);
}

fn draw_logo_u(p: &egui::Painter, r: Rect) {
    let c = r.center();
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let t = std::f32::consts::PI * i as f32 / 16.0;
            egui::pos2(c.x - 5.0 * t.cos(), c.y + 1.0 + 5.0 * t.sin())
        })
        .collect();
    let mut path = vec![egui::pos2(c.x - 5.0, c.y - 6.0)];
    path.extend(pts);
    path.push(egui::pos2(c.x + 5.0, c.y - 6.0));
    p.add(egui::Shape::line(path, Stroke::new(2.2, pal().on_accent)));
}

/// The coverage map as an image: islands in brass, overlaps in red, the rest clear.
fn coverage_image(health: &Health) -> egui::ColorImage {
    let island = Color32::from_rgba_unmultiplied(0xc9, 0xa0, 0x63, 150);
    let pixels = health
        .map
        .iter()
        .map(|&c| match c {
            0 => Color32::TRANSPARENT,
            1 => island,
            _ => pal().warn,
        })
        .collect();
    egui::ColorImage::new([unwrap::MAP, unwrap::MAP], pixels)
}

/// What the numbers mean, in a sentence each, worst first.
fn uv_advice(h: &Health) -> Vec<String> {
    if h.unusable() {
        return vec!["No usable UVs yet. Unwrap lays the model out so it can be painted.".into()];
    }
    let mut out = Vec::new();
    if h.collapsed > 0 {
        out.push(format!("{} triangles have no room in the texture, so paint can't land on them.", fmt_count(h.collapsed)));
    }
    if h.overlap >= 0.005 {
        out.push(format!("{} of the layout overlaps, so paint there lands twice. Fine for mirrored parts; otherwise repack.", pct(h.overlap)));
    }
    if h.outside >= 0.001 {
        out.push(format!("{} of the layout sits outside the texture, where it repeats.", pct(h.outside)));
    }
    if h.stretch > 1.25 {
        out.push(format!("Dabs come out squashed on {} of the surface. Unwrapping with Auto cuts it into flatter pieces.", pct(h.badly_stretched)));
    }
    if h.density_spread > 2.0 {
        out.push(format!("Detail varies {:.1}× across the model, so some parts will look blurrier than others.", h.density_spread));
    }
    if h.used < 0.3 {
        out.push(format!("Only {} of the texture is used. Repack lays the islands out tighter, so paint gets more texels.", pct(h.used)));
    }
    if out.is_empty() {
        out.push("Healthy layout. Nothing needs fixing.".into());
    }
    out
}

fn fmt_count(n: usize) -> String {
    match n {
        0..=9_999 => n.to_string(),
        10_000..=999_999 => format!("{:.1}k", n as f32 / 1000.0),
        _ => format!("{:.2}M", n as f32 / 1_000_000.0),
    }
}

/// The HDR environments that come with Umber: beside the program, or the source tree's
/// `assets/environments` when run from there.
fn bundled_environments() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("environments")));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/environments");
    beside.filter(|d| d.is_dir()).or_else(|| source.is_dir().then_some(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A brush painting with `pattern`, set to `scale` and `turn`.
    fn painting_with(pattern: brush_texture::Pattern, scale: f32, turn: f32) -> BrushSettings {
        BrushSettings { use_texture: true, texture: Some(Source::Pattern(pattern)), texture_scale: scale, texture_turn: turn, paint_glow: true, glow: 0.4, ..BrushSettings::default() }
    }

    /// Swapping the dots takes each dot's material with it, and swapping back puts them right.
    #[test]
    fn a_dot_holding_a_material_opens_the_popup_on_the_material_tab() {
        use brush_texture::Pattern;
        let starter = Source::Material(materials::Starter::new(materials::Material::ALL[0]));
        assert_eq!(dots::opening_tab(true, Some(&starter)), PaintsTab::Material);
        assert_eq!(dots::opening_tab(true, Some(&Source::Graph(graph::Graph::default()))), PaintsTab::Material);
        assert_eq!(dots::opening_tab(true, Some(&Source::Pattern(Pattern::Bricks))), PaintsTab::Texture);
        // Painting with colour, the material only kept for later: the Colour tab.
        assert_eq!(dots::opening_tab(false, Some(&starter)), PaintsTab::Colour);
        assert_eq!(dots::opening_tab(true, None), PaintsTab::Colour);
    }

    #[test]
    fn swapping_the_dots_carries_each_material_with_its_dot() {
        use brush_texture::Pattern;
        let mut brush = painting_with(Pattern::Bricks, 2.0, 30.0);
        let (red, cream) = (Color32::from_rgb(200, 30, 30), Color32::from_rgb(230, 220, 190));
        brush.back_material = DotMaterial::of(&painting_with(Pattern::Planks, 0.5, -40.0));
        assert!(brush.back_material.is_some());

        // The dots as swap_dots treats them.
        let front = (red, DotMaterial::of(&brush));
        let back = (cream, brush.back_material.clone());
        let ((p, front_now), (s, back_now)) = dots::swapped(front.clone(), back.clone());
        assert_eq!((p, s), (cream, red));
        assert_eq!((front_now.as_ref(), back_now.as_ref()), (back.1.as_ref(), front.1.as_ref()));
        // What came to the front paints as it was set: its scale and turn, glow and all.
        front_now.as_ref().unwrap().put_on(&mut brush);
        assert_eq!((brush.texture_scale, brush.texture_turn), (0.5, -40.0));
        assert_eq!(brush.texture, Some(Source::Pattern(Pattern::Planks)));
        assert!(brush.use_texture);
        // And again puts both back.
        let ((p, again), (s, behind)) = dots::swapped((p, front_now), (s, back_now));
        assert_eq!((p, s), (red, cream));
        assert_eq!(again, front.1);
        assert_eq!(behind, back.1);
        // A dot with no material is plain colour: nothing to put on, and the brush stops texturing.
        let plain = BrushSettings::default();
        assert_eq!(DotMaterial::of(&plain), None);
        let mut off = painting_with(Pattern::Bricks, 1.0, 0.0);
        off.use_texture = false;
        assert_eq!(DotMaterial::of(&off), None, "a texture chosen but not painting with isn't held by the dot");
    }

    /// The dots (colours and the back material) go to the project and the preferences with the
    /// rest of the brush, and come back as they were; a brush saved before dots read as none.
    #[test]
    fn the_dots_are_saved_with_the_brush() {
        use brush_texture::Pattern;
        let mut brush = painting_with(Pattern::Bricks, 1.5, 12.0);
        brush.back_material = DotMaterial::of(&painting_with(Pattern::Planks, 0.25, 90.0));
        brush.dots = Some([[1, 2, 3, 255], [200, 190, 180, 255]]);
        let value = serde_json::to_value(&brush).unwrap();
        let back: BrushSettings = serde_json::from_value(value).unwrap();
        assert_eq!(back.dots, brush.dots);
        assert_eq!(back.back_material, brush.back_material);
        let held = back.back_material.as_ref().unwrap();
        assert_eq!((held.look.scale, held.look.turn), (0.25, 90.0));
        let old: BrushSettings = serde_json::from_value(serde_json::json!({ "size": 12.0 })).unwrap();
        assert!(old.back_material.is_none() && old.dots.is_none());
    }

    /// Every setting a brush preset keeps is one the brush really has under that name, and a
    /// preset laid back over the brush reads as the same brush.
    #[test]
    fn brush_presets_keep_settings_the_brush_has() {
        let brush = BrushSettings::default();
        let now = serde_json::to_value(&brush).unwrap();
        for key in crate::brush_preset::KEPT {
            assert!(now.get(*key).is_some(), "the brush has no setting called {key}");
        }
        let mut other = BrushSettings { size: 3.0, flow: 0.2, tip: brush_tip::Tip::Stamp(brush_tip::Stamp::Leaf), ..BrushSettings::default() };
        other.dynamics.spacing = 0.77;
        let preset = crate::brush_preset::Preset::capture("t", &serde_json::to_value(&other).unwrap());
        let mut v = serde_json::to_value(&brush).unwrap();
        preset.apply(&mut v);
        let back: BrushSettings = serde_json::from_value(v).unwrap();
        assert_eq!((back.size, back.flow, back.dynamics.spacing), (3.0, 0.2, 0.77));
        assert_eq!(back.tip, brush_tip::Tip::Stamp(brush_tip::Stamp::Leaf));
    }

    /// Your colours go into the project and the preferences with the rest of the brush, come
    /// back as they were, and a brush written before palettes reads as having none, so opening
    /// such a project leaves yours as it is.
    #[test]
    fn your_colours_are_kept_with_the_brush() {
        let mut brush = BrushSettings::default();
        assert!(brush.palette.is_none() && brush.palette_shown);
        brush.palette = Some(vec![[255, 128, 0], [0, 0, 64]]);
        brush.gradient_radial = true;
        brush.blur = 0.25;
        let json = serde_json::to_value(&brush).unwrap();
        let back: BrushSettings = serde_json::from_value(json).unwrap();
        assert_eq!(back.palette, Some(vec![[255, 128, 0], [0, 0, 64]]));
        assert!(back.gradient_radial && (back.blur - 0.25).abs() < 1e-6);

        let old = serde_json::json!({ "size": 30.0, "opacity": 0.5 });
        let old: BrushSettings = serde_json::from_value(old).unwrap();
        assert!(old.palette.is_none(), "no palette key means keep the one you have");
        assert!((old.size - 30.0).abs() < 1e-6);
    }

    #[test]
    fn a_materials_settings_come_back_without_touching_the_brush() {
        let mut brush = BrushSettings::default();
        brush.texture_scale = 2.5;
        brush.texture_turn = 40.0;
        brush.paint_glow = true;
        brush.glow = 0.3;
        brush.height = 0.9;
        let look = MaterialLook::of(&brush);
        // Kept in the project and the preferences as JSON, with older entries missing fields.
        let kept: Vec<(String, MaterialLook)> = serde_json::from_value(serde_json::to_value(vec![("starter:Wood".to_owned(), look.clone())]).unwrap()).unwrap();
        assert!(kept[0].1 == look);
        let partial: MaterialLook = serde_json::from_value(serde_json::json!({ "scale": 3.0 })).unwrap();
        assert!((partial.scale - 3.0).abs() < 1e-6 && (partial.turn - 0.0).abs() < 1e-6 && !partial.glow.0, "fields that are missing start as the defaults");
        // Another material, then back: its settings return; the brush's size and opacity stay.
        let mut other = BrushSettings { size: 20.0, opacity: 0.3, ..BrushSettings::default() };
        look.apply(&mut other);
        assert!((other.texture_scale - 2.5).abs() < 1e-6 && (other.texture_turn - 40.0).abs() < 1e-6);
        assert!(other.paint_glow && (other.glow - 0.3).abs() < 1e-6 && (other.height - 0.9).abs() < 1e-6);
        assert!((other.size - 20.0).abs() < 1e-6 && (other.opacity - 0.3).abs() < 1e-6, "size and opacity stay with the brush");
    }
}

/// The library's materials as sources to paint with, made once, in the catalogue's order.
/// How big a library material's graph is drawn for its ball on the shelf (see
/// [`UmberApp::ball_pixels`]).
const BALL_GRAPH_SIZE: u32 = 512;

/// How big the shelf's balls are, across in points, as the slider on the shelf sets it.
const BALL_SIDE_RANGE: std::ops::RangeInclusive<f32> = 32.0..=128.0;
/// What they started at: half the old 88.
const BALL_SIDE_DEFAULT: f32 = 44.0;
/// The old size, across, in points.
const BALL_SIDE: f32 = 88.0;

static BALL_SIDE_NOW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Take the slider's size, for the shelf and the balls it draws.
fn set_ball_side(points: f32) {
    BALL_SIDE_NOW.store(points.clamp(*BALL_SIDE_RANGE.start(), *BALL_SIDE_RANGE.end()).to_bits(), Ordering::Relaxed);
}

/// How big a ball is, across, in points.
fn ball_side() -> f32 {
    match BALL_SIDE_NOW.load(Ordering::Relaxed) {
        0 => BALL_SIDE_DEFAULT,
        bits => f32::from_bits(bits),
    }
}

/// How big the shelf's balls are, as a share of what they were (88 points across).
fn ball_scale() -> f32 {
    ball_side() / BALL_SIDE
}

/// The room between balls: the old 10, less as they get smaller.
fn ball_gap() -> f32 {
    (10.0 * ball_scale()).clamp(5.0, 10.0)
}

/// How many pixels across a ball is drawn, enough for twice the points it's shown at, so a
/// smaller ball costs less to fill the shelf with (192 at the old size, 96 at half).
fn ball_pixels() -> u32 {
    (((192.0 * ball_scale() / 16.0).round() * 16.0) as u32).clamp(64, 192)
}

fn library_sources() -> &'static [Source] {
    static ALL: std::sync::OnceLock<Vec<Source>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| crate::catalogue::all().iter().map(|m| Source::Graph(m.graph.clone())).collect())
}
