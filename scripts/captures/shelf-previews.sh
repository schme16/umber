# The Materials shelf with each material rendered on a sphere under the Studio HDRI.
# Stills: previews-1-shelf, previews-2-scrolled.
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
key ctrl+k; pause 0.4; xdotool type --delay 20 "Materials workspace"; pause 0.6; key Return
pause 12
move 1500 950
pause 0.5
shot previews-1-shelf
move 400 600
for i in $(seq 1 8); do xdotool click 5; sleep 0.05; done
pause 4
move 1500 950
pause 0.5
shot previews-2-scrolled
