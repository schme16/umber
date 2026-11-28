# The Colour ID and baked normal views: bake the Cube from cube-high.obj (three materials: frame,
# panel, rivets), then step through the views. Make the model first (make-highpoly-test.py).
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj BIN=target/release/umber scripts/capture.sh scripts/captures/bake-views.sh
# Stills: bake-1-colour-id, bake-2-normal, bake-3-popover, bake-4-curvature.
click_text "Cube" 842 574          # Cube on the welcome card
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
cmd "Paint workspace"
cmd "Colour ID view"
move 1500 700
pause 0.8
shot bake-1-colour-id
cmd "Baked normal view"
pause 0.8
shot bake-2-normal
click_text "Views" 703 960
pause 0.6
shot bake-3-popover
key Escape
cmd "Curvature view"
pause 0.8
shot bake-4-curvature
