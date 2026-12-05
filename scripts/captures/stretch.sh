# The Stretch view on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap first (little
# stretch, mostly blue), then a planar projection (stretched red down the sides).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 1
click 537 297
pause 4
click 838 277
pal "Stretch view"
pause 1.5
shot stretch-auto
pal "Planar"
pause 4
click 697 26
pause 1
pal "Stretch view"
pause 1.5
shot stretch-planar
