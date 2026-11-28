# Transmission in the brush bar: the Effects chip with Transmission ticked, its starting points
# and the material's bend and depth. Still: transmission-ui.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "Paint transmission"
click_text "Effects: Transmission"        # the Effects chip
pause 0.6
move 1000 700
pause 0.3
shot transmission-ui
