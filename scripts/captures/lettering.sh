# Lettering decals: a font from the list, a font file, and emoji in the text.
#   UMBER_FONT_FILE=some.woff2 BIN=target/release/umber scripts/capture.sh scripts/captures/lettering.sh
# Stills: lettering-0-panel, lettering-1-fonts, lettering-2-placed.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Decal picture"
shot lettering-0-panel
click_text "A-113, DANGER"        # the text field
xdotool type --delay 30 "Fire 47"
xdotool key U1F525
pause 0.3
click_text "Use"        # Use
pause 0.8
click_text "Inter (built in)…"        # the font list
pause 0.6
shot lettering-1-fonts
key Escape        # close the list
pause 0.4
click 700 650        # on the model: closes the panel
pause 0.4
click 800 520        # on the model: place it
pause 1
move 700 850
pause 0.5
shot lettering-2-placed
