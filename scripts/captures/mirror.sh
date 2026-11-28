# Symmetry on the built-in cube: Mirror across X from the palette, a curl painted on one side,
# then the cube turned round to show the mirrored copy on the other.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Cube"
pause 1
click_text "Got it"
pal "Mirror across X"
for i in 1 2 3; do key bracketright; done
move 450 420; xdotool mousedown 1
for i in $(seq 0 40); do xdotool mousemove $((450 + i * 4)) $((420 + (i * i) / 6)); sleep 0.02; done
xdotool mouseup 1
pause 0.8
move 1150 850
pause 0.4
shot mirror-painted
move 700 500; xdotool mousedown 3
for i in $(seq 1 60); do xdotool mousemove $((700 + i * 6)) 500; sleep 0.02; done
xdotool mouseup 3
pause 1
shot mirror-turned
