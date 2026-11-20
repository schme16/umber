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
    /// Stretch a value so `low` becomes 0 and `high` becomes 1.
    Levels { low: f32, high: f32 },
    Invert,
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
            Node::Levels { low: 0.3, high: 0.7 },
            Node::Invert,
        ]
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
        }
    }

    pub fn inputs(&self) -> &'static [(&'static str, Kind)] {
        match self {
            Node::Output => &[("Colour", Kind::Colour), ("Roughness", Kind::Value), ("Metal", Kind::Value), ("Height", Kind::Value)],
            Node::Mix => &[("A", Kind::Colour), ("B", Kind::Colour), ("Factor", Kind::Value)],
            Node::Levels { .. } | Node::Invert => &[("In", Kind::Value)],
            _ => &[],
        }
    }

    pub fn outputs(&self) -> &'static [(&'static str, Kind)] {
        match self {
            Node::Output => &[],
            Node::Colour(_) | Node::Mix => &[("Colour", Kind::Colour)],
            Node::Value(_) | Node::Noise { .. } | Node::Levels { .. } | Node::Invert => &[("Value", Kind::Value)],
            Node::Pattern(_) => &[("Colour", Kind::Colour), ("Height", Kind::Value), ("Roughness", Kind::Value)],
            Node::Material(_) => &[("Colour", Kind::Colour), ("Roughness", Kind::Value), ("Metal", Kind::Value), ("Height", Kind::Value)],
        }
    }

    /// What an input reads with nothing plugged in.
    fn default_input(&self, input: usize) -> Val {
        match (self, input) {
            (Node::Output, 0) => Val::C([0.6; 3]),
            (Node::Output, 1) => Val::V(0.6),
            (Node::Output, 2) => Val::V(0.0),
            (Node::Output, 3) => Val::V(0.5),
            (Node::Mix, 0) => Val::C([0.0; 3]),
            (Node::Mix, 1) => Val::C([1.0; 3]),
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
                Placed { node: Node::Levels { low: 0.45, high: 0.65 }, at: [210.0, 310.0] },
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

#[derive(Clone, Copy, Debug)]
enum Val {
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
    fn feeds(&self, a: usize, b: usize) -> bool {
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
        let out = self.output();
        let mut colour = Vec::with_capacity((size * size * 4) as usize);
        let mut surface = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let p = Vec2::new((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32);
                let input = |i: usize| out.map_or(Node::Output.default_input(i), |o| self.input(o, i, p, &sources, 0));
                let c = input(0).colour();
                let (r, m, h) = (input(1).value(), input(2).value(), input(3).value());
                colour.extend_from_slice(&[to8(c[0]), to8(c[1]), to8(c[2]), 255]);
                surface.extend_from_slice(&[to8(h), to8(r), to8(m), 255]);
            }
        }
        Pixels {
            colour: Image { width: size, height: size, rgba: colour },
            height: Image { width: size, height: size, rgba: surface },
            rough_map: true,
            metal_map: true,
            found: vec!["colour", "height", "roughness", "metal"],
        }
    }

    fn input(&self, node: usize, input: usize, p: Vec2, sources: &[Option<Pixels>], depth: u32) -> Val {
        match self.links.iter().find(|l| l.to == (node, input)) {
            Some(l) if depth < 64 => self.eval(l.from.0, l.from.1, p, sources, depth + 1),
            _ => self.nodes[node].node.default_input(input),
        }
    }

    fn eval(&self, node: usize, out: usize, p: Vec2, sources: &[Option<Pixels>], depth: u32) -> Val {
        let input = |i: usize| self.input(node, i, p, sources, depth);
        match &self.nodes[node].node {
            Node::Output => Val::V(0.0),
            Node::Colour(c) => Val::C(c.map(|v| v as f32 / 255.0)),
            Node::Value(v) => Val::V(*v),
            Node::Noise { scale, detail, seed } => Val::V(fbm(p.x, p.y, (*scale).max(1) as i32, (*detail).clamp(1, 8), *seed)),
            Node::Pattern(_) | Node::Material(_) => {
                let Some(px) = &sources[node] else { return Val::V(0.0) };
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
            Node::Levels { low, high } => Val::V(((input(0).value() - low) / (high - low).max(1e-4)).clamp(0.0, 1.0)),
            Node::Invert => Val::V(1.0 - input(0).value()),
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
}
