#!/bin/bash
# Screenshots and videos of Umber on a hidden X display, never on the desktop someone is using.
#
#   scripts/capture.sh <steps.sh> [umber args...]
#
# Starts Xvfb (1600x1000, or SIZE=WxH), runs the debug build on it, waits 2 s (or SETTLE seconds: 0 to
# catch what happens as it opens), then sources <steps.sh> with these helpers:
#   move X Y        put the pointer at window coordinates (the window sits at 0,0)
#   click X Y       move there and click (left button)
#   drag X1 Y1 X2 Y2 [steps]   press, move in steps, release
#   key KEYS        xdotool key syntax, e.g. key ctrl+o
#   pause SECONDS   let frames settle
#   shot NAME       PNG of the whole screen -> $OUT/NAME.png
#   record NAME     start an MP4 of the screen -> $OUT/NAME.mp4
#   stop_record     finish it
#   click_text NAME [N] [BOX]   click a button, tab, chip or tool by its name (see below), not by pixels
#   rail_tool NAME, rail_colour, rail_swap   the tool rail, on a tall window or a short one
#
# A NEW SCRIPT clicks by name with click_text and the rail helpers, so it survives a panel moving or a
# tool being added. A raw click X Y is for the model or the canvas only, which have no name.
#
# Vulkan draws on the real card under Xvfb (only presenting goes through X), so this is the
# GPU path, not llvmpipe: the log line "GPU: ..." in $OUT/umber.log says which adapter ran.
# Output goes to $OUT (default target/captures). BIN=target/release/umber captures the release
# build, for anything that has to keep up with the pointer.
set -euo pipefail

SIZE=${SIZE:-1600x1000}
if [ -z "${UMBER_IN_XVFB:-}" ]; then
    export UMBER_IN_XVFB=1 SIZE
    exec xvfb-run -a -s "-screen 0 ${SIZE}x24" "$0" "$@"
fi

STEPS=$(realpath "$1"); shift
cd "$(dirname "$0")/.."
OUT=${OUT:-target/captures}
mkdir -p "$OUT"

# A fresh preferences folder unless one is given, so first-run tips show as they would for
# someone new, and the captures never touch the real one.
export UMBER_CONFIG_DIR=${UMBER_CONFIG_DIR:-$(mktemp -d)}
# Likewise recovery copies, so a capture never leaves "unsaved work" on the real welcome card.
export UMBER_RECOVERY_DIR=${UMBER_RECOVERY_DIR:-$(mktemp -d)}
# Umber lists the widgets it has drawn, by name and place, in here (src/widget_names.rs), for click_text.
export UMBER_WIDGETS=$(mktemp -d)/widgets.json

# Whether the screen is all black, as it is before the first frame lands, and as it stays when
# the card's frames never reach Xvfb (seen with NVIDIA now and then: it then works again later).
black() { [ "$(import -window root -colorspace gray -format '%[fx:maxima]' info: 2>/dev/null)" = 0 ]; }

APP=""
REC=""
cleanup() {
    [ -n "$REC" ] && kill -INT "$REC" 2>/dev/null && wait "$REC" 2>/dev/null || true
    [ -n "$APP" ] && kill "$APP" 2>/dev/null || true
}
trap cleanup EXIT

# Start Umber, wait for its window and its first drawn frame. Twice at most: a window that stays
# black is restarted once, and a second black one stops here rather than saving black shots.
for attempt in 1 2; do
    WGPU_BACKEND=vulkan "${BIN:-./target/debug/umber}" "$@" > "$OUT/umber.log" 2>&1 &
    APP=$!
    WIN=""
    for _ in $(seq 1 80); do
        WIN=$(xdotool search --name 'Umber$' 2>/dev/null | head -1 || true)
        [ -n "$WIN" ] && break
        sleep 0.25
    done
    [ -n "$WIN" ] || { echo "Umber window never appeared; see $OUT/umber.log" >&2; exit 1; }
    xdotool windowmove "$WIN" 0 0
    xdotool windowsize "$WIN" "${SIZE%x*}" "${SIZE#*x}"
    for _ in $(seq 1 ${FIRST_FRAME_WAIT:-40}); do black || break; sleep 0.25; done
    black || break
    kill "$APP" 2>/dev/null; wait "$APP" 2>/dev/null || true; APP=""
    [ "$attempt" = 2 ] && { echo "Umber's window stayed black on $DISPLAY (frames not reaching Xvfb); see $OUT/umber.log" >&2; exit 1; }
    echo "Umber's window stayed black; starting it again" >&2
    sleep 1
