# Relax, Unfold, pins and Straighten strip on the torus knot (target/models/knot-no-uvs.obj):
# Auto-unwrap, some paint, the split view, then a point dragged far out of the small island,
# the island relaxed and unfolded, two points pinned and unfolded again round them, and the
# long curved band beside it straightened. Run with BIN=target/release/umber.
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
move 1420 600
for i in 1 2 3 4 5 6 7 8 9 10; do xdotool click 5; sleep 0.05; done
move 1000 520
for i in 1 2 3 4; do xdotool click 4; sleep 0.08; done
move 1000 640
for i in 1 2 3; do xdotool click 4; sleep 0.08; done
move 1200 980
pause 0.5
record uv-relax
# A point dragged far out, so the island is badly stretched.
drag 1040 513 1120 460 25
pal "Pick UV islands"
click 1000 700
move 1200 980
pause 0.8
shot uvr-stretched
pal "Relax UVs"
pause 1
move 1200 980
shot uvr-relaxed
pal "Unfold UVs"
pause 1
shot uvr-unfolded
# Two corner points pinned, then unfolded round them.
pal "Pick UV points"
click 948 620
key --delay 0 shift+Return
xdotool keydown shift; click 1062 772; xdotool keyup shift
pal "Pin UV points"
click 900 480
move 1200 980
pause 0.8
shot uvr-pinned
# One pin dragged out a little, then Unfold fits the island between the two.
drag 1062 772 1100 800 25
pal "Pick UV islands"
click 1000 700
pal "Unfold UVs"
pause 1
move 1200 980
pause 0.5
shot uvr-unfolded-pins
# The long curved band beside it, laid out straight.
click 1180 600
move 1200 980
pause 0.6
shot uvr-band
pal "Straighten UV strip"
pause 1
move 1000 640
for i in 1 2 3 4; do xdotool click 5; sleep 0.08; done
move 1200 980
pause 0.8
shot uvr-band-straight
stop_record
