//! Every command Umber has, declared once. Keys, tooltips, the command palette and the
//! shortcut sheet all read from [`COMMANDS`], so the key a tooltip names is always the key
//! that works. Whether a command can run right now, and why not, lives in the app
//! (`UmberApp::unavailable`), since it depends on the open work.

use egui::Key;

use crate::app::{Axis, Tool, UnwrapMethod, Workspace};
use crate::camera::{Pivot, Snap, Turning};
use crate::renderer::{LightPreset, ViewMode};
use crate::selection::Shape;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Open,
    UpdateModel,
    Save,
    SaveAs,
    Export,
    ExportFolder,
    ExportMaps,
    /// The selected material's layers as a Photoshop file about one of its maps.
    ExportPsd(crate::psd_stack::Map),
    /// Layers from a Photoshop file, onto the selected material's one map.
    ImportPsd(crate::psd_stack::Map),
    SaveImage,
    SaveVideo,
    Bake,
    BakeHighPoly,
    Quit,
    Undo,
    Redo,
    Tool(Tool),
    SelectShape(Shape),
    /// What the Object select takes in with a click.
    ObjectUnit(crate::selection::Unit),
    /// What the Fill tool fills with a click: an island, a face, a triangle, a quad, a part.
    FillReach(crate::app::Reach),
    SelectAll,
    Deselect,
    InvertSelection,
    MaskFromSelection,
    MaskFollowsPaint,
    Copy,
    Cut,
    Paste,
    BrushSmaller,
    BrushBigger,
    SwapColours,
    ColourPanel,
    BrushTexture,
    OpenBrushTexture,
    BrushTip,
    OpenBrushTip,
    /// Saved brushes, to pick, keep and bring in from Photoshop.
    BrushPresets,
    /// The Brush paints popup, on its Material tab.
    MaterialTab,
    /// Move, scale and turn the stencil of the View projection by dragging the view.
    StencilAdjust,
    /// Put the selected decal layer's decal back in the Decal tool's hands.
    EditDecal,
    /// Make the selected decal layer plain paint.
    FlattenDecal,
    /// Put the selected path layer's curve back in the Path tool's hands.
    EditPath,
    /// Take the selected text layer's text back in hand.
    EditText,
    /// Make the selected text layer plain paint.
    FlattenText,
    /// Make the selected path layer plain paint.
    FlattenPath,
    StencilShow,
    ImportBrushes,
    DecalPicture,
    /// Bend decals over smooth edges like a sticker, or project them straight.
    DecalWrap,
    /// In the texture view, strokes carry on over seams into the island they join.
    AcrossSeams,
    OpenDecal,
    AddDecals,
    SetDownDecal,
    RemoveDecal,
    ReachAll,
    ReachFace,
    PenSettings,
    PaintColour,
    PaintRough,
    PaintMetal,
    PaintHeight,
    PaintGlow,
    PaintAlpha,
    PaintCoat,
    PaintSheen,
    PaintSubsurface,
    PaintAniso,
    PaintTransmission,
    Wetness,
    NewPaintLayer,
    NewFillLayer,
    FillNewLayer,
    ResetMaterial,
    ImportImages,
    AddMask,
    MaskMode,
    DuplicateLayer,
    /// Put the selected layer into the one under it.
    MergeDown,
    /// Make the selected folder one layer.
    FlattenFolder,
    /// Paint only where the selected layer already has paint.
    AlphaLock,
    /// Keep the selected layer (or folder) to paste into any material.
    CopyLayer,
    PasteLayer,
    RenameLayer,
    DeleteLayer,
    LayerUp,
    LayerDown,
    NewFolder,
    MaskFromId,
    /// The selected folder, kept as a smart material of your own.
    SaveSmartMaterial,
    /// The selected layer's smart mask, kept as one of your own.
    SaveSmartMask,
    /// Smart materials and masks from files others shared.
    ImportSmart,
    /// One of [`crate::smart::ALL`].
    Smart(u8),
    /// The selected layer's starter material at one of [`LEVELS`] of age.
    MaterialAge(u8),
    /// The selected layer's starter material at one of [`LEVELS`] of wear.
    MaterialWear(u8),
    /// Open a practice model and start its steps.
    Practice(u8),
    /// A mask made from one of the mesh bakes.
    MaskFrom(crate::bake::MaskFrom),
    /// Add a filter layer above the selected one.
    NewFilter(crate::texset::FilterKind),
    LeaveFolder,
    Frame,
    CameraSettings,
    /// Swing the camera to look straight along an axis (and go orthographic).
    Snap(Snap),
    /// Orthographic or perspective.
    Ortho,
    TurnAbout(Pivot),
    Turning(Turning),
    ZoomToCursor,
    SpinOnFlick,
    View(ViewMode),
    /// Step to the next view (or, held with Shift, the one before): lit, colour, then each map.
    CycleView(bool),
    /// The model's triangle edges over it.
    Wireframe,
    Light(LightPreset),
    LightingPanel,
    /// The list of the model's parts and materials, to hide or isolate.
    PartsPanel,
    /// Hide the part under the pen with the next tap.
    HidePart,
    /// Show only the part under the pen with the next tap.
    IsolatePart,
    ShowAllParts,
    ResetLighting,
    LoadEnvironment,
    Turntable,
    FlatView,
    SideBySide,
    /// Every material at one of [`crate::texset::SIZES`].
    TextureSize(u8),
    /// The material being painted at one of [`crate::texset::SIZES`].
    MaterialSize(u8),
    MarkSeams,
    SeamLoops,
    ArrangeIslands,
    /// Pick islands (0), points (1), edges (2) or faces (3) while arranging the layout.
    UvPick(u8),
    /// Take the stretch out of what's picked, keeping pinned points.
    UvRelax,
    /// Lay the islands of what's picked out again from their seams, keeping pinned points.
    UvUnfold,
    /// Lay the picked run of four-sided faces out as a straight grid.
    UvStraightenStrip,
    /// Pin the picked points, or unpin them if they all are.
    UvPinPoints,
    /// Join the picked border edges to the island across their seam.
    UvStitch,
    /// Lay islands the same shape on top of each other to share texels.
    StackIslands,
    /// Cut the picked faces out as an island of their own and unfold it.
    UvMakeIsland,
    /// Mark seams along the model's hard edges.
    SeamsFromHardEdges,
    /// Spread stacked islands out again.
    UnstackIslands,
    /// Work the layout with the Grab (0), Relax (1) or Pinch (2) brush, or put it down.
    UvBrush(u8),
    /// Cut the layout along the picked edges.
    UvSplit,
    StraightenIslands,
    PinIslands,
    DensityView,
    MatchDensity,
    PackIntoSpace,
    /// The picked islands to a new UDIM tile of their own.
    MoveToNewTile,
    /// Auto unwrap puts its cuts where a player won't see them.
    HideSeams,
    /// The material's islands shared out over several UDIM tiles.
    PackOverTiles,
    /// UDIM tiles opened as separate materials share one stack of layers.
    JoinTiles,
    SeamTrace,
    ExportGraphShader,
    MirrorCentre,
    MirrorMiddle,
    /// Paint copies of the stroke turned round the model's middle (or the mirror centre) about
    /// this axis; choosing the one in use puts it away.
    Radial(Axis),
    /// How many copies of a stroke radial symmetry makes, turning it on if it's off.
    RadialCount(u8),
    SaveMaterial,
    ImportMaterial,
    PhotoMaterial,
    MaterialMakerLibrary,
    BrowseFreeMaterials,
    BrowseFreeHdris,
    ExportMaterial,
    UiScale(u8),
    /// The light Parchment palette (true) or the dark Umber and brass one.
    LightTheme(bool),
    TogglePanels,
    RadialMenu,
    Generator,
    Mirror(Axis),
    Workspace(Workspace),
    Unwrap(UnwrapMethod),
    Repack,
    Stats,
    YourColours,
    SaveColour,
    ForgetColour,
    Palette,
    Preferences,
    Parallax,
    Occlusion,
    History,
    Shortcuts,
    ResetTips,
    /// How UDIM tiles work: the topic that explains joined tiles.
    HelpUdim,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    File,
    Edit,
    Tools,
    Brush,
    Layers,
    View,
    Uv,
    Help,
}

impl Group {
    pub const ALL: [Group; 8] = [Group::File, Group::Edit, Group::Tools, Group::Brush, Group::Layers, Group::View, Group::Uv, Group::Help];

    pub fn name(self) -> &'static str {
        match self {
            Group::File => "File",
            Group::Edit => "Edit",
            Group::Tools => "Tools",
            Group::Brush => "Brush",
            Group::Layers => "Layers",
            Group::View => "View",
            Group::Uv => "UVs",
            Group::Help => "Help",
        }
    }
}

/// A key with Ctrl and/or Shift held. Keys that already need Shift to type (like `?`) leave
/// `shift` false: the key itself says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub key: Key,
}

const fn key(key: Key) -> Shortcut {
    Shortcut { ctrl: false, shift: false, key }
}
const fn ctrl(key: Key) -> Shortcut {
    Shortcut { ctrl: true, shift: false, key }
}
const fn shift(key: Key) -> Shortcut {
    Shortcut { ctrl: false, shift: true, key }
}
const fn ctrl_shift(key: Key) -> Shortcut {
    Shortcut { ctrl: true, shift: true, key }
}

impl Shortcut {
    /// Keys that are typed with Shift, so Shift is part of the key rather than a modifier.
    fn shifted_symbol(self) -> bool {
        matches!(self.key, Key::Questionmark | Key::Plus | Key::Colon | Key::Pipe)
    }

    /// Whether a key press with these modifiers is this shortcut.
    pub fn matches(self, key: Key, m: egui::Modifiers) -> bool {
        key == self.key && m.command == self.ctrl && !m.alt && (self.shifted_symbol() || m.shift == self.shift)
    }

    /// Read back a label written by [`Shortcut::label`].
    pub fn parse(label: &str) -> Option<Shortcut> {
        let (mut ctrl, mut shift) = (false, false);
        let mut rest = label;
        loop {
            if let Some(r) = rest.strip_prefix("Ctrl+") {
                ctrl = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Shift+") {
                shift = true;
                rest = r;
            } else {
                break;
            }
        }
        Some(Shortcut { ctrl, shift, key: Key::from_name(rest)? })
    }

    /// The way it's written in the app: "Ctrl+Shift+S", "[", "F1".
    pub fn label(self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        s.push_str(self.key.symbol_or_name());
        s
    }

    /// Each key on its own, for drawing keycaps.
    pub fn caps(self) -> Vec<String> {
        let mut caps = Vec::new();
        if self.ctrl {
            caps.push("Ctrl".to_owned());
        }
        if self.shift {
            caps.push("Shift".to_owned());
        }
        caps.push(self.key.symbol_or_name().to_owned());
        caps
    }
}

pub struct Command {
    pub cmd: Cmd,
    pub name: &'static str,
    pub group: Group,
    /// The first is the one shown; the rest also work.
    pub keys: &'static [Shortcut],
    /// Other words people use for it, space separated. Searched, never shown.
    pub words: &'static str,
    /// One plain sentence: what it does.
    pub about: &'static str,
}

const fn c(cmd: Cmd, name: &'static str, group: Group, keys: &'static [Shortcut], words: &'static str, about: &'static str) -> Command {
    Command { cmd, name, group, keys, words, about }
}

use Group as G;
use crate::psd_stack::Map as PM;
use crate::bake::MaskFrom as MF;
use crate::texset::FilterKind as FK;

/// The age and wear the palette offers: none, part way, all the way.
pub const LEVELS: [f32; 3] = [0.0, 0.5, 1.0];

