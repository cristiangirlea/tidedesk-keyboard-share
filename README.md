# TideDesk Keyboard Share

[Changelog](CHANGELOG.md)

Use one keyboard on computers connected to the same local network. Leave the keyboard plugged into or paired with the sender and choose which computer receives your typing. Connections go directly between the two computers using TLS.

![Windows Connect screen with keyboard and mouse selection](docs/screenshots/windows-connect.png)

[See the Windows hosting screen](docs/screenshots/windows-host.png)

## Rust preview downloads

| Computer | Package | Supported role |
| --- | --- | --- |
| Windows x64 | [Windows MSI](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/download/v0.3.12-preview.1/TideDesk-Keyboard-Share-Windows-x64-0.3.12-preview.1.msi) | Host or receiver |
| Ubuntu Wayland amd64 | [Ubuntu Debian package](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/download/v0.3.12-preview.1/tidedesk-keyboard-share_0.3.12.preview1_amd64.deb) | Receiver |
| Mac with Apple silicon | [macOS arm64 installer 0.3.10](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/download/v0.3.10-preview.1/TideDesk-Keyboard-Share-macOS-arm64-0.3.10-preview.1.pkg) | Host or receiver; 0.3.12 follows once tested |
| Mac with Intel | [macOS amd64 installer 0.3.10](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/download/v0.3.10-preview.1/TideDesk-Keyboard-Share-macOS-amd64-0.3.10-preview.1.pkg) | Host or receiver, not yet tested on an Intel Mac |

Preview 0.3.12 lets Ubuntu guests reconnect to a Windows host on their own and lets a Windows host type at the Ubuntu login screen. The Mac packages stay at 0.3.10 until 0.3.12 has been tested on a Mac; 0.3.10 pairs with a 0.3.12 host but does not reconnect on its own. The Intel Mac package is cross-built and checked on Apple silicon; it has not been run on an Intel Mac. Using a paired host at the Windows sign-in screen needs the full installer from the website, which is not published yet. It includes the sign-in service and offers the USBip-win2 driver it uses. Using a Windows host at the Ubuntu login screen needs the Debian package, which installs the login-screen service turned off. The MSI, the Microsoft Store package (coming) and the other installers work after sign-in.

## Status

**Works now (tested on real computers)**
- A Windows host shares its keyboard and mouse with Windows, Ubuntu and Mac guests, each on its own Ctrl+Alt+1–9 shortcut; Ctrl+Alt+0 returns to the host (tested on 0.3.11; on 0.3.12 with an Ubuntu guest).
- An Ubuntu guest's login-screen service reconnects to its Windows host on its own after the service or the computer restarts.
- A Windows host types at the Ubuntu login screen, after a logout or a restart.
- A Windows guest at the Windows sign-in screen, which reconnects on its own and finds a host whose address changed (tested on 0.3.11 test builds). It needs the full installer from the website, not published yet.
- A Mac host (0.3.10) shares its keyboard and mouse with a guest that pairs each time.

**Works, not yet tested on real computers**
- The Ubuntu desktop app reconnecting on its own after it or the host restarts.
- A 0.3.10 Mac guest pairing with a 0.3.12 Windows host.
- Mac guests reconnecting on their own: in the code, packages follow once tested on a Mac.
- Without the sign-in service (the MSI, the Microsoft Store package), Settings greys out sign-in access and points to the installer from the website.

**Not yet**
- Ubuntu as a host, before or after login.
- A Windows or Mac host before someone signs in on it.
- A Mac guest at its login screen.
- The disk-encryption password asked before the Ubuntu login screen: type it on that computer.

