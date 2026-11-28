# Selections on the built-in cube: a rectangle, painting that stays inside it, an ellipse
# added with Shift, the wand, and Ctrl+D letting go.
click_text "Cube"
pause 1
click_text "Got it"
key w
pause 0.6
click_text "Got it"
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
click_text "Shape"
pause 0.3
move 760 430
xdotool keydown shift
drag 760 430 930 640 30
xdotool keyup shift
pause 1
shot select-add
click_text "New"
pause 0.3
click 600 500
pause 1.5
shot select-wand
click_text "Add"
pause 0.3
key ctrl+d
pause 0.3
drag 600 720 640 760 20
pause 1.5
shot select-quick
