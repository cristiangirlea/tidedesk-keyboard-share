# Setting up Keyboard Share

Keyboard Share sends one computer's keyboard and mouse (the **host**) to other computers on the same local network (the **guests**). This guide covers every system: what to install, which permissions to allow, and what does not work yet. Each section ends with a prompt you can paste into an AI coding assistant to have it check the setup with you.

## Before you start

- All computers must be on the same local network. Wi-Fi and Ethernet both work.
- Mark the network as **private** on Windows (Settings → Network & internet → your network → Network profile type → Private). On a public network Windows blocks the app's ports, unless you choose **Allow this LAN** in the app.
- When the router gives a Windows host a new address, a Windows guest with sign-in access finds it again on its own. Other guests pair again (**Host a device** on the host, **Search hosts** on the guest); a reserved address for the host in your router avoids that.
- Pairing shows the same three groups of four letters or digits on both screens. Approve only when they match.

## What works where (0.3.12)

| | Windows | Ubuntu (Wayland) | macOS |
|---|---|---|---|
| Host (shares its keyboard and mouse) | Yes | No | Yes |
| Guest after sign-in | Yes | Yes | Yes |
| Guest at the sign-in or login screen | Yes, full installer from the website (coming) | Yes, with a Windows host and the `.deb` | Not yet |
| Reconnects on its own after a restart or update | With sign-in access on (full installer, coming) | Yes, with a Windows host | With a Windows host, from the 0.3.12 Mac package (coming) |
| Host before anyone signs in on it | No | No | No |

Known limitations:

- The host works once someone is signed in on it. Its keyboard cannot be shared from the sign-in screen.
- Ubuntu and Mac guests paired with a Windows host reconnect on their own after the host or the guest restarts; on a Mac this needs the 0.3.12 package, which follows once it has been tested on a Mac. A Windows guest does so with sign-in access turned on (full installer from the website, not yet published). Other guests, including one paired with a Mac host, pair again (**Connect** on Windows, **Pair with a host…** on Ubuntu and macOS). A guest keeps its guest number and shortcut, also when an Ubuntu or Mac guest (once its 0.3.12 package is out) pairs again after updating to 0.3.12 with a Windows host from 0.3.12 on; with a 0.3.11 host that first pairing may give it a new number.
- A Windows host keeps up to three guests that reconnect on their own. Forget one on the host before pairing a fourth.
- An Ubuntu or Mac guest finds its host again at the address it was paired at. Reserve that address in your router. A Windows guest with sign-in access also finds a host whose address changed.
- A Mac host uses Control+Option+number and F12. It does not yet offer the Windows sign-in support, automatic reconnect, or Ctrl+Alt+M and Ctrl+Alt+0.
- Typing a password while the keyboard is routed sends it to the guest. That is what you want at a guest's sign-in screen; keep it in mind otherwise.

## Windows host

1. Install Keyboard Share with the MSI from the releases page. A Microsoft Store package for use after sign-in is coming.
2. Open it. On the first start Windows may ask whether the app may use the network: allow **private networks**.
3. Choose **This computer → Host a device**. The PC is visible for two minutes. Pair each guest (see the guest sections).
4. Use the computer's shortcut, **Ctrl+Alt+1** to **Ctrl+Alt+9**, to move the keyboard and mouse to a guest. **Ctrl+Alt+0** brings them back.
5. **Ctrl+Alt+M** turns the mouse off or on for the guest you are on. While it is off, the mouse stays on the host and the keyboard stays on the guest. The choice is remembered per guest.
6. Change shortcuts in **Settings**. Keyboard Share starts in the notification area when you sign in.

If guests cannot find the host, check that the network is private, or choose **Allow this LAN** once and approve the Windows prompt.

