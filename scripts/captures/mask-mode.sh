# Mask mode on the built-in cube: two strokes of paint, then M, and the eraser hides part of
# the layer through its mask while a light brush shows some of it again. Shots: the red tint
# over what the mask hides, the mask alone, and the result once mask mode is left.
click_text "Cube"
pause 1
click_text "Got it"
move 700 500; xdotool mousedown 3
for i in $(seq 1 30); do xdotool mousemove $((700 + i*5)) 500; sleep 0.03; done
xdotool mouseup 3; sleep 0.5
for i in 1 2 3 4; do key bracketright; done
drag 540 520 1060 400 60
pause 0.3
drag 560 640 1040 560 60
pause 0.4
shot mask-before
key m
pause 0.5
click_text "Got it"
key e
drag 640 300 660 800 60
drag 760 300 780 800 60
pause 0.3
key b
key x
for i in 1 2 3; do key bracketleft; done
drag 560 480 1000 380 60
pause 0.8
shot mask-tint
click_text "Mask alone"
pause 0.8
shot mask-alone
key m
pause 0.8
shot mask-after
