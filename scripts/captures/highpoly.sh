# Baking from a high-poly model onto the built-in Cube. Make the model first:
#   python3 scripts/make-highpoly-test.py target/models
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj scripts/capture.sh scripts/captures/highpoly.sh
# Stills: hp-1-before, hp-2-panel, hp-3-after, hp-4-turned, hp-5-flat.
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
# Right-drag turns the model.
turn() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 12); do xdotool mousemove $(( $1 + ($3 - $1) * i / 12 )) $(( $2 + ($4 - $2) * i / 12 )); sleep 0.02; done
    xdotool mouseup 3; sleep 0.3
}
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Studio light"
turn 700 600 860 470
pause 0.8
move 1500 900
pause 0.5
shot hp-1-before
cmd "UV workspace"
cmd "Bake from a high-poly model"
pause 6
move 1420 700
for i in $(seq 1 15); do xdotool click 5; sleep 0.05; done
pause 0.5
move 1500 980
pause 0.5
shot hp-2-panel
cmd "Paint workspace"
move 1500 900
pause 0.5
shot hp-3-after
turn 900 600 700 660
pause 0.8
move 1500 900
pause 0.5
shot hp-4-turned
key Tab
pause 1
move 1500 900
pause 0.5
shot hp-5-flat
