# Your own materials on the torus knot (target/models/knot-no-uvs.obj): save the starting graph
# to the library by name from the palette, then the Materials shelf shows it under Yours, with
# its right-click menu. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
click_text "Auto-unwrap"
pause 3
click_text "Got it"
pal "Save material to library"
pause 1
xdotool type --delay 40 "Worn brass"
pause 0.5
move 700 980
pause 0.6
shot my-materials-naming
key Return
pause 1
move 700 980
pause 0.6
shot my-materials-saved
click_text "Close, back to painting"
pause 1
move 1000 900
pause 0.6
shot my-materials-shelf
move 158 480
pause 0.3
xdotool click 3
pause 0.8
shot my-materials-menu
