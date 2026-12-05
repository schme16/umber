//! Material graphs: nodes wired together into a material's colour, roughness, metal and
//! height. Noise, patterns and starter materials feed mixes, levels and the output, and the
//! result is drawn as a tiling texture set the brush paints with and a layer can be filled
//! with.

use glam::Vec2;

use crate::brush_texture::{Pixels, fbm, to8};
use crate::mesh::Image;

/// What a socket carries. A value plugged into a colour is grey; a colour plugged into a
/// value is its brightness.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Colour,
    Value,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Node {
    /// The material: colour, roughness, metal, height.
    Output,
    Colour([u8; 3]),
    Value(f32),
    Noise { scale: u32, detail: u32, seed: u32 },
    Pattern(crate::generators::Generator),
    Material(crate::materials::Material),
    /// A and B, mixed by the factor.
    Mix,
    /// Stretch a value so `low` becomes 0 and `high` becomes 1, then lift or sink the middle
    /// greys (`mid` above 1 brightens them).
    Levels {
        low: f32,
        high: f32,
        #[serde(default = "one")]
        mid: f32,
    },
    Invert,
    /// Cells round scattered points: distance to the nearest, the edges between, a number
    /// for each cell. After Material Maker's Voronoi.
    Voronoi { scale: u32, seed: u32 },
    /// A and B combined the way a paint program's layer modes do.
    Blend(BlendMode),
    /// In, pushed about by the slope of By.
    Warp { amount: f32 },
    /// In, softened.
    Blur { radius: f32 },
    /// A value turned into colour between two (a gradient map).
    Colourise { dark: [u8; 3], light: [u8; 3] },
    /// Copies of In dotted over the square, `count` across, each moved, turned and sized a little.
    Scatter { count: u32, size: f32, jitter: f32, seed: u32 },
    /// Noise stretched one way, for grain, brushing and streaks. `angle` in degrees.
    Streaks { scale: u32, stretch: f32, angle: f32, seed: u32 },
    /// Fine scratches, mostly one way, `count` of them.
    Scratches { count: u32, length: f32, seed: u32 },
    /// A height lit from one side, as a grey value: its bumps made visible.
    Emboss { strength: f32 },
    /// A height turned into a normal map's colour (OpenGL, green up).
    NormalMap { strength: f32 },
    /// A and B mixed by which is higher, so one fills the other's low spots.
    HeightBlend { contrast: f32 },
    /// Cloth: threads going over and under each other, `count` across. After Material Maker's
    /// weave.
    Weave { count: u32, seed: u32 },
    /// Quarter circles in squares turned at random, which join into winding lines. After
    /// Material Maker's truchet.
    Truchet { count: u32, width: f32, seed: u32 },
    /// Long soft strands, mostly one way and gently bent: fabric, hair, wood fibre.
    Fibres { count: u32, length: f32, seed: u32 },
    /// In, smeared downhill along the slope of By: drips, runs and erosion. After Material
    /// Maker's slope blur.
    SlopeBlur { length: f32 },
    /// Where In changes sharply: its edges, `width` wide. After Material Maker's edge detect.
    Edges { width: f32 },
    /// A and B added, multiplied, compared and so on, as numbers (B is `b` when nothing is
    /// plugged in).
    Maths { op: MathOp, b: f32 },
    /// In eased from 0 at `from` to 1 at `to` (swap them to run it the other way).
    Smoothstep { from: f32, to: f32 },
    /// `base` plus each input times its weight: the layered adds and takes of a material's
    /// colour, roughness or height in one node.
    Sum { base: f32, weights: [f32; 6] },
    /// Lines of smooth noise: it changes only across the lines, `cells` of them, wandering by
    /// `wobble`. `turn` lays the picture over first (`x' = a x + b y`, `y' = c x + d y`, with
    /// `[a, b, c, d]`), and Shift moves the lines across.
    Lines { cells: u32, wobble: f32, seed: u32, turn: [f32; 4] },
    /// Scattered cells that tile, `scale` across: how near the nearest centre is, how much
    /// nearer than the next, and a number for each cell. Shift moves the cells about.
    Cells { scale: u32, seed: u32 },
    /// Stripes or ramps: `across` waves (or ramps, with `ramp`) over the width, `down` over
    /// the height. Shift moves them along, in whole waves.
    Waves { ramp: bool, across: f32, down: f32 },
    /// Cloth woven in a twill: threads going over `over` and under `under`, `count` across.
    Twill { count: u32, over: u32, under: u32, flip: bool, seed: u32 },
    /// In averaged over `radius` of the picture (at most a fifth), the height around a point,
    /// for the nodes that tell a crack from a bump.
    Soften { radius: f32 },
    /// Age and wear laid over a surface: the tarnish, rust, fading and grime of age, and the
    /// scratches, chips and rubbed edges of wear, by the rules of `rules`.
    Weather { rules: crate::materials::Weathering, seed: u32, age: f32, wear: f32 },
    /// The last touches on a surface: broad drift in colour and roughness, fine grain, a tint of
    /// occlusion in the cracks, and albedo kept in the range real things have.
    Finish { seed: u32 },
}

/// What Maths does with A and B.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum MathOp {
    Add,
    Subtract,
    Multiply,
    Lowest,
    Highest,
    Power,
    Difference,
    /// 1 where A is above B, else 0.
    Greater,
    /// The part of A after the point.
    Fraction,
    /// A number between 0 and 1 for each whole number A reaches; B picks which.
    Random,
}

impl MathOp {
    pub const ALL: [MathOp; 10] = [MathOp::Add, MathOp::Subtract, MathOp::Multiply, MathOp::Lowest, MathOp::Highest, MathOp::Power, MathOp::Difference, MathOp::Greater, MathOp::Fraction, MathOp::Random];

    pub fn name(self) -> &'static str {
        match self {
            MathOp::Add => "Add",
            MathOp::Subtract => "Subtract",
            MathOp::Multiply => "Multiply",
            MathOp::Lowest => "Lowest",
            MathOp::Highest => "Highest",
            MathOp::Power => "Power",
            MathOp::Difference => "Difference",
            MathOp::Greater => "Greater than",
            MathOp::Fraction => "Fraction",
            MathOp::Random => "Random",
        }
    }

    pub(crate) fn apply(self, a: f32, b: f32) -> f32 {
        match self {
            MathOp::Add => a + b,
            MathOp::Subtract => a - b,
            MathOp::Multiply => a * b,
            MathOp::Lowest => a.min(b),
            MathOp::Highest => a.max(b),
            MathOp::Power => a.max(0.0).powf(b),
            MathOp::Difference => (a - b).abs(),
            MathOp::Greater => (a > b) as u8 as f32,
            MathOp::Fraction => a - a.floor(),
            MathOp::Random => crate::brush_texture::hash(a.floor() as i32, 0, b.max(0.0) as u32),
        }
    }

    /// The same in WGSL, of floats `a` and `b`.
    pub(crate) fn wgsl(self, a: &str, b: &str) -> String {
        match self {
            MathOp::Add => format!("{a} + {b}"),
            MathOp::Subtract => format!("{a} - {b}"),
            MathOp::Multiply => format!("{a} * {b}"),
            MathOp::Lowest => format!("min({a}, {b})"),
            MathOp::Highest => format!("max({a}, {b})"),
            MathOp::Power => format!("pow(max({a}, 0.0), {b})"),
            MathOp::Difference => format!("abs({a} - {b})"),
            MathOp::Greater => format!("select(0.0, 1.0, {a} > {b})"),
            MathOp::Fraction => format!("({a} - floor({a}))"),
            MathOp::Random => format!("hash(i32(floor({a})), 0, u32(max({b}, 0.0)))"),
        }
    }
}

fn one() -> f32 {
    1.0
}

/// How Blend combines A and B.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum BlendMode {
    Multiply,
    Screen,
    Overlay,
    Add,
    Subtract,
    Difference,
    Darken,
    Lighten,
}

impl BlendMode {
    pub const ALL: [BlendMode; 8] = [BlendMode::Multiply, BlendMode::Screen, BlendMode::Overlay, BlendMode::Add, BlendMode::Subtract, BlendMode::Difference, BlendMode::Darken, BlendMode::Lighten];

    pub fn name(self) -> &'static str {
        match self {
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Add => "Add",
            BlendMode::Subtract => "Subtract",
            BlendMode::Difference => "Difference",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
        }
    }

    fn apply(self, a: f32, b: f32) -> f32 {
        match self {
            BlendMode::Multiply => a * b,
            BlendMode::Screen => 1.0 - (1.0 - a) * (1.0 - b),
            BlendMode::Overlay => if a < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) },
            BlendMode::Add => (a + b).min(1.0),
            BlendMode::Subtract => (a - b).max(0.0),
            BlendMode::Difference => (a - b).abs(),
            BlendMode::Darken => a.min(b),
            BlendMode::Lighten => a.max(b),
        }
    }

    /// The same in GLSL, of vec3s `a` and `b`.
    pub(crate) fn glsl(self, a: &str, b: &str) -> String {
        match self {
            BlendMode::Multiply => format!("{a} * {b}"),
            BlendMode::Screen => format!("1.0 - (1.0 - {a}) * (1.0 - {b})"),
            BlendMode::Overlay => format!("mix(2.0 * {a} * {b}, 1.0 - 2.0 * (1.0 - {a}) * (1.0 - {b}), step(0.5, {a}))"),
            BlendMode::Add => format!("min({a} + {b}, vec3(1.0))"),
            BlendMode::Subtract => format!("max({a} - {b}, vec3(0.0))"),
            BlendMode::Difference => format!("abs({a} - {b})"),
            BlendMode::Darken => format!("min({a}, {b})"),
            BlendMode::Lighten => format!("max({a}, {b})"),
        }
    }
}

impl Node {
    /// Every kind of node there is to add, at its starting settings.
    pub fn palette() -> Vec<Node> {
        vec![
            Node::Colour([180, 120, 70]),
            Node::Value(0.5),
            Node::Noise { scale: 4, detail: 5, seed: 1 },
            Node::Pattern(crate::generators::Kind::Bricks.starter()),
            Node::Material(crate::materials::Material::Steel),
            Node::Mix,
            Node::Levels { low: 0.3, high: 0.7, mid: 1.0 },
            Node::Invert,
            Node::Voronoi { scale: 8, seed: 1 },
            Node::Blend(BlendMode::Multiply),
            Node::Warp { amount: 0.1 },
            Node::Blur { radius: 0.01 },
            Node::Colourise { dark: [40, 30, 24], light: [220, 190, 140] },
            Node::Scatter { count: 6, size: 0.6, jitter: 0.5, seed: 1 },
            Node::Streaks { scale: 6, stretch: 8.0, angle: 0.0, seed: 1 },
            Node::Scratches { count: 60, length: 0.15, seed: 1 },
            Node::Emboss { strength: 1.0 },
            Node::NormalMap { strength: 1.0 },
            Node::HeightBlend { contrast: 0.1 },
            Node::Weave { count: 12, seed: 1 },
            Node::Truchet { count: 8, width: 0.12, seed: 1 },
            Node::Fibres { count: 120, length: 0.5, seed: 1 },
            Node::SlopeBlur { length: 0.05 },
            Node::Edges { width: 0.01 },
            Node::Maths { op: MathOp::Multiply, b: 0.5 },
            Node::Smoothstep { from: 0.3, to: 0.7 },
            Node::Sum { base: 0.0, weights: [1.0, 1.0, 0.0, 0.0, 0.0, 0.0] },
            Node::Lines { cells: 24, wobble: 0.05, seed: 1, turn: [1.0, 0.0, 0.0, 1.0] },
            Node::Cells { scale: 8, seed: 1 },
            Node::Waves { ramp: false, across: 8.0, down: 0.0 },
            Node::Twill { count: 32, over: 2, under: 1, flip: false, seed: 1 },
            Node::Soften { radius: 0.0105 },
            Node::Weather { rules: crate::materials::AGES, seed: 101, age: 0.0, wear: 0.0 },
            Node::Finish { seed: 17 },
        ]
    }

