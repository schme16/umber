# Plain Auto against Hide seams on the Industrial barrel practice model, in the UV workspace's
# checker: each unwrapped looking at the front, then turned round to the back, then the layout
# beside it. Run with BIN=target/release/umber.
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 1; }
rdrag() { move "$1" "$2"; xdotool mousedown 3; for i in $(seq 1 20); do xdotool mousemove $(( $1 + ($3 - $1) * i / 20 )) $(( $2 + ($4 - $2) * i / 20 )); sleep 0.02; done; xdotool mouseup 3; sleep 0.5; }
click 842 641
pause 2
click 838 277
click 580 304
pause 1
click 865 200
pause 0.5
click 751 26
pause 1.5
click 848 166
cmd "auto-unwrap"
pause 3
move 1200 980
shot auto-front
rdrag 400 600 800 600
move 1200 980
pause 1
shot auto-back
rdrag 400 600 800 600
click 934 960
pause 1
move 1200 980
shot auto-both
click 934 960
pause 1
cmd "hide seams when unwrapping"
pause 0.5
cmd "auto-unwrap"
pause 4
move 1200 980
shot hide-front
rdrag 400 600 800 600
move 1200 980
pause 1
shot hide-back
rdrag 400 600 800 600
click 934 960
pause 1
move 1200 980
shot hide-both
