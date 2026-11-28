# The hand-painting helpers on a small screen: run with SIZE=1280x800. The rail goes two across, and the
# gradient bar and the colour strip wrap rather than run under the layers panel. Shots in target/captures:
# tablet-helpers-brush, -gradient, -blur, and -large (the interface at Large).
pal() { key ctrl+k; pause 0.4; xdotool type --delay 30 "$1"; pause 0.8; key Return; pause 0.5; key Return; pause 1; }
click_text "Cube"
pause 1.5
pause 0.5
shot tablet-helpers-brush
key h
pause 0.5
shot tablet-helpers-gradient
key r
pause 0.5
shot tablet-helpers-blur
pal "Interface: large"
pause 1
shot tablet-helpers-large
pal "Interface: normal"