pub const COMMANDS: &[Command] = &[
    // File
    c(Cmd::Open, "Open…", G::File, &[ctrl(Key::O)], "load import model project file fbx gltf glb obj stl ply scan mesh", "Open a model (glTF, OBJ, FBX, STL, PLY) or an .umber project"),
    c(Cmd::UpdateModel, "Update model…", G::File, &[], "new version changed modified reimport re-import reload refresh replace swap model mesh blender bevel uvs keep paint transfer rebake", "Bring in a changed version of the model (a new bevel, UVs moved in Blender) and keep the paint: every layer and mask carries over, and the mesh maps bake again"),
    c(Cmd::Save, "Save", G::File, &[ctrl(Key::S)], "keep store write project umber", "Save the model, every layer and your settings to one .umber file"),
    c(Cmd::SaveAs, "Save as…", G::File, &[ctrl_shift(Key::S)], "copy rename new project umber", "Save to a new .umber file, and keep working on that one"),
    c(Cmd::Export, "Export to Godot", G::File, &[ctrl(Key::E)], "glb gltf textures maps output engine game send write", "Write a scene to drop into a Godot level, with the model, its materials and their maps"),
    c(Cmd::ExportFolder, "Choose export folder…", G::File, &[], "destination location directory where godot export", "Pick where Export to Godot writes its files"),
    c(Cmd::ExportMaps, "Export texture maps…", G::File, &[], "unity unreal urp hdrp png tga exr textures maps channel pack orm mask smoothness directx separate fbx model mesh", "Write just the maps, packed and named for Godot, Unity, Unreal or as separate maps"),
    c(Cmd::ExportPsd(PM::Colour), "Export layers as PSD: Colour…", G::File, &[], "photoshop psd krita gimp affinity layers stack export write save colour map material set edit another program", "Write the selected material's layers as a Photoshop file about its colour (the painted colour): each layer keeps its name, blend mode, opacity and mask, and each folder is a group. Opens in Photoshop, Krita, GIMP or Affinity"),
    c(Cmd::ExportPsd(PM::Rough), "Export layers as PSD: Roughness…", G::File, &[], "photoshop psd krita gimp affinity layers stack export write save roughness map material set edit another program", "Write the selected material's layers as a Photoshop file about its roughness (how rough or glossy it is, as grey): each layer keeps its name, blend mode, opacity and mask, and each folder is a group. Opens in Photoshop, Krita, GIMP or Affinity"),
    c(Cmd::ExportPsd(PM::Metal), "Export layers as PSD: Metal…", G::File, &[], "photoshop psd krita gimp affinity layers stack export write save metal map material set edit another program", "Write the selected material's layers as a Photoshop file about its metal (how metal it is, as grey): each layer keeps its name, blend mode, opacity and mask, and each folder is a group. Opens in Photoshop, Krita, GIMP or Affinity"),
    c(Cmd::ExportPsd(PM::Height), "Export layers as PSD: Height…", G::File, &[], "photoshop psd krita gimp affinity layers stack export write save height map material set edit another program", "Write the selected material's layers as a Photoshop file about its height (how high it stands, as grey): each layer keeps its name, blend mode, opacity and mask, and each folder is a group. Opens in Photoshop, Krita, GIMP or Affinity"),
    c(Cmd::ImportPsd(PM::Colour), "Import layers from PSD: Colour…", G::File, &[], "photoshop psd krita gimp affinity layers stack import open bring load colour map material set edit another program", "Add the layers of a Photoshop file to the selected material's colour (the painted colour), on top of the stack: groups become folders, and each layer keeps its name, blend mode, opacity and mask"),
    c(Cmd::ImportPsd(PM::Rough), "Import layers from PSD: Roughness…", G::File, &[], "photoshop psd krita gimp affinity layers stack import open bring load roughness map material set edit another program", "Add the layers of a Photoshop file to the selected material's roughness (how rough or glossy it is, as grey), on top of the stack: groups become folders, and each layer keeps its name, blend mode, opacity and mask"),
    c(Cmd::ImportPsd(PM::Metal), "Import layers from PSD: Metal…", G::File, &[], "photoshop psd krita gimp affinity layers stack import open bring load metal map material set edit another program", "Add the layers of a Photoshop file to the selected material's metal (how metal it is, as grey), on top of the stack: groups become folders, and each layer keeps its name, blend mode, opacity and mask"),
    c(Cmd::ImportPsd(PM::Height), "Import layers from PSD: Height…", G::File, &[], "photoshop psd krita gimp affinity layers stack import open bring load height map material set edit another program", "Add the layers of a Photoshop file to the selected material's height (how high it stands, as grey), on top of the stack: groups become folders, and each layer keeps its name, blend mode, opacity and mask"),
    c(Cmd::SaveImage, "Save image…", G::File, &[], "render picture png screenshot portfolio transparent background clear size 4k print review share", "Save the 3D view as a picture at any size, without the panels, with a clear, flat or environment background"),
    c(Cmd::SaveVideo, "Save turntable video…", G::File, &[], "render spin video mp4 gif movie animation portfolio review share loop ffmpeg", "Save one full turn round the model as an MP4 or a GIF, at the length and size you choose"),
    c(Cmd::ExportGraphShader, "Export material graph as Godot shader…", G::File, &[], "gdshader shader godot material graph nodes uniforms", "Write the material graph as a Godot shader and material, with its relief as a normal map and parallax, and its colours and levels as settings to change in Godot; a big graph asks which settings stay live and goes as pictures at the project's map size"),
    c(Cmd::SaveMaterial, "Save material to library…", G::File, &[], "my own custom keep reuse preset shelf graph material library", "Keep the material graph on the Materials shelf under a name, in every project"),
    c(Cmd::ImportMaterial, "Import material…", G::File, &[], "umbermat share shared friend download add load material library material maker ptex texture set maps substance", "Add a material to your materials, for every project: a shared .umbermat, a Material Maker .ptex (Material Maker draws it), or any texture set's maps. Dropping one on Umber does the same"),
    c(Cmd::PhotoMaterial, "Material from a photo…", G::File, &[], "photo picture image texture scan tile tiling seamless repeat delight lighting shadows height normal roughness bump pbr bricks wall stone wood ground sampler capture camera", "Turn a photo of a wall, floor or any surface into a material: it's made to tile, its lighting is taken out, and height, normal and roughness maps are worked out, with a slider for each"),
    c(Cmd::BrowseFreeMaterials, "Browse free materials", G::File, &[], "cc0 free download online browse poly haven polyhaven ambientcg ambient texture pbr library shelf internet get", "Look through free CC0 materials from Poly Haven and ambientCG, download one at the size you pick, and add it to your materials with its credit"),
    c(Cmd::BrowseFreeHdris, "Browse free HDRIs", G::File, &[], "cc0 free download online browse poly haven polyhaven ambientcg ambient environment hdr hdri sky panorama lighting light internet get", "Look through free CC0 environments from Poly Haven and ambientCG, download one at the size you pick, and light the model with it"),
    c(Cmd::MaterialMakerLibrary, "Material Maker library", G::File, &[], "material maker online website browse download shared community library cc0 free materials", "Browse materials people have shared at materialmaker.org and add one to yours; Material Maker draws it"),
    c(Cmd::ExportMaterial, "Export material…", G::File, &[], "umbermat share send give friend save file material graph library", "Write the material graph to a .umbermat file to share; right-click any material on the shelf to export that one"),
    c(Cmd::Quit, "Quit", G::File, &[ctrl(Key::Q)], "exit close leave", "Close Umber, asking first about unsaved work"),
    // Edit
    c(Cmd::Undo, "Undo", G::Edit, &[ctrl(Key::Z)], "back revert oops mistake step", "Take back the last change"),
    c(Cmd::Redo, "Redo", G::Edit, &[ctrl_shift(Key::Z), ctrl(Key::Y)], "again forward repeat", "Put back what Undo took away"),
    c(Cmd::Copy, "Copy", G::Edit, &[ctrl(Key::C)], "duplicate clipboard take selection piece", "Copy what you can see of the selection on this layer, to paste and move"),
    c(Cmd::Cut, "Cut", G::Edit, &[ctrl(Key::X)], "clipboard remove take move selection piece", "Copy the selection on this layer and clear it, to paste somewhere else"),
    c(Cmd::Paste, "Paste", G::Edit, &[ctrl(Key::V)], "clipboard put place move piece", "Put down what you copied, where it was, ready to drag, size and turn"),
    c(Cmd::SelectAll, "Select all", G::Edit, &[ctrl(Key::A)], "selection everything whole", "Select the whole model"),
    c(Cmd::Deselect, "Deselect", G::Edit, &[ctrl(Key::D)], "select none clear selection drop let go", "Let go of the selection, so painting reaches everywhere again"),
    c(Cmd::InvertSelection, "Invert selection", G::Edit, &[ctrl_shift(Key::I)], "inverse reverse flip swap selection opposite", "Select everything that isn't selected, and let go of what is"),
    // Tools
    c(Cmd::Tool(Tool::Brush), "Brush", G::Tools, &[key(Key::B)], "paint draw pen stroke", "Paint colour and material onto the model"),
    c(Cmd::Tool(Tool::Eraser), "Eraser", G::Tools, &[key(Key::E)], "erase rubber remove clear wipe", "Rub out paint on this layer (on a fill layer it paints the mask)"),
    c(Cmd::Tool(Tool::Smudge), "Smudge", G::Tools, &[key(Key::S)], "smear blend finger drag push", "Drag paint along with the brush, blending it into what's next to it"),
    c(Cmd::Tool(Tool::Blur), "Blur", G::Tools, &[key(Key::R)], "soften smooth soft blend defocus gaussian feather fuzzy haze paint", "Soften what's under the brush, so a hard edge or a rough patch melts into its neighbours; the slider sets how far"),
    c(Cmd::Tool(Tool::Fill), "Fill", G::Tools, &[key(Key::G)], "bucket paint flood island", "Fill a UV island with one click, or the whole material with Shift"),
    c(Cmd::Tool(Tool::Gradient), "Gradient", G::Tools, &[key(Key::H)], "fade ramp blend linear radial sunset sky dirt wash two colours colors transition", "Drag across the model or the texture to lay your front colour fading into the back one, in a band or in rings; lift the pen and it's one undo step"),
    c(Cmd::Tool(Tool::Clone), "Clone stamp", G::Tools, &[key(Key::C)], "stamp copy duplicate source rubber", "Paint a copy of another part of the model: Ctrl+click where to copy from, then paint"),
    c(Cmd::Tool(Tool::Decal), "Decal", G::Tools, &[key(Key::D)], "sticker stamp stencil logo image picture label sign rivet bolt screw bullet hole vent grille panel weld rust hazard row place put project", "Place a picture on the model, a logo, a label, a rivet or a row of them: click to put it down, then drag it, its corners or its knob to move, size and turn it"),
    c(Cmd::Tool(Tool::Text), "Text", G::Tools, &[shift(Key::T)], "type lettering words label sign number name font write letters caption title serial emoji", "Click the model and type: lettering in any font, which stays text you can retype, restyle and move, even after you smudge, blur, erase or paint over it"),
    c(Cmd::Tool(Tool::Path), "Path", G::Tools, &[key(Key::L)], "curve bezier spline line stitch stitches stitching weld seam panel line groove piping trim rope cable wire route follow edge along handles anchor points curved", "Click points on the model (or the texture) and drag their handles to bend a curve, and the brush or a decal is laid along it: stitching, welds, panel lines, piping. It stays a curve on its layer to edit and lay again"),
    c(Cmd::Tool(Tool::Select), "Select", G::Tools, &[key(Key::W)], "selection marquee lasso area region limit protect only here inside keep", "Pick part of the model, so painting only lands there"),
    c(Cmd::SelectShape(Shape::Rectangle), "Rectangle select", G::Tools, &[], "marquee box square area selection", "Drag a rectangle over the model to select what's inside it"),
    c(Cmd::SelectShape(Shape::Ellipse), "Ellipse select", G::Tools, &[], "marquee circle oval round area selection", "Drag an ellipse over the model to select what's inside it"),
    c(Cmd::SelectShape(Shape::Wand), "Magic wand", G::Tools, &[], "select colour color similar same flood area", "Click a colour to select the area of it, out to where the colour changes"),
    c(Cmd::SelectShape(Shape::Quick), "Quick select", G::Tools, &[], "brush paint selection grow edges smart", "Paint over part of an area and the selection grows out to its edges"),
    c(Cmd::SelectShape(Shape::Lasso), "Freehand lasso", G::Tools, &[], "lasso draw round outline loop free hand selection area", "Draw round what you want with the pen; letting go closes the loop"),
    c(Cmd::SelectShape(Shape::Polygon), "Polygonal lasso", G::Tools, &[], "lasso polygon straight corners points clicks outline angled selection", "Click the corners of a straight-sided shape; click the first one, double-click or press Enter to close it"),
    c(Cmd::SelectShape(Shape::Magnetic), "Magnetic lasso", G::Tools, &[], "lasso magnetic snap edges outline follow trace selection", "Click along an outline and the line between clicks snaps to the edges it passes; Enter closes it"),
    c(Cmd::SelectShape(Shape::Object), "Object select", G::Tools, &[], "object piece island face mesh element chunk pick selection", "Click a piece of the model, or drag a box over several, to select the whole mesh part, UV island, flat face or colour ID"),
    c(Cmd::ObjectUnit(crate::selection::Unit::Part), "Object select: mesh pieces", G::Tools, &[], "object select piece mesh separate chunk", "Object select takes in the whole separate piece of the mesh you click"),
    c(Cmd::ObjectUnit(crate::selection::Unit::Island), "Object select: UV islands", G::Tools, &[], "object select uv island chart shell", "Object select takes in the UV island you click"),
    c(Cmd::ObjectUnit(crate::selection::Unit::Face), "Object select: flat faces", G::Tools, &[], "object select face flat panel side", "Object select takes in the flat face you click, up to the edge angle"),
    c(Cmd::ObjectUnit(crate::selection::Unit::ColourId), "Object select: colour IDs", G::Tools, &[], "object select id bake", "Object select takes in every part the bake gave the colour ID you click"),
    c(Cmd::FillReach(crate::app::Reach::All), "Fill a UV island", G::Tools, &[], "polygon fill island uv chart shell bucket", "The Fill tool fills the UV island you click, or each one a box you drag touches"),
    c(Cmd::FillReach(crate::app::Reach::Face), "Fill a face", G::Tools, &[], "polygon fill face flat panel side bucket", "The Fill tool fills the flat face you click, or each one a box you drag touches"),
    c(Cmd::FillReach(crate::app::Reach::Triangle), "Fill a triangle", G::Tools, &[], "polygon fill triangle tri polygon bucket", "The Fill tool fills just the triangle you click, or every one a box you drag shows"),
    c(Cmd::FillReach(crate::app::Reach::Quad), "Fill a quad", G::Tools, &[], "polygon fill quad square polygon bucket", "The Fill tool fills the quad you click, or each one a box you drag touches"),
    c(Cmd::FillReach(crate::app::Reach::Part), "Fill a mesh piece", G::Tools, &[], "polygon fill mesh chunk piece element object bucket", "The Fill tool fills the whole separate piece of the mesh you click, or each one a box you drag touches"),
    c(Cmd::Tool(Tool::Picker), "Colour picker", G::Tools, &[key(Key::I)], "eyedropper dropper sample pick color", "Click the model to pick up its colour and material"),
    // Brush
    c(Cmd::BrushSmaller, "Smaller brush", G::Brush, &[key(Key::OpenBracket)], "decrease shrink reduce size tiny", "Make the brush a little smaller"),
    c(Cmd::BrushBigger, "Bigger brush", G::Brush, &[key(Key::CloseBracket)], "increase grow larger size huge", "Make the brush a little bigger"),
    c(Cmd::YourColours, "Your colours", G::Brush, &[], "palette swatches swatch saved favourites favorites colour color library strip", "Show a strip of colours you've kept, under the brush bar: click one to paint with it"),
    c(Cmd::SaveColour, "Keep this colour", G::Brush, &[], "add save swatch favourite favorite store remember colour color", "Add the colour you're painting with to your colours"),
    c(Cmd::ForgetColour, "Drop this colour", G::Brush, &[], "remove delete forget swatch unsave colour color", "Take the colour you're painting with out of your colours"),
    c(Cmd::SwapColours, "Swap colours", G::Brush, &[key(Key::X)], "switch exchange primary secondary color foreground background dots material texture", "Swap the front and back dots: each colour goes with the material it holds, if it holds one"),
    c(Cmd::ColourPanel, "Brush colour…", G::Brush, &[], "color pick choose hue palette wheel roughness metalness", "Choose the colour and material values the brush paints"),
    c(Cmd::BrushTexture, "Paint with a texture…", G::Brush, &[], "image picture photo pattern stamp stencil bricks wood planks tiles grunge dirt triplanar material materials steel rust leather concrete brass gold copper slate moss rubber fabric shelf", "Paint a pattern or an image instead of one colour"),
    c(Cmd::OpenBrushTexture, "Open texture image…", G::Brush, &[], "load png jpg jpeg photo picture file stamp stencil import set material height normal roughness metal displacement bump detail ambientcg polyhaven", "Pick an image for the brush to paint with. Pick any map of a texture set and its height (or normal), roughness and metal maps come too"),
    c(Cmd::BrushTip, "Brush tip…", G::Brush, &[], "shape stamp chalk charcoal sponge splatter spatter dry bristle spray airbrush square leaf foliage grass hatching hatch scratches scratch wear grunge dirt grime cloud smoke texture textured grain paper canvas rough wood cracks cracked scatter jitter spacing angle tilt lean nib dynamics", "Choose the tip's shape (chalk, leaf, grass, scratches and more), how dabs scatter and vary, and a grain the stroke shows through"),
    c(Cmd::AcrossSeams, "Paint across seams", G::Brush, &[], "seam seams stroke strokes carry continue across over edge island border stop stops dead texture view flat uv wrap join", "In the texture view, a stroke that runs off an island's edge carries on into the island that edge joins on the model. Turn off to stop at the island's edge"),
    c(Cmd::DecalWrap, "Wrap decals round edges", G::Brush, &[], "decal wrap bend sticker conform curve rounded edge corner around stretch smooth", "Bend decals over edges where the faces meet smoothly, like a sticker on a rounded corner, instead of stretching them down the far side"),
    c(Cmd::DecalPicture, "Decal picture…", G::Brush, &[], "sticker stamp logo image label rivet bolt screw slotted bullet hole vent grille grill panel hatch weld rust hazard stripes hardware gear hinge flange gauge tread plate circuit board socket light voltage warning sign cable leaf moss pebble stone lichen puddle water scales blood splatter slime claw marks veins crystal gem frost ice cracked glass geode nature organic electrical mechanical row copies view project choose pick", "Choose what the Decal tool places (hardware, gears and gauges, circuits and signs, leaves and moss, scales and slime, crystals and cracked glass, or any image), in a row of copies, facing out or from the view"),
    c(Cmd::AddDecals, "Add decals…", G::Brush, &[], "decal pack folder library import marketplace set many collection stickers", "Add a folder of decals (texture sets or see-through pictures; PNG, JPEG or TGA) to the decal picker, cropped and shrunk so they're quick to place"),
    c(Cmd::OpenDecal, "Open decal image…", G::Brush, &[], "load png sticker stamp logo label image file import set height normal roughness metal", "Pick an image to place as a decal. A PNG with a see-through background places just its shape; any map of a texture set brings its height, roughness and metal too"),
    c(Cmd::SetDownDecal, "Set down the decal or path", G::Brush, &[key(Key::Enter)], "apply place stamp commit done finish confirm accept", "Paint the decal or path you're placing onto the layer, as it looks now. Clicking somewhere else, or another tool, does this too"),
    c(Cmd::RemoveDecal, "Remove the decal or path", G::Brush, &[key(Key::Escape)], "cancel discard drop delete throw away", "Take away the decal or path you're placing, leaving the layer as it was"),
    c(Cmd::OpenBrushTip, "Open tip image…", G::Brush, &[], "load png jpg jpeg stamp shape alpha brush custom image", "Use any image as the brush tip: the mark paints, its background doesn't"),
    c(Cmd::EditDecal, "Edit decal", G::Layers, &[], "decal text lettering label logo sticker retype change move turn size resize font picture smart object edit again", "Take the selected decal layer's decal back in hand: drag it, size it, turn it, retype it or change its picture or font, until you set it down again"),
    c(Cmd::FlattenDecal, "Flatten decal", G::Layers, &[], "decal text lettering label logo sticker rasterise rasterize bake smart object flatten plain paint", "Make the selected decal layer plain paint: it can't be moved or retyped after, and you can paint on it"),
    c(Cmd::EditText, "Edit text", G::Layers, &[], "text lettering type retype font colour move turn size resize label words edit again live", "Take the selected text layer's text back in hand: retype it, change its font, size or colour, or move and turn it. Its smudges, blurs, erasing and the paint over it stay"),
    c(Cmd::FlattenText, "Flatten text", G::Layers, &[], "text lettering rasterise rasterize flatten plain paint bake outline", "Make the selected text plain paint: it can't be retyped or moved after, and you can paint on it. Smudging, blurring and painting over text never do this; only you do"),
    c(Cmd::EditPath, "Edit path", G::Layers, &[], "path curve bezier stitch weld seam line anchors handles move bend change edit again keep editable", "Take the selected path layer's curve back in hand: move its points, bend its handles, change the brush or taper, until you set it down again"),
    c(Cmd::FlattenPath, "Flatten path", G::Layers, &[], "path curve bezier stitch weld rasterise rasterize flatten plain paint smart object", "Make the selected path layer plain paint: the curve can't be edited after, and you can paint on it"),
    c(Cmd::StencilAdjust, "Move the stencil", G::Brush, &[key(Key::N)], "stencil project projection view picture image photo logo decal position place move scale resize turn rotate overlay see through hold drag", "While a picture is laid on from the View: drag the view to place it (Shift scales, Ctrl turns, the wheel scales) instead of painting. Hold it while you drag, or tap it to stay in this mode and tap again to paint"),
    c(Cmd::StencilShow, "Show the stencil", G::Brush, &[], "stencil overlay see through translucent picture view projection hide show opacity", "Draw the picture see-through over the view while it's laid on from the View, so you see where it will land"),
    c(Cmd::MaterialTab, "Material adjustments…", G::Brush, &[], "material quick adjust adjustments scale turn repeats roughness metalness height glow alpha coat sheen subsurface transmission dot channel", "Open the Material tab of Brush paints: how the front dot's texture lies (scale, turn, repeats) and how much of each channel the brush paints with it"),
    c(Cmd::BrushPresets, "Brush presets…", G::Brush, &[], "saved brushes favourite favorite keep save store preset presets library collection tool", "Pick a saved brush, or keep the one you've set up (tip, size, spacing, flow, hardness, grain and what it paints) to use again"),
    c(Cmd::ImportBrushes, "Import Photoshop brushes…", G::Brush, &[], "abr photoshop brush brushes import load tips pack download", "Bring in the tips of a Photoshop brush file (.abr) as presets, with the spacing and angle each was saved with"),
    c(Cmd::ReachAll, "Paint everything under the brush", G::Brush, &[], "reach all faces sides wrap around round over corners edges geometry", "Strokes reach every surface the brush covers, round corners too"),
    c(Cmd::ReachFace, "Paint one face only", G::Brush, &[], "reach face side surface contiguous stay inside edge edges corner corners stop going round bleed geometry limit restrict", "Strokes keep to the face they start on, stopping at sharp edges"),
    c(Cmd::PenSettings, "Pen pressure…", G::Brush, &[], "tablet stylus huion wacom curve sensitivity softness tilt stabiliser stabilizer smoothing smooth steady lazy shaky wobble", "Tune how pen pressure maps to the brush, and how steady strokes are"),
    c(Cmd::PaintColour, "Paint colour", G::Brush, &[], "channel albedo base color", "Whether the brush and fill paint base colour"),
    c(Cmd::PaintRough, "Paint roughness", G::Brush, &[], "channel rough shiny glossy matte", "Whether the brush and fill paint roughness"),
    c(Cmd::PaintMetal, "Paint metalness", G::Brush, &[], "channel metal metallic", "Whether the brush and fill paint metalness"),
    c(Cmd::PaintGlow, "Paint glow", G::Brush, &[], "channel emission emissive glow glowing light luminous luminescence lamp neon screen lava fire led self illumination", "Whether the brush paints glow: light of the paint's own colour, for lamps, screens and lava"),
    c(Cmd::PaintAlpha, "Paint alpha", G::Brush, &[], "channel alpha opacity transparency transparent see through cutout cut out hole holes leaves foliage fence grille clip mask", "Whether the brush paints alpha: how solid the surface is, so parts can be cut away"),
    c(Cmd::PaintCoat, "Paint clear coat", G::Brush, &[], "channel clearcoat clear coat varnish lacquer gloss glossy car paint polish shine wet", "Whether the brush paints clear coat: a glossy varnish over the surface"),
    c(Cmd::PaintSheen, "Paint sheen", G::Brush, &[], "channel sheen velvet cloth fabric fuzz rim soft satin", "Whether the brush paints sheen: the soft light along the edges of cloth and velvet"),
    c(Cmd::PaintSubsurface, "Paint subsurface", G::Brush, &[], "channel subsurface scattering sss translucent translucency skin wax leaves leaf marble jade candle", "Whether the brush paints subsurface: light passing into skin, wax and leaves, softened and warmed"),
    c(Cmd::PaintAniso, "Paint anisotropy", G::Brush, &[], "channel anisotropy anisotropic brushed metal hair satin stretched highlight grain direction flow", "Whether the brush paints anisotropy: highlights stretched across a grain that runs the way you stroke, as on brushed metal, hair and satin"),
    c(Cmd::PaintTransmission, "Paint transmission", G::Brush, &[], "channel transmission transmissive glass water ice window bottle clear frosted plastic milk tea refraction ior bend", "Whether the brush paints transmission: how much light passes through, for glass, water, frosted plastic and tea; the colour you paint is the tint"),
    c(Cmd::Wetness, "Paint wetness", G::Layers, &[], "wet wetness damp rain puddle puddles water soaked dark glossy", "A Wet layer and the brush set for it: wherever you paint goes darker and glossier, as wet surfaces do"),
    c(Cmd::PaintHeight, "Paint height", G::Brush, &[], "channel bump bumps displacement normal", "Whether the brush and fill paint height (bumps)"),
    // Layers
    c(Cmd::NewPaintLayer, "New paint layer", G::Layers, &[], "add create blank empty", "Add an empty layer above the selected one, for the brush"),
    c(Cmd::NewFillLayer, "New fill layer", G::Layers, &[], "add create solid base", "Add a layer of one colour and material everywhere"),
    c(Cmd::NewFilter(FK::Blur), "New filter: Blur", G::Layers, &[], "filter blur soften smooth gaussian defocus layer", "Add a filter that softens what's under it; change or hide it any time"),
    c(Cmd::NewFilter(FK::Sharpen), "New filter: Sharpen", G::Layers, &[], "filter sharpen crisp unsharp detail layer", "Add a filter that crisps up the detail under it; change or hide it any time"),
    c(Cmd::NewFilter(FK::Levels), "New filter: Levels", G::Layers, &[], "filter levels contrast black white point gamma roughness height layer", "Add a filter that sets black, white and the tones between, for colour, roughness, metal or height"),
    c(Cmd::NewFilter(FK::HueSaturation), "New filter: Hue and saturation", G::Layers, &[], "filter hue saturation vivid brightness colour color shift tint layer", "Add a filter that turns the hue and changes how vivid and bright the colour under it is"),
    c(Cmd::NewFilter(FK::Warp), "New filter: Warp", G::Layers, &[], "filter warp distort noise wobble displace layer", "Add a filter that pushes what's under it about, by a noise or along the painted height"),
    c(Cmd::Generator, "Pattern generator…", G::Brush, &[], "procedural pattern generate bricks planks tiles hexagons stones cobblestones cobbles paving noise stripes checker dots tile", "Make bricks, planks, tiles, stones, stripes and more from a few settings, then paint or fill with them"),
    c(Cmd::ResetMaterial, "Reset this material's settings", G::Brush, &[], "forget remembered scale turn height glow alpha default start again material texture", "Put the brush's material back to how it starts: its scale, turn and effects as if you'd never changed them"),
    c(Cmd::FillNewLayer, "New material layer", G::Layers, &[], "fill material texture steel rust wood leather concrete layer whole", "A new layer filled with the brush's material or texture, inside the selection if there is one"),
    c(Cmd::MaterialAge(0), "Material age: as new", G::Layers, &[], "age new clean fresh shiny untarnished material layer", "The selected layer's starter material as it comes, with no tarnish, rust, fading or grime"),
    c(Cmd::MaterialAge(1), "Material age: weathered", G::Layers, &[], "age old weathered tarnish patina rust verdigris lichen moss faded sun bleached grime dirt streaks stains material layer", "Age the selected layer's starter material part way: tarnish, rust, patina, lichen or fading creep in from the low spots, and grime runs down"),
    c(Cmd::MaterialAge(2), "Material age: old", G::Layers, &[], "age old ancient weathered tarnish patina rust verdigris lichen moss faded sun bleached grime dirt streaks stains material layer", "Age the selected layer's starter material all the way: tarnished, rusted, faded or grown over"),
    c(Cmd::MaterialWear(0), "Material wear: none", G::Layers, &[], "wear new unworn unscratched clean material layer", "The selected layer's starter material with no added scratches, chips or worn edges"),
    c(Cmd::MaterialWear(1), "Material wear: some", G::Layers, &[], "wear worn scratches scratched chips chipped scuffs scuffed rubbed polished trodden material layer", "Wear the selected layer's starter material part way: scratches, chips, scuffs and high spots rubbed smooth or through the paint"),
    c(Cmd::MaterialWear(2), "Material wear: heavy", G::Layers, &[], "wear worn heavy battered scratches scratched chips chipped scuffs scuffed rubbed polished trodden material layer", "Wear the selected layer's starter material hard: paint and plating worn through, stone chipped, ground trodden flat"),
    c(Cmd::ImportImages, "Add images as layers…", G::Layers, &[], "import texture textures png jpg tga picture photo albedo diffuse layers drag drop several my add", "Each image becomes a layer laid along the UVs; you can also drop images on the window"),
    c(Cmd::AddMask, "Add mask", G::Layers, &[], "layer hide stencil", "Give the selected layer a mask and start painting it"),
    c(Cmd::MaskFromSelection, "Mask from selection", G::Layers, &[], "selection hide stencil layer mask", "Give the selected layer a mask that shows it only where the selection is"),
    c(Cmd::MaskMode, "Mask mode", G::Layers, &[key(Key::M)], "mask edit paint hide reveal stencil cut out", "Every tool paints the selected layer's mask instead: dark hides the layer, light shows it"),
    c(Cmd::MaskFollowsPaint, "Mask from the paint under it", G::Layers, &[], "anchor anchors follow follows react height dents dent scratches scratch painted wear grime live edges hollows smart mask", "Show the selected layer round what's painted under it, live: wear on the rims of painted dents, grime in painted scratches"),
    c(Cmd::MaskFrom(MF::Edges), "Mask from edges", G::Layers, &[], "wear worn chipped chips edge edges scratched paint wear smart mask curvature", "Show the selected layer on the model's outer edges, as worn paint and chipped corners"),
    c(Cmd::MaskFrom(MF::Crevices), "Mask from crevices", G::Layers, &[], "grime cavity occlusion ao corners gaps creases dirty smart mask", "Show the selected layer where light doesn't reach: grime in the creases"),
    c(Cmd::MaskFrom(MF::Thin), "Mask from thickness", G::Layers, &[], "thickness thin translucent subsurface smart mask", "Show the selected layer where the model is thin"),
    c(Cmd::MaskFrom(MF::FacingUp), "Mask from what faces up", G::Layers, &[], "snow dust moss top upward sky rain leaves bird smart mask", "Show the selected layer on surfaces facing the sky: dust, snow, moss"),
    c(Cmd::MaskFrom(MF::LowDown), "Mask from low down", G::Layers, &[], "dirt mud ground bottom splash floor low smart mask", "Show the selected layer on the lower part of the model, fading upwards: dirt and mud"),
    c(Cmd::Practice(0), "Practise: Wooden crate", G::Help, &[], "practice practise tutorial learn lesson beginner first steps crate box", "Open a wooden crate and learn the basics step by step: a base material, layers, dirt and worn edges"),
    c(Cmd::Practice(1), "Practise: Industrial barrel", G::Help, &[], "practice practise tutorial learn lesson barrel smart material rust decal", "Open a barrel and learn smart materials, rust and decals step by step"),
    c(Cmd::Practice(2), "Practise: Painted chair", G::Help, &[], "practice practise tutorial learn lesson chair mask chipped paint folder", "Open a chair and learn painting over wood with masks, chipping and folders, step by step"),
    c(Cmd::Practice(3), "Practise: Treasure chest", G::Help, &[], "practice practise tutorial learn lesson chest colour id metal varnish coat", "Open a treasure chest and learn masks from colour IDs and clear coat, step by step"),
    c(Cmd::Practice(4), "Practise: Lantern", G::Help, &[], "practice practise tutorial learn lesson lantern glow emission cut out brushed", "Open a lantern and learn glow, cut-outs and brushed metal, step by step"),
    c(Cmd::Practice(5), "Practise: Avocado", G::Help, &[], "practice practise tutorial learn lesson avocado fruit subsurface sheen organic", "Open an avocado and learn subsurface and sheen for organic surfaces, step by step"),
    c(Cmd::Smart(0), "Smart material: Worn painted metal", G::Layers, &[], "smart material worn paint chipped edges steel grime metal", "Steel under paint worn off the edges, with grime in the creases, in a folder"),
    c(Cmd::Smart(1), "Smart material: Rusty iron", G::Layers, &[], "smart material rust rusty iron corroded old dirt", "Iron with rust in the creases and dirt low down, in a folder"),
    c(Cmd::Smart(2), "Smart material: Mossy stone", G::Layers, &[], "smart material moss mossy stone rock granite overgrown", "Granite with moss on what faces up, in a folder"),
    c(Cmd::Smart(3), "Smart material: Snowy wood", G::Layers, &[], "smart material snow snowy wood winter frost", "Wood with snow on what faces up, in a folder"),
    c(Cmd::Smart(4), "Smart material: Muddy rubber", G::Layers, &[], "smart material mud muddy rubber tyre tire boots", "Rubber with mud splashed up from the ground, in a folder"),
    c(Cmd::Smart(5), "Smart material: Weathered concrete", G::Layers, &[], "smart material weathered concrete grime moss old", "Concrete with grime in the creases and moss on top, in a folder"),
    c(Cmd::SaveSmartMaterial, "Save folder as Smart Material", G::Layers, &[], "smart material save folder own library keep reuse share preset template stack", "Keep the selected folder's layers, materials, blend modes and smart masks as a smart material on the Materials shelf, for any model. Hand-painted layers can't come along"),
    c(Cmd::SaveSmartMask, "Save mask as Smart Mask", G::Layers, &[], "smart mask save own library keep reuse share preset recipe wear", "Keep the selected layer's smart mask (its generator and sliders) on the Materials shelf, to put on a layer of any model"),
    c(Cmd::ImportSmart, "Import smart material or mask", G::Layers, &[], "smart material mask import open file share umbersmart load", "Add smart materials and masks from .umbersmart files someone shared"),
    c(Cmd::MaskFromId, "Mask from colour ID", G::Layers, &[], "id map idmap material part piece pick mask", "Click a part of the model: the selected layer shows only on parts with the same colour ID"),
    c(Cmd::NewFolder, "New folder", G::Layers, &[ctrl(Key::G)], "group folder layers organise organize together set", "Put the selected layer in a new folder; the folder's eye, opacity and mask then work on everything in it"),
    c(Cmd::LeaveFolder, "Take out of the folder", G::Layers, &[ctrl_shift(Key::G)], "ungroup folder remove out unfolder", "Take the selected layer out of its folder, or a folder's layers out of it"),
    c(Cmd::RenameLayer, "Rename layer", G::Layers, &[key(Key::F2)], "name title label call", "Give the selected layer a name of its own. Double-clicking a layer does it too"),
    c(Cmd::DuplicateLayer, "Duplicate layer", G::Layers, &[], "copy clone", "Copy the selected layer"),
    c(Cmd::MergeDown, "Merge down", G::Layers, &[], "merge combine join flatten layers one together", "Put the selected layer into the one under it, so the two are one layer that looks as they did"),
    c(Cmd::FlattenFolder, "Flatten folder", G::Layers, &[], "merge combine join flatten group folder one layer together", "Make the selected folder one paint layer, looking as the folder did"),
    c(Cmd::AlphaLock, "Alpha lock", G::Layers, &[key(Key::Slash)], "lock transparency preserve protect keep inside shape opacity", "Paint only where the selected layer already has paint, and leave how solid it is alone: shade or recolour a shape without spilling over its edge"),
    c(Cmd::CopyLayer, "Copy layer for another material", G::Layers, &[], "copy layer folder material between across duplicate move", "Keep the selected layer or folder, to paste into this material or any other"),
    c(Cmd::PasteLayer, "Paste layer", G::Layers, &[], "paste layer folder material between across", "Put the layer or folder you copied above the selected layer, in this material or another"),
    c(Cmd::DeleteLayer, "Delete layer", G::Layers, &[], "remove trash bin", "Remove the selected layer"),
    c(Cmd::LayerUp, "Move layer up", G::Layers, &[], "raise order above forward", "Move the selected layer above the one over it"),
    c(Cmd::LayerDown, "Move layer down", G::Layers, &[], "lower order below backward", "Move the selected layer below the one under it"),
    // View
    c(Cmd::Frame, "Frame the model", G::View, &[key(Key::F)], "fit zoom focus center centre reset camera home", "Bring the whole model into view"),
    c(Cmd::CameraSettings, "Camera settings…", G::View, &[], "navigation navigate turn rotate orbit pivot zoom pan move model view options trackball turntable momentum", "Choose how dragging turns the model and how scrolling zooms"),
    c(Cmd::TurnAbout(Pivot::Cursor), "Turn about what you grab", G::View, &[], "rotate orbit pivot point under cursor mouse pick natural hold object camera", "The point under the cursor stays put while the model turns about it"),
    c(Cmd::TurnAbout(Pivot::Centre), "Turn about the model's centre", G::View, &[], "rotate orbit pivot center centre middle classic camera", "The model always turns about its own middle"),
    c(Cmd::Turning(Turning::Turntable), "Turning keeps up up", G::View, &[], "turntable rotate orbit level upright horizon camera", "Sideways drags turn about the vertical, so the model never tips over"),
    c(Cmd::Turning(Turning::Free), "Free turning", G::View, &[], "trackball arcball tumble roll rotate orbit any direction upside down camera", "The model rolls whichever way you drag, like a ball under your hand"),
    c(Cmd::ZoomToCursor, "Zoom towards the cursor", G::View, &[], "scroll wheel dolly zoom mouse point camera", "Scrolling zooms towards what's under the cursor, not the middle of the view"),
    c(Cmd::SpinOnFlick, "Keep turning after a flick", G::View, &[], "momentum inertia spin spinning stop throw coast ease glide camera", "Let go mid-drag and the model turns on for a moment, then settles"),
    c(Cmd::ResetLighting, "Reset lighting", G::View, &[], "default defaults restore exposure rotation shadow environment hdri back", "Put the lighting back as Umber starts: the Studio rig, exposure 1, the floor shadow at half"),
    c(Cmd::LightingPanel, "Lighting…", G::View, &[], "light lights rig environment hdri sun lamp studio shadow turntable", "How the model is lit: a light rig or an HDRI, a floor shadow and the turntable"),
    c(Cmd::PartsPanel, "Parts…", G::View, &[key(Key::P)], "objects pieces solo isolate materials hierarchy nodes meshes eye visible", "The model's parts and materials as its file has them, each with an eye to hide it and a Solo to show only it, to paint what's behind or inside"),
    c(Cmd::HidePart, "Hide a piece of the model", G::View, &[key(Key::J)], "hide piece object lid cover remove out of the way tap click inside behind", "Tap the model: the part you tap is hidden, so you can paint what's behind it. Holding the key and tapping does the same. Hiding is only the view; the export has every part"),
    c(Cmd::IsolatePart, "Show only one piece", G::View, &[shift(Key::J)], "isolate solo only piece object alone focus tap click", "Tap the model: only the part you tap stays, the rest is hidden; tap it again to bring everything back"),
    c(Cmd::ShowAllParts, "Show everything again", G::View, &[ctrl(Key::J)], "show all unhide parts everything reset back visible solo", "Bring back every hidden part and material"),
    c(Cmd::Light(LightPreset::Studio), "Studio light", G::View, &[], "lighting rig even warm key cool fill rim", "A warm key, a cool fill and a rim light: even, for painting"),
    c(Cmd::Light(LightPreset::Outdoor), "Outdoor light", G::View, &[], "lighting sun sunlight sunny sky daylight outside", "High sun and blue sky, as a prop sits in a game's daylight"),
    c(Cmd::Light(LightPreset::Dramatic), "Dramatic light", G::View, &[], "lighting low strong rim moody contrast", "A low, strong key with a bright rim and little fill, to check height and edges"),
    c(Cmd::Light(LightPreset::Soft), "Soft light", G::View, &[], "lighting overcast even flat diffuse", "Overcast: light from everywhere, few shadows, to judge colour"),
    c(Cmd::LoadEnvironment, "Load HDRI environment…", G::View, &[], "hdr exr panorama skybox ibl image based lighting reflection", "Light the model from an HDR panorama, the way a game scene would"),
    c(Cmd::Mirror(Axis::X), "Mirror across X", G::Brush, &[], "symmetry symmetric mirror both sides left right", "Paint the other side too, mirrored left to right; with Y or Z as well it paints four or eight ways"),
    c(Cmd::Mirror(Axis::Y), "Mirror across Y", G::Brush, &[], "symmetry symmetric mirror top bottom up down", "Paint the other side too, mirrored top to bottom"),
    c(Cmd::MirrorCentre, "Pick the mirror centre", G::Brush, &[], "symmetry mirror centre center point origin pivot plane custom offset", "Tap the model where the mirrors should cross, for a part that isn't in the model's middle"),
    c(Cmd::Radial(Axis::X), "Radial round X", G::Brush, &[], "symmetry symmetric radial rotational round copies wheel gear rim barrel dome circular spin turn n-fold", "Paint copies of every stroke turned round the left to right axis, like spokes: pick how many with Radial copies"),
    c(Cmd::Radial(Axis::Y), "Radial round Y", G::Brush, &[], "symmetry symmetric radial rotational round copies wheel gear rim barrel dome circular spin turn n-fold up vertical", "Paint copies of every stroke turned round the up and down axis: a barrel's hoops, a dome, a shield seen from above"),
    c(Cmd::Radial(Axis::Z), "Radial round Z", G::Brush, &[], "symmetry symmetric radial rotational round copies wheel gear rim barrel dome circular spin turn n-fold", "Paint copies of every stroke turned round the front to back axis, like a wheel seen from the front"),
    c(Cmd::RadialCount(3), "Radial copies: 3", G::Brush, &[], "symmetry radial rotational three triangle n-fold", "Make 3 copies of each stroke round the axis"),
    c(Cmd::RadialCount(4), "Radial copies: 4", G::Brush, &[], "symmetry radial rotational four square n-fold", "Make 4 copies of each stroke round the axis"),
    c(Cmd::RadialCount(5), "Radial copies: 5", G::Brush, &[], "symmetry radial rotational five pentagon star n-fold", "Make 5 copies of each stroke round the axis"),
    c(Cmd::RadialCount(6), "Radial copies: 6", G::Brush, &[], "symmetry radial rotational six hexagon n-fold", "Make 6 copies of each stroke round the axis"),
    c(Cmd::RadialCount(8), "Radial copies: 8", G::Brush, &[], "symmetry radial rotational eight octagon n-fold", "Make 8 copies of each stroke round the axis"),
    c(Cmd::RadialCount(10), "Radial copies: 10", G::Brush, &[], "symmetry radial rotational ten n-fold", "Make 10 copies of each stroke round the axis"),
    c(Cmd::RadialCount(12), "Radial copies: 12", G::Brush, &[], "symmetry radial rotational twelve dozen clock n-fold", "Make 12 copies of each stroke round the axis"),
    c(Cmd::RadialCount(16), "Radial copies: 16", G::Brush, &[], "symmetry radial rotational sixteen n-fold", "Make 16 copies of each stroke round the axis"),
    c(Cmd::MirrorMiddle, "Mirror centre back to the middle", G::Brush, &[], "symmetry mirror centre center reset middle default", "Put the mirrors back through the model's middle"),
    c(Cmd::Mirror(Axis::Z), "Mirror across Z", G::Brush, &[], "symmetry symmetric mirror front back", "Paint the other side too, mirrored front to back"),
    c(Cmd::RadialMenu, "Tool wheel", G::Tools, &[key(Key::Q)], "radial pie menu wheel pen express key quick tools ring", "Tools in a ring round the pointer, to pick one without reaching for the rail: good on an express key or pen button"),
    c(Cmd::TogglePanels, "Hide the panels", G::View, &[key(Key::Backslash)], "fold collapse panels away brush bar full screen room small screen tablet declutter", "Fold the layers panel and the brush bar away for more room; again to bring them back"),
    c(Cmd::UiScale(0), "Interface: small", G::View, &[], "ui scale size interface zoom smaller tablet", "Draw the panels and buttons smaller, for a big monitor"),
    c(Cmd::UiScale(1), "Interface: normal", G::View, &[], "ui scale size interface zoom default reset", "Draw the panels and buttons at their usual size"),
    c(Cmd::UiScale(2), "Interface: large", G::View, &[], "ui scale size interface zoom bigger tablet 8 inch small screen", "Draw the panels and buttons bigger, for a small tablet screen"),
    c(Cmd::UiScale(3), "Interface: extra large", G::View, &[], "ui scale size interface zoom huge biggest touch", "Draw the panels and buttons bigger still, for touch and pen on a small screen"),
    c(Cmd::LightTheme(false), "Interface: dark", G::View, &[], "theme dark mode night colour color scheme umber brass black appearance", "Draw the panels dark, for long painting sessions"),
    c(Cmd::LightTheme(true), "Interface: light", G::View, &[], "theme light mode bright day parchment paper white colour color scheme appearance", "Draw the panels light, like paper, for bright rooms"),
    c(Cmd::TextureSize(0), "Texture size: 512", G::Uv, &[], "resolution 512 texture size tiny smallest", "Paint every material at 512 texels across: for tiny props and phones"),
    c(Cmd::TextureSize(1), "Texture size: 1K", G::Uv, &[], "resolution 1024 texture size small low", "Paint every material at 1024 texels across: light on memory, for small props"),
    c(Cmd::TextureSize(2), "Texture size: 2K", G::Uv, &[], "resolution 2048 texture size default", "Paint every material at 2048 texels across"),
    c(Cmd::TextureSize(3), "Texture size: 4K", G::Uv, &[], "resolution 4096 texture size high detail", "Paint every material at 4096 texels across, for finer detail"),
    c(Cmd::TextureSize(4), "Texture size: 8K", G::Uv, &[], "resolution 8192 texture size highest hero", "Paint every material at 8192 texels across: the finest detail, and about 1 GB of video memory a paint layer"),
    c(Cmd::MaterialSize(0), "This material's size: 512", G::Uv, &[], "resolution 512 texture size material set prop small", "Paint just this material at 512 texels across, leaving the others as they are"),
    c(Cmd::MaterialSize(1), "This material's size: 1K", G::Uv, &[], "resolution 1024 texture size material set prop", "Paint just this material at 1024 texels across"),
    c(Cmd::MaterialSize(2), "This material's size: 2K", G::Uv, &[], "resolution 2048 texture size material set", "Paint just this material at 2048 texels across"),
    c(Cmd::MaterialSize(3), "This material's size: 4K", G::Uv, &[], "resolution 4096 texture size material set hero", "Paint just this material at 4096 texels across"),
    c(Cmd::MaterialSize(4), "This material's size: 8K", G::Uv, &[], "resolution 8192 texture size material set hero", "Paint just this material at 8192 texels across"),
    c(Cmd::FlatView, "Texture view", G::View, &[key(Key::Tab)], "flat 2d uv texture unwrapped paint layout square image", "Lay the texture out flat and paint, fill and select on it; again to stand the model back up"),
    c(Cmd::SideBySide, "Model and layout side by side", G::View, &[shift(Key::Tab)], "split uv editor layout model both linked two views compare 2d 3d", "The model on the left and its texture laid flat on the right, linked: what's under the pen on one lights up on the other. Paint in either"),
    c(Cmd::Turntable, "Turntable", G::View, &[key(Key::T)], "spin model rotate turn around orbit showcase present spinning", "Turn the model slowly round, to look it over"),
    c(Cmd::View(ViewMode::Lit), "Lit view", G::View, &[], "lighting shaded render pbr material", "See the model lit, as it will look in the game"),
    c(Cmd::View(ViewMode::Colour), "Colour view", G::View, &[], "albedo base unlit flat diffuse color", "See only the base colour, without lighting"),
    c(Cmd::View(ViewMode::UvCheck), "UV checker view", G::View, &[], "checker grid stretch distortion", "Cover the model in a checker to show how its UVs stretch"),
    c(Cmd::View(ViewMode::Stretch), "Stretch view", G::View, &[], "uv stretch distortion heat map heatmap squash", "Colour the model by how much its UVs stretch the texture: blue none, red badly"),
    c(Cmd::View(ViewMode::Normals), "Normals view", G::View, &[], "normal bumps", "Show which way each part of the surface faces"),
    c(Cmd::Snap(Snap::Front), "Front view", G::View, &[key(Key::Num1)], "camera snap straight axis orthographic numpad blender", "Look at the model straight from the front, drawn without perspective"),
    c(Cmd::Snap(Snap::Back), "Back view", G::View, &[ctrl(Key::Num1)], "camera snap straight axis orthographic numpad blender behind rear", "Look at the model straight from behind, drawn without perspective"),
    c(Cmd::Snap(Snap::Right), "Right view", G::View, &[key(Key::Num3)], "camera snap straight axis orthographic numpad blender side", "Look at the model straight from its right, drawn without perspective"),
    c(Cmd::Snap(Snap::Left), "Left view", G::View, &[ctrl(Key::Num3)], "camera snap straight axis orthographic numpad blender side", "Look at the model straight from its left, drawn without perspective"),
    c(Cmd::Snap(Snap::Top), "Top view", G::View, &[key(Key::Num7)], "camera snap straight axis orthographic numpad blender above plan", "Look straight down on the model, drawn without perspective"),
    c(Cmd::Snap(Snap::Bottom), "Bottom view", G::View, &[ctrl(Key::Num7)], "camera snap straight axis orthographic numpad blender below underneath", "Look straight up at the model from below, drawn without perspective"),
    c(Cmd::Ortho, "Orthographic view", G::View, &[key(Key::Num5)], "perspective ortho orthographic projection flat parallel camera toggle numpad blender", "Draw the model without perspective, so straight stripes and decals paint straight; again for perspective"),
    c(Cmd::CycleView(false), "Next view", G::View, &[key(Key::V)], "cycle channel solo maps step switch c key substance", "Step through the views: lit, colour, then roughness, metal, height and the other maps on their own"),
    c(Cmd::CycleView(true), "Previous view", G::View, &[shift(Key::V)], "cycle channel solo maps step back switch", "Step back through the views"),
    c(Cmd::View(ViewMode::Roughness), "Roughness view", G::View, &[], "rough smooth gloss glossy matte solo channel grey", "See only how rough or glossy each part is: black is polished, white is rough"),
    c(Cmd::View(ViewMode::Metal), "Metal view", G::View, &[], "metallic metalness solo channel grey dielectric", "See only which parts are metal: white is metal, black is not. A smudge on a plain surface shows at once"),
    c(Cmd::View(ViewMode::Height), "Height view", G::View, &[], "bump displacement depth relief solo channel grey", "See only the height map: white is high, black is low"),
    c(Cmd::View(ViewMode::Occlusion), "AO view", G::View, &[], "occlusion cavity creases shadow solo channel grey", "See only the occlusion painted into the material: dark where light is shut out"),
    c(Cmd::View(ViewMode::Glow), "Glow view", G::View, &[], "emission emissive emit light solo channel", "See only what glows, in the colour it gives off"),
    c(Cmd::View(ViewMode::Alpha), "Alpha view", G::View, &[], "opacity opaque cutout transparent see through solo channel grey", "See only the alpha: white stays, black is cut away"),
    c(Cmd::View(ViewMode::Curvature), "Curvature view", G::View, &[], "bake baked convex edges cavity solo channel grey", "See the baked curvature: lighter on edges that stick out, darker in creases"),
    c(Cmd::View(ViewMode::Thickness), "Thickness view", G::View, &[], "bake baked thin wall solo channel grey", "See the baked thickness: white where the model is thin"),
    c(Cmd::View(ViewMode::BakedOcclusion), "Baked AO view", G::View, &[], "bake baked occlusion solo channel grey", "See the occlusion baked from the model's shape"),
    c(Cmd::View(ViewMode::BakedNormal), "Baked normal view", G::View, &[], "bake baked world normal direction facing colour rgb solo channel", "See the world-space normal baked from the model, in the colours the exported map has: which way each point faces"),
    c(Cmd::View(ViewMode::ColourId), "Colour ID view", G::View, &[], "bake baked colour id ids parts objects mask random solo channel", "See the colour ID the bake gave each part of the model, the colours Object select by colour ID picks by; black where no part was found"),
    c(Cmd::Wireframe, "Wireframe", G::View, &[key(Key::Z)], "triangles edges topology mesh lines polygons overlay opacity", "Draw the model's triangle edges over it, to paint panel lines and trim along the topology"),
    c(Cmd::Occlusion, "Contact shading", G::View, &[], "ambient occlusion ssao contact shadows creases crevices darken touching depth", "Creases, corners and where parts touch darken, and the main light's shadow falls where shapes meet, worked out from the view each frame"),
    c(Cmd::Parallax, "Show height as depth", G::View, &[], "parallax occlusion pom relief depth height bumps displacement 3d", "Bricks, rivets and planks stand up and hide what's behind them as the view turns, not just catch the light"),
    c(Cmd::Stats, "Frame and GPU stats", G::View, &[key(Key::F3)], "fps performance profiler frame time speed slow lag debug overlay hud gpu cpu memory vram triangles draw calls", "Show how long each frame takes, and where the time and memory go"),
    c(Cmd::Workspace(Workspace::Paint), "Paint workspace", G::View, &[], "painting layers", "The brush, layers and colour"),
    c(Cmd::Workspace(Workspace::Uv), "UV workspace", G::View, &[], "uvs layout health islands", "Check and redo how the model lies on its texture"),
    c(Cmd::Workspace(Workspace::Materials), "Materials workspace", G::View, &[], "library materials shelf steel rust wood leather graph nodes", "The material library: starter materials to paint with or fill a layer with"),
    c(Cmd::Workspace(Workspace::Export), "Export workspace", G::View, &[], "output godot files size", "Where exports go, at what size, and every file written"),
    // UVs
    c(Cmd::Unwrap(UnwrapMethod::Auto), "Auto-unwrap", G::Uv, &[], "uv unwrap layout seams flatten atlas", "Cut the model into pieces that lie flat and lay them out (with Hide seams on, where a player won't see the cuts)"),
    c(Cmd::MarkSeams, "Mark seams", G::Uv, &[], "seam cut edge split uv unwrap where to cut mark", "Click edges on the model to mark where unwrapping must cut; again to stop"),
    c(Cmd::DensityView, "Texel density view", G::Uv, &[], "texel density resolution px/m pixels per metre consistent uneven heat colour islands", "Colour each island by how many texels it gets for its size: blue fewer than the rest of the model, red more"),
    c(Cmd::MatchDensity, "Match texel density", G::Uv, &[], "texel density same equal resolution scale islands even consistent", "Scale the picked islands to the density of the one picked first, or with one picked, to the rest of the model's"),
    c(Cmd::HideSeams, "Hide seams when unwrapping", G::Uv, &[], "hide hidden seams seam cuts cut invisible unseen back underside underneath crease creases auto unwrap visible place where", "Auto unwrap cuts in creases, underneath and round the back (away from where you're looking), so a player won't see the seams"),
    c(Cmd::MoveToNewTile, "Move islands to a new UDIM tile", G::Uv, &[], "udim tile tiles new move send picked islands texture set material 1002 resolution texels", "The picked islands, and their paint on every layer, go to a new UDIM tile: a texture set of its own (Body 1002), packed to fill it"),
    c(Cmd::JoinTiles, "Join UDIM tiles into one material", G::Layers, &[], "udim tile tiles join one material share stack layers combine together merge separate split 1001 1002 old project different missing empty add", "Make the tiles of a material (Body 1001, Body 1002) share one stack of layers, so a layer, fill or adjustment reaches every tile and a stroke carries on over a tile's border. Tiles with different layers join too: a tile that lacks a layer gets an empty one, and every tile keeps its own paint"),
    c(Cmd::PackOverTiles, "Pack over several UDIM tiles", G::Uv, &[], "udim tile tiles pack spread share over across several many more resolution texture sets materials repack split", "Share this material's islands out over 2, 3 or 4 UDIM tiles, about the same surface on each, and pack each tile to fill its own texture set. The paint goes with them"),
    c(Cmd::PackIntoSpace, "Pack islands into empty space", G::Uv, &[], "pack place fit picked islands empty space gap room without moving rest repack", "Lay the picked islands out again in the room the others leave, and leave the others where they are"),
    c(Cmd::ArrangeIslands, "Arrange UV islands", G::Uv, &[], "uv island move pick select edit layout rearrange straighten pin flip rotate", "Pick UV islands in the texture view to move, straighten, turn, flip or pin them; the paint moves with them"),
    c(Cmd::UvPick(0), "Pick UV islands", G::Uv, &[], "uv island pick select whole layout arrange", "Arrange the layout a whole island at a time"),
    c(Cmd::UvPick(1), "Pick UV points", G::Uv, &[], "uv point vertex vertices pick select move edit layout snap pixel soft", "Pick single UV points, on the model or in the texture view, to move, turn and scale; the paint moves with them"),
    c(Cmd::UvPick(2), "Pick UV edges", G::Uv, &[], "uv edge line pick select move edit layout straight", "Pick UV edges, on the model or in the texture view, to move, turn and scale; the paint moves with them"),
    c(Cmd::UvPick(3), "Pick UV faces", G::Uv, &[], "uv face polygon quad pick select move edit layout", "Pick UV faces, on the model or in the texture view, to move, turn and scale; the paint moves with them"),
    c(Cmd::UvRelax, "Relax UVs", G::Uv, &[], "relax smooth stretch minimize minimise even out uv layout arap", "Take the stretch out of what's picked, so the texture lies evenly on the model; pinned points stay put"),
    c(Cmd::UvUnfold, "Unfold UVs", G::Uv, &[], "unfold unwrap again lay flat lscm live unwrap pins island", "Lay the islands of what's picked out again from their seams, as they'd unwrap on their own, keeping pinned points where they are"),
    c(Cmd::UvStraightenStrip, "Straighten UV strip", G::Uv, &[], "straighten strip follow active quads belt trim grid rectangle straight uv", "Lay a run of four-sided faces out as a straight grid, so a trim or tiling texture runs straight along a belt, pipe or edge"),
    c(Cmd::UvBrush(0), "UV Grab brush", G::Uv, &[], "uv sculpt grab push drag brush layout points pressure", "Drag the layout's points along with the pen, those under the middle of the brush the furthest"),
    c(Cmd::UvBrush(1), "UV Relax brush", G::Uv, &[], "uv sculpt relax smooth even brush layout points pressure", "Brush over the layout to even its points out where it's bunched or stretched"),
    c(Cmd::UvBrush(2), "UV Pinch brush", G::Uv, &[], "uv sculpt pinch gather pull brush layout points pressure", "Brush over the layout to draw its points in toward the pen"),
    c(Cmd::UvMakeIsland, "Make UV island", G::Uv, &[], "make island new chart region paint faces unwrap part cut out uv", "Cut the picked faces out of their islands as one of their own, laid flat; paint faces in by dragging over the model in Faces"),
    c(Cmd::StackIslands, "Stack alike islands", G::Uv, &[], "stack overlap share same identical copies mirror bolts rivets texels uv islands", "Lay islands the same shape on the model (every bolt, both halves of a mirrored part) over each other, so they share texels and paint; with one picked, everything its shape joins it"),
    c(Cmd::UnstackIslands, "Unstack islands", G::Uv, &[], "unstack separate spread apart overlap copies uv islands", "Spread stacked islands out again, each into space of its own with the paint it showed"),
    c(Cmd::UvStitch, "Stitch UV edges", G::Uv, &[], "stitch join weld sew merge seam uv edge island together", "Bring the island across the picked edges' seam over and join it there, so the texture runs across without a break"),
    c(Cmd::UvSplit, "Split UV edges", G::Uv, &[], "split cut tear seam rip uv edge island apart", "Cut the layout along the picked edges; a piece that comes away moves clear, and the cut is marked as a seam"),
    c(Cmd::UvPinPoints, "Pin UV points", G::Uv, &[], "pin unpin uv point vertex lock hold unfold relax", "Pin the picked points so Relax and Unfold leave them where they are; again to unpin"),
    c(Cmd::StraightenIslands, "Straighten islands", G::Uv, &[], "straighten align square level uv island rotate", "Turn each picked island so it sits square to the texture, wasting less of it"),
    c(Cmd::PinIslands, "Pin islands", G::Uv, &[], "pin lock keep fix freeze uv island repack", "Keep the picked islands where they are when you Unwrap or Repack; the rest are fitted round them"),
    c(Cmd::SeamLoops, "Mark seams by loop", G::Uv, &[], "edge loop ring seam whole all the way round select", "Tap an edge on the model to mark the whole loop it's part of as a seam"),
    c(Cmd::SeamsFromHardEdges, "Seams from hard edges", G::Uv, &[], "hard edges sharp smoothing groups split normals seams mark auto bake normal map", "Mark seams wherever the shading breaks (or, on a model smooth all over, along edges sharper than 60°), so normal maps bake clean"),
    c(Cmd::SeamTrace, "Trace seams", G::Uv, &[], "magnetic lasso path draw trace seam snap crease follow", "Draw roughly along the model and the seam snaps to its edges, keeping to creases"),
    c(Cmd::BakeHighPoly, "Bake from a high-poly model…", G::Uv, &[], "high poly highpoly sculpt detail normal map bake transfer zbrush cage ray low poly game model", "Bake a normal map, occlusion, curvature and thickness from a detailed version of the model onto this one"),
    c(Cmd::Bake, "Bake mesh maps", G::Uv, &[], "ambient occlusion ao curvature thickness world normal cavity edges dirt grime wear smart mask", "Work out occlusion, curvature and thickness from the model's shape, for the material and for masks"),
    c(Cmd::Repack, "Repack UVs", G::Uv, &[], "pack islands tighter space layout", "Keep every island's shape and lay them out tighter"),
    c(Cmd::Unwrap(UnwrapMethod::Planar), "Planar unwrap", G::Uv, &[], "uv flat projection project front", "Lay the model out flat as the camera sees it now"),
    c(Cmd::Unwrap(UnwrapMethod::Box), "Box unwrap", G::Uv, &[], "uv cube triplanar projection hard", "Each face flat from the side it faces most"),
    c(Cmd::Unwrap(UnwrapMethod::Cylinder), "Cylinder unwrap", G::Uv, &[], "uv tube wrap limb bottle projection", "Wrap the model around an axis and unroll it"),
    c(Cmd::Unwrap(UnwrapMethod::Sphere), "Sphere unwrap", G::Uv, &[], "uv globe ball head round projection", "Wrap the model like a globe"),
    // Help
    c(Cmd::History, "Undo history…", G::Edit, &[], "history steps list undo redo go back revert past earlier actions timeline", "Every step you can undo, by name: click one to go back to it"),
    c(Cmd::Preferences, "Preferences…", G::Help, &[ctrl(Key::Comma)], "settings options preferences configure config setup theme appearance interface size scale gear", "Light or dark, how big the interface is, the pen, the camera, keys and tips, in one place"),
    c(Cmd::Palette, "Search commands", G::Help, &[ctrl(Key::K)], "find command palette actions everything menu", "Find any command by typing what you want"),
    c(Cmd::Shortcuts, "Keyboard shortcuts", G::Help, &[key(Key::Questionmark), key(Key::F1)], "keys hotkeys keybindings help cheat sheet rotate orbit turn pan navigate mouse pen", "Every key Umber knows, on one sheet"),
    c(Cmd::HelpUdim, "Help: UDIM tiles", G::Help, &[], "help udim tile tiles 1001 1002 join one material selection mask uv workspace layout explain how", "How a model with UDIM tiles paints: one stack of layers across the tiles, strokes and selections over their borders, and joining an old project"),
    c(Cmd::ResetTips, "Show tips again", G::Help, &[], "hints help tutorial onboarding reset first", "Bring back the tips that show the first time you use something"),
];

