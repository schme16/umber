# Tablet layout on the built-in cube: the tool wheel (Q) at the pointer, the interface at
# Large, and the panels folded away (\).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Cube"
pause 1
click_text "Got it"
move 760 520
pause 0.3
key q
pause 0.4
move 760 430
pause 0.6
shot tablet-wheel
key Escape
pause 0.3
pal "Interface: large"
pause 1
shot tablet-large
key backslash
pause 1
shot tablet-folded
pal "Interface: normal"
key backslash
