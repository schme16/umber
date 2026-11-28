# Seams by loop on the built-in sphere: Mark seams by loop from the palette, then a tap on an
# edge marks the ring it's part of.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Sphere"
pause 1.5
click_text "Got it"
pal "Mark seams by loop"
pause 1
move 1150 850
pause 0.5
shot loop-before
click_text "Got it"
pause 0.5
click 700 505
pause 0.8
click 832 680
pause 0.8
move 1150 850
pause 0.6
shot loop-marked
