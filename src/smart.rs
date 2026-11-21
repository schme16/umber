//! Smart materials: a few starter materials stacked in a folder, each shown where the model's
//! shape says it belongs (paint worn off the edges, grime in the creases, moss on top, mud low
//! down), from the mesh bakes. Applying one makes ordinary layers, so every part can be changed
//! afterwards.

use crate::bake::MaskFrom;
use crate::materials::Material;

/// One layer of a smart material: its name, what fills it, the mask (and whether that's
/// inverted) and its opacity.
pub struct Part {
    pub name: &'static str,
    pub material: Material,
    pub mask: Option<(MaskFrom, bool)>,
    pub opacity: f32,
}

pub struct Smart {
    pub name: &'static str,
    pub about: &'static str,
    /// Bottom layer first.
    pub parts: &'static [Part],
}

const fn part(name: &'static str, material: Material, mask: Option<(MaskFrom, bool)>, opacity: f32) -> Part {
    Part { name, material, mask, opacity }
}

pub const ALL: [Smart; 6] = [
    Smart {
        name: "Worn painted metal",
        about: "Steel under paint that's worn off the edges, with grime in the creases",
        parts: &[
            part("Steel", Material::Steel, None, 1.0),
            part("Paint", Material::PaintedMetal, Some((MaskFrom::Edges, true)), 1.0),
            part("Grime", Material::Dirt, Some((MaskFrom::Crevices, false)), 0.7),
        ],
    },
    Smart {
        name: "Rusty iron",
        about: "Iron with rust gathered in the creases and dirt low down",
        parts: &[
            part("Iron", Material::Iron, None, 1.0),
            part("Rust", Material::Rust, Some((MaskFrom::Crevices, false)), 1.0),
            part("Dirt", Material::Dirt, Some((MaskFrom::LowDown, false)), 0.8),
        ],
    },
    Smart {
        name: "Mossy stone",
        about: "Granite with moss growing on what faces up",
        parts: &[part("Stone", Material::Granite, None, 1.0), part("Moss", Material::Moss, Some((MaskFrom::FacingUp, false)), 0.9)],
    },
    Smart {
        name: "Snowy wood",
        about: "Wood with snow settled on what faces up",
        parts: &[part("Wood", Material::Wood, None, 1.0), part("Snow", Material::Snow, Some((MaskFrom::FacingUp, false)), 1.0)],
    },
    Smart {
        name: "Muddy rubber",
        about: "Rubber with mud splashed up from the ground",
        parts: &[part("Rubber", Material::Rubber, None, 1.0), part("Mud", Material::Dirt, Some((MaskFrom::LowDown, false)), 1.0)],
    },
    Smart {
        name: "Weathered concrete",
        about: "Concrete with grime in the creases and moss on top",
        parts: &[
            part("Concrete", Material::Concrete, None, 1.0),
            part("Grime", Material::Dirt, Some((MaskFrom::Crevices, false)), 0.6),
            part("Moss", Material::Moss, Some((MaskFrom::FacingUp, false)), 0.7),
        ],
    },
];
