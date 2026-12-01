"""Exercise pairing and switching between installed Rust instances on an isolated Windows desktop (requires pywin32)."""
import ctypes
import os
import sys
import tempfile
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
qa_profiles = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)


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
    env = dict(os.environ, LOCALAPPDATA=str(Path(qa_profiles.name)/(name or "Host")))
    if name:
        env["COMPUTERNAME"]=name
    proc, _, pid, _ = win32process.CreateProcess(str(exe), None, None, None, False, 0, env, None, info)
    processes.append(proc)

    def window():
        found = []
        def check(hwnd, unused):
            if win32process.GetWindowThreadProcessId(hwnd)[1] == pid and win32gui.GetClassName(hwnd) == "TideDeskInputShareRust":
                found.append(hwnd)
            return True
        # A new desktop may still be empty before the app creates its window.
        win32api.SetLastError(0)
        win32gui.EnumWindows(check, None)
        return found[0] if found else None
    return wait(window, "Application window did not appear")


def child(window, id_):
    return win32gui.GetDlgItem(window, id_)


def click(window, id_):
    win32gui.SendMessage(child(window, id_), 0x00f5, 0, 0)


def label(window, id_=110):
    hwnd=child(window,id_)
    length=win32gui.SendMessage(hwnd,win32con.WM_GETTEXTLENGTH,0,0)
    text=ctypes.create_unicode_buffer(length+256)
    user.SendMessageW(ctypes.c_void_p(hwnd),win32con.WM_GETTEXT,len(text),ctypes.byref(text))
    return text.value


def pair(host, peer, slot, with_mouse=False):
    click(host, 102)
    wait(lambda: "Visible for" in label(host), "Host did not start")
    click(peer, 101)
    wait(lambda: win32gui.IsWindowEnabled(child(peer, 104)), "Discovery failed")
    if bool(win32gui.SendMessage(child(peer, 106), 0x00f0, 0, 0)) != with_mouse:
        click(peer, 106)
    click(peer, 104)
    wait(lambda: len(label(peer, 111)) == 14 and label(peer, 111) == label(host, 111), "Comparison codes differ")
    expected = "keyboard and mouse" if with_mouse else "keyboard"
    assert f"allowing {expected}." in label(peer)
    click(host, 107)
    shortcut = f"Ctrl+Alt+{slot}" if slot else "Guest 1    "
    assert shortcut not in label(host, 112)
    click(peer, 107)
    wait(lambda: shortcut in label(host, 112), "Both approvals did not open the slot")


def switch(host, slot, expected):
    # Exercise the same message Windows posts for a registered global shortcut.
    win32gui.PostMessage(host, win32con.WM_HOTKEY, slot, 0)
    wait(lambda: expected in label(host), f"Switch to slot {slot} failed")


def focused_control(window):
    class ThreadInfo(ctypes.Structure):
        _fields_ = [("size", ctypes.c_uint), ("flags", ctypes.c_uint),
                    ("active", ctypes.c_void_p), ("focus", ctypes.c_void_p),
                    ("capture", ctypes.c_void_p), ("menu", ctypes.c_void_p),
                    ("move_size", ctypes.c_void_p), ("caret", ctypes.c_void_p),
                    ("rect", ctypes.c_long * 4)]
    info = ThreadInfo()
    info.size = ctypes.sizeof(info)
    thread_id, _ = win32process.GetWindowThreadProcessId(window)
    if not user.GetGUIThreadInfo(thread_id, ctypes.byref(info)):
        raise ctypes.WinError(ctypes.get_last_error())
    return info.focus


def press(window, key):
    target = focused_control(window) or window
    win32gui.PostMessage(target, win32con.WM_KEYDOWN, key, 1)
    win32gui.PostMessage(target, win32con.WM_KEYUP, key, 0xc0000001)


def check_keyboard_navigation():
    window = launch()
    assert not win32gui.IsWindowVisible(child(window, 107)), "Pairing approval shown before discovery"
    wait(lambda: focused_control(window) == child(window, 101), "Search hosts did not receive initial focus", 2)
    for control_id in (105, 106):
        press(window, win32con.VK_TAB)
        wait(lambda: focused_control(window) == child(window, control_id), f"Tab skipped control {control_id}", 2)
    press(window, win32con.VK_SPACE)
    wait(lambda: win32gui.SendMessage(child(window, 106), 0x00f0, 0, 0) == 1, "Space did not enable mouse", 2)
    activate_by_keyboard(window, 115)
    wait(lambda: win32gui.IsWindowVisible(child(window, 102)), "This computer did not show hosting")
    assert not win32gui.IsWindowVisible(child(window, 104))
    activate_by_keyboard(window, 116)
    wait(lambda: win32gui.IsWindowVisible(child(window, 101)), "Connect did not show host search")



def activate_by_keyboard(window, control_id):
    for _ in range(16):
        if focused_control(window) == child(window, control_id):
            press(window, win32con.VK_SPACE)
            return
        before = focused_control(window)
        press(window, win32con.VK_TAB)
        wait(lambda: before != focused_control(window), "Tab did not move focus", 2)
    raise RuntimeError(f"Could not reach control {control_id} using Tab")


