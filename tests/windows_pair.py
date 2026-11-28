"""Exercise two installed Rust windows on an isolated Windows desktop (requires pywin32)."""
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


def launch():
    info = win32process.STARTUPINFO()
    info.lpDesktop = desktop_name
    proc, _, pid, _ = win32process.CreateProcess(str(exe), None, None, None, False, 0, None, None, info)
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


try:
    receiver, sender = launch(), launch()
    click(receiver, 102)
    wait(lambda: "Visible for" in label(receiver), "Receiver did not start")
    click(sender, 101)
    wait(lambda: win32gui.IsWindowEnabled(child(sender, 104)), "Discovery failed")
    click(sender, 106)
    click(sender, 104)
    wait(lambda: len(label(receiver, 111)) == 7 and label(receiver, 111) == label(sender, 111), "Comparison codes differ")
    assert "keyboard and mouse" in label(receiver)
    click(sender, 107)
    assert not win32gui.IsWindowEnabled(child(sender, 109))
    click(receiver, 107)
    wait(lambda: win32gui.IsWindowEnabled(child(sender, 109)), "Both approvals did not open the session")
    click(sender, 109)
    wait(lambda: "Sharing keyboard and mouse" in label(sender), "Sharing did not start")
    click(sender, 109)
    wait(lambda: "Input is local" in label(sender), "Local switch failed")
    click(receiver, 108)
    wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Disconnect did not reach sender")
    print("Installed app: discovery, matching codes, two approvals, keyboard + mouse selection, routing toggle and disconnect passed.")
except Exception:
    if "sender" in globals():
        print("Sender:", label(sender), "Receiver:", label(receiver), flush=True)
    raise
finally:
    for proc in processes:
        if win32event.WaitForSingleObject(proc, 0) == win32con.WAIT_TIMEOUT:
            win32api.TerminateProcess(proc, 0)
