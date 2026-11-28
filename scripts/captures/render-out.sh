# Save image and Save turntable video on the built-in cube, with UMBER_RENDER_DIR set so no
# file dialog opens and UMBER_RENDER_SIZE for the size to draw at. Run:
#   UMBER_RENDER_DIR=$PWD/target/render-test UMBER_RENDER_SIZE=1280x720 scripts/capture.sh scripts/captures/render-out.sh
# Shots: the image dialog, the video dialog, the video part way. The files land in
# UMBER_RENDER_DIR (Cube.png, Cube turntable.mp4), to check with `file` and `ffprobe`.
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 0.8; }
click_text "Cube"
pause 0.5
pal "Save image"
shot render-image-dialog
click_text "Save image…"
pause 4
shot render-image-saved
pal "Save turntable video"
shot render-video-dialog
click_text "Save video…"
pause 1.5
shot render-video-part-way
pause 25
shot render-video-saved
