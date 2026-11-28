# A mask that follows the paint under it, on target/models/crate.obj: a brown fill layer whose
# mask follows the height under it, then dents painted on the layer below while recording, so
# the brown shows up round each dent's rim as it's painted. Then the same as Hollows.
# Run with BIN=target/release/umber. Video: mask-follows-live. Stills: mask-follows-edges,
# mask-follows-hollows.
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
park() { move 1300 900; pause 0.6; }
pause 2
click_text "Got it"          # Got it, on the tip
pause 0.5
cmd "New fill layer"
pause 1
cmd "Mask from the paint under it"
click_text "Paint layer 1"         # Paint layer 1
pause 0.5
click_text "Colour"          # brush paints height only
click_text "Rough"
click_text "Height"
rail_colour           # brush paints: height down to 0.25, a dent
pause 0.5
drag 253 531 154 531 10
click 305 27
park
record mask-follows-live
pause 1
drag 560 480 780 600 60
pause 0.8
drag 600 700 640 520 60
pause 0.8
drag 950 450 1000 700 60
pause 0.8
drag 900 640 1060 560 60
pause 1.5
stop_record
park
shot mask-follows-edges
click_text "Fill layer 2"         # Fill layer 2
pause 1
move 1490 569
pause 0.5
click_text "Add mask"         # its Follows shape
pause 1
click_text "10 px"         # Hollows
park
shot mask-follows-hollows
