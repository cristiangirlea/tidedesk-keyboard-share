//! Install desktop hooks only while routing an explicitly approved session.
use super::*;
use anyhow::ensure;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

struct PhysicalCoordinates(DPI_AWARENESS_CONTEXT);

impl PhysicalCoordinates {
    fn enter() -> Result<Self> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        ensure!(
            !previous.is_null(),
            "Windows display scaling context unavailable"
        );
        Ok(Self(previous))
    }
}
impl Drop for PhysicalCoordinates {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

pub(super) fn released() -> bool {
    unsafe {
        [
            VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON,
            0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39,
        ]
        .iter()
        .all(|v| GetAsyncKeyState(*v as i32) >= 0)
    }
}
/// Ctrl+Alt+M and Ctrl+Alt+0 while a guest is connected and the routing hook has
/// not taken the key. Unlike a registered hotkey, a hook tells AltGr apart, so
/// characters such as µ and } still type on the host.
/// The hook runs on its own thread, so host typing never waits on the window, and
/// posts the shortcut to the window as SHORTCUT with the key in wParam.
pub(super) struct Shortcuts {
    thread: u32,
    worker: Option<thread::JoinHandle<()>>,
}
pub(super) const SHORTCUT: u32 = WM_APP + 44;
// Shortcut keys held down, shared by both hooks so a repeat after a switch, or a
// release seen without Ctrl+Alt, never acts twice or blocks the next press.
static HELD: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// A release always clears the key; a press returns true only the first time.
fn shortcut_press(vk: u32, down: bool) -> bool {
    let mut held = HELD.load(Ordering::Acquire);
    let first = settings::first_press(&mut held, settings::shortcut_bit(vk), down);
    HELD.store(held, Ordering::Release);
    first
}
static TARGET: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
impl Shortcuts {
    pub(super) fn install(window: HWND) -> Option<Self> {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        TARGET.store(window as isize, Ordering::Release);
        let (ready, started) = mpsc::channel();
        let worker = thread::spawn(move || unsafe {
            let hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(shortcut), GetModuleHandleW(null()), 0);
            // Create the message queue before Drop can post WM_QUIT to it.
            let mut m: MSG = zeroed();
            PeekMessageW(&mut m, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
            let _ = ready.send((!hook.is_null()).then(|| GetCurrentThreadId()));
            if hook.is_null() {
                return;
            }
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {}
            UnhookWindowsHookEx(hook);
        });
        let thread = started.recv().ok().flatten()?;
        Some(Self {
            thread,
            worker: Some(worker),
        })
    }
}
impl Drop for Shortcuts {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.thread, WM_QUIT, 0, 0);
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
unsafe extern "system" fn shortcut(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if n == HC_ACTION as i32 {
            let k = &*(l as *const KBDLLHOOKSTRUCT);
            if k.dwExtraInfo != INPUT_TAG && matches!(k.vkCode, settings::VK_M | settings::VK_0) {
                // Modifiers pressed earlier are already in the asynchronous state.
                let held = |vk: u16| GetAsyncKeyState(i32::from(vk)) < 0;
                let modifiers = held(VK_LCONTROL) as u8
                    | (held(VK_RCONTROL) as u8) << 1
                    | (held(VK_LMENU) as u8) << 2
                    | (held(VK_RMENU) as u8) << 3;
                let down = k.flags & LLKHF_UP == 0;
                if !down {
                    shortcut_press(k.vkCode, false);
                }
                if settings::ctrl_alt(modifiers) {
                    if down && shortcut_press(k.vkCode, true) {
                        let window = TARGET.load(Ordering::Acquire) as HWND;
                        PostMessageW(window, SHORTCUT, k.vkCode as usize, 0);
                    }
                    return 1;
                }
            }
        }
        CallNextHookEx(null_mut(), n, w, l)
    }
}
pub(super) struct Hooks {
    keyboard: HHOOK,
    mouse: HHOOK,
    origin: POINT,
    anchor: POINT,
    modifiers: u8,
}
impl Hooks {
    pub(super) fn install(mode: Mode) -> Result<Self> {
        unsafe {
            let mut h = Self {
                keyboard: null_mut(),
                mouse: null_mut(),
                origin: zeroed(),
                anchor: zeroed(),
                modifiers: 0,
            };
            let module = GetModuleHandleW(null());
            h.keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), module, 0);
            ensure!(!h.keyboard.is_null(), "Keyboard routing unavailable");
            if mode.mouse() {
                // MSLLHOOKSTRUCT.pt always uses physical screen pixels. Cursor APIs
                // on a DPI-unaware UI thread can return scaled coordinates.
                let _coordinates = PhysicalCoordinates::enter()?;
                ensure!(
                    GetPhysicalCursorPos(&mut h.origin) != 0,
                    "Pointer unavailable"
                );
                h.anchor = POINT {
                    x: GetSystemMetrics(SM_CXSCREEN) / 2,
                    y: GetSystemMetrics(SM_CYSCREEN) / 2,
                };
                ensure!(
                    SetCursorPos(h.anchor.x, h.anchor.y) != 0,
                    "Pointer unavailable"
                );
                // Low-level mouse events use physical screen coordinates, even for a DPI-virtualized window.
                if GetPhysicalCursorPos(&mut h.anchor) == 0 {
                    SetPhysicalCursorPos(h.origin.x, h.origin.y);
                    bail!("Pointer unavailable");
                }
                h.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
                if h.mouse.is_null() {
                    SetPhysicalCursorPos(h.origin.x, h.origin.y);
                    bail!("Mouse routing unavailable");
                }
            }
            Ok(h)
        }
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        unsafe {
            if !self.keyboard.is_null() {
                UnhookWindowsHookEx(self.keyboard);
            }
            if !self.mouse.is_null() {
                UnhookWindowsHookEx(self.mouse);
                if let Ok(_coordinates) = PhysicalCoordinates::enter() {
                    SetPhysicalCursorPos(self.origin.x, self.origin.y);
                }
            }
        }
    }
}
unsafe extern "system" fn key(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if n == HC_ACTION as i32 {
            let k = &*(l as *const KBDLLHOOKSTRUCT);
            if k.dwExtraInfo == INPUT_TAG {
                return CallNextHookEx(null_mut(), n, w, l);
            }
            let handled = APP.with(|cell| {
                let Ok(mut app) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(a) = app.as_mut() else {
                    return false;
                };
                let Some(h) = a.hooks.as_mut() else {
                    return false;
                };
                let down = k.flags & LLKHF_UP == 0;
                let bit = match k.vkCode as u16 {
                    VK_LCONTROL => 1,
                    VK_RCONTROL => 2,
                    VK_LMENU => 4,
                    VK_RMENU => 8,
                    _ => 0,
                };
                if down {
                    h.modifiers |= bit;
                } else {
                    h.modifiers &= !bit;
                }
                let ctrl_alt = settings::ctrl_alt(h.modifiers);
                if !down {
                    shortcut_press(k.vkCode, false);
                }
                // Ctrl+Alt+0 is this PC, beside Ctrl+Alt+1-9 for the guests.
                if ctrl_alt && k.vkCode == settings::VK_0 {
                    if down && shortcut_press(k.vkCode, true) {
                        a.local();
                    }
                    return true;
                }
                if !a.slots[a.selected].as_ref().is_some_and(|d| d.mode.keys()) {
                    return false;
                }
                if down
                    && ctrl_alt
                    && (0x31..=0x39).contains(&k.vkCode)
                    && a.switch_digit((k.vkCode - 0x30) as usize)
                {
                    return true;
                }
                if ctrl_alt && k.vkCode == settings::VK_M {
                    if down && shortcut_press(k.vkCode, true) {
                        a.toggle_mouse();
                    }
                    return true;
                }
                if (1..=127).contains(&k.scanCode) {
                    a.emit(Input::Key(
                        k.scanCode as u16
                            | if k.flags & LLKHF_EXTENDED != 0 {
                                256
                            } else {
                                0
                            },
                        down,
                    ));
                }
                true
            });
            if handled {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), n, w, l)
    }
}
unsafe extern "system" fn mouse(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if n == HC_ACTION as i32 {
            let m = &*(l as *const MSLLHOOKSTRUCT);
            if m.dwExtraInfo == INPUT_TAG {
                return CallNextHookEx(null_mut(), n, w, l);
            }
            let handled = APP.with(|cell| {
                let Ok(app) = cell.try_borrow() else {
                    return false;
                };
                let Some(a) = app.as_ref() else {
                    return false;
                };
                let Some(h) = a.hooks.as_ref() else {
                    return false;
                };
                let event = match w as u32 {
                    WM_MOUSEMOVE => Input::Move(
                        (m.pt.x - h.anchor.x).clamp(-32768, 32767) as i16,
                        (m.pt.y - h.anchor.y).clamp(-32768, 32767) as i16,
                    ),
                    WM_LBUTTONDOWN | WM_LBUTTONUP => Input::Button(0, w as u32 == WM_LBUTTONDOWN),
                    WM_RBUTTONDOWN | WM_RBUTTONUP => Input::Button(1, w as u32 == WM_RBUTTONDOWN),
                    WM_MBUTTONDOWN | WM_MBUTTONUP => Input::Button(2, w as u32 == WM_MBUTTONDOWN),
                    WM_MOUSEWHEEL => Input::Wheel((m.mouseData >> 16) as i16),
                    _ => return false,
                };
                if event != Input::Move(0, 0) {
                    a.emit(event);
                }
                true
            });
            if handled {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), n, w, l)
    }
}
