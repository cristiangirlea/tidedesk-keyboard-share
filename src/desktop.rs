use crate::network::{self, Cancel, Input, Mode, Notice, Output, Peer};
use anyhow::{Result, bail};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

struct WindowsOutput;
impl Output for WindowsOutput {
    fn apply(&mut self, event: Input) -> Result<()> {
        unsafe {
            let mut input: INPUT = zeroed();
            match event {
                Input::Key(scan, down) => {
                    input.r#type = INPUT_KEYBOARD;
                    input.Anonymous.ki = KEYBDINPUT {
                        wScan: scan & 255,
                        dwFlags: KEYEVENTF_SCANCODE
                            | if scan > 255 { KEYEVENTF_EXTENDEDKEY } else { 0 }
                            | if down { 0 } else { KEYEVENTF_KEYUP },
                        ..zeroed()
                    };
                }
                Input::Move(x, y) => {
                    input.r#type = INPUT_MOUSE;
                    input.Anonymous.mi = MOUSEINPUT {
                        dx: x as i32,
                        dy: y as i32,
                        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        ..zeroed()
                    };
                }
                Input::Button(b, down) => {
                    input.r#type = INPUT_MOUSE;
                    input.Anonymous.mi.dwFlags = match (b, down) {
                        (0, true) => MOUSEEVENTF_LEFTDOWN,
                        (0, false) => MOUSEEVENTF_LEFTUP,
                        (1, true) => MOUSEEVENTF_RIGHTDOWN,
                        (1, false) => MOUSEEVENTF_RIGHTUP,
                        (2, true) => MOUSEEVENTF_MIDDLEDOWN,
                        (2, false) => MOUSEEVENTF_MIDDLEUP,
                        _ => bail!("Unknown mouse button"),
                    };
                }
                Input::Wheel(v) => {
                    input.r#type = INPUT_MOUSE;
                    input.Anonymous.mi = MOUSEINPUT {
                        dwFlags: MOUSEEVENTF_WHEEL,
                        mouseData: v as i32 as u32,
                        ..zeroed()
                    };
                }
                _ => return Ok(()),
            }
            if SendInput(1, &input, size_of::<INPUT>() as i32) != 1 {
                bail!(
                    "Windows could not deliver input. Choose a regular desktop app on the receiver."
                )
            }
            Ok(())
        }
    }
}
struct App {
    hwnd: HWND,
    peers: Vec<Peer>,
    updates: Option<mpsc::Receiver<Notice>>,
    cancel: Cancel,
    choice: Option<mpsc::Sender<bool>>,
    events: Option<mpsc::SyncSender<Input>>,
    mode: Mode,
    live: bool,
    active: bool,
    closing: bool,
    mouse_buttons: u8,
    font: HFONT,
    heading: HFONT,
    background: HBRUSH,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
const FIND: i32 = 101;
const VISIBLE: i32 = 102;
const LIST: i32 = 103;
const PAIR: i32 = 104;
const KEY: i32 = 105;
const MOUSE: i32 = 106;
const CONFIRM: i32 = 107;
const STOP: i32 = 108;
const ROUTE: i32 = 109;
const STATUS: i32 = 110;
const CODE: i32 = 111;
const PAD: i32 = 112;
const LAN: i32 = 113;
const WHITE: u32 = 0x00ffffff;
#[allow(clippy::too_many_arguments)] // Mirrors the Win32 control placement and styles.
unsafe fn control(
    w: HWND,
    id: i32,
    class: &str,
    label: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    style: u32,
    font: HFONT,
) -> HWND {
    unsafe {
        let c = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            width,
            height,
            w,
            id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(c, WM_SETFONT, font as usize, 1);
        c
    }
}
impl App {
    unsafe fn new(hwnd: HWND) -> Self {
        unsafe {
            let make_font = |height, weight| {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    wide("Segoe UI").as_ptr(),
                )
            };
            let font = make_font(-17, 400);
            let heading = make_font(-27, 600);
            control(
                hwnd,
                1,
                "STATIC",
                "TideDesk Keyboard Share",
                22,
                14,
                495,
                39,
                0,
                heading,
            );
            control(
                hwnd,
                STATUS,
                "STATIC",
                "Choose a computer or make this PC visible.",
                22,
                58,
                493,
                49,
                0,
                font,
            );
            control(
                hwnd,
                FIND,
                "BUTTON",
                "Search nearby",
                22,
                113,
                165,
                34,
                WS_TABSTOP,
                font,
            );
            control(
                hwnd,
                VISIBLE,
                "BUTTON",
                "Make this PC visible",
                197,
                113,
                200,
                34,
                WS_TABSTOP,
                font,
            );
            control(
                hwnd,
                LIST,
                "LISTBOX",
                "",
                22,
                158,
                485,
                81,
                WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY as u32,
                font,
            );
            control(
                hwnd,
                KEY,
                "BUTTON",
                "Keyboard",
                22,
                249,
                120,
                30,
                BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                font,
            );
            control(
                hwnd,
                MOUSE,
                "BUTTON",
                "Mouse",
                151,
                249,
                100,
                30,
                BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                font,
            );
            SendMessageW(GetDlgItem(hwnd, KEY), BM_SETCHECK, 1, 0);
            control(
                hwnd,
                PAIR,
                "BUTTON",
                "Pair selected PC",
                324,
                245,
                183,
                35,
                WS_TABSTOP,
                font,
            );
            control(hwnd, CODE, "STATIC", "", 22, 292, 206, 39, 0, heading);
            control(
                hwnd,
                CONFIRM,
                "BUTTON",
                "Codes match",
                244,
                292,
                135,
                35,
                WS_TABSTOP,
                font,
            );
            control(
                hwnd, STOP, "BUTTON", "Stop", 389, 292, 118, 35, WS_TABSTOP, font,
            );
            control(
                hwnd,
                ROUTE,
                "BUTTON",
                "Start sharing",
                22,
                342,
                190,
                35,
                WS_TABSTOP,
                font,
            );
            control(
                hwnd,
                LAN,
                "BUTTON",
                "Allow this LAN...",
                244,
                342,
                177,
                35,
                WS_TABSTOP,
                font,
            );
            let pad = control(
                hwnd,
                PAD,
                "STATIC",
                "Mouse area   •   F12 returns control",
                22,
                393,
                485,
                134,
                1 | WS_BORDER,
                font,
            );
            EnableWindow(pad, 0);
            let s = Self {
                hwnd,
                peers: vec![],
                updates: None,
                cancel: Arc::new(AtomicBool::new(false)),
                choice: None,
                events: None,
                mode: Mode(0),
                live: false,
                active: false,
                closing: false,
                mouse_buttons: 0,
                font,
                heading,
                background: CreateSolidBrush(WHITE),
            };
            s.refresh();
            s
        }
    }
    fn text(&self, id: i32, s: &str) {
        unsafe {
            SetWindowTextW(GetDlgItem(self.hwnd, id), wide(s).as_ptr());
        }
    }
    fn enabled(&self, id: i32, b: bool) {
        unsafe {
            EnableWindow(GetDlgItem(self.hwnd, id), b as i32);
        }
    }
    fn refresh(&self) {
        let busy = self.updates.is_some();
        for id in [FIND, VISIBLE, KEY, MOUSE] {
            self.enabled(id, !busy);
        }
        self.enabled(PAIR, !busy && !self.peers.is_empty());
        self.enabled(CONFIRM, self.choice.is_some());
        self.enabled(STOP, busy);
        self.enabled(ROUTE, self.live && self.events.is_some());
        self.text(
            ROUTE,
            if self.active {
                "Return to this PC"
            } else {
                "Start sharing"
            },
        );
    }
    fn local(&mut self) {
        if self.active {
            self.active = false;
            self.emit(Input::Release);
            self.mouse_buttons = 0;
            unsafe {
                ReleaseCapture();
            }
            self.text(STATUS, "Connected. Input is local.");
            self.refresh();
        }
    }
    fn emit(&self, e: Input) {
        if let Some(q) = &self.events {
            network::enqueue(q, &self.cancel, e);
        }
    }
    fn begin(
        &mut self,
        job: impl FnOnce(&mpsc::Sender<Notice>, &Cancel) -> Result<()> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.updates = Some(rx);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        thread::spawn(move || {
            let res = job(&tx, &cancel);
            let msg = if cancel.load(Ordering::Acquire) {
                "Stopped. Input is local.".into()
            } else {
                match res {
                    Ok(()) => "Search complete. Select a computer to pair.".into(),
                    Err(e) => format!("{e:#}"),
                }
            };
            let _ = tx.send(Notice::End(msg));
        });
        self.refresh();
    }
    fn poll(&mut self) {
        while let Some(msg) = self.updates.as_ref().and_then(|r| r.try_recv().ok()) {
            match msg {
                Notice::Found(p) => {
                    let name = format!("{}   ({})", p.name, p.addr.ip());
                    unsafe {
                        SendMessageW(
                            GetDlgItem(self.hwnd, LIST),
                            LB_ADDSTRING,
                            0,
                            wide(&name).as_ptr() as isize,
                        );
                        if self.peers.is_empty() {
                            SendMessageW(GetDlgItem(self.hwnd, LIST), LB_SETCURSEL, 0, 0);
                        }
                    }
                    self.peers.push(p);
                }
                Notice::Status(s) => self.text(STATUS, &s),
                Notice::Compare(code, mode, choice) => {
                    self.text(
                        STATUS,
                        &format!(
                            "Compare both codes before allowing {}. Choose Stop if they differ.",
                            mode.label()
                        ),
                    );
                    self.text(CODE, &code);
                    self.choice = Some(choice);
                }
                Notice::Live(mode) => {
                    self.live = true;
                    self.mode = mode;
                    self.text(CODE, "");
                    self.text(
                        STATUS,
                        &if self.events.is_some() {
                            format!("Paired for {}. Choose Start sharing.", mode.label())
                        } else {
                            format!("Receiving {}. Choose Stop to disconnect.", mode.label())
                        },
                    );
                }
                Notice::End(s) => {
                    self.local();
                    self.live = false;
                    self.choice = None;
                    self.events = None;
                    self.updates = None;
                    self.text(CODE, "");
                    self.text(STATUS, &s);
                }
            }
            self.refresh();
        }
    }
    fn action(&mut self, id: i32) {
        unsafe {
            match id {
                LAN => {
                    if let Err(e) = crate::lan_permission::request(self.hwnd) {
                        self.text(STATUS, &e.to_string())
                    }
                }
                FIND if self.updates.is_none() => {
                    self.peers.clear();
                    SendMessageW(GetDlgItem(self.hwnd, LIST), LB_RESETCONTENT, 0, 0);
                    self.text(STATUS, "Searching for visible computers on your network…");
                    self.begin(network::search);
                }
                VISIBLE if self.updates.is_none() => {
                    self.text(STATUS, "Opening a local receiver…");
                    self.begin(|tx, c| network::visible(tx, c, &mut WindowsOutput));
                }
                PAIR if self.updates.is_none() => {
                    let i = SendMessageW(GetDlgItem(self.hwnd, LIST), LB_GETCURSEL, 0, 0) as usize;
                    let Some(peer) = self.peers.get(i).cloned() else {
                        return;
                    };
                    let checked =
                        |id| SendMessageW(GetDlgItem(self.hwnd, id), BM_GETCHECK, 0, 0) == 1;
                    let mode = Mode(checked(KEY) as u8 + 2 * checked(MOUSE) as u8);
                    if mode.0 == 0 {
                        self.text(STATUS, "Select Keyboard, Mouse, or both.");
                        return;
                    }
                    let (queue, rx) = mpsc::sync_channel(192);
                    self.events = Some(queue);
                    self.text(STATUS, "Connecting to the selected computer…");
                    self.begin(move |tx, c| network::connect(&peer, mode, tx, c, rx));
                }
                STOP => {
                    self.local();
                    self.cancel.store(true, Ordering::Release);
                    if let Some(c) = self.choice.take() {
                        let _ = c.send(false);
                    }
                    self.text(STATUS, "Stopping…");
                }
                CONFIRM => {
                    if let Some(c) = self.choice.take() {
                        let _ = c.send(true);
                        self.text(STATUS, "Waiting for the other computer to confirm…");
                    }
                }
                ROUTE if self.live && self.events.is_some() => {
                    if self.active {
                        self.local()
                    } else {
                        self.active = true;
                        SetFocus(self.hwnd);
                        self.text(
                            STATUS,
                            &format!(
                                "Sharing {}. F12 returns control to this PC.",
                                self.mode.label()
                            ),
                        );
                    }
                }
                _ => {}
            }
            self.refresh();
        }
    }
    fn mouse(&mut self, msg: u32, p: WPARAM, l: LPARAM) {
        if !self.active || !self.mode.mouse() {
            return;
        }
        let mut x = (l as i16) as i32;
        let mut y = ((l >> 16) as i16) as i32;
        if msg == WM_MOUSEWHEEL {
            let mut pt = POINT { x, y };
            unsafe {
                ScreenToClient(self.hwnd, &mut pt);
            }
            x = pt.x;
            y = pt.y;
        }
        let inside = (22..507).contains(&x) && (393..527).contains(&y);
        if !inside && self.mouse_buttons == 0 {
            return;
        }
        let nx = ((x - 22).clamp(0, 484) * 65535 / 484) as u16;
        let ny = ((y - 393).clamp(0, 133) * 65535 / 133) as u16;
        match msg {
            WM_MOUSEMOVE => self.emit(Input::Move(nx, ny)),
            WM_MOUSEWHEEL => self.emit(Input::Wheel((p >> 16) as i16)),
            _ => {
                let (b, down) = match msg {
                    WM_LBUTTONDOWN => (0, true),
                    WM_LBUTTONUP => (0, false),
                    WM_RBUTTONDOWN => (1, true),
                    WM_RBUTTONUP => (1, false),
                    WM_MBUTTONDOWN => (2, true),
                    WM_MBUTTONUP => (2, false),
                    _ => return,
                };
                self.emit(Input::Move(nx, ny));
                self.emit(Input::Button(b, down));
                unsafe {
                    if down {
                        self.mouse_buttons |= 1 << b;
                        SetCapture(self.hwnd);
                    } else {
                        self.mouse_buttons &= !(1 << b);
                        if self.mouse_buttons == 0 {
                            ReleaseCapture();
                        }
                    }
                }
            }
        }
    }
}
unsafe extern "system" fn proc(w: HWND, msg: u32, p: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CREATE {
            return 0;
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        let handled = APP.with(|cell| {
            let Ok(mut app) = cell.try_borrow_mut() else {
                return None;
            };
            let s = app.as_mut()?;
            match msg {
                WM_CTLCOLORSTATIC => {
                    SetBkColor(p as HDC, WHITE);
                    SetTextColor(p as HDC, 0x00433625);
                    Some(s.background as isize)
                }
                WM_COMMAND if (p >> 16) == 0 => {
                    s.action((p & 65535) as i32);
                    Some(0)
                }
                WM_CLOSE if s.updates.is_some() => {
                    s.closing = true;
                    s.action(STOP);
                    Some(0)
                }
                WM_TIMER => {
                    s.poll();
                    if s.closing && s.updates.is_none() {
                        PostMessageW(w, WM_CLOSE, 0, 0);
                    }
                    Some(0)
                }
                WM_ACTIVATE if p & 65535 == 0 => {
                    s.local();
                    Some(0)
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
                | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEWHEEL => {
                    s.mouse(msg, p, l);
                    Some(0)
                }
                _ => None,
            }
        });
        handled.unwrap_or_else(|| DefWindowProcW(w, msg, p, l))
    }
}
pub fn run() {
    unsafe {
        let instance = GetModuleHandleW(null());
        let cls = wide("TideDeskInputShareRust");
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = instance;
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = cls.as_ptr();
        wc.hbrBackground = GetStockObject(WHITE_BRUSH) as HBRUSH;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&wc);
        let w = CreateWindowExW(
            0,
            cls.as_ptr(),
            wide("TideDesk Keyboard Share (QUIC preview)").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            548,
            590,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if w.is_null() {
            return;
        }
        APP.with(|c| *c.borrow_mut() = Some(App::new(w)));
        SetTimer(w, 1, 70, None);
        ShowWindow(w, SW_SHOW);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            let consumed = APP.with(|c| {
                let mut b = c.borrow_mut();
                let s = b.as_mut().unwrap();
                if !s.active
                    || GetForegroundWindow() != w
                    || !matches!(
                        m.message,
                        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
                    )
                {
                    return false;
                }
                let down = matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN);
                if m.wParam == VK_F12 as usize {
                    if down {
                        s.local();
                    }
                    return true;
                }
                if !s.mode.keys() {
                    return false;
                }
                let scan = ((m.lParam >> 16) & 0x1ff) as u16;
                if (1..=127).contains(&(scan & 255)) {
                    s.emit(Input::Key(scan, down));
                }
                true
            });
            if !consumed {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        APP.with(|c| {
            if let Some(s) = c.borrow_mut().take() {
                s.cancel.store(true, Ordering::Release);
                DeleteObject(s.font);
                DeleteObject(s.heading);
                DeleteObject(s.background);
            }
        });
    }
}
