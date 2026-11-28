# Update model: paint across the edges of a plain box, bake, then bring in a version with
# bevelled edges and UVs laid out from scratch, and see the paint where it was.
#   python3 scripts/make-remodel-test.py target/models
#   UMBER_UPDATE_MODEL_FILE=$PWD/target/models/crate-v2.obj BIN=target/release/umber \
#     scripts/capture.sh scripts/captures/update-model.sh target/models/crate.obj
# Stills: um-1-before, um-2-colour-before, um-3-flat-before, um-4-after, um-5-colour-after,
# um-6-flat-after, um-7-undone, um-8-turned.
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.5
turn() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 12); do xdotool mousemove $(( $1 + ($3 - $1) * i / 12 )) $(( $2 + ($4 - $2) * i / 12 )); sleep 0.02; done
    xdotool mouseup 3; sleep 0.3
}
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
still() { move 1500 900; pause 0.5; shot "$1"; }
turn 700 600 820 520
pause 0.5
key f
pause 0.8
key b
for i in $(seq 1 6); do key bracketright; done
# Strokes right across the edges between faces.
drag 520 360 1080 700 70
pause 0.3
drag 560 760 1060 300 70
pause 0.3
drag 800 230 800 800 70
pause 0.5
cmd "Bake mesh maps"
pause 4
still um-1-before
cmd "Colour view"
still um-2-colour-before
cmd "Lit view"
key Tab
pause 1
still um-3-flat-before
key Tab
pause 0.8
cmd "Update model"
pause 6
still um-4-after
cmd "Colour view"
still um-5-colour-after
cmd "Lit view"
key Tab
pause 1
still um-6-flat-after
key Tab
pause 0.8
key ctrl+z
pause 1.5
still um-7-undone
key ctrl+shift+z
pause 1.5
turn 800 600 700 560
pause 0.8
still um-8-turned
