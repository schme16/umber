# Materials at sizes of their own, on the two-material model: the crate set to 512 from the
# palette, then the same thin stroke on each cube, seen up close. Shots: the strokes (soft and
# blocky at 512 on the left, crisp at 2K on the right), and the UV workspace's Texture size
# with a row per material.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 2
click_text "Got it"
pause 0.5
pal "This material's size: 512"
pause 2
for i in 1 2 3 4 5 6 7 8; do key bracketleft; done
move 800 520
for i in 1 2 3 4 5; do xdotool click 4; sleep 0.05; done
pause 1
drag 250 560 600 520 60
pause 0.5
drag 900 600 1180 640 60
pause 0.5
drag 250 680 600 640 60
pause 0.5
drag 900 720 1180 760 60
pause 1
move 1150 900
pause 0.5
shot strokes
click_text "UV"
pause 1
move 1430 700
for i in 1 2 3 4 5 6 7 8 9 10 11 12; do xdotool click 5; sleep 0.05; done
pause 0.8
shot panel
