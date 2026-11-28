# Marking seams on the built-in sphere in the UV workspace: Mark seams from the palette, a seam
# drawn round the front of the middle, then Auto unwrap along it. Run with
# BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Sphere"
pause 1.5
click_text "Got it"
click_text "UV"
pause 1
click_text "Got it"
pal "Mark seams"
move 590 528; xdotool mousedown 1
for i in $(seq 0 60); do xdotool mousemove $((590 + i * 7)) 528; sleep 0.02; done
xdotool mouseup 1
move 800 400
pause 0.8
shot seams-marked
