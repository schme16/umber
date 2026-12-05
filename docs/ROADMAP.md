# Umber: roadmap and architecture

## Decisions (2026-11-20)

- **Name:** Umber (confirmed as the final name 2026-11-20). Umber is the warm earth pigment beside the brass accent.
- **Look:** Direction A "Graphite" from the mood boards
  (https://claude.ai/artifact/E8GbWYxUjGiBd64yMBB9PH). Dark ground, full-bleed viewport,
  floating rounded panels, one accent. Colours are the "Umber and brass" palette (chosen
  2026-11-20, see docs/THEME.md); the viewport stays neutral grey. Panels collapse to edge strips on small
  pen displays; a radial tool menu sits on the pen's side button.
- **Platforms:** Linux first. Windows and macOS later (a Windows build exists; see Still to do).
- **Licence:** MIT, private for now. Only permissive dependencies (MIT, Apache, BSD,
  zlib, ISC, OFL fonts). No GPL code, no Autodesk FBX SDK.
- **Must-have export:** Godot 4. Unity and Unreal are nice to have.
- **The bar for every feature:** Umber should feel like magic. It does the right thing
  without being asked, keeps the person's work safe through every operation, never lets the
  machinery show (no seam lines, hitches, jargon or settings in the way), and says what
  happened in plain words. A feature is done when it feels like it just worked, not when it
  works.

## Stack

| Concern | Choice | Why |
|---|---|---|
| Language | Rust | Speed, safety, one binary |
| GPU | wgpu 30 (Vulkan on Linux) | Portable to DX12/Metal later; compute shaders for painting |
| UI | egui 0.37 via eframe, custom-painted Graphite widgets | Immediate mode suits a tool app; full control of look |
| Pen input | Own XInput2 backend (x11rb) | winit and octotablet give no pressure on X11 |
| Import | gltf, tobj, ufbx | Permissive, cover glTF/GLB, OBJ, FBX |
| Unwrap | xatlas (MIT) for auto-unwrap and packing; own LSCM for seam-based unwrap | xatlas is proven; LSCM gives seam control |
| Export | glTF/GLB writer + Godot `.tres` ORMMaterial3D, `.tscn` and `.gdshader`; own binary FBX writer | Godot imports glTF natively |

## Code map

- `src/app.rs`: app state and the Graphite shell (top bar, viewport, floating panels)
- `src/renderer.rs` + `src/shaders/viewport.wgsl`: offscreen MSAA viewport, GGX lighting, view modes
- `src/mesh.rs`: mesh data, glTF/OBJ/FBX import, built-in shapes
- `src/export.rs`: Godot export (GLB writer, ORMMaterial3D `.tres`, map readback and PNGs)
- `src/camera.rs`: orbit camera
- `src/commands.rs`: every command, declared once (name, keys, search words); keys, tooltips, the
  palette and the shortcut sheet all read it. Its tests hold the phrase table and the shortcut drift check
- `src/help.rs`: the command palette, the shortcut sheet, and first-time tips (seen ones are kept in
  `$XDG_CONFIG_HOME/umber/prefs.json`)
- `src/theme.rs`, `src/widgets.rs`, `src/icons.rs`: the Graphite design system
- `src/pen.rs`: XInput2 pen pressure/tilt thread (raw events on the root window) and the pressure curve
- `src/texset.rs` + `src/shaders/composite.wgsl`: texture sets, the layer model, the compute
  compositor (one blend pass per layer, then resolve to colour / material / normal maps with
  mips), and tiled undo snapshots
- `src/decal.rs`: decals: the built-in pictures, where a placed decal sits on the surface, its
  own straight-down view for painting, and its handles on screen
- `src/remodel.rs`: Update model: matching a new version of the model to the old, texel by texel
- `src/history.rs`: undo and redo (whole-stack snapshots for layer edits, tiles for pixels)
- `src/selection.rs`: selections as grey maps in the set's UV layout; every lasso, object select and fill reach
- `src/highpoly.rs`, `src/bake.rs`: baking from a high-poly model (by part name, with a cage) and the mesh maps
- `src/gltf_keep.rs`: a glTF's own file kept and patched on export, so rigs, animations and node trees survive
- `src/tiles.rs`, `src/udim.rs`: UDIM tiles, sharing one layer stack and spreading islands over more tiles
- `src/live.rs`: live materials, drawn sharp at any zoom (15 to a texture set)
- `src/smart.rs`, `src/smart_mask.rs`: smart materials and masks that keep their sliders
- `src/path_tool.rs`, `src/app/text.rs`, `src/app/stencil.rs`: the Path tool, text layers and the stencil
- `src/parts.rs`: show, hide and solo a model's parts
- `src/bridge.rs`, `src/cli.rs`, `tools/blender`: Send to Umber, the file watcher, `--send` and `--export`
- `src/graph.rs`, `src/graph/gdshader.rs`: the material graph and its `.gdshader` export
- `scripts/capture.sh`: screenshots and videos on a hidden Xvfb display (see docs/TESTING.md)

## Milestone 1: the paint loop end to end

Open a model, auto-unwrap if it has no UVs, paint colour/roughness/metal/height layers
with the pen, see it lit, export to Godot.

1. **Shell and viewport.** Done: window, Graphite theme, workspaces, floating panels,
   glTF/OBJ import with transforms and base-colour textures, orbit camera, lit/colour/
   UV-checker/normals views, drag-and-drop, welcome screen.
2. **Pen input.** Done (pending a hands-on check with the pen): XInput2 raw events give
   pressure, tilt and contact for any tablet with an "Abs Pressure" valuator; a mouse moving
   hands control back. Pressure curve (softness, lightest touch) in the brush bar; the brush
   cursor shows pressure size and tilt.
3. **Texture sets and layer stack on the GPU.** Done 2026-11-20: one 2048 px texture set per
   material (512 to 8192 px now, per material or for the whole work), seeded from the file (a "Base material" fill layer, the base colour texture as a
   paint layer). Paint layers keep colour, material values and per-channel coverage, so a
   stroke can paint colour and roughness and leave metal alone; fill layers set constant
   values per channel. Nine blend modes, opacity, visibility, reorder, duplicate, delete.
   Compute shaders flatten the stack into colour, material (rough/metal/height/AO) and a
   height-derived normal map, only when something changed. Undo/redo covers every layer edit
   (a slider drag is one step); tiled pixel snapshots are built and tested, ready for strokes.
   Masks are in the data model and compositor; the brush paints them.
4. **Brush engine.** Done 2026-11-20: projection painting. The mesh is drawn in UV space and
   every texel checks itself against the dabs on screen and against a camera distance buffer,
   so strokes keep their on-screen width across UV seams and stretched UVs, never reach
   hidden surfaces, and fade on faces turned edge-on. A stroke builds up in its own buffer
   capped at its opacity, so overlapping dabs don't darken; flow sets how fast it builds.
   Size, opacity, flow, hardness, pen pressure and tilt; paints any of colour, roughness,
   metalness and height. Eraser (on a fill layer it paints the mask instead), **Mask mode**
   (M: brush, eraser, fill, decals and the picker all work on the layer's mask, shown as a red
   tint or alone) and **Add mask**, fill (a UV island, or Shift for the whole material), colour and material
   picker. Each stroke is one undo step; the shader marks the 256 px tiles it touches, so only
   those are saved, packed into main memory (none of it stays in video memory), and the
   history drops its oldest steps past an eighth of the machine's memory. Maps are padded past
   UV island edges (a jump flood finds each texel's nearest island texel), so filtering
   doesn't show seam lines. A stroke paints the material it starts on.
5. **Auto-unwrap.** Done. xatlas unwraps each material into its own UV square on a worker
   thread (with progress and Cancel); a model that opens without UVs offers it straight away,
   and painting one says why it can't. Repack keeps every island's shape and lays them out
   again. Either way the paint moves with the layout (each texel of the new layout copies
   its old position, through the old padding map so seams don't show), and the whole change
   is one undo step. The UV workspace shows UV health per material: a coverage map with
   overlaps in red, texture used, overlap, stretch, texel density, area outside 0 to 1,
   islands, and a sentence on what to do about anything that's off. Besides **Auto**, the
   **Unwrap** picker lays a model out by projection: **Planar** (from the view or an axis, with
   the back as its own island so it never shares paint with the front), **Box**, **Cylinder**
   (with flat caps) and **Sphere**. They pack through xatlas too, so each lands in the square
   without overlaps, and the paint moves with them the same way.
6. **Export.** Done 2026-11-20. **Export to Godot** (Ctrl+E) asks for a folder once, then
   exports in one click: a `.glb` with albedo, ORM and normal maps embedded (tangents came later: MikkTSpace, written
   since 2026-11-28), and per material the same maps as PNGs plus an
   `ORMMaterial3D` `.tres`. Inside a Godot project the `.tres` uses `res://` paths, and the GLB
   names its images so Godot's importer lands on the PNGs already there instead of extracting
   second copies. Maps at 2048, 1024 or 512 px then (4K and 8K came later: see Done since 2026-11-22; smaller ones come from the maps' mips); PNGs
   encode in parallel on a worker thread and each file is renamed into place, so Godot never
   imports half a file. The Export workspace shows the folder (as `res://` when in a project),
   the size and every file it writes. FBX import via ufbx: binary and ASCII, converted to Y-up
   metres, Blender's Phong-encoded PBR values read back, textures found embedded, at their
   path or beside the model.

## Milestone 2

- **Finding things.** Done 2026-11-20. Every command is declared once in `src/commands.rs`, and
  keys, tooltips, the palette and the shortcut sheet all come from it, so a tooltip's key is always
  the one that works. **Search commands** (Ctrl+K, or the magnifier in the top bar) finds anything by
  the words people use ("rubber", "paint bucket", "exprot"), shows commands that can't run greyed
  with the reason, and runs the rest. **Keyboard shortcuts** (? or F1) is one sheet of every key
  and the mouse and pen moves. Tips show once, the first time each applies (opening a model, the
  eraser on a fill layer, the mask, the UV and Export workspaces), with **No more tips**, and
  **Show tips again** in the palette. Holding Space (or Alt) turns a left drag into an orbit, for
  pens whose button sends Space; tools switch on the pen's press rather than its release.
- **Decals and stamps.** Done 2026-11-20. The Decal tool (D) places a picture on the model: a
  rivet, bolt, screw or bullet hole that comes with Umber, or any image (a texture set brings its
  height, roughness and metal). It lands where you click, facing out from the surface, and stays
  live: drag it to slide it over the model, a corner to size it, the knob to turn it (Shift keeps
  to 15°), and it repaints as you go. Tap to stamp another; Enter or any other tool sets it down
  as one undo step, Escape or Ctrl+Z takes it away. It paints straight down the surface's normal
  rather than from the camera, so it lands the same from any angle and stops at whatever is in
  front of it. Each new one can vary in size and turn, for scattered rivets or bullet holes.
  Added 2026-11-21: a slotted screw, vent, grille, access panel, weld, rust and hazard stripes;
  **In a row** lays copies side by side along its width (a row of rivets down a seam, turned with
  the knob); **Laid on: From the view** projects it the way you're looking, so it carries over
  edges and curves.
- **Brush tips.** Done 2026-11-20, more 2026-11-21. Round, square, chalk, charcoal, sponge,
  splatter, dry brush, spray, leaf, grass, hatching, scratches, grunge and cloud, or any image as a
  stamp, with spacing, scatter and per-dab size, angle and opacity. The tip can follow the stroke
  or turn the way the pen leans. Paper, canvas, rough, wood or cracks grain fixed to the surface.
- **Light interface.** Done 2026-11-21. **Interface: light** in the command palette draws the
  panels in the Parchment palette (warm paper, umber ink, a mid-grey viewport) for bright rooms;
  **Interface: dark** goes back. Kept between sessions; Show tips again no longer resets it, the
  interface size, folded panels or changed keys.
- **Baking from a high-poly model.** Done 2026-11-21. **From a high-poly model…** in Mesh maps
  (UV workspace), or **Bake from a high-poly model…** in the command palette, takes a detailed
  version of the model (any format Umber opens) and bakes its normal map, occlusion, curvature
  and thickness onto the game model. A ray leaves each texel along the surface normal from
  **Reach** outside to Reach inside (2% of the model's size to start) and takes the first
  high-poly surface it meets; the rays run on every core through a bounding-volume tree, so
  4.3 million triangles read in 2.4 s (on a worker thread) and trace at 2K in 0.2 s. The
  normal map is in the game model's tangent space and lies under painted height (the slopes
  add), so the view, the Godot export and texture maps all carry it. The high-poly file and
  Reach are kept in the project and baked again on opening; Mesh maps says when too much of
  the model found nothing within reach. Added the same day: it bakes height too (how far out
  or in the detail sits, over Reach either side), added into the material's height so exported
  height maps carry the sculpt's relief for parallax or displacement; the normal map still
  comes from the bake, so the detail isn't counted twice.
- **Preferences.** Done 2026-11-21. The gear in the top bar (or Ctrl+,) opens Preferences: light
  or dark, interface size, folding the panels away, and the way into pen pressure, the camera,
  keys and tips. Each is an ordinary command, so the palette and the shortcut sheet have them
  too; Show tips again is greyed with its reason while every tip is still on.
- **Undo history.** Done 2026-11-21. The clock beside Undo and Redo (or Undo history… in the
  palette) lists every step by name, oldest at the top: "Brush on Rust", "Added Paint layer 2",
  "Opacity of Rust", "Fill on the mask of Grime". Click one to undo (or redo) back to just after
  it; undone steps stay, dimmed, until something new is done, and the saved state is marked.
  Layer changes are named by comparing the stack before and after, so new kinds of change get a
  sensible name without anyone writing one.
- **Layer folders.** Done 2026-11-21. **New folder** (Ctrl+G, or Folder under + in Layers) puts
  the selected layer in a folder. The folder's eye, opacity and mask work on everything in it;
  its layers blend with what's under the folder as they would loose (Pass through, to start
  with), or the folder takes a blend mode of its own and its layers are put together first,
  then laid on like one layer. Up and Down take a layer into a
  folder at its edge and out again; a folder moves, copies and deletes with its layers. Its
  picture opens and closes it. **Take out of the folder** (Ctrl+Shift+G) lifts a layer out, or
  empties a folder. Painting with a folder or fill layer selected doesn't paint: a toast says so, with a
  **New paint layer** button (2026-11-22). Folders don't
  hold folders. Kept in projects.
- **Steadier strokes.** Done 2026-11-21. **Steady** in Pen pressure… makes the brush trail the
  pen on a string up to 60 points long, so a wobble shorter than the string never reaches the
  paint; a faint line shows the string while painting, and with the **Catch up at the end** tickbox (off
  to start with) the brush finishes the stroke to where the pen lifted. **Shift+click** with the brush, eraser,
  smudge or clone draws a straight line on from where the last stroke ended, found again on the
  model so it still works after the view turns. Both are on the shortcut sheet and found by
  "stabilizer" and "smoothing".
- **Colour ID.** Done 2026-11-21. Baking Mesh maps also bakes a colour ID map: the high-poly
  model's materials when it has several, otherwise its separate pieces, or the game model's own
  pieces without a high-poly one. **Mask from colour ID** (also Colour ID… under From… beside
  Mask) waits for a click on the model, then masks the selected layer to everything with that
  ID, on every face at once. While it waits, the part under the pointer shows clear and the
  rest tinted, as the mask would leave them.
- **Masks from what faces up and what's low down.** Done 2026-11-21. Beside Edges, Crevices and
  Thin parts under From…: **Facing up** (dust, snow, moss, from the baked normals, so a
  high-poly's rivet tops count) and **Low down** (dirt and mud, fading up the model). Every
  From… mask is now a command too ("Mask from edges", "…what faces up", "…low down"), so typing
  "snow", "mud" or "worn edges" finds them.
- **Masks that follow the paint under them.** Done 2026-11-24. **The paint under it** under
  From… beside Mask (or "Mask from the paint under it" in the palette) gives a layer a mask
  worked out as it's blended, from the height or brightness of what's painted under it: round
  the **Edges** of a dent or a raised shape, in its **Hollows**, or wherever it's **High** or
  **Low**, with Width, Amount and Softness. Paint a dent and the wear goes round it while the
  stroke is still going. With a mask of its own (a baked Edges one, say) it shows where either
  does, or only inside it. A whole 4K composite costs about 1.3 ms more for each such layer.
- **Smart materials.** Done 2026-11-21. A row at the top of the Materials workspace (and
  "Smart material: …" in the palette): Worn painted metal, Rusty iron, Mossy stone, Snowy wood,
  Muddy rubber and Weathered concrete. One click bakes the mesh maps if they aren't yet, fills
  each part's starter material into a layer, masks it from the bakes (paint off the edges, rust
  and grime in the creases, moss and snow on top, mud low down) and puts them in a folder
  above the selected layer, as one undo step. They're ordinary layers afterwards.
- **Image-based lighting done properly.** Done 2026-11-21 (stage 1 of the Substance plan, Docs:
  substance-report). An HDRI is prefiltered with the GGX lobe on the GPU (six roughness mips,
  13 ms), diffuse light comes from nine spherical harmonics, and a split-sum table with
  multi-scatter compensation keeps rough metal from going dark; ambient occlusion dims
  reflections as well as diffuse, more on rough surfaces.
  Umber now starts lit by the Studio HDRI that ships with it, shown behind the model (the light
  rigs are in Lighting).
- **Height you can see.** Done 2026-11-21 (stage 2). Parallax occlusion mapping from the height
  channel, with level height as the surface the mesh draws, so flat areas stay put while bricks,
  cobbles and rivets stand up and hide what's behind them as the view turns. Up to 64 steps
  and a binary search where the ray meets the surface; it eases off at grazing angles and near
  UV island edges (the normal map's alpha now marks island coverage), and the ray never reads
  padding. **Show height as depth** in the palette turns it off.
- **Drop-in Godot scenes.** Done 2026-11-21. Export to Godot also writes `<model>.tscn`: the
  model with every surface wearing its `ORMMaterial3D`, so dragging it into a level shows it as
  painted, and a height map per material (glTF can't carry one) with parallax switched on
  where there's relief, its depth set from the model's own texel scale to match Umber's view.
  Checked in Godot 4.7: the scene loads, each surface's albedo, ORM, normal, AO and height are
  set, and it renders as painted.
- **Painting glow.** Done 2026-11-21. **Glow** beside Colour, Rough, Metal and Height in the
  brush bar (and a Glow amount in the brush's paint popover) paints light of the paint's own
  colour: lamps, screens, lava, runes. The eraser takes it away; it builds through layers and
  folders like the other channels (in the fourth channel of a paint layer's material and
  coverage, and the colour map's alpha after compositing). The view adds it as emission
  (full glow is twice the colour's brightness); exports write an emission map: Godot's material
  gets emission switched on at the same strength, the GLB an emissive texture with
  KHR_materials_emissive_strength, and every texture-map preset an emission map.
- **Painting alpha (cutouts).** Done 2026-11-21. **Alpha** beside Glow in the brush bar, with
  an Alpha value in the paint popover: below a half the surface is cut away, for leaves,
  fences, grilles, torn cloth and holes. Paint layers have a fourth texture for it (alpha and its
  coverage, two channels spare for what's next); it builds through layers and folders and
  saves in projects (older projects open solid). The view cuts it out; exports put it in the
  colour map's alpha: the GLB as alpha mode MASK, double-sided; Godot's material as alpha
  scissor at a half with both sides drawn; the Separate preset as an Opacity map.
- **Material balls on the shelf.** Done 2026-11-21 (stage 3 of the Substance plan). Every
  material on the Materials shelf is rendered on a sphere with the viewport's own shader, lit by
  the current environment, height as depth and all, instead of a flat swatch. A few render each
  frame, so opening the shelf never stalls; they render again when the lighting changes.
- **Starter materials, first rebuild.** Done 2026-11-21 (stage 4 of the Substance plan, first
  round). Starters are drawn at 1024 px across every core, on a worker so the shelf never waits,
  and all get a finish pass: broad drift in colour and roughness, fine roughness grain apart from
  the colour, a micro-occlusion tint in the cracks from the height, and dielectric albedo kept
  within 30 to 240 sRGB. Wood, Fabric (denim twill), Concrete, Marble, Slate, Rubber, Plaster
  and Dirt are redrawn with detail at several scales. `UMBER_PREVIEW_SHEET=out.png` renders
  every starter as a ball into one picture, to look them over.
- **Starter materials as graphs.** Done 2026-11-24. All 38 starters are `.umbermat` graphs in
  `assets/starters`, made of the graph's own nodes, so a starter and one of your own are the same
  kind of thing: right-click a starter on the shelf (or press **Edit in graph** on a layer filled
  with one), change how it's made, and save your own copy under Yours. Ten nodes came with it,
  each in the Add node menu for everyone: Maths, Smoothstep, Sum, Lines, Cells, Waves, Twill,
  Soften, Weather (age and wear by a material's rules) and Finish. Age and Wear are the settings
  a Weather node carries, and a layer filled from any graph with one offers them as sliders.
  Starters are drawn from their graphs on the GPU at 2048 (17 to 100 ms) and match the Rust
  drawing to within a step or two; `src/starter_build` writes the files from code that follows
  `materials::texel` line by line, and a test keeps them in step. The Rust drawing stays as the
  reference (and the fallback when the GPU can't draw a graph). `UMBER_PREVIEW_SHEET` now draws
  each starter twice, Rust then graph, side by side.
- **Painting clear coat.** Done 2026-11-21. **Coat** beside Alpha in the brush bar, with a Coat
  amount: a smooth varnish over the surface (car paint, lacquered wood, wet plastic), in the
  alpha texture's spare channels, built through layers and folders. The view gives it its own
  sharp reflection along the surface's shape, taking its share of light from beneath. Exports:
  Godot's clear coat with a coat map, glTF's KHR_materials_clearcoat, and a clear coat map in
  the Godot, Unreal and Separate presets.
- **Painting wetness.** Done 2026-11-21. **Paint wetness** (palette, or Wet layer under + in
  Layers) adds a layer called Wet set to Multiply and readies the brush with a mid grey and a low
  roughness, painting colour and roughness only: wherever it goes is darker and glossier, as
  wet things are. The layer's opacity takes it from soaked to damp.
- **Painting sheen and subsurface.** Done 2026-11-21. **Sheen** (the soft light along the edges
  of cloth and velvet) and **Subsurface** (light passing into skin, wax and leaves, wrapping past
  the shadow's edge and warmed) are painted like the other channels, in a fifth texture per paint
  layer. Glow, Alpha, Coat, Sheen and Subsurface now share one **Effects** chip in the brush bar
  that names those on and opens a list of all five, so the bar stays short on small tablets.
  Exports: Godot's rim and subsurface scattering with their maps, glTF's KHR_materials_sheen, and
  sheen and subsurface maps in the Godot and Separate presets. Umber asks the GPU for more colour
  targets and storage textures than WebGPU's defaults, which desktop GPUs all allow.
- **Starter materials, second rebuild.** Done 2026-11-21. Painted metal (orange-peel paint,
  small chips with a raised lip, scratches to the steel), Rust (crust, powdery blooms, lifting
  flakes, pits), Grass (blades lying three ways in patches, dry tips, soil between), Bark (furrows
  between ridged plates, lichen and moss), Skin (pores, creases, freckles, faint veins; pair it
  with Subsurface), Bone (grain, porous patches, hairline cracks, staining), Snow (drifts, wind
  ripples, crust, sparkle) and Ceramic (glaze pooling, iron flecks, craze) redrawn. Grass and Bark
  now tile cleanly.
- **Painting anisotropy.** Done 2026-11-21. **Anisotropy** (under Effects) paints a grain
  that runs the way the stroke goes, and highlights stretch across it as on brushed metal, hair
  and satin; a fill runs it along U. It needs some roughness to show. It is kept in a sixth texture
  per paint layer, with the direction stored as a doubled angle, so strokes going opposite ways
  along the same line blend cleanly. In the view: anisotropic GGX under the light rig, and
  reflections bent along the grain under an environment. Exports: Godot's anisotropy flowmap,
  glTF's KHR_materials_anisotropy, and an anisotropy map in the Godot and Separate presets.
- **Starter materials, third rebuild: the metals.** Done 2026-11-21. Every metal gets broad
  smudges, fingerprints and wipes, short fine scratches lying several ways and the odd small
  dent; Steel adds mill streaks, Brushed steel brushing at three widths with deeper scratches
  across it, Gold a warm tint in the low spots, Aluminium a satin grain and oxide bloom, Chrome
  only smudges and wipes, Galvanised feathered spangle and white rust, Corrugated rust streaking
  down from the top and chipped paint on the ridges.
- **Starter materials, fourth rebuild.** Done 2026-11-21. Leather (pebbled grain, flex
  wrinkles, pores, hand-worn patches), Moss (domed cushions, bright tips, dried patches), Granite
  (grains at two sizes, four minerals, pits in the polish), Sandstone (bedding and cross-bedding,
  iron staining, weathered pits), Asphalt (two sizes of stone, cracks, oil stains), Cobblestone
  (varied stones, chipped edges, moss and damp dirt in the joints), Sand (darker grains in the
  ripple troughs, shell fragments), Ice (bubble streams, frost, skate scratches), Plastic (mould
  stipple, scuffs, scratches) and Carbon fibre (filaments along each tow) redrawn.
- **Contact shading in the view.** Done 2026-11-21. Screen-space ambient occlusion and contact
  shadows: each frame the model is drawn once more into a depth and normal buffer, a
  half-resolution pass works out how much of the sky each pixel sees past nearby shapes and
  whether a short ray towards the main light (the rig's key, or the brightest direction of the
  environment) is blocked, and a blur that keeps to surfaces smooths it. The lit shader reads it
  with a depth-aware upsample, so creases darken without bleeding over silhouettes. On by default;
  **Contact shading** in the lighting popover or the palette turns it off. It only changes the
  view, never the painted maps.
  Under a light rig the key light also shadows the model itself: a 2048 shadow map drawn only
  when the light or the model changes, read through a soft ring of taps.
- **Practice models, step by step.** Done 2026-11-21. Six CC0 models come with Umber (in
  `assets/practice`, cut down to their meshes, credited in its README): a wooden crate, an
  industrial barrel and a painted chair, a treasure chest from Poly Haven, and a lantern and an
  avocado from Khronos's glTF samples. The start screen offers them under "or practise, step by
  step", and the palette has Practise for each. Each opens with a short run of steps in a card
  over the view: each step names a command and has a button for it, and moves on by itself once
  that command runs or a stroke is painted. Together they teach base materials, layers, masks
  from edges and colour IDs, smart materials, decals, folders, clear coat, glow, cut-outs,
  anisotropy and subsurface.
- **Age and Wear on every starter material.** Done 2026-11-21 (the sliders from stage 4 of the
  Substance plan). A layer filled with a starter material has **Age** and **Wear** under its
  **Material**, and the palette has **Material age** (as new, weathered, old) and **Material
  wear** (none, some, heavy). Each material says how it ages and wears: what it turns into (rust
  on steel and iron, verdigris on copper, tarnish on brass and silver, white rust on
  galvanised, lichen on stone and bark, dried grass and moss), how much sun fades it (paint,
  plastic, cloth, timber), how much grime settles in its cracks and runs down in drips, what's
  under its coat (steel under paint, which rusts as it ages; bisque under glaze; brick under
  plaster; soil under grass), whether its high spots rub smooth and bright, whether it chips,
  and whether it's trodden flat. The film creeps out of the low spots in ragged patches with a
  faint stain ahead of it. Drawn on a worker in about a quarter of a second, so dragging a slider
  shows the change as it goes; the whole drag is one undo step, and undo puts the sliders back
  too (as it now does for Size and Turn). A starter as it comes still saves as just its name.
  Smart material parts keep what they were filled with, so their Steel, Paint and Grime can be
  aged and worn as well.
- **Update the model and keep the paint.** Done 2026-11-23. **Update model…** (the arrow beside
  Open in the top bar, or the palette) brings in a changed version of the model, such as a new
  bevel or UVs moved in Blender, and keeps every layer and mask. Every texel of the new UV
  layout finds the nearest point of the old surface that faces the same way and fetches its
  paint from there, so paint follows even where the seams moved (Unwrap's corner-by-corner
  transfer would smear across them). The back of a thin plate is never taken for its front.
  Each material carries on from the one of the same name, or the one most of its surface lies
  on; a part that's all new starts with an empty paint layer, and the message says how much
  of the model the paint followed onto and which materials came or went. Mesh maps that were
  baked bake again by themselves. One undo step puts the old model and its sets back. The
  matching runs on a worker: 130,000 triangles at 4K in 0.8 s, 2K in 0.3 s.

## Done: the first milestones' leftovers

These sat under "Later milestones" and are finished. The board has each one's log.

- **UV workspace.** Seams (by edge, loop, hard edge or tracing), LSCM unwrap from seams, packing, straighten, pin,
  stretch and texel density views, and picking islands, points, edges or faces to move, relax, stitch, split and
  stack, with the paint following.
- **Smart layers.** Curvature, occlusion and edge generators, fill layers from materials, clone stamp, smudge and
  symmetry.
- **Material graph.** Node-based PBR on the GPU, baked to maps or exported as a live `.gdshader`.
- **Pattern and texture generators.** Bricks, planks, tiles, noise, rust and grime.
- **Tablet layout.** The radial tool wheel, collapsible edge panels, and interface sizes for 8 to 16 inch displays.
- **Unity and Unreal export presets.** Channel packing and the normal map's Y flip.

## Done since 2026-11-22

Grouped the way you'd meet them. `git log --first-parent` has the detail.

- **Views and camera.** Solo views of every channel and the bakes, a wireframe over the model (**Z**), an
  orthographic view with axis snaps and a corner gizmo, and radial symmetry.
- **Selections.** Rectangle, ellipse, wand, quick select, freehand, polygonal and magnetic lasso, object select
  (mesh piece, UV island, flat face, colour ID), and fill by island, face, triangle, quad or part.
- **Smart masks and materials.** Masks keep their sliders and follow the bakes or the paint under them. Folders
  save as your own smart materials, and masks as smart masks, shared as `.umbersmart` files.
- **Layers.** Fills that nothing has painted on take no video memory (10 fills at 4K went from 2.5 GiB to none),
  Alpha lock, Merge down, Flatten, drag to reorder, and copy a layer to another material. 15 live materials a
  texture set, not 4.
- **Brushes, decals and text.** Brush presets and Photoshop `.abr` import, a see-through stencil, text as a tool of
  its own with any font and emoji that stays live after you smudge or paint over it, decals on their own layers,
  and a Path tool for stitches, welds and panel lines.
- **Materials.** Colour dots that hold a whole material, a Material tab with a live ball, each material's own
  settings remembered, a Recent row, a ball-size slider, 38 starters and 137 library materials as graphs, free CC0
  browsing, photo materials tiled by seam cuts, and Image, Transform 2D and Gradient map graph nodes.
- **Import and baking.** A model's own maps come in, MikkTSpace tangents, and high-poly baking by part name with a
  cage and anti-aliasing.
- **Export.** glTF and FBX rigs, animations and node trees kept (an FBX also keeps shape keys, vertex colours and
  second UVs); a Parts panel to hide and solo parts; a `.gdshader` export with normals and parallax; blank maps
  skipped; 16-bit height and normals; baked maps; your own channel-packing presets; a tonemapper setting; Godot `.tscn` scenes; Photoshop layers in and out.
- **Tiles.** UDIM tiles share one layer stack (tiles whose layers differ are joined with empty layers where one is
  missing), strokes and fills carry over tile borders, selections and masks reach every tile, the UV workspace and the
  flat view lay tiles side by side, and Export maps writes true UDIM UVs and numbered maps.
- **Workflow.** A **Model changed: Update?** banner, the **Send to Umber** add-on in `tools/blender`, `umber --send`
  and `umber --export`, and pictures and turntable videos of the view.

## Still to do

On the board now:

- **Windows and macOS (task 13).** A Windows `.exe` builds (`scripts/windows.sh`) and opens under Wine on Vulkan.
  Windows Ink pen pressure needs a real Windows PC. macOS needs a Mac, and has no build. From the Windows build,
  the Rust code, wgpu (on Metal instead of Vulkan), the pen's touches-with-force path and the C++ parts (xatlas,
  ufbx) carry over; the MinGW cross-build and static runtime in `scripts/windows.sh` and `.cargo/config.toml` don't,
  so a Mac build wants its own script (cargo on the Mac, an `.app` bundle, signing and notarising).
- **Wayland pen (task 27).** The tablet protocol code is in (octotablet); it needs a Wayland session with a pen to
  check.
- **Performance (task 76).** Most of the review is done. Left: numbers from an integrated GPU on a clean run,
  opening a project (about a second), and saving a big one (about 1.5 s, on its own thread). The full-effects view is back to 0.84 ms at 4K
  with ten layers (0.51 ms at 2K) on an RTX 4080 Super (task 160).
- **Missed tiles (task 107, parked).** A stroke now and then misses a tile it reaches on one integrated GPU. The
  CPU and the GPU differ on the first frame of a stroke, and the cause isn't found.
- **Lazy fills, cold recomposite round the model (task 172).** Task 165 made a change near the top of the stack blend
  from the stack already made (5.3 ms at 4K with ten fills, not 14), but a whole recomposite of ten fills round the
  model still takes about 24 ms against 11.5 as pixels. Task 172 found no exact lookup that is cheaper on a curved
  model: a texel's three projections skip the ones its surface doesn't face at all (exact, 21 to 16 ms on a cube,
  nothing on the chest), and the rest is a floor of about 10 ms for ten stack read-and-writes plus about 10 ms of
  lookups and arithmetic that don't overlap it. Laying a run of fills in one pass would save most of the first, but
  needs each fill's textures bound together (arrays of textures) and a new way to keep the last two steps; not done.
  Smart mask sliders, the follow mask and the occlusion chip now blend from the layer they changed.
  On an integrated GPU a fill becomes pixels the first time it's blended (task 176): laying it at every blend
  made a whole blend about 4x slower there, and its video memory is the computer's own. UMBER_LAZY=1 keeps them
  as settings to compare.

Open notes from finished tasks:

- **FBX.** Rigs, takes, shape keys, vertex colours, second UVs, up to eight weights a vertex, step and cubic curves
  and glow come through an FBX and go out again through both exports. An in-between shape key goes out as a channel
  of its own, because a glTF can't mark one. A glow colour with no map goes out from the file's own material.
  Godot reads FBX vertex colours unconverted, so the true colours there come only from **Export to Godot**.
- **Static fallback.** A model whose rig Umber can't copy (Draco or meshopt compression, GPU instancing, or a model
  joined or rebuilt so its triangles no longer match the file) goes out as one plain mesh, and says what that cost
  and why.
- **Godot and UDIMs.** Godot has no UDIM support, so **Export to Godot** writes a material per tile.
- **16-bit maps.** Godot reads 16-bit PNGs as 8-bit.
- **Headless export.** `umber --export` needs a display, so on a server it runs under `xvfb-run`.
- **Grain.** Grain carries over an edge, but an end face isn't real end grain.
- **Video memory.** Every projection's fills take none until they're painted on (task 159). See-through and cut-out
  textures and fills laid on the flat texture still make their pixels, and a fill inside a selection is saved as
  pixels.
- **Update model.** It says how much of the model the paint followed onto, but doesn't mark the unmatched areas.
- **Unwrap.** Health runs on the UI thread, which is fine to about 100,000 triangles and may hitch on a million.
