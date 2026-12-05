# Save image with the environment behind the model, then a GIF turntable where the model turns
# under the lights, on the built-in sphere. Needs UMBER_ENV_FILE (an .hdr), UMBER_RENDER_DIR and
# UMBER_RENDER_SIZE; the dialog is clicked through, so it only fits the 1600x1000 screen:
#   UMBER_ENV_FILE=$PWD/assets/environments/studio.hdr UMBER_RENDER_DIR=$PWD/target/render-test UMBER_RENDER_SIZE=640x480 \
#     scripts/capture.sh scripts/captures/render-out-env.sh
# Files: Sphere.png (environment behind), Sphere turntable.gif. Shots: render-env-dialog,
# render-gif-dialog, render-gif-saved.
palette() { key ctrl+k; pause 0.5; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 0.8; }
click 763 575
pause 0.5
click 840 278
palette "Load HDRI"
pause 2
palette "Save image"
click 842 384
shot render-env-dialog
click 955 442
pause 4
palette "Save turntable video"
click 737 384
click 671 453
click 913 453
shot render-gif-dialog
click 958 647
pause 20
shot render-gif-saved
