# Sharing a material: right-click Rust on the Materials shelf and Export to share (to
# UMBER_MATERIAL_EXPORT). Then run again with that .umbermat as the file to open: Umber asks
# whether to add it to your materials. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
if [ -z "${OFFER:-}" ]; then
click_text "Cube"
pause 1
click_text "Got it"
pal "Materials workspace"
pause 1
move 488 190
pause 0.3
xdotool click 3
pause 0.8
shot share-menu
click_text "ceramic"
pause 1
move 700 700
pause 0.5
shot share-written
else
pause 2
shot share-offer
click 911 553
pause 0.8
click_text "Cube"
pause 1
click_text "Got it"
pal "Materials workspace"
pause 1
move 700 750
pause 0.6
shot share-added
fi
