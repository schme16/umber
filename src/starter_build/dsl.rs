//! A small way to write a graph in code: each call adds a node, wires what feeds it and
//! hands back where its value comes out, so a starter material's sums read nearly as they did
//! in Rust.

use std::collections::HashMap;

use crate::graph::{BlendMode, Graph, Link, MathOp, Node, Placed};
use crate::materials::Material;

/// Where a value comes out: a node and which of its outputs.
pub type V = (usize, usize);

/// A surface worked out so far.
#[derive(Clone, Copy)]
pub struct Tex {
    pub c: V,
    pub h: V,
    pub r: V,
    pub m: V,
}

pub struct G {
    pub g: Graph,
    consts: HashMap<u32, V>,
    colours: HashMap<[u8; 3], V>,
}

fn q8(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl G {
    pub fn new() -> Self {
        G { g: Graph { nodes: Vec::new(), links: Vec::new() }, consts: HashMap::new(), colours: HashMap::new() }
    }

    /// A node, with `ins` wired to the inputs they name.
    pub fn put(&mut self, node: Node, ins: &[(usize, V)]) -> usize {
        let id = self.g.nodes.len();
        self.g.nodes.push(Placed { node, at: [0.0; 2] });
        for &(j, from) in ins {
            self.g.links.push(Link { from, to: (id, j) });
        }
        id
    }

    /// Any node, its inputs wired in order, giving its first output.
    pub fn one(&mut self, node: Node, ins: &[V]) -> V {
        let ins: Vec<(usize, V)> = ins.iter().copied().enumerate().collect();
        (self.put(node, &ins), 0)
    }

    // ---- inputs

    pub fn k(&mut self, x: f32) -> V {
        if let Some(v) = self.consts.get(&x.to_bits()) {
            return *v;
        }
        let v = self.one(Node::Value(x), &[]);
        self.consts.insert(x.to_bits(), v);
        v
    }

    pub fn col(&mut self, c: [f32; 3]) -> V {
        let key = c.map(q8);
        if let Some(v) = self.colours.get(&key) {
            return *v;
        }
        let v = self.one(Node::Colour(key), &[]);
        self.colours.insert(key, v);
        v
    }

    // ---- sources

    pub fn noise(&mut self, cells: i32, octaves: u32, seed: u32) -> V {
        self.one(Node::Noise { scale: cells as u32, detail: octaves, seed }, &[])
    }

    /// Smooth lines of noise: `cells` across, wandering by `wobble`, over the picture turned by
    /// `turn` and shifted.
    pub fn lines(&mut self, cells: i32, wobble: f32, seed: u32, turn: [f32; 4], shift: Option<V>) -> V {
        let ins: Vec<(usize, V)> = shift.map(|s| (0, s)).into_iter().collect();
        (self.put(Node::Lines { cells: cells as u32, wobble, seed, turn }, &ins), 0)
    }

    /// (nearest, gap to the next, cell number)
    pub fn cells(&mut self, n: i32, seed: u32, shift: Option<(V, V)>) -> (V, V, V) {
        let ins: Vec<(usize, V)> = shift.map(|(x, y)| vec![(0, x), (1, y)]).unwrap_or_default();
        let id = self.put(Node::Cells { scale: n as u32, seed }, &ins);
        ((id, 0), (id, 1), (id, 2))
    }

    pub fn waves(&mut self, ramp: bool, across: f32, down: f32, shift: Option<V>) -> V {
        let ins: Vec<(usize, V)> = shift.map(|s| (0, s)).into_iter().collect();
        (self.put(Node::Waves { ramp, across, down }, &ins), 0)
    }

    // ---- maths

    fn maths(&mut self, op: MathOp, a: V, b: f32) -> V {
        self.one(Node::Maths { op, b }, &[a])
    }

    fn maths2(&mut self, op: MathOp, a: V, b: V) -> V {
        self.one(Node::Maths { op, b: 0.0 }, &[a, b])
    }

    pub fn mul(&mut self, a: V, b: f32) -> V {
        self.maths(MathOp::Multiply, a, b)
    }

    pub fn pow(&mut self, a: V, b: f32) -> V {
        self.maths(MathOp::Power, a, b)
    }

    pub fn gt(&mut self, a: V, b: f32) -> V {
        self.maths(MathOp::Greater, a, b)
    }

    pub fn min_k(&mut self, a: V, b: f32) -> V {
        self.maths(MathOp::Lowest, a, b)
    }

    pub fn max_k(&mut self, a: V, b: f32) -> V {
        self.maths(MathOp::Highest, a, b)
    }

    /// |a - b|
    pub fn diff_k(&mut self, a: V, b: f32) -> V {
        self.maths(MathOp::Difference, a, b)
    }

    pub fn frac(&mut self, a: V) -> V {
        self.maths(MathOp::Fraction, a, 0.0)
    }

    /// A number for each whole number `a` reaches.
    pub fn rand(&mut self, a: V, seed: u32) -> V {
        self.maths(MathOp::Random, a, seed as f32)
    }

    pub fn mulv(&mut self, a: V, b: V) -> V {
        self.maths2(MathOp::Multiply, a, b)
    }

    pub fn min_v(&mut self, a: V, b: V) -> V {
        self.maths2(MathOp::Lowest, a, b)
    }

    pub fn max_v(&mut self, a: V, b: V) -> V {
        self.maths2(MathOp::Highest, a, b)
    }

    pub fn gt_v(&mut self, a: V, b: V) -> V {
        self.maths2(MathOp::Greater, a, b)
    }

    pub fn ss(&mut self, a: V, from: f32, to: f32) -> V {
        self.one(Node::Smoothstep { from, to }, &[a])
    }

    pub fn inv(&mut self, a: V) -> V {
        self.one(Node::Invert, &[a])
    }

    /// `base` plus each value times its weight (any number of them).
    pub fn sum(&mut self, base: f32, terms: &[(V, f32)]) -> V {
        let mut base = base;
        let mut terms: Vec<(V, f32)> = terms.to_vec();
        while terms.len() > 6 {
            let rest = terms.split_off(5);
            let head = self.sum(base, &terms);
            base = 0.0;
            terms = std::iter::once((head, 1.0)).chain(rest).collect();
        }
        let mut weights = [0.0; 6];
        let mut ins = Vec::new();
        for (j, (v, w)) in terms.iter().enumerate() {
            weights[j] = *w;
            ins.push((j, *v));
        }
        (self.put(Node::Sum { base, weights }, &ins), 0)
    }

    /// `1 - k * a`
    pub fn one_minus(&mut self, a: V, k: f32) -> V {
        self.sum(1.0, &[(a, -k)])
    }

    /// `a + (b - a) * t`
    pub fn lerp(&mut self, a: V, b: V, t: V) -> V {
        let d = self.sum(0.0, &[(b, 1.0), (a, -1.0)]);
        let m = self.mulv(d, t);
        self.sum(0.0, &[(a, 1.0), (m, 1.0)])
    }

    /// `a + (to - a) * t`
    pub fn lerp_k(&mut self, a: V, to: f32, t: V) -> V {
        let m = self.mulv(a, t);
        self.sum(0.0, &[(a, 1.0), (m, -1.0), (t, to)])
    }

    // ---- colour

    /// The colour `dark` to `light` as `t` goes 0 to 1.
    pub fn ramp(&mut self, t: V, dark: [f32; 3], light: [f32; 3]) -> V {
        self.one(Node::Colourise { dark: dark.map(q8), light: light.map(q8) }, &[t])
    }

    /// `a` to `b` as `t` goes 0 to 1, colours both.
    pub fn mixc(&mut self, a: V, b: V, t: V) -> V {
        self.one(Node::Mix, &[a, b, t])
    }

    /// A colour times a value.
    pub fn tint(&mut self, c: V, f: V) -> V {
        let id = self.put(Node::Blend(BlendMode::Multiply), &[(0, c), (1, f)]);
        (id, 0)
    }

    /// A constant colour times a value, as one node where the colour allows.
    pub fn scol(&mut self, k: V, c: [f32; 3]) -> V {
        let m = c.iter().cloned().fold(0.0, f32::max).max(1e-3);
        let kk = if (m - 1.0).abs() < 1e-4 { k } else { self.mul(k, m) };
        self.ramp(kk, [0.0; 3], c.map(|v| v / m))
    }

    /// `a` to `b` (constant colours) as `t` goes 0 to 1, times `scale`.
    pub fn mix_scaled(&mut self, a: [f32; 3], b: [f32; 3], t: V, scale: V) -> V {
        let m = a.iter().chain(b.iter()).cloned().fold(0.0, f32::max).max(1.0);
        let c = self.ramp(t, a.map(|v| v / m), b.map(|v| v / m));
        let s = if (m - 1.0).abs() < 1e-4 { scale } else { self.mul(scale, m) };
        self.tint(c, s)
    }

    // ---- the surface

    pub fn tex(&mut self, c: V, h: V, r: V, m: V) -> Tex {
        Tex { c, h, r, m }
    }

    pub fn soften(&mut self, h: V) -> V {
        self.one(Node::Soften { radius: 0.0105 }, &[h])
    }

    /// The finishing every starter gets: age and wear by the material's rules, then the finish.
    pub fn finish(self, material: Material, t: Tex) -> Graph {
        self.finish_with(t, None, crate::materials::weathering(material), crate::materials::weather_seed(material), crate::materials::finish_seed(material))
    }

    /// The same finishing by rules and seeds of its own, for a material that is only a graph;
    /// `trans`, when there is one, goes straight to the output's Transmission.
    pub fn finish_with(self, t: Tex, trans: Option<V>, rules: crate::materials::Weathering, weather_seed: u32, finish_seed: u32) -> Graph {
        self.finish_more(t, trans, super::library::Fx::NONE, rules, weather_seed, finish_seed)
    }

    /// [`G::finish_with`], with glow, sheen, subsurface and a cut-out going straight to the
    /// output's sockets for them, past the weathering.
    pub fn finish_more(mut self, t: Tex, trans: Option<V>, fx: super::library::Fx, rules: crate::materials::Weathering, weather_seed: u32, finish_seed: u32) -> Graph {
        let soft = self.soften(t.h);
        let w = self.put(Node::Weather { rules, seed: weather_seed, age: 0.0, wear: 0.0 }, &[(0, t.c), (1, t.r), (2, t.m), (3, t.h), (4, soft)]);
        let soft2 = self.soften((w, 3));
        let f = self.put(Node::Finish { seed: finish_seed }, &[(0, (w, 0)), (1, (w, 1)), (2, (w, 2)), (3, (w, 3)), (4, soft2)]);
        let mut ins = vec![(0, (f, 0)), (1, (f, 1)), (2, (f, 2)), (3, (f, 3))];
        ins.extend(trans.map(|v| (4, v)));
        for (j, v) in [(5, fx.glow), (6, fx.sheen), (7, fx.subsurface), (8, fx.cut)] {
            ins.extend(v.map(|v| (j, v)));
        }
        self.put(Node::Output, &ins);
        let mut g = self.g;
        // Whatever a variant's sums worked out and then didn't use goes.
        let out = g.output().expect("the output was just added");
        let keep: Vec<bool> = (0..g.nodes.len()).map(|n| n == out || g.feeds(n, out)).collect();
        for n in (0..keep.len()).rev() {
            if !keep[n] {
                g.remove(n);
            }
        }
        g.arrange();
        g
    }
}
