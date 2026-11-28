# Smart materials on the Cube baked from cube-high.obj, each undone (one step) before the next.
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/cube-high.obj scripts/capture.sh scripts/captures/smart.sh
# Stills: smart-0-shelf, smart-1-worn, smart-2-rusty, smart-3-mossy, smart-4-snowy, smart-5-undone.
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
cmd "Studio light"
turn 700 600 830 680
cmd "Bake from a high-poly model"
pause 5
cmd "Materials workspace"
move 1500 980
pause 0.6
shot smart-0-shelf
cmd "Paint workspace"
n=1
for s in "Worn painted metal" "Rusty iron" "Mossy stone" "Snowy wood"; do
    cmd "Smart material: $s"
    pause 1.5
    move 1500 980
    pause 0.4
    case $n in 1) name=worn;; 2) name=rusty;; 3) name=mossy;; 4) name=snowy;; esac
    shot smart-$n-$name
    key ctrl+z
    pause 0.8
    n=$((n + 1))
done
move 1500 980
pause 0.4
shot smart-5-undone
