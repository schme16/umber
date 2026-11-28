# Contact shading on the torus knot (target/models/knot-no-uvs.obj): shots with it on and off,
# under the Studio environment and a rig (RIG=Outdoor, Studio or Dramatic, the default). Stills: occ-on, occ-off, occ-rig-on,
# occ-rig-off.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/occlusion.sh target/models/knot-no-uvs.obj
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1; }
pause 1
click_text "Auto-unwrap"        # Auto-unwrap
pause 4
click_text "Got it"        # Got it, on the first tip
pause 0.5
click_text "Lit"        # Lit, in the view bar (unwrapping leaves it on UV check)
pause 3
move 1590 990
pause 0.6
shot occ-on
cmd "Contact shading"
move 1590 990
pause 0.6
shot occ-off
cmd "${RIG:-Dramatic} light"
move 1590 990
pause 0.6
shot occ-rig-off
cmd "Contact shading"
move 1590 990
pause 0.6
shot occ-rig-on
