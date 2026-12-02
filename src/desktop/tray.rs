#[path = "../number_badge.rs"]
mod number_badge;
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
use windows_sys::Win32::UI::Shell::*;
pub(super) const CALLBACK: u32 = WM_APP + 41;
pub(super) const SELECT: u32 = WM_APP + 42;
pub(super) const QUIT: usize = 4091;
pub(super) const OPEN: usize = 4092;
pub(super) const MOUSE: usize = 4094;

pub(super) struct Tray {
    window: HWND,
    numbered: HICON,
    icons: [HICON; 5],
    pub present: bool,
    last: Option<(usize, String)>,
    pub recreated: u32,
}
impl Tray {
    pub fn new(window: HWND) -> Self {
        let art: [&[u8]; 5] = [
            include_bytes!("../../assets/tidedesk-256.png"),
            include_bytes!("../../assets/guest-1.png"),
            include_bytes!("../../assets/guest-2.png"),
            include_bytes!("../../assets/guest-3.png"),
            include_bytes!("../../assets/guest-4.png"),
        ];
        Self {
            window,
            numbered: null_mut(),
            icons: art.map(|a| unsafe {
                CreateIconFromResourceEx(a.as_ptr(), a.len() as u32, 1, 0x30000, 0, 0, 0)
            }),
            present: false,
            last: None,
            recreated: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
        }
    }
    fn data(&self) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = unsafe { zeroed() };
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.window;
        d.uID = 1;
        d
    }
    pub fn update(&mut self, n: usize, tip: String) {
        if self.present
            && self
                .last
                .as_ref()
                .is_some_and(|(id, t)| *id == n && t == &tip)
        {
            return;
        }
        unsafe {
            let mut d = self.data();
            d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            d.uCallbackMessage = CALLBACK;
            d.hIcon = self.icons.get(n).copied().unwrap_or(null_mut());
            if n >= self.icons.len() {
                if !self.numbered.is_null() {
                    DestroyIcon(self.numbered);
                }
                let mut pixels =
                    include_bytes!("../../assets/keyboard-share-panel-64.argb").to_vec();
                number_badge::paint(&mut pixels, 64, n);
                for p in pixels.as_chunks_mut::<4>().0 {
                    let a = u16::from(p[0]);
                    let premul = |v: u8| (u16::from(v) * a / 255) as u8;
                    let bgra = [premul(p[3]), premul(p[2]), premul(p[1]), p[0]];
                    p.copy_from_slice(&bgra);
                }
                self.numbered = CreateIcon(
                    GetModuleHandleW(null()),
                    64,
                    64,
                    1,
                    32,
                    [0u8; 512].as_ptr(),
                    pixels.as_ptr(),
                );
                d.hIcon = self.numbered;
            }
            if d.hIcon.is_null() {
                d.hIcon = LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1));
            }
            for (dest, c) in d.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
                *dest = c;
            }
            self.present =
                Shell_NotifyIconW(if self.present { NIM_MODIFY } else { NIM_ADD }, &d) != 0;
            self.last = Some((n, tip));
        }
    }
    pub fn open(&self) {
        unsafe {
            ShowWindow(self.window, SW_RESTORE);
            SetForegroundWindow(self.window);
        }
    }
    /// `toggle` holds the devices of the guest the mouse item acts on, when there is one.
    pub fn menu(
        &self,
        devices: impl IntoIterator<Item = (usize, String)>,
        toggle: Option<tidedesk_input_share::Mode>,
    ) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            for (slot, label) in devices {
                AppendMenuW(menu, MF_STRING, 5000 + slot, wide(&label).as_ptr());
            }
            if let Some(mode) = toggle {
                let checked = if mode.mouse() {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let label = wide("Mouse to this guest\tCtrl+Alt+M");
                AppendMenuW(menu, MF_STRING | checked, MOUSE, label.as_ptr());
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
            AppendMenuW(menu, MF_STRING, OPEN, wide("Open Keyboard Share").as_ptr());
            AppendMenuW(menu, MF_STRING, QUIT, wide("Quit Keyboard Share").as_ptr());
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.window);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.window,
                null(),
            ) as usize;
            DestroyMenu(menu);
            PostMessageW(self.window, WM_NULL, 0, 0);
            if id >= 5000 {
                PostMessageW(self.window, SELECT, id - 5000, 0);
            } else if id != 0 {
                PostMessageW(self.window, WM_COMMAND, id, 0);
            }
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data());
            if !self.numbered.is_null() {
                DestroyIcon(self.numbered);
            }
            for i in self.icons {
                if !i.is_null() {
                    DestroyIcon(i);
                }
            }
        }
    }
}