pub fn get(cmd: Cmd) -> &'static Command {
    COMMANDS.iter().find(|c| c.cmd == cmd).expect("every command is in the registry")
}

/// Keys set by the person, in place of a command's own (an empty list takes its keys away).
static OVERRIDES: std::sync::RwLock<Vec<(Cmd, Vec<Shortcut>)>> = std::sync::RwLock::new(Vec::new());

/// The keys that run `cmd` now: the person's, else the registry's.
pub fn keys(cmd: Cmd) -> Vec<Shortcut> {
    let o = OVERRIDES.read().unwrap_or_else(|e| e.into_inner());
    o.iter().find(|(c, _)| *c == cmd).map_or_else(|| get(cmd).keys.to_vec(), |(_, k)| k.clone())
}

/// Which command a key press runs, and the shortcut it matched.
pub fn command_for(key: Key, m: egui::Modifiers) -> Option<(Cmd, Shortcut)> {
    COMMANDS.iter().find_map(|c| keys(c.cmd).into_iter().find(|k| k.matches(key, m)).map(|k| (c.cmd, k)))
}

/// Give `cmd` just this key (or none), taking it from whatever had it before.
pub fn bind(cmd: Cmd, key: Option<Shortcut>) {
    let mut changes: Vec<(Cmd, Vec<Shortcut>)> = Vec::new();
    if let Some(k) = key {
        for c in COMMANDS.iter().filter(|c| c.cmd != cmd) {
            let had = keys(c.cmd);
            if had.contains(&k) {
                changes.push((c.cmd, had.into_iter().filter(|x| *x != k).collect()));
            }
        }
    }
    changes.push((cmd, key.into_iter().collect()));
    let mut o = OVERRIDES.write().unwrap_or_else(|e| e.into_inner());
    for (c, k) in changes {
        o.retain(|(x, _)| *x != c);
        o.push((c, k));
    }
}

