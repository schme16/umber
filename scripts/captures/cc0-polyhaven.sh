# A Poly Haven material from the Browse tab: search it, pick one, download it at 1K, and see it
# on the shelf with its credit. UMBER_CONFIG_DIR and UMBER_CACHE_DIR keep what's kept, for the
# offline run (cc0-offline.sh).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Cube"
pause 1
click_text "Got it"
pause 0.6
pal "Browse free materials"
pause 5
click_text "Search materials"
xdotool type --delay 60 "metal"
pause 3
move 1000 900
pause 0.6
shot ph-search
click_text "Metal Plate"
pause 3
move 1000 900
pause 0.6
shot ph-picked
click_text "1K"
pause 0.5
click_text "Add to my materials"
pause 1
move 1000 900
shot ph-downloading
pause 6
shot ph-added
click_text "Browse"
pause 1
move 1000 900
pause 0.6
shot ph-shelf
