# The material graph on the torus knot (target/models/knot-no-uvs.obj): the Materials
# workspace, Build your own, the starting graph (brass with dark noise in its low spots), then
# Fill a new layer with it. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"
pause 3
click_text "Got it"
pal "Materials workspace"
pause 1
move 700 650
pause 0.5
shot graph-library
click_text "Build your own…"
pause 1.5
move 700 980
pause 0.6
shot graph-editor
click_text "Fill a new layer"
pause 2
click_text "Paint"
pause 0.5
click_text "Lit"
pause 0.8
move 1150 850
pause 0.6
shot graph-filled
