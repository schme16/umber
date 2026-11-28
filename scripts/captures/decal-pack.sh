# Adding a folder of decals (UMBER_DECALS_DIR) to Your decals from the palette, with its
# progress, then the picker showing the pack. Set UMBER_DECAL_LIBRARY to an empty folder so
# the real library is left alone.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Cube"
pause 1
click_text "Got it"
key d
pause 0.3
pal "Add decals"
pause 1.5
shot pack-adding
pause 8
shot pack-added
click_text "Decal" 1 90,0,1250,170
pause 2
move 250 300
pause 1.5
shot pack-picker
for i in 1 2 3; do xdotool click 5; sleep 0.1; done
pause 1.5
shot pack-picker-scrolled
key Escape
pause 0.5
drag 297 94 335 94 10
pause 0.3
place() { click_text "Decal" 1 90,0,1250,170; pause 1.5; move 250 300; pause 1; click_text "$1"; pause 0.8; click 1150 850; pause 0.5; click "$2" "$3"; pause 0.8; key Return; pause 0.8; }
place "Red dot" 620 560
place "Blue square" 990 450
place "Yellow triangle" 820 330
move 1100 850
pause 0.6
shot pack-placed
