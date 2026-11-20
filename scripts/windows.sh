#!/bin/bash
# Build Umber for Windows from here, as one .exe with nothing to install beside it:
#
#   scripts/windows.sh        # writes target/Umber-windows-x86_64.exe
#
# Needs rustup's x86_64-pc-windows-gnu target and MinGW (x86_64-w64-mingw32-g++); the C++
# runtime goes inside the .exe (see .cargo/config.toml). It runs under Wine on this machine
# too: WINEPREFIX=... wine target/Umber-windows-x86_64.exe
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --target x86_64-pc-windows-gnu
cp target/x86_64-pc-windows-gnu/release/umber.exe target/Umber-windows-x86_64.exe
echo "Built target/Umber-windows-x86_64.exe ($(du -h target/Umber-windows-x86_64.exe | cut -f1))"
