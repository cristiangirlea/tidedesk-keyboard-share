"""Exercise pairing and switching between installed Rust instances on an isolated Windows desktop (requires pywin32)."""
import ctypes
import os
import sys
import time
import uuid
from pathlib import Path

import win32api
import win32con
import win32event
import win32gui
import win32process

exe = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(os.environ["LOCALAPPDATA"]) / "TideDesk Keyboard Share Native/TideDeskKeyboardShare.exe"
desktop_name = "TKS-Test-" + uuid.uuid4().hex
user = ctypes.WinDLL("user32", use_last_error=True)
user.CreateDesktopW.restype = ctypes.c_void_p
interactive = "--interactive" in sys.argv
if not interactive:
    desk = user.CreateDesktopW(desktop_name, None, None, 0, 0x01ff, None)
    if not desk or not user.SetThreadDesktop(ctypes.c_void_p(desk)):
        raise ctypes.WinError(ctypes.get_last_error())
processes = []


def wait(check, description, seconds=15):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        value = check()
        if value:
            return value
        time.sleep(0.05)
    raise RuntimeError(description)


def launch(name=None):
    info = win32process.STARTUPINFO()
    if not interactive:
        info.lpDesktop = desktop_name
    env = dict(os.environ, COMPUTERNAME=name) if name else None
    proc, _, pid, _ = win32process.CreateProcess(str(exe), None, None, None, False, 0, env, None, info)
    processes.append(proc)

    def window():
        found = []
        def check(hwnd, unused):
            if win32process.GetWindowThreadProcessId(hwnd)[1] == pid and win32gui.GetClassName(hwnd) == "TideDeskInputShareRust":
                found.append(hwnd)
            return True
        win32gui.EnumWindows(check, None)
        return found[0] if found else None
    return wait(window, "Application window did not appear")


def child(window, id_):
    return win32gui.GetDlgItem(window, id_)


def click(window, id_):
    win32gui.SendMessage(child(window, id_), 0x00f5, 0, 0)


def label(window, id_=110):
    return win32gui.GetWindowText(child(window, id_))


def pair(host, peer, slot, with_mouse=False):
    click(host, 102)
    wait(lambda: "Visible for" in label(host), "Host did not start")
    click(peer, 101)
    wait(lambda: win32gui.IsWindowEnabled(child(peer, 104)), "Discovery failed")
    if with_mouse:
        click(peer, 106)
    click(peer, 104)
    wait(lambda: len(label(peer, 111)) == 7 and label(peer, 111) == label(host, 111), "Comparison codes differ")
    expected = "keyboard and mouse" if with_mouse else "keyboard"
    assert f"allowing {expected}." in label(peer)
    click(host, 107)
    shortcut = f"Ctrl+Alt+{slot}"
    assert shortcut not in label(host, 112)
    click(peer, 107)
    wait(lambda: shortcut in label(host, 112), "Both approvals did not open the slot")


def switch(host, slot, expected):
    # Exercise the same message Windows posts for a registered global shortcut.
    win32gui.PostMessage(host, win32con.WM_HOTKEY, slot, 0)
    wait(lambda: expected in label(host), f"Switch to slot {slot} failed")


def check_shortcut_conflict():
    modifiers = win32con.MOD_CONTROL | win32con.MOD_ALT
    owns_slot_one = user.RegisterHotKey(None, 7201, modifiers, ord("1"))
    if not owns_slot_one and ctypes.get_last_error() != 1409:  # ERROR_HOTKEY_ALREADY_REGISTERED
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        host = launch()
        peer = launch("Receiver-B")
        pair(host, peer, 2, with_mouse=True)
        assert "Ctrl+Alt+1" not in label(host, 112)
        click(peer, 108)
        wait(lambda: "Ctrl+Alt+2" not in label(host, 112), "Disconnected shortcut stayed assigned")

        click(host, 102)
        wait(lambda: "Visible for" in label(host), "Host failed to advertise")
        assert not user.RegisterHotKey(None, 7202, modifiers, ord("2")), "Pending shortcut was not reserved"
        click(host, 108)
        wait(lambda: win32gui.IsWindowEnabled(child(host, 102)), "Host did not stop")
        assert user.RegisterHotKey(None, 7202, modifiers, ord("2")), "Cancelled pairing kept the shortcut"
        user.UnregisterHotKey(None, 7202)
    finally:
        if owns_slot_one:
            user.UnregisterHotKey(None, 7201)


try:
    if "--shortcut-conflict" in sys.argv:
        check_shortcut_conflict()
        print("Paired with slot 2 while another app owned slot 1; cancellation released the reservation.")
        sys.exit(0)
    sender = launch()
    receiver = launch("Receiver-A")
    second = launch("Receiver-B")
    pair(sender, receiver, 1)
    pair(sender, second, 2)
    switch(sender, 1, "Sharing keyboard with Receiver-A")
    switch(sender, 2, "Sharing keyboard with Receiver-B")
    switch(sender, 1, "Sharing keyboard with Receiver-A")
    switch(sender, 1, "Input is local")
    click(receiver, 108)
    wait(lambda: "Ctrl+Alt+1" not in label(sender, 112), "First slot stayed connected")
    assert "Ctrl+Alt+2" in label(sender, 112)
    switch(sender, 2, "Sharing keyboard with Receiver-B")
    click(second, 108)
    wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Active slot stayed connected")
    pair(sender, receiver, 1, with_mouse=True)
    if interactive:
        switch(sender, 1, "Sharing keyboard and mouse")
        switch(sender, 1, "Input is local")
    click(receiver, 108)
    wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Disconnect failed")
    print("Three Windows processes: host discovery, bilateral approval, switching A/B/A/local, independent disconnect and slot reuse passed.")
except Exception:
    if "sender" in globals():
        print("Sender:", label(sender), "Receiver:", label(receiver), flush=True)
    raise
finally:
    for proc in processes:
        if win32event.WaitForSingleObject(proc, 0) == win32con.WAIT_TIMEOUT:
            win32api.TerminateProcess(proc, 0)
