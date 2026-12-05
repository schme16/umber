# The free materials with no connection (run with https_proxy=http://127.0.0.1:9 so every fetch
# fails, and the same UMBER_CONFIG_DIR and UMBER_CACHE_DIR as cc0-polyhaven.sh): the lists and
# thumbnails come from the cache, a material downloaded earlier is on the shelf and paints, and
# one not downloaded says it needs a connection.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
click 842 641
pause 1
click 838 277
pause 0.6
pal "Browse free materials"
pause 4
click 200 181
xdotool type --delay 60 "metal"
pause 2.5
move 1000 900
shot offline-list
click 158 330
pause 3
move 1000 900
shot offline-picked
click 268 330
pause 3
move 1000 900
shot offline-not-downloaded
click 158 330
pause 2
click 816 910
pause 1.5
drag 560 420 1000 600 40
drag 560 600 1000 400 40
pause 1
shot offline-painted
