# Trace seams on the built-in cube: a rough line drawn near the top front edge and down the
# corner snaps onto those edges, the cube's creases, when it's let go.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Cube"
pause 1.5
click_text "Got it"
pal "Trace seams"
pause 1
click_text "Got it"
pause 0.5
record seam-trace
pause 0.8
move 490 345
xdotool mousedown 1
for i in $(seq 0 40); do xdotool mousemove $((490 + i * 9)) $((345 + i * 2 + (i % 7) * 3 - 9)); sleep 0.03; done
for i in $(seq 1 30); do xdotool mousemove $((850 + (i % 5) * 4 - 8)) $((425 + i * 14)); sleep 0.03; done
pause 0.4
xdotool mouseup 1
pause 1.5
move 1150 850
pause 0.8
stop_record
shot trace-done
