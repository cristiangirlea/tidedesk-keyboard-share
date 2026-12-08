# Changelog

All notable changes to this project are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- A Windows host says when it cannot wait for a saved guest to reconnect, for example because other programs hold every Keyboard Share port. Its window names each such guest, and the tray tooltip starts with "A saved guest cannot reconnect" until the guest can connect again.

### Changed

- The Mac app names the permission it needs as Device Control and Data Access (Accessibility on older Macs).
- The Microsoft Store package works after sign-in only: it has no sign-in service, driver installer or administrator prompt, and when you sign in it starts the host in the notification area if a paired computer reconnects to it on its own. The sign-in screen needs the full installer from the website, not published yet.
- Windows builds carry their own C runtime, so the installers need no separate Visual C++ runtime.
- Without the sign-in service, Settings says sign-in access needs the installer from the website.

### Fixed

- A Windows host sends right Shift as right Shift, and guests also read the code earlier hosts sent. On an Ubuntu guest, right Shift with a key typed the key alone.
- On Ubuntu, Keyboard Share starts at sign-in while login-screen access is on, so its panel icon is there after a restart. A computer that lost the icon gets it back after Keyboard Share is started once.
- A left click from the host no longer sometimes acts as a right click on a Mac guest, and a released Shift no longer carries into the next typed letter.
- A Mac guest that lacks the input permission, for example after an update, keeps trying to reconnect and says which permission to allow, instead of stopping at Disconnected. Once the permission is allowed it connects without a restart.
- A Mac guest whose saved host cannot be read says so before it asks to pair again.

## [0.3.12-preview.1] - 2026-12-05

Release for Windows and Ubuntu. The Mac packages follow once they are tested on a Mac; until then Macs stay on 0.3.10, which pairs with this release.

Known limitations: Ubuntu and Mac guests reconnect on their own only with a Windows host, and only at the address they paired at. A Windows guest uses its host at the sign-in screen, and reconnects on its own, only with sign-in access turned on, which needs the Microsoft Store package, not published yet. A Mac guest cannot be used at its login screen. A Mac host does not yet offer the Windows sign-in and Ubuntu login-screen support, automatic reconnect or Ctrl+Alt+M and Ctrl+Alt+0. The host itself works once someone is signed in on it.

### Added

- Ubuntu and Mac guests paired with a Windows host remember it and reconnect on their own after the host or the guest restarts or updates. Keyboard Share starts with the guest at sign-in, and its menu offers Stop reconnecting, Reconnect, Pair with a host and Forget.
- On Ubuntu, Keyboard Share keeps the desktop's permission to control input across reconnects, and asks GNOME to remember it for the next sign-in.
- An Ubuntu guest can let its paired Windows host type and move the mouse at the login screen, before anyone signs in. Access starts off, needs an administrator password, accepts only that host's certificate, and can be turned off again from the panel icon.

### Changed

- On Ubuntu and macOS, **Connect** in the panel and menu bar icon is now **Pair with a host…**.
- A Windows host keeps a guest's number when the guest starts to reconnect on its own, instead of giving it a new one.
- A Windows host replaces a guest's saved connection when the same computer pairs again, for example for the Ubuntu login screen, instead of keeping both.
- Pairing again with the same host from a new address no longer marks the Windows sign-in setting as out of date.
- Building the Microsoft Store package no longer needs a package version by hand: it comes from the app version, so 0.3.12 builds as 1.3.120.0. `-Rebuild` submits the same app version again, and `-PackageVersion` still sets one by hand.

### Fixed

- A Windows guest with sign-in access finds its host again when the router gives the host a new address. It asks the local network for the host that keeps its sign-in connection, connects only when the host's paired certificate matches, and keeps the new address without asking for administrator approval again. With a Windows host on this version, such a guest no longer needs a reserved address for the host in the router.
- Installed from the MSI, Windows Settings no longer offers sign-in access that ends in a "file not found" error. The option is greyed out and says it needs the Microsoft Store package, which includes the sign-in service.

## [0.3.11-preview.1] - 2026-12-01

Windows release. Ubuntu and macOS stay at 0.3.10 and pair with it.

Known limitations: Ubuntu and Mac guests, and Windows guests without sign-in access, reconnect by hand after the host or the guest restarts. Only Windows guests can be used before sign-in, and only with the Microsoft Store package. A Mac host does not yet offer the Windows sign-in support, automatic reconnect or Ctrl+Alt+M and Ctrl+Alt+0. The host itself works once someone is signed in on it.

### Added

