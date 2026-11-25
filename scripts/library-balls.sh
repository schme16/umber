#!/bin/bash
# The library's shelf balls on a hidden X display, one picture each, then a labelled sheet per
# group:  scripts/library-balls.sh <out dir> [groups, comma separated]
set -euo pipefail
OUT=$(realpath -m "$1"); ONLY=${2:-}
if [ -z "${UMBER_IN_XVFB:-}" ]; then
    export UMBER_IN_XVFB=1
    exec xvfb-run -a -s "-screen 0 1280x800x24" "$0" "$@"
fi
cd "$(dirname "$0")/.."
# Only the groups being drawn are cleared, so drawing one leaves the others' sheets alone.
if [ -z "$ONLY" ]; then rm -rf "$OUT"; else IFS=, read -ra GS <<< "$ONLY"; for g in "${GS[@]}"; do rm -rf "$OUT/$g" "$OUT/$g.png"; done; fi
mkdir -p "$OUT"
export UMBER_CONFIG_DIR=$(mktemp -d) UMBER_RECOVERY_DIR=$(mktemp -d)
UMBER_LIBRARY_BALLS="$OUT" UMBER_LIBRARY_ONLY="$ONLY" WGPU_BACKEND=vulkan timeout 600 "${BIN:-./target/debug/umber}" > "$OUT/umber.log" 2>&1 || true
for d in "$OUT"/*/; do
    g=$(basename "$d")
    [ -n "$ONLY" ] && [[ ",${ONLY,,}," != *",${g,,},"* ]] && continue
    montage -label '%t' -font DejaVu-Sans -pointsize 15 -fill '#ddd' -background '#1e1b18' -geometry 256x256+6+6 -tile 6x "$d"*.png "$OUT/$g.png"
done
ls "$OUT"/*.png