    /// Which part of the Add node menu it's under.
    pub fn group(&self) -> &'static str {
        match self {
            Node::Colour(_) | Node::Value(_) | Node::Output => "Inputs",
            Node::Noise { .. }
            | Node::Voronoi { .. }
            | Node::Streaks { .. }
            | Node::Scratches { .. }
            | Node::Weave { .. }
            | Node::Truchet { .. }
            | Node::Fibres { .. }
            | Node::Lines { .. }
            | Node::Cells { .. }
            | Node::Waves { .. }
            | Node::Twill { .. }
            | Node::Pattern(_)
            | Node::Material(_) => "Generators",
            Node::Levels { .. }
            | Node::Invert
            | Node::Colourise { .. }
            | Node::Blur { .. }
            | Node::Warp { .. }
            | Node::SlopeBlur { .. }
            | Node::Edges { .. }
            | Node::Emboss { .. }
            | Node::NormalMap { .. } => "Adjust",
            Node::Mix | Node::Blend(_) | Node::Scatter { .. } | Node::HeightBlend { .. } => "Combine",
            Node::Maths { .. } | Node::Smoothstep { .. } | Node::Sum { .. } => "Maths",
            Node::Soften { .. } | Node::Weather { .. } | Node::Finish { .. } => "Surface",
        }
    }

    pub fn name(&self) -> String {
        match self {
            Node::Output => "Material".into(),
            Node::Colour(_) => "Colour".into(),
            Node::Value(_) => "Value".into(),
            Node::Noise { .. } => "Noise".into(),
            Node::Pattern(g) => g.kind.name().into(),
            Node::Material(m) => m.name().into(),
            Node::Mix => "Mix".into(),
            Node::Levels { .. } => "Levels".into(),
            Node::Invert => "Invert".into(),
            Node::Voronoi { .. } => "Voronoi".into(),
            Node::Blend(m) => format!("Blend: {}", m.name()),
            Node::Warp { .. } => "Warp".into(),
            Node::Blur { .. } => "Blur".into(),
            Node::Colourise { .. } => "Colourise".into(),
            Node::Scatter { .. } => "Scatter".into(),
            Node::Streaks { .. } => "Streaks".into(),
            Node::Scratches { .. } => "Scratches".into(),
            Node::Emboss { .. } => "Emboss".into(),
            Node::NormalMap { .. } => "Normal map".into(),
            Node::HeightBlend { .. } => "Height blend".into(),
            Node::Weave { .. } => "Weave".into(),
            Node::Truchet { .. } => "Truchet".into(),
            Node::Fibres { .. } => "Fibres".into(),
            Node::SlopeBlur { .. } => "Slope blur".into(),
            Node::Edges { .. } => "Edges".into(),
            Node::Maths { op, .. } => format!("Maths: {}", op.name()),
            Node::Smoothstep { .. } => "Smoothstep".into(),
            Node::Sum { .. } => "Sum".into(),
            Node::Lines { .. } => "Lines".into(),
            Node::Cells { .. } => "Cells".into(),
            Node::Waves { ramp, .. } => if *ramp { "Ramps" } else { "Waves" }.into(),
            Node::Twill { .. } => "Twill".into(),
            Node::Soften { .. } => "Soften".into(),
            Node::Weather { .. } => "Weather".into(),
            Node::Finish { .. } => "Finish".into(),
        }
    }

    pub fn inputs(&self) -> &'static [(&'static str, Kind)] {
        match self {
            Node::Output => &[
                ("Colour", Kind::Colour),
                ("Roughness", Kind::Value),
                ("Metal", Kind::Value),
                ("Height", Kind::Value),
                ("Transmission", Kind::Value),
                ("Glow", Kind::Value),
                ("Sheen", Kind::Value),
                ("Subsurface", Kind::Value),
                ("Cut-out", Kind::Value),
            ],
            Node::Mix => &[("A", Kind::Colour), ("B", Kind::Colour), ("Factor", Kind::Value)],
            Node::Levels { .. } | Node::Invert | Node::Colourise { .. } | Node::Edges { .. } => &[("In", Kind::Value)],
            Node::SlopeBlur { .. } => &[("In", Kind::Colour), ("By", Kind::Value)],
            Node::Blend(_) => &[("A", Kind::Colour), ("B", Kind::Colour), ("Amount", Kind::Value)],
            Node::Warp { .. } => &[("In", Kind::Colour), ("By", Kind::Value)],
            Node::Blur { .. } | Node::Scatter { .. } => &[("In", Kind::Colour)],
            Node::Emboss { .. } | Node::NormalMap { .. } => &[("Height", Kind::Value)],
            Node::HeightBlend { .. } => &[("A", Kind::Colour), ("A height", Kind::Value), ("B", Kind::Colour), ("B height", Kind::Value)],
            Node::Maths { .. } => &[("A", Kind::Value), ("B", Kind::Value)],
            Node::Smoothstep { .. } | Node::Soften { .. } => &[("In", Kind::Value)],
            Node::Sum { .. } => &[("A", Kind::Value), ("B", Kind::Value), ("C", Kind::Value), ("D", Kind::Value), ("E", Kind::Value), ("F", Kind::Value)],
            Node::Lines { .. } | Node::Waves { .. } => &[("Shift", Kind::Value)],
            Node::Cells { .. } => &[("Shift x", Kind::Value), ("Shift y", Kind::Value)],
            Node::Weather { .. } | Node::Finish { .. } => &[("Colour", Kind::Colour), ("Roughness", Kind::Value), ("Metal", Kind::Value), ("Height", Kind::Value), ("Soft height", Kind::Value)],
            _ => &[],
        }
    }

    pub fn outputs(&self) -> &'static [(&'static str, Kind)] {
        match self {
            Node::Output => &[],
            Node::Colour(_) | Node::Mix | Node::Blend(_) | Node::Warp { .. } | Node::Blur { .. } | Node::SlopeBlur { .. } | Node::Colourise { .. } | Node::Scatter { .. } => &[("Colour", Kind::Colour)],
            Node::Weave { .. } => &[("Height", Kind::Value), ("Threads", Kind::Value)],
            Node::Truchet { .. } | Node::Fibres { .. } | Node::Edges { .. } => &[("Value", Kind::Value)],
            Node::Voronoi { .. } => &[("Distance", Kind::Value), ("Edges", Kind::Value), ("Cells", Kind::Value)],
            Node::Streaks { .. } | Node::Scratches { .. } | Node::Emboss { .. } => &[("Value", Kind::Value)],
            Node::NormalMap { .. } => &[("Normal", Kind::Colour)],
            Node::HeightBlend { .. } => &[("Colour", Kind::Colour), ("Height", Kind::Value)],
            Node::Value(_)
            | Node::Noise { .. }
            | Node::Levels { .. }
            | Node::Invert
            | Node::Maths { .. }
            | Node::Smoothstep { .. }
            | Node::Sum { .. }
            | Node::Lines { .. }
            | Node::Waves { .. }
            | Node::Soften { .. } => &[("Value", Kind::Value)],
            Node::Cells { .. } => &[("Nearest", Kind::Value), ("Gap", Kind::Value), ("Cell", Kind::Value)],
            Node::Twill { .. } => &[("Over", Kind::Value), ("Round", Kind::Value), ("Thread", Kind::Value), ("Along", Kind::Value)],
            Node::Weather { .. } | Node::Finish { .. } => &[("Colour", Kind::Colour), ("Roughness", Kind::Value), ("Metal", Kind::Value), ("Height", Kind::Value)],
            Node::Pattern(_) => &[("Colour", Kind::Colour), ("Height", Kind::Value), ("Roughness", Kind::Value)],
            Node::Material(_) => &[("Colour", Kind::Colour), ("Roughness", Kind::Value), ("Metal", Kind::Value), ("Height", Kind::Value)],
        }
    }

    /// About how tall its box is on the canvas, in points.
    pub fn height_estimate(&self) -> f32 {
        let rows = (self.inputs().len() + self.outputs().len()) as f32 * 18.0;
        // Rows of settings under the sockets.
        let settings = match self {
            Node::Output => 4.0,
            Node::Mix | Node::Invert => 0.0,
            Node::Value(_) | Node::Material(_) | Node::Blend(_) | Node::Warp { .. } | Node::Blur { .. } | Node::Emboss { .. } | Node::NormalMap { .. } | Node::HeightBlend { .. } | Node::SlopeBlur { .. } | Node::Edges { .. } | Node::Soften { .. } | Node::Finish { .. } => 1.3,
            Node::Colour(_) | Node::Colourise { .. } | Node::Smoothstep { .. } | Node::Pattern(_) | Node::Voronoi { .. } | Node::Weave { .. } | Node::Maths { .. } | Node::Cells { .. } => 2.0,
            Node::Weather { .. } | Node::Waves { .. } | Node::Noise { .. } | Node::Levels { .. } | Node::Scratches { .. } | Node::Truchet { .. } | Node::Fibres { .. } => 3.3,
            Node::Streaks { .. } | Node::Scatter { .. } => 4.6,
            Node::Sum { .. } => 8.0,
            Node::Lines { .. } | Node::Twill { .. } => 5.6,
        };
        40.0 + rows + settings * 30.0
    }

    /// What an input reads with nothing plugged in.
    pub(crate) fn default_input(&self, input: usize) -> Val {
        match (self, input) {
            (Node::Output, 0) => Val::C([0.6; 3]),
            (Node::Output, 1) => Val::V(0.6),
            (Node::Output, 2) => Val::V(0.0),
            (Node::Output, 3) => Val::V(0.5),
            (Node::Output, 4) => Val::V(0.0),
            (Node::Output, 5..=7) => Val::V(0.0),
            // Cut-out is how solid it is: nothing plugged in keeps all of it.
            (Node::Output, 8) => Val::V(1.0),
            (Node::Mix, 0) => Val::C([0.0; 3]),
            (Node::Mix, 1) => Val::C([1.0; 3]),
            (Node::Blend(_), 2) => Val::V(1.0),
            (Node::Warp { .. } | Node::Blur { .. } | Node::SlopeBlur { .. } | Node::Scatter { .. }, 0) => Val::C([0.5; 3]),
            (Node::HeightBlend { .. }, 0) => Val::C([0.2; 3]),
            (Node::HeightBlend { .. }, 2) => Val::C([0.8; 3]),
            (Node::Maths { b, .. }, 1) => Val::V(*b),
            (Node::Sum { .. } | Node::Lines { .. } | Node::Cells { .. } | Node::Waves { .. }, _) => Val::V(0.0),
            (Node::Weather { .. } | Node::Finish { .. }, 0) => Val::C([0.5; 3]),
            (Node::Weather { .. } | Node::Finish { .. }, 2) => Val::V(0.0),
            _ => Val::V(0.5),
        }
    }
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Placed {
    pub node: Node,
    /// Where it sits on the canvas, in points.
    pub at: [f32; 2],
}

