//! Native Ubuntu receiver. Zenity supplies GTK dialogs for the desktop session.
mod indicator;
pub mod login;
use anyhow::{Context, Result, ensure};
use indicator::{Action, Indicator, State};
use ksni::blocking::{Handle, TrayMethods};
use std::{
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tidedesk_input_share::{
    self as share, CertificateDer, Mode, Notice,
    linux::{LinuxOutput, declined},
    remembered,
    saved_host::{GuestStore, SavedHost},
};

fn dialog() -> Command {
    let mut cmd = Command::new("zenity");
    cmd.arg("--title=TideDesk Keyboard Share");
    cmd
}
fn choose(args: &[&str]) -> Result<Option<String>> {
    let out = dialog()
        .args(args)
        .output()
        .context("Opening the Ubuntu dialog requires Zenity")?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    ensure!(
        out.status.success(),
        "Ubuntu dialog failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(Some(String::from_utf8(out.stdout)?.trim().to_owned()))
}

/// What ends a watched session besides the connection itself.
enum Stop {
    Ended(Result<()>),
    User(Action),
}

pub fn run() -> Result<()> {
    let store = GuestStore::user()?;
    // Autostart and a manual start must not both dial the saved host.
    let lock = std::fs::File::create(store.dir().join("app.lock"))?;
    if lock.try_lock().is_err() {
        let _ = dialog()
            .args([
                "--info",
                "--text=Keyboard Share is already running. Use its icon in the top bar.",
            ])
            .status();
        return Ok(());
    }
    let (sender, commands) = mpsc::channel();
    let mut saved = store.load().unwrap_or_else(|e| {
        eprintln!("Saved host ignored: {e:#}");
        None
    });
    let panel = Indicator {
        state: State::Offline,
        guest: None,
        detail: "Disconnected".into(),
        saved: saved.as_ref().map(|h| h.name.clone()),
        login: login::available().then(login::enabled),
        actions: sender,
    }
    .spawn()
    .context("Opening the Keyboard Share panel icon. On GNOME, enable AppIndicators.")?;
    // Turning the service on forgets this app's host, so the service alone dials it.
    if saved.is_none() && login::available() && login::enabled() {
        panel.update(|p| p.detail = SERVICE.into());
    }
    sync_autostart(saved.is_some());
    let mut next = saved.as_ref().map(|_| Action::Reconnect);
    loop {
        let action = match next.take() {
            Some(action) => action,
            None => match commands.recv() {
                Ok(action) => action,
                Err(_) => break,
            },
        };
        let result = match action {
            Action::Quit => break,
            Action::Disconnect => continue,
            Action::LoginOff => {
                let result = login::disable();
                panel.update(|p| p.login = Some(login::enabled()));
                sync_autostart(saved.is_some());
                result
            }
            Action::LoginOn => match allow_login_screen(&panel, &commands, &store) {
                // A failed attempt may have forgotten this app's host.
                Err(e) => {
                    saved = store.load().ok().flatten();
                    panel.update(|p| p.saved = saved.as_ref().map(|h| h.name.clone()));
                    sync_autostart(saved.is_some());
                    Err(e)
                }
                Ok(true) => {
                    saved = None;
                    sync_autostart(false);
                    panel.update(|p| {
                        p.saved = None;
                        p.login = Some(login::enabled());
                        p.state = State::Offline;
                        p.guest = None;
                        p.detail = SERVICE.into();
                    });
                    continue;
                }
                Ok(false) => Ok(()),
            },
            Action::Forget => {
                let result = forget(&store);
                saved = None;
                panel.update(|p| p.saved = None);
                sync_autostart(false);
                result
            }
            Action::Reconnect => match &saved {
                Some(host) => match reconnect(&panel, &commands, &store, host) {
                    Stop::User(Action::Disconnect) => Ok(()),
                    Stop::User(action) => {
                        next = Some(action);
                        continue;
                    }
                    Stop::Ended(result) => result,
                },
                None => continue,
            },
            // A pairing would replace the service's place on the host.
            Action::Connect if login::available() && login::enabled() => Err(anyhow::anyhow!(
                "Turn off the login screen first, then pair with a host"
            )),
            Action::Connect => {
                panel.update(|p| {
                    p.state = State::Pairing;
                    p.detail = "Pairing with a host…".into();
                });
                match pair(&panel, &commands, &store, None) {
                    (Some(host), stop) => {
                        panel.update(|p| p.saved = Some(host.name.clone()));
                        saved = Some(host);
                        match stop {
                            // A paired host is dialled again whenever the session drops.
                            Stop::Ended(_) => {
                                next = Some(Action::Reconnect);
                                Ok(())
                            }
                            Stop::User(Action::Disconnect) => Ok(()),
                            Stop::User(action) => {
                                next = Some(action);
                                Ok(())
                            }
                        }
                    }
                    (None, Stop::User(Action::Quit)) => break,
                    (None, Stop::User(_)) => Ok(()),
                    (None, Stop::Ended(result)) => result,
                }
            }
        };
        panel.update(|p| {
            p.state = State::Offline;
            p.guest = None;
            p.detail = match result {
                Ok(()) => "Disconnected".into(),
                Err(e) => format!("Disconnected · {e:#}"),
            };
        });
    }
    panel.shutdown().wait();
    Ok(())
}

/// Takes no input: while pairing for the service, the service types later.
struct Discard;
impl share::Output for Discard {
    fn apply(&mut self, _: share::Input) -> Result<()> {
        Ok(())
    }
}

struct RoutedOutput {
    output: LinuxOutput,
    active: Arc<AtomicBool>,
    /// The desktop ended the portal session; open a new one before the next session.
    failed: bool,
}

impl share::Output for RoutedOutput {
    fn route_changed(&mut self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }
    fn apply(&mut self, input: share::Input) -> Result<()> {
        let applied = self.output.apply(input);
        self.failed |= applied.is_err();
        applied?;
        self.route_changed(true);
        Ok(())
    }
    fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
        let applied = self.output.apply_moves(moves);
        self.failed |= applied.is_err();
        applied?;
        self.route_changed(true);
        Ok(())
    }
}

/// What the panel shows about a session.
struct Session<'a> {
    active: &'a AtomicBool,
    name: &'a str,
    mode: Mode,
    guest: Option<usize>,
}