**In development**
- [Right Shift does nothing on an Ubuntu guest](https://github.com/cristiangirlea/tidedesk-keyboard-share/issues/30).
- [The Ubuntu panel icon is missing after a restart when only login-screen access is on](https://github.com/cristiangirlea/tidedesk-keyboard-share/issues/32).
- [Ubuntu as a host, also before anyone logs in](https://github.com/cristiangirlea/tidedesk-keyboard-share/issues/31).

The [open issues](https://github.com/cristiangirlea/tidedesk-keyboard-share/issues) list the rest. The setup guide has the full table of [what works where](docs/setup.md#what-works-where-0312).

**[Setup guide for Windows, Ubuntu and macOS](docs/setup.md)**: what to install and allow on each system, what works where, the known limitations, and prompts for an AI assistant to check a setup.

On Ubuntu and macOS, choose the devices to receive and grant the operating system permission. Choose **Host a device** on Windows, search on the receiver, and compare the code on both computers. Choose **Disconnect** on the receiver to end sharing. These Mac preview installers are unsigned and unnotarized.

Build the Rust Debian package on Ubuntu with Rust, Python 3, dpkg-dev and `sh packaging/native-linux.sh`. Build either Mac package with Rust, Xcode, Python 3, the appropriate Rust target and `sh packaging/native-macos.sh arm64` or `sh packaging/native-macos.sh amd64`.

[Download the earlier Java preview for Windows, Ubuntu, or macOS](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.1.0-preview.1). The installers include Java. Choose the arm64 package for an Apple silicon Mac or amd64 for an Intel Mac.

## Build and test the Rust preview

Run `cargo test --workspace --locked`. On Windows, build the MSI with `./packaging/native-windows.ps1 -WixBin <WiX-3-bin-directory>`. The cross-platform build commands are listed with the downloads above.

### Build a Microsoft Store submission package

On Windows x64, install the Windows SDK with MakeAppx. Run the following in PowerShell, setting the identity, publisher and publisher display name to the values assigned to **Keyboard Share** in Partner Center.

```powershell
./packaging/native-msix.ps1 -Store -IdentityName $identity -Publisher $publisher -PublisherDisplayName $displayName
```

`-Store` builds the package for use after sign-in: it leaves out the sign-in service, the USBip-win2 driver installer and the service and elevation capabilities, and its startup task only starts the host. `./tests/store_manifest.ps1` checks that manifest. Without `-Store` the script builds the full package with the sign-in service, for local testing.

The package version comes from the app version in `Cargo.toml`: X.Y.Z becomes (X+1).Y.(Z×10).0, so 0.3.12 is 1.3.120.0. To submit the same app version again, add `-Rebuild 1` (up to 9), which gives 1.3.121.0. `-PackageVersion` sets a version by hand instead. `./tests/store_version.ps1` checks the mapping.

The script writes an unsigned MSIX to `dist/` and runs the SDK's manifest validation. The MSI remains the downloadable Windows preview. Both packages include the same x64 executable and dependency notices. Windows builds link the C runtime statically (`.cargo/config.toml`), so neither package needs a separate runtime, and the script stops if a built program still needs one.

## Embed input sharing in another application

The `tidedesk-input-share` Rust crate in `crates/tidedesk-input-share` provides LAN discovery, QUIC pairing, capability checks and keyboard/mouse event delivery. Depend on it by path from this checkout. Run `search`, `host` and `connect` on worker threads. Present the matching-code decision to both users before accepting input. Receivers can use `windows::WindowsOutput` on Windows or implement the `Output` trait themselves. The desktop application owns the windows, routing shortcuts and installer. Build the library alone with `cargo build -p tidedesk-input-share`.

## Mac host preview (0.3.9)

Choose **Share from this Mac** on the Mac with your keyboard and mouse. Enable TideDesk Keyboard Share under **System Settings → Privacy & Security → Device Control and Data Access** (**Accessibility** on older Macs). Choose **Pair a computer** and search for the Mac in the Windows receiver. Compare all three groups of the code on both screens and approve the selected input devices.

In **Computer settings**, select a paired PC, choose Keyboard, Mouse, or both, then save a **Control+Option+number** shortcut. The same shortcut switches back. **F12** returns control to the Mac even in mouse-only mode. **Forget** deletes the saved preferences and disconnects that computer. Choose **Receive on this Mac** to use the Mac as a receiver instead.

On macOS, run the capture policy test with `clang -fobjc-arc -Wall -Werror tests/macos_host.m -framework AppKit -framework Carbon -framework ApplicationServices -o /tmp/tks-host-test && /tmp/tks-host-test`. It exercises keyboard-only, mouse-only, combined input, local pass-through and F12 using controlled events.

## Windows settings

In the Windows app, open **Settings** on the host and select a paired computer. Assign a shortcut from Ctrl+Alt+1 through Ctrl+Alt+9 and choose whether the mouse goes along, then select **Save settings**. The keyboard always moves with the shortcut. **Ctrl+Alt+M** turns the mouse on or off for the computer you are controlling; while it is off, the mouse stays on the host. **Ctrl+Alt+0** always returns control to the host.

Saved preferences identify a computer by its guest number and displayed name. From 0.3.12, a guest that reconnects on its own (see [What works where](docs/setup.md#what-works-where-0312)) needs no new code comparison; other guests pair again and compare codes. Settings can enable only the devices approved when the guest paired. **Forget** removes the saved profile and disconnects that computer if it is online.

Version 0.3.8 changed the pairing protocol: use 0.3.8 or later on every computer in a session, and update both ends before pairing.

## Share from a Windows host

1. On the PC with the keyboard and mouse, choose **Host a device**. The host is visible for two minutes.
2. On the laptop, choose **Search hosts**, select your PC and the input devices you want to receive, then click **Pair selected PC**.
3. Compare the device choices and three groups of four letters or digits on both screens. Click **Codes match** on each.
4. On the host, press **Ctrl+Alt+1** to route input even with another app in front. Repeat the shortcut or press **Ctrl+Alt+0** to return locally. In the development build, choose **Host a device** again to add another receiver. Updated receivers keep their guest number when both apps restart. Right-click the Windows tray icon or open the Mac menu bar icon to select a connected guest. You can assign shortcuts 1–9 or leave a guest without a shortcut.
5. **Stop** disconnects all connections on the host. If inbound discovery is blocked, **Allow this LAN** on the host requests a Windows firewall rule for the installed executable and local subnet, UDP 48371–48375.

The host shows median and 95th-percentile acknowledgement times in milliseconds over 32 round trips, including heartbeats and groups of input events. These measure the round trip to the receiver application. Display and peripheral latency are outside that measurement.

## Invitation-based Java preview

1. Open the app on both computers. On the receiving computer, choose **Receive on this computer** and select its LAN address.
2. Copy the five-minute invitation and transfer it privately to the sender. Anyone with an unused invitation and network access to the receiver can use it.
3. On the sender, choose **Use an invitation**, paste it, and select **Type on the other computer**. The receiving computer sends input to its focused application.
4. Press **F12** or leave the sending window to return to local typing. Select **Type on the other computer** to resume.

These are unsigned preview builds. The Ubuntu 24.04 x64 package has been tested on X11. Physical two-computer Windows typing, Wayland desktop input, and macOS installation and the Device Control and Data Access (Accessibility) permission still need verification.

Need to see the remote screen as well? [TideDesk remote access](https://tidedesk.app/) supports screen sharing and remote control.

## Build and test the earlier Java preview

Use a full JDK 21 with jpackage. The build scripts compile the app, run the pairing and input-protocol tests, and package the runtime.

- **Windows x64** — Run `./build.ps1 -Installer` in PowerShell with WiX 3.14 on PATH to build the MSI.
- **Ubuntu 24.04 x64** — Run `sh build-unix.sh`, then `sh packaging/installers.sh linux` to build the Debian package.
- **macOS** — On a Mac, `sh build-unix.sh` builds an app image for its architecture. To build the preview PKGs on Linux, run the Unix build first. For each Go architecture (arm64 or amd64), cross-compile the launcher and package it with the matching Temurin 21 macOS JRE tarball and the macospkg CLI (v0.7.3). Verify the JRE archive against the provider's checksum before use.

~~~sh
arch=arm64
GOOS=darwin GOARCH="$arch" CGO_ENABLED=0 go build -trimpath -ldflags '-s -w' -o "build/mac-launcher-$arch" packaging/mac-launcher.go
sh packaging/installers.sh mac "$arch" /path/to/matching-macos-jre.tar.gz /path/to/macospkg
~~~

## License

Keyboard Share source code is available under the [MIT License](LICENSE). Bundled runtimes and their third-party components carry their own licenses.
