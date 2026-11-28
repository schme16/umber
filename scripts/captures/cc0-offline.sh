# The free materials with no connection (run with https_proxy=http://127.0.0.1:9 so every fetch
# fails, and the same UMBER_CONFIG_DIR and UMBER_CACHE_DIR as cc0-polyhaven.sh): the lists and
# thumbnails come from the cache, a material downloaded earlier is on the shelf and paints, and
# one not downloaded says it needs a connection.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click_text "Cube"
pause 1
pause 0.6
pal "Browse free materials"
pause 4
click_text "Search materials"
xdotool type --delay 60 "metal"
pause 2.5
move 1000 900
shot offline-list
click_text "Metal Plate"
pause 3
move 1000 900
shot offline-picked
click_text "Green Metal Rust"
pause 3
move 1000 900
shot offline-not-downloaded
click_text "Metal Plate"
pause 2
click_text "Add to my materials"
pause 1.5
drag 560 420 1000 600 40
drag 560 600 1000 400 40
pause 1
shot offline-painted
