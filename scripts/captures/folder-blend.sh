# A folder's own blend mode: a cream stroke in a folder over a brown fill, first passing
# through, then with the folder set to Multiply. Stills: fblend-1-pass, fblend-2-menu,
# fblend-3-multiply.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.6; }
cmd "New fill layer"
key x                # the cream colour
cmd "New paint layer"
drag 640 450 920 560 30
pause 0.4
key ctrl+g
pause 0.6
move 700 860
pause 0.4
shot fblend-1-pass
click_text "Pass through"       # the folder's Blend
pause 0.5
shot fblend-2-menu
click_text "Pass through"       # Multiply
pause 0.6
move 700 860
pause 0.4
shot fblend-3-multiply
shot fblend-4-panel
