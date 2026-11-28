# Painting across a seam in the texture view, on the Industrial barrel practice model: the
# split view, then a stroke from inside the body's left strip out past its left edge, which joins
# another strip on the model. Run with BIN=target/release/umber.
click_text "Industrial barrel"
pause 2
click_text "Leave the steps"        # the practice card
pause 1
click_text "Got it"
key shift+Tab
pause 1.5
move 1200 980
shot cube-split
drag 880 520 780 540 30
move 1200 980
pause 1
shot barrel-stroke
