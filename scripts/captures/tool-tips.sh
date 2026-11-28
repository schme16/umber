# The first-use tips for the stencil, the Text tool and Parts, each as it shows the first time.
# Opens a model with two materials, so Parts has rows (make-test-models.py makes it).
#   BIN=target/release/umber scripts/capture.sh scripts/captures/tool-tips.sh target/models/two-materials.obj
# Stills: tip-1-stencil, tip-2-text, tip-3-parts.
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.5
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
cmd "Paint with a texture"         # opens the Brush paints popover on its Texture tab
click_text "View" 282 628          # Lay it on: View, so the picture shows over the view
pause 0.5
click 306 200                      # close the popover
pause 0.5
move 700 850
pause 0.8
shot tip-1-stencil
click_text "Got it" 839 278
pause 0.4
key shift+t          # the Text tool
pause 0.8
shot tip-2-text
click_text "Got it" 839 278
pause 0.4
key b
key p                # Parts, with the list open
pause 0.8
shot tip-3-parts
click_text "Got it" 839 278
