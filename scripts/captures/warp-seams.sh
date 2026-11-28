# A warp over the practice barrel's smart material, turned well up, to show whether it pushes
# the body's colour across the UV seams onto the rims. Stills: warp-seams-3d (the view) and
# warp-seams-uv (the texture view). Run with BIN=target/release/umber.
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
park() { move 1590 990; pause 1.2; }
click 842 641        # Industrial barrel, on the start screen
pause 2
click 744 304        # Smart material: Worn painted metal, from the card
pause 4
click 864 200        # close the card
pause 0.5
click_text "Got it" 838 277        # Got it, on the tip
pause 0.5
cmd "New filter: Warp"
drag 1313 877 1480 877 20      # Amount well up
drag 1309 947 1335 947 20      # Size up
park
shot warp-seams-3d
key Tab
pause 1.5
park
shot warp-seams-uv