/// Shows a running session in the panel until it ends or the user acts.
/// `notice` handles what the panel does not, and returns false to stop.
fn watch(
    panel: &Handle<Indicator>,
    commands: &mpsc::Receiver<Action>,
    worker: &thread::ScopedJoinHandle<'_, Result<()>>,
    rx: &mpsc::Receiver<Notice>,
    session: Session<'_>,
    notice: &mut dyn FnMut(Notice) -> Result<bool>,
) -> Result<Option<Action>> {
    let Session {
        active,
        name,
        mode,
        mut guest,
    } = session;
    let mut live = false;
    let mut shown = None;
    while !worker.is_finished() {
        if let Ok(n) = rx.recv_timeout(Duration::from_millis(100)) {
            match n {
                Notice::GuestNumber(n) => guest = Some(n as usize),
                Notice::Live(_) => live = true,
                other => {
                    if !notice(other)? {
                        return Ok(Some(Action::Disconnect));
                    }
                }
            }
        }
        if live {
            let routing = active.load(Ordering::Relaxed);
            if shown != Some(routing) {
                panel.update(|p| {
                    p.guest = guest;
                    p.state = if routing {
                        State::Active
                    } else {
                        State::Standby
                    };
                    p.detail = if routing {
                        format!("Receiving {} from {name}", mode.label())
                    } else {
                        format!("Connected to {name} · Standby")
                    };
                });
                shown = Some(routing);
            }
        }
        // The menu disables what does not apply, also while a host is dialled.
        match commands.try_recv() {
            Ok(Action::Reconnect) | Err(mpsc::TryRecvError::Empty) => {}
            Ok(action) => return Ok(Some(action)),
            Err(mpsc::TryRecvError::Disconnected) => return Ok(Some(Action::Quit)),
        }
    }
    Ok(None)
}

