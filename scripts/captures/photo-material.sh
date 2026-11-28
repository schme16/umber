# Material from a photo on the practice crate (assets/practice/crate.glb): the command from the
# palette, the photo's panel with each map in turn, then Add and fill a layer. UMBER_PHOTO_FILE
# is the photo. Run with BIN=target/release/umber, so the preview keeps up.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 1; }
pause 1
click_text "Got it"
pal "Material from a photo"
move 1400 900
pause 1.5
shot photo-panel
click_text "Colour" 1 100,330,520,410
move 1400 900
pause 0.6
shot photo-colour
click_text "Height" 1 100,330,520,410
move 1400 900
pause 0.6
shot photo-height
click_text "Normal" 1 100,330,520,410
move 1400 900
pause 0.6
shot photo-normal
click_text "Rough" 1 100,330,520,410
move 1400 900
pause 0.6
shot photo-rough
click_text "Lit" 1 100,330,520,410
click_text "AO" 1 100,330,520,410
pause 0.6
shot photo-single
click_text "AO" 1 100,330,520,410
click_text "Add and fill a layer"
pause 4
move 1400 900
pause 1
shot photo-crate
pal "Materials workspace"
pause 1.5
move 1000 880
pause 1
shot photo-shelf
move 500 600
xdotool click --repeat 25 --delay 40 5
pause 1
shot photo-yours
