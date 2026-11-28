# Alpha through to Godot: slots cut through the Cube with Alpha at 0, exported (Ctrl+E) into
# UMBER_EXPORT_DIR, as cube.tscn for scripts/godot-scene-shot.gd. Still: alphagd-painted.
#   UMBER_EXPORT_DIR=$PWD/target/godot-test/drop scripts/capture.sh scripts/captures/alpha-godot.sh
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "Paint alpha"
for i in 1 2 3 4; do key bracketright; done
drag 560 520 1000 470 40
drag 600 650 1040 600 40
pause 0.6
move 1590 990
pause 0.4
shot alphagd-painted
key ctrl+e
pause 6
