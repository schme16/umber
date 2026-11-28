# The Blur tool: two hard strokes side by side in two colours, then Blur (R) dragged down where they meet, then undo.
# Shots in target/captures: blur-1 (hard), blur-2 (softened), blur-3 (after undo).
click_text "Cube"
pause 1.5
click 934 94
pause 0.3
drag 770 420 770 800 30
pause 0.4
key x
pause 0.3
drag 834 420 834 800 30
pause 0.8
move 1100 700
shot blur-1
key r
pause 0.4
drag 802 440 802 780 30
pause 0.4
drag 802 780 802 440 30
pause 1
move 1100 700
shot blur-2
key ctrl+z
pause 0.8
shot blur-3
