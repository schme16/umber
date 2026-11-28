# The photo panel's 2 x 2 view of a brick wall photo, to see whether the tiling leaves a seam or
# ghosted double bricks. Run with the old and the new build and compare the colour map.
#   UMBER_PHOTO_FILE=bricks.jpg BIN=target/release/umber OUT=target/captures-new scripts/capture.sh scripts/captures/photo-tile.sh
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 1; }
pause 1
pal "Material from a photo"
move 1400 900
pause 2
click_text "Colour" 1 100,330,520,410        # Colour
move 1400 900
pause 1
shot photo-tile-colour
click_text "Lit" 1 100,330,520,410        # Lit
move 1400 900
pause 1
shot photo-tile-lit
