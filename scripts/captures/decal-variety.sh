# New built-in decals set down on the cube's front face, picked from the end of the picker's
# list: crystals, cracked glass, a geode, moss, a leaf, lichen, slime, a gem and a puddle.
click_text "Cube"
pause 1
click_text "Got it"
key d
pause 0.3
for i in 1 2 3 4 5 6 7; do key bracketright; done
place() {
    move 600 150
    pause 0.3
    click_text "Decal" 1 90,0,1250,170
    pause 0.8
    move 250 300
    pause 0.3
    for i in $(seq 1 14); do xdotool click 5; sleep 0.08; done
    pause 0.5
    click_text "$1"
    pause 0.5
    click 1150 850        # empty background: closes the picker
    pause 0.5
    click $2 $3        # on the model
    pause 0.4
    key Return
    pause 0.3
}
place "Crystal cluster" 510 420
place "Cracked glass" 620 450
place "Geode" 700 490
place "Moss" 520 560
place "Leaf" 620 590
place "Lichen" 700 630
place "Slime" 820 430
place "Cut gem" 880 560
place "Puddle" 840 690
pause 0.8
shot variety
