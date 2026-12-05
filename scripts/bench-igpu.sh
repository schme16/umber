#!/bin/bash
# Run scripts/bench.sh on the Raphael iGPU (RADV) inside a headless gnome-shell Wayland session.
# Xvfb has no DRI3, which RADV needs to present, so Wayland it is. The shell gets Mesa's EGL only,
# so it composites on the AMD side and can import what Umber draws there.
# The virtual monitor runs at 165 Hz like the desktop's; at its default 60 every frame waits ~17 ms.
#   scripts/bench-igpu.sh [out.json]
set -u
# A runtime folder of its own, with a short path (Wayland socket paths are capped at 108 bytes).
R=$(mktemp -d /tmp/umber-wl.XXXX)
OUT=${1:-target/bench/raphael.json}
cd "$(dirname "$0")/.."
env -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR=$R dbus-run-session -- bash -c '
  __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json gnome-shell --headless --wayland --wayland-display=ub --virtual-monitor 1600x1000@165 --no-x11 > '$R'/shell.log 2>&1 &
  S=$!
  for i in $(seq 50); do [ -S '$R'/ub ] && break; sleep 0.2; done
  WAYLAND_DISPLAY=ub VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/radeon_icd.json WGPU_BACKEND=vulkan scripts/bench.sh assets/practice/chest.glb '"$OUT"'
  kill $S; wait $S 2>/dev/null'
rm -rf "$R"
