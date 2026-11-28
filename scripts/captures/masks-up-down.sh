# Facing up and Low down masks on the Cube baked from cube-high.obj: a white "snow" fill on
# what faces up, a dark "dirt" fill low down. Make the model first (make-highpoly-test.py).
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj scripts/capture.sh scripts/captures/masks-up-down.sh
# Stills: updown-1-snow, updown-2-dirt.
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
turn 700 600 830 680
cmd "Bake from a high-poly model"
pause 5
key x                # the light colour, for snow
cmd "New fill layer"
cmd "Mask from what faces up"
pause 1
move 1500 980
pause 0.4
shot updown-1-snow
key x                # back to the dark colour, for dirt
cmd "New fill layer"
cmd "Mask from low down"
pause 1
move 1500 980
pause 0.4
shot updown-2-dirt
