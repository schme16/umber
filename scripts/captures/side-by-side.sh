# The model and its layout side by side (Shift+Tab) on the torus knot
# (target/models/knot-no-uvs.obj): Auto-unwrap, some paint, the UV workspace, then the
# split: hover the model and the island lights up in the layout; pick islands in the layout
# and they light up on the model. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
for i in 1 2 3 4 5; do key bracketright; done
drag 560 420 900 600 40
drag 600 300 1000 420 40
click_text "UV"
pause 1.5
key shift+Tab
pause 1
move 1500 950
pause 0.6
shot split-start
record split
move 380 480
pause 0.8
shot split-hover-model
move 430 560
pause 0.8
pal "Arrange UV islands"
pause 0.6
move 1000 500
pause 0.8
shot split-hover-layout
click 1000 500
pause 0.6
move 1150 520
pause 0.6
key --delay 0 shift+Return
pause 0.2
shot split-picked
move 790 950
pause 0.5
drag 800 600 1000 600 30
pause 0.8
shot split-moved-line
stop_record
