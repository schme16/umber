# Export texture maps with the model as .glb and .fbx, from the palette, with UMBER_MAPS_DIR
# set so no folder dialog opens. Shots: the panel's model chips, then after writing.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
pause 0.4
click 898 26
pause 1
click 847 166
pause 0.5
move 1420 900
for i in 1 2 3 4 5; do xdotool click 5; sleep 0.1; done
pause 0.6
shot fbx-panel
pal "Export texture maps"
pause 5
move 700 600
pause 0.5
shot fbx-written
