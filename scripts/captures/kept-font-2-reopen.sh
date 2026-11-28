# Step 2 of kept-font.sh: the project opened (as the argument) after the font file has gone, then
# its text edited. Stills: kept-2-selected, kept-3-retyped.
pause 2
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.5
key shift+t          # the Text tool
pause 0.5
click_text "Got it" 839 278        # Got it, on the Text tip
pause 0.5
click_text "Text: KEPT" 1370 145   # the text layer
pause 0.8
shot kept-2-selected
click_text "Edit text" 1316 379
pause 0.8
click 240 92         # retype it
key ctrl+a
xdotool type --delay 90 STILL
pause 0.8
shot kept-3-retyped
