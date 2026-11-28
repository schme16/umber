#!/bin/bash
# Text in a font file stays editable after the file moves: letter in a font file, save, take the
# file away, open the project and retype the text. Run it on its own, not through capture.sh:
#   BIN=target/release/umber scripts/captures/kept-font.sh
# Stills (in $OUT, default target/captures): kept-1-lettered, kept-2-selected, kept-3-retyped.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp assets/fonts/JetBrainsMono-Regular.ttf "$work/Kept Mono.ttf"
UMBER_FONT_FILE="$work/Kept Mono.ttf" UMBER_SAVE_PATH="$work/lettered.umber" scripts/capture.sh scripts/captures/kept-font-1-save.sh
rm "$work/Kept Mono.ttf"
scripts/capture.sh scripts/captures/kept-font-2-reopen.sh "$work/lettered.umber"
