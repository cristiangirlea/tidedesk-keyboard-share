#!/bin/sh
# Build the Rust receiver on Ubuntu for the current Debian architecture.
set -eu
# Files written below land under /usr as root's; never group- or world-writable.
umask 022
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
python3 packaging/dependency-notices.py "$stage/metadata.json" "$root/usr/share/doc/tidedesk-keyboard-share/copyright"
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
# The login-screen service: off until an administrator allows a host.
install -d "$root/usr/lib/systemd/system" "$root/usr/share/polkit-1/actions"
cat > "$root/usr/lib/systemd/system/tidedesk-keyboard-share-login.service" <<'UNIT'
[Unit]
Description=TideDesk Keyboard Share at the login screen
ConditionPathExists=/etc/tidedesk-keyboard-share/allowed-host
Wants=network-online.target
After=network-online.target

[Service]
ExecStart=/usr/bin/tidedesk-keyboard-share login-service
Restart=always
RestartSec=5
NoNewPrivileges=yes
CapabilityBoundingSet=
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
DevicePolicy=closed
DeviceAllow=/dev/uinput rw
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_INET AF_UNIX
RestrictNamespaces=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native

[Install]
WantedBy=multi-user.target
UNIT
cat > "$root/usr/share/polkit-1/actions/app.tidedesk.keyboard-share.policy" <<'POLICY'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE policyconfig PUBLIC "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
<policyconfig>
  <action id="app.tidedesk.keyboard-share.login">
    <description>Change who can type at the login screen</description>
    <message>Authentication is required to change which paired host can type at this computer's login screen</message>
    <defaults>
      <allow_any>auth_admin</allow_any>
      <allow_inactive>auth_admin</allow_inactive>
      <allow_active>auth_admin</allow_active>
    </defaults>
    <annotate key="org.freedesktop.policykit.exec.path">/usr/bin/tidedesk-keyboard-share</annotate>
  </action>
</policyconfig>
POLICY
cat > "$root/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = configure ]; then
    /usr/bin/tidedesk-keyboard-share login-identity
    if [ -d /run/systemd/system ]; then
        systemctl daemon-reload || true
        systemctl try-restart tidedesk-keyboard-share-login.service || true
    fi
fi
SCRIPT
cat > "$root/DEBIAN/prerm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = remove ] && [ -d /run/systemd/system ]; then
    systemctl disable --now tidedesk-keyboard-share-login.service || true
fi
SCRIPT
cat > "$root/DEBIAN/postrm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = purge ]; then
    rm -rf /var/lib/tidedesk-keyboard-share /etc/tidedesk-keyboard-share
fi
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
SCRIPT
chmod 755 "$root/DEBIAN/postinst" "$root/DEBIAN/prerm" "$root/DEBIAN/postrm"
mkdir -p "$stage/debian"
printf 'Source: tidedesk-keyboard-share\n\nPackage: tidedesk-keyboard-share\nArchitecture: any\n' > "$stage/debian/control"
deps=$(cd "$stage" && dpkg-shlibdeps -O -e"$root/usr/bin/tidedesk-keyboard-share" | sed -n 's/^shlibs:Depends=//p')
test -n "$deps"
cat > "$root/DEBIAN/control" <<EOF
Package: tidedesk-keyboard-share
Version: $version~preview1
Architecture: $arch
Maintainer: TideDesk <support@tidedesk.app>
Depends: $deps, zenity, xdg-desktop-portal, pkexec | policykit-1
Description: Receive a paired computer's keyboard and mouse on the local network
EOF
dpkg-deb --root-owner-group --build "$root" "dist/tidedesk-keyboard-share_${version}~preview1_${arch}.deb"
