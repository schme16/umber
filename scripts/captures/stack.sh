# Stack alike islands on four bolts and a plate (target/models/bolts.obj, from
# scripts/make-test-models.py): Auto-unwrap, the split view, Stack alike, Repack (stacks stay
# together), then Unstack. Run with BIN=target/release/umber.
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; }
pause 1
click_text "Auto-unwrap"
pause 4
# Some paint on one bolt's head, to see it shared.
click_text "UV"
pause 1.5
key shift+Tab
pause 1
pal "Arrange UV islands"
move 1200 980
pause 0.5
record stack
shot stack-before
pal "Stack alike islands"
pause 1.5
move 1200 980
shot stack-stacked
pal "Repack"
pause 4
move 1200 980
shot stack-repacked
pal "Unstack islands"
pause 4
move 1200 980
shot stack-unstacked
stop_record