- A Windows guest can let its paired host type and move the mouse at the Windows sign-in screen, before anyone signs in. Access starts off, needs administrator approval in Settings, accepts only the paired host's certificate, and can be turned off again. The Microsoft Store package includes the sign-in service and offers the USBip-win2 driver it uses.
- One Windows host serves several guests at once: Windows, Ubuntu and Mac guests each get a guest number and their own Ctrl+Alt+1–9 shortcut.
- Windows guests with sign-in access turned on reconnect on their own after a restart, a shutdown or an app update, also while other guests stay connected.
- Ctrl+Alt+M turns the mouse off or on for the guest you are controlling; while it is off the mouse stays on the host. The choice is saved per guest. Ctrl+Alt+0 returns control to the host.
- The host starts in the notification area when you sign in on Windows.
- Settings shows the app version.

### Changed

- New pairings share the keyboard and the mouse. The keyboard always moves with the guest shortcut.
- Ctrl+Alt+0 replaces F12 for returning control to the Windows host.
- The Store package opens its own firewall ports on private networks and keeps them across updates. Allow this LAN updates an existing rule instead of adding another.

### Fixed

- Updates no longer pause while the app or its sign-in service closes.
- The window opened from the notification area paints its dark background.
- Checkboxes and drop-down lists follow the dark theme.

## [0.3.10-preview.1] - 2026-11-30

### Changed

- Host local keyboard and mouse sharing on macOS (#12)
- Release Keyboard Share 0.3.10 preview 1 (#14)

## [0.3.9-preview.2] - 2026-11-28

### Changed

- Link all four 0.3.8 installers (#11)

## [0.3.8-preview.1] - 2026-11-28

### Added

- Add saved computers, configurable routing and stronger pairing (#10)

### Changed

- Publish the Keyboard Share privacy policy (#8)
- Keep routing status accurate when a receiver disconnects (#9)

## [0.3.7-preview.1] - 2026-11-28

### Changed

- Ship the Keyboard Share peripheral icon in all four previews (#7)

## [0.3.6-preview.1] - 2026-11-28

### Changed

- Operate Windows pairing with Tab and Space (#4)
- Build the Keyboard Share MSIX for Microsoft Store submissions (#5)
- Use the TideDesk desktop design for Windows Keyboard Share (#6)

## [0.3.5-preview.1] - 2026-11-28

### Changed

- Publish the Rust keyboard and mouse previews on the default branch (#1)
- Skip occupied Windows device shortcuts during pairing (#2)
- Release the Windows 0.3.5 preview (#3)

## [0.3.4-mac-preview.1] - 2026-11-28

Released as [macOS keyboard and mouse receiver preview](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.3.4-mac-preview.1).

## [0.3.4-linux-preview.2] - 2026-11-28

Released as [Ubuntu Wayland receiver preview 2](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.3.4-linux-preview.2).

## [0.3.4-linux-preview.1] - 2026-11-28

Released as [Ubuntu Wayland receiver testing preview](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.3.4-linux-preview.1).

## [0.3.4-preview.1] - 2026-11-28

Released as [Windows mouse delivery preview 0.3.4](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.3.4-preview.1).

## [0.3.3-preview.1] - 2026-11-28

Released as [Windows keyboard and mouse sharing 0.3.3 preview](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.3.3-preview.1).

## [0.2.1-preview.1] - 2026-11-28

Released as [Windows QUIC pairing preview 0.2.1](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.2.1-preview.1).

## [0.2.0-preview.1] - 2026-11-28

Released as [TideDesk Keyboard Share 0.2.0 preview 1 for Windows](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.2.0-preview.1).

## [0.1.0-preview.1] - 2026-11-28

Released as [TideDesk Keyboard Share 0.1.0 preview 1](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.1.0-preview.1).

[Unreleased]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.12-preview.1...HEAD
[0.3.12-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.11-preview.1...v0.3.12-preview.1
[0.3.11-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.10-preview.1...v0.3.11-preview.1
[0.3.10-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.9-preview.2...v0.3.10-preview.1
[0.3.9-preview.2]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.8-preview.1...v0.3.9-preview.2
[0.3.8-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.7-preview.1...v0.3.8-preview.1
[0.3.7-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.6-preview.1...v0.3.7-preview.1
[0.3.6-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.5-preview.1...v0.3.6-preview.1
[0.3.5-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.4-mac-preview.1...v0.3.5-preview.1
[0.3.4-mac-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.4-linux-preview.2...v0.3.4-mac-preview.1
[0.3.4-linux-preview.2]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.4-linux-preview.1...v0.3.4-linux-preview.2
[0.3.4-linux-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.4-preview.1...v0.3.4-linux-preview.1
[0.3.4-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.3.3-preview.1...v0.3.4-preview.1
[0.3.3-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.2.1-preview.1...v0.3.3-preview.1
[0.2.1-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.2.0-preview.1...v0.2.1-preview.1
[0.2.0-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/compare/v0.1.0-preview.1...v0.2.0-preview.1
[0.1.0-preview.1]: https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.1.0-preview.1
