# A layer filled from the pattern generator stays editable: fill bricks onto the cube, then
# Edit pattern from the layer panel and change it to herringbone on the layer itself.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Cube"
pause 1
click_text "Got it"
pal "Pattern generator"
pause 1
click_text "Fill a new layer"
pause 2
move 1150 850
pause 0.6
shot live-filled
record live-edit
pause 0.6
click_text "100%" 2
pause 1
move 200 368
pause 0.4
click_text "Herringbone"
pause 1.5
drag 232 684 300 684 30
pause 1.2
click_text "Shuffle"
pause 1.5
move 1150 850
pause 0.8
stop_record
shot live-edited
