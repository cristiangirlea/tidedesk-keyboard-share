// Interactive agent only. The session-zero broker never opens a window.
#[path = "../../../../src/desktop/tray.rs"]
mod tray;
use std::{
    cell::RefCell,
    mem::zeroed,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::Win32::{
    Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};
static NUMBER: AtomicU64 = AtomicU64::new(u64::MAX);
thread_local! {static ICON:RefCell<Option<tray::Tray>>=const{RefCell::new(None)};}
pub fn connected(n: Option<u32>) {
    NUMBER.store(n.map_or(u64::MAX, u64::from), Ordering::Relaxed);
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe extern "system" fn proc(w: HWND, m: u32, p: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let handled = ICON.with(|cell| {
            let Ok(mut slot) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(icon) = slot.as_mut() else {
                return false;
            };
            if m == WM_TIMER || (icon.recreated != 0 && m == icon.recreated) {
                if m == icon.recreated {
                    icon.present = false;
                }
                let n = NUMBER.load(Ordering::Relaxed);
                let status = match n {
                    1..=0xffffffff => format!("Connected as guest {n}"),
                    0 => "Connected".into(),
                    _ => "Waiting for host".into(),
                };
                icon.update(
                    if n <= u64::from(u32::MAX) {
                        n as usize
                    } else {
                        0
                    },
                    format!("TideDesk Keyboard Share · {status}"),
                );
                SetWindowTextW(
                    w,
                    wide(&format!("TideDesk Keyboard Share — {status}")).as_ptr(),
                );
                return true;
            }
            match (m, p, l as u32) {
                (tray::CALLBACK, _, WM_LBUTTONUP) | (WM_COMMAND, tray::OPEN, _) => icon.open(),
                (tray::CALLBACK, _, WM_RBUTTONUP) => icon.menu(std::iter::empty(), None),
                // Updates and sign-out end the session; Windows waits on a tray app that stays.
                (WM_ENDSESSION, 1.., _) => std::process::exit(0),
                (WM_CLOSE, _, _) => {
                    ShowWindow(w, SW_HIDE);
                }
                (WM_COMMAND, tray::QUIT, _) => {
                    slot.take();
                    PostQuitMessage(0);
                }
                _ => return false,
            }
            true
        });
        if handled {
            0
        } else {
            DefWindowProcW(w, m, p, l)
        }
    }
}
pub fn start() {
    std::thread::spawn(|| unsafe {
        let h = GetModuleHandleW(null());
        let class = wide("TideDeskKeyboardShareReceiverStatus");
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = h;
        wc.lpszClassName = class.as_ptr();
        wc.lpfnWndProc = Some(proc);
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("TideDesk Keyboard Share").as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            410,
            92,
            null_mut(),
            null_mut(),
            h,
            null(),
        );
        if w.is_null() {
            return;
        }
        CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("Keyboard and mouse receiver").as_ptr(),
            WS_VISIBLE | WS_CHILD,
            12,
            12,
            360,
            24,
            w,
            null_mut(),
            h,
            null(),
        );
        ICON.with(|s| *s.borrow_mut() = Some(tray::Tray::new(w)));
        SetTimer(w, 1, 700, None);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        DestroyWindow(w);
        std::process::exit(0);
    });
}
