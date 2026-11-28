# Moving islands to a new UDIM tile, on the Industrial barrel practice model: a stroke on the
# lid and one on the body, then both lid islands picked and moved to a new tile (barrel_03
# 1002), shown in the texture view; then the Arrange islands buttons. Run with
# BIN=target/release/umber.
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 1; }
shiftclick() { move "$1" "$2"; xdotool keydown shift; xdotool mousedown 1; sleep 0.05; xdotool mouseup 1; xdotool keyup shift; sleep 0.4; }
click_text "Industrial barrel"
pause 2
click_text "Leave the steps"        # the practice card
pause 1
click_text "Got it"
click_text "Parts"
pause 1
drag 290 262 520 248 30
drag 300 560 520 600 30
move 1200 980
pause 1
click 1219 638
shot tiles-before
cmd "arrange uv islands"
pause 1
click_text "Got it"
click 1156 380
shiftclick 1156 524
pause 0.5
move 1420 700
for i in $(seq 1 15); do xdotool click 5; sleep 0.05; done
pause 0.8
shot tiles-panel
cmd "move islands to a new udim"
pause 4
click_text "Paint"
pause 1.5
click_text "Switch material"
pause 0.8
click_text "Paint layer 1"
pause 1.5
move 1200 980
shot tiles-moved
click_text "UV"
pause 1
move 1420 400
for i in $(seq 1 30); do xdotool click 4; sleep 0.03; done
pause 0.5
click_text "barrel_03 1002"
pause 1.5
move 1200 980
shot tiles-moved-uv
