# Painting alpha: Alpha on (at 0, cut away), a stroke across the sphere cuts a hole through it.
# Stills: alpha-1-popover, alpha-2-cut.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "Paint alpha"
rail_colour         # the colour circle: Brush paints
pause 0.6
move 900 700
pause 0.3
shot alpha-1-popover
click 1150 860       # empty background: closes the popover
pause 0.5
for i in 1 2 3 4 5 6; do key bracketright; done
drag 620 470 960 560 40
pause 0.6
move 1590 990
pause 0.4
shot alpha-2-cut
