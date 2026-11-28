# Height as depth: the Cube baked from cube-high.obj with Worn painted metal under the Studio
# HDRI, seen at a grazing angle with parallax off then on. Stills: pom-off, pom-on.
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj UMBER_ENV_FILE=$PWD/assets/environments/studio.hdr scripts/capture.sh scripts/captures/parallax.sh
click_text "Cube" 842 574        # Cube on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.3
turn() {
    move "$1" "$2"; xdotool mousedown 3
    for i in $(seq 1 12); do xdotool mousemove $(( $1 + ($3 - $1) * i / 12 )) $(( $2 + ($4 - $2) * i / 12 )); sleep 0.02; done
    xdotool mouseup 3; sleep 0.3
}
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 20 "$1"; pause 0.6; key Return; pause 1.2; }
cmd "Bake from a high-poly model"
pause 5
cmd "Load HDRI environment"
pause 3
cmd "Smart material: Worn painted metal"
pause 2
turn 700 600 900 640
xdotool click 4
pause 0.6
move 1590 990
pause 0.4
shot pom-on
cmd "Show height as depth"
move 1590 990
pause 0.6
shot pom-off
