# Lettering kept on its own layer: placed, set down, then edited (moved, retyped, a new font),
# until it's flattened.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/smart-text.sh
# Stills: smart-1-placed, smart-2-layer, smart-3-editing, smart-4-retyped, smart-5-reset,
# smart-6-flattened. Video: smart-edit.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Decal picture"
pause 2
click_text "A-113, DANGER"        # the text field
xdotool type --delay 30 "A-113"
click_text "Use"        # Use
pause 0.8
click 700 650        # closes the panel
pause 0.4
for i in 1 2 3; do xdotool click 4; sleep 0.05; done
pause 0.4
click 800 520        # on the model: place it
pause 1
shot smart-1-placed
key Return           # set it down
pause 0.8
move 700 850
pause 0.5
shot smart-2-layer
record smart-edit
click_text "Edit text"       # Edit decal
pause 1
shot smart-3-editing
# Slide it aside, then retype it in another font.
drag 800 520 720 470 25
pause 0.6
cmd "Decal picture"
pause 2
click_text "A-113, DANGER"
xdotool key ctrl+a
xdotool type --delay 30 "B-207 Hot"
pause 0.3
click_text "Use"        # Use
pause 0.8
shot smart-4-retyped
click 700 700        # on the model: closes the panel
pause 0.4
move 760 480
pause 0.3
key Return           # set it down
pause 0.8
stop_record
move 700 850
pause 0.4
shot smart-5-reset
click_text "Flatten text"       # Flatten
pause 0.8
shot smart-6-flattened
