#!/bin/bash
# Build the release and install it for everyday use: the app in lutris-applications/umber, its
# icons beside it, a menu launcher, and .umber projects opening in it (glTF, OBJ and FBX models
# list it under Open with). scripts/appimage.sh makes a single file for other machines instead.
#
#   scripts/install.sh
#
# The launcher names its icon "umber" and the user's icon theme links to the files here, rather
# than pointing at a file path: GNOME keeps an icon it has loaded from a path and never notices
# the file changing, but it does reload icons from the theme when the theme changes.
set -euo pipefail
cd "$(dirname "$0")/.."

DEST=/mnt/109313D2109313D2/lutris-applications/umber
THEME=$HOME/.local/share/icons/hicolor
LAUNCHER=$HOME/.local/share/applications/umber.desktop

cargo build --release
mkdir -p "$DEST/icons"
# Copy then rename, so a running Umber keeps its own file.
cp target/release/umber "$DEST/umber.new"
mv -f "$DEST/umber.new" "$DEST/umber"
# The decal packs that come with Umber sit beside the program.
rm -rf "$DEST/decals"
cp -r assets/decals "$DEST/decals"
rm -rf "$DEST/environments"
cp -r assets/environments "$DEST/environments"
rm -rf "$DEST/practice"
cp -r assets/practice "$DEST/practice"

cp assets/icon/umber.svg "$DEST/icons/umber.svg"
mkdir -p "$THEME/scalable/apps"
ln -sfn "$DEST/icons/umber.svg" "$THEME/scalable/apps/umber.svg"
for s in 16 24 32 48 64 128 256 512; do
    # The small cut has a heavier stroke that still shows at taskbar sizes.
    src=assets/icon/umber.svg
    [ "$s" -le 32 ] && src=assets/icon/umber-small.svg
    rsvg-convert -w "$s" -h "$s" "$src" -o "$DEST/icons/umber-$s.png"
    mkdir -p "$THEME/${s}x${s}/apps"
    ln -sfn "$DEST/icons/umber-$s.png" "$THEME/${s}x${s}/apps/umber.png"
done
[ -f "$THEME/index.theme" ] || cp /usr/share/icons/hicolor/index.theme "$THEME/"

mkdir -p "$(dirname "$LAUNCHER")"
cat > "$LAUNCHER" <<EOF
[Desktop Entry]
Type=Application
Name=Umber
GenericName=Texture Painter
Comment=UV unwrapping and texture painting for game models
Exec="$DEST/umber" %f
Icon=umber
Terminal=false
StartupWMClass=umber
Categories=Graphics;3DGraphics;
Keywords=uv;unwrap;texture;paint;pbr;godot;
MimeType=application/x-umber;application/x-umber-material;model/gltf-binary;model/gltf+json;model/obj;application/x-tgif;model/x-fbx;model/stl;application/sla;model/x-ply;
EOF

# .umber projects as a file type of their own, opened by Umber; models offer it under Open with.
MIME=$HOME/.local/share/mime
mkdir -p "$MIME/packages"
cp scripts/umber-mime.xml "$MIME/packages/umber.xml"
update-mime-database "$MIME" 2>/dev/null || true
xdg-mime default umber.desktop application/x-umber 2>/dev/null || true

# Draw every material's ball on the shelf now, on a hidden display, so the first start after
# installing has them all at once. Without xvfb-run Umber draws them itself in the background.
if command -v xvfb-run >/dev/null; then
    echo "Drawing the material shelf..."
    UMBER_BAKE_SHELF=1 WGPU_BACKEND=vulkan timeout 600 xvfb-run -a -s "-screen 0 1280x800x24" "$DEST/umber" >/dev/null 2>&1 || echo "Couldn't draw the shelf ahead; Umber will draw it when it starts."
fi

# Tell the desktop the theme and the launcher changed.
touch "$THEME"
gtk-update-icon-cache -f -t "$THEME" >/dev/null 2>&1 || true
update-desktop-database "$(dirname "$LAUNCHER")" 2>/dev/null || true
echo "Installed $(git log --oneline -1 | cut -c1-8) to $DEST/umber"