> **Prompt for your AI assistant (Windows host)**
>
> I use TideDesk Keyboard Share as a host on this Windows PC. Without changing any setting yourself, check and tell me: the network profile of the active connection (`Get-NetConnectionProfile`), whether an inbound firewall rule allows UDP ports 48371–48375 for TideDeskKeyboardShare.exe (`Get-NetFirewallApplicationFilter` and `Get-NetFirewallPortFilter`), and whether the app is running. If something blocks guests, give me the exact steps or commands to run myself.

## Windows guest

1. Install Keyboard Share on the guest PC and open it.
2. On the host choose **Host a device**. On the guest choose **Connect**, leave **Keyboard** and **Mouse** ticked, choose **Search hosts**, select the host and choose **Pair selected PC**. Compare the codes and choose **Codes match** on both.

### Use the host at the Windows sign-in screen (optional)

This needs the **full installer from the website** on the guest, which is not published yet; the MSI and the Microsoft Store package do not include the sign-in service. The full installer replaces them: uninstall the Microsoft Store app first, or Settings in that app keeps the option greyed out. It works after a restart, before anyone signs in on the guest.

1. In the guest's **Settings**, tick **Allow paired host at Windows sign-in** and choose **Apply sign-in setting**.
2. The first time, Keyboard Share offers the free **USBip-win2** driver it includes. Install it and restart if the installer asks, then choose **Apply** again.
3. Approve the confirmations: the app shows the host's fingerprint, Windows asks for administrator approval, and the sign-in service shows the fingerprint once more.
4. After a restart, press the guest's shortcut on the host at the sign-in screen and type the password. **Ctrl+Alt+0** brings control back.

If you pair again later, for example to add the mouse, Settings says that the sign-in setting is out of date. Choose **Apply sign-in setting** once more. To revoke access, untick the box and choose **Apply**.

> **Prompt for your AI assistant (Windows guest)**
>
> I use TideDesk Keyboard Share as a guest on this Windows PC and want the host's keyboard at the Windows sign-in screen. Without changing any setting yourself, check and tell me: whether the package `*KeyboardShare*` is installed (`Get-AppxPackage`), whether the service `TideDeskKeyboardShareLogin` is running, whether the USBip-win2 driver service `usbip2_ude` is running, and the last 20 lines of `C:\Windows\System32\config\systemprofile\AppData\Local\TideDeskKeyboardShare\Identity\worker.log` (reading it needs an administrator PowerShell). Explain what the log says and give me the steps to fix anything that blocks it.

## Ubuntu guest (Wayland)

1. Install the `.deb` from the releases page: `sudo apt install ./tidedesk-keyboard-share_*.deb`.
2. On GNOME, make sure the **AppIndicator** extension is enabled, so the Keyboard Share icon appears in the top bar.
3. Start **TideDesk Keyboard Share**. Click its icon, choose **Pair with a host…**, keep **Keyboard and mouse**, choose **Search hosts**, select the host and choose **Pair**. If the search finds nothing, enter the host's local address when asked.
4. GNOME asks whether Keyboard Share may control the desktop (**Allow remote interaction**). Allow it. Keyboard Share asks GNOME to remember the choice, so reconnecting does not ask again; where GNOME does not keep it, it asks once after each sign-in.
5. Compare the codes and choose **Codes match**.

After pairing with a Windows host, Keyboard Share remembers it. It starts when you sign in and connects to that host on its own, also after the host or this computer restarts. The icon's menu offers **Stop reconnecting**, **Reconnect to** the host, **Pair with a host…** for another one, and **Forget** the host. GNOME may ask once more to allow remote interaction after you sign in.

### Use the host at the Ubuntu login screen (optional)

This needs the `.deb` package and a Windows host. It works after a restart, before anyone signs in, and in every session after that.

1. Click the Keyboard Share icon and choose **Allow at the login screen…**, then **Pair for the login screen**.
2. Pair with the host as above and compare the codes.
3. Ubuntu asks for an administrator password. It allows only this host, pinned by its certificate.
4. From then on a system service (`tidedesk-keyboard-share-login`) connects to the host and types through a virtual keyboard and mouse. The app no longer connects on its own, and GNOME no longer asks to allow remote interaction.

