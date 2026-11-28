# The Decal tool on the built-in cube. Records decals.mp4: the next decal under the pointer,
# one pressed down and slid into place, turned by its knob and made bigger, a row stamped by
# tapping, the picture swapped while placing, an orbit round it, and a wide image placed.
# Run with BIN=target/release/umber. A recent image in the picker needs UMBER_CONFIG_DIR with a
# prefs.json listing it under "recent_decals".
click_text "Cube"
pause 1
click_text "Got it"
key d
move 760 560
for i in 1 2 3 4 5 6; do xdotool click 4; sleep 0.05; done
pause 0.8
record decals
move 560 470
pause 0.8
shot decal-ghost
drag 560 470 700 560 40
pause 0.6
shot decal-placed
drag 678 442 790 480 30
pause 0.3
key bracketright
pause 0.3
key bracketright
pause 0.8
shot decal-turned
key Return
pause 0.5
for i in 1 2 3 4 5; do key bracketleft; done
for x in 300 360 420 480 540 600 660; do click $x 830; pause 0.3; done
pause 0.6
shot decal-row
click_text "Decal" 1 90,0,1250,170
pause 0.6
click_text "Blood left footprint 1"
pause 0.8
shot decal-swapped
click 1000 820
pause 0.5
move 1000 600; xdotool mousedown 3
for i in $(seq 1 20); do xdotool mousemove $((1000 - i*3)) $((600 - i)); sleep 0.03; done
xdotool mouseup 3
pause 0.8
shot decal-orbit
click_text "Decal" 1 90,0,1250,170
pause 0.5
click_text "Blood left hand 2"
pause 0.5
key Return
click 1000 820
pause 0.3
click 820 330
pause 0.8
shot decal-label
key Return
pause 0.5
stop_record
