# Images as layers on the torus knot (target/models/knot-no-uvs.obj), with UMBER_IMPORT_FILES
# set: Auto-unwrap, Add images as layers, then the layer's colour adjusted.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
click_text "Colour" 1 300,700,100000,100000
pause 0.5
pal "Add images as layers"
pause 2
move 700 650
pause 0.6
shot import-layer
click 1326 428
pause 0.8
move 700 650
pause 0.5
shot import-adjust-open
drag 1424 498 1505 498 20
pause 0.4
drag 1424 568 1470 568 15
pause 1
move 700 650
pause 0.5
shot import-adjusted
