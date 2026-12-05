# Painting across a seam in the texture view, on the Industrial barrel practice model: the
# split view, then a stroke from inside the body's left strip out past its left edge, which joins
# another strip on the model. Run with BIN=target/release/umber.
click 842 641
pause 2
click 838 277
click 580 304
pause 0.5
pause 1
key shift+Tab
pause 1.5
move 1200 980
shot cube-split
drag 880 520 780 540 30
move 1200 980
pause 1
shot barrel-stroke
