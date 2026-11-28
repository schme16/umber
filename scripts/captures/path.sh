# The Path tool on the sphere: click points, drag out handles to bend, see the stroke laid live,
# taper it, set it down as a path layer, then edit it again.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/path.sh
# Stills: path-1-curve, path-2-taper, path-3-layer, path-4-edit. Video: path-use.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
key l                # the Path tool
pause 0.8
click_text "Got it" 839 278        # Got it, on the Path tip
pause 0.3
record path-use
click 640 640
pause 0.4
drag 740 470 830 430 20   # a point, its handles pulled out
pause 0.4
drag 930 560 1000 640 20
pause 0.4
click 860 700
pause 0.8
shot path-1-curve
click 685 94         # Taper
pause 0.6
shot path-1b-taper-open
drag 754 211 792 211 10   # taper in
drag 754 247 800 247 10   # taper out
pause 0.5
click 924 154        # close it
pause 0.6
shot path-2-taper
key Return           # set down
pause 1
shot path-3-layer
click_text "Edit path" 1320 379       # Edit path, on its layer
pause 1
shot path-4-edit
drag 930 560 975 500 20   # a point moved: the stroke is laid again
pause 0.8
shot path-5-edited
move 1100 820
pause 1
shot path-5b-later
key Return
pause 0.8
click 759 94         # Decal: a picture along the curve instead of the brush
pause 0.6
click 640 700
pause 0.3
drag 760 700 840 740 20
pause 0.3
click 960 690
pause 1
shot path-6-decal
key Return
pause 0.8
