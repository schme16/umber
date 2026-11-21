//! Practice models that come with Umber, each with a short run of guided steps that teaches
//! part of painting: a crate for first steps, a barrel for smart materials and decals, a chair
//! for masks, a chest for colour IDs, a lantern for glow and cut-outs, an avocado for
//! subsurface. All are CC0 (see `assets/practice/README.md`), cut down to their meshes.

use std::path::{Path, PathBuf};

use crate::app::Tool;
use crate::bake::MaskFrom as MF;
use crate::commands::Cmd;

/// What finishes a step.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Done {
    /// Running this command (the step's button runs it too).
    Cmd(Cmd),
    /// A stroke painted.
    Stroke,
    /// Next, pressed.
    Next,
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub text: &'static str,
    /// The command the step is about: its button runs it.
    pub cmd: Option<Cmd>,
    pub done: Done,
}

pub struct Model {
    pub name: &'static str,
    /// In `assets/practice`.
    pub file: &'static str,
    /// What its steps teach, for the welcome card and the palette.
    pub teaches: &'static str,
    /// Who made it, and where it's from.
    pub credit: &'static str,
    pub steps: &'static [Step],
}

const fn step(text: &'static str, cmd: Option<Cmd>, done: Done) -> Step {
    Step { text, cmd, done }
}

/// Runs `cmd`, and is done when it has.
const fn run(text: &'static str, cmd: Cmd) -> Step {
    step(text, Some(cmd), Done::Cmd(cmd))
}

/// Turns on `cmd`, then is done after a stroke.
const fn paint(text: &'static str, cmd: Option<Cmd>) -> Step {
    step(text, cmd, Done::Stroke)
}

const fn note(text: &'static str) -> Step {
    step(text, None, Done::Next)
}

pub const MODELS: [Model; 6] = [
    Model {
        name: "Wooden crate",
        file: "crate.glb",
        teaches: "First steps: a base material, layers, dirt and worn edges",
        credit: "Wooden Crate 02 by Poly Haven, CC0",
        steps: &[
            run("Every texture starts with a base. Open the material shelf in Brush paints.", Cmd::BrushTexture),
            run("Pick Wood on the shelf, then fill a new layer with it: the whole crate turns to wood.", Cmd::FillNewLayer),
            run("Paint on a layer of its own, so it can be changed or hidden later without touching the wood.", Cmd::NewPaintLayer),
            paint("Pick a dark brown in the colour circle and paint dirt into the corners and along the bottom.", Some(Cmd::Tool(Tool::Brush))),
            run("Now grubby edges: a new fill layer in the brush's colour covers everything for a moment.", Cmd::NewFillLayer),
            run("Mask it from the edges, and the colour stays only on the edges and corners, where a crate gets knocked and handled.", Cmd::MaskFrom(MF::Edges)),
            note("That's the core of texturing: a base, layers over it, and masks that put each layer where it belongs. Export to Godot sends it all, ready to drop in a scene."),
        ],
    },
    Model {
        name: "Industrial barrel",
        file: "barrel.glb",
        teaches: "Smart materials, rust and decals",
        credit: "Barrel 03 by Serhii Khromov, Poly Haven, CC0",
        steps: &[
            run("A smart material builds a whole finish in one go. Start with worn painted metal.", Cmd::Smart(0)),
            note("It made a folder in Layers: steel, paint worn off the edges by a mask, and grime in the creases. Open it to see how it's built, and change any part."),
            run("Add rust over the top, on a layer of its own.", Cmd::NewPaintLayer),
            paint("Pick a rusty orange and paint rust where water would run and sit: round the rims and down from the top.", Some(Cmd::Tool(Tool::Brush))),
            run("Decals lay a picture on like a sticker or a stencil. Pick the Decal tool.", Cmd::Tool(Tool::Decal)),
            run("Choose a picture, drag it onto the side of the barrel, size and turn it with its handles, then set it down.", Cmd::SetDownDecal),
        ],
    },
    Model {
        name: "Painted chair",
        file: "chair.glb",
        teaches: "Paint over wood: masks, chipping and folders",
        credit: "Painted Wooden Chair 02 by Poly Haven, CC0",
        steps: &[
            run("Start with the bare wood under the paint: open the material shelf in Brush paints and pick Wood.", Cmd::BrushTexture),
            run("Fill a new layer with Wood from the shelf.", Cmd::FillNewLayer),
            run("Now the paint: a new fill layer, in a colour you like.", Cmd::NewFillLayer),
            run("Give it a mask: white shows the paint, black hides it.", Cmd::AddMask),
            paint("Paint the mask black where paint has chipped and worn away: the seat's front edge, the ends of the legs, where hands hold the back.", None),
            run("Keep the paint and its mask together in a folder, so they move and hide as one.", Cmd::NewFolder),
        ],
    },
    Model {
        name: "Treasure chest",
        file: "chest.glb",
        teaches: "Wood and metal parts: masks from colour IDs, clear coat",
        credit: "Treasure Chest by Poly Haven, CC0",
        steps: &[
            run("Open the material shelf and pick Wood.", Cmd::BrushTexture),
            run("Fill a new layer with it: the whole chest is wood for now.", Cmd::FillNewLayer),
            run("The bands and lock are metal. Start with a new fill layer, and turn Metal on in Brush paints.", Cmd::NewFillLayer),
            run("Mask it from colour IDs: every part made separately gets its own colour. Click the bands and the lock to keep the metal there.", Cmd::MaskFromId),
            run("Varnish the wood: a new paint layer for it.", Cmd::NewPaintLayer),
            run("Turn on Coat under Effects, so the brush paints a glossy varnish.", Cmd::PaintCoat),
            paint("Paint the coat over the lid and sides. Turn the chest towards the light to see it shine.", None),
        ],
    },
    Model {
        name: "Lantern",
        file: "lantern.glb",
        teaches: "Glow, cut-outs and brushed metal",
        credit: "Lantern by Microsoft, Khronos glTF Sample Assets, CC0",
        steps: &[
            run("Paint on a layer of its own.", Cmd::NewPaintLayer),
            run("Turn on Glow under Effects: the brush paints light of its own colour.", Cmd::PaintGlow),
            paint("Pick a warm yellow and paint the glass. It glows, and it glows in Godot too.", None),
            run("Turn Glow off again, and turn on Anisotropy for brushed metal.", Cmd::PaintAniso),
            paint("Stroke along the frame's bars: highlights stretch across the way you stroke, like brushed steel.", None),
            run("See the glow at night: open the lighting and pick Night.", Cmd::LightingPanel),
        ],
    },
    Model {
        name: "Avocado",
        file: "avocado.glb",
        teaches: "Organic surfaces: subsurface and sheen",
        credit: "Avocado by Microsoft, Khronos glTF Sample Assets, CC0",
        steps: &[
            run("Start with a new fill layer, and pick a deep green for the skin.", Cmd::NewFillLayer),
            run("Paint on top on a layer of its own.", Cmd::NewPaintLayer),
            run("Turn on Subsurface under Effects: light passes into the surface and comes out softened.", Cmd::PaintSubsurface),
            paint("Paint over the avocado. Fruit, skin, wax and leaves all let light in like this.", None),
            run("Look at it with the light low and behind: subsurface glows at the edges of the shadow.", Cmd::Light(crate::renderer::LightPreset::Dramatic)),
        ],
    },
];

