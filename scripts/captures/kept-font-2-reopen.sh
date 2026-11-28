# Step 2 of kept-font.sh: the project opened (as the argument) after the font file has gone, then
# its text edited. Stills: kept-2-selected, kept-3-retyped.
pause 2
click_text "Got it"        # Got it, on the first tip
pause 0.5
key shift+t          # the Text tool
pause 0.5
click_text "Got it"        # Got it, on the Text tip
pause 0.5
click_text "Text: KEPT"   # the text layer
pause 0.8
shot kept-2-selected
click_text "Edit text"
pause 0.8
click_text "A-113, DANGER"         # retype it
key ctrl+a
xdotool type --delay 90 STILL
pause 0.8
shot kept-3-retyped
