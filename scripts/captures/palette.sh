# Your colours: the strip under the brush bar. Keep the front colour with +, swap, keep the other, pick one back,
# then right-click to drop it. Shots in target/captures: palette-0 (empty), -1 (one kept), -2 (two kept),
# -3 (picked one back), -4 (dropped).
click_text "Cube"
pause 1.5
click 580 305
shot palette-0
click_text "Keep this colour in your colours"
pause 0.4
shot palette-1
key x
pause 0.3
click_text "Keep this colour in your colours"
pause 0.4
shot palette-2
click 135 186
pause 0.4
move 800 600
shot palette-3
move 135 186
xdotool click 3
pause 0.5
move 800 600
shot palette-4
