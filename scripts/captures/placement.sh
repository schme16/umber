# An image added as a layer on the torus knot, then sized, turned and shifted with Placement,
# and its levels pulled in, from the selected layer's panel. Needs UMBER_IMPORT_FILES; run with
# BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"
pause 4
click_text "Got it"
click_text "Colour" 1 300,700,100000,100000
pause 0.5
pal "Add images as layers"
pause 2
move 700 650
pause 0.6
shot placement-before
record placement
pause 0.5
drag 1440 502 1395 502 40
pause 0.6
drag 1440 538 1490 538 40
pause 0.6
drag 1440 574 1480 574 30
pause 0.6
drag 1440 610 1470 610 30
pause 1
stop_record
move 700 850
pause 0.6
shot placement-moved
click_text "Alpha lock"
pause 0.8
move 700 850
pause 0.5
shot levels-open
drag 1373 609 1415 609 15
pause 0.3
drag 1507 681 1462 681 15
pause 0.3
drag 1440 645 1425 645 10
pause 1
move 700 850
pause 0.6
shot levels-after
