# Bake the Cube from cube-high.obj, then write texture maps (UMBER_MAPS_DIR), to check the
# height map carries the high-poly relief. Still: hpmaps-panel.
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "Bake from a high-poly model"
pause 5
cmd "Export texture maps"
pause 5
shot hpmaps-panel
