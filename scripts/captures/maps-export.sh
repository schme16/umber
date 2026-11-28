# Texture maps on their own: a stroke on the cube, the Export workspace, and Export maps with
# UMBER_MAPS_DIR set so no folder dialog opens. Shots: the panel, then after writing.
click_text "Cube"
pause 1
click_text "Got it"
click 580 304
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
pause 0.4
click_text "Export"
pause 1
shot maps-panel
key ctrl+k; pause 0.4; xdotool type --delay 30 "Export texture maps"; pause 0.8; key Return
pause 3
shot maps-written
