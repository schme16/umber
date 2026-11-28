# Material Maker's online library in the Materials workspace: the list and thumbnails come
# from materialmaker.org (cached), a CC0 filter, one picked, then added (Material Maker draws
# it: set UMBER_MATERIAL_MAKER, and UMBER_MATERIAL_MAKER_ARGS="--gpu-index 1" under Xvfb).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Cube"
pause 1
click_text "Got it"
pal "Material Maker library"
pause 6
move 1000 900
pause 1
shot mml-list
click_text "CC0"
pause 4
move 1000 900
pause 1
shot mml-cc0
click_text "RGB Wheel"
pause 0.8
move 1000 900
pause 0.6
shot mml-picked
click_text "Add to my materials"
pause 8
move 1000 900
pause 0.5
shot mml-added
click_text "Your shelf"
pause 1
move 192 155
pause 0.6
click_text "Materials people have shared"
pause 0.4
xdotool type --delay 50 "layered"
pause 1.5
move 1000 900
pause 0.6
shot mml-shelf