/// Output `from.1` of node `from.0` feeds input `to.1` of node `to.0`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Link {
    pub from: (usize, usize),
    pub to: (usize, usize),
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Graph {
    pub nodes: Vec<Placed>,
    pub links: Vec<Link>,
}

impl Default for Graph {
    /// A starting graph: brass with dark noise in its low spots.
    fn default() -> Self {
        Graph {
            nodes: vec![
                Placed { node: Node::Material(crate::materials::Material::Brass), at: [10.0, 10.0] },
                Placed { node: Node::Colour([40, 34, 26]), at: [10.0, 200.0] },
                Placed { node: Node::Noise { scale: 4, detail: 5, seed: 7 }, at: [10.0, 310.0] },
                Placed { node: Node::Levels { low: 0.45, high: 0.65, mid: 1.0 }, at: [210.0, 310.0] },
                Placed { node: Node::Mix, at: [410.0, 150.0] },
                Placed { node: Node::Output, at: [610.0, 40.0] },
            ],
            links: vec![
                Link { from: (0, 0), to: (4, 0) },
                Link { from: (1, 0), to: (4, 1) },
                Link { from: (2, 0), to: (3, 0) },
                Link { from: (3, 0), to: (4, 2) },
                Link { from: (4, 0), to: (5, 0) },
                Link { from: (0, 1), to: (5, 1) },
                Link { from: (0, 2), to: (5, 2) },
                Link { from: (0, 3), to: (5, 3) },
            ],
        }
    }
}

/// What a drawing's nodes read besides each other: the pictures of patterns and materials, and
/// what each Soften node's input averages to.
pub(crate) struct Shared<'a> {
    pub(crate) sources: &'a [Option<Pixels>],
    pub(crate) softs: &'a [Option<Vec<f32>>],
    pub(crate) size: usize,
}

/// One thread's drawing: the shared pictures, and what's been worked out at the texel it's on.
pub(crate) struct Cx<'a> {
    pub(crate) sh: &'a Shared<'a>,
    memo: std::cell::RefCell<Vec<Option<[Val; 4]>>>,
    base: std::cell::Cell<Vec2>,
}

