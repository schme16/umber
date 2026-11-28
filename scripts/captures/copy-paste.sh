# Cut and paste on the built-in cube (records copy-paste.mp4): two stripes painted, a rectangle selected over part of
# them, Ctrl+X, Ctrl+V, the piece dragged across the face, and a click away to set it down.
click_text "Cube"
pause 1
click_text "Got it"
for i in 1 2 3 4; do key bracketright; done
drag 360 520 900 480 60
drag 380 700 900 620 60
pause 0.5
key w
pause 0.4
click_text "Got it"
drag 470 420 640 700 30
pause 1
shot cut-selected
record copy-paste
pause 0.8
key ctrl+x
pause 1
shot cut-done
key ctrl+v
pause 1
shot pasted
drag 555 560 760 760 80
pause 1
shot pasted-moved
click 1150 850
pause 1
shot pasted-set
pause 1.5
stop_record