def check_keyboard_pairing():
    host = launch()
    receiver = launch("Keyboard-QA")
    activate_by_keyboard(host, 115)
    activate_by_keyboard(host, 102)
    wait(lambda: "Visible for" in label(host), "Keyboard did not start hosting")
    activate_by_keyboard(receiver, 101)
    wait(lambda: win32gui.IsWindowEnabled(child(receiver, 104)), "Keyboard search found no host")
    activate_by_keyboard(receiver, 106)
    activate_by_keyboard(receiver, 104)
    wait(lambda: len(label(host, 111)) == 14 and label(host, 111) == label(receiver, 111),
         "Keyboard pairing codes differed")
    assert "allowing keyboard and mouse" in label(receiver)
    assert all(win32gui.IsWindowVisible(child(receiver, i)) for i in (107, 108, 111))
    assert not win32gui.IsWindowVisible(child(receiver, 104)), "Search action shown during confirmation"
    activate_by_keyboard(host, 107)
    activate_by_keyboard(receiver, 107)
    wait(lambda: "Keyboard-QA" in label(host, 112), "Keyboard confirmation failed")
    assert win32gui.IsWindowVisible(child(host, 112))
    assert not win32gui.IsWindowVisible(child(host, 111)), "Comparison code shown after pairing"
    assert win32gui.IsWindowVisible(child(receiver, 108)), "Receiving computer cannot stop"
    activate_by_keyboard(receiver, 108)
    wait(lambda: "Keyboard-QA" not in label(host, 112), "Keyboard disconnect failed")


def check_shortcut_conflict():
    modifiers = win32con.MOD_CONTROL | win32con.MOD_ALT
    owns_slot_one = user.RegisterHotKey(None, 7201, modifiers, ord("1"))
    if not owns_slot_one and ctypes.get_last_error() != 1409:  # ERROR_HOTKEY_ALREADY_REGISTERED
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        host = launch()
        peer = launch("Receiver-B")
        pair(host, peer, 0, with_mouse=True)
        assert "Ctrl+Alt+1" not in label(host, 112)
        click(peer, 108)
        wait(lambda: "Guest 1    " not in label(host,112),"Guest stayed connected")

        click(host, 102)
        wait(lambda: "Visible for" in label(host), "Host failed to advertise")
        assert user.RegisterHotKey(None, 7202, modifiers, ord("2")), "Pairing claimed another guest shortcut"
        user.UnregisterHotKey(None,7202)
        click(host, 108)
        wait(lambda: win32gui.IsWindowEnabled(child(host, 102)), "Host did not stop")
        assert user.RegisterHotKey(None, 7202, modifiers, ord("2")), "Cancelled pairing kept the shortcut"
        user.UnregisterHotKey(None, 7202)
    finally:
        if owns_slot_one:
            user.UnregisterHotKey(None, 7201)


