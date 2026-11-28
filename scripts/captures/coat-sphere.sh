# Clear coat on a sphere: a dark fill, then Colour and Rough off and Coat on, a wide stroke
# over the top half; the coated half shows the studio's softboxes sharp, the rest stays matte.
# Still: coat-sphere.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
cmd "New fill layer"
cmd "Paint colour"
cmd "Paint roughness"
cmd "Paint clear coat"
for i in $(seq 1 12); do key bracketright; done
drag 520 380 1080 400 40
drag 520 470 1080 470 40
pause 0.6
move 1590 990
pause 0.4
shot coat-sphere
