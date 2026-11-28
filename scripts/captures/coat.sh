# Clear coat on its own: the Cube in Worn painted metal, then Colour and Rough off and Coat on,
# a wide stroke across the front: a varnished band over the matte paint. Run with
# UMBER_HIGHPOLY_FILE set (and UMBER_EXPORT_DIR, for the export at the end). Stills:
# coat-1-before, coat-2-band, coat-3-glancing.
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
cmd "Bake from a high-poly model"
pause 5
cmd "Smart material: Worn painted metal"
pause 2
move 1590 990
pause 0.4
shot coat-1-before
cmd "Paint colour"
cmd "Paint roughness"
cmd "Paint clear coat"
for i in 1 2 3 4 5 6 7 8; do key bracketright; done
drag 420 600 880 760 40
pause 0.6
move 1590 990
pause 0.4
shot coat-2-band
turn 900 600 640 600
pause 0.6
move 1590 990
pause 0.4
shot coat-3-glancing
key ctrl+e
pause 6
