# The pattern generator on the built-in cube: opened from the palette (bricks to start), then
# Stones picked and a new layer filled with them.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Cube"
pause 1
click_text "Got it"
pal "Pattern generator"
move 1150 850
pause 1
shot gen-panel
click_text "Stones"
pause 1
click_text "Fill a new layer"
pause 2
move 1150 850
pause 0.6
shot gen-filled
