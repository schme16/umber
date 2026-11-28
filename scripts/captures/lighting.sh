# Lighting on the built-in cube, painted with a metal stripe: each light rig, then an HDRI
# (UMBER_ENV_FILE) lighting it with the image behind, the lighting popover, and six seconds
# of turntable (turntable.mp4).
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 0.8; }
click_text "Cube"
pause 1
click_text "Got it"
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
pause 0.4
pal "Studio light"
shot light-studio
pal "Outdoor light"
shot light-outdoor
pal "Dramatic light"
shot light-dramatic
pal "Soft light"
shot light-soft
pal "Load HDRI"
pause 1.5
shot light-hdri
pal "Lighting"
pause 0.6
shot light-popover
key Escape
click 1150 300
pause 0.4
record turntable
key t
pause 6
key t
pause 0.5
stop_record
