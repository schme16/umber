# Mesh maps on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap, Bake from the
# palette, the UV panel's thumbnails, then fill layers masked to the crevices and the edges.
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
click_text "Colour" 1 300,700,100000,100000
pause 0.8
shot bake-before
pal "Bake mesh maps"
pause 3
shot bake-baked
click_text "UV"
pause 1.5
move 1430 700
for i in 1 2 3 4 5 6 7 8; do xdotool click 5; sleep 0.05; done
pause 0.6
shot bake-panel
click_text "Paint"
pause 0.8
pal "New fill layer"
pause 0.5
shot bake-fill
click_text "From…"
pause 0.6
shot bake-menu
click_text "Crevices"
pause 1.5
shot bake-crevices
pal "New fill layer"
pause 0.5
click_text "From…"
pause 0.6
click_text "Edges"
pause 1.5
shot bake-edges
