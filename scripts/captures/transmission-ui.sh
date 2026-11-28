# Transmission in the brush bar: the Effects chip with Transmission ticked, its starting points
# and the material's bend and depth. Still: transmission-ui.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "Paint transmission"
click 763 134        # the Effects chip
pause 0.6
move 1000 700
pause 0.3
shot transmission-ui
