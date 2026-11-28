# The orthographic view, the axis snaps with their corner gizmo, and radial symmetry on the
# practice barrel. Needs a release build and a long first-frame wait the first time a shader changes:
#   FIRST_FRAME_WAIT=300 BIN=target/release/umber scripts/capture.sh scripts/captures/camera.sh assets/practice/barrel.glb
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 1; }
pause 3
click_text "Got it"
move 800 600
pause 0.5
shot camera-perspective
key 5
pause 0.6
shot camera-ortho
key 5
pause 0.3
# The swing round to a snapped view, as a video.
record camera-snap
pause 0.5
key 1
pause 0.8
key 3
pause 0.8
key 7
pause 0.8
key ctrl+1
pause 0.8
key 1
pause 0.8
stop_record
key 1
pause 0.6
shot camera-front
key 7
pause 0.8
shot camera-top
# Radial symmetry: a stroke on the lid, with eight copies turned round the up axis.
pal "Radial copies: 8"
pause 0.5
shot camera-radial-on
record camera-radial
pause 0.5
drag 800 420 880 330 40
pause 0.6
drag 760 560 700 620 30
pause 1
stop_record
shot camera-radial-done
key 3
pause 0.8
shot camera-radial-side
