# TideDesk Keyboard Share

Use one keyboard on computers connected to the same local network. Leave the keyboard plugged into or paired with the sender and choose which computer receives your typing. Connections go directly between the two computers using TLS.

[Download the preview for Windows, Ubuntu, or macOS](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.1.0-preview.1). The installers include Java. Choose the arm64 package for an Apple silicon Mac or amd64 for an Intel Mac.

## Share your keyboard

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
