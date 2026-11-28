# Arranging UV islands on the torus knot (target/models/knot-no-uvs.obj): Auto-unwrap, a stroke
# of paint, then Arrange UV islands from the palette (it lays the texture flat). Run with
# BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
for i in 1 2 3 4 5; do key bracketright; done
drag 560 420 900 600 40
pause 0.5
pal "Arrange UV islands"
pause 1.5
click_text "Got it"
pause 0.5
move 1150 850
pause 0.6
shot arrange-start
record arrange
pause 0.6
click 930 240
pause 0.8
move 1150 850
pause 0.6
shot arrange-picked
pal "Straighten islands"
pause 2
move 1150 850
pause 0.6
shot arrange-straight
drag 930 240 700 470 40
pause 2
move 1150 850
pause 0.6
shot arrange-moved
pal "Pin islands"
pause 1
pal "Repack"
pause 6
move 1150 850
pause 1
stop_record
shot arrange-repacked
