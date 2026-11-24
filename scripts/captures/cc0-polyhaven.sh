# A Poly Haven material from the Browse tab: search it, pick one, download it at 1K, and see it
# on the shelf with its credit. UMBER_CONFIG_DIR and UMBER_CACHE_DIR keep what's kept, for the
# offline run (cc0-offline.sh).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
pause 0.6
pal "Browse free materials"
pause 5
click 200 181
xdotool type --delay 60 "metal"
pause 3
move 1000 900
pause 0.6
shot ph-search
click 158 330
pause 3
move 1000 900
pause 0.6
shot ph-picked
click 148 845
pause 0.5
click 790 910
pause 1
move 1000 900
shot ph-downloading
pause 6
shot ph-added
click 759 100
pause 1
move 1000 900
pause 0.6
shot ph-shelf
