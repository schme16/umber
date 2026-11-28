#!/bin/bash
# Draws the Godot shaders Umber writes in Godot itself, unshaded, and compares each with what
# Umber draws for the same graph, so a shader that comes out a different colour shows up as a number.
#   UMBER_PARITY_DIR=/tmp/parity cargo test --release write_parity_shaders -- --ignored
#   scripts/shader-parity.sh /tmp/parity [name ...]
# Needs Godot (GODOT=path to override) and Xvfb. Prints, per material, the mean and the 99th
# percentile of the difference in 8-bit steps; the Godot pictures are left beside the Umber ones
# as <name>.godot.png.
set -e
DIR=$(realpath "$1"); shift || true
GODOT=${GODOT:-/mnt/109313D2109313D2/lutris-applications/godot/Godot_v4.7.2-stable_linux.x86_64}
HERE=$(dirname "$(realpath "$0")")
PROJ=$(mktemp -d)
trap 'rm -rf "$PROJ"' EXIT
printf 'config_version=5\n\n[application]\n\nconfig/name="Shader parity"\nconfig/features=PackedStringArray("4.7")\n\n[display]\n\nwindow/size/viewport_width=256\nwindow/size/viewport_height=256\n' > "$PROJ/project.godot"
cp "$HERE/godot-shader-shot.gd" "$PROJ/shot.gd"
names=("$@")
[ ${#names[@]} -gt 0 ] || names=($(cd "$DIR" && for d in */; do echo "${d%/}"; done))
for n in "${names[@]}"; do
	cp -r "$DIR/$n" "$PROJ/$n"
	# Straight on, with no parallax sliding the picture, so only the colours are compared.
	grep -q '^shader_parameter/height_scale' "$PROJ/$n/$n.tres" && sed -i 's|^shader_parameter/height_scale = .*|shader_parameter/height_scale = 0.0|' "$PROJ/$n/$n.tres"
	if grep -q '^render_mode' "$PROJ/$n/$n.gdshader"; then
		sed -i 's/^render_mode /render_mode unshaded, /' "$PROJ/$n/$n.gdshader"
	else
		sed -i 's/^shader_type spatial;/shader_type spatial;\nrender_mode unshaded;/' "$PROJ/$n/$n.gdshader"
	fi
done
"$GODOT" --path "$PROJ" --headless --import >/dev/null 2>&1 || true
for n in "${names[@]}"; do
	SHOT_MAT="res://$n/$n.tres" SHOT_OUT="$DIR/$n.godot.png" xvfb-run -a -s "-screen 0 256x256x24" "$GODOT" --path "$PROJ" --rendering-driver vulkan --resolution 256x256 -s shot.gd 2>&1 | grep -E "ERROR|SHADER" | head -5 || true
done
python3 -I - "$DIR" "${names[@]}" <<'PY'
import sys
import numpy as np
from PIL import Image
d = sys.argv[1]
for n in sys.argv[2:]:
    try:
        cpu = np.asarray(Image.open(f"{d}/{n}.cpu.png").convert("RGB"), dtype=np.float32)
        g = Image.open(f"{d}/{n}.godot.png").convert("RGB").resize(cpu.shape[1::-1], Image.BOX)
    except Exception as e:
        print(f"{n}: no picture ({e})")
        continue
    diff = np.abs(np.asarray(g, dtype=np.float32) - cpu)
    print(f"{n}: mean {diff.mean():.2f}, p99 {np.percentile(diff, 99):.1f}")
PY