try:
    if "--multi-guest" in sys.argv or "--shortcut-owner" in sys.argv:
        import tempfile
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profiles:
            def machine(name):
                os.environ["LOCALAPPDATA"] = str(Path(profiles) / name)
                return launch(name)
            sender = machine("Host")
            guests = []
            def connect_number(window, n):
                click(sender, 102)
                wait(lambda: "Visible for" in label(sender), "Host did not advertise: " + label(sender))
                click(window, 101)
                wait(lambda: win32gui.IsWindowEnabled(child(window, 104)), "Discovery failed")
                click(window, 104)
                wait(lambda: len(label(sender, 111)) == 14 and label(sender, 111) == label(window, 111), "Code mismatch")
                click(sender, 107)
                click(window, 107)
                wait(lambda: f"Guest {n}    " in label(sender, 112), f"Guest {n} did not connect")
            last=3 if "--shortcut-owner" in sys.argv else 12
            for n in range(1,last+1):
                receiver = machine(f"Machine-{n}")
                connect_number(receiver,n)
                guests.append(receiver)
            if "--shortcut-owner" in sys.argv:
                switch(sender,3,"Sharing keyboard with Machine-3")
                switch(sender,3,"local")
                click(sender,117)
                combo=child(sender,118)
                idx=win32gui.SendMessage(combo,win32con.CB_FINDSTRING,-1,"Machine-1")
                assert idx>=0
                win32gui.SendMessage(combo,win32con.CB_SETCURSEL,idx,0)
                win32gui.SendMessage(sender,win32con.WM_COMMAND,118|(win32con.CBN_SELCHANGE<<16),combo)
                win32gui.SendMessage(child(sender,119),win32con.CB_SETCURSEL,2,0)
                click(sender,122)
                wait(lambda:"Settings saved" in label(sender),"Could not transfer shortcut: "+label(sender))
                click(sender,115)
                switch(sender,3,"Sharing keyboard with Machine-1")
                switch(sender,3,"local")
                click(sender,108)
                wait(lambda:not win32gui.IsWindowEnabled(child(sender,109)),"Host did not stop")
                win32gui.PostMessage(sender,win32con.WM_COMMAND,4091,0)
                wait(lambda:not win32gui.IsWindow(sender),"Host did not exit")
                sender=machine("Host")
                connect_number(guests[2],3)
                assert "Ctrl+Alt+3" not in label(sender,112), label(sender,112)
                connect_number(guests[0],1)
                switch(sender,3,"Sharing keyboard with Machine-1")
                print("Default guest 3, direct transfer to guest 1, offline reservation and restoration after host restart passed.")
                sys.exit(0)
            win32gui.PostMessage(sender,win32con.WM_APP+42,11,0)
            wait(lambda:"Sharing keyboard with Machine-12" in label(sender),"Tray selection failed")
            win32gui.PostMessage(sender,win32con.WM_APP+42,11,0)
            wait(lambda:"local" in label(sender),"Returning input failed")
            click(guests[2],108)
            click(guests[11],108)
            wait(lambda:"Machine-12" not in label(sender,112) and "Machine-3 " not in label(sender,112),"Disconnect failed")
            connect_number(guests[11],12)
            connect_number(guests[2],3)
            click(sender,108)
            wait(lambda: not win32gui.IsWindowEnabled(child(sender,109)),"Host sessions did not stop")
            win32gui.PostMessage(sender,win32con.WM_COMMAND,4091,0)
            wait(lambda: not win32gui.IsWindow(sender),"Host did not quit")
            sender=machine("Host")
            receiver=machine("Machine-12")
            connect_number(receiver,12)
            assert "guest 12" in label(receiver).lower(), label(receiver)
            print("12 simultaneous Windows guests, menu routing, reordered reconnections, and guest 12 after restarting both apps passed.")
        sys.exit(0)
    if "--settings" in sys.argv:
        import tempfile
        settings_root = tempfile.TemporaryDirectory()
        os.environ['LOCALAPPDATA'] = settings_root.name
        sender = launch()
        receiver = launch("Settings-" + uuid.uuid4().hex[:8])
        # The physical QA host may already own the global Ctrl+Alt+1 shortcut.
        pair(sender, receiver, 0, with_mouse=True)
        click(sender, 117)
        click(sender, 117)
        assert label(sender, 2) == "Settings"
        click(receiver, 117)
        click(receiver, 117)
        assert label(receiver, 2) == "Settings"
        click(receiver, 116)
        assert label(receiver, 2) == "Connected to host"
        assert win32gui.IsWindowVisible(child(sender, 119))
        win32gui.SendMessage(child(sender, 119), win32con.CB_SETCURSEL, 8, 0)
        click(sender, 121)
        click(sender, 122)
        wait(lambda: "Settings saved" in label(sender), "Could not save computer")
        click(sender, 115)
        switch(sender, 9, "Sharing keyboard with")
        switch(sender, 9, "Input is local")
        click(receiver, 108)
        wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Peer still connected")
        pair(sender, receiver, 9, with_mouse=True)
        switch(sender, 9, "Sharing keyboard with")
        switch(sender, 9, "Input is local")
        click(sender, 117)
        click(sender, 123)
        wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Forget did not disconnect")
        assert win32gui.SendMessage(child(sender, 118), win32con.CB_GETCOUNT, 0, 0) == 0
        print("Profile persistence across reconnect, approved input selection, custom shortcut and forgetting passed.")
        sys.exit(0)
    if "--keyboard-navigation" in sys.argv:
        check_keyboard_navigation()
        check_keyboard_pairing()
        print("Keyboard focus, Tab order, Space selection and disabled-control skipping passed.")
        sys.exit(0)
    if "--shortcut-conflict" in sys.argv:
        check_shortcut_conflict()
        print("Unavailable default remained unassigned; pending pairing left other shortcuts free.")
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
    switch(sender, 2, "Sharing keyboard with Receiver-B")
    click(receiver, 108)
    wait(lambda: "Ctrl+Alt+1" not in label(sender, 112), "First slot stayed connected")
    assert "Ctrl+Alt+2" in label(sender, 112)
    assert "Sharing keyboard with Receiver-B" in label(sender), label(sender)
    click(second, 108)
    wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Active slot stayed connected")
    assert "Input is local" in label(sender), label(sender)
    pair(sender, receiver, 1, with_mouse=True)
    if interactive:
        switch(sender, 1, "Sharing keyboard and mouse")
        switch(sender, 1, "Input is local")
    click(receiver, 108)
    wait(lambda: not win32gui.IsWindowEnabled(child(sender, 109)), "Disconnect failed")
    print("Three Windows processes: host discovery, bilateral approval, switching A/B/A/local, independent disconnect and slot reuse passed.")
except Exception:
    if "sender" in globals():
        print("Sender:", label(sender), label(sender,112), "Receiver:", label(receiver), flush=True)
    raise
finally:
    for proc in processes:
        if win32event.WaitForSingleObject(proc, 0) == win32con.WAIT_TIMEOUT:
            win32api.TerminateProcess(proc, 0)
