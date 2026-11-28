# Text as a tool of its own, kept live: place lettering, smudge it, then retype it and the smudge
# is still there. Also paint over it, and Flatten text.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/text.sh
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
key shift+t          # the Text tool
pause 0.8
shot text-0-tool
click_text "Text"         # the words
key ctrl+a
xdotool type --delay 90 DANGER
pause 0.5
drag 737 92 764 92 8 # bigger
pause 0.4
shot text-1-typed
click 800 520        # on the model: place it
pause 1
shot text-2-placed
key Return           # set it down
pause 0.8
shot text-3-set
key s                # Smudge
pause 0.5
for i in 1 2 3 4 5 6 7 8; do key bracketleft; done   # a smaller brush
record text-use
pause 0.5
drag 690 540 740 480 15    # smudged up through the first letters
drag 880 500 930 560 15    # and down through the last
pause 0.8
shot text-4-smudged
click_text "Edit text"       # Edit text
pause 0.8
click_text "A-113, DANGER"         # retype it
key ctrl+a
xdotool type --delay 90 HAZARD
pause 0.8
shot text-5-retyped
key Return
pause 0.8
shot text-6-live
key b                # Brush: paint over the text
pause 0.4
drag 700 590 960 590 20
pause 0.6
shot text-7-painted-over
click_text "Text: HAZARD"       # the text layer, under the paint
pause 0.5
click_text "Edit text"       # Edit text again: the paint over it stays
pause 0.8
drag 800 520 800 460 15    # move it up
pause 0.6
key Return
pause 0.8
shot text-8-moved
