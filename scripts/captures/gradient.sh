# The Gradient tool on the built-in barrel: a band dragged across the model (with its line showing mid-drag), then
# rings from a point, then the same fading out to nothing, then undo. Shots land in target/captures:
# gradient-0 (the bar), -1a (mid-drag), -1 (band), -2 (rings), -3 (rings fading out), -4 (after undo).
click_text "Cube"
pause 1.5
key h
pause 0.5
shot gradient-0
move 660 420
xdotool mousedown 1
for i in $(seq 1 12); do xdotool mousemove $((660 + i*23)) $((420 + i*30)); sleep 0.03; done
pause 0.4
shot gradient-1a
xdotool mouseup 1
pause 0.8
shot gradient-1
key ctrl+z
pause 0.5
click_text "Rings"
pause 0.4
drag 800 560 800 380 20
pause 1
shot gradient-2
click_text "Fade out"
pause 0.4
drag 800 620 800 440 20
pause 1
shot gradient-3
key ctrl+z
key ctrl+z
pause 0.8
shot gradient-4