To revoke access, choose **Turn off at the login screen** and approve with the administrator password. The service stops and forgets the host; pair again to use the host after sign-in. A Windows host 0.3.12 replaces this computer's earlier entry when you pair for the login screen. A 0.3.11 host keeps both entries under the same name, and **Forget** there may remove the login screen's entry: update the host instead.

> **Prompt for your AI assistant (Ubuntu guest)**
>
> I use TideDesk Keyboard Share as a guest on this Ubuntu computer. Without installing or changing anything yourself, check and tell me: whether the session is Wayland (`echo $XDG_SESSION_TYPE`), whether `tidedesk-keyboard-share` is installed and running, whether `zenity` and `xdg-desktop-portal` are installed, and whether a GNOME AppIndicator extension is enabled (`gnome-extensions list --enabled`), and, if I use the host at the login screen, the state and last 20 log lines of the service (`systemctl status tidedesk-keyboard-share-login` and `journalctl -u tidedesk-keyboard-share-login -n 20`). If something is missing, give me the commands to run myself.

## macOS guest or host

1. Install the `.pkg` for your Mac (Apple silicon or Intel) from the [0.3.10 release](https://github.com/cristiangirlea/tidedesk-keyboard-share/releases/tag/v0.3.10-preview.1); 0.3.12 follows once tested and open **TideDesk Keyboard Share**.
2. Allow it in **System Settings → Privacy & Security → Device Control and Data Access** (**Accessibility** on older Macs). Without this permission, macOS ignores the keyboard and mouse it receives or shares. A preview build loses this permission when you install a newer one, even though the switch may still look on: after each upgrade, turn TideDesk Keyboard Share off and on again in that list (or remove it with **−** and add it again).
3. As a guest, choose **Receive on this Mac**, then pair with the host as above. Later pairings start from **Pair with a host…** in the menu bar icon.
4. As a host, choose **Share from this Mac**, then **Pair a computer**. Use **Control+Option+number** to switch and **F12** to return.
5. Keep the Mac awake: in **System Settings → Energy**, turn on **Prevent automatic sleeping when the display is off**. A sleeping display is fine; a sleeping Mac cannot receive or share.

From 0.3.12 (the Mac package follows once tested), after pairing with a Windows host Keyboard Share remembers it: it starts when you sign in and connects on its own, also after the host or this Mac restarts. The menu bar icon offers **Stop reconnecting**, **Reconnect to** the host, **Pair with a host…** and **Forget** the host. Keyboard Share does not work at the Mac login window or at the locked screen's password prompt.

> **Prompt for your AI assistant (macOS)**
>
> I use TideDesk Keyboard Share on this Mac. Without changing any setting yourself, check and tell me: whether TideDesk Keyboard Share.app is installed and running (`pgrep -lf "Keyboard Share"`), the sleep settings (`pmset -g`), and how to confirm that it is allowed under Privacy & Security → Device Control and Data Access (Accessibility on older Macs). Give me the steps to fix anything that would stop it from receiving or sharing the keyboard and mouse.

## Troubleshooting

- **The guest cannot find the host:** make the network private on the Windows host, or choose **Allow this LAN** there. Choose **Host a device** again, since visibility lasts two minutes.
- **Input stops after the host restarted:** Ubuntu and Mac guests paired with a Windows host, and Windows guests with sign-in access turned on, come back on their own within seconds; Windows guests with sign-in access also when the host got a new address. Other guests pair again. An Ubuntu or Mac guest that keeps waiting may be looking for the host at an old address: pair again, and reserve the host's address in your router.
- **Keys go to the wrong computer:** **Ctrl+Alt+0** on a Windows host (F12 on a Mac host) always returns control to the host.
- **The sign-in screen does not respond on a Windows guest:** wait about 20 seconds after it appears; the first connection after boot can take that long. The guest's `worker.log` (see the Windows guest prompt) says what happened.
