# Mirrors on the built-in cube's top: X and Z together paint four ways; then the centre
# picked off the middle, and another stroke mirrored round that.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
stroke() { move $1 $2; xdotool mousedown 1; for i in $(seq 0 20); do xdotool mousemove $(($1 + i * $3 / 20)) $(($2 + i * $4 / 20)); sleep 0.02; done; xdotool mouseup 1; pause 0.5; }
click_text "Cube"
pause 1
click_text "Got it"
click_text "Lit"
pause 0.5
for i in 1 2 3; do key bracketright; done
pal "Mirror across X"
pal "Mirror across Z"
stroke 560 315 70 10
move 1150 850
pause 0.6
shot mirror-four
key ctrl+z
pause 0.5
pal "Pick the mirror centre"
click 700 290
pause 0.5
stroke 610 300 40 -8
move 1150 850
pause 0.6
shot mirror-picked
