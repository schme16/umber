# Pack over 2 tiles on a model passed as the argument (target/models/crate-loose-uvs.obj): the
# UV view before, then after, with the second tile picked. Run with BIN=target/release/umber.
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 1; }
pause 1
click_text "UV"
pause 1.5
click_text "Parts"
pause 1
move 1200 980
shot pack-before
cmd "pack over several"
pause 5
shot pack-after
click_text "unnamed_object 1002"
pause 1.5
move 1200 980
shot pack-after-1002