done
sleep ${SETTLE:-2}

move() { xdotool mousemove "$1" "$2"; sleep 0.15; }
# CLICK_LOG=file notes what each click lands on, by name, to turn a script's pixels into names.
click() {
    [ -z "${CLICK_LOG:-}" ] || [ "${BASH_SOURCE[1]}" != "$STEPS" ] || echo "$(basename "$STEPS"):${BASH_LINENO[0]} click $1 $2 -> $(at "$1" "$2" || echo '(nothing)')" >> "$CLICK_LOG"
    move "$1" "$2"; xdotool mousedown 1; sleep 0.05; xdotool mouseup 1; sleep 0.4
}
drag() {
    local n=${5:-20}
    move "$1" "$2"; xdotool mousedown 1
    for i in $(seq 1 "$n"); do
        xdotool mousemove $(( $1 + ($3 - $1) * i / n )) $(( $2 + ($4 - $2) * i / n )); sleep 0.02
    done
    xdotool mouseup 1; sleep 0.3
}
# No window manager runs under Xvfb, so give the window keyboard focus first.
key() { xdotool windowfocus --sync "$WIN" 2>/dev/null || true; xdotool key "$@"; sleep 0.3; }
pause() { sleep "$1"; }
# Find buttons by name, never by pixels, which move whenever a panel or a tool is added. Umber
# writes every named widget and its box to $UMBER_WIDGETS (src/widget_names.rs) and
# capture_find.py looks the name up there: no OCR, and the same on a short window or a tall one.
# A new script uses these helpers, so a click on the model or the canvas is the only raw X Y in it.
FIND="$PWD/scripts/capture_find.py"
#   click_text NAME [N] [X0,Y0,X1,Y1]   click the middle of the Nth (default 1st) widget called NAME: a label,
#                       or the first words of an icon's tooltip ("Brush" for "Brush (B)"). The box keeps it
#                       to what sits inside. Waits up to 5 s for it to appear, then tries reading the
#                       screen with tesseract, then fails.
click_text() { local at; at=$(find_text "$@") || return 1; click $at; }
#   rclick_text NAME [N] [BOX]   the same with the right button (a context menu)
rclick_text() { local at; at=$(find_text "$@") || return 1; move $at; xdotool click 3; sleep 0.4; }
find_text() {
    local at="" i
    sleep 0.2
    for i in $(seq 1 25); do
        at=$(python3 -I "$FIND" name "$UMBER_WIDGETS" "$@") && break
        at=""; sleep 0.2
    done
    if [ -z "$at" ]; then
        import -window root "$OUT/.find.png"
        at=$(python3 -I "$FIND" text "$OUT/.find.png" "$1" "${2:-1}") || at=""
    fi
    [ -n "$at" ] || { echo "couldn't find '$1' on screen" >&2; return 1; }
    echo "$at"
}
#   at X Y    what is under that pixel, by name (for finding out what to click)
at() { python3 -I "$FIND" at "$UMBER_WIDGETS" "$1" "$2"; }
#   rail_tool NAME   a tool on the rail: Brush, Eraser, Smudge, Blur, Fill, Gradient, Clone, Decal, Text,
#                    Path, Select or Picker. One across on a tall window, two across on a short one.
rail_tool() {
    case "$1" in Clone) set -- "Clone stamp";; Picker) set -- "Colour picker";; esac
    click_text "$1" 1 0,0,140,100000
}
#   rail_colour / rail_swap  the colour dots on the rail, and the swap button under them
rail_colour() { click_text "Colour" 1 0,0,140,100000; }
rail_swap() { click_text "Swap colours" 1 0,0,140,100000; }
shot() {
    import -window root "$OUT/$1.png"
    if black; then echo "warning: $1 is all black" >&2; fi
    echo "$OUT/$1.png"
}
record() {
    ffmpeg -loglevel error -y -f x11grab -framerate 30 -video_size "$SIZE" -i "$DISPLAY" \
        -c:v libx264 -pix_fmt yuv420p -crf 22 -movflags +faststart "$OUT/$1.mp4" &
    REC=$!; sleep 0.5
}
stop_record() { kill -INT "$REC"; wait "$REC" 2>/dev/null || true; REC=""; }

# shellcheck source=/dev/null
source "$STEPS"
grep -m1 "GPU:" "$OUT/umber.log" || true
