# Export for Godot's drop-in scene: the Cube baked from cube-high.obj with Worn painted metal,
# exported (Ctrl+E) into UMBER_EXPORT_DIR. Stills: drop-exported, drop-panel.
#   UMBER_EXPORT_DIR=$PWD/target/godot-test/drop UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj scripts/capture.sh scripts/captures/godot-drop.sh
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1.2; }
cmd "Bake from a high-poly model"
pause 5
cmd "Smart material: Worn painted metal"
pause 2
key ctrl+e
pause 6
shot drop-exported
cmd "Export workspace"
move 700 900
pause 1
shot drop-panel
