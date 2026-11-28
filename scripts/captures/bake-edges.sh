# The edges mask on a box (target/models/crate-loose-uvs.obj): bake, a fill layer, and its
# mask made From… Edges, so it shows only along the box's outer edges.
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 1; }
pause 1.5
click_text "Got it"
pal "Bake mesh maps"
pause 2
pal "New fill layer"
pause 0.5
click_text "From…"
pause 0.6
click_text "Edges"
pause 1.5
shot bake-box-edges
