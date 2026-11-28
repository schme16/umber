# Stitch, Split and the UV brushes on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap,
# some paint, the split view; an outline edge of the small island picked (its other side
# across the seam shows dashed), stitched, undone; the tab split off; then Grab, Relax and
# Pinch brushed over the island. Run with BIN=target/release/umber.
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
pal "Pick UV edges"
pause 0.5
move 1420 600
for i in 1 2 3 4 5 6 7 8 9 10; do xdotool click 5; sleep 0.05; done
move 1000 520
for i in 1 2 3 4; do xdotool click 4; sleep 0.08; done
move 1000 640
for i in 1 2 3; do xdotool click 4; sleep 0.08; done
move 1200 980
pause 0.5
record uv-stitch
# An outline edge, and (zoomed out) the edge across its seam it would join.
click 937 700
move 1000 640
for i in 1 2 3; do xdotool click 5; sleep 0.08; done
move 1200 980
pause 0.8
shot uvs-edge
pal "Stitch UV edges"
pause 1
move 1200 980
shot uvs-stitched
key ctrl+z
pause 1
move 1000 640
for i in 1 2 3; do xdotool click 4; sleep 0.08; done
move 1200 980
pause 0.8
# The edge where the narrow tab meets the block, then Split: the tab comes away.
click 1034 590
move 1200 980
pause 0.6
shot uvs-row
pal "Split UV edges"
pause 1
move 1200 980
shot uvs-split
key ctrl+z
pause 1
# The brushes.
pal "UV Grab brush"
move 1000 650
pause 0.6
shot uvs-ring
drag 1000 650 1060 620 30
pause 0.6
pal "UV Relax brush"
move 1000 640
xdotool mousedown 1
for i in $(seq 1 50); do xdotool mousemove $((990 + (i % 8) * 6)) $((630 + (i % 5) * 6)); sleep 0.03; done
xdotool mouseup 1
pause 0.6
pal "UV Pinch brush"
move 1000 700
xdotool mousedown 1; sleep 1.2; xdotool mouseup 1
move 1200 980
pause 0.8
shot uvs-brushed
stop_record
