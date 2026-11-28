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
click() { move "$1" "$2"; xdotool mousedown 1; sleep 0.05; xdotool mouseup 1; sleep 0.4; }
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
# Find buttons by what they say or where the rail puts them, not by pixels that move whenever a
# panel or a tool is added (see capture_find.py). If the words can't be read, the pixels the
# script gave are the way in, so a script that still has the right ones keeps working.
FIND="$PWD/scripts/capture_find.py"
#   click_text WORDS [X Y]   click the middle of those words on screen; X Y is the fallback
click_text() {
    local at=""
    for _ in 1 2 3; do
        import -window root "$OUT/.find.png"
        at=$(python3 -I "$FIND" text "$OUT/.find.png" "$1") && break
        at=""; sleep 0.5
    done
    if [ -z "$at" ]; then
        [ $# -ge 3 ] || { echo "couldn't find '$1' on screen" >&2; return 1; }
        echo "couldn't read '$1' on screen; clicking $2 $3 instead" >&2
        at="$2 $3"
    fi
    # shellcheck disable=SC2086
    click $at
}
#   rail_tool NAME           click a tool on the rail: Brush, Eraser, Smudge, Blur, Fill, Gradient, Clone,
#                            Decal, Text, Path, Select or Picker (a window about 800 px tall or more)
rail_tool() { click $(python3 -I "$FIND" rail "$1"); }
#   rail_colour / rail_swap  the colour dots on the rail, and the swap button under them
rail_colour() { click $(python3 -I "$FIND" rail colour); }
rail_swap() { click $(python3 -I "$FIND" rail swap); }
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