/// Every key back as Umber comes.
pub fn reset_bindings() {
    OVERRIDES.write().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The person's keys, by command name, for the preferences file.
pub fn saved_bindings() -> Vec<(String, Vec<String>)> {
    let o = OVERRIDES.read().unwrap_or_else(|e| e.into_inner());
    o.iter().map(|(c, k)| (get(*c).name.to_owned(), k.iter().map(|k| k.label()).collect())).collect()
}

/// Put back keys saved by [`saved_bindings`]; names or keys that no longer exist are skipped.
pub fn load_bindings(saved: &[(String, Vec<String>)]) {
    let mut o = OVERRIDES.write().unwrap_or_else(|e| e.into_inner());
    o.clear();
    for (name, labels) in saved {
        if let Some(c) = COMMANDS.iter().find(|c| c.name == name) {
            o.push((c.cmd, labels.iter().filter_map(|l| Shortcut::parse(l)).collect()));
        }
    }
}

/// The main shortcut, written the way the app shows it.
pub fn key_label(cmd: Cmd) -> Option<String> {
    keys(cmd).first().map(|k| k.label())
}

/// "Save (Ctrl+S)", for tooltips.
pub fn tip(cmd: Cmd) -> String {
    let c = get(cmd);
    match key_label(cmd) {
        Some(k) => format!("{} ({k})", c.name.trim_end_matches('…')),
        None => c.name.trim_end_matches('…').to_owned(),
    }
}

// ---------------------------------------------------------------- search

/// Words that say nothing about which command is meant.
const FILLER: &[&str] = &[
    "a", "an", "the", "i", "me", "my", "to", "do", "how", "can", "it", "this", "that", "of", "on", "in", "for", "with", "is", "want", "please",
    "some", "make", "get", "go", "use",
];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// British and American spellings both find the same thing.
fn normalise(w: &str) -> String {
    w.replace("color", "colour")
}

/// Edit distance, with two swapped neighbours counting as one slip, for forgiving typos.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

/// How well one query word fits one word of a command. 0 is no fit.
fn fit(q: &str, w: &str) -> u32 {
    if q == w {
        return 10;
    }
    if w.starts_with(q) {
        return if q.len() >= 2 { 8 } else { 3 };
    }
    let n = q.chars().count();
    if n >= 4 {
        let allowed = if n >= 7 { 2 } else { 1 };
        // A typo in the whole word, or in the start of a longer one ("exprt" for "exporting").
        let head: String = w.chars().take(n).collect();
        if distance(q, w) <= allowed || (n >= 5 && w.chars().count() > n && distance(q, &head) <= allowed) {
            return 4;
        }
    }
    if n >= 3 && w.contains(q) {
        return 3;
    }
    0
}

/// Whether every word of `query` starts one of `text`'s words, or nearly does (one slip in
/// four letters or more, two in seven): for the filters over materials and textures, so
/// "rus" finds Rust but not Brushed steel, and "copepr" still finds Copper.
pub fn loosely_matches(query: &str, text: &[&str]) -> bool {
    let have: Vec<String> = text.iter().flat_map(|t| words(t)).map(|w| normalise(&w)).collect();
    words(query).iter().map(|w| normalise(w)).all(|q| {
        let n = q.chars().count();
        let allowed = match n {
            0..=3 => 0,
            4..=6 => 1,
            _ => 2,
        };
        have.iter().any(|w| {
            if w.starts_with(&q) {
                return true;
            }
            let head: String = w.chars().take(n).collect();
            allowed > 0 && (distance(&q, w) <= allowed || distance(&q, &head) <= allowed)
        })
    })
}

/// How well `query` fits a command: 0 is not at all. Words in the name count most, then
/// the other words, then the group.
pub fn score(command: &Command, query: &str) -> u32 {
    let mut q: Vec<String> = words(query).iter().map(|w| normalise(w)).collect();
    if q.iter().any(|w| !FILLER.contains(&w.as_str())) {
        q.retain(|w| !FILLER.contains(&w.as_str()));
    }
    if q.is_empty() {
        return 1;
    }
    let name: Vec<String> = words(command.name).iter().map(|w| normalise(w)).collect();
    let other: Vec<String> = words(command.words).iter().map(|w| normalise(w)).collect();
    let group = normalise(&command.group.name().to_lowercase());
    let mut total = 0;
    let mut missed = 0;
    let mut exact = false;
    for w in &q {
        let best = name
            .iter()
            .map(|n| fit(w, n) * 3)
            .chain(other.iter().map(|o| fit(w, o) * 2))
            .chain(std::iter::once(fit(w, &group)))
            .max()
            .unwrap_or(0);
        if best == 0 {
            missed += 1;
        }
        exact |= best >= 20;
        total += best;
    }
    // Every word should land somewhere. One stray word is forgiven in a sentence, or beside a
    // word that names the command outright ("save my work").
    if missed > 0 && (missed > 1 || missed == q.len() || !(q.len() >= 3 || exact)) {
        return 0;
    }
    // Anything that fits every word ranks above what fits only some.
    if missed > 0 {
        total /= 2;
    }
    // The whole query at the start of the name beats the same words scattered about.
    let lower = normalise(&command.name.to_lowercase());
    if lower.starts_with(&q.join(" ")) {
        total += 6;
    }
    total
}

/// Commands that fit `query`, best first.
pub fn search(query: &str) -> Vec<Cmd> {
    let mut hits: Vec<(u32, usize)> =
        COMMANDS.iter().enumerate().filter_map(|(i, c)| Some((score(c, query), i)).filter(|(s, _)| *s > 0)).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    // Far weaker fits than the best are noise ("redo" finding "reduce").
    let best = hits.first().map_or(0, |h| h.0);
    hits.retain(|h| h.0 * 3 >= best);
    hits.into_iter().map(|(_, i)| COMMANDS[i].cmd).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Things people actually type, and what each must find in the top three. Add a row every
    /// time somebody can't find something.
    const PHRASES: &[(&str, Cmd)] = &[
        ("save", Cmd::Save),
        ("save my work", Cmd::Save),
        ("save as", Cmd::SaveAs),
        ("open fbx", Cmd::Open),
        ("load a model", Cmd::Open),
        ("reimport the model", Cmd::UpdateModel),
        ("changed the model in blender", Cmd::UpdateModel),
        ("keep paint new version", Cmd::UpdateModel),
        ("export", Cmd::Export),
        ("exprot", Cmd::Export),
        ("send to godot", Cmd::Export),
        ("where does export go", Cmd::ExportFolder),
        ("undo", Cmd::Undo),
        ("oops", Cmd::Undo),
        ("redo", Cmd::Redo),
        ("rotate the model", Cmd::CameraSettings),
        ("orbit", Cmd::CameraSettings),
        ("orbit around the center", Cmd::TurnAbout(Pivot::Centre)),
        ("rotate around pivot", Cmd::TurnAbout(Pivot::Cursor)),
        ("trackball", Cmd::Turning(Turning::Free)),
        ("turntable keeps up up", Cmd::Turning(Turning::Turntable)),
        ("camera options", Cmd::CameraSettings),
        ("stop the model spinning", Cmd::SpinOnFlick),
        ("rubber", Cmd::Tool(Tool::Eraser)),
        ("eyedropper", Cmd::Tool(Tool::Picker)),
        ("blur", Cmd::Tool(Tool::Blur)),
        ("soften the paint", Cmd::Tool(Tool::Blur)),
        ("gradient", Cmd::Tool(Tool::Gradient)),
        ("fade between two colours", Cmd::Tool(Tool::Gradient)),
        ("add this colour to my palette", Cmd::SaveColour),
        ("save a colour", Cmd::SaveColour),
        ("colour palette", Cmd::YourColours),
        ("marquee", Cmd::SelectShape(Shape::Rectangle)),
        ("magic wand", Cmd::SelectShape(Shape::Wand)),
        ("select by colour", Cmd::SelectShape(Shape::Wand)),
        ("lasso", Cmd::SelectShape(Shape::Lasso)),
        ("polygon lasso", Cmd::SelectShape(Shape::Polygon)),
        ("select a mesh piece", Cmd::SelectShape(Shape::Object)),
        ("polygon fill", Cmd::FillReach(crate::app::Reach::Triangle)),
        ("fill one triangle", Cmd::FillReach(crate::app::Reach::Triangle)),
        ("select none", Cmd::Deselect),
        ("export for unity", Cmd::ExportMaps),
        ("unreal", Cmd::ExportMaps),
        ("export textures", Cmd::ExportMaps),
        ("hdri", Cmd::LoadEnvironment),
        ("rust material", Cmd::FillNewLayer),
        ("fill with wood", Cmd::FillNewLayer),
        ("material layer", Cmd::FillNewLayer),
        ("tarnish", Cmd::MaterialAge(1)),
        ("make it old", Cmd::MaterialAge(2)),
        ("scratched", Cmd::MaterialWear(1)),
        ("weathered", Cmd::MaterialAge(1)),
        ("battered", Cmd::MaterialWear(2)),
        ("import texture", Cmd::ImportImages),
        ("add my textures", Cmd::ImportImages),
        ("ambient occlusion", Cmd::Bake),
        ("edge wear", Cmd::Bake),
        ("curvature", Cmd::Bake),
        ("skybox", Cmd::LoadEnvironment),
        ("spin the model", Cmd::Turntable),
        ("paint in 2d", Cmd::FlatView),
        ("8k textures", Cmd::TextureSize(4)),
        ("resolution", Cmd::TextureSize(2)),
        ("symmetry", Cmd::Mirror(Axis::X)),
        ("mirror point", Cmd::MirrorCentre),
        ("edge loop seam", Cmd::SeamLoops),
        ("move uv island", Cmd::ArrangeIslands),
        ("move uv vertex", Cmd::UvPick(1)),
        ("uv edge", Cmd::UvPick(2)),
        ("straighten uvs", Cmd::StraightenIslands),
        ("minimize stretch", Cmd::UvRelax),
        ("live unwrap", Cmd::UvUnfold),
        ("follow active quads", Cmd::UvStraightenStrip),
        ("pin uv vertex", Cmd::UvPinPoints),
        ("sew uv", Cmd::UvStitch),
        ("uv sculpt", Cmd::UvBrush(0)),
        ("rip uv", Cmd::UvSplit),
        ("overlap identical islands", Cmd::StackIslands),
        ("pin uv island", Cmd::PinIslands),
        ("texel density", Cmd::DensityView),
        ("same resolution", Cmd::MatchDensity),
        ("fit in the gap", Cmd::PackIntoSpace),
        ("move to udim tile", Cmd::MoveToNewTile),
        ("seams on the back", Cmd::HideSeams),
        ("spread over udim tiles", Cmd::PackOverTiles),
        ("join udim tiles", Cmd::JoinTiles),
        ("one material for the tiles", Cmd::JoinTiles),
        ("join tiles", Cmd::JoinTiles),
        ("old project tiles apart", Cmd::JoinTiles),
        ("tiles have different layers", Cmd::JoinTiles),
        ("share layers between tiles", Cmd::JoinTiles),
        ("udim help", Cmd::HelpUdim),
        ("how do udims work", Cmd::HelpUdim),
        ("snap to edges", Cmd::SelectShape(Shape::Magnetic)),
        ("magnetic lasso", Cmd::SelectShape(Shape::Magnetic)),
        ("symmetry centre", Cmd::MirrorCentre),
        ("pie menu", Cmd::RadialMenu),
        ("bigger buttons", Cmd::UiScale(2)),
        ("more room", Cmd::TogglePanels),
        ("light mode", Cmd::LightTheme(true)),
        ("dark theme", Cmd::LightTheme(false)),
        ("hexagon pattern", Cmd::Generator),
        ("cobblestones", Cmd::Generator),
        ("flat texture", Cmd::FlatView),
        ("uv editor", Cmd::SideBySide),
        ("split view", Cmd::SideBySide),
        ("light", Cmd::LightingPanel),
        ("hide a part", Cmd::HidePart),
        ("hide the lid", Cmd::HidePart),
                ("solo", Cmd::IsolatePart),
        ("isolate", Cmd::IsolatePart),
        ("unhide", Cmd::ShowAllParts),
        ("sunlight", Cmd::Light(LightPreset::Outdoor)),
        ("move a selection", Cmd::Cut),
        ("duplicate part", Cmd::Copy),
        ("only paint here", Cmd::Tool(Tool::Select)),
        ("paint bucket", Cmd::Tool(Tool::Fill)),
        ("bigger brush", Cmd::BrushBigger),
        ("make the brush smaller", Cmd::BrushSmaller),
        ("brush size", Cmd::BrushBigger),
        ("swap colors", Cmd::SwapColours),
        ("pick a color", Cmd::ColourPanel),
        ("paint with a picture", Cmd::BrushTexture),
        ("brick pattern", Cmd::BrushTexture),
        ("stencil", Cmd::StencilAdjust),
        ("paint with a photo", Cmd::BrushTexture),
        ("load an image to paint", Cmd::OpenBrushTexture),
        ("textured brush", Cmd::BrushTip),
        ("chalk brush", Cmd::BrushTip),
        ("splatter", Cmd::BrushTip),
        ("foliage", Cmd::BrushTip),
        ("scratches", Cmd::BrushTip),
        ("wood grain", Cmd::BrushTip),
        ("brush shape", Cmd::BrushTip),
        ("paper grain", Cmd::BrushTip),
        ("custom brush", Cmd::OpenBrushTip),
        ("save my brush", Cmd::BrushPresets),
        ("quick material adjustments", Cmd::MaterialTab),
        ("move the stencil", Cmd::StencilAdjust),
        ("change the text on my decal", Cmd::EditDecal),
        ("edit text", Cmd::EditDecal),
        ("rasterize text", Cmd::FlattenDecal),
        ("place a photo on the model", Cmd::StencilAdjust),
        ("brush presets", Cmd::BrushPresets),
        ("photoshop brushes", Cmd::ImportBrushes),
        ("import abr", Cmd::ImportBrushes),
        ("decal", Cmd::Tool(Tool::Decal)),
        ("sticker", Cmd::Tool(Tool::Decal)),
        ("put a logo on it", Cmd::Tool(Tool::Decal)),
        ("stamp", Cmd::Tool(Tool::Decal)),
        ("rivets", Cmd::DecalPicture),
        ("decal around corner", Cmd::DecalWrap),
        ("stroke stops at seam", Cmd::AcrossSeams),
        ("bullet holes", Cmd::DecalPicture),
        ("row of rivets", Cmd::DecalPicture),
        ("decal from the view", Cmd::DecalPicture),
        ("gear", Cmd::DecalPicture),
        ("circuit board", Cmd::DecalPicture),
        ("crystal", Cmd::DecalPicture),
        ("moss", Cmd::DecalPicture),
        ("blood splatter", Cmd::DecalPicture),
        ("claw marks", Cmd::DecalPicture),
        ("warning sign", Cmd::DecalPicture),
        ("load a decal", Cmd::OpenDecal),
        ("import decal pack", Cmd::AddDecals),
        ("export fbx", Cmd::ExportMaps),
        ("fbx for unity", Cmd::ExportMaps),
        ("add my decals folder", Cmd::AddDecals),
        ("apply decal", Cmd::SetDownDecal),
        ("cancel decal", Cmd::RemoveDecal),
        ("stitching", Cmd::Tool(Tool::Path)),
        ("weld bead", Cmd::Tool(Tool::Path)),
        ("bezier curve", Cmd::Tool(Tool::Path)),
        ("paint along a curve", Cmd::Tool(Tool::Path)),
        ("edit my curve", Cmd::EditPath),
        ("type something", Cmd::Tool(Tool::Text)),
        ("lettering", Cmd::Tool(Tool::Text)),
        ("flatten the text", Cmd::FlattenText),
        ("retype my text", Cmd::EditText),
        ("only paint one side", Cmd::ReachFace),
        ("stop paint going round corners", Cmd::ReachFace),
        ("paint over edges", Cmd::ReachAll),
        ("pressure", Cmd::PenSettings),
        ("tablet", Cmd::PenSettings),
        ("paint roughness", Cmd::PaintRough),
        ("metallic", Cmd::PaintMetal),
        ("bumps", Cmd::PaintHeight),
        ("emission", Cmd::PaintGlow),
        ("make it glow", Cmd::PaintGlow),
        ("see through", Cmd::PaintAlpha),
        ("cut a hole", Cmd::PaintAlpha),
        ("varnish", Cmd::PaintCoat),
        ("puddles", Cmd::Wetness),
        ("velvet", Cmd::PaintSheen),
        ("translucent", Cmd::PaintSubsurface),
        ("brushed metal", Cmd::PaintAniso),
        ("glass", Cmd::PaintTransmission),
        ("frosted plastic", Cmd::PaintTransmission),
        ("new layer", Cmd::NewPaintLayer),
        ("add layer", Cmd::NewPaintLayer),
        ("solid colour layer", Cmd::NewFillLayer),
        ("mask", Cmd::MaskMode),
        ("edit mask", Cmd::MaskMode),
        ("hide part of a layer", Cmd::MaskMode),
        ("copy layer", Cmd::DuplicateLayer),
        ("merge layers", Cmd::MergeDown),
        ("flatten folder", Cmd::FlattenFolder),
        ("lock transparency", Cmd::AlphaLock),
        ("paste layer in another material", Cmd::PasteLayer),
        ("rename layer", Cmd::RenameLayer),
        ("name layer", Cmd::RenameLayer),
        ("delete layer", Cmd::DeleteLayer),
        ("zoom to fit", Cmd::Frame),
        ("reset camera", Cmd::Frame),
        ("checker", Cmd::View(ViewMode::UvCheck)),
        ("unlit", Cmd::View(ViewMode::Colour)),
        ("solo roughness", Cmd::View(ViewMode::Roughness)),
        ("see the metal channel", Cmd::View(ViewMode::Metal)),
        ("emission", Cmd::View(ViewMode::Glow)),
        ("cycle channels", Cmd::CycleView(false)),
        ("topology lines", Cmd::Wireframe),
        ("wireframe", Cmd::Wireframe),
        ("top view", Cmd::Snap(Snap::Top)),
        ("side view", Cmd::Snap(Snap::Right)),
        ("orthographic", Cmd::Ortho),
        ("perspective", Cmd::Ortho),
        ("radial symmetry", Cmd::Radial(Axis::Y)),
        ("gear", Cmd::Radial(Axis::X)),
        ("unwrap", Cmd::Unwrap(UnwrapMethod::Auto)),
        ("how do i unwrap it", Cmd::Unwrap(UnwrapMethod::Auto)),
        ("uv", Cmd::Workspace(Workspace::Uv)),
        ("pack islands", Cmd::Repack),
        ("cylinder", Cmd::Unwrap(UnwrapMethod::Cylinder)),
        ("hotkeys", Cmd::Shortcuts),
        ("keyboard", Cmd::Shortcuts),
        ("tips", Cmd::ResetTips),
        ("settings", Cmd::Preferences),
        ("options", Cmd::Preferences),
        ("go back several steps", Cmd::History),
        ("group layers", Cmd::NewFolder),
        ("ungroup", Cmd::LeaveFolder),
        ("id map", Cmd::MaskFromId),
        ("snow on top", Cmd::MaskFrom(MF::FacingUp)),
        ("mud", Cmd::MaskFrom(MF::LowDown)),
        ("worn edges", Cmd::MaskFrom(MF::Edges)),
        ("rusty", Cmd::Smart(1)),
        ("smart material", Cmd::Smart(0)),
        ("save my folder as a material", Cmd::SaveSmartMaterial),
        ("share a smart material", Cmd::SaveSmartMaterial),
        ("save my wear mask", Cmd::SaveSmartMask),
        ("import a smart material", Cmd::ImportSmart),
        ("stabilizer", Cmd::PenSettings),
        ("smoothing", Cmd::PenSettings),
        ("save my own material", Cmd::SaveMaterial),
        ("custom material preset", Cmd::SaveMaterial),
        ("share a material", Cmd::ExportMaterial),
        ("import umbermat", Cmd::ImportMaterial),
        ("material maker", Cmd::ImportMaterial),
        ("material from a photo", Cmd::PhotoMaterial),
        ("seamless texture from a photo", Cmd::PhotoMaterial),
        ("photo to pbr", Cmd::PhotoMaterial),
        ("make a photo tile", Cmd::PhotoMaterial),
        ("remove shadows from a texture photo", Cmd::PhotoMaterial),
        ("download free materials", Cmd::BrowseFreeMaterials),
        ("free hdri", Cmd::BrowseFreeHdris),
        ("poly haven", Cmd::BrowseFreeMaterials),
        ("ambientcg textures", Cmd::BrowseFreeMaterials),
        ("shared materials", Cmd::MaterialMakerLibrary),
        ("ptex", Cmd::ImportMaterial),
        ("export to photoshop", Cmd::ExportPsd(PM::Colour)),
        ("layers to krita", Cmd::ExportPsd(PM::Colour)),
        ("roughness psd", Cmd::ExportPsd(PM::Rough)),
        ("open a psd", Cmd::ImportPsd(PM::Colour)),
        ("import psd", Cmd::ImportPsd(PM::Colour)),
        ("quit", Cmd::Quit),
        ("exit", Cmd::Quit),
        ("save image", Cmd::SaveImage),
        ("render a picture", Cmd::SaveImage),
        ("transparent png", Cmd::SaveImage),
        ("screenshot", Cmd::SaveImage),
        ("turntable video", Cmd::SaveVideo),
        ("turntable gif", Cmd::SaveVideo),
        ("render a movie", Cmd::SaveVideo),
        ("mp4", Cmd::SaveVideo),
    ];

    #[test]
    fn phrases_find_their_command() {
        let mut failures = Vec::new();
        for (phrase, want) in PHRASES {
            let found = search(phrase);
            if !found.iter().take(3).any(|c| c == want) {
                let top: Vec<&str> = found.iter().take(3).map(|c| get(*c).name).collect();
                failures.push(format!("{phrase:?} wants {:?}, top three were {top:?}", get(*want).name));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn nonsense_finds_nothing() {
        assert!(search("zebra crossing").is_empty());
    }

    #[test]
    fn registry_is_sound() {
        for (i, a) in COMMANDS.iter().enumerate() {
            assert!(!a.name.is_empty() && !a.about.is_empty() && !a.words.is_empty(), "{} needs a name, words and about", a.name);
            for b in &COMMANDS[i + 1..] {
                assert!(a.cmd != b.cmd, "{} is in the registry twice", a.name);
                assert!(a.name != b.name, "two commands are called {}", a.name);
                for k in a.keys {
                    assert!(!b.keys.contains(k), "{} and {} both use {}", a.name, b.name, k.label());
                }
            }
        }
        for tool in Tool::ALL {
            get(Cmd::Tool(tool));
        }
        for (method, _) in UnwrapMethod::ALL {
            get(Cmd::Unwrap(method));
        }
    }

    /// Saved keys read back as they were written.
    #[test]
    fn loose_matching_forgives_typos_but_not_middles() {
        assert!(loosely_matches("", &["Rust"]));
        assert!(loosely_matches("rus", &["Rust"]));
        assert!(!loosely_matches("rus", &["Brushed steel", "metal"]));
        assert!(loosely_matches("copepr", &["Copper", "metal"]));
        assert!(loosely_matches("metl", &["Gold", "metal"]));
        assert!(loosely_matches("brushed stel", &["Brushed steel"]));
        assert!(loosely_matches("color", &["Colour"]));
        assert!(!loosely_matches("wood", &["Concrete", "stone"]));
    }

    #[test]
    fn shortcut_labels_read_back() {
        for c in COMMANDS {
            for k in c.keys {
                assert_eq!(Shortcut::parse(&k.label()), Some(*k), "{}", k.label());
            }
        }
        assert_eq!(Shortcut::parse("Ctrl+Shift+I"), Some(ctrl_shift(Key::I)));
        assert_eq!(Shortcut::parse("Nonsense"), None);
    }

    /// Prose that names a shortcut must name one that exists, so help can't drift from the keys.
    #[test]
    fn prose_names_only_real_shortcuts() {
        let labels: Vec<String> = COMMANDS.iter().flat_map(|c| c.keys.iter().map(|k| k.label())).collect();
        let sources = [("app.rs", include_str!("app.rs")), ("help.rs", include_str!("help.rs")), ("commands.rs", include_str!("commands.rs"))];
        let mut bad = Vec::new();
        for (file, src) in sources {
            for (at, _) in src.match_indices("Ctrl+") {
                let rest = &src[at..];
                let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '+')).unwrap_or(rest.len());
                let named = &rest[..end];
                // "Ctrl+" on its own is this test or the label builder.
                if named == "Ctrl+" || named.ends_with('+') {
                    continue;
                }
                // Ctrl+click, drag, tap and draw are pointer gestures, not keys.
                if ["click", "drag", "tap", "draw"].iter().any(|g| named.ends_with(g)) {
                    continue;
                }
                if !labels.iter().any(|l| l == named) {
                    bad.push(format!("{file} names {named}, which no command uses"));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