/// The folder the practice models are in: beside Umber, or in the source tree when run from it.
pub fn dir() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("practice")));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/practice");
    beside.filter(|d| d.is_dir()).or_else(|| source.is_dir().then_some(source))
}

/// The model's file, if it's there.
pub fn path(i: usize) -> Option<PathBuf> {
    let p = dir()?.join(MODELS.get(i)?.file);
    p.is_file().then_some(p)
}

/// Where someone is in a practice model's steps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Progress {
    pub model: usize,
    /// Past the last step: finished.
    pub step: usize,
}

impl Progress {
    pub fn start(model: usize) -> Self {
        Self { model, step: 0 }
    }

    pub fn current(&self) -> Option<&'static Step> {
        MODELS.get(self.model)?.steps.get(self.step)
    }

    pub fn finished(&self) -> bool {
        self.current().is_none()
    }

    /// Something happened: move on if it's what the step was waiting for.
    pub fn saw(&mut self, event: Done) {
        if self.current().is_some_and(|s| s.done == event) {
            self.step += 1;
        }
    }

    pub fn next(&mut self) {
        if !self.finished() {
            self.step += 1;
        }
    }

    pub fn back(&mut self) {
        self.step = self.step.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_there_and_reads_short() {
        for (i, m) in MODELS.iter().enumerate() {
            assert!(path(i).is_some(), "{} is missing from assets/practice", m.file);
            assert!(!m.steps.is_empty());
            for s in m.steps {
                assert!(s.text.split_whitespace().count() <= 40, "{}: \"{}\" is too long to take in at a glance", m.name, s.text);
                if let Done::Cmd(c) = s.done {
                    assert_eq!(s.cmd, Some(c), "{}: a step done by a command offers it", m.name);
                }
            }
        }
    }

    #[test]
    fn steps_move_on_only_for_what_they_wait_for() {
        let mut p = Progress::start(0);
        p.saw(Done::Stroke);
        assert_eq!(p.step, 0);
        p.saw(Done::Cmd(Cmd::BrushTexture));
        assert_eq!(p.step, 1);
        p.back();
        assert_eq!(p.step, 0);
        for _ in 0..20 {
            p.next();
        }
        assert!(p.finished());
    }
}
