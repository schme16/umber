# Umber

Umber unwraps a 3D model's UVs and paints its textures and materials on the GPU, made for game artists who work
with a pen. Open a model with or without UVs, unwrap it, paint it with a pen, mouse or keyboard, and export it to
Godot (or Unity and Unreal) with every map written and named for the engine.

It's written in Rust with wgpu and egui, runs on Linux, and is MIT licensed. The first sections say what it does
today. **Limits** says where it stops, so you know before you start.

For the plan and the reasons behind it, see [docs/ROADMAP.md](docs/ROADMAP.md). In the app, **Ctrl+K** finds any
command by what you'd call it, and **?** shows every key.

## What it does

### Open

- **Models:** glTF and GLB, OBJ, FBX (binary or ASCII), STL and PLY. Drop a file on the window, or press **Ctrl+O**.
  Z-up and centimetre files come in Y-up and in metres. A model's own maps (colour, roughness, metal, normal, height, glow, opacity) come in with it.
- **A changed model:** **Update model…** brings in a new version (a bevel, UVs moved in Blender) and keeps every
  layer and mask, so the paint follows the surface. Umber also watches the file and offers **Model changed: Update?**
  when it changes on disk.
- **From Blender:** the **Send to Umber** add-on in `tools/blender` sends your selection to a running Umber (see
  `tools/blender/README.md` for how to install it). `umber --send model.glb` does the same from a terminal.
- **Parts:** **Parts** (**P**) lists the objects the file was made of. Hide one to paint what's behind or inside it,
  or **Solo** one to show only it. Hiding is only the view; the export has every part.
- **Practice models:** six small CC0 models (crate, barrel, chair, chest, lantern, avocado) with step-by-step tips,
  under **Practise** in the command palette.

### Unwrap

- **Auto-unwrap** (xatlas) cuts a model into islands and packs them, and offers itself when a model has no UVs.
  Planar, box, cylinder and sphere unwraps are there too. **Hide seams** keeps the cuts where a player won't look.
- **Seams:** mark them by edge, by loop, from hard edges, or trace them along the model; then unfold or relax what's
  picked. Pin points or whole islands so a repack leaves them alone.
- **UV editing:** pick islands, points, edges or faces, then move, turn, scale, straighten, stitch, split, stack
  alike islands over each other, and use the Grab, Relax and Pinch brushes. The paint moves with the layout.
- **UV health** per material: coverage with overlaps in red, stretch, texel density, and a sentence on what to fix.
  A stretch view and a texel density view show it on the model.
- **UDIM tiles:** each tile is a material of its own (Body 1001, Body 1002). **Join UDIM tiles into one material**
  makes the tiles share one layer stack, so a stroke carries on over a tile's border.

### Paint

- **Tools:** Brush **B**, Eraser **E**, Smudge **S**, Blur **R**, Fill **G**, Gradient **H**, Clone stamp **C**, Decal
  **D**, Text **Shift+T**, Path **L**, Select **W** and Colour picker **I**. **Q** opens a tool wheel round the pointer.
- **Pen:** pressure and tilt, a pressure curve, and **Steady** to smooth strokes. The brush tip can follow the stroke
  or turn the way the pen leans.
- **Brushes:** round, chalk, charcoal, sponge, splatter, leaf, grass, scratches, grunge and more, or any image as a
  stamp, with spacing, scatter and grain. **Brush presets…** keeps your own, and brings in Photoshop `.abr` brushes.
- **Channels:** one stroke can paint colour, roughness, metal, height, glow, alpha, clear coat, sheen, subsurface,
  anisotropy and transmission, in any mix. A **Wet** layer darkens and glosses wherever you paint.
- **Symmetry:** mirror across X, Y or Z, or radial copies (3 to 16) round an axis.
- **Decals:** hardware, signs, leaves, cracks, or any image, placed live on the surface; each sits on a layer of its
  own so you can edit it later. **Text** works the same way, in any font, with emoji.
- **Path:** click points, drag handles to bend a curve, and the brush or a decal is laid along it, for stitching,
  welds and panel lines. The curve stays editable on its layer.
- **Stencil:** lay a picture on from the view, then move, scale and turn it with **N** held.
- **Selections:** rectangle, ellipse, wand, quick select, freehand, polygonal and magnetic lasso, and object select
  (mesh piece, UV island, flat face or colour ID). Painting stays inside the selection. **Ctrl+C**, **Ctrl+X** and
  **Ctrl+V** move what's in it.
