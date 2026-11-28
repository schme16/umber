# The Gradient and Blur tools inside a selection on the model, and a gradient on the texture laid flat.
# Shots in target/captures: gradient-select (selection kept the gradient inside), gradient-flat, blur-flat.
click_text "Cube"
pause 1.5
key w
pause 0.3
drag 640 420 880 700 20
pause 0.6
key h
pause 0.3
drag 600 400 1000 800 20
pause 1
move 1100 800
shot gradient-select
key ctrl+d
key ctrl+z
pause 0.4
key Tab
pause 1
key h
pause 0.4
drag 500 300 1100 800 20
pause 1
move 1300 900
shot gradient-flat
key r
pause 0.3
drag 700 400 1000 700 25
pause 1
move 1300 900
shot blur-flat
