# Steady and straight lines. Run twice: with Steady off, and with UMBER_CONFIG_DIR holding
# prefs.json {"brush": {"steady": 0.6}} and SHOT=on. The same wobbly stroke each time, then a
# Shift+click line on from its end. Stills: steady-$SHOT-1-wobble, steady-$SHOT-2-line;
# video: steady-$SHOT-3-string.
S=${SHOT:-off}
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
# A shaky hand: a line from (x1,y1) to (x2,y2) with a wobble across it.
shaky() {
    move "$1" "$2"; xdotool mousedown 1
    for i in $(seq 1 80); do
        x=$(( $1 + ($3 - $1) * i / 80 )); y=$(( $2 + ($4 - $2) * i / 80 ))
        w=$(( (i * 37 % 23) - 11 )); w2=$(( (i * 53 % 17) - 8 ))
        xdotool mousemove $(( x + w2 )) $(( y + w )); sleep "${STEP:-0.015}"
    done
    xdotool mouseup 1; sleep 0.4
}
shaky 640 440 930 500
move 700 860
pause 0.4
shot steady-$S-1-wobble
key shift+Escape 2>/dev/null
xdotool keydown shift; click 900 650; xdotool keyup shift
pause 0.4
move 700 860
pause 0.4
shot steady-$S-2-line
record steady-$S-3-string
pause 0.4
STEP=0.035 shaky 650 405 940 395
pause 0.6
stop_record
