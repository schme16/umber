# Colour IDs: bake the Cube from cube-high.obj (three materials: frame, panel, rivets), then a
# fill layer masked to the panels by clicking one. Make the model first (make-highpoly-test.py).
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj scripts/capture.sh scripts/captures/colour-id.sh
# Stills: id-1-maps, id-1b-hover, id-2-masked.
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
turn() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 12); do xdotool mousemove $(( $1 + ($3 - $1) * i / 12 )) $(( $2 + ($4 - $2) * i / 12 )); sleep 0.02; done
    xdotool mouseup 3; sleep 0.3
}
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Studio light"
turn 700 600 860 470
cmd "UV workspace"
cmd "Bake from a high-poly model"
pause 5
move 1420 700
for i in $(seq 1 15); do xdotool click 5; sleep 0.05; done
pause 0.5
move 1500 980
pause 0.4
shot id-1-maps
cmd "Paint workspace"
cmd "New fill layer"
cmd "Mask from colour ID"
move 640 560         # over a panel: it lights up before the click
pause 0.6
shot id-1b-hover
click 640 560        # a panel
pause 1
move 1500 980
pause 0.4
shot id-2-masked
