# Starter materials on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap, the
# colour popover's material shelf, a rust layer over everything, then steel inside a selection.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
click_text "Colour" 1 300,700,100000,100000
pause 0.5
pal "Paint with a texture"
pause 1
shot mat-shelf

move 700 600
pause 0.6
shot mat-shelf
click 292 260
pause 0.8
pal "New material layer"
pause 1.5
move 700 650
pause 0.6
shot mat-rust
click 1150 850
key w
pause 0.3
drag 640 300 940 560 30
pause 0.6
rail_colour
pause 0.8
click_text "Material"
pause 0.6
click 122 260
pause 0.8
pal "New material layer"
pause 1.5
key ctrl+d
move 1150 850
pause 0.8
shot mat-steel
