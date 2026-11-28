# See-through paint on a sphere under an environment (UMBER_ENV_FILE): the plain sphere first,
# then Transmission on, a starting point (STARTING_POINT 0 to 5: Clear glass, Water, Frosted
# plastic, Green bottle, Tea, Milk; default 0) and a fill over all of it. Leave the
# environment out and the rig lights it, with nothing but the grey view behind.
# Stills: transmission-sphere-1 (before), transmission-sphere-2 (after).
#   UMBER_ENV_FILE=$PWD/assets/environments/forest.hdr STARTING_POINT=0 BIN=target/release/umber scripts/capture.sh scripts/captures/transmission-sphere.sh
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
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
click 763 134        # the Effects chip
pause 0.6
case "${STARTING_POINT:-0}" in
    0) click 735 453 ;;
    1) click 799 453 ;;
    2) click 880 453 ;;
    3) click 968 453 ;;
    4) click 1030 453 ;;
    5) click 1066 453 ;;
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
