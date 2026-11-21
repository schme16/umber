# A Material Maker .ptex opened with Umber: it asks, Material Maker draws the maps (set
# UMBER_MATERIAL_MAKER, and UMBER_MATERIAL_MAKER_ARGS="--gpu-index 1" under Xvfb), and it goes
# on the Materials shelf under Yours; then a new layer on the cube is filled with it.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 2.5
shot mm-offer
click 911 553
pause 1
shot mm-drawing
pause 5
click 842 641
pause 1.5
click 838 277
pal "Materials workspace"
pause 1.5
move 1000 880
pause 1
shot mm-shelf
click 190 155
xdotool type --delay 40 "rusted"
pause 1
move 1000 880
pause 0.8
shot mm-found
click 158 300
pause 0.5
click 284 405
pause 2
click 696 26
pause 1
move 1150 850
pause 0.8
shot mm-filled
