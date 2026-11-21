#!/bin/bash
# Build Umber for Windows from here, as one .exe with nothing to install beside it (and a zip
# of it with the decal packs that come with Umber):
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
# And a zip with the decal packs that come with Umber beside it, for handing out.
rm -rf target/windows && mkdir -p target/windows
cp target/Umber-windows-x86_64.exe target/windows/Umber.exe
cp -r assets/decals target/windows/decals
cp -r assets/environments target/windows/environments
cp -r assets/practice target/windows/practice
(cd target/windows && python3 -m zipfile -c ../Umber-windows-x86_64.zip Umber.exe decals environments practice)
echo "Built target/Umber-windows-x86_64.zip ($(du -h target/Umber-windows-x86_64.zip | cut -f1)), the .exe with its decals"
