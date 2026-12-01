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
mod layout;
mod login;
mod profiles;
mod settings;
mod theme;
mod tray;
struct Device {
    number: usize,
    input: mpsc::SyncSender<Input>,
    updates: mpsc::Receiver<Notice>,
    cancel: Cancel,
    mode: Mode,
    name: String,
    latency: String,
    approved: Mode,
    digit: usize,
}
struct App {
    tray: tray::Tray,
    receiver_slot: Option<usize>,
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
    enrolled_listener: Option<(Vec<String>, std::time::Instant)>,
    enrolled_peer: Option<(String, std::path::PathBuf)>,
    login_guest: Option<login::Grant>,
    login_change: Option<(std::os::windows::io::OwnedHandle, bool)>,
    slots: Vec<Option<Device>>,
    joining_number: Option<usize>,
    joining: Option<usize>,
    remote: String,
    selected: usize,
    pending: Option<usize>,
    hooks: Option<capture::Hooks>,
    font: HFONT,
    heading: HFONT,
    background: HBRUSH,
    sidebar: HBRUSH,
    panel: HBRUSH,
    host_page: bool,
    settings_page: bool,
    profile_names: Vec<String>,
    stage: Option<layout::Stage>,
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
const SECTION: i32 = 114;
const NAV_HOST: i32 = 115;
const NAV_CONNECT: i32 = 116;
const REPAINT: u32 = WM_APP + 43;
use theme::{BACKGROUND, MUTED, PANEL, SIDEBAR, TEXT};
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
            control(hwnd, 1, "STATIC", "TideDesk", 52, 24, 130, 28, 0, font);
            control(hwnd, 2, "STATIC", "", 226, 32, 500, 42, 0, heading);
            control(
                hwnd,
                STATUS,
                "STATIC",
                "Choose the input devices to receive, then search for the computer they are connected to.",
                248,
                110,
                460,
                60,
                0,
                font,
            );
            control(hwnd, SECTION, "STATIC", "", 248, 177, 460, 23, 0, font);
            control(
                hwnd,
                3,
                "STATIC",
                "Keyboard Share",
                24,
                414,
                140,
                22,
                0,
                font,
            );
            control(hwnd, 4, "STATIC", &version(), 24, 440, 150, 23, 0, font);
            // Create controls in their keyboard-navigation order. Layout positions
            // only the controls needed for the current stage of pairing.
            let button = |id, title: &str, style| {
                control(
                    hwnd,
                    id,
                    "BUTTON",
                    title,
                    0,
                    0,
                    1,
                    1,
                    WS_TABSTOP
                        | if style == 0 {
                            BS_OWNERDRAW as u32
                        } else {
                            style
                        },
                    font,
                )
            };
            let host_tab = button(NAV_HOST, "This computer", 0);
            let connect_tab = button(NAV_CONNECT, "Connect", 0);
            MoveWindow(host_tab, 12, 78, 171, 39, 0);
            MoveWindow(connect_tab, 12, 122, 171, 39, 0);
            settings::controls(hwnd, font, &button);
            button(FIND, "Search hosts", 0);
            button(VISIBLE, "Host a device", 0);
            control(
                hwnd,
                LIST,
                "LISTBOX",
                "",
                0,
                0,
                1,
                1,
                WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY as u32,
                font,
            );
            // Themed checkboxes send NM_CUSTOMDRAW, which theme::checkbox answers.
            for (id, title) in [(KEY, "Keyboard"), (MOUSE, "Mouse")] {
                button(id, title, BS_AUTOCHECKBOX as u32);
            }
            // Every connection shares both; the keyboard always follows the active guest
            // and the host can turn the mouse off for one guest later.
            SendMessageW(GetDlgItem(hwnd, KEY), BM_SETCHECK, 1, 0);
            SendMessageW(GetDlgItem(hwnd, MOUSE), BM_SETCHECK, 1, 0);
            EnableWindow(GetDlgItem(hwnd, KEY), 0);
            button(PAIR, "Pair selected PC", 0);
            control(hwnd, CODE, "STATIC", "", 0, 0, 1, 1, 0, heading);
            button(CONFIRM, "Codes match", 0);
            button(STOP, "Stop", 0);
            button(ROUTE, "Start sharing", 0);
            button(LAN, "Allow this LAN...", 0);
            control(hwnd, PAD, "STATIC", "", 0, 0, 1, 1, 0, font);
            let mut s = Self {
                tray: tray::Tray::new(hwnd),
                receiver_slot: None,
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
                enrolled_listener: None,
                enrolled_peer: None,
                login_guest: login::Grant::load().ok(),
                login_change: None,
                slots: vec![None],
                joining_number: None,
                joining: None,
                remote: String::new(),
                selected: 0,
                pending: None,
                hooks: None,
                font,
                heading,
                background: CreateSolidBrush(BACKGROUND),
                sidebar: CreateSolidBrush(SIDEBAR),
                panel: CreateSolidBrush(PANEL),
                host_page: false,
                settings_page: false,
                profile_names: Vec::new(),
                stage: None,
            };
            s.refresh();
            s.register_toggles();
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
    fn navigation_allowed(&self, id: i32) -> bool {
        let idle = self.updates.is_none() && self.slots.iter().all(Option::is_none);
        let hosting =
            self.joining.is_some() || self.slots.iter().any(Option::is_some) || self.host_page;
        idle || (self.settings_page && (id == NAV_HOST) == hosting)
    }
    fn refresh(&mut self) {
        self.update_tray();
        layout::update(self);
        let busy = self.updates.is_some();
        for id in [FIND, VISIBLE, MOUSE] {
            self.enabled(id, !busy);
        }
        for id in [NAV_HOST, NAV_CONNECT] {
            self.enabled(id, self.navigation_allowed(id));
        }
        self.enabled(PAIR, !busy && !self.peers.is_empty());
        self.enabled(CONFIRM, self.choice.is_some());
        self.enabled(FIND, !busy && self.slots.iter().all(Option::is_none));
        self.enabled(VISIBLE, !busy);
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
    fn update_tray(&mut self) {
        let (slot, detail) = if self.active {
            (
                self.slots[self.selected].as_ref().unwrap().number,
                format!(
                    "Sharing with guest {} · {}",
                    self.slots[self.selected].as_ref().unwrap().number,
                    self.remote_name()
                ),
            )
        } else if self.live && self.receiver_slot.is_some() {
            let id = self.receiver_slot.unwrap();
            (id, format!("Connected as guest {id}"))
        } else if self.slots.iter().any(Option::is_some) {
            (0, "Connected · input on this PC".into())
        } else {
            (0, "Input on this PC".into())
        };
        self.tray
            .update(slot, format!("TideDesk Keyboard Share · {detail}"));
    }
    fn remote_name(&self) -> &str {
        self.slots[self.selected]
            .as_ref()
            .map_or("", |d| d.name.as_str())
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
        self.pending = if toggling_off || self.slots[slot].as_ref().is_some_and(|d| d.mode.0 == 0) {
            None
        } else {
            Some(slot)
        };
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
                let digit = self.slots[i].as_ref().unwrap().digit;
                self.slots[i] = None;
                if self.slots[self.selected].is_none() {
                    self.selected = self.slots.iter().position(Option::is_some).unwrap_or(0);
                }
                unsafe {
                    if digit != 0 {
                        UnregisterHotKey(self.hwnd, digit as i32);
                    }
                }
                if self.settings_page {
                    self.load_settings();
                }
                if !self.active && self.pending.is_none() && self.updates.is_none() {
                    self.text(STATUS, &format!("Input is local. {reason}"));
                }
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
                    self.emit(Input::Activate);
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
        for d in self.slots.iter().flatten() {
            let shortcut = if d.digit == 0 {
                String::new()
            } else {
                format!("Ctrl+Alt+{}", d.digit)
            };
            lines.push(format!(
                "Guest {}    {}    {}    {}{}",
                d.number,
                shortcut,
                d.name,
                d.mode.label(),
                d.latency
            ));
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
        login::poll(self);
        self.poll_devices();
        if self.updates.is_none()
            && self.slots.iter().all(Option::is_none)
            && let Some((args, retry_at)) = &mut self.enrolled_listener
            && std::time::Instant::now() >= *retry_at
        {
            // The ended session may hold the port for a moment; retry soon.
            *retry_at = std::time::Instant::now() + std::time::Duration::from_secs(1);
            let args = args.clone();
            if let Err(error) = self.start_enrolled(&args) {
                self.enrolled_listener = None;
                self.text(STATUS, &format!("{error:#}"));
            }
        }
        while let Some(msg) = self.updates.as_ref().and_then(|r| r.try_recv().ok()) {
            match msg {
                Notice::LoginGuest(cert, addr, mode) => {
                    let grant = login::Grant { cert, addr, mode };
                    if let Err(err) = grant.save() {
                        self.text(STATUS, &err.to_string());
                    }
                    self.login_guest = Some(grant);
                }
                Notice::LoginHost(dir, addr, mode) => {
                    let args = vec![
                        "--enrolled-host".into(),
                        dir.to_string_lossy().into_owned(),
                        addr.to_string(),
                        self.remote.clone(),
                        mode.0.to_string(),
                    ];
                    self.enrolled_peer = Some((self.remote.clone(), dir));
                    Self::save_enrolled(&args);
                    self.enrolled_listener = Some((args, std::time::Instant::now()));
                }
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
                Notice::GuestNumber(n) => {
                    if self.joining.is_some() {
                        self.joining_number = Some(n as usize);
                    } else {
                        self.receiver_slot = Some(n as usize);
                    }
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
                            approved: mode,
                            digit: 0,
                            number: self.joining_number.take().unwrap_or(i + 1),
                        });
                        self.selected = i;
                        self.restore_profile(i);
                        self.text(CODE, "");
                        self.text(
                            STATUS,
                            &if self.slots[i].as_ref().unwrap().digit == 0 {
                                format!(
                                    "Paired with {}. Select this guest from the tray.",
                                    self.remote
                                )
                            } else {
                                format!(
                                    "Paired. Ctrl+Alt+{} switches to {}.",
                                    self.slots[i].as_ref().unwrap().digit,
                                    self.remote
                                )
                            },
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
                            format!(
                                "Receiving {} as guest {}. Choose Stop to disconnect.",
                                mode.label(),
                                self.receiver_slot.unwrap_or(1)
                            )
                        },
                    );
                }
                Notice::End(s) => {
                    self.local();
                    self.joining = None;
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
    // The sign-in listener is saved so it starts again with the app, for a
    // receiver that dials this host before anyone can sign in on it.
    fn enrolled_record() -> Option<std::path::PathBuf> {
        Some(
            std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join("TideDesk Keyboard Share")
                .join("enrolled-host"),
        )
    }
    fn save_enrolled(args: &[String]) {
        if let Some(path) = Self::enrolled_record() {
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let _ = std::fs::write(path, args.join("\n"));
        }
    }
    fn load_enrolled() -> Option<Vec<String>> {
        let text = std::fs::read_to_string(Self::enrolled_record()?).ok()?;
        let args: Vec<String> = text.lines().map(str::to_owned).collect();
        (args.first().map(String::as_str) == Some("--enrolled-host")).then_some(args)
    }
    pub(super) fn forget_enrolled() {
        if let Some(path) = Self::enrolled_record() {
            let _ = std::fs::remove_file(path);
        }
    }
    // Explicit host mode for a receiver enrolled over an authenticated channel.
    fn start_enrolled(&mut self, args: &[String]) -> Result<()> {
        use anyhow::ensure;
        use std::{net::SocketAddrV4, path::Path};

        ensure!(
            matches!(args.len(), 4 | 5),
            "Expected enrollment directory, local endpoint and device name"
        );
        let dir = Path::new(&args[1]);
        let mode = Mode(args.get(4).map(|s| s.parse()).transpose()?.unwrap_or(3));
        ensure!((1..=3).contains(&mode.0), "Invalid peripheral selection");
        let endpoint: SocketAddrV4 = args[2].parse()?;
        ensure!(endpoint.ip().is_private(), "Choose a local network address");
        ensure!(
            (48372..=48375).contains(&endpoint.port()),
            "Choose a Keyboard Share host port"
        );
        let slot = usize::from(endpoint.port() - 48372);
        let peer = network::enrollment::peer(dir)?;
        let identity = network::enrollment::identity(dir)?;
        let number = network::guest_numbers::number_for(peer.as_ref(), (slot + 1) as u32)?;
        self.joining_number = Some(number as usize);
        self.slots.resize_with(slot + 1, || None);
        self.host_page = true;
        self.joining = Some(slot);
        self.remote = args[3].clone();
        let (queue, events) = mpsc::sync_channel(512);
        self.events = Some(queue);
        self.text(STATUS, "Waiting for the enrolled receiver...");
        self.begin(move |notice, cancel| {
            network::remembered::host(
                endpoint.into(),
                &identity,
                &peer,
                mode,
                notice,
                cancel,
                events,
            )
        });
        Ok(())
    }
    fn action(&mut self, id: i32) {
        unsafe {
            match id {
                login::APPLY => {
                    if let Err(err) = login::apply(self) {
                        self.text(STATUS, &format!("{err:#}"));
                    }
                }
                settings::NAV if !self.settings_page && self.choice.is_none() => {
                    self.local();
                    self.pending = None;
                    self.settings_page = true;
                    self.load_settings();
                }
                settings::SAVE | settings::FORGET => {
                    if let Err(e) = self.change_profile(id) {
                        self.text(STATUS, &e.to_string());
                    }
                }
                LAN => {
                    use crate::lan_permission::Outcome;
                    match crate::lan_permission::request(self.hwnd) {
                        Ok(Outcome::AlreadyAllowed) => self.text(
                            STATUS,
                            "This network already allows Keyboard Share. Nothing to change.",
                        ),
                        Ok(_) => {}
                        Err(e) => self.text(STATUS, &e.to_string()),
                    }
                }
                NAV_CONNECT | NAV_HOST if self.navigation_allowed(id) => {
                    self.settings_page = false;
                    self.host_page = id == NAV_HOST;
                    self.stage = None;
                    if self.updates.is_some() || self.slots.iter().any(Option::is_some) {
                        self.refresh();
                        return;
                    }
                    self.text(STATUS, if self.host_page {
                        "Choose Host a device, then search for this PC from the computer you want to control."
                    } else {
                        "Choose the input devices to receive, then search for the computer they are connected to."
                    });
                }
                FIND if self.updates.is_none() => {
                    self.peers.clear();
                    SendMessageW(GetDlgItem(self.hwnd, LIST), LB_RESETCONTENT, 0, 0);
                    self.text(STATUS, "Searching for visible computers on your network…");
                    self.begin(network::search);
                }
                VISIBLE if self.updates.is_none() => {
                    let i = self
                        .slots
                        .iter()
                        .position(Option::is_none)
                        .unwrap_or(self.slots.len());
                    if i == self.slots.len() {
                        self.slots.push(None);
                    }
                    self.joining_number = None;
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
                    self.receiver_slot = peer.guest_number();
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
                    self.enrolled_listener = None;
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
                // A handler is showing the window; paint the background once it returns.
                return (msg == WM_ERASEBKGND && PostMessageW(w, REPAINT, 0, 0) != 0).then_some(1);
            };
            let s = app.as_mut()?;
            match msg {
                REPAINT => {
                    RedrawWindow(
                        w,
                        null(),
                        null_mut(),
                        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                    );
                    Some(0)
                }
                m if m != 0 && m == s.tray.recreated => {
                    s.tray.present = false;
                    s.update_tray();
                    Some(0)
                }
                tray::SELECT if s.slots.get(p).is_some_and(Option::is_some) => {
                    s.switch(p);
                    Some(0)
                }
                tray::CALLBACK => {
                    match l as u32 {
                        WM_LBUTTONUP => s.tray.open(),
                        WM_RBUTTONUP => s.tray.menu(
                            s.slots.iter().enumerate().filter_map(|(i, d)| {
                                d.as_ref()
                                    .map(|d| (i, format!("Guest {} · {}", d.number, d.name)))
                            }),
                            s.toggle_state(),
                        ),
                        _ => {}
                    }
                    Some(0)
                }
                WM_COMMAND if p == tray::OPEN => {
                    s.tray.open();
                    Some(0)
                }
                WM_COMMAND if p == tray::QUIT => {
                    s.closing = true;
                    PostMessageW(w, WM_CLOSE, 0, 0);
                    Some(0)
                }
                // Updates and sign-out end the session; Windows waits on a tray app that stays.
                WM_ENDSESSION if p != 0 => std::process::exit(0),
                WM_CLOSE if s.tray.present && !s.closing => {
                    ShowWindow(w, SW_HIDE);
                    Some(0)
                }
                WM_ERASEBKGND => {
                    theme::paint(s, p as HDC);
                    Some(1)
                }
                WM_DRAWITEM => {
                    let item = &*(l as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
                    if item.CtlType == windows_sys::Win32::UI::Controls::ODT_COMBOBOX {
                        theme::combo_item(item, s.font);
                    } else {
                        theme::button(s, item);
                    }
                    Some(1)
                }
                WM_NOTIFY => {
                    use windows_sys::Win32::UI::Controls::{NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR};
                    let hdr = &*(l as *const NMHDR);
                    (hdr.code == NM_CUSTOMDRAW && theme::is_checkbox(hdr.idFrom as i32))
                        .then(|| theme::checkbox(s, &*(l as *const NMCUSTOMDRAW)))
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => {
                    let id = GetDlgCtrlID(l as HWND);
                    let (color, brush) = match id {
                        1 => (SIDEBAR, s.sidebar),
                        2 => (BACKGROUND, s.background),
                        _ => (PANEL, s.panel),
                    };
                    SetBkColor(p as HDC, color);
                    SetTextColor(
                        p as HDC,
                        if matches!(id, STATUS | SECTION | 3) {
                            MUTED
                        } else {
                            TEXT
                        },
                    );
                    Some(brush as isize)
                }
                WM_COMMAND
                    if (p & 65535) as i32 == settings::COMPUTER
                        && (p >> 16) == CBN_SELCHANGE as usize =>
                {
                    s.show_profile();
                    Some(0)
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
                WM_HOTKEY if (1..=9).contains(&p) => {
                    s.switch_digit(p);
                    Some(0)
                }
                WM_HOTKEY if p == settings::TOGGLE_MOUSE as usize => {
                    s.toggle_mouse();
                    Some(0)
                }
                WM_COMMAND if p == tray::MOUSE => {
                    s.toggle_mouse();
                    Some(0)
                }
                _ => None,
            }
        });
        handled.unwrap_or_else(|| DefWindowProcW(w, msg, p, l))
    }
}
// The installed package's version, as Windows Settings shows it; the crate version unpackaged.
fn version() -> String {
    use windows_sys::Win32::Storage::Packaging::Appx::{GetCurrentPackageId, PACKAGE_ID};
    let mut len = 0u32;
    unsafe { GetCurrentPackageId(&mut len, null_mut()) };
    if len as usize >= size_of::<PACKAGE_ID>() {
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if unsafe { GetCurrentPackageId(&mut len, buf.as_mut_ptr().cast()) } == 0 {
            let id = unsafe { std::ptr::read_unaligned(buf.as_ptr().cast::<PACKAGE_ID>()) };
            let v = unsafe { id.version.Anonymous.Anonymous };
            return format!("Version {}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision);
        }
    }
    format!("Version {}", env!("CARGO_PKG_VERSION"))
}
pub fn run() {
    unsafe {
        let instance = GetModuleHandleW(null());
        let cls = wide("TideDeskInputShareRust");
        let mut args: Vec<_> = std::env::args().skip(1).collect();
        // The sign-in startup task starts a host in the tray; a second start shows the first.
        let tray_only = args.first().map(String::as_str) == Some("--tray");
        if tray_only {
            args.remove(0);
        }
        let running = FindWindowW(cls.as_ptr(), null());
        if !running.is_null() {
            if !tray_only {
                ShowWindow(running, SW_RESTORE);
                SetForegroundWindow(running);
            }
            return;
        }
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = instance;
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = cls.as_ptr();
        wc.hbrBackground = GetStockObject(WHITE_BRUSH) as HBRUSH;
        wc.hIcon = LoadIconW(instance, std::ptr::without_provenance(1));
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&wc);
        let w = CreateWindowExW(
            0,
            cls.as_ptr(),
            wide("TideDesk Keyboard Share").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            790,
            520,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if w.is_null() {
            return;
        }
        APP.with(|c| *c.borrow_mut() = Some(App::new(w)));
        if args.is_empty()
            && let Some(saved) = App::load_enrolled()
        {
            args = saved;
        }
        if args.first().map(String::as_str) == Some("--enrolled-host") {
            APP.with(|cell| {
                let mut state = cell.borrow_mut();
                let app = state.as_mut().unwrap();
                if let Err(error) = app.start_enrolled(&args) {
                    app.text(STATUS, &format!("{error:#}"));
                } else {
                    app.enrolled_peer = Some((args[3].clone(), (&args[1]).into()));
                    app.enrolled_listener = Some((args, std::time::Instant::now()));
                }
            });
        }
        SetTimer(w, 1, 70, None);
        let in_tray = APP.with(|c| c.borrow().as_ref().is_some_and(|a| a.tray.present));
        // Without a tray icon there would be no way back to a hidden window.
        if !(tray_only && in_tray) {
            ShowWindow(w, SW_SHOW);
        }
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
                DeleteObject(s.panel);
                DeleteObject(s.sidebar);
            }
        });
    }
}
