# Selections on the built-in cube: a rectangle, painting that stays inside it, an ellipse
# added with Shift, the wand, and Ctrl+D letting go.
click 842 641
pause 1
click 838 277
key w
pause 0.6
click 838 277
pause 0.3
drag 470 420 690 640 30
pause 1
shot select-rect
key b
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
drag 380 700 900 620 60
pause 0.8
shot select-paint
key w
click 294 92
pause 0.3
move 760 430
xdotool keydown shift
drag 760 430 930 640 30
xdotool keyup shift
pause 1
shot select-add
click 362 92
pause 0.3
click 600 500
pause 1.5
shot select-wand
click 428 92
pause 0.3
key ctrl+d
pause 0.3
drag 600 720 640 760 20
pause 1.5
shot select-quick
