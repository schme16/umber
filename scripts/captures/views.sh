# The solo map views and the wireframe on the practice chest: V steps through the views, Z
# shows the wireframe. Needs a release build, and a long first-frame wait the first time a
# shader changes:
#   FIRST_FRAME_WAIT=300 BIN=target/release/umber scripts/capture.sh scripts/captures/views.sh assets/practice/chest.glb
pal() { key ctrl+k; pause 0.3; xdotool type --delay 20 "$1"; pause 0.3; key Return; pause 1; }
pause 3
click_text "Got it"
# Paint roughness, metal and height as well as colour, so each map has something in it.
click_text "Metal"
click_text "Height"
drag 600 520 960 640 30
drag 560 400 900 420 30
pause 0.5
shot views-lit
key v
pause 0.4
shot views-colour
key v
pause 0.4
shot views-roughness
key v
pause 0.4
shot views-metal
key v
pause 0.4
shot views-height
key v
pause 0.4
shot views-occlusion
key v
pause 0.4
shot views-glow
key v
pause 0.4
shot views-alpha
key v
pause 0.4
shot views-normals
key v
pause 0.4
shot views-curvature-unbaked
pal "Bake mesh maps"
pause 6
shot views-curvature
key v
pause 0.4
shot views-thickness
key v
pause 0.4
shot views-baked-occlusion
key v
pause 0.4
shot views-uv-check
key v
pause 0.4
shot views-stretch
key v
pause 1.8
shot views-back-to-lit
key z
pause 0.5
shot views-wire-lit
key Tab
pause 2.5
shot views-wire-flat
key Tab
pause 1.5
click_text "UV check"
pause 0.6
shot views-popover
click 1100 800
pause 0.4
key z
key Escape
key v
key v
key v
pause 0.5
record views-cycle
for i in 1 2 3 4 5 6 7 8; do
    key v
    pause 0.9
done
stop_record
