# Glow through to Godot: orange strokes painted with Glow on the Cube, exported (Ctrl+E) into
# UMBER_EXPORT_DIR, as cube.tscn for scripts/godot-scene-shot.gd. Still: glowgd-painted.
#   UMBER_EXPORT_DIR=$PWD/target/godot-test/drop scripts/capture.sh scripts/captures/glow-godot.sh
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
rail_colour         # the colour circle
pause 0.6
move 150 472
xdotool click --repeat 2 1   # its hex field, all selected
pause 0.3
key ctrl+a
xdotool type --delay 40 "#FF8A20"
key Return
pause 0.4
cmd "Paint glow"
click 1150 860       # empty background: closes the popover
pause 0.5
drag 560 520 1000 470 40
drag 600 650 1040 600 40
pause 0.6
move 1590 990
pause 0.4
shot glowgd-painted
key ctrl+e
pause 6