impl<'a> Cx<'a> {
    /// A drawing of nothing but `sources`, for trying a node out.
    #[cfg(test)]
    pub(crate) fn bare(sh: &'a Shared<'a>, nodes: usize) -> Self {
        Cx { sh, memo: std::cell::RefCell::new(vec![None; nodes]), base: std::cell::Cell::new(Vec2::NAN) }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Val {
    C([f32; 3]),
    V(f32),
}

impl Val {
    fn colour(self) -> [f32; 3] {
        match self {
            Val::C(c) => c,
            Val::V(v) => [v; 3],
        }
    }

    fn value(self) -> f32 {
        match self {
            Val::C(c) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2],
            Val::V(v) => v,
        }
    }
}

impl Graph {
    /// Lay the nodes out in columns, each to the right of everything that feeds it, tallest
    /// chains first, with the output last.
    pub fn arrange(&mut self) {
        let n = self.nodes.len();
        let mut depth = vec![0usize; n];
        // Longest wire back to a node with nothing feeding it.
        for _ in 0..n {
            let mut changed = false;
            for l in &self.links {
                if depth[l.to.0] < depth[l.from.0] + 1 {
                    depth[l.to.0] = depth[l.from.0] + 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if let Some(o) = self.output() {
            depth[o] = depth.iter().copied().max().unwrap_or(0);
        }
        let columns = depth.iter().copied().max().unwrap_or(0) + 1;
        let mut y = vec![10.0f32; columns];
        let mut order: Vec<usize> = (0..n).collect();
        // Keep a node level with what it reads, roughly: by where its first input sits.
        order.sort_by_key(|&k| depth[k]);
        for k in order {
            let col = depth[k];
            let want = self.links.iter().filter(|l| l.to.0 == k).map(|l| self.nodes[l.from.0].at[1]).fold(f32::MAX, f32::min);
            let top = if want == f32::MAX { y[col] } else { y[col].max(want) };
            self.nodes[k].at = [10.0 + col as f32 * 235.0, top];
            y[col] = top + self.nodes[k].node.height_estimate() + 10.0;
        }
    }

    pub fn output(&self) -> Option<usize> {
        self.nodes.iter().position(|n| n.node == Node::Output)
    }

    /// Plug `from` into `to`, replacing whatever fed `to`. Refused if it would make a loop.
    pub fn connect(&mut self, from: (usize, usize), to: (usize, usize)) -> bool {
        if from.0 == to.0 || self.feeds(to.0, from.0) {
            return false;
        }
        self.links.retain(|l| l.to != to);
        self.links.push(Link { from, to });
        true
    }

    /// Whether node `a` feeds node `b`, directly or not.
    pub(crate) fn feeds(&self, a: usize, b: usize) -> bool {
        let mut stack = vec![a];
        let mut seen = vec![false; self.nodes.len()];
        while let Some(n) = stack.pop() {
            if n == b {
                return true;
            }
            if std::mem::replace(&mut seen[n], true) {
                continue;
            }
            stack.extend(self.links.iter().filter(|l| l.from.0 == n).map(|l| l.to.0));
        }
        false
    }

    pub fn remove(&mut self, node: usize) {
        if self.nodes.get(node).is_none_or(|n| n.node == Node::Output) {
            return;
        }
        self.nodes.remove(node);
        self.links.retain(|l| l.from.0 != node && l.to.0 != node);
        for l in &mut self.links {
            if l.from.0 > node {
                l.from.0 -= 1;
            }
            if l.to.0 > node {
                l.to.0 -= 1;
            }
        }
    }

    /// The material as a tiling texture set, `size` across.
    pub fn render(&self, size: u32) -> Pixels {
        // Patterns and materials are drawn once, then looked up.
        let sources: Vec<Option<Pixels>> = self
            .nodes
            .iter()
            .map(|n| match &n.node {
                Node::Pattern(g) => Some(crate::generators::pixels(g)),
                Node::Material(m) => Some(crate::materials::pixels(*m)),
                _ => None,
            })
            .collect();
        // Soften nodes read the picture round a point, so what feeds each is drawn over the
        // whole square first, earlier ones before the ones that read them.
        let mut softs: Vec<Option<Vec<f32>>> = vec![None; self.nodes.len()];
        let mut todo: Vec<usize> = (0..self.nodes.len()).filter(|&k| matches!(self.nodes[k].node, Node::Soften { .. })).collect();
        while !todo.is_empty() {
            // One that nothing else waiting feeds.
            let pick = todo.iter().position(|&k| todo.iter().all(|&j| j == k || !self.feeds(j, k))).unwrap_or(0);
            let k = todo.remove(pick);
            let Node::Soften { radius } = self.nodes[k].node else { continue };
            let sh = Shared { sources: &sources, softs: &softs, size: size as usize };
            let mut grid = vec![0.0f32; (size * size) as usize];
            self.par_texels(&mut grid, size, &sh, |cx, p, v| *v = self.input(k, 0, p, cx, 0).value());
            softs[k] = Some(crate::materials::soften_heights(&grid, size, crate::materials::soften_reach(radius, size)));
        }
        let sh = Shared { sources: &sources, softs: &softs, size: size as usize };
        let out = self.output();
        let mut texels = vec![[0u8; 12]; (size * size) as usize];
        self.par_texels(&mut texels, size, &sh, |cx, p, t| {
            let input = |i: usize| out.map_or(Node::Output.default_input(i), |o| self.input(o, i, p, cx, 0));
            let c = input(0).colour();
            let (r, m, h, tr) = (input(1).value(), input(2).value(), input(3).value(), input(4).value());
            let (glow, sheen, sss, cut) = (input(5).value(), input(6).value(), input(7).value(), input(8).value());
            // The surface's alpha is how solid it is, so nothing plugged in leaves it opaque as
            // it always was. The colour's alpha is the cut-out, likewise.
            *t = [to8(c[0]), to8(c[1]), to8(c[2]), to8(cut), to8(h), to8(r), to8(m), 255 - to8(tr), to8(glow), to8(sheen), to8(sss), 255];
        });
        let effects = self.has_effects();
        let (mut colour, mut surface) = (Vec::with_capacity(texels.len() * 4), Vec::with_capacity(texels.len() * 4));
        let mut fx = Vec::with_capacity(if effects { texels.len() * 4 } else { 0 });
        for t in &texels {
            colour.extend_from_slice(&t[..4]);
            surface.extend_from_slice(&t[4..8]);
            if effects {
                fx.extend_from_slice(&t[8..]);
            }
        }
        Pixels {
            colour: Image { width: size, height: size, rgba: colour },
            height: Image { width: size, height: size, rgba: surface },
            effects: effects.then(|| Image { width: size, height: size, rgba: fx }),
            rough_map: true,
            metal_map: true,
            found: self.found(),
        }
    }

    /// Whether it's laid out in a pattern or in big pieces (bricks, tiles, planks, a weave,
    /// cobbles, lava's crust), which would be cut through where hexagons taken from different
    /// places meet; fine-grained and cloudy ones (concrete, rust, granite) hide their repeats
    /// that way instead. Ten cells or fewer across a repeat are big enough to see cut.
    pub fn regular(&self) -> bool {
        self.nodes.iter().any(|p| match p.node {
            Node::Waves { .. } | Node::Twill { .. } | Node::Weave { .. } | Node::Truchet { .. } => true,
            Node::Cells { scale, .. } => scale <= 10,
            _ => false,
        })
    }

    /// The maps the output's inputs bring, in words: Transmission only when something feeds it.
    pub(crate) fn found(&self) -> Vec<&'static str> {
        let mut found = vec!["colour", "height", "roughness", "metal"];
        for (j, word) in [(4, "transmission"), (5, "glow"), (6, "sheen"), (7, "subsurface"), (8, "cut-out")] {
            if self.fed(j) {
                found.push(word);
            }
        }
        found
    }

    /// Whether something feeds the output's input `j`.
    pub(crate) fn fed(&self, j: usize) -> bool {
        self.output().is_some_and(|o| self.links.iter().any(|l| l.to == (o, j)))
    }

    /// Whether glow, sheen or subsurface is fed, so the material needs its effects map.
    pub(crate) fn has_effects(&self) -> bool {
        (5..=7).any(|j| self.fed(j))
    }

    /// `f` on every texel of a `size` square, rows shared out over every core: each texel is
    /// worked out on its own, with what it works out kept for the texel's other nodes.
    fn par_texels<T: Send>(&self, out: &mut [T], size: u32, sh: &Shared, f: impl Fn(&Cx, Vec2, &mut T) + Sync) {
        let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16);
        let rows_each = (size as usize).div_ceil(threads);
        std::thread::scope(|scope| {
            for (k, chunk) in out.chunks_mut(rows_each * size as usize).enumerate() {
                let f = &f;
                scope.spawn(move || {
                    let cx = Cx { sh, memo: std::cell::RefCell::new(vec![None; self.nodes.len()]), base: std::cell::Cell::new(Vec2::NAN) };
                    for (i, t) in chunk.iter_mut().enumerate() {
                        let texel = k * rows_each * size as usize + i;
                        let (x, y) = (texel % size as usize, texel / size as usize);
                        let p = Vec2::new((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32);
                        cx.base.set(p);
                        cx.memo.borrow_mut().iter_mut().for_each(|m| *m = None);
                        f(&cx, p, t);
                    }
                });
            }
        });
    }

    fn input(&self, node: usize, input: usize, p: Vec2, cx: &Cx, depth: u32) -> Val {
        match self.links.iter().find(|l| l.to == (node, input)) {
            Some(l) if depth < 64 => self.eval(l.from.0, l.from.1, p, cx, depth + 1),
            _ => self.nodes[node].node.default_input(input),
        }
    }

    /// One output of a node at `p`. At the texel being drawn, a node's outputs are worked out
    /// once and kept, however many nodes read them.
    fn eval(&self, node: usize, out: usize, p: Vec2, cx: &Cx, depth: u32) -> Val {
        if p != cx.base.get() {
            return self.eval_raw(node, out, p, cx, depth);
        }
        if let Some(all) = cx.memo.borrow()[node] {
            return all[out];
        }
        let count = self.nodes[node].node.outputs().len();
        let mut all = [Val::V(0.0); 4];
        match &self.nodes[node].node {
            Node::Weather { .. } | Node::Finish { .. } => all = self.surface(node, p, cx, depth),
            _ => {
                for (k, v) in all.iter_mut().enumerate().take(count) {
                    *v = self.eval_raw(node, k, p, cx, depth);
                }
            }
        }
        cx.memo.borrow_mut()[node] = Some(all);
        all[out]
    }

    /// A Weather or Finish node's four outputs at `p`.
    fn surface(&self, node: usize, p: Vec2, cx: &Cx, depth: u32) -> [Val; 4] {
        let input = |i: usize| self.input(node, i, p, cx, depth);
        let (c, r, m, h) = (input(0).colour(), input(1).value(), input(2).value(), input(3).value());
        // Without a Soften plugged in, the height round it is its own.
        let soft = if self.links.iter().any(|l| l.to == (node, 4)) { input(4).value() } else { h };
        let (c, r, m, h) = match &self.nodes[node].node {
            Node::Weather { rules, seed, age, wear } => crate::materials::weather_values(rules, *seed, c, r, m, h, p, soft, *age, *wear),
            Node::Finish { seed } => crate::materials::finish_values(*seed, c, r, m, h, p, soft),
            _ => (c, r, m, h),
        };
        [Val::C(c), Val::V(r), Val::V(m), Val::V(h)]
    }

    fn eval_raw(&self, node: usize, out: usize, p: Vec2, cx: &Cx, depth: u32) -> Val {
        let input = |i: usize| self.input(node, i, p, cx, depth);
        // An input read somewhere else, for nodes that move or soften what comes in.
        let input_at = |i: usize, q: Vec2| self.input(node, i, Vec2::new(q.x.rem_euclid(1.0), q.y.rem_euclid(1.0)), cx, depth);
        match &self.nodes[node].node {
            Node::Output => Val::V(0.0),
            Node::Colour(c) => Val::C(c.map(|v| v as f32 / 255.0)),
            Node::Value(v) => Val::V(*v),
            Node::Noise { scale, detail, seed } => Val::V(fbm(p.x, p.y, (*scale).max(1) as i32, (*detail).clamp(1, 8), *seed)),
            Node::Pattern(_) | Node::Material(_) => {
                let Some(px) = &cx.sh.sources[node] else { return Val::V(0.0) };
                let n = px.colour.width as usize;
                let (x, y) = (((p.x * n as f32) as usize).min(n - 1), ((p.y * n as f32) as usize).min(n - 1));
                let at = |img: &Image, k: usize| img.rgba[(y * n + x) * 4 + k] as f32 / 255.0;
                let pattern = matches!(self.nodes[node].node, Node::Pattern(_));
                match (pattern, out) {
                    (_, 0) => Val::C([at(&px.colour, 0), at(&px.colour, 1), at(&px.colour, 2)]),
                    // Patterns: height, then roughness. Materials: roughness, metal, height.
                    (true, 1) => Val::V(at(&px.height, 0)),
                    (true, _) => Val::V(at(&px.height, 1)),
                    (false, 1) => Val::V(at(&px.height, 1)),
                    (false, 2) => Val::V(at(&px.height, 2)),
                    (false, _) => Val::V(at(&px.height, 0)),
                }
            }
            Node::Mix => {
                let (a, b, f) = (input(0).colour(), input(1).colour(), input(2).value().clamp(0.0, 1.0));
                Val::C([0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * f))
            }
            Node::Levels { low, high, mid } => Val::V(((input(0).value() - low) / (high - low).max(1e-4)).clamp(0.0, 1.0).powf(1.0 / mid.max(0.05))),
            Node::Invert => Val::V(1.0 - input(0).value()),
            Node::Voronoi { scale, seed } => {
                let (f1, f2, id) = cells(p, (*scale).max(1) as i32, *seed);
                Val::V(match out {
                    0 => (f1 * 1.4).min(1.0),
                    1 => ((f2 - f1) * 3.0).min(1.0),
                    _ => id,
                })
            }
            Node::Blend(mode) => {
                let (a, b, f) = (input(0).colour(), input(1).colour(), input(2).value().clamp(0.0, 1.0));
                Val::C([0, 1, 2].map(|k| a[k] + (mode.apply(a[k], b[k]) - a[k]) * f))
            }
            Node::Warp { amount } => {
                // The slope of By, from a step either side.
                // Measured over a wide step, so it follows By's shape rather than its grain.
                let e = 1.0 / 48.0;
                let by = |q: Vec2| input_at(1, q).value();
                let slope = Vec2::new(by(p + Vec2::X * e) - by(p - Vec2::X * e), by(p + Vec2::Y * e) - by(p - Vec2::Y * e)) / (2.0 * e);
                input_at(0, p - slope * *amount * 0.01)
            }
            Node::Blur { radius } => {
                // Twelve samples round two rings and the middle.
                let mut sum = input(0).colour();
                let mut n = 1.0;
                for ring in [0.5f32, 1.0] {
                    for k in 0..6 {
                        let a = (k as f32 + ring) / 6.0 * std::f32::consts::TAU;
                        let c = input_at(0, p + Vec2::from_angle(a) * *radius * ring).colour();
                        sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
                        n += 1.0;
                    }
                }
                Val::C(sum.map(|v| v / n))
            }
            Node::Colourise { dark, light } => {
                let t = input(0).value().clamp(0.0, 1.0);
                Val::C([0, 1, 2].map(|k| (dark[k] as f32 + (light[k] as f32 - dark[k] as f32) * t) / 255.0))
            }
            Node::Scatter { count, size, jitter, seed } => {
                // The cell this point is in and its neighbours: each holds one copy, the last
                // drawn (the brightest) wins where they overlap.
                let n = (*count).max(1) as i32;
                let q = p * n as f32;
                let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
                let mut best: Option<[f32; 3]> = None;
                let mut best_v = -1.0f32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (cx, cy) = (ix + dx, iy + dy);
                        let (wx, wy) = (cx.rem_euclid(n), cy.rem_euclid(n));
                        let h = |k: u32| crate::brush_texture::hash(wx, wy, seed.wrapping_add(k));
                        let centre = Vec2::new(cx as f32 + 0.5 + (h(0) - 0.5) * *jitter, cy as f32 + 0.5 + (h(1) - 0.5) * *jitter);
                        let scale = (*size * (1.0 - 0.5 * *jitter * h(2))).max(0.02);
                        let turn = Vec2::from_angle(-h(3) * std::f32::consts::TAU * *jitter);
                        let local = turn.rotate(q - centre) / scale;
                        if local.x.abs() > 0.5 || local.y.abs() > 0.5 {
                            continue;
                        }
                        let c = input_at(0, local + Vec2::splat(0.5)).colour();
                        let v = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                        if v > best_v {
                            (best, best_v) = (Some(c), v);
                        }
                    }
                }
                Val::C(best.unwrap_or([0.0; 3]))
            }
            Node::Streaks { scale, stretch, angle, seed } => {
                // Noise with long cells along a direction and short ones across it. The
                // direction is snapped to a small whole-number slope, so it still tiles.
                let (dir, n) = streak_axis(*angle);
                let along = p.dot(dir) * n;
                let across = p.dot(Vec2::new(-dir.y, dir.x)) * n;
                let (pa, pc) = ((*scale).max(1) as i32, ((*scale).max(1) as f32 * stretch.max(1.0)).round() as i32);
                let mut v = 0.0;
                let (mut amp, mut total) = (0.5, 0.0);
                for o in 0..4u32 {
                    let k = 1 << o;
                    v += noise2(along.rem_euclid(1.0) * (pa * k) as f32, across.rem_euclid(1.0) * (pc * k) as f32, pa * k, pc * k, seed.wrapping_add(o)) * amp;
                    total += amp;
                    amp *= 0.5;
                }
                Val::V(v / total)
            }
            Node::Scratches { count, length, seed } => {
                // Short straight lines, mostly one way, a few across; brightest where deepest.
                let mut v = 0.0f32;
                for k in 0..(*count).min(400) as i32 {
                    let h = |j: u32| crate::brush_texture::hash(k, 7, seed.wrapping_add(j));
                    let a = if h(0) < 0.85 { 0.25 + 0.3 * (h(1) - 0.5) } else { h(1) * std::f32::consts::PI };
                    let half = length * (0.4 + 0.6 * h(2)) * 0.5;
                    let c = Vec2::new(h(3), h(4));
                    // The nearest copy round the tiling square.
                    let mut d = Vec2::new((p.x - c.x + 0.5).rem_euclid(1.0) - 0.5, (p.y - c.y + 0.5).rem_euclid(1.0) - 0.5);
                    let dir = Vec2::from_angle(a);
                    let t = d.dot(dir).clamp(-half, half);
                    d -= dir * t;
                    let w = 0.0015 + 0.002 * h(5);
                    let fade = 1.0 - (t / half.max(1e-4)).abs().powi(4);
                    v = v.max((1.0 - d.length() / w).clamp(0.0, 1.0) * fade * (0.5 + 0.5 * h(6)));
                }
                Val::V(v)
            }
            Node::Emboss { strength } => {
                let e = 1.0 / 512.0;
                let h = |q: Vec2| input_at(0, q).value();
                let slope = Vec2::new(h(p + Vec2::X * e) - h(p - Vec2::X * e), h(p + Vec2::Y * e) - h(p - Vec2::Y * e)) / (2.0 * e);
                // Lit from the top left.
                Val::V((0.5 - (slope.x + slope.y) * 0.004 * strength).clamp(0.0, 1.0))
            }
            Node::NormalMap { strength } => {
                let e = 1.0 / 512.0;
                let h = |q: Vec2| input_at(0, q).value();
                let slope = Vec2::new(h(p + Vec2::X * e) - h(p - Vec2::X * e), h(p + Vec2::Y * e) - h(p - Vec2::Y * e)) / (2.0 * e);
                // Umber's v runs down the picture; an OpenGL normal map's green runs up.
                let n = glam::Vec3::new(-slope.x * 0.04 * strength, slope.y * 0.04 * strength, 1.0).normalize();
                Val::C([n.x * 0.5 + 0.5, n.y * 0.5 + 0.5, n.z * 0.5 + 0.5])
            }
            Node::Weave { count, seed } => {
                // Warp threads run down, weft across; in each square one of them is on top,
                // taking turns like a chequerboard, so each thread bows over one and under the
                // next.
                let n = (*count).max(1) as i32;
                let q = p * n as f32;
                let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
                let (fx, fy) = (q.x - ix as f32, q.y - iy as f32);
                let warp_top = (ix + iy).rem_euclid(2) == 0;
                // Round across a thread, with a little gap between neighbours.
                let round = |a: f32, thick: f32| {
                    let t = ((a - 0.5).abs() * 2.0 / (0.82 + 0.1 * thick)).min(1.0);
                    (1.0 - t * t).sqrt()
                };
                let pi = std::f32::consts::PI;
                let thick = |k: i32, salt: u32| crate::brush_texture::hash(k.rem_euclid(n), 3, seed.wrapping_add(salt));
                let bow = |top: bool, along: f32| if top { 0.55 + 0.45 * (pi * along).sin() } else { 0.55 - 0.35 * (pi * along).sin() };
                let warp = round(fx, thick(ix, 0)) * bow(warp_top, fy);
                let weft = round(fy, thick(iy, 1)) * bow(!warp_top, fx);
                if out == 0 {
                    Val::V(warp.max(weft))
                } else {
                    // Which thread shows (dark warp, light weft), each a touch different.
                    Val::V(if warp >= weft { 0.25 + 0.1 * thick(ix, 2) } else { 0.75 - 0.1 * thick(iy, 3) })
                }
            }
            Node::Truchet { count, width, seed } => {
                // Each square holds two quarter circles round opposite corners, one way or the
                // other at random; neighbours' arcs meet at the middles of the sides.
                let n = (*count).max(1) as i32;
                let q = p * n as f32;
                let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
                let mut f = Vec2::new(q.x - ix as f32, q.y - iy as f32);
                if crate::brush_texture::hash(ix.rem_euclid(n), iy.rem_euclid(n), *seed) < 0.5 {
                    f.x = 1.0 - f.x;
                }
                let d = (f.length() - 0.5).abs().min(((f - Vec2::ONE).length() - 0.5).abs());
                let w = width.max(0.01) * 0.5;
                let t = (1.0 - d / w).clamp(0.0, 1.0);
                // Rounded across, like a tube.
                Val::V((t * (2.0 - t)).sqrt())
            }
            Node::Fibres { count, length, seed } => {
                // Long thin strands, soft across, laid over each other; mostly along one way
                // and bent a little.
                let mut v = 0.0f32;
                for k in 0..(*count).min(400) as i32 {
                    let h = |j: u32| crate::brush_texture::hash(k, 11, seed.wrapping_add(j));
                    let a = 0.15 * (h(0) - 0.5);
                    let half = length * (0.5 + 0.5 * h(1)) * 0.5;
                    let c = Vec2::new(h(2), h(3));
                    let d = Vec2::new((p.x - c.x + 0.5).rem_euclid(1.0) - 0.5, (p.y - c.y + 0.5).rem_euclid(1.0) - 0.5);
                    let dir = Vec2::from_angle(a);
                    let along = d.dot(dir);
                    if along.abs() > half {
                        continue;
                    }
                    let s = along / half.max(1e-4);
                    let bend = (h(4) - 0.5) * 0.03 * (1.0 - s * s);
                    let across = d.dot(Vec2::new(-dir.y, dir.x)) - bend;
                    let w = 0.002 + 0.004 * h(5);
                    let fade = 1.0 - s.abs().powi(3);
                    v += (-(across / w).powi(2)).exp() * fade * (0.3 + 0.4 * h(6));
                }
                Val::V(v.min(1.0))
            }
            Node::SlopeBlur { length } => {
                // Step downhill on By a few times, averaging In along the way.
                let by = |q: Vec2| input_at(1, q).value();
                let e = 1.0 / 256.0;
                let mut at = p;
                let mut sum = input(0).colour();
                let mut n = 1.0;
                for _ in 0..8 {
                    let slope = Vec2::new(by(at + Vec2::X * e) - by(at - Vec2::X * e), by(at + Vec2::Y * e) - by(at - Vec2::Y * e));
                    if slope.length_squared() < 1e-10 {
                        break;
                    }
                    // Uphill from here, so this point gathers what runs down onto it.
                    at += slope.normalize() * *length / 8.0;
                    let c = input_at(0, at).colour();
                    sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
                    n += 1.0;
                }
                Val::C(sum.map(|v| v / n))
            }
            Node::Edges { width } => {
                // The biggest difference between here and the points round a small circle.
                let here = input(0).value();
                let mut most = 0.0f32;
                for k in 0..8 {
                    let a = k as f32 / 8.0 * std::f32::consts::TAU;
                    most = most.max((input_at(0, p + Vec2::from_angle(a) * width.max(0.001)).value() - here).abs());
                }
                Val::V((most * 4.0).min(1.0))
            }
            Node::Maths { op, .. } => Val::V(op.apply(input(0).value(), input(1).value())),
            Node::Smoothstep { from, to } => Val::V(crate::brush_texture::smoothstep(*from, *to, input(0).value())),
            Node::Sum { base, weights } => Val::V((0..6).fold(*base, |sum, k| sum + weights[k] * input(k).value())),
            Node::Lines { cells, wobble, seed, turn } => {
                let q = Vec2::new(turn[0] * p.x + turn[1] * p.y, turn[2] * p.x + turn[3] * p.y + input(0).value());
                let c = (*cells).max(1) as i32;
                let wob = wobble * fbm(q.x, q.y, 4, 2, seed.wrapping_add(1));
                Val::V(noise2(0.5, (q.y + wob).rem_euclid(1.0) * c as f32, c, c, *seed))
            }
            Node::Cells { scale, seed } => {
                let (f1, f2, id) = cells(p + Vec2::new(input(0).value(), input(1).value()), (*scale).max(1) as i32, *seed);
                Val::V(match out {
                    0 => f1,
                    1 => f2 - f1,
                    _ => id,
                })
            }
            Node::Waves { ramp, across, down } => {
                let phase = across * p.x + down * p.y + input(0).value();
                Val::V(if *ramp { phase - phase.floor() } else { 0.5 + 0.5 * (phase * std::f32::consts::TAU).sin() })
            }
            Node::Twill { count, over, under, flip, seed } => {
                let n = (*count).max(1) as f32;
                let (u, v) = (p.x * n, p.y * n);
                let (ui, vi) = (u.floor() as i32, v.floor() as i32);
                let period = ((*over + *under).max(1)) as i32;
                let d = if *flip { ui + vi } else { ui - vi };
                let up = d.rem_euclid(period) < (*over as i32);
                let across = if up { u - u.floor() } else { v - v.floor() };
                Val::V(match out {
                    0 => up as u8 as f32,
                    1 => (across * std::f32::consts::PI).sin(),
                    2 => crate::brush_texture::hash(ui, if up { 0 } else { vi }, *seed),
                    _ => (across * std::f32::consts::TAU).sin().abs(),
                })
            }
            Node::Soften { .. } => match &cx.sh.softs[node] {
                Some(grid) => {
                    let n = cx.sh.size;
                    let (x, y) = (((p.x * n as f32) as usize).min(n - 1), ((p.y * n as f32) as usize).min(n - 1));
                    Val::V(grid[y * n + x])
                }
                None => Val::V(input(0).value()),
            },
            Node::Weather { .. } | Node::Finish { .. } => self.surface(node, p, cx, depth)[out],
            Node::HeightBlend { contrast } => {
                let (ha, hb) = (input(1).value(), input(3).value());
                let c = contrast.max(0.005);
                let t = ((hb - ha) / c * 0.5 + 0.5).clamp(0.0, 1.0);
                let t = t * t * (3.0 - 2.0 * t);
                if out == 0 {
                    let (a, b) = (input(0).colour(), input(2).colour());
                    Val::C([0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t))
                } else {
                    Val::V(ha + (hb - ha) * t)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starting_graph_renders_and_mixes() {
        let g = Graph::default();
        let px = g.render(64);
        assert_eq!(px.colour.width, 64);
        // Brass shows somewhere, and the dark colour somewhere else.
        let reds: Vec<u8> = px.colour.rgba.chunks_exact(4).map(|c| c[0]).collect();
        assert!(reds.iter().any(|&r| r > 150) && reds.iter().any(|&r| r < 80), "both ends of the mix show");
    }

    #[test]
    fn links_never_make_loops_and_removing_keeps_them_straight() {
        let mut g = Graph::default();
        // Levels (3) feeds Mix (4); plugging Mix back into Levels would loop.
        assert!(!g.connect((4, 0), (3, 0)));
        let before = g.links.len();
        g.remove(2);
        assert!(g.links.len() < before);
        assert!(g.links.iter().all(|l| l.from.0 < g.nodes.len() && l.to.0 < g.nodes.len()));
        let out = g.output().unwrap();
        g.remove(out);
        assert!(g.output().is_some(), "the output stays");
    }

    /// The output's Transmission socket rides in the surface's alpha (how solid it is), draws
    /// the same on the CPU and the GPU, says so in what the graph brings, and leaves a graph
    /// without it opaque.
    #[test]
    fn the_output_can_be_see_through() {
        let mut g = Graph::default();
        let px = g.render(32);
        assert!(px.height.rgba.chunks_exact(4).all(|p| p[3] == 255), "opaque with nothing plugged in");
        assert!(!px.found.contains(&"transmission"));
        assert!(!px.has_transmission());

        let value = g.nodes.len();
        g.nodes.push(Placed { node: Node::Value(0.75), at: [0.0; 2] });
        let out = g.output().unwrap();
        assert!(g.connect((value, 0), (out, 4)));
        let px = g.render(32);
        assert!(px.found.contains(&"transmission"));
        assert!(px.has_transmission());
        assert!(px.height.rgba.chunks_exact(4).all(|p| p[3].abs_diff(64) <= 1), "three quarters through leaves a quarter solid");
        let shader = g.write_godot_shader(&std::env::temp_dir().join(format!("umber-see-through-{}", std::process::id())), "Glass").unwrap();
        let text = std::fs::read_to_string(shader.iter().find(|f| f.extension().is_some_and(|e| e == "gdshader")).unwrap()).unwrap();
        assert!(text.contains("ALPHA = 1.0 - clamp("), "{text}");
    }

    /// Glow, sheen and subsurface ride in an effects map only a graph that feeds one of them
    /// has; the cut-out rides in the colour's alpha, solid with nothing plugged in. The Godot
    /// shader gets emission, rim, subsurface and a sharp alpha for them.
    #[test]
    fn the_output_glows_shines_lets_light_in_and_cuts_out() {
        let mut g = Graph::default();
        let px = g.render(16);
        assert!(px.effects.is_none(), "no effects map with nothing plugged in");
        assert!(px.colour.rgba.chunks_exact(4).all(|p| p[3] == 255), "solid with nothing plugged in");
        let out = g.output().unwrap();
        for (j, v) in [(5, 0.5), (6, 0.25), (7, 0.75), (8, 0.0)] {
            let n = g.nodes.len();
            g.nodes.push(Placed { node: Node::Value(v), at: [0.0; 2] });
            assert!(g.connect((n, 0), (out, j)));
        }
        let px = g.render(16);
        for w in ["glow", "sheen", "subsurface", "cut-out"] {
            assert!(px.found.contains(&w), "{w} is in what the graph brings");
        }
        assert_eq!(px.maps_of_effects(), [true; 4]);
        let fx = px.effects.as_ref().expect("an effects map");
        assert!(fx.rgba.chunks_exact(4).all(|p| p[0].abs_diff(128) <= 1 && p[1].abs_diff(64) <= 1 && p[2].abs_diff(191) <= 1), "glow, sheen, subsurface");
        assert!(px.colour.rgba.chunks_exact(4).all(|p| p[3] == 0), "cut right out");
        let dir = std::env::temp_dir().join(format!("umber-effects-{}", std::process::id()));
        let shader = g.write_godot_shader(&dir, "Ember").unwrap();
        let text = std::fs::read_to_string(shader.iter().find(|f| f.extension().is_some_and(|e| e == "gdshader")).unwrap()).unwrap();
        for line in ["EMISSION = ", "RIM = ", "SSS_STRENGTH = ", "ALPHA_SCISSOR_THRESHOLD = 0.5;"] {
            assert!(text.contains(line), "{line} in {text}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

// ---------------------------------------------------------------- Godot shader

/// Tidy names for files and shader identifiers.
fn ident(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    s.trim_matches('_').to_owned()
}

impl Graph {
    /// Write the graph as a Godot 4 shader into `dir`: `<name>.gdshader` redoes the mixes,
    /// levels and inverts in the shader, with the colours, values and levels as uniforms to
    /// change in Godot, and each noise, pattern and material as a small PNG it samples.
    /// `<name>.tres` is a ShaderMaterial wired to them. Returns the files written.
    pub fn write_godot_shader(&self, dir: &std::path::Path, name: &str) -> anyhow::Result<Vec<std::path::PathBuf>> {
        use std::fmt::Write as _;
        std::fs::create_dir_all(dir)?;
        let base = ident(name);
        let out = self.output().ok_or_else(|| anyhow::anyhow!("the graph has no output"))?;
        let mut files = Vec::new();
        let mut uniforms = String::new();
        let mut body = String::new();
        let mut tres_params = String::new();
        let mut tres_ext = String::new();
        let mut ext_id = 1;
        let mut done = vec![false; self.nodes.len()];
        // Each node's outputs become shader variables, in an order where inputs come first.
        fn visit(g: &Graph, n: usize, done: &mut Vec<bool>, order: &mut Vec<usize>) {
            if done[n] {
                return;
            }
            done[n] = true;
            for l in g.links.iter().filter(|l| l.to.0 == n) {
                visit(g, l.from.0, done, order);
            }
            order.push(n);
        }
        let mut order = Vec::new();
        visit(self, out, &mut done, &mut order);
        // A graph with a lot of nodes the shader can't redo (a starter material's, say) goes
        // as one baked texture set instead of a picture for each.
        let heavy = order.iter().filter(|&&n| !matches!(self.nodes[n].node, Node::Output | Node::Colour(_) | Node::Value(_) | Node::Mix | Node::Levels { .. } | Node::Invert | Node::Blend(_) | Node::Colourise { .. } | Node::HeightBlend { .. } | Node::Maths { .. } | Node::Smoothstep { .. } | Node::Sum { .. })).count();
        if heavy > 8 {
            return self.write_baked_shader(dir, &base);
        }
        let input = |n: usize, i: usize, want: Kind| -> String {
            match self.links.iter().find(|l| l.to == (n, i)) {
                Some(l) => {
                    let have = self.nodes[l.from.0].node.outputs()[l.from.1].1;
                    let v = format!("n{}_{}", l.from.0, l.from.1);
                    match (have, want) {
                        (Kind::Colour, Kind::Value) => format!("dot({v}, vec3(0.2126, 0.7152, 0.0722))"),
                        (Kind::Value, Kind::Colour) => format!("vec3({v})"),
                        _ => v,
                    }
                }
                None => match self.nodes[n].node.default_input(i) {
                    Val::C(c) => format!("vec3({:.3}, {:.3}, {:.3})", c[0], c[1], c[2]),
                    Val::V(v) => format!("{v:.3}"),
                },
            }
        };
        for &n in &order {
            let node = &self.nodes[n].node;
            match node {
                Node::Output => {}
                Node::Colour(c) => {
                    let _ = writeln!(uniforms, "uniform vec3 colour_{n} : source_color = vec3({:.3}, {:.3}, {:.3});", c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
                    let _ = writeln!(body, "\tvec3 n{n}_0 = colour_{n};");
                }
                Node::Value(v) => {
                    let _ = writeln!(uniforms, "uniform float value_{n} : hint_range(0.0, 1.0) = {v:.3};");
                    let _ = writeln!(body, "\tfloat n{n}_0 = value_{n};");
                }
                Node::Noise { .. } | Node::Pattern(_) | Node::Material(_) => {
                    // The node drawn into a small tiling image, sampled in place.
                    let size = 512;
                    let sub = Graph { nodes: vec![Placed { node: node.clone(), at: [0.0; 2] }, Placed { node: Node::Output, at: [0.0; 2] }], links: Vec::new() };
                    let mut sub = sub;
                    for (k, _) in node.outputs().iter().enumerate() {
                        let to = match (node, k) {
                            (Node::Noise { .. }, _) => 0,
                            (Node::Pattern(_), 0) | (Node::Material(_), 0) => 0,
                            (Node::Pattern(_), 1) => 3,
                            (Node::Pattern(_), _) => 1,
                            (Node::Material(_), 1) => 1,
                            (Node::Material(_), 2) => 2,
                            (Node::Material(_), _) => 3,
                            _ => continue,
                        };
                        sub.links.push(Link { from: (0, k), to: (1, to) });
                    }
                    let px = sub.render(size);
                    let colour_file = format!("{base}_{n}_colour.png");
                    let surface_file = format!("{base}_{n}_surface.png");
                    image::RgbaImage::from_raw(size, size, px.colour.rgba.clone()).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&colour_file))?;
                    image::RgbaImage::from_raw(size, size, px.height.rgba.clone()).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&surface_file))?;
                    files.push(dir.join(&colour_file));
                    files.push(dir.join(&surface_file));
                    let _ = writeln!(uniforms, "uniform sampler2D colour_tex_{n} : source_color, repeat_enable, filter_linear_mipmap;");
                    let _ = writeln!(uniforms, "uniform sampler2D surface_tex_{n} : repeat_enable, filter_linear_mipmap;");
                    let _ = writeln!(body, "\tvec3 c{n} = texture(colour_tex_{n}, uv).rgb;\n\tvec3 s{n} = texture(surface_tex_{n}, uv).rgb;");
                    // Surface images hold height, roughness, metal in red, green, blue.
                    match node {
                        Node::Noise { .. } => {
                            let _ = writeln!(body, "\tfloat n{n}_0 = c{n}.r;");
                        }
                        Node::Pattern(_) => {
                            let _ = writeln!(body, "\tvec3 n{n}_0 = c{n};\n\tfloat n{n}_1 = s{n}.r;\n\tfloat n{n}_2 = s{n}.g;");
                        }
                        _ => {
                            let _ = writeln!(body, "\tvec3 n{n}_0 = c{n};\n\tfloat n{n}_1 = s{n}.g;\n\tfloat n{n}_2 = s{n}.b;\n\tfloat n{n}_3 = s{n}.r;");
                        }
                    }
                    for (param, file) in [(format!("colour_tex_{n}"), &colour_file), (format!("surface_tex_{n}"), &surface_file)] {
                        let _ = writeln!(tres_ext, "[ext_resource type=\"Texture2D\" path=\"{file}\" id=\"{ext_id}\"]");
                        let _ = writeln!(tres_params, "shader_parameter/{param} = ExtResource(\"{ext_id}\")");
                        ext_id += 1;
                    }
                }
                Node::Mix => {
                    let _ = writeln!(body, "\tvec3 n{n}_0 = mix({}, {}, clamp({}, 0.0, 1.0));", input(n, 0, Kind::Colour), input(n, 1, Kind::Colour), input(n, 2, Kind::Value));
                }
                Node::Levels { low, high, mid } => {
                    let _ = writeln!(uniforms, "uniform float low_{n} : hint_range(0.0, 1.0) = {low:.3};\nuniform float high_{n} : hint_range(0.0, 1.0) = {high:.3};\nuniform float mid_{n} : hint_range(0.2, 5.0) = {mid:.3};");
                    let _ = writeln!(body, "\tfloat n{n}_0 = pow(clamp(({} - low_{n}) / max(high_{n} - low_{n}, 0.0001), 0.0, 1.0), 1.0 / max(mid_{n}, 0.05));", input(n, 0, Kind::Value));
                }
                Node::Invert => {
                    let _ = writeln!(body, "\tfloat n{n}_0 = 1.0 - {};", input(n, 0, Kind::Value));
                }
                Node::Blend(mode) => {
                    let (a, b) = (format!("({})", input(n, 0, Kind::Colour)), format!("({})", input(n, 1, Kind::Colour)));
                    let _ = writeln!(body, "\tvec3 n{n}_0 = mix({a}, {}, clamp({}, 0.0, 1.0));", mode.glsl(&a, &b), input(n, 2, Kind::Value));
                }
                Node::Colourise { dark, light } => {
                    let f = |c: &[u8; 3]| format!("vec3({:.3}, {:.3}, {:.3})", c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
                    let _ = writeln!(uniforms, "uniform vec3 dark_{n} : source_color = {};\nuniform vec3 light_{n} : source_color = {};", f(dark), f(light));
                    let _ = writeln!(body, "\tvec3 n{n}_0 = mix(dark_{n}, light_{n}, clamp({}, 0.0, 1.0));", input(n, 0, Kind::Value));
                }
                Node::HeightBlend { contrast } => {
                    let _ = writeln!(uniforms, "uniform float contrast_{n} : hint_range(0.0, 1.0) = {contrast:.3};");
                    let (ha, hb) = (input(n, 1, Kind::Value), input(n, 3, Kind::Value));
                    let _ = writeln!(body, "\tfloat t{n} = smoothstep(0.0, 1.0, clamp(({hb} - {ha}) / max(contrast_{n}, 0.005) * 0.5 + 0.5, 0.0, 1.0));");
                    let _ = writeln!(body, "\tvec3 n{n}_0 = mix({}, {}, t{n});\n\tfloat n{n}_1 = mix({ha}, {hb}, t{n});", input(n, 0, Kind::Colour), input(n, 2, Kind::Colour));
                }
                Node::Maths { op, b } => {
                    let _ = writeln!(uniforms, "uniform float b_{n} = {b:.3};");
                    let bb = if self.links.iter().any(|l| l.to == (n, 1)) { input(n, 1, Kind::Value) } else { format!("b_{n}") };
                    let glsl = op.wgsl(&input(n, 0, Kind::Value), &bb).replace("hash(i32(floor(", "hash_(int(floor(").replace("u32(max(", "uint(max(").replace("select(0.0, 1.0, ", "step_(");
                    let _ = writeln!(body, "\tfloat n{n}_0 = {glsl};");
                }
                Node::Smoothstep { from, to } => {
                    let _ = writeln!(body, "\tfloat n{n}_0 = smoothstep_({from:.4}, {to:.4}, {});", input(n, 0, Kind::Value));
                }
                Node::Sum { base: b, weights } => {
                    let terms: String = (0..6).filter(|&k| weights[k] != 0.0).map(|k| format!(" + {:.4} * {}", weights[k], input(n, k, Kind::Value))).collect();
                    let _ = writeln!(body, "\tfloat n{n}_0 = {b:.4}{terms};");
                }
                Node::Voronoi { .. }
                | Node::Lines { .. }
                | Node::Cells { .. }
                | Node::Waves { .. }
                | Node::Twill { .. }
                | Node::Soften { .. }
                | Node::Weather { .. }
                | Node::Finish { .. }
                | Node::Warp { .. }
                | Node::Blur { .. }
                | Node::Scatter { .. }
                | Node::Streaks { .. }
                | Node::Scratches { .. }
                | Node::Emboss { .. }
                | Node::NormalMap { .. }
                | Node::Weave { .. }
                | Node::Truchet { .. }
                | Node::Fibres { .. }
                | Node::SlopeBlur { .. }
                | Node::Edges { .. } => {
                    // Everything feeding it drawn into a small tiling image with it, sampled in place.
                    let size = 512;
                    let mut sub = self.clone();
                    sub.links.retain(|l| l.to.0 != out);
                    let outputs = node.outputs();
                    for (k, _) in outputs.iter().enumerate() {
                        let to = k.min(3);
                        sub.links.push(Link { from: (n, k), to: (out, to) });
                    }
                    let px = sub.render(size);
                    let file = format!("{base}_{n}.png");
                    let surface_file = format!("{base}_{n}_surface.png");
                    image::RgbaImage::from_raw(size, size, px.colour.rgba.clone()).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&file))?;
                    image::RgbaImage::from_raw(size, size, px.height.rgba.clone()).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&surface_file))?;
                    files.push(dir.join(&file));
                    files.push(dir.join(&surface_file));
                    let _ = writeln!(uniforms, "uniform sampler2D baked_{n} : source_color, repeat_enable, filter_linear_mipmap;\nuniform sampler2D baked_surface_{n} : repeat_enable, filter_linear_mipmap;");
                    // The first value in the colour picture's red, then roughness, metal and height
                    // from the surface picture.
                    for (k, (_, kind)) in outputs.iter().enumerate() {
                        let read = match (kind, k) {
                            (Kind::Colour, _) => "vec3 n{n}_{k} = texture(baked_{n}, uv).rgb;",
                            (_, 0) => "float n{n}_{k} = texture(baked_{n}, uv).r;",
                            (_, 1) => "float n{n}_{k} = texture(baked_surface_{n}, uv).g;",
                            (_, 2) => "float n{n}_{k} = texture(baked_surface_{n}, uv).b;",
                            _ => "float n{n}_{k} = texture(baked_surface_{n}, uv).r;",
                        };
                        let _ = writeln!(body, "\t{}", read.replace("{n}", &n.to_string()).replace("{k}", &k.to_string()));
                    }
                    for (param, f) in [(format!("baked_{n}"), &file), (format!("baked_surface_{n}"), &surface_file)] {
                        let _ = writeln!(tres_ext, "[ext_resource type=\"Texture2D\" path=\"{f}\" id=\"{ext_id}\"]");
                        let _ = writeln!(tres_params, "shader_parameter/{param} = ExtResource(\"{ext_id}\")");
                        ext_id += 1;
                    }
                }
            }
        }
        let shader = format!(
            "// Made in Umber from a material graph. The colours, values and levels are uniforms:\n// change them in the material's Shader Parameters.\nshader_type spatial;\n\nuniform vec2 tiling = vec2(1.0);\n{uniforms}\nfloat smoothstep_(float e0, float e1, float x) {{\n\tfloat t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);\n\treturn t * t * (3.0 - 2.0 * t);\n}}\n\nfloat step_(bool c) {{\n\treturn c ? 1.0 : 0.0;\n}}\n\nfloat hash_(int x, int y, uint seed) {{\n\tuint h = (uint(x) * 0x27d4eb2du) ^ (uint(y) * 0x165667b1u) ^ (seed * 0x9e3779b9u);\n\th = (h ^ (h >> 15u)) * 0x85ebca6bu;\n\th = (h ^ (h >> 13u)) * 0xc2b2ae35u;\n\th = h ^ (h >> 16u);\n\treturn float(h & 0xffffffu) / 16777215.0;\n}}\n\nvoid fragment() {{\n\tvec2 uv = UV * tiling;\n{body}\tALBEDO = {};\n\tROUGHNESS = clamp({}, 0.0, 1.0);\n\tMETALLIC = clamp({}, 0.0, 1.0);\n{}}}\n",
            input(out, 0, Kind::Colour),
            input(out, 1, Kind::Value),
            input(out, 2, Kind::Value),
            self.godot_extras(&|j| self.fed(j).then(|| input(out, j, Kind::Value)), &input(out, 0, Kind::Colour))
        );
        let shader_file = format!("{base}.gdshader");
        std::fs::write(dir.join(&shader_file), shader)?;
        files.push(dir.join(&shader_file));
        let tres = format!(
            "[gd_resource type=\"ShaderMaterial\" load_steps={} format=3]\n\n[ext_resource type=\"Shader\" path=\"{shader_file}\" id=\"{ext_id}\"]\n{tres_ext}\n[resource]\nshader = ExtResource(\"{ext_id}\")\n{tres_params}",
            ext_id + 1
        );
        let tres_file = format!("{base}.tres");
        std::fs::write(dir.join(&tres_file), tres)?;
        files.push(dir.join(&tres_file));
        Ok(files)
    }
}

impl Graph {
    /// The Godot lines for whichever of transmission, glow, sheen, subsurface and cut-out the
    /// output is fed (`fed` gives each one's expression), after ALBEDO is `albedo`.
    fn godot_extras(&self, fed: &dyn Fn(usize) -> Option<String>, albedo: &str) -> String {
        let mut s = String::new();
        // Where light passes through, the surface lets what's behind show, and a cut-out's holes
        // go: Godot blends by alpha once it's written. A cut-out alone is cut sharp, so it
        // stays in the depth pass.
        match (fed(4), fed(8)) {
            (None, None) => {}
            (Some(t), None) => s += &format!("\tALPHA = 1.0 - clamp({t}, 0.0, 1.0);\n"),
            (None, Some(c)) => s += &format!("\tALPHA = clamp({c}, 0.0, 1.0);\n\tALPHA_SCISSOR_THRESHOLD = 0.5;\n"),
            (Some(t), Some(c)) => s += &format!("\tALPHA = clamp({c}, 0.0, 1.0) * (1.0 - clamp({t}, 0.0, 1.0));\n"),
        }
        // Glow is light of the surface's own colour, as bright as the viewport shows it.
        if let Some(g) = fed(5) {
            s += &format!("\tEMISSION = ({albedo}) * clamp({g}, 0.0, 1.0) * {:.1};\n", crate::export::GLOW_STRENGTH);
        }
        // Sheen as Godot's rim, half tinted by the colour, as the texture-set export has it.
        if let Some(r) = fed(6) {
            s += &format!("\tRIM = clamp({r}, 0.0, 1.0);\n\tRIM_TINT = 0.5;\n");
        }
        if let Some(u) = fed(7) {
            s += &format!("\tSSS_STRENGTH = clamp({u}, 0.0, 1.0);\n");
        }
        s
    }

    /// The whole graph drawn once into a colour picture and a surface picture (height,
    /// roughness and metal), with a Godot 4 shader that reads them: for graphs of more nodes
    /// than a shader can redo, like the starter materials'.
    fn write_baked_shader(&self, dir: &std::path::Path, base: &str) -> anyhow::Result<Vec<std::path::PathBuf>> {
        let size = 1024;
        let px = self.render(size);
        let (colour_file, surface_file) = (format!("{base}_colour.png"), format!("{base}_surface.png"));
        image::RgbaImage::from_raw(size, size, px.colour.rgba).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&colour_file))?;
        image::RgbaImage::from_raw(size, size, px.height.rgba).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&surface_file))?;
        let mut files = vec![colour_file.clone(), surface_file.clone()];
        // Glow, sheen and subsurface in a third picture, when the graph has any.
        let effects_file = format!("{base}_effects.png");
        if let Some(fx) = px.effects {
            image::RgbaImage::from_raw(size, size, fx.rgba).ok_or_else(|| anyhow::anyhow!("image size"))?.save(dir.join(&effects_file))?;
            files.push(effects_file.clone());
        }
        let has_fx = files.len() == 3;
        let read = |j: usize| -> Option<String> {
            self.fed(j).then(|| {
                match j {
                    // How solid it is rides in the surface's alpha, the cut-out in the colour's.
                    4 => "(1.0 - st.a)",
                    5 => "fx.r",
                    6 => "fx.g",
                    7 => "fx.b",
                    _ => "c.a",
                }
                .to_owned()
            })
        };
        let shader = format!(
            "// Made in Umber from a material graph, drawn into pictures: colour, and height,\n// roughness and metal in red, green and blue{}.\nshader_type spatial;\n\nuniform vec2 tiling = vec2(1.0);\nuniform sampler2D colour_tex : source_color, repeat_enable, filter_linear_mipmap;\nuniform sampler2D surface_tex : repeat_enable, filter_linear_mipmap;\n{}\nvoid fragment() {{\n\tvec2 uv = UV * tiling;\n\tvec4 c = texture(colour_tex, uv);\n\tALBEDO = c.rgb;\n\tvec4 st = texture(surface_tex, uv);\n\tROUGHNESS = st.g;\n\tMETALLIC = st.b;\n{}{}}}\n",
            if has_fx { "; then glow, sheen and subsurface" } else { "" },
            if has_fx { "uniform sampler2D effects_tex : repeat_enable, filter_linear_mipmap;\n" } else { "" },
            if has_fx { "\tvec3 fx = texture(effects_tex, uv).rgb;\n" } else { "" },
            self.godot_extras(&read, "c.rgb")
        );
        let shader_file = format!("{base}.gdshader");
        std::fs::write(dir.join(&shader_file), shader)?;
        let mut ext = format!("[ext_resource type=\"Shader\" path=\"{shader_file}\" id=\"1\"]\n");
        let mut params = String::from("shader = ExtResource(\"1\")\n");
        for (k, (f, param)) in files.iter().zip(["colour_tex", "surface_tex", "effects_tex"]).enumerate() {
            ext += &format!("[ext_resource type=\"Texture2D\" path=\"{f}\" id=\"{}\"]\n", k + 2);
            params += &format!("shader_parameter/{param} = ExtResource(\"{}\")\n", k + 2);
        }
        let tres = format!("[gd_resource type=\"ShaderMaterial\" load_steps={} format=3]\n\n{ext}\n[resource]\n{params}", files.len() + 2);
        let tres_file = format!("{base}.tres");
        std::fs::write(dir.join(&tres_file), tres)?;
        files.push(shader_file);
        files.push(tres_file);
        Ok(files.iter().map(|f| dir.join(f)).collect())
    }
}

