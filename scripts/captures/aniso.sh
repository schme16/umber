# Anisotropy on a metal sphere: the base layer made metal at roughness 0.35, then a paint layer
# with only Anisotropy on, stroked across the top half and up and down the bottom half.
# HALF picks the strokes (see below); MODE=rig switches to the Dramatic rig before the shot. Stills: aniso-$MODE (default: env).
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
drag 1276 636 1590 636 20    # Base material: Metalness to 1
pause 0.3
drag 1438 566 1335 566 20    # Roughness down to about 0.2
pause 0.5
cmd "New paint layer"
cmd "Paint colour"
cmd "Paint roughness"
cmd "Paint anisotropy"
for i in $(seq 1 10); do key bracketright; done
# HALF=none paints no anisotropy; HALF=h and HALF=v stroke the whole sphere one way only.
case "${HALF:-}" in
    none) ;;
    h) for y in 300 380 460 540 620 700 780; do drag 480 $y 1120 $y 40; done ;;
    v) for x in 560 640 720 800 880 960 1040; do drag $x 250 $x 820 40; done ;;
    *)
        for y in 330 400 470; do drag 520 $y 1080 $y 40; done
        for x in 700 800 900; do drag $x 520 $x 780 40; done
        ;;
esac
[ "${MODE:-env}" = rig ] && cmd "Dramatic light"
pause 0.6
move 1590 990
pause 0.4
shot aniso-${MODE:-env}
# EXPORT=1: export (Ctrl+E) into UMBER_EXPORT_DIR, for the Godot checks.
if [ "${EXPORT:-}" = 1 ]; then key ctrl+e; pause 6; fi
