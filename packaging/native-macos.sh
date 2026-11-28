#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
    arm64) target=aarch64-apple-darwin ;;
    amd64) target=x86_64-apple-darwin ;;
    *) echo "Usage: $0 arm64|amd64" >&2; exit 2 ;;
esac
arch=$1
export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --release --locked --target "$target" --package tidedesk-keyboard-share
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cargo metadata --format-version 1 --locked > "$stage/metadata.json"
getmeta() { python3 -c "$1" "$stage/metadata.json"; }
version=$(getmeta 'import json,sys;print(next(p["version"] for p in json.load(open(sys.argv[1]))["packages"] if p["name"]=="tidedesk-keyboard-share"))')
targetdir=$(getmeta 'import json,sys;print(json.load(open(sys.argv[1]))["target_directory"])')
app="$stage/root/TideDesk Keyboard Share.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$stage/AppIcon.iconset" dist
install -m 755 "$targetdir/$target/release/tidedesk-keyboard-share" "$app/Contents/MacOS/TideDeskKeyboardShare"
for n in 16 32 128 256 512; do
    sips -z "$n" "$n" assets/keyboard-share-1024.png --out "$stage/AppIcon.iconset/icon_${n}x${n}.png" >/dev/null
    if [ "$n" -le 512 ]; then
        double=$((n*2))
        sips -z "$double" "$double" assets/keyboard-share-1024.png --out "$stage/AppIcon.iconset/icon_${n}x${n}@2x.png" >/dev/null
    fi
done
iconutil -c icns "$stage/AppIcon.iconset" -o "$app/Contents/Resources/AppIcon.icns"
cp LICENSE "$app/Contents/Resources/LICENSES.txt"
python3 packaging/dependency-notices.py "$stage/metadata.json" "$app/Contents/Resources/LICENSES.txt"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.tidedesk.keyboardshare.native</string>
<key>CFBundleName</key><string>TideDesk Keyboard Share</string>
<key>CFBundleExecutable</key><string>TideDeskKeyboardShare</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
<key>NSLocalNetworkUsageDescription</key><string>Find and pair with your keyboard and mouse host on this network.</string>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
pkg="dist/TideDesk-Keyboard-Share-macOS-$arch-$version-preview.1.pkg"
pkgbuild --root "$stage/root" --install-location /Applications --identifier app.tidedesk.keyboardshare.native.pkg --version "$version" "$pkg"
pkgutil --expand-full "$pkg" "$stage/check"
test -x "$stage/check/Payload/TideDesk Keyboard Share.app/Contents/MacOS/TideDeskKeyboardShare"
codesign --verify --strict "$stage/check/Payload/TideDesk Keyboard Share.app"
file "$stage/check/Payload/TideDesk Keyboard Share.app/Contents/MacOS/TideDeskKeyboardShare"
