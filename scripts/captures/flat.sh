# The texture laid flat on the torus knot (target/models/knot-no-uvs.obj): a stroke on the
# model, Tab to lay it flat, a stroke and a rectangle selection on the texture, a stroke
# through the selection, then Tab to stand the model back up.
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
click_text "Colour" 1 300,700,100000,100000
pause 0.5
for i in 1 2 3; do key bracketright; done
drag 560 420 900 520 50
pause 0.5
shot flat-3d-before
key Tab
pause 1
shot flat-view
key x
drag 520 300 1000 700 60
pause 0.5
key w
pause 0.4
click_text "Got it"
pause 0.3
drag 600 250 900 500 30
pause 0.8
move 1100 700
pause 0.5
shot flat-selected
key b
key x
drag 500 380 1000 380 60
pause 0.8
shot flat-painted
key Tab
pause 1
shot flat-3d-after
