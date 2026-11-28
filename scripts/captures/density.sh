# Texel density on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap, the UV
# workspace side by side, the Density view, then one island picked and scaled up so it shows
# red, and Match density bringing it back. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "UV"
pause 1
click_text "Got it"
key shift+Tab
pause 0.5
pal "Texel density view"
pause 1
move 1500 950
pause 0.5
shot density-view
pal "Arrange UV islands"
click 1000 500
pause 0.5
move 1150 850
pause 0.5
shot density-picked
move 1420 600
for i in 1 2 3 4 5 6 7 8; do xdotool click 5; sleep 0.05; done
pause 0.6
shot density-panel
click_text "Faces"
pause 1.5
move 1150 850
pause 0.5
shot density-set
click 1384 624
pause 1.5
move 1150 850
pause 0.5
shot density-matched
