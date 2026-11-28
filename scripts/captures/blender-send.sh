# Send to Umber from Blender: a crate opens in Umber, gets painted, is sent again bigger (the paint
# follows it), then saved to the same file without a send, so Umber offers "Model changed: Update?".
# Install the add-on into a scratch Blender profile first (see tools/blender/README.md):
#   export BLENDER=/path/to/blender BLENDER_USER_RESOURCES=$(mktemp -d)
#   (cd tools/blender/umber_bridge && zip -q ../umber_bridge.zip __init__.py blender_manifest.toml LICENSE)
#   (cd tools/blender && $BLENDER --command extension install-file -r user_default --enable umber_bridge.zip)
#   UMBER_CONFIG_DIR=$(mktemp -d) BIN=target/release/umber scripts/capture.sh scripts/captures/blender-send.sh
# Stills: b3-updated, b4-banner, b5-after-banner; video: send-to-umber.
blend() { "$BLENDER" -b --python scripts/captures/blender-send.py -- "$@" > /dev/null 2>&1; }
pause 2
rm -f /tmp/umber-bridge/Crate.glb
record send-to-umber
pause 2
blend 1.0
pause 3
click_text "Got it"      # the first-run tip
pause 1
drag 600 500 850 560 30
drag 650 620 800 420 30
pause 2
blend 1.7
pause 9
shot b3-updated
blend 1.0 export-only
pause 4
shot b4-banner
pause 1
click 751 904      # Update
pause 5
shot b5-after-banner
stop_record
