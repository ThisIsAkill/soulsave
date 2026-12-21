#!/bin/sh
# Build SoulSave.app (macOS) from the release binary.
#   tools/make_mac_app.sh            -> target/SoulSave.app
#   tools/make_mac_app.sh --install  -> also copies it to /Applications
set -eu
cd "$(dirname "$0")/.."
cargo build --release
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP=target/SoulSave.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/soulsave "$APP/Contents/MacOS/soulsave"

# Icon: a simple generated one (no external assets needed).
if [ -f assets/icon.png ] && command -v iconutil >/dev/null; then
    SET=target/SoulSave.iconset
    rm -rf "$SET"; mkdir -p "$SET"
    for s in 16 32 128 256 512; do
        sips -z $s $s assets/icon.png --out "$SET/icon_${s}x${s}.png" >/dev/null
        d=$((s * 2))
        sips -z $d $d assets/icon.png --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
    done
    iconutil -c icns "$SET" -o "$APP/Contents/Resources/SoulSave.icns"
    rm -rf "$SET"
fi

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>SoulSave</string>
    <key>CFBundleDisplayName</key><string>SoulSave</string>
    <key>CFBundleIdentifier</key><string>io.github.soulsave</string>
    <key>CFBundleExecutable</key><string>soulsave</string>
    <key>CFBundleIconFile</key><string>SoulSave</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
# Ad-hoc signature so Apple Silicon Macs will run it.
codesign --force --deep --sign - "$APP"
echo "Built $APP"

if [ "${1:-}" = "--install" ]; then
    rm -rf /Applications/SoulSave.app
    cp -R "$APP" /Applications/SoulSave.app
    echo "Installed /Applications/SoulSave.app"
fi