- **Layers:** paint, fill, filter and mask layers, nine blend modes, folders (**Ctrl+G**), **Alpha lock** (**/**),
  **Merge down**, **Flatten**, drag to reorder, and copy a layer to another material.
- **Photoshop and others:** **Export layers as PSD** and **Import layers from PSD** carry names, blend modes,
  masks and folders to Photoshop, Krita, GIMP or Affinity and back. Drop images on the window to lay them along the UVs.

### Look at it

- **Views:** lit, colour, UV checker, stretch, normals, and every map on its own (roughness, metal, height, AO, glow,
  alpha and the baked maps), stepped through with **V**. **Wireframe** is **Z**.
- **Camera:** orbit, pan and zoom, frame the model with **F**, orthographic view (**5**), and axis snaps on **1**,
  **3** and **7** (with **Ctrl** for the opposite side).
- **Flat texture:** **Tab** lays the texture out flat and you paint on it; **Shift+Tab** shows the model and the
  texture side by side, linked.
- **Light:** Studio, Outdoor, Dramatic and Soft rigs, HDR environments, a floor shadow, contact shading, and height
  drawn as depth (parallax). Glass, water and frosted plastic show what's behind them.
- **Pictures:** **Save image…** and **Save turntable video…** render the view without the panels (the video is an
  MP4, which needs `ffmpeg`, or a GIF).

### Materials

- **Colour dots** hold a colour or a whole material; the **Material** tab changes its scale, turn, repeats and how
  much of each channel it paints. Each material remembers its own settings, and a **Recent** row brings back the last
  ones you used.
- **Library:** 38 starter materials and more than 130 library materials, all built as graphs you can open and change,
  grouped on the shelf (wood, metal, fabric, skin, brick and more). **Age** and **Wear** sliders work on the starters.
- **Free materials:** **Browse free materials** downloads CC0 materials and HDRIs from Poly Haven and ambientCG at
  1K to 8K, with their credit, and keeps them for offline use (it uses `curl`).
- **From a photo:** **Material from a photo…** makes a picture of a wall or floor tile (cut along the seam where its
  edges agree best), takes the lighting out, and works out height, normal and roughness.
- **Material graph:** wire noise, patterns, an Image node, Transform 2D, Gradient map, mixes and levels into a
  material's channels, and bake it to maps or export it as a `.gdshader`. `.umbermat` files are shared between
  projects; Material Maker `.ptex` files come in too.
- **Smart materials and masks:** a stack of materials shown where the shape says (worn edges, grime in creases, moss
  on top). Masks stay live, so a slider still works after you've painted. **Save folder as Smart Material** and
  **Save mask as Smart Mask** keep your own.

### Bake

- **Mesh maps** bake occlusion, curvature, thickness, world normals and a colour ID from the model itself, and a
  layer's mask can follow any of them (edges, crevices, thin parts, what faces up, what's low down) or the paint
  under it.
- **From a high-poly model…** bakes a normal map, occlusion, curvature, thickness and height from a detailed copy.
  Where both models name their parts (`Finger_low`, `Finger_high`), each part bakes only from its own. It can use
  a cage, and it smooths the edges with anti-aliasing.
- Tangents are MikkTSpace, so the normal map reads the same in Godot, Unity, Unreal and Blender.

### Export

- **Export to Godot** (**Ctrl+E**) asks for a folder once, then writes a `.glb`, a `.tscn` scene, and for each
  material the maps as PNGs and an `ORMMaterial3D` `.tres`. Export into a folder inside your Godot project and
  Godot uses those PNGs for the model, so there's one copy of each map. A material graph can export as a
  `.gdshader` with normals and parallax, with the settings you pick left live.
- **Rigs:** a glTF's skeleton, skin weights, animations and node tree go through export untouched; only the
  materials and UVs change.
- **Export texture maps…** packs for Godot, Unity URP, Unity HDRP, Unreal or as separate maps, as PNG, TGA or EXR,
  with file names from a template. It can write the model as `.glb` and `.fbx` beside them. Blank maps are skipped.
  **16-bit** height and normals, the **baked maps**, your own **channel-packing presets** and a **tonemapper** setting
  (ACES, AgX, Neutral or Linear) are options.
- **From a terminal:** `umber --export project.umber [--preset <name>] [--out <folder>]` writes what **Export to
  Godot** writes, or with a preset what **Export texture maps…** writes, then exits.

## Build and run

You need a recent Rust toolchain and a Vulkan driver. `ffmpeg` is needed only for turntable MP4s, and `curl` only
for **Browse free materials**.

```sh
cargo run --release                 # opens the welcome screen
cargo run --release -- model.glb    # opens a model straight away (the binary is umber)
cargo test --release -- --test-threads=1
```

Run the tests on one thread: many of them use the GPU, and they fail in bulk when it's busy. `docs/TESTING.md` says
how to capture screenshots and videos of the app on a hidden display.

`scripts/appimage.sh` makes one AppImage for other Linux machines, `scripts/install.sh` installs a launcher and
`.umber` file association, and `scripts/windows.sh` cross-builds a Windows `.exe` (see **Limits**).

## Keys

Press **?** in the app for the full sheet; click any key there to change it.

| Action | Keys |
|---|---|
| Turn, move, zoom | Right-drag (or hold Space or Alt and drag), Shift+right-drag, scroll |
| Open, save, save as, export to Godot | Ctrl+O, Ctrl+S, Ctrl+Shift+S, Ctrl+E |
| Undo, redo | Ctrl+Z, Ctrl+Shift+Z |
| Find any command | Ctrl+K |
| Brush smaller, bigger, swap colours | **[**, **]**, X |
| Mask mode (every tool paints the mask) | M |
| Texture view, model and texture side by side | Tab, Shift+Tab |
| Hide a part (then tap it), show only one, show all | J, Shift+J, Ctrl+J |
| Hide the panels | \ |
| Preferences | Ctrl+, |

## Formats and sizes

- **Opens:** `.glb`, `.gltf`, `.obj`, `.fbx`, `.stl`, `.ply`, and `.umber` projects (a zip, so any archive tool can
  look inside).
- **Texture size:** 512, 1K, 2K (the default), 4K or 8K a side, for the whole work or per material. 8K takes about
  1 GB of video memory a paint layer.
- **Export size:** the paint size or smaller, down to 512, for the whole export or per material.
- **Export maps:** PNG, TGA or EXR; Godot, Unity URP, Unity HDRP, Unreal, separate maps, or a preset of your own.

## Limits

- **Platforms:** Linux on X11 is the main target, and the only one pen pressure is checked on (a Huion pen). Pen
  support on Wayland is written but not checked on a real Wayland session. A Windows `.exe` builds and opens under
  Wine, and Windows Ink pen pressure hasn't been tried on a real Windows PC. There's no macOS build.
- **FBX:** an FBX opens as the rigged model it describes, with its skeleton, skin weights (up to eight a vertex),
  shape keys, vertex colours, second UVs and takes, and they go out again through **Export to Godot** and Umber's
  `.fbx`. Takes are baked to keys 30 times a second on the way in. Vertex colours are sRGB in an FBX and linear in a
  glTF, and are converted both ways (Blender reads them so; Godot reads an FBX's raw, so open a glTF or **Export to
  Godot** for the true colours there, and note it only shows them with a material that reads them). A shape key with
  in-between shapes comes in as a key for each, and the channel's weight is mixed over them, so the in-between shows at
  its own weight, but it goes out as a channel of its own, because a glTF can't mark a shape as an in-between. Every node
  that draws a morphing mesh is weighed, and each goes out with channels of its own. A bone that is also a mesh goes out
  as the bone with its mesh hung from it. Glow goes out as the emission map when there is one; a glow colour with no map
  goes out from the file's own material, so what you paint over it doesn't reach it. Umber's `.fbx` keeps step and cubic
  curves as they are, except rotations, which are sampled (FBX holds angles, glTF holds a spin) and so go out as many
  short straight keys.
- **Static fallback:** a glTF or FBX that Umber can't copy the rig from (Draco or meshopt compression, GPU instancing,
  or a model you joined or rebuilt so its triangles no longer match the file) goes out as one plain mesh. Umber says
  what that cost, and why, in a message, in the Export panel and after **Export texture maps…**. A mesh two nodes
  share, and a model you replaced with **Update model…**, keep their rig and both copies.
- **UDIMs:** Godot has no UDIMs, so **Export to Godot** writes each tile as a material of its own. Texture maps,
  `.glb` and `.fbx` from **Export texture maps…** keep real UDIM UVs. Tiles whose layers differ are joined too: a
  tile that lacks a layer is given an empty one, and Umber says which, so no paint is lost.
- **16-bit maps:** Godot reads 16-bit PNGs as 8-bit (checked in 4.7.2), so the extra depth is for other engines
  and your own tools.
- **No window:** `umber --export` still needs a display to draw on. On a server, run it under `xvfb-run`.
- **Grain:** wood and other grained textures carry their grain over an edge, but an end face takes the top's streaks
  down over it, so it isn't real end grain.
- **Video memory:** a material fill nothing has painted on takes none, whatever its projection (Surface, UV or View),
  effect channels or selection; the first stroke, filter, merge or export makes its pixels once (256 MiB at 4K). The
  model's triangles take 64 MiB a texture set at 4K while any such fill is there, shared by all of them. A texture with
  see-through (cut-out) colour, or a fill laid while the texture is shown flat, still makes its pixels, and a fill
  inside a selection is saved as pixels. Moving a fill's slider near the top of the stack is quick (about 5 ms at 4K
  with ten fills), but a whole recomposite with many fills is slower than the same fills as pixels: 14 ms against 11
  for ten flat fills at 4K, and about 24 ms against 11 for fills round the model (about 16 for a model of flat faces square to the axes, where a face skips the projections it doesn't face). Strokes and idle frames aren't. Too many 4K paint layers can run a card out.
- **Live materials:** one texture set holds 15 live materials, and 4 on a GPU that can't bind arrays of textures.
  Past that, a material falls back to its texels.
- **Unmatched areas:** **Update model…** says how much of the model the paint followed onto, but it doesn't mark the
  unmatched areas on the model.
- **Missed tiles:** a stroke now and then misses a tile it reaches, leaving a patch unpainted. It's rare, only seen
  on one integrated GPU, and still being chased.
- **Speed:** saving a big project takes about a second and a half (on its own thread), and opening one about a
  second. On an RTX 4080 Super the full-effects view draws in 0.84 ms at 4K with ten layers (0.51 ms at 2K), and
  a smudged text drawn again takes about 205 ms. Numbers from an integrated GPU still need a clean run.

## Licence

MIT. The bundled fonts are under the SIL Open Font License (Inter, JetBrains Mono) and ISC (Lucide icons); see
`assets/fonts/`.
