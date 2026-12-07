mod host;
use anyhow::{Context, Result, bail};
use std::{
    ffi::{CStr, CString, c_char},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tidedesk_input_share::{
    self as share, Mode, Notice,
    macos::MacOutput,
    remembered,
    saved_host::{GuestStore, SavedHost},
};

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
    fn tks_status(message: *const c_char, state: i32, guest: i32, saved: *const c_char);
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
// Menu commands from dialogs.m.
const PAIR: i32 = 1;
const QUIT: i32 = 2;
const STOP: i32 = 3;
const FORGET: i32 = 4;
const RECONNECT: i32 = 5;
// Status states from dialogs.m.
const OFFLINE: i32 = 0;
const STANDBY: i32 = 1;
const ACTIVE: i32 = 2;
const WAITING: i32 = 3;

fn status(message: &str, state: i32, guest: i32, saved: Option<&SavedHost>) {
    let name = string(saved.map_or("", |h| h.name.as_str()));
    unsafe { tks_status(string(message).as_ptr(), state, guest, name.as_ptr()) };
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
    let store = GuestStore::user()?;
    // A start at sign-in and a start from Finder must not both dial the saved host.
    let lock = std::fs::File::create(store.dir().join("app.lock"))?;
    if lock.try_lock().is_err() {
        bail!("Keyboard Share is already running. Use its icon in the menu bar.");
    }
    // A GUI app has no console, so say why pairing is needed again.
    let mut saved = store.load().unwrap_or_else(|e| {
        let msg = format!("The saved host could not be read, so pair again: {e:#}");
        unsafe { tks_error(string(&msg).as_ptr()) };
        None
    });
    let at_sign_in = std::env::args().any(|arg| arg == "--reconnect");
    if !(at_sign_in && saved.is_some()) {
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
    }
    let mut next = if saved.is_some() { RECONNECT } else { PAIR };
    loop {
        let (result, after) = match next {
            RECONNECT => match &saved {
                Some(host) => reconnect(&store, host),
                None => (Ok(()), 0),
            },
            FORGET => {
                saved = None;
                (forget(&store), 0)
            }
            QUIT => return Ok(()),
            _ => match receive_once(&store) {
                (Some(host), result, after) => {
                    saved = Some(host);
                    // A paired host is dialled again whenever the session drops,
                    // without a dialog that would hold the reconnect up.
                    match after {
                        0 => (Ok(()), RECONNECT),
                        _ => (result, after),
                    }
                }
                (None, result, after) => (result, after),
            },
        };
        if let Err(err) = result {
            unsafe { tks_error(string(&format!("{err:#}")).as_ptr()) };
        }
        if after != 0 && after != STOP {
            next = after;
            continue;
        }
        status("Disconnected", OFFLINE, 0, saved.as_ref());
        next = loop {
            unsafe { tks_closed() };
            match unsafe { tks_menu_action() } {
                0 => thread::sleep(Duration::from_millis(30)),
                action => break action,
            }
        };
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

/// Shows a running session in the menu bar until it ends or the person leaves it.
/// Returns the menu command that ended it, or 0 when the connection ended.
fn watch(
    worker: &thread::ScopedJoinHandle<'_, Result<()>>,
    rx: &mpsc::Receiver<Notice>,
    states: &mpsc::Receiver<bool>,
    host: &str,
    mode: Mode,
    mut guest: i32,
    notice: &mut dyn FnMut(Notice) -> bool,
) -> i32 {
    while !worker.is_finished() {
        if let Ok(n) = rx.recv_timeout(Duration::from_millis(30)) {
            match n {
                Notice::GuestNumber(n) => guest = n as i32,
                Notice::Live(_) => {
                    let msg = format!("Connected to {host}. Waiting for the host to switch.");
                    status(&msg, STANDBY, guest, None);
                }
                other => {
                    if !notice(other) {
                        return STOP;
                    }
                }
            }
        }
        for active in states.try_iter() {
            let msg = if active {
                format!("Receiving {} from {host}.", mode.label())
            } else {
                format!("Connected to {host}. Input is local on the host.")
            };
            status(&msg, if active { ACTIVE } else { STANDBY }, guest, None);
        }
        if unsafe { tks_closed() } != 0 {
            return STOP;
        }
        if unsafe { tks_menu_action() } == QUIT {
            return QUIT;
        }
    }
    0
}

/// Pairs with a host chosen in the dialogs. Returns the host saved for later
/// sessions, how the session ended, and the menu command that ended it.
fn receive_once(store: &GuestStore) -> (Option<SavedHost>, Result<()>, i32) {
    let mut saved = None;
    let (result, after) = match pair(store, &mut saved) {
        Ok(after) => (Ok(()), after),
        Err(e) => (Err(e), 0),
    };
    (saved, result, after)
}

fn pair(store: &GuestStore, saved: &mut Option<SavedHost>) -> Result<i32> {
    let modes = ["Keyboard and mouse", "Keyboard", "Mouse"].map(str::to_owned);
    let Some(i) = choose(
        "Receive on this Mac",
        "Choose the devices to share with this Mac.",
        &modes,
        "Search Hosts",
    ) else {
        return Ok(STOP);
    };
    let mode = [Mode(3), Mode(1), Mode(2)][i];
    MacOutput::request_access()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    if share::search(&tx, &cancel).is_err() {
        let p = unsafe { tks_address() };
        if p.is_null() {
            return Ok(STOP);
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
        return Ok(STOP);
    };
    let peer = &peers[i];
    thread::scope(|scope| -> Result<i32> {
        let (routes, states) = mpsc::channel();
        let worker = scope.spawn(|| {
            let mut output = ReceiverOutput {
                output: MacOutput::open()?,
                route: routes,
                active: false,
            };
            share::connect(peer, mode, &tx, &cancel, &mut output)
        });
        let mut problem = None;
        let mut handle = |notice| match notice {
            Notice::Compare(code, _, choice) => {
                let msg = format!(
                    "Compare this code on {} before sharing its {}.",
                    peer.addr.ip(),
                    mode.label()
                );
                let yes =
                    unsafe { tks_confirm(string(&code).as_ptr(), string(&msg).as_ptr()) } != 0;
                let _ = choice.send(yes);
                yes
            }
            Notice::LoginGuest(cert, addr, granted) => {
                let host = SavedHost::new(cert, addr, granted, &peer.name);
                match host.and_then(|h| store.save(&h).map(|()| h)) {
                    Ok(h) => {
                        if let Err(e) = launch_agent(true) {
                            let msg = format!("Keyboard Share will not start at sign-in: {e:#}");
                            unsafe { tks_error(string(&msg).as_ptr()) };
                        }
                        *saved = Some(h);
                    }
                    Err(e) => problem = Some(e),
                }
                true
            }
            _ => true,
        };
        let after = watch(
            &worker,
            &rx,
            &states,
            &peer.addr.ip().to_string(),
            mode,
            peer.guest_number().unwrap_or(0) as i32,
            &mut handle,
        );
        cancel.store(true, Ordering::Release);
        let result = worker
            .join()
            .map_err(|_| anyhow::anyhow!("Connection worker stopped"))?;
        if let Some(e) = problem {
            return Err(e.context("The host was not saved for reconnecting"));
        }
        if after != 0 {
            Ok(after)
        } else {
            result.map(|()| 0)
        }
    })
}

/// Doubles the wait after each short session, from 2 s up to 15 s; after a
/// session that lasted a minute the host is dialled again at once.
fn retry_delay(previous: Duration, lived: Duration) -> Duration {
    if lived >= Duration::from_secs(60) {
        Duration::ZERO
    } else {
        (previous * 2).clamp(Duration::from_secs(2), Duration::from_secs(15))
    }
}

/// Dials the saved host until the person stops it. Every failure waits and
/// tries again, so a restarted host or Mac connects on its own.
fn reconnect(store: &GuestStore, host: &SavedHost) -> (Result<()>, i32) {
    // A new build, or another copy of the app, needs Accessibility granted again.
    // Ask once; each try below checks again and waits until it is granted.
    let _ = MacOutput::request_access();
    let identity = match store.identity() {
        Ok(id) => id,
        Err(e) => return (Err(e), 0),
    };
    let cert = host.cert.clone().into();
    let address = host.addr.ip().to_string();
    let mut delay = Duration::ZERO;
    loop {
        status(
            &format!("Connecting to {}…", host.name),
            WAITING,
            0,
            Some(host),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let started = Instant::now();
        let (after, result) = thread::scope(|scope| {
            let (routes, states) = mpsc::channel();
            let worker = scope.spawn(|| {
                let mut output = ReceiverOutput {
                    output: MacOutput::open()?,
                    route: routes,
                    active: false,
                };
                remembered::connect(
                    host.addr,
                    &identity,
                    &cert,
                    host.mode,
                    &tx,
                    &cancel,
                    &mut output,
                )
            });
            let after = watch(&worker, &rx, &states, &address, host.mode, 0, &mut |_| true);
            cancel.store(true, Ordering::Release);
            let result = worker
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Connection worker stopped")));
            (after, result)
        });
        if after != 0 {
            return (Ok(()), after);
        }
        delay = retry_delay(delay, started.elapsed());
        let reason = match result {
            Ok(()) => "the host ended the session".to_owned(),
            Err(e) => format!("{e:#}"),
        };
        let msg = format!("Waiting for {} · {reason}", host.name);
        status(&msg, WAITING, 0, Some(host));
        let until = Instant::now() + delay;
        while Instant::now() < until {
            if unsafe { tks_closed() } != 0 {
                return (Ok(()), STOP);
            }
            match unsafe { tks_menu_action() } {
                0 => thread::sleep(Duration::from_millis(30)),
                RECONNECT => break,
                action => return (Ok(()), action),
            }
        }
    }
}

fn forget(store: &GuestStore) -> Result<()> {
    store.forget()?;
    launch_agent(false)
}

fn launch_agent_file() -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").context("Home folder unavailable")?);
    Ok(home.join("Library/LaunchAgents/app.tidedesk.keyboardshare.native.reconnect.plist"))
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The launch agent that starts this app at sign-in to dial the saved host.
fn launch_agent_plist(exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>app.tidedesk.keyboardshare.native.reconnect</string>
<key>ProgramArguments</key><array><string>{}</string><string>--reconnect</string></array>
<key>RunAtLoad</key><true/>
<key>LimitLoadToSessionType</key><string>Aqua</string>
<key>ProcessType</key><string>Interactive</string>
</dict></plist>
"#,
        xml(exe)
    )
}

/// An app run from the installer's disk image or a quarantine copy has a path
/// that is gone after a restart.
fn ensure_lasting(exe: &str) -> Result<()> {
    if exe.starts_with("/Volumes/") || exe.contains("/AppTranslocation/") {
        bail!("move TideDesk Keyboard Share to Applications and open it from there");
    }
    Ok(())
}

fn launch_agent(on: bool) -> Result<()> {
    let file = launch_agent_file()?;
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    ensure_lasting(&exe.to_string_lossy())?;
    std::fs::create_dir_all(file.parent().context("Invalid launch agent folder")?)?;
    std::fs::write(&file, launch_agent_plist(&exe.to_string_lossy()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_and_reset_after_a_long_session() {
        let s = Duration::from_secs;
        assert_eq!(retry_delay(Duration::ZERO, s(1)), s(2));
        assert_eq!(retry_delay(s(8), s(1)), s(15));
        assert_eq!(retry_delay(s(15), s(60)), Duration::ZERO);
    }

    #[test]
    fn launch_agent_runs_this_app_with_an_escaped_path() {
        let plist = launch_agent_plist("/Applications/A & <B>.app/Contents/MacOS/X");
        assert!(plist.contains(
            "<string>/Applications/A &amp; &lt;B&gt;.app/Contents/MacOS/X</string><string>--reconnect</string>"
        ));
        assert!(plist.contains("<key>RunAtLoad</key><true/>"));
    }

    #[test]
    fn launch_agent_refuses_paths_that_do_not_last() {
        assert!(
            ensure_lasting("/Applications/TideDesk Keyboard Share.app/Contents/MacOS/X").is_ok()
        );
        assert!(
            ensure_lasting("/Volumes/TideDesk/TideDesk Keyboard Share.app/Contents/MacOS/X")
                .is_err()
        );
        assert!(ensure_lasting("/private/var/folders/x/AppTranslocation/ABC/d/App.app/X").is_err());
    }
}
