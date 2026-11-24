# Free HDRIs: the lighting panel's Browse free HDRIs button opens the picker over the
# viewport (Poly Haven and ambientCG, cached), one is downloaded at 1K and lights the model.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
pal "Lighting"
pause 0.6
move 1000 100
shot hdri-popover
click 967 763
pause 6
move 1000 100
pause 0.5
shot hdri-list
click 636 450
pause 3
move 1000 100
pause 0.5
shot hdri-picked
click 518 829
pause 0.4
click 1067 893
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
click 817 177
pause 6
shot hdri-ambientcg
click 528 330
pause 3
move 1000 100
shot hdri-ambientcg-picked
click 1067 882
pause 10
shot hdri-ambientcg-lit
