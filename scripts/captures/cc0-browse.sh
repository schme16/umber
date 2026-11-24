# Free CC0 materials in the Browse tab of the Materials workspace (the lists and thumbnails
# come from polyhaven.com and ambientcg.com, then stay in the cache): both sites, a search, one
# picked at 1K, added to your materials, and painted with. Set UMBER_CACHE_DIR to a folder
# of your own to keep what's fetched between runs (or to look at the offline case).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
pause 0.6
shot cc0-shelf
pal "Browse free materials"
pause 6
move 1000 900
pause 1
shot cc0-polyhaven
click 446 182
pause 6
move 1000 900
pause 1
shot cc0-ambientcg
click 158 330
pause 3
move 1000 900
pause 0.6
shot cc0-picked
click 148 845
pause 0.5
click 790 910
pause 1
move 1000 900
shot cc0-downloading
pause 8
shot cc0-added
click 790 910
pause 1.5
drag 560 420 1000 600 40
drag 560 600 1000 400 40
pause 1
shot cc0-painted
