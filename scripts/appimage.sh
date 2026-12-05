#!/bin/bash
# Build Umber as one AppImage file that runs on other Linux machines without installing:
#
#   scripts/appimage.sh            # writes target/Umber-x86_64.AppImage
#
# It carries the app, its icon and launcher. Graphics drivers, Vulkan, X11 and Wayland come from
# the machine it runs on (as they must), so it needs a glibc at least as new as this one's.
set -euo pipefail
cd "$(dirname "$0")/.."

TOOL=${APPIMAGETOOL:-/mnt/109313D2109313D2/lutris-applications/appimagetool/appimagetool-1.9.1-x86_64.AppImage}
DIR=target/AppDir
OUT=target/Umber-x86_64.AppImage

cargo build --release
rm -rf "$DIR"
mkdir -p "$DIR/usr/bin" "$DIR/usr/share/applications" "$DIR/usr/share/icons/hicolor/256x256/apps" "$DIR/usr/share/mime/packages"
cp target/release/umber "$DIR/usr/bin/umber"
# The decal packs that come with Umber sit beside the program.
cp -r assets/decals "$DIR/usr/bin/decals"
cp -r assets/environments "$DIR/usr/bin/environments"
cp -r assets/practice "$DIR/usr/bin/practice"
rsvg-convert -w 256 -h 256 assets/icon/umber.svg -o "$DIR/usr/share/icons/hicolor/256x256/apps/umber.png"
cp "$DIR/usr/share/icons/hicolor/256x256/apps/umber.png" "$DIR/umber.png"
cp scripts/umber-mime.xml "$DIR/usr/share/mime/packages/umber.xml"
cat > "$DIR/umber.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Umber
GenericName=Texture Painter
Comment=UV unwrapping and texture painting for game models
Exec=umber %f
Icon=umber
Terminal=false
StartupWMClass=umber
Categories=Graphics;3DGraphics;
Keywords=uv;unwrap;texture;paint;pbr;godot;
MimeType=application/x-umber;application/x-umber-material;model/gltf-binary;model/gltf+json;model/obj;application/x-tgif;model/x-fbx;model/stl;application/sla;model/x-ply;
DESKTOP
cp "$DIR/umber.desktop" "$DIR/usr/share/applications/umber.desktop"
cat > "$DIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/umber" "$@"
APPRUN
chmod +x "$DIR/AppRun"
ARCH=x86_64 "$TOOL" --appimage-extract-and-run --no-appstream "$DIR" "$OUT" >/dev/null
echo "Built $OUT ($(du -h "$OUT" | cut -f1))"
