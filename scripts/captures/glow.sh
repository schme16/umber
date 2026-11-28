# Painting glow: an orange stroke with Glow on and one without, on the sphere, under the
# Studio HDRI and then the Night one (UMBER_ENV_FILE=.../night.hdr).
# Stills: glow-1-popover, glow-2-studio, glow-3-night.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
rail_colour         # the colour circle
pause 0.6
move 150 472
xdotool click --repeat 2 1   # its hex field, all selected
pause 0.3
key ctrl+a
xdotool type --delay 40 "#FF8A20"
key Return
pause 0.4
cmd "Paint glow"
move 900 700
pause 0.4
shot glow-1-popover
click 1150 860       # empty background: closes the popover
pause 0.5
drag 640 430 930 500 30
pause 0.4
cmd "Paint glow"
drag 640 600 930 640 30
pause 0.6
move 1590 990
pause 0.4
shot glow-2-studio
cmd "Load HDRI environment"
pause 3
move 1590 990
pause 0.4
shot glow-3-night