#[cfg(test)]
mod shader_tests {
    use super::*;

    /// `UMBER_SHADER_DIR=dir cargo test write_shader_for_godot -- --ignored` writes the starting
    /// graph's shader there, to open in Godot.
    #[test]
    #[ignore]
    fn write_shader_for_godot() {
        let Some(dir) = std::env::var_os("UMBER_SHADER_DIR") else { return };
        Graph::default().write_godot_shader(std::path::Path::new(&dir), "Grimy Brass").unwrap();
    }

    #[test]
    fn the_starting_graph_writes_a_shader_and_its_textures() {
        let dir = std::env::temp_dir().join(format!("umber-shader-{}", std::process::id()));
        let files = Graph::default().write_godot_shader(&dir, "Grimy Brass").unwrap();
        let shader = std::fs::read_to_string(dir.join("grimy_brass.gdshader")).unwrap();
        assert!(shader.starts_with("// Made in Umber"));
        assert!(shader.contains("shader_type spatial;"));
        assert!(shader.contains("ALBEDO = n4_0;"), "the output reads the mix: {shader}");
        assert!(shader.contains("uniform float low_3"));
        let tres = std::fs::read_to_string(dir.join("grimy_brass.tres")).unwrap();
        assert!(tres.contains("type=\"ShaderMaterial\""));
        // Brass (colour, surface) and noise (colour, surface), then the shader and material.
        assert_eq!(files.len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Scattered cells that tile, `n` across: distance to the nearest centre and to the next (as
/// fractions of a cell), and a number 0..1 for the nearest.
fn cells(p: Vec2, n: i32, seed: u32) -> (f32, f32, f32) {
    let q = p * n as f32;
    let (ix, iy) = (q.x.floor() as i32, q.y.floor() as i32);
    let (mut f1, mut f2, mut id) = (f32::MAX, f32::MAX, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (ix + dx, iy + dy);
            let (wx, wy) = (cx.rem_euclid(n), cy.rem_euclid(n));
            let h = |k: u32| crate::brush_texture::hash(wx, wy, seed.wrapping_add(k));
            let c = Vec2::new(cx as f32 + 0.1 + 0.8 * h(0), cy as f32 + 0.1 + 0.8 * h(1));
            let d = (q - c).length();
            if d < f1 {
                (f2, f1, id) = (f1, d, h(2));
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    (f1, f2, id)
}

#[cfg(test)]
pub(crate) use new_node_tests::demos;

#[cfg(test)]
mod new_node_tests {
    use super::*;

    fn chain(nodes: Vec<Node>, links: Vec<((usize, usize), (usize, usize))>) -> Graph {
        let mut g = Graph { nodes: nodes.into_iter().map(|node| Placed { node, at: [0.0; 2] }).collect(), links: Vec::new() };
        g.nodes.push(Placed { node: Node::Output, at: [0.0; 2] });
        for (from, to) in links {
            g.links.push(Link { from, to });
        }
        g
    }

    /// Small demo graphs for the new nodes: `UMBER_NODE_SHEET=out.png` draws them side by side,
    /// and `UMBER_SHADER_DIR=dir` writes one using every new node as a Godot shader.
    pub fn demos() -> Vec<(&'static str, Graph)> {
        let out = |n: usize| n; // the output is the last node
        vec![
            ("Voronoi edges, colourised", chain(vec![Node::Voronoi { scale: 8, seed: 3 }, Node::Colourise { dark: [30, 26, 22], light: [200, 170, 120] }], vec![((0, 1), (1, 0)), ((1, 0), (out(2), 0)), ((0, 1), (out(2), 3))])),
            ("Bricks warped by noise", chain(vec![Node::Pattern(crate::generators::Kind::Bricks.starter()), Node::Noise { scale: 3, detail: 3, seed: 5 }, Node::Warp { amount: 0.6 }], vec![((0, 0), (2, 0)), ((1, 0), (2, 1)), ((2, 0), (out(3), 0))])),
            ("Hexagons blurred", chain(vec![Node::Pattern(crate::generators::Kind::Hexagons.starter()), Node::Blur { radius: 0.02 }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0))])),
            ("A dot scattered", chain(vec![Node::Pattern(crate::generators::Generator { count: 1, gap: 0.3, ..crate::generators::Kind::Dots.starter() }), Node::Scatter { count: 5, size: 0.7, jitter: 0.8, seed: 2 }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0))])),
            ("Rust multiplied by Voronoi", chain(vec![Node::Material(crate::materials::Material::Rust), Node::Voronoi { scale: 6, seed: 9 }, Node::Blend(BlendMode::Multiply)], vec![((0, 0), (2, 0)), ((1, 0), (2, 1)), ((2, 0), (out(3), 0)), ((0, 1), (out(3), 1))])),
            ("Streaks, colourised", chain(vec![Node::Streaks { scale: 4, stretch: 12.0, angle: 30.0, seed: 4 }, Node::Colourise { dark: [70, 72, 76], light: [190, 192, 196] }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0))])),
            ("Scratches", chain(vec![Node::Scratches { count: 120, length: 0.2, seed: 3 }, Node::Colourise { dark: [40, 42, 46], light: [220, 222, 226] }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0))])),
            ("Bricks embossed", chain(vec![Node::Pattern(crate::generators::Kind::Bricks.starter()), Node::Emboss { strength: 2.0 }], vec![((0, 1), (1, 0)), ((1, 0), (out(2), 0))])),
            ("Noise as a normal map", chain(vec![Node::Noise { scale: 4, detail: 5, seed: 2 }, Node::NormalMap { strength: 1.5 }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0))])),
            ("Moss in the cobbles' gaps", chain(vec![Node::Material(crate::materials::Material::Cobblestone), Node::Material(crate::materials::Material::Moss), Node::Invert, Node::HeightBlend { contrast: 0.08 }], vec![((0, 0), (3, 0)), ((0, 3), (3, 1)), ((1, 0), (3, 2)), ((0, 3), (2, 0)), ((2, 0), (3, 3)), ((3, 0), (out(4), 0)), ((3, 1), (out(4), 3))])),
            ("Weave, by thread", chain(vec![Node::Weave { count: 12, seed: 1 }, Node::Colourise { dark: [50, 60, 90], light: [225, 215, 190] }, Node::Mix, Node::Invert], vec![((0, 1), (1, 0)), ((1, 0), (2, 1)), ((0, 0), (2, 2)), ((2, 0), (out(4), 0)), ((0, 0), (out(4), 3)), ((0, 0), (3, 0)), ((3, 0), (out(4), 1))])),
            ("Truchet", chain(vec![Node::Truchet { count: 8, width: 0.15, seed: 4 }, Node::Colourise { dark: [30, 34, 40], light: [200, 160, 90] }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0)), ((0, 0), (out(2), 3))])),
            ("Fibres", chain(vec![Node::Fibres { count: 160, length: 0.5, seed: 2 }, Node::Colourise { dark: [60, 40, 28], light: [210, 180, 140] }], vec![((0, 0), (1, 0)), ((1, 0), (out(2), 0))])),
            ("Rust run down by noise", chain(vec![Node::Material(crate::materials::Material::Rust), Node::Noise { scale: 3, detail: 4, seed: 6 }, Node::SlopeBlur { length: 0.12 }], vec![((0, 0), (2, 0)), ((1, 0), (2, 1)), ((2, 0), (out(3), 0))])),
            ("Edges of Voronoi cells", chain(vec![Node::Voronoi { scale: 6, seed: 2 }, Node::Edges { width: 0.006 }, Node::Colourise { dark: [30, 30, 34], light: [230, 200, 120] }], vec![((0, 2), (1, 0)), ((1, 0), (2, 0)), ((2, 0), (out(3), 0))])),
        ]
    }

    /// How long the demo graphs take at 512 px (`--nocapture` to see).
    #[test]
    #[ignore]
    fn render_timing() {
        for (name, g) in demos() {
            let t = std::time::Instant::now();
            let _ = g.render(512);
            println!("{name}: {:.0} ms", t.elapsed().as_secs_f32() * 1000.0);
        }
    }

    /// Streaks and scratches tile: a point and the same point a whole square along match.
    #[test]
    fn new_generators_tile() {
        for node in [
            Node::Streaks { scale: 5, stretch: 9.0, angle: 37.0, seed: 3 },
            Node::Scratches { count: 50, length: 0.3, seed: 2 },
            Node::Weave { count: 10, seed: 2 },
            Node::Truchet { count: 7, width: 0.2, seed: 3 },
            Node::Fibres { count: 60, length: 0.6, seed: 4 },
        ] {
            let g = chain(vec![node], vec![((0, 0), (1, 3))]);
            let sh = Shared { sources: &[None, None], softs: &[None, None], size: 1 };
            let cx = Cx::bare(&sh, 2);
            for i in 0..50 {
                let p = Vec2::new(crate::brush_texture::hash(i, 0, 9), crate::brush_texture::hash(i, 1, 9));
                for step in [Vec2::X, Vec2::Y] {
                    let a = g.eval(0, 0, p, &cx, 0).value();
                    let b = g.eval(0, 0, p + step, &cx, 0).value();
                    assert!((a - b).abs() < 1e-3, "{:?} at {p}: {a} vs {b}", g.nodes[0].node);
                }
            }
        }
    }

    #[test]
    fn new_nodes_render() {
        for (name, g) in demos() {
            let px = g.render(64);
            let c: Vec<u8> = px.colour.rgba.chunks_exact(4).map(|c| c[0]).collect();
            let (lo, hi) = (*c.iter().min().unwrap(), *c.iter().max().unwrap());
            assert!(hi - lo > 20, "{name} draws something with some contrast ({lo}..{hi})");
        }
    }

    #[test]
    #[ignore]
    fn node_sheet() {
        if let Ok(out) = std::env::var("UMBER_NODE_SHEET") {
            let gs = demos();
            let mut sheet = image::RgbImage::new(260 * gs.len() as u32, 256);
            for (k, (_, g)) in gs.iter().enumerate() {
                let px = g.render(256);
                for (i, c) in px.colour.rgba.chunks_exact(4).enumerate() {
                    sheet.put_pixel(260 * k as u32 + (i % 256) as u32, (i / 256) as u32, image::Rgb([c[0], c[1], c[2]]));
                }
            }
            sheet.save(out).unwrap();
        }
        if let Ok(dir) = std::env::var("UMBER_SHADER_DIR") {
            // Every new node in one graph.
            let g = chain(
                vec![
                    Node::Voronoi { scale: 8, seed: 3 },
                    Node::Colourise { dark: [30, 26, 22], light: [200, 170, 120] },
                    Node::Pattern(crate::generators::Kind::Bricks.starter()),
                    Node::Warp { amount: 0.5 },
                    Node::Blur { radius: 0.01 },
                    Node::Scatter { count: 4, size: 0.6, jitter: 0.5, seed: 1 },
                    Node::Blend(BlendMode::Overlay),
                ],
                vec![((0, 1), (1, 0)), ((2, 0), (3, 0)), ((0, 0), (3, 1)), ((3, 0), (4, 0)), ((4, 0), (5, 0)), ((1, 0), (6, 0)), ((5, 0), (6, 1)), ((6, 0), (7, 0)), ((0, 2), (7, 1))],
            );
            g.write_godot_shader(std::path::Path::new(&dir), "new nodes").unwrap();
            // And the later batches, one graph each.
            for (name, g) in demos().into_iter().skip(5) {
                g.write_godot_shader(std::path::Path::new(&dir), name).unwrap();
            }
        }
    }
}

