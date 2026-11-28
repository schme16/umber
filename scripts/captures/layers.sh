# Hand-painting layer basics: alpha lock, merge down, and dragging layers into a new order.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/layers.sh
# Stills: layers-lock-off, layers-lock-on, layers-merged. Videos: layers-drag.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.6; }
drag 650 450 900 520 25      # a stroke on Paint layer 1
pause 0.4
cmd "New paint layer"
drag 650 600 900 650 25      # and one on Paint layer 2
pause 0.4
cmd "New paint layer"
click 1400 266       # Paint layer 1's row
pause 0.4
# A wide stroke in the other colour, across the first stroke and past it, with no lock...
for i in 1 2 3 4 5 6; do key bracketright; done
key x
drag 600 470 960 500 30
pause 0.5
move 700 850
pause 0.4
shot layers-lock-off
key ctrl+z
pause 0.6
# ...and the same with Alpha lock on: the colour stays inside the stroke.
click 1316 435       # Alpha lock
pause 0.3
drag 600 470 960 500 30
pause 0.5
move 700 850
pause 0.4
shot layers-lock-on
# Merge Paint layer 2 into the one under it.
click 1400 210
pause 0.4
click 1420 435       # Merge down
pause 0.6
move 700 850
pause 0.4
shot layers-merged
# Drag the empty top layer down under the merged one.
record layers-drag
pause 0.5
move 1400 154
xdotool mousedown 1
for i in $(seq 1 30); do xdotool mousemove 1400 $(( 154 + 70 * i / 30 )); sleep 0.04; done
pause 0.6
xdotool mouseup 1
pause 0.8
stop_record
move 700 850
pause 0.4
shot layers-dragged
