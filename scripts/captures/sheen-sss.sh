# Sheen and subsurface. MODE=sheen: a dark fill, sheen over the top half. MODE=sss: a skin-tone
# fill, subsurface over the right half under the Dramatic rig. Stills: effects-menu, $MODE.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
if [ "$MODE" = sss ]; then
    rail_colour
    pause 0.6
    move 150 472
    xdotool click --repeat 2 1
    pause 0.3
    key ctrl+a
    xdotool type --delay 40 "#D99A80"
    key Return
    pause 0.4
    click 1150 860
    pause 0.5
fi
cmd "New fill layer"
cmd "Paint colour"
cmd "Paint roughness"
if [ "$MODE" = sss ]; then cmd "Paint subsurface"; else cmd "Paint sheen"; fi
for i in $(seq 1 12); do key bracketright; done
if [ "$MODE" = sss ]; then
    for x in 820 880 940 1000 1060; do drag $x 300 $x 760 40; done
    cmd "Dramatic light"
else
    drag 520 360 1080 380 40
    drag 520 450 1080 450 40
fi
pause 0.6
move 1590 990
pause 0.4
shot $MODE
click 760 134        # the Effects chip
pause 0.5
shot effects-menu
