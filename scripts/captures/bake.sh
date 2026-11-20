# Mesh maps on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap, Bake from the
# palette, the UV panel's thumbnails, then fill layers masked to the crevices and the edges.
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 1; }
pause 1
click 537 297
pause 4
click 838 277
click 594 959
pause 0.8
shot bake-before
pal "Bake mesh maps"
pause 3
shot bake-baked
click 751 26
pause 1.5
move 1430 700
for i in 1 2 3 4 5 6 7 8; do xdotool click 5; sleep 0.05; done
pause 0.6
shot bake-panel
click 697 26
pause 0.8
pal "New fill layer"
pause 0.5
shot bake-fill
click 1438 428
pause 0.6
shot bake-menu
click 1290 501
pause 1.5
shot bake-crevices
pal "New fill layer"
pause 0.5
click 1438 484
pause 0.6
click 1290 522
pause 1.5
shot bake-edges
