# Filter layers over the practice barrel's smart material: none, then Blur, Sharpen, Levels,
# Hue and saturation and Warp, each added from the command palette at the top of the folder
# and turned up so it shows. Stills: filt-0-none, filt-1-blur ... filt-5-warp.
# Run with BIN=target/release/umber.
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
park() { move 1590 990; pause 1.2; }
next() { cmd "Delete layer"; click 1400 154; pause 0.5; cmd "New filter: $1"; }
click 842 641        # Industrial barrel, on the start screen
pause 2
click 744 304        # Smart material: Worn painted metal, from the card
pause 4
click 864 200        # close the card
pause 0.5
click_text "Got it" 838 277        # Got it, on the tip
pause 0.5
park
shot filt-0-none
cmd "New filter: Blur"
drag 1311 835 1360 835 20      # Radius about 20
park
shot filt-1-blur
next "Sharpen"
drag 1305 836 1345 836 20      # Radius about 4
drag 1350 905 1470 905 20      # Amount about 3
park
shot filt-2-sharpen
next "Levels"
drag 1372 802 1405 802 20      # Shadows up
drag 1475 874 1445 874 20      # Highlights down
park
shot filt-3-levels
next "Hue and saturation"
drag 1424 760 1470 760 20      # Hue round towards purple
park
shot filt-4-hue
next "Warp"
drag 1313 877 1420 877 20      # Amount up
drag 1309 947 1335 947 20      # Size up
park
shot filt-5-warp
