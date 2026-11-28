use anyhow::{Result, bail};
use std::{
    cell::RefCell,
    mem::zeroed,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use tidedesk_input_share::{
    self as network, Cancel, Input, Mode, Notice, Peer,
    windows::{INPUT_TAG, WindowsOutput},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

mod capture;
struct Device {
    input: mpsc::SyncSender<Input>,
    updates: mpsc::Receiver<Notice>,
    cancel: Cancel,
    mode: Mode,
    name: String,
    latency: String,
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
    slots: [Option<Device>; 4],
    joining: Option<usize>,
    remote: String,
    selected: usize,
    pending: Option<usize>,
    hooks: Option<capture::Hooks>,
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
// Native COLORREF equivalents of TideDesk UI's BG, TEXT and ACCENT.
const BACKGROUND: u32 = 0x0022150d;
const TEXT: u32 = 0x00f6ede6;
const ACCENT: u32 = 0x00b0c333;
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
                "Host on the PC with the keyboard. Search hosts on the laptop.",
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
                "Search hosts",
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
                "Host a device",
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
                "Connected devices and their shortcuts appear here.",
                22,
                393,
                485,
                134,
                0,
                font,
            );
            let _ = pad;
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
                slots: Default::default(),
                joining: None,
                remote: String::new(),
                selected: 0,
                pending: None,
                hooks: None,
                font,
                heading,
                background: CreateSolidBrush(BACKGROUND),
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
        self.enabled(FIND, !busy && self.slots.iter().all(Option::is_none));
        self.enabled(VISIBLE, !busy && self.slots.iter().any(Option::is_none));
        self.enabled(STOP, busy || self.slots.iter().any(Option::is_some));
        self.enabled(ROUTE, self.slots[self.selected].is_some());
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
            self.hooks.take();
            self.emit(Input::Release);
            self.active = false;
            self.text(STATUS, "Connected. Input is local.");
            self.refresh();
        }
    }
    fn emit(&self, e: Input) {
        if let Some(device) = &self.slots[self.selected] {
            network::enqueue(&device.input, &device.cancel, e);
        }
    }
    fn switch(&mut self, slot: usize) {
        if self.slots[slot].is_none() {
            return;
        }
        let toggling_off = self.active && self.selected == slot;
        self.local();
        self.pending = if toggling_off { None } else { Some(slot) };
    }
    fn poll_devices(&mut self) {
        for i in 0..self.slots.len() {
            let msg = self.slots[i]
                .as_ref()
                .and_then(|d| d.updates.try_recv().ok());
            if let Some(Notice::Latency(median, p95)) = msg {
                if let Some(d) = self.slots[i].as_mut() {
                    d.latency = format!(
                        "  {:.1}/{:.1} ms",
                        median as f64 / 1000.,
                        p95 as f64 / 1000.
                    );
                }
                self.show_slots();
            }
            if let Some(Notice::End(reason)) = msg {
                if self.selected == i {
                    self.local();
                }
                if self.pending == Some(i) {
                    self.pending = None;
                }
                self.slots[i] = None;
                if self.slots[self.selected].is_none() {
                    self.selected = self.slots.iter().position(Option::is_some).unwrap_or(0);
                }
                unsafe {
                    UnregisterHotKey(self.hwnd, i as i32 + 1);
                }
                self.text(STATUS, &reason);
                self.show_slots();
                self.refresh();
            }
        }
        if let Some(i) = self.pending
            && capture::released()
        {
            self.pending = None;
            let Some(d) = &self.slots[i] else {
                return;
            };
            self.selected = i;
            match capture::Hooks::install(d.mode) {
                Ok(h) => {
                    self.hooks = Some(h);
                    self.active = true;
                    self.text(
                        STATUS,
                        &format!(
                            "Sharing {} with {}. F12 returns here.",
                            d.mode.label(),
                            d.name
                        ),
                    );
                }
                Err(e) => self.text(STATUS, &e.to_string()),
            }
            self.refresh();
        }
    }
    fn show_slots(&self) {
        let mut lines = vec!["Press a shortcut again to return here, or press F12.".to_owned()];
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(d) = slot {
                lines.push(format!(
                    "Ctrl+Alt+{}    {}    {}{}",
                    i + 1,
                    d.name,
                    d.mode.label(),
                    d.latency
                ));
            }
        }
        self.text(PAD, &lines.join("\r\n"));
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
        self.poll_devices();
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
                Notice::Remote(name) => self.remote = name,
                Notice::Latency(..) => {}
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
                    unsafe {
                        SendMessageW(
                            GetDlgItem(self.hwnd, KEY),
                            BM_SETCHECK,
                            mode.keys() as usize,
                            0,
                        );
                        SendMessageW(
                            GetDlgItem(self.hwnd, MOUSE),
                            BM_SETCHECK,
                            mode.mouse() as usize,
                            0,
                        );
                    }
                    self.choice = Some(choice);
                }
                Notice::Live(mode) => {
                    if let Some(i) = self.joining.take() {
                        self.pending = None;
                        self.local();
                        self.slots[i] = Some(Device {
                            input: self.events.take().unwrap(),
                            updates: self.updates.take().unwrap(),
                            cancel: self.cancel.clone(),
                            mode,
                            name: self.remote.clone(),
                            latency: String::new(),
                        });
                        self.selected = i;
                        self.text(CODE, "");
                        self.text(
                            STATUS,
                            &format!("Paired. Ctrl+Alt+{} switches to {}.", i + 1, self.remote),
                        );
                        self.show_slots();
                        self.refresh();
                        continue;
                    }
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
                    if let Some(i) = self.joining.take() {
                        unsafe {
                            UnregisterHotKey(self.hwnd, i as i32 + 1);
                        }
                    }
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
                    // Reserve the shortcut before advertising the matching slot's UDP port.
                    let Some(i) = (0..self.slots.len()).find(|&i| {
                        self.slots[i].is_none()
                            && RegisterHotKey(
                                self.hwnd,
                                i as i32 + 1,
                                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                                0x31 + i as u32,
                            ) != 0
                    }) else {
                        self.text(STATUS, "No device shortcut is available. Free one of Ctrl+Alt+1 through Ctrl+Alt+4 and try again.");
                        return;
                    };
                    self.pending = None;
                    self.local();
                    self.joining = Some(i);
                    self.remote.clear();
                    let (queue, rx) = mpsc::sync_channel(512);
                    self.events = Some(queue);
                    self.begin(move |tx, c| network::host(i, tx, c, rx));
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
                    self.text(STATUS, "Connecting to the selected host...");
                    self.begin(move |tx, c| {
                        network::connect(&peer, mode, tx, c, &mut WindowsOutput)
                    });
                }
                STOP => {
                    self.pending = None;
                    for d in self.slots.iter().flatten() {
                        d.cancel.store(true, Ordering::Release);
                    }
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
                ROUTE if self.slots[self.selected].is_some() => {
                    self.switch(self.selected);
                }
                _ => {}
            }
            self.refresh();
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
                WM_ERASEBKGND => {
                    let mut rect = zeroed();
                    GetClientRect(w, &mut rect);
                    FillRect(p as HDC, &rect, s.background);
                    Some(1)
                }
                WM_CTLCOLORSTATIC => {
                    SetBkColor(p as HDC, BACKGROUND);
                    SetTextColor(
                        p as HDC,
                        if GetDlgCtrlID(l as HWND) == 1 {
                            ACCENT
                        } else {
                            TEXT
                        },
                    );
                    Some(s.background as isize)
                }
                WM_COMMAND if (p >> 16) == 0 => {
                    s.action((p & 65535) as i32);
                    Some(0)
                }
                WM_CLOSE if s.updates.is_some() || s.slots.iter().any(Option::is_some) => {
                    s.closing = true;
                    s.action(STOP);
                    Some(0)
                }
                WM_TIMER => {
                    s.poll();
                    if s.closing && s.updates.is_none() && s.slots.iter().all(Option::is_none) {
                        PostMessageW(w, WM_CLOSE, 0, 0);
                    }
                    Some(0)
                }
                WM_HOTKEY if (1..=4).contains(&p) => {
                    s.switch(p - 1);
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
        SetFocus(GetDlgItem(w, FIND));
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if (WM_KEYFIRST..=WM_KEYLAST).contains(&m.message) && IsDialogMessageW(w, &m) != 0 {
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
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
