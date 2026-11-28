# Testing and captures

## The display rule

Every screenshot, recording and scripted click or key press runs on a hidden X display, never on
the desktop someone is working at. Driving the real display moves their mouse and steals focus,
and the shots come out wrong.

```bash
cargo build
scripts/capture.sh scripts/captures/pen-popover.sh path/to/model.glb
```

`capture.sh` starts Xvfb at 1600 x 1000, puts the window at 0,0, and runs the steps file with
`move`, `click`, `drag`, `key`, `pause`, `shot NAME` and `record NAME` / `stop_record` (MP4,
H.264, plays anywhere). Output goes to `target/captures/` (or `$OUT`).

Vulkan draws on the real card under Xvfb; only presenting goes through X. The log line
`GPU: NVIDIA GeForce RTX 4080 SUPER (Vulkan, DiscreteGpu)` in `target/captures/umber.log`
confirms it. If it names llvmpipe or lavapipe, the run didn't use the GPU.

Unwrapping, projecting and repacking need models with no UVs and with poorly packed ones:

```bash
python3 scripts/make-test-models.py target/models
scripts/capture.sh scripts/captures/unwrap.sh target/models/knot-no-uvs.obj
scripts/capture.sh scripts/captures/repack.sh target/models/crate-loose-uvs.obj
scripts/capture.sh scripts/captures/projections.sh target/models/vase-no-uvs.obj
```

Export needs a folder given up front, because the folder picker would open on the real desktop
through the portal. `UMBER_EXPORT_DIR` presets it:

```bash
mkdir -p target/godot-test/models   # with a project.godot in target/godot-test
UMBER_EXPORT_DIR=$PWD/target/godot-test/models scripts/capture.sh scripts/captures/export.sh
UMBER_EXPORT_DIR=$PWD/target/godot-test/models scripts/capture.sh scripts/captures/export-fbx.sh some.fbx
```

Texture maps on their own (Export maps) take `UMBER_MAPS_DIR` the same way:

```bash
UMBER_MAPS_DIR=$PWD/target/maps-test scripts/capture.sh scripts/captures/maps-export.sh
```

Save image and Save turntable video ask for a file, so `UMBER_RENDER_DIR` presets the folder (the
files are named after the model) and `UMBER_RENDER_SIZE=WxH` the size, since the dialog's number
boxes are fiddly to drive. The dialog is clicked through at 1600x1000; check what came out with
`file` and `ffprobe`:

```bash
UMBER_RENDER_DIR=$PWD/target/render-test UMBER_RENDER_SIZE=1280x720 scripts/capture.sh scripts/captures/render-out.sh
UMBER_ENV_FILE=$PWD/assets/environments/studio.hdr UMBER_RENDER_DIR=$PWD/target/render-test UMBER_RENDER_SIZE=640x480 scripts/capture.sh scripts/captures/render-out-env.sh
```

An HDR panorama for lighting (Load HDRI) is preset with `UMBER_ENV_FILE`:

```bash
UMBER_ENV_FILE=$PWD/target/env/sky.hdr scripts/capture.sh scripts/captures/lighting.sh
```

Baking from a high-poly model takes `UMBER_HIGHPOLY_FILE`. `make-highpoly-test.py` writes a
detailed version of the built-in Cube (rounded edges, rivets, a panel groove; pass a second
number for more triangles, 600 gives 4.3 million):

```bash
python3 scripts/make-highpoly-test.py target/models
UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj scripts/capture.sh scripts/captures/highpoly.sh
```

Update model takes `UMBER_UPDATE_MODEL_FILE`. `make-remodel-test.py` writes a plain box and a
version with bevelled edges and its UVs laid out from scratch:

```bash
python3 scripts/make-remodel-test.py target/models
UMBER_UPDATE_MODEL_FILE=$PWD/target/models/crate-v2.obj BIN=target/release/umber scripts/capture.sh scripts/captures/update-model.sh target/models/crate.obj
```

