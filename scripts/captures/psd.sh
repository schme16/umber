# Photoshop layers: paint on the cube, add a folder and a fill layer, write the layers as a PSD
# (UMBER_PSD_EXPORT names the file, so no dialog opens), then bring that file back in as layers
# (UMBER_PSD_IMPORT). Shots: the layers panel before, after writing, and after adding them back.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 1; }
click_text "Cube"
pause 1
click_text "Got it"
click 580 304
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
pause 0.4
pal "New folder"
pal "New fill layer"
shot psd-before
pal "Export layers as PSD: Colour"
pause 3
shot psd-written
pal "Import layers from PSD: Colour"
pause ${PSD_WAIT:-3}
shot psd-imported
