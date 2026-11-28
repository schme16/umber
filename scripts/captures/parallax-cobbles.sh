# Height as depth on deep detail: the Cube filled with the Cobblestone starter under the
# Studio HDRI, at a low angle, parallax on then off. Stills: cobbles-shelf, cobbles-on, cobbles-off.
#   UMBER_ENV_FILE=$PWD/assets/environments/studio.hdr scripts/capture.sh scripts/captures/parallax-cobbles.sh
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1.2; }
cmd "Load HDRI environment"
pause 3
cmd "Materials workspace"
click 190 220        # search
xdotool type --delay 30 "cobble"
pause 0.8
move 1590 990
shot cobbles-shelf
click 160 360        # Cobblestone
pause 0.8
click 284 474        # Fill a new layer
pause 1.5
cmd "Paint workspace"
turn() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 12); do xdotool mousemove $(( $1 + ($3 - $1) * i / 12 )) $(( $2 + ($4 - $2) * i / 12 )); sleep 0.02; done
    xdotool mouseup 3; sleep 0.3
}
turn 700 600 700 480
xdotool click 4; xdotool click 4
pause 0.6
move 1590 990
pause 0.4
shot cobbles-on
cmd "Show height as depth"
move 1590 990
pause 0.6
shot cobbles-off
