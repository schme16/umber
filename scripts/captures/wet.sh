# Painting wetness: Concrete filled over the Cube, then Paint wetness and a few strokes along
# the bottom: darker and glossier where it's wet. Still: wet-1.
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
turn() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 12); do xdotool mousemove $(( $1 + ($3 - $1) * i / 12 )) $(( $2 + ($4 - $2) * i / 12 )); sleep 0.02; done
    xdotool mouseup 3; sleep 0.3
}
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
turn 700 600 830 680
cmd "Smart material: Weathered concrete"
pause 2
cmd "Paint wetness"
for i in $(seq 1 8); do key bracketright; done
drag 420 760 900 820 40
drag 400 700 880 760 40
pause 0.6
move 1590 990
pause 0.4
shot wet-1
