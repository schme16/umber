# Seams from hard edges on four bolts and a plate (target/models/bolts.obj): Mark seams, From
# hard edges, then Auto-unwrap along them. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
key Escape
click_text "UV"
pause 1.5
pal "Mark seams"
move 1200 980
pause 0.5
shot hard-before
pal "Seams from hard edges"
pause 0.8
move 1200 980
shot hard-marked
pal "Unwrap"
pause 4
key shift+Tab
pause 1
move 1200 980
shot hard-unwrapped
