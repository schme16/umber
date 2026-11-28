# Brush presets: keep a brush, bring in Photoshop brushes, pick one and paint with it.
#   UMBER_BRUSH_IMPORT=some.abr BIN=target/release/umber scripts/capture.sh scripts/captures/presets.sh
# Stills: presets-empty, presets-imported, presets-painted.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Brush presets"
shot presets-empty
cmd "Import Photoshop brushes"
move 700 850
pause 0.5
shot presets-imported
click_text "Import Photoshop brushes…" 2        # Untitled-Floated Layer 46: a rough blob
pause 0.5
drag 650 450 900 520 40
pause 0.4
pause 0.3
move 700 850
pause 0.4
shot presets-painted
