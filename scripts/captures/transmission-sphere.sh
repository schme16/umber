# See-through paint on a sphere under an environment (UMBER_ENV_FILE): the plain sphere first,
# then Transmission on, a starting point (STARTING_POINT 0 to 5: Clear glass, Water, Frosted
# plastic, Green bottle, Tea, Milk; default 0) and a fill over all of it. Leave the
# environment out and the rig lights it, with nothing but the grey view behind.
# Stills: transmission-sphere-1 (before), transmission-sphere-2 (after).
#   UMBER_ENV_FILE=$PWD/assets/environments/forest.hdr STARTING_POINT=0 BIN=target/release/umber scripts/capture.sh scripts/captures/transmission-sphere.sh
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
if [ -n "${UMBER_ENV_FILE:-}" ]; then
    cmd "Load HDRI environment"
    pause 3
fi
move 1590 990
pause 0.6
shot transmission-sphere-1
cmd "Paint transmission"
click_text "Effects: Transmission"        # the Effects chip
pause 0.6
case "${STARTING_POINT:-0}" in
    0) click_text "Clear glass" ;;
    1) click_text "Water" ;;
    2) click_text "Frosted plastic" ;;
    3) click_text "Green bottle" ;;
    4) click_text "Tea" ;;
    5) click_text "Milk" ;;
esac
pause 0.4
click 1150 860       # empty background: closes the popover
pause 0.5
rail_tool Fill         # the fill tool: all of the layer at once, the far side too
click 800 525
pause 0.8
move 1590 990
pause 0.6
shot transmission-sphere-2
