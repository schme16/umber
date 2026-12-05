#!/bin/bash
# The benchmark: a scripted session (open, look, paint at 2K and 4K, a smart material, Age and
# Wear, save, export) that writes how long each part took, then closes.
#
#   scripts/bench.sh [model] [out.json]
#
# Runs on the desktop's own display, since presenting through Xvfb stalls every frame for tens
# of milliseconds and the numbers would mostly be that. The window opens for about a minute;
# the benchmark feeds its own pointer events to the app, so the mouse is left alone.
# HIDDEN=1 runs it on Xvfb instead, where only the gpu_* numbers can be trusted.
# UMBER_BENCH_8K=1 runs the 4K steps at 8K (about 11 GB of video memory).
# UMBER_BENCH_UI=1 runs only the start and the panels (a few seconds), for the UI thread's cost.
#
# Release build, fresh preferences, output to target/bench/<date>.json unless given.
set -euo pipefail

if [ -n "${HIDDEN:-}" ] && [ -z "${UMBER_IN_XVFB:-}" ]; then
    export UMBER_IN_XVFB=1
    exec xvfb-run -a -s "-screen 0 1600x1000x24" "$0" "$@"
fi
cd "$(dirname "$0")/.."
MODEL=${1:-assets/practice/chest.glb}
OUT=${2:-target/bench/$(date +%Y%m%d-%H%M%S).json}
mkdir -p "$(dirname "$OUT")"
# A fresh cache too, so the starter materials are drawn from cold; WARM=1 keeps one in
# target/bench/cache between runs, for start-up as it is every time after the first.
if [ -n "${WARM:-}" ]; then CACHE=target/bench/cache; mkdir -p "$CACHE"; else CACHE=$(mktemp -d); fi
# Never leave Umber running: a time limit on the run, and killed if this script is stopped.
APP=""
trap '[ -n "$APP" ] && kill -9 "$APP" 2>/dev/null; true' EXIT INT TERM
UMBER_CACHE_DIR=$CACHE UMBER_CONFIG_DIR=$(mktemp -d) UMBER_RECOVERY_DIR=$(mktemp -d) UMBER_BENCH="$OUT" \
    timeout -k 5 "${LIMIT:-300}" "${BIN:-./target/release/umber}" "$MODEL" > "${OUT%.json}.log" 2>&1 &
APP=$!
wait "$APP" || true
APP=""
grep -m1 "GPU:" "${OUT%.json}.log" || true
[ -f "$OUT" ] && scripts/bench-table.py "$OUT"
grep -E "panicked|wgpu error" "${OUT%.json}.log" || true
