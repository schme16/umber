# The decal picker's groups: shots of the top of the list and further down it.
click_text "Cube"
pause 1
click_text "Got it"
key d
pause 0.3
click_text "Decal" 1 90,0,1250,170
pause 1
shot picker-top
move 250 300
for i in 1 2 3 4 5; do xdotool click 5; sleep 0.1; done
pause 0.6
shot picker-scrolled
for i in 1 2 3 4 5 6 7 8; do xdotool click 5; sleep 0.1; done
pause 0.6
shot picker-end
