# The Materials shelf with a search, a tag filter, a favourite and the tags editor. Give it a
# settings folder (UMBER_CONFIG_DIR) with a couple of saved materials in materials/.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
pal "Materials workspace"
pause 1.5
move 1000 800
pause 0.5
shot shelf-all
move 158 300
xdotool click 3
pause 0.6
shot shelf-menu
click 220 315
pause 0.8
click 200 152
pause 0.3
xdotool type --delay 40 "rus"
pause 1
move 1000 800
pause 0.5
shot shelf-search
key ctrl+a BackSpace
pause 0.3
move 1000 800
pause 0.6
shot shelf-fav
click 133 192
pause 0.8
move 1000 800
pause 0.5
shot shelf-worn
move 378 300
xdotool click 3
pause 0.6
shot shelf-mine-menu
click 422 441
pause 0.8
key End
xdotool type --delay 40 ", props"
pause 0.6
shot shelf-tags
