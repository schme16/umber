# New built-in decals set down on the cube's front face, picked from the end of the picker's
# list: crystals, cracked glass, a geode, moss, a leaf, lichen, slime, a gem and a puddle.
click 842 641
pause 1
click 838 277
key d
pause 0.3
for i in 1 2 3 4 5 6 7; do key bracketright; done
place() {
    move 600 150
    pause 0.3
    click 180 94
    pause 0.8
    move 250 300
    pause 0.3
    for i in $(seq 1 14); do xdotool click 5; sleep 0.08; done
    pause 0.5
    click $1 $2
    pause 0.5
    click 1150 850
    pause 0.5
    click $3 $4
    pause 0.4
    key Return
    pause 0.3
}
place 190 440 510 420
place 370 440 620 450
place 430 440 700 490
place 250 270 520 560
place 190 270 620 590
place 370 270 700 630
place 310 355 820 430
place 250 440 880 560
place 430 270 840 690
pause 0.8
shot variety
