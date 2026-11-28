# Free HDRIs: the lighting panel's Browse free HDRIs button opens the picker over the
# viewport (Poly Haven and ambientCG, cached), one is downloaded at 1K and lights the model.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Cube"
pause 1
pal "Lighting"
pause 0.6
move 1000 100
shot hdri-popover
click_text "Browse free HDRIs…"
pause 6
move 1000 100
pause 0.5
shot hdri-list
click_text "The Sky Is On Fire"
pause 3
move 1000 100
pause 0.5
shot hdri-picked
click_text "1K"
pause 0.4
click_text "Light with it"
pause 1
move 1000 100
shot hdri-downloading
pause 6
shot hdri-lit
pal "Lighting"
pause 0.8
move 905 576
pause 1.2
shot hdri-credit
click 1153 272
pause 0.5
pal "Browse free HDRIs"
pause 3
shot hdri-reopened
click_text "ambientCG"
pause 6
shot hdri-ambientcg
click_text "Night Environment HDRI 011"
pause 3
move 1000 100
shot hdri-ambientcg-picked
click_text "Light with it"
pause 10
shot hdri-ambientcg-lit