/// Pairs with a host chosen in the dialogs. Returns the host saved for later
/// sessions, if the host offered one, and how the first session ended.
fn pair(
    panel: &Handle<Indicator>,
    commands: &mpsc::Receiver<Action>,
    store: &GuestStore,
    service: Option<&[u8]>,
) -> (Option<SavedHost>, Stop) {
    let mut saved = None;
    let stop = match pair_session(panel, commands, store, service, &mut saved) {
        Ok(Some(action)) => Stop::User(action),
        Ok(None) => Stop::Ended(Ok(())),
        Err(e) => Stop::Ended(Err(e)),
    };
    (saved, stop)
}

fn pair_session(
    panel: &Handle<Indicator>,
    commands: &mpsc::Receiver<Action>,
    store: &GuestStore,
    service: Option<&[u8]>,
    saved: &mut Option<SavedHost>,
) -> Result<Option<Action>> {
    let Some(mode) = choose(&[
        "--list",
        "--radiolist",
        "--text=Which devices should the host share with this computer?",
        "--column=Select",
        "--column=Devices",
        "TRUE",
        "Keyboard and mouse",
        "FALSE",
        "Keyboard",
        "FALSE",
        "Mouse",
        "--ok-label=Search hosts",
        "--width=440",
        "--height=300",
    ])?
    else {
        return Ok(Some(Action::Disconnect));
    };
    let mode = match mode.as_str() {
        "Keyboard" => Mode(1),
        "Mouse" => Mode(2),
        "Keyboard and mouse" => Mode(3),
        _ => anyhow::bail!("Unknown selection"),
    };
    let active = Arc::new(AtomicBool::new(false));
    // Pairing for the service needs no desktop permission: the service types.
    let mut output = match service {
        Some(_) => None,
        None => Some(RoutedOutput {
            output: open_output(store, mode)?,
            active: active.clone(),
            failed: false,
        }),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    if share::search(&tx, &cancel).is_err() {
        let Some(address) = choose(&[
            "--entry",
            "--text=Search found no hosts. Make the host visible and enter its LAN IPv4 address.",
            "--ok-label=Find host",
        ])?
        else {
            return Ok(Some(Action::Disconnect));
        };
        share::search_address(
            address.trim().parse().context("Enter an IPv4 address")?,
            &tx,
            &cancel,
        )?;
    }
    let peers: Vec<_> = rx
        .try_iter()
        .filter_map(|n| {
            if let Notice::Found(p) = n {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    let mut args = vec![
        "--list",
        "--text=Choose the computer with the physical keyboard or mouse.",
        "--column=Address",
        "--column=Host",
        "--ok-label=Pair",
        "--width=460",
        "--height=300",
    ];
    let addresses: Vec<_> = peers.iter().map(|p| p.addr.to_string()).collect();
    for (p, addr) in peers.iter().zip(&addresses) {
        args.extend([addr.as_str(), p.name.as_str()]);
    }
    let Some(addr) = choose(&args)? else {
        return Ok(Some(Action::Disconnect));
    };
    let peer = peers
        .into_iter()
        .find(|p| p.addr.to_string() == addr)
        .context("Select a host")?;
    thread::scope(|scope| -> Result<Option<Action>> {
        let worker = scope.spawn(|| match (service, output.as_mut()) {
            (Some(cert), _) => share::connect_as(&peer, cert, mode, &tx, &cancel, &mut Discard),
            (None, Some(out)) => share::connect(&peer, mode, &tx, &cancel, out),
            (None, None) => Err(anyhow::anyhow!("No input session")),
        });
        let mut handle = |notice| -> Result<bool> {
            match notice {
                Notice::Compare(code, _, choice) => {
                    let prompt = format!(
                        "Does the host show {code}?\n\nAllow it to share its {} with this computer.",
                        mode.label()
                    );
                    let accept = choose(&[
                        "--question",
                        "--no-markup",
                        "--text",
                        &prompt,
                        "--ok-label=Codes match",
                        "--cancel-label=Decline",
                    ])?
                    .is_some();
                    choice.send(accept)?;
                    Ok(accept)
                }
                Notice::LoginGuest(cert, addr, granted) if let Some(offered) = service => {
                    let host = SavedHost::new(cert, addr, granted, &peer.name)?;
                    // The host now pins the service's certificate, not this app's,
                    // whether or not an administrator approves.
                    forget(store)?;
                    login::enable(offered, &host).context(
                        "The host now expects the login-screen service. Pair again to use it after sign-in",
                    )?;
                    *saved = Some(host);
                    // The service takes over from this session.
                    Ok(false)
                }
                Notice::LoginGuest(cert, addr, granted) => {
                    let host = SavedHost::new(cert, addr, granted, &peer.name)?;
                    store.save(&host)?;
                    panel.update(|p| p.saved = Some(host.name.clone()));
                    if let Err(e) = autostart(true) {
                        eprintln!("Start at sign-in not set: {e:#}");
                    }
                    *saved = Some(host);
                    Ok(true)
                }
                _ => Ok(true),
            }
        };
        let result = watch(
            panel,
            commands,
            &worker,
            &rx,
            Session {
                active: &active,
                name: &peer.name,
                mode,
                guest: peer.guest_number(),
            },
            &mut handle,
        );
        cancel.store(true, Ordering::Release);
        let connection = worker
            .join()
            .map_err(|_| anyhow::anyhow!("Connection worker stopped"))?;
        match result? {
            Some(action) => Ok(Some(action)),
            None => connection.map(|()| None),
        }
    })
}

const SERVICE: &str = "The login-screen service connects to the host";

/// Pairs again, offering the login-screen service's certificate, and asks an
/// administrator to let the host type at the login screen. True when it is on.
fn allow_login_screen(
    panel: &Handle<Indicator>,
    commands: &mpsc::Receiver<Action>,
    store: &GuestStore,
) -> Result<bool> {
    let cert = login::certificate()?;
    let go = choose(&[
        "--question",
        "--no-markup",
        "--width=460",
        "--text",
        "Let a host type at this computer's login screen, before anyone signs in?\n\n\
Pair with the host again. Ubuntu then asks for an administrator password. From then on \
a service connects to that host, also after a restart, and this app no longer does.",
        "--ok-label=Pair for the login screen",
        "--cancel-label=Cancel",
    ])?;
    if go.is_none() {
        return Ok(false);
    }
    panel.update(|p| {
        p.state = State::Pairing;
        p.detail = "Pairing for the login screen…".into();
    });
    match pair(panel, commands, store, Some(&cert)) {
        (Some(_), _) => Ok(true),
        (None, Stop::Ended(Ok(()))) => {
            anyhow::bail!("This host cannot be used at the login screen. Update it, then try again")
        }
        (None, Stop::Ended(Err(e))) => Err(e),
        (None, Stop::User(_)) => Ok(false),
    }
}

/// One token per device choice: a grant for the keyboard alone does not cover the mouse.
fn token_file(store: &GuestStore, mode: Mode) -> PathBuf {
    store.dir().join(format!("portal-token-{}", mode.0))
}

/// Opens the desktop's input session, remembering the grant so a later start
/// does not ask again where the desktop allows that.
fn open_output(store: &GuestStore, mode: Mode) -> Result<LinuxOutput> {
    let file = token_file(store, mode);
    let token = std::fs::read_to_string(&file).ok();
    let mut token = token.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let output = match LinuxOutput::open_restoring(mode, token) {
        // A grant the desktop no longer honours is asked for afresh, once.
        Err(e) if token.is_some() && !declined(&e) => {
            let _ = std::fs::remove_file(&file);
            token = None;
            LinuxOutput::open_restoring(mode, None)?
        }
        other => other?,
    };
    if let Some(new) = output.restore_token()
        && Some(new) != token
    {
        std::fs::write(&file, new)?;
    }
    Ok(output)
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

/// Dials the saved host until the user stops it. Every failure waits and tries
/// again, so a restarted host or guest connects on its own.
fn reconnect(
    panel: &Handle<Indicator>,
    commands: &mpsc::Receiver<Action>,
    store: &GuestStore,
    host: &SavedHost,
) -> Stop {
    let identity = match store.identity() {
        Ok(id) => id,
        Err(e) => return Stop::Ended(Err(e)),
    };
    let cert: CertificateDer<'static> = host.cert.clone().into();
    let active = Arc::new(AtomicBool::new(false));
    let mut output: Option<RoutedOutput> = None;
    let mut delay = Duration::ZERO;
    loop {
        panel.update(|p| {
            p.state = State::Reconnecting;
            p.guest = None;
            p.detail = format!("Connecting to {}…", host.name);
        });
        let started = Instant::now();
        let mut opened = Ok(());
        if output.as_ref().is_none_or(|o| o.failed) {
            output = None;
            match open_output(store, host.mode) {
                Ok(o) => {
                    output = Some(RoutedOutput {
                        output: o,
                        active: active.clone(),
                        failed: false,
                    })
                }
                // The person declined the desktop's question; asking in a loop would nag.
                Err(e) if declined(&e) => {
                    return Stop::Ended(Err(e.context("The desktop did not allow input")));
                }
                // The desktop may not be ready yet just after sign-in.
                Err(e) => opened = Err(e),
            }
        }
        let (stop, result) = match (opened, output.as_mut()) {
            (Ok(()), Some(out)) => session(panel, commands, host, &identity, &cert, &active, out),
            (Err(e), _) => (Ok(None), Err(e)),
            (Ok(()), None) => (Ok(None), Err(anyhow::anyhow!("No input session"))),
        };
        match stop {
            Ok(Some(action)) => return Stop::User(action),
            Ok(None) => {}
            Err(e) => return Stop::Ended(Err(e)),
        }
        delay = retry_delay(delay, started.elapsed());
        let reason = match result {
            Ok(()) => "Host ended the session".to_owned(),
            Err(e) => format!("{e:#}"),
        };
        panel.update(|p| {
            p.state = State::Reconnecting;
            p.guest = None;
            p.detail = format!("Waiting for {} · {reason}", host.name);
        });
        let until = Instant::now() + delay;
        while Instant::now() < until {
            match commands.recv_timeout(Duration::from_millis(100)) {
                Ok(Action::Reconnect) => break,
                Ok(action) => return Stop::User(action),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Stop::User(Action::Quit),
            }
        }
    }
}

/// One dial of the saved host and, if it answers, the session that follows.
fn session(
    panel: &Handle<Indicator>,
    commands: &mpsc::Receiver<Action>,
    host: &SavedHost,
    identity: &remembered::Identity,
    cert: &CertificateDer<'static>,
    active: &AtomicBool,
    out: &mut RoutedOutput,
) -> (Result<Option<Action>>, Result<()>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    thread::scope(|scope| {
        let worker = scope
            .spawn(|| remembered::connect(host.addr, identity, cert, host.mode, &tx, &cancel, out));
        let stop = watch(
            panel,
            commands,
            &worker,
            &rx,
            Session {
                active,
                name: &host.name,
                mode: host.mode,
                guest: None,
            },
            &mut |_| Ok(true),
        );
        cancel.store(true, Ordering::Release);
        let result = worker
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Connection worker stopped")));
        (stop, result)
    })
}

fn forget(store: &GuestStore) -> Result<()> {
    store.forget()?;
    for mode in 1..=3 {
        let _ = std::fs::remove_file(token_file(store, Mode(mode)));
    }
    let _ = std::fs::remove_file(store.dir().join("portal-token"));
    autostart(false)
}

fn autostart_file() -> Result<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .context("Home folder unavailable")?;
    Ok(config.join("autostart/tidedesk-keyboard-share.desktop"))
}

/// The desktop entry that starts this app at sign-in.
fn autostart_entry(exe: &str) -> String {
    // The Exec key needs quoting for spaces; anything that would need escaping
    // falls back to the installed command.
    let exe = if exe
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._- ".contains(c))
    {
        format!("\"{exe}\"")
    } else {
        "tidedesk-keyboard-share".into()
    };
    format!(
        "[Desktop Entry]\nType=Application\nName=TideDesk Keyboard Share\nComment=Start Keyboard Share at sign-in\nExec={exe}\nIcon=tidedesk-keyboard-share\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"
    )
}

/// The app starts at sign-in while it has a host to reconnect to or the
/// login-screen service is on, so its icon can turn the service off.
fn wants_autostart(saved: bool, login_screen: bool) -> bool {
    saved || login_screen
}

fn sync_autostart(saved: bool) {
    let on = wants_autostart(saved, login::available() && login::enabled());
    let result = autostart_file().and_then(|file| {
        let exe = std::env::current_exe()?;
        sync_autostart_at(&file, &exe.to_string_lossy(), on)
    });
    if let Err(e) = result {
        eprintln!("Start at sign-in not updated: {e:#}");
    }
}

/// Adds a missing entry or removes an unwanted one; an existing entry is kept
/// as it is, so another copy of the app or a user's edit is not overwritten.
fn sync_autostart_at(file: &std::path::Path, exe: &str, on: bool) -> Result<()> {
    if !on {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    if !file.exists() {
        std::fs::create_dir_all(file.parent().context("Invalid autostart folder")?)?;
        std::fs::write(file, autostart_entry(exe))?;
    }
    Ok(())
}

fn autostart(on: bool) -> Result<()> {
    let file = autostart_file()?;
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    std::fs::create_dir_all(file.parent().context("Invalid autostart folder")?)?;
    std::fs::write(&file, autostart_entry(&exe.to_string_lossy()))?;
    Ok(())
}

pub fn show_error(error: &anyhow::Error) {
    let _ = dialog()
        .args(["--error", "--no-markup", "--text", &format!("{error:#}")])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_and_reset_after_a_long_session() {
        let s = Duration::from_secs;
        assert_eq!(retry_delay(Duration::ZERO, s(1)), s(2));
        assert_eq!(retry_delay(s(2), s(1)), s(4));
        assert_eq!(retry_delay(s(8), s(1)), s(15));
        assert_eq!(retry_delay(s(15), s(5)), s(15));
        assert_eq!(retry_delay(s(15), s(60)), Duration::ZERO);
    }

    #[test]
    fn starts_at_sign_in_for_a_host_or_the_login_screen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("autostart/tidedesk-keyboard-share.desktop");
        let exe = "/usr/bin/tidedesk-keyboard-share";
        // Login-screen access on, no host: the entry is written.
        sync_autostart_at(&file, exe, wants_autostart(false, true))?;
        assert!(std::fs::read_to_string(&file)?.contains(exe));
        // Forget with access still on keeps it, and leaves an edited entry alone.
        std::fs::write(&file, "edited")?;
        sync_autostart_at(&file, "/other", wants_autostart(false, true))?;
        assert_eq!(std::fs::read_to_string(&file)?, "edited");
        // A host alone keeps it too.
        sync_autostart_at(&file, exe, wants_autostart(true, false))?;
        assert!(file.exists());
        // Access off and no host: removed, and removing again is fine.
        sync_autostart_at(&file, exe, wants_autostart(false, false))?;
        assert!(!file.exists());
        sync_autostart_at(&file, exe, wants_autostart(false, false))?;
        assert!(!file.exists());
        Ok(())
    }

    #[test]
    fn autostart_runs_this_binary_or_the_installed_command() {
        let entry = autostart_entry("/home/a b/.local/bin/tidedesk-keyboard-share");
        assert!(entry.contains("\nExec=\"/home/a b/.local/bin/tidedesk-keyboard-share\"\n"));
        for odd in ["/tmp/x\"; rm -rf ~", "/tmp/a\nExec=evil", "/tmp/$HOME"] {
            let entry = autostart_entry(odd);
            assert!(entry.contains("\nExec=tidedesk-keyboard-share\n"), "{odd}");
            assert_eq!(entry.lines().filter(|l| l.starts_with("Exec=")).count(), 1);
        }
    }
}
