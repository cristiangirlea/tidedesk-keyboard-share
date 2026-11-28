#!/bin/sh
# Build the Rust receiver on Ubuntu for the current Debian architecture.
set -eu
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
root="$stage/root"
cargo build --release --locked --package tidedesk-keyboard-share
cargo metadata --locked --format-version 1 > "$stage/metadata.json"
version=$(python3 -c 'import json,sys; print(next(p["version"] for p in json.load(open(sys.argv[1]))["packages"] if p["name"]=="tidedesk-keyboard-share"))' "$stage/metadata.json")
arch=$(dpkg --print-architecture)
install -d "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/doc/tidedesk-keyboard-share" "$root/usr/share/icons/hicolor/256x256/apps" dist
binary=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["target_directory"]+"/release/tidedesk-keyboard-share")' "$stage/metadata.json")
install -m 755 "$binary" "$root/usr/bin/tidedesk-keyboard-share"
install -m 644 assets/tidedesk-256.png "$root/usr/share/icons/hicolor/256x256/apps/tidedesk-keyboard-share.png"
install -m 644 LICENSE "$root/usr/share/doc/tidedesk-keyboard-share/copyright"
python3 - "$stage/metadata.json" "$root/usr/share/doc/tidedesk-keyboard-share/copyright" <<'PY'
import json, sys
from pathlib import Path
with open(sys.argv[2], "a") as notices:
    for pkg in sorted(json.load(open(sys.argv[1]))["packages"], key=lambda p: p["id"]):
        if not pkg["source"]:
            continue
        print(pkg["name"], pkg["version"], pkg["license"], file=notices)
        for item in sorted(Path(pkg["manifest_path"]).parent.iterdir()):
            if item.is_file() and item.name.upper().startswith(("COPYING", "LICENSE", "LICENCE", "NOTICE", "UNLICENSE")):
                print(item.read_text(errors="replace"), file=notices)
PY
cat > "$root/usr/share/applications/tidedesk-keyboard-share.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=TideDesk Keyboard Share
Comment=Receive a keyboard and mouse from a paired host
Exec=tidedesk-keyboard-share
Icon=tidedesk-keyboard-share
Terminal=false
Categories=Utility;
EOF
mkdir -p "$stage/debian"
printf 'Source: tidedesk-keyboard-share\n\nPackage: tidedesk-keyboard-share\nArchitecture: any\n' > "$stage/debian/control"
deps=$(cd "$stage" && dpkg-shlibdeps -O -e"$root/usr/bin/tidedesk-keyboard-share" | sed -n 's/^shlibs:Depends=//p')
test -n "$deps"
cat > "$root/DEBIAN/control" <<EOF
Package: tidedesk-keyboard-share
Version: $version~preview2
Architecture: $arch
Maintainer: TideDesk <support@tidedesk.app>
Depends: $deps, zenity, xdg-desktop-portal
Description: Receive a paired computer's keyboard and mouse on the local network
EOF
dpkg-deb --root-owner-group --build "$root" "dist/tidedesk-keyboard-share_${version}~preview2_${arch}.deb"
