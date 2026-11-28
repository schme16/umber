# Across seams on and off, on the Industrial barrel practice model: the split view, then the same
# stroke from inside the body's left strip out past its left edge, once with Across seams on (it
# carries on into the strip that edge joins on the model) and, after an undo, once with it off
# (it stops at the island's edge). Run with BIN=target/release/umber.
click_text "Industrial barrel"
pause 2
click_text "Leave the steps"        # the practice card
pause 1
click_text "Got it"
key shift+Tab
pause 1.5
move 1200 980
drag 880 520 780 540 30
move 1200 980
pause 1
shot seams-on
key ctrl+z
pause 1
click_text "Across seams"
pause 0.5
drag 880 520 780 540 30
move 1200 980
pause 1
shot seams-off
