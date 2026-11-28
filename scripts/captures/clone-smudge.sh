# Clone and smudge on the built-in cube: two dark stripes, Ctrl+click on one with the Clone
# stamp and paint a copy lower down, then smudge across the other.
click_text "Cube"
pause 1
click_text "Got it"
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
drag 380 640 900 600 60
pause 0.5
shot cs-before
key c
pause 0.3
xdotool keydown ctrl
click 560 500
xdotool keyup ctrl
pause 0.3
drag 560 760 760 740 40
pause 0.8
move 1000 820
pause 0.5
shot cs-cloned
key s
pause 0.3
drag 760 380 780 720 60
drag 820 380 840 720 60
pause 0.8
move 1000 820
pause 0.5
shot cs-smudged
