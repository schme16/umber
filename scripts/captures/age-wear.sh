# Age and Wear on a starter material: the practice barrel's smart material, then its Paint layer's
# Age and Wear dragged (video: age-wear), and its Steel layer aged. Stills: aw-0, aw-age, aw-both, aw-steel.
# Run with BIN=target/release/umber, so the drawings keep up with the drag.
slow() { move "$1" "$2"; xdotool mousedown 1; for i in $(seq 1 50); do xdotool mousemove $(( $1 + ($3 - $1) * i / 50 )) "$2"; sleep 0.06; done; sleep 0.3; xdotool mouseup 1; sleep 0.3; }
click_text "Industrial barrel"        # Industrial barrel, on the start screen
pause 2
click_text "Smart material: Worn painted metal"        # Smart material: Worn painted metal, from the card
pause 4
click_text "Leave the steps"        # close the card
pause 0.5
click_text "Got it"        # Got it, on the tip
pause 0.5
click_text "Paint" 2       # the Paint layer
pause 1
move 1590 990
pause 1
shot aw-0
record age-wear
pause 0.8
slow 1373 669 1480 669
pause 1.5
move 1590 990
pause 0.5
shot aw-age
slow 1373 705 1470 705
pause 1.5
move 1590 990
pause 1
shot aw-both
stop_record
click_text "Steel"       # the Steel layer
pause 0.8
slow 1373 669 1500 669
pause 1.5
move 1590 990
pause 1
shot aw-steel
