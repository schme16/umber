# Adding a folder of decals (UMBER_DECALS_DIR) to Your decals from the palette, with its
# progress, then the picker showing the pack. Set UMBER_DECAL_LIBRARY to an empty folder so
# the real library is left alone.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
key d
pause 0.3
pal "Add decals"
pause 1.5
shot pack-adding
pause 8
shot pack-added
click 180 94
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
place() { click 180 94; pause 1.5; move 250 300; pause 1; click "$1" "$2"; pause 0.8; click 444 157; pause 0.5; click "$3" "$4"; pause 0.8; key Return; pause 0.8; }
place 368 370 620 560
place 428 430 990 450
place 188 370 820 330
move 1100 850
pause 0.6
shot pack-placed