Add images as layers takes `UMBER_IMPORT_FILES` (paths joined with `:`):

```bash
UMBER_IMPORT_FILES=$PWD/target/env/swatches.png scripts/capture.sh scripts/captures/import.sh target/models/knot-no-uvs.obj
```

Photoshop layers (Export layers as PSD, Import layers from PSD) take `UMBER_PSD_EXPORT` and
`UMBER_PSD_IMPORT`, each a file, so no dialog opens. The unit tests write a stack at any size and
keep the files for opening in Krita (it's a Flatpak, so keep them somewhere it can see, not
`/tmp`), and list what a file from another program holds:

```bash
UMBER_PSD_SIZE=4096 UMBER_PSD_KEEP=$PWD/target/psd cargo test --release a_stack_round
xvfb-run -a flatpak run --env=WAYLAND_DISPLAY= --command=krita org.kde.krita $PWD/target/psd/colour.psd --export --export-filename $PWD/target/psd/colour.kra
UMBER_PSD_READ=$PWD/target/psd/from-krita.psd cargo test --release reads_a_file -- --nocapture
UMBER_PSD_EXPORT=$PWD/target/psd/cube.psd UMBER_PSD_IMPORT=$PWD/target/psd/cube.psd scripts/capture.sh scripts/captures/psd.sh
```

`scripts/godot-check.gd` loads everything in that project's `res://models` with a headless Godot
and prints which texture fills each material slot.

Umber's drop-in scenes (`<model>.tscn`) are checked the same way from `res://drop`, and can be
rendered in Godot itself on a hidden display, dropped into a plain level with sky, sun and SSAO:

```bash
UMBER_EXPORT_DIR=$PWD/target/godot-test/drop UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj \
  scripts/capture.sh scripts/captures/godot-drop.sh
godot --headless --path target/godot-test --import
godot --headless --path target/godot-test --script ../../scripts/godot-scene-check.gd
SHOT_SCENE=cube SHOT_OUT=$PWD/target/cube.png xvfb-run -a -s "-screen 0 1280x960x24" \
  godot --path target/godot-test --resolution 1280x960 --script ../../scripts/godot-scene-shot.gd
```

Add decals… takes its folder from `UMBER_DECALS_DIR`, and `UMBER_DECAL_LIBRARY` points Your
decals at a scratch folder so a run never adds to (or removes from) the real one. The same
import runs without a window as `umber --import-decals <folder>`:

```bash
UMBER_DECALS_DIR=~/Downloads/decals UMBER_DECAL_LIBRARY=$PWD/target/decal-lib \
    scripts/capture.sh scripts/captures/decal-pack.sh
UMBER_DECAL_SHEET=/tmp/sheet.png UMBER_DECAL_ONLY="Road cracks;Manhole cover" \
    cargo test --release decal_sheet -- --ignored   # built-ins on one sheet, lit
```

Baking from a high-poly model by mesh name: `scripts/make-fingers-test.py target/models` writes five close
fingers (`Finger1_low`.. and `Finger1_high`..), a cage, and a bevelled plate for the anti-aliasing;
`scripts/captures/bake-names.sh` bakes them and exports the maps (`UMBER_CAGE_FILE` presets the cage).

`umber --export project.umber` opens the project on a hidden window and writes the export, so it
checks export end to end: run it under `xvfb-run -a` and compare the files with Export to Godot's
(they come out byte for byte the same). The Blender add-on in `tools/blender` is tried by
`scripts/captures/blender-send.sh` (install it into a scratch profile with `BLENDER_USER_RESOURCES`
first); the bridge folder it drops sends in is under `UMBER_CONFIG_DIR`.

