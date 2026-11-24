//! Starter materials as graphs: each of the starters is a `.umbermat` file, a graph of the
//! graph's own nodes, loaded here, so a starter and one of your own are the same kind of
//! thing. Open any in the graph, change how it's made, and save your own from it.

use std::sync::OnceLock;

use crate::graph::{Graph, Node};
use crate::materials::{Material, Starter};

macro_rules! starters {
    ($($m:ident => $f:literal),* $(,)?) => {
        /// Each starter's graph file, written by `starter_build` and kept in `assets/starters`.
        const FILES: [(Material, &str); 38] = [$((Material::$m, include_str!(concat!("../assets/starters/", $f, ".umbermat")))),*];

        /// The name a starter's file goes by, without its extension.
        #[cfg(test)]
        pub fn slug(m: Material) -> &'static str {
            match m {
                $(Material::$m => $f),*
            }
        }
    };
}

starters! {
    Steel => "steel",
    BrushedSteel => "brushed-steel",
    PaintedMetal => "painted-metal",
    Rust => "rust",
    Brass => "brass",
    Copper => "copper",
    Gold => "gold",
    Wood => "wood",
    Concrete => "concrete",
    Leather => "leather",
    Slate => "slate",
    Moss => "moss",
    Rubber => "rubber",
    Fabric => "fabric",
    Iron => "cast-iron",
    Aluminium => "aluminium",
    Chrome => "chrome",
    Silver => "silver",
    Galvanised => "galvanised-steel",
    Corrugated => "corrugated-metal",
    Marble => "marble",
    Granite => "granite",
    Sandstone => "sandstone",
    Asphalt => "asphalt",
    Plaster => "plaster",
    Cobblestone => "cobblestone",
    Dirt => "dirt",
    Sand => "sand",
    Gravel => "gravel",
    Snow => "snow",
    Ice => "ice",
    Plastic => "plastic",
    CarbonFibre => "carbon-fibre",
    Ceramic => "ceramic",
    Bark => "bark",
    Grass => "grass",
    Skin => "skin",
    Bone => "bone",
}

/// A starter's graph as it comes, with no age and no wear.
pub fn graph(m: Material) -> Graph {
    static ALL: OnceLock<Vec<(Material, Graph)>> = OnceLock::new();
    ALL.get_or_init(|| {
        FILES
            .iter()
            .map(|(m, text)| {
                let saved = crate::library::parse(text.as_bytes()).unwrap_or_else(|e| panic!("the {} starter: {e:#}", m.name()));
                (*m, saved.graph)
            })
            .collect()
    })
    .iter()
    .find(|(k, _)| *k == m)
    .map(|(_, g)| g.clone())
    .expect("every starter has a file")
}

/// A starter's graph at an age and wear: the settings its Weather node carries.
pub fn aged(s: Starter) -> Graph {
    let mut g = graph(s.material);
    set_weather(&mut g, s.age, s.wear);
    g
}

/// Set the age and wear of every Weather node in a graph.
pub fn set_weather(g: &mut Graph, age: f32, wear: f32) {
    for n in &mut g.nodes {
        if let Node::Weather { age: a, wear: w, .. } = &mut n.node {
            (*a, *w) = (age.clamp(0.0, 1.0), wear.clamp(0.0, 1.0));
        }
    }
}

/// The age and wear a graph's Weather node holds, if it has one: what a layer filled from the
/// graph offers as sliders.
pub fn weather_of(g: &Graph) -> Option<(f32, f32)> {
    g.nodes.iter().find_map(|n| match n.node {
        Node::Weather { age, wear, .. } => Some((age, wear)),
        _ => None,
    })
}
