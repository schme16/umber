# Material Maker's online library in the Materials workspace: the list and thumbnails come
# from materialmaker.org (cached), a CC0 filter, one picked, then added (Material Maker draws
# it: set UMBER_MATERIAL_MAKER, and UMBER_MATERIAL_MAKER_ARGS="--gpu-index 1" under Xvfb).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
pal "Material Maker library"
pause 6
move 1000 900
pause 1
shot mml-list
click 450 182
pause 4
move 1000 900
pause 1
shot mml-cc0
click 808 280
pause 0.8
move 1000 900
pause 0.6
shot mml-picked
click 760 885
pause 8
move 1000 900
pause 0.5
shot mml-added
click 820 100
pause 1
move 192 155
pause 0.6
click 192 155
pause 0.4
xdotool type --delay 50 "layered"
pause 1.5
move 1000 900
pause 0.6
shot mml-shelf
