#!/bin/sh
# Run from the project root. Build the preview app and launchers first.
set -eu
name='TideDesk Keyboard Share'
stage=$(mktemp -d)
case "$1" in
linux)
    root="$stage/root"
    target="$root/opt/tidedesk-keyboard-share"
    mkdir -p "$target" "$root/DEBIAN" "$root/usr/share/applications" "$root/usr/share/icons/hicolor/256x256/apps"
    tar xzf dist/TideDesk-Keyboard-Share-Linux-x86_64-preview.tar.gz --strip-components=1 -C "$target"
    cp build/unix/jars/keyboard-share.jar "$target/lib/app/keyboard-share.jar"
    cp assets/tidedesk-256.png "$root/usr/share/icons/hicolor/256x256/apps/tidedesk-keyboard-share.png"
    cat > "$root/DEBIAN/control" <<'EOF'
Package: tidedesk-keyboard-share
Version: 0.1.0
Architecture: amd64
Maintainer: TideDesk <support@tidedesk.app>
Section: utils
Priority: optional
Depends: libc6 (>= 2.39), libstdc++6, libgcc-s1, libx11-6, libxext6, libxi6, libxrender1, libxtst6, libfontconfig1, libfreetype6, zlib1g, python3-gi, libharfbuzz0b, fonts-dejavu-core, libjpeg8, libgif7, liblcms2-2, libpng16-16t64, libxrandr2, libxinerama1
Recommends: xdg-desktop-portal
Description: Share a keyboard between paired computers on a local network
EOF
    cat > "$root/usr/share/applications/tidedesk-keyboard-share.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=TideDesk Keyboard Share
Exec="/opt/tidedesk-keyboard-share/bin/TideDesk Keyboard Share"
Icon=tidedesk-keyboard-share
Terminal=false
Categories=Utility;
EOF
    package=dist/tidedesk-keyboard-share_0.1.0_amd64.deb
    dpkg-deb -Zgzip --root-owner-group --build "$root" "$package"
    dpkg-deb -x "$package" "$stage/test"
    "$stage/test/opt/tidedesk-keyboard-share/lib/runtime/bin/java" -Djdk.lang.processReaperUseDefaultStackSize=true -Djava.awt.headless=true -cp "$stage/test/opt/tidedesk-keyboard-share/lib/app/keyboard-share.jar:build/unix/tests" LinkTest
    ;;
mac)
    arch=$2
    runtime=$3
    builder=$4
    app="$stage/root/$name.app/Contents"
    mkdir -p "$app/MacOS" "$app/Resources" "$app/PlugIns/Runtime.jre"
    tar xzf "$runtime" --strip-components=1 -C "$app/PlugIns/Runtime.jre"
    test -x "$app/PlugIns/Runtime.jre/Contents/Home/bin/keytool"
    install -m 755 "build/mac-launcher-$arch" "$app/MacOS/KeyboardShare"
    cp build/unix/jars/keyboard-share.jar "$app/Resources/"
    cat > "$app/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.tidedesk.keyboardshare</string>
<key>CFBundleName</key><string>TideDesk Keyboard Share</string>
<key>CFBundleExecutable</key><string>KeyboardShare</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>NSLocalNetworkUsageDescription</key><string>Connect to the computer you pair for keyboard sharing.</string>
<key>NSAccessibilityUsageDescription</key><string>Type keys received from the computer you pair.</string>
</dict></plist>
EOF
    package="dist/TideDesk-Keyboard-Share-macOS-$arch-0.1.0.pkg"
    "$builder" build "$stage/root" "$package" --identifier app.tidedesk.keyboardshare --version 0.1.0 --install-location /Applications --ownership recommended
    "$builder" extract "$package" "$stage/test" >/dev/null
    restored="$stage/test/$name.app/Contents"
    cmp "$app/Resources/keyboard-share.jar" "$restored/Resources/keyboard-share.jar"
    for binary in MacOS/KeyboardShare PlugIns/Runtime.jre/Contents/Home/bin/java PlugIns/Runtime.jre/Contents/Home/bin/keytool; do
        test -x "$restored/$binary"
        file "$restored/$binary"
    done
    ;;
*) exit 2 ;;
esac
