# Umber

Fast, GPU-accelerated UV unwrapping and texture/material painting for game artists.
Open a model, with or without UVs, and start painting with a pen, mouse or keyboard,
then export a game-ready model to Godot.

Status: early. Model import, the lit viewport, the GPU layer stack and the brush work; auto-unwrap and Godot export are next.
See [docs/ROADMAP.md](docs/ROADMAP.md).

## Run

```sh
cargo run --release                 # opens the welcome screen
cargo run --release -- model.glb    # opens a model straight away (binary: umber)
```

Linux only for now. You need a Vulkan driver.

## Controls

| Action | Pen / mouse | Keys |
|---|---|---|
| Orbit | Right or middle drag, or Alt + drag | |
| Pan | Shift + right or middle drag | |
| Zoom | Scroll | |
| Frame the model | | F |
| Open a model (glTF, OBJ, FBX, STL, PLY) | Drop a file on the window | Ctrl+O |
| Bring in a changed version of the model and keep the paint | **Update model…** (the arrow beside Open, or the palette): every layer and mask follows, and mesh maps bake again | |
| Update the model when its file changes, or send it from Blender | Umber watches the file the model came from and offers **Model changed: Update?**; the Blender add-on in `tools/blender` sends the selection to a running Umber (`umber --send model.glb` does the same from a terminal) | |
| Export without opening a window | `umber --export project.umber [--preset <name>] [--out <folder>]` writes what **Export to Godot** writes, or with a preset what **Export maps…** writes, then exits (on a server, under `xvfb-run`) | |
| Tools | Tool rail on the left | B E S G C D W I |
| Paint | Left drag with Brush or Eraser | |
| Select part of the model | Select tool: drag a rectangle or ellipse, click with the wand, or paint with quick select. Shift adds, Ctrl takes away; painting stays inside | W, Ctrl+A, Ctrl+D, Ctrl+Shift+I |
| Copy, cut and paste | Copy or cut what you can see of the selection; paste puts it back over the same spot to drag, size and turn, and a click away (or Enter) sets it down | Ctrl+C, Ctrl+X, Ctrl+V |
| Paint a layer's mask | **Edit** beside **Mask** in the layer's settings, or its mask badge in the list: every tool then paints the mask | M |
| Fill a UV island | Click with Fill (Shift + click: the whole material) | |
| Pick colour and material | Click with the Colour picker | |
| Brush size | | [ and ] |
| Swap colours | | X |
| Undo, redo | | Ctrl+Z, Ctrl+Shift+Z |
| Texture maps for Unity, Unreal or anything | **Export maps…** in the Export workspace: packed for Godot, Unity URP or HDRP, Unreal, or as separate maps; PNG, TGA or EXR; file names from a template | |
| A picture or a turntable video for a portfolio or a review | **Save image…** and **Save turntable video…** in the palette: the 3D view drawn at the size you pick, without the panels, on a transparent, flat colour or environment background; the video is one full turn as an MP4 (needs ffmpeg) or a GIF | Ctrl+K |
| Paint on the texture laid flat | **Flat** on the view bar: the brush, eraser, fill and the Select tool work on the texture; right-drag slides it, scrolling zooms | Tab |
| Blur | The **Blur** tool softens what's under the brush, so a hard edge or a rough patch melts into its neighbours; **Soften** in the brush bar sets how far. It works on paint, not masks | R |
| Gradient | The **Gradient** tool: drag across the model or the flat texture to lay your front colour fading into the back one, in a **Band** or in **Rings**, or out to nothing with **Fade out**. It paints the layer you're on, stays inside a selection, and lifting the pen keeps it as one undo step | H |
| Your colours | A strip under the brush bar keeps colours you want again: **+** keeps the one you're painting with (it turns to **-** to drop it), a tap paints with one, Shift+tap sets the back colour, right-click drops it. Kept in the project and in your preferences; **Your colours** in the palette hides the strip | |
| Clone, smudge, mirror | Clone stamp: Ctrl+click where to copy from, then paint. Smudge drags paint along. **Mirror** in the brush bar paints the other side too (X, Y or Z) | C, S |
| Pattern generator | **Pattern generator…** (palette): bricks, planks, tiles, hexagons, stones, noise, stripes, checker, dots, tuned with a few sliders and two colours; paint with it or fill a new layer | |
| Tablet layout | The tool wheel opens round the pointer (put Q on an express key or pen button); \\ folds the panels away; **Interface: small / normal / large / extra large** in the palette | Q, \\ |
| Change a key | ? opens the shortcut sheet: click a key, press the new one (Backspace takes it away); **Every command** lists the ones without keys | ? |
| Build a material | Materials workspace, **Build your own…**: wire noise, patterns and starter materials through mixes and levels into the material's colour, roughness, metal and height; paint with it or fill a layer | |
| Lighting | The sun button on the view bar: Studio, Outdoor, Dramatic or Soft, or light from an HDR panorama shown behind the model; a floor shadow | T turns the model round |
| Free materials and HDRIs | **Browse** on the Materials shelf (or **Browse free materials** in the palette): CC0 materials from Poly Haven and ambientCG as thumbnails you can search, downloaded at 1K to 8K and added to your materials with their credit. **Browse free HDRIs…** in the lighting panel does the same for environments. What you've fetched is kept, so it works without a connection afterwards | |
| Bake mesh maps | **Bake** under Mesh maps in the UV workspace: occlusion (darkens creases in the material), curvature, thickness and normals; a layer's mask can come **From…** its Edges, Crevices or Thin parts, or from **The paint under it**, so wear and grime follow painted dents live | |
| Materials | The colour circles, Texture: steel, rust, wood, leather and ten more paint colour, height, roughness and metal at once; **Fill a new layer** (or **New material layer**) covers the model, or just the selection | |
| Material from a photo | **Material from a photo…** (palette, or **Material from a photo…** on the Materials shelf): pick a picture of a wall, floor or any surface; its edges are blended so it tiles, the lighting is taken out, and height, normal and roughness maps are worked out, each with a slider and a live preview (lit, or any one map, or four tiles side by side). **Add to my materials** keeps it under Yours like any other texture set | |
| Images as layers | Drop images on the window, or **Add images as layers…**: each is laid along the UVs; a texture set comes in as one with all its maps | |
| Layers in Photoshop | **Export layers as PSD: Colour…** (or Roughness, Metal, Height) writes the selected material's layers as a .psd for Photoshop, Krita, GIMP or Affinity: names, blend modes, opacity, masks and folders carry over, filter layers are left out. **Import layers from PSD…** brings a file's layers in on top of the stack, groups as folders | |
| Adjust a layer's colour | **Adjust colour** under a layer's opacity: hue, saturation, brightness, contrast | |
| Export to Godot | **Export to Godot** (asks for a folder the first time) | Ctrl+E |

## Formats

Opens .glb, .gltf, .obj and .fbx (binary or ASCII, read with ufbx; Z-up and centimetre files
come in Y-up and in metres).

**Export to Godot** writes a `.glb` with the painted maps inside, and beside it, for each
material, the same maps as PNGs (albedo, ORM and normal) and an `ORMMaterial3D` `.tres` that
points at them. Export into a folder inside your Godot project and Godot's importer uses those
PNGs for the model too, so there's one copy of each map. Maps are 2048, 1024 or 512 px.

## Licence

MIT. The bundled fonts are under the SIL Open Font License (Inter, JetBrains Mono)
and ISC (Lucide icons); see `assets/fonts/`.