Material from a photo takes its photo from `UMBER_PHOTO_FILE`, so the picker doesn't open on the
real desktop. A test photo of bricks (Poly Haven's CC0 Brick Wall 005, with a lit side, shadows
and camera noise added, cut off the brick pattern so it doesn't tile) is made in
`target/photo-test`; the unit test times each stage at 512, 1024 and 2048 and writes the maps
and a lit view for looking at:

```bash
UMBER_PHOTO_TEST_FILE=$PWD/target/photo-test/brick-photo.jpg UMBER_PHOTO_TEST_OUT=$PWD/target/photo-test/out \
    cargo test --release looks_at_a_photo -- --nocapture
UMBER_PHOTO_FILE=$PWD/target/photo-test/brick-photo.jpg UMBER_CONFIG_DIR=$PWD/target/photo-cfg \
    BIN=target/release/umber scripts/capture.sh scripts/captures/photo-material.sh assets/practice/crate.glb
```

Material Maker (installed here at `lutris-applications/material-maker`) is found through
`UMBER_MATERIAL_MAKER`. Under Xvfb it needs the software Vulkan device and doesn't quit after
exporting (Umber closes it once the maps are written), so captures pass
`UMBER_MATERIAL_MAKER_ARGS="--gpu-index 1"`. The online library's list and thumbnails are
cached; point `UMBER_CACHE_DIR` at a scratch folder:

```bash
MM=/mnt/109313D2109313D2/lutris-applications/material-maker
UMBER_MATERIAL_MAKER=$MM/material_maker.x86_64 UMBER_MATERIAL_MAKER_ARGS="--gpu-index 1" \
    UMBER_CONFIG_DIR=$PWD/target/mm-cfg UMBER_CACHE_DIR=$PWD/target/mm-cache \
    scripts/capture.sh scripts/captures/material-maker.sh $MM/examples/rusted_metal.ptex
UMBER_NODE_SHEET=/tmp/nodes.png UMBER_SHADER_DIR=$PWD/target/godot-test/models \
    cargo test --release node_sheet -- --ignored   # every graph node's demo, and as Godot shaders
```

Free materials and HDRIs (Poly Haven, ambientCG) come over the network with curl: lists, thumbnails
and downloads all land in `$UMBER_CACHE_DIR/cc0`, and a downloaded material is copied into
`$UMBER_CONFIG_DIR/materials` with its credit. Keep both folders between runs to see the cached
case, and run with `https_proxy=http://127.0.0.1:9` (every fetch fails at once) for the offline one.
The parsing is tested on saved sample JSON (`src/cc0_samples`), so `cargo test cc0` needs no network:

```bash
export UMBER_CONFIG_DIR=$PWD/target/cc0-config UMBER_CACHE_DIR=$PWD/target/cc0-cache
scripts/capture.sh scripts/captures/cc0-browse.sh      # ambientCG: browse, 1K, add, paint
scripts/capture.sh scripts/captures/cc0-polyhaven.sh   # Poly Haven: search, 1K, add, the shelf
scripts/capture.sh scripts/captures/cc0-hdri.sh        # HDRIs from both sites light the model
https_proxy=http://127.0.0.1:9 scripts/capture.sh scripts/captures/cc0-offline.sh
```

Godot's headless renderer doesn't compile shaders: to check a `.gdshader`, draw it under
`xvfb-run` with `--gpu-index 1` and look for `SHADER ERROR`. `scripts/godot-shader-check.gd`
draws every material in a project's `models/` folder:

```bash
cp scripts/godot-shader-check.gd target/godot-test/check.gd && cd target/godot-test
xvfb-run -a $GODOT --gpu-index 1 --path . --import
xvfb-run -a $GODOT --gpu-index 1 --path . -s check.gd 2>&1 | grep ERROR
```

To check a graph's Godot shader draws the colours Umber does, write a few and draw them in Godot
(unshaded, straight on), which prints how far each is off in 8-bit steps:

```bash
UMBER_PARITY_DIR=/tmp/parity cargo test --release write_parity_shaders -- --ignored
scripts/shader-parity.sh /tmp/parity
```

Graphs draw on the GPU for fills (`graph_gpu.rs`), checked against the CPU drawing by the
`gpu_matches_cpu` test. `UMBER_GRAPH_CPU=1` makes the app use the CPU, to compare;
`UMBER_GRAPH_GPU_SHEET=out.png cargo test --release graph_gpu_sheet -- --ignored` draws a
corner of two graphs both ways, and `graph_gpu_timing` (with `--nocapture`) times them.

The starter materials are graphs too (`assets/starters`, written by `src/starter_build`). Their
files are checked against the builder by a test; to change one, edit `starter_build` and run
`cargo test write_starter_files -- --ignored`. `starters_draw_the_same_on_the_gpu` holds the GPU
to the CPU for all 38, fresh and aged, and prints what 2048 costs with `--nocapture`;
`UMBER_ONLY=Rust,Wood UMBER_WEATHER=0.8,0.7 cargo test starters_match -- --ignored --nocapture`
prints how far each graph strays from the Rust drawing, per map.

Project files need the same for the save dialog, and a recovery folder of their own so a run
never offers your real unsaved work back (or throws it away). `UMBER_SAVE_PATH` and
`UMBER_RECOVERY_DIR` preset them. Ctrl+Q stands in for the window's close button, since Xvfb has
no window manager to send one:

```bash
UMBER_SAVE_PATH=$PWD/target/proj/cube.umber UMBER_RECOVERY_DIR=$PWD/target/proj/recovery \
    scripts/capture.sh scripts/captures/project-save.sh
UMBER_RECOVERY_DIR=$PWD/target/proj/recovery scripts/capture.sh scripts/captures/project-recover.sh
```

Things Xvfb cannot show (the Huion pen itself, presenting to a real monitor) go to the user as
a hand-off.

## Captures that lag

- On bigger models (the torus knot) the debug build is too slow for shots to keep up: run with
  `BIN=target/release/umber`.
- A shot can show the frame before the last click or key. Move the pointer and pause before a
  `shot` so egui draws again.
- The command palette is the steady way to reach things in a script: type the command's name
  and press Return (twice is safe; a second Return does nothing once it has closed).
- First-run tips appear where clicks often land (the Select tool's, the UV workspace's): click
  **Got it** first.
- Windows builds: `scripts/windows.sh`, then run the .exe under Wine with its own
  `WINEPREFIX` (it draws on the RTX through Vulkan). Godot can load exported shaders headless:
  `Godot --headless --path <project> -s check.gd`.

See-through paint (glass, water, frosted plastic) is drawn against what's behind it, so look at it
under an environment as well as the rig. `scripts/transmission-looks.sh` takes the before and after
stills for three starting points under both; `scripts/captures/transmission-sphere.sh` is the one
run (`STARTING_POINT` 0 to 5, `UMBER_ENV_FILE` for an environment), and
`scripts/captures/transmission-export.sh` writes the same sphere to a Godot project in
`UMBER_EXPORT_DIR`. A Godot 4.7 headless load of the `.tres` should print `refraction_enabled=true`.

## Unit tests

`cargo test`. The pressure curve and XInput2 fixed-point maths are in `src/pen.rs`; unwrap,
the projections, repack and the UV health numbers in `src/unwrap.rs`; paint transfer to new UVs in `src/texset.rs`;
FBX import in `src/mesh.rs`; a project save and reopen that must come back bit for bit in `src/project.rs`; export naming, `res://` paths, map readback and a GLB round trip in
`src/export.rs`. `UMBER_TEST_MODELS=dir cargo test opens_every -- --nocapture` opens every model
in a folder and prints what came in.

## Finding things

```
scripts/capture.sh scripts/captures/help.sh          # first tip, palette, search, a greyed reason, the sheet
scripts/capture.sh scripts/captures/space-orbit.sh   # Space+drag orbits and paints nothing
```

Each capture gets a fresh `UMBER_CONFIG_DIR`, so tips show as they would the first time. The
phrase table in `src/commands.rs` (`cargo test commands`) is the findability check: every row is
something a person typed, and its command must come up in the top three. Add a row whenever
somebody can't find something.
