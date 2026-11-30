mod host;
use anyhow::{Context, Result};
use std::{
    ffi::{CStr, CString, c_char},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use tidedesk_input_share::{self as share, Mode, Notice, macos::MacOutput};

unsafe extern "C" {
    fn tks_app_init();
    fn tks_choose(
        title: *const c_char,
        message: *const c_char,
        items: *const *const c_char,
        count: i32,
        action: *const c_char,
    ) -> i32;
    fn tks_address() -> *mut c_char;
    fn tks_free(p: *mut c_char);
    fn tks_confirm(code: *const c_char, message: *const c_char) -> i32;
    fn tks_error(message: *const c_char);
    fn tks_status(message: *const c_char, state: i32, guest: i32);
    fn tks_menu_action() -> i32;
    fn tks_closed() -> i32;
}
fn string(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap()
}
fn choose(title: &str, message: &str, items: &[String], action: &str) -> Option<usize> {
    let items: Vec<_> = items.iter().map(|s| string(s)).collect();
    let pointers: Vec<_> = items.iter().map(|s| s.as_ptr()).collect();
    let index = unsafe {
        tks_choose(
            string(title).as_ptr(),
            string(message).as_ptr(),
            pointers.as_ptr(),
            pointers.len() as i32,
            string(action).as_ptr(),
        )
    };
    usize::try_from(index).ok().filter(|&i| i < items.len())
}
pub fn main() {
    unsafe { tks_app_init() };
    if let Err(e) = run() {
        unsafe { tks_error(string(&format!("{e:#}")).as_ptr()) };
    }
}
fn run() -> Result<()> {
    if std::env::args().any(|arg| arg == "--host") {
        return host::run();
    }
    let roles = ["Receive on this Mac", "Share from this Mac"].map(str::to_owned);
    match choose(
        "TideDesk Keyboard Share",
        "Where are the keyboard and mouse connected?",
        &roles,
        "Continue",
    ) {
        Some(1) => return host::run(),
        Some(0) => {}
        _ => return Ok(()),
    }
    loop {
        let result = receive_once();
        if let Err(err) = result {
            unsafe { tks_error(string(&format!("{err:#}")).as_ptr()) };
        }
        unsafe { tks_status(string("Disconnected").as_ptr(), 0, 0) };
        loop {
            unsafe { tks_closed() };
            match unsafe { tks_menu_action() } {
                1 => break,
                2 => return Ok(()),
                _ => thread::sleep(Duration::from_millis(30)),
            }
        }
    }
}
struct ReceiverOutput {
    output: MacOutput,
    route: mpsc::Sender<bool>,
    active: bool,
}
impl share::Output for ReceiverOutput {
    fn route_changed(&mut self, active: bool) {
        if self.active != active {
            self.active = active;
            let _ = self.route.send(active);
        }
    }
    fn apply(&mut self, input: share::Input) -> Result<()> {
        self.route_changed(true);
        self.output.apply(input)
    }
    fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
        self.route_changed(true);
        self.output.apply_moves(moves)
    }
}
fn receive_once() -> Result<()> {
    let modes = ["Keyboard and mouse", "Keyboard", "Mouse"].map(str::to_owned);
    let Some(i) = choose(
        "Receive on this Mac",
        "Choose the devices to share with this Mac.",
        &modes,
        "Search Hosts",
    ) else {
        return Ok(());
    };
    let mode = [Mode(3), Mode(1), Mode(2)][i];
    MacOutput::request_access()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    if share::search(&tx, &cancel).is_err() {
        let p = unsafe { tks_address() };
        if p.is_null() {
            return Ok(());
        }
        let addr = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { tks_free(p) };
        share::search_address(
            addr.trim().parse().context("Enter an IPv4 address")?,
            &tx,
            &cancel,
        )?;
    }
    let peers: Vec<_> = rx
        .try_iter()
        .filter_map(|notice| {
            if let Notice::Found(p) = notice {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    let names = peers
        .iter()
        .map(|p| format!("{} ({})", p.name, p.addr.ip()))
        .collect::<Vec<_>>();
    let Some(i) = choose(
        "Pair with a host",
        "Choose the computer with the physical keyboard or mouse.",
        &names,
        "Pair",
    ) else {
        return Ok(());
    };
    let peer = &peers[i];
    thread::scope(|scope| -> Result<()> {
        let (routes, states) = mpsc::channel();
        let worker = scope.spawn(|| {
            let mut output = ReceiverOutput {
                output: MacOutput::open()?,
                route: routes,
                active: false,
            };
            share::connect(peer, mode, &tx, &cancel, &mut output)
        });
        let mut guest = peer.guest_number().unwrap_or(0) as i32;
        let mut stopped = false;
        while !worker.is_finished() {
            if let Ok(n) = rx.recv_timeout(Duration::from_millis(30)) {
                match n {
                    Notice::Compare(code, _, choice) => {
                        let msg = format!(
                            "Compare this code on {} before sharing its {}.",
                            peer.addr.ip(),
                            mode.label()
                        );
                        let yes =
                            unsafe { tks_confirm(string(&code).as_ptr(), string(&msg).as_ptr()) }
                                != 0;
                        let _ = choice.send(yes);
                        if !yes {
                            stopped = true;
                            break;
                        }
                    }
                    Notice::GuestNumber(n) => guest = n as i32,
                    Notice::Live(_) => {
                        let msg = format!(
                            "Connected to {}. Waiting for the host to switch.",
                            peer.addr.ip()
                        );
                        unsafe { tks_status(string(&msg).as_ptr(), 1, guest) };
                    }
                    _ => {}
                }
            }
            for active in states.try_iter() {
                let msg = if active {
                    format!("Receiving {} from {}.", mode.label(), peer.addr.ip())
                } else {
                    format!(
                        "Connected to {}. Input is local on the host.",
                        peer.addr.ip()
                    )
                };
                unsafe { tks_status(string(&msg).as_ptr(), if active { 2 } else { 1 }, guest) };
            }
            if unsafe { tks_closed() } != 0 {
                stopped = true;
                break;
            }
        }
        cancel.store(true, Ordering::Release);
        let result = worker
            .join()
            .map_err(|_| anyhow::anyhow!("Connection worker stopped"))?;
        if stopped { Ok(()) } else { result }
    })
}