/// A direction for streaks near `degrees` that still tiles: its slope a ratio of small whole
/// numbers (a, b), and how many times the line wraps across the square along it.
pub(crate) fn streak_axis(degrees: f32) -> (Vec2, f32) {
    let want = Vec2::from_angle(degrees.to_radians());
    let mut best = (Vec2::X, 1.0f32, -2.0f32);
    for a in -4i32..=4 {
        for b in 0..=4i32 {
            if (a == 0 && b == 0) || (b == 0 && a < 0) {
                continue;
            }
            let v = Vec2::new(a as f32, b as f32);
            let fit = v.normalize().dot(want).abs();
            if fit > best.2 + 1e-4 {
                best = (v.normalize(), v.length(), fit);
            }
        }
    }
    (best.0, best.1)
}

/// Smooth noise in 0..1 whose lattice wraps every `px` cells across and `py` down.
fn noise2(x: f32, y: f32, px: i32, py: i32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |i: i32, j: i32| crate::brush_texture::hash(i.rem_euclid(px.max(1)), j.rem_euclid(py.max(1)), seed);
    let a = at(xi, yi) + (at(xi + 1, yi) - at(xi, yi)) * sx;
    let b = at(xi, yi + 1) + (at(xi + 1, yi + 1) - at(xi, yi + 1)) * sx;
    a + (b - a) * sy
}
