# Texture size on the built-in cube: a stroke at 2K, the UV workspace's Texture size set to 4K
# (the stroke resampled), then a finer stroke on top. Shots: the setting, and the cube after.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Cube"
pause 1
click_text "Got it"
drag 400 520 900 470 60
pause 0.5
pal "Texture size: 4K"
pause 2
click_text "Paint"
pause 0.5
for i in 1 2 3 4 5 6; do key bracketleft; done
drag 400 640 900 600 60
pause 1
move 1150 850
pause 0.5
shot size-4k
click_text "UV"
pause 1
move 1430 700
for i in 1 2 3 4 5 6 7 8 9 10 11 12; do xdotool click 5; sleep 0.05; done
pause 0.8
shot size-panel
