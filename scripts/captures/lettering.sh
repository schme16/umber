# Lettering decals: a font from the list, a font file, and emoji in the text.
#   UMBER_FONT_FILE=some.woff2 BIN=target/release/umber scripts/capture.sh scripts/captures/lettering.sh
# Stills: lettering-0-panel, lettering-1-fonts, lettering-2-placed.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Decal picture"
shot lettering-0-panel
click 280 472        # the text field
xdotool type --delay 30 "Fire 47"
xdotool key U1F525
pause 0.3
click 424 472        # Use
pause 0.8
click 340 543        # the font list
pause 0.6
shot lettering-1-fonts
click 340 460        # close the list
pause 0.4
click 700 650        # closes the panel
pause 0.4
click 800 520        # place it
pause 1
move 700 850
pause 0.5
shot lettering-2-placed
