# Painting a region on the model and making it an island, on the torus knot
# (target/models/knot-no-uvs.obj): Auto-unwrap, some paint, the split view, Faces, a drag
# over the model paints faces in (stopping at creases), then Make island lays them out as one
# piece. Run with BIN=target/release/umber.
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
pal "Pick UV faces"
pause 0.5
move 1420 600
for i in 1 2 3 4 5 6 7 8 9 10; do xdotool click 5; sleep 0.05; done
move 1200 980
pause 0.5
record uv-region
shot uvg-start
drag 360 470 470 540 40
move 1200 980
pause 0.8
shot uvg-painted
pal "Make UV island"
pause 1.5
move 1200 980
shot uvg-island
pal "Pack islands into empty space"
pause 4
move 1200 980
shot uvg-packed
stop_record
