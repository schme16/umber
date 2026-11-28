# The Materials workspace on the torus knot (target/models/knot-no-uvs.obj): the library, then
# Leather picked and a new layer filled with it. Run with BIN=target/release/umber: the debug
# build is too slow on the knot for the shots to keep up.
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
key ctrl+k
pause 0.4
xdotool type --delay 30 "Materials"
pause 0.8
key Return
pause 0.8
move 700 650
pause 0.8
shot mw-library
click_text "Wood" 2
pause 0.6
click 284 422
pause 1.5
click_text "Lit"
pause 0.6
move 1150 850
pause 0.8
shot mw-filled
