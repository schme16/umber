#!/bin/bash
# The look hand-off's stills: the sphere before and after Clear glass, Water and Frosted plastic,
# under the rig and under the forest environment. Each run writes transmission-sphere-1 (before)
# and transmission-sphere-2 (after) into target/looks/<starting point>-<rig or forest>/.
set -euo pipefail
cd "$(dirname "$0")/.."
for point in 0 1 2; do
    for light in rig forest; do
        out=target/looks/$point-$light
        env=""
        [ "$light" = forest ] && env=$PWD/assets/environments/forest.hdr
        UMBER_ENV_FILE=$env OUT=$out STARTING_POINT=$point BIN=target/release/umber scripts/capture.sh scripts/captures/transmission-sphere.sh > /dev/null
    done
done
