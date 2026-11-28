# The starting material graph filled onto the torus knot, its Size turned right up so one
# repeat spans much of the layer, then seen up close, to compare the
# fill drawn on the GPU at 2048 with UMBER_GRAPH_CPU=1's 512. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"
pause 3
click_text "Got it"
pal "Materials workspace"
pause 1
click_text "Build your own…"
pause 1.5
move 700 990
pause 0.5
shot editor
click_text "Fill a new layer"
pause 3
click_text "Paint"
pause 0.5
click_text "Lit"
pause 0.8
drag 1440 539 1520 539 20
pause 3
move 800 500
for i in 1 2 3 4 5 6 7 8 9; do xdotool click 4; sleep 0.05; done
pause 1
move 1150 900
pause 0.6
shot graph-close
