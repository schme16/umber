# Step 1 of kept-font.sh: letter in a font file and save the project. Needs UMBER_FONT_FILE (the
# font) and UMBER_SAVE_PATH (the project) set, which kept-font.sh does.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.5
key shift+t          # the Text tool
pause 0.5
click_text "Got it"        # Got it, on the Text tip
pause 0.5
click_text "Inter"          # the Font button in the Text bar
pause 0.8
click_text "Inter (built in)…" 1 500,150,900,300        # the Font row in the popover: opens the list
pause 0.6
click_text "Open a font file"   # UMBER_FONT_FILE answers instead of a dialog
pause 1
click_text "A-113, DANGER"         # the words
key ctrl+a
xdotool type --delay 90 KEPT
pause 0.4
click 800 520        # on the model: place it
pause 1
key Return           # set it down
pause 0.8
shot kept-1-lettered
key ctrl+s
pause 3
