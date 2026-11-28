# Baking five close-together fingers from a high-poly model, by mesh name. Make the models first:
#   python3 scripts/make-fingers-test.py target/models
#   UMBER_HIGHPOLY_FILE=$PWD/target/models/fingers-high.obj UMBER_MAPS_DIR=$PWD/target/maps \
#     BIN=target/release/umber scripts/capture.sh scripts/captures/bake-names.sh target/models/fingers-low.obj
# SHOT names the still of the Mesh maps panel; the baked maps are exported to UMBER_MAPS_DIR.
# Set BAKE_STEPS to a script of extra steps run once the first bake is in (options, a cage).
cmd() { key ctrl+k; pause 0.4; xdotool type --delay 25 "$1"; pause 0.6; key Return; pause 0.8; }
pause 2
cmd "UV workspace"
cmd "Bake from a high-poly model"
pause ${BAKE_WAIT:-12}
[ -n "${BAKE_STEPS:-}" ] && source "$BAKE_STEPS"
move 1420 700
for i in $(seq 1 15); do xdotool click 5; sleep 0.05; done
pause 0.5
move 1500 980
pause 0.5
shot ${SHOT:-bn-1-panel}
cmd "Export texture maps"
pause ${EXPORT_WAIT:-15}
