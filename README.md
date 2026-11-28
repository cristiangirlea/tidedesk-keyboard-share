# TideDesk Keyboard Share

Use one keyboard on computers connected to the same local network. Leave the keyboard plugged into or paired with the sender and choose which computer receives your typing. Connections go directly between the two computers using TLS.

[Download the preview for Windows, Ubuntu, or macOS](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.1.0-preview.1). The installers include Java. Choose the arm64 package for an Apple silicon Mac or amd64 for an Intel Mac.

## Windows keyboard and mouse sharing

[Download the native Rust preview for Windows x64](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.2.1-preview.1). Install it on both PCs and open **TideDesk Keyboard Share (Rust preview)**.

1. On the computer you want to control, choose **Make this PC visible**.
2. On the computer with the keyboard or mouse, choose **Search nearby**, select the receiver, and choose **Keyboard**, **Mouse**, or both. Click **Pair selected PC**.
3. Check that both screens show the same six digits and intended devices. Click **Codes match** on both screens. Choose **Stop** if anything differs.
4. Choose **Start sharing** on the sender. Type with its window focused or move and click inside the mouse area. The area maps to the receiver’s desktop. F12, leaving the window, or **Return to this PC** gives control back. Choose **Stop** to disconnect.

Visibility lasts two minutes. Each new connection needs fresh approval. Discovery uses IPv4 UDP broadcast on port 48371. Pairing and input use an encrypted QUIC stream on UDP port 48372. Search sends a UDP discovery request and visible receivers reply. Both computers need this QUIC version. If Windows blocks inbound connections, **Allow this LAN...** offers an administrator-approved rule scoped to this executable, these two UDP ports, the default LAN address, and its subnet. Use a trusted LAN that allows communication between clients. Windows Firewall, guest Wi-Fi isolation, or a VPN can prevent discovery. The physical devices may connect to the sender over USB or Bluetooth.

On Windows, run `cargo test --locked` and `cargo build --release --locked`. Run `./packaging/native-windows.ps1` with WiX 3 on PATH to build the MSI. With pywin32 installed, `python tests/windows_pair.py` exercises the installed app on an isolated Windows desktop.

## Invitation-based Java preview

1. Open the app on both computers. On the receiving computer, choose **Receive on this computer** and select its LAN address.
2. Copy the five-minute invitation and transfer it privately to the sender. Anyone with an unused invitation and network access to the receiver can use it.
3. On the sender, choose **Use an invitation**, paste it, and select **Type on the other computer**. The receiving computer sends input to its focused application.
4. Press **F12** or leave the sending window to return to local typing. Select **Type on the other computer** to resume.

These are unsigned preview builds. The Ubuntu 24.04 x64 package has been tested on X11. Physical two-computer Windows typing, Wayland desktop input, and macOS installation and Accessibility permissions still need verification.

Need to see the remote screen as well? [TideDesk remote access](https://tidedesk.app/) supports screen sharing and remote control.

## Build and test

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
