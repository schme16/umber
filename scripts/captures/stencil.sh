# The View projection's stencil: the picture over the view, placed with N and a drag, then painted.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/stencil.sh
# Stills: stencil-0-popover, stencil-1-over, stencil-2-moved, stencil-3-painted. Video: stencil-move.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Paint with a texture"
click 282 456        # Lay it on: View
pause 0.5
shot stencil-0-popover
click 306 28         # close
pause 0.5
move 700 850
pause 0.5
shot stencil-1-over
# Hold N and drag to move it; Shift scales; Ctrl turns.
record stencil-move
xdotool windowfocus --sync "$WIN" 2>/dev/null || true
xdotool keydown n
pause 0.5
move 800 520
xdotool mousedown 1
for i in $(seq 1 30); do xdotool mousemove $(( 800 + 6 * i )) $(( 520 - 4 * i )); sleep 0.03; done
xdotool mouseup 1
pause 0.4
xdotool keydown shift
move 980 400
xdotool mousedown 1
for i in $(seq 1 25); do xdotool mousemove $(( 980 + 4 * i )) $(( 400 - 2 * i )); sleep 0.03; done
xdotool mouseup 1
xdotool keyup shift
pause 0.4
xdotool keydown ctrl
move 980 300
xdotool mousedown 1
for i in $(seq 1 25); do xdotool mousemove $(( 980 - 5 * i )) $(( 300 + 3 * i )); sleep 0.03; done
xdotool mouseup 1
xdotool keyup ctrl
pause 0.4
xdotool keyup n
pause 0.6
stop_record
move 700 850
pause 0.4
shot stencil-2-moved
# Paint across it.
drag 640 420 940 600 40
pause 0.5
move 700 850
pause 0.4
shot stencil-3-painted
