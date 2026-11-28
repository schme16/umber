# Paint across the border between two UDIM tiles on target/models/udim-sphere.glb (made by
# scripts/make-udim-test.py): turn the sphere to the side its two tiles meet on, strokes over the
# line, the model and its layout side by side, then the tiles laid flat as they lie in UDIM space.
# Records udim-stroke.mp4. Run with BIN=target/release/umber.
pause 5
click 743 278
rdrag() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 20); do
        xdotool mousemove $(( $1 + ($3 - $1) * i / 20 )) $(( $2 + ($4 - $2) * i / 20 )); sleep 0.02
    done
    xdotool mouseup 3; sleep 1.2
}
rdrag 400 800 1000 800
rdrag 400 800 1000 800
click 760 100
record udim-stroke
pause 1
drag 640 540 1000 500 120
pause 0.8
drag 700 640 940 420 120
pause 1
move 1100 880
shot udim-3d-stroke
click_text "Camera: how dragging"
pause 2.5
move 1100 880
shot udim-both
pause 1.5
click_text "Camera: how dragging"
pause 1
click_text "Both"
pause 2.5
move 1100 880
shot udim-flat
pause 2
stop_record
