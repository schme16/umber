# The Material tab's live ball: the tab with a plain colour and three materials, then sliders
# held and moved with the ball following (Roughness on plain colour; Scale, Turn and Height on
# wood). Each drag's start and end times go to marks.txt, to pick its frames out of a frame log.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/material-ball.sh
# Stills: material-ball-1-plain, -2-wood, -3-blue, -4-rust, -5-after. Videos:
# material-ball-roughness, material-ball-slider.
mark() { echo "$1 $(date +%s.%N)" >> "$OUT/marks.txt"; }
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
rail_colour         # the front dot
pause 1.5
click 134 236        # Colour
pause 0.5
click 200 437        # a blue-green on the hue strip
pause 0.3
click 290 290        # bright and saturated
pause 0.5
click 279 236        # Material
pause 1.5
shot material-ball-1-plain
pick() {             # from the open popup: Texture, a material from the shelf (which closes it), the dot again
    click 204 236; pause 0.8
    click "$1" "$2"; pause 0.8
    rail_colour; pause 3
}
pick 291 407         # wood
shot material-ball-2-wood
pick 235 351         # blue paint
shot material-ball-3-blue
pick 291 351         # rust
shot material-ball-4-rust
# Plain colour again: Roughness down to glossy and back up.
click 134 236        # Colour
pause 0.5
click 279 236        # Material
pause 1.5
move 800 800
pause 0.5
record material-ball-roughness
mark roughness-start
drag 209 652 110 652 50
drag 110 652 300 652 70
mark roughness-end
pause 0.8
stop_record
# Wood once more: Scale, Turn, then Height down to flat and back up.
pick 291 407
move 800 800
pause 0.5
record material-ball-slider
mark scale-start
drag 209 421 270 421 60
mark scale-end
pause 0.6
mark turn-start
drag 209 491 300 491 60
mark turn-end
pause 0.6
mark height-start
drag 253 673 199 673 40
drag 199 673 299 673 60
mark height-end
pause 0.8
shot material-ball-5-after
stop_record
