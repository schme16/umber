# Editing the layout by hand on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap,
# some paint, the split view, then Points, Edges and Faces under Arrange islands: hover and
# pick, move, scale from a corner, turn with the knob, Soft with a reach, Snap to texels, and
# Ctrl+Z. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
for i in 1 2 3 4 5; do key bracketright; done
drag 560 420 900 600 40
drag 600 300 1000 420 40
drag 300 500 700 700 40
click_text "UV"
pause 1.5
click_text "Got it"
key shift+Tab
pause 1
pal "Pick UV points"
pause 0.5
# The panel scrolled down to the Pick row, and the layout zoomed in on one part.
move 1420 600
for i in 1 2 3 4 5 6 7 8 9 10; do xdotool click 5; sleep 0.05; done
move 1000 520
for i in 1 2 3 4; do xdotool click 4; sleep 0.08; done
pause 1
shot uvp-start
move 1000 640
for i in 1 2 3; do xdotool click 4; sleep 0.08; done
move 1200 980
pause 0.5
record uv-points
# Points: hover lights the one under the pen, tap picks it, drag moves it.
move 1040 513
pause 0.8
click 1040 513
pause 0.4
drag 1040 513 1088 492 25
move 1200 980
pause 0.8
shot uvp-point-moved
# Soft: the points around come along, less the further they are.
click_text "Unfold"
pause 0.5
drag 1065 680 1110 690 25
move 1200 980
pause 0.8
shot uvp-soft
click_text "Unfold"
# Edges.
click_text "Scale"
move 937 700
pause 0.8
click 937 700
drag 937 700 900 704 25
move 1200 980
pause 0.8
shot uvp-edge-moved
# Faces: a box round several, then scale from a corner and turn with the knob.
click 1523 434
drag 912 590 1010 690 25
move 1200 980
pause 0.8
shot uvp-faces
drag 1002 689 1035 720 25
move 1200 980
pause 0.8
shot uvp-scaled
drag 990 574 1062 612 30
move 1200 980
pause 0.8
shot uvp-turned
# Ctrl+Z takes each step back, the paint with it.
for i in 1 2 3 4 5; do key ctrl+z; pause 0.7; done
pause 0.6
shot uvp-undone
stop_record
