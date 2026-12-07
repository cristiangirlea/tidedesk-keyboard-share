//! Background listeners for guests that dial this host on their own, such as a
//! Windows guest's sign-in service. Each one runs beside pairing and the other
//! guests, becomes a guest slot while connected, and listens again afterwards.
use super::*;
use anyhow::{Context, ensure};
use std::{
    net::{SocketAddrV4, UdpSocket},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PORTS: std::ops::RangeInclusive<u16> = 48372..=48375;
// Listeners leave the last port to pairing, which falls back to it, so no number of
// sign-in guests can block a new pairing.
const LISTEN_PORTS: std::ops::RangeInclusive<u16> = 48372..=48374;
// An ended session may hold its port for a moment.
const RETRY: Duration = Duration::from_secs(1);
// Longer than a port held by an ending session, so only a lasting failure is shown.
const REPORT_AFTER: Duration = Duration::from_secs(10);
// A listener thread that ends this soon after starting failed to bind; a later end
// is the normal idle timeout.
const BIND_FAILED_WITHIN: Duration = Duration::from_secs(2);

/// Whether a listener keeps failing to listen, and why.
#[derive(Default)]
struct Trouble {
    since: Option<Instant>,
    error: String,
}

impl Trouble {
    fn failed(&mut self, now: Instant, error: String) {
        self.since.get_or_insert(now);
        self.error = error;
    }
    fn cleared(&mut self) {
        *self = Self::default();
    }
    /// A listener still running this long after starting holds its port.
    fn running(&mut self, now: Instant, started: Instant) {
        if now.duration_since(started) >= BIND_FAILED_WITHIN {
            self.cleared();
        }
    }
    /// An end soon after starting is a failed bind; a later one is the idle timeout.
    fn ended(&mut self, now: Instant, ran: Duration, error: String) {
        if ran < BIND_FAILED_WITHIN {
            self.failed(now, error);
        } else {
            self.cleared();
        }
    }
    /// The error once it has lasted `REPORT_AFTER`.
    fn lasting(&self, now: Instant) -> Option<&str> {
        let since = self.since?;
        (now.duration_since(since) >= REPORT_AFTER).then_some(self.error.as_str())
    }
}

/// One line naming every saved guest the host cannot listen for.
fn alert<'a>(failing: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    failing
        .into_iter()
        .map(|(name, error)| format!("{name} cannot reconnect: {error}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The saved port when it is free, else another; never the pairing port.
fn listen_port(saved: u16, free: impl Fn(u16) -> bool) -> Option<u16> {
    std::iter::once(saved)
        .filter(|p| LISTEN_PORTS.contains(p))
        .chain(LISTEN_PORTS.filter(|&p| p != saved))
        .find(|&p| free(p))
}

/// Where pairing keeps each sign-in guest's pinned identity.
pub(super) fn peers_root() -> Option<PathBuf> {
    Some(base()?.join("Login peers"))
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Saved {
    pub dir: PathBuf,
    pub addr: SocketAddrV4,
    pub name: String,
    pub mode: Mode,
}

impl Saved {
    /// `--enrolled-host <directory> <address> <name> [mode]`, as saved and as accepted
    /// on the command line. The directory must be one pairing made under `peers`,
    /// since Forget deletes the identity inside it.
    pub fn parse(args: &[String], peers: &Path) -> Result<Self> {
        ensure!(
            args.first().map(String::as_str) == Some("--enrolled-host")
                && matches!(args.len(), 4 | 5),
            "Expected enrollment directory, local endpoint and device name"
        );
        let mode = Mode(args.get(4).map(|s| s.parse()).transpose()?.unwrap_or(3));
        ensure!((1..=3).contains(&mode.0), "Invalid peripheral selection");
        let addr: SocketAddrV4 = args[2].parse()?;
        ensure!(addr.ip().is_private(), "Choose a local network address");
        ensure!(
            PORTS.contains(&addr.port()),
            "Choose a Keyboard Share host port"
        );
        ensure!(!args[3].contains(['\r', '\n']), "Invalid computer name");
        let dir = PathBuf::from(&args[1]);
        let pinned = dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.len() == 64 && n.bytes().all(|c| c.is_ascii_hexdigit()));
        ensure!(
            pinned && dir.parent() == Some(peers),
            "Invalid enrollment directory"
        );
        Ok(Self {
            dir,
            addr,
            name: args[3].clone(),
            mode,
        })
    }
    fn args(&self) -> Vec<String> {
        vec![
            "--enrolled-host".into(),
            self.dir.to_string_lossy().into_owned(),
            self.addr.to_string(),
            self.name.clone(),
            self.mode.0.to_string(),
        ]
    }
    fn file(&self, records: &Path) -> Option<PathBuf> {
        Some(records.join(self.dir.file_name()?))
    }
}

fn base() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("TideDesk Keyboard Share"))
}
fn records() -> Option<PathBuf> {
    Some(base()?.join("Sign-in guests"))
}

/// Saved listeners, one record per guest. A single record from an earlier
/// version moves into the folder.
pub(super) fn load() -> Vec<Saved> {
    let (Some(base), Some(dir)) = (base(), records()) else {
        return Vec::new();
    };
    load_from(&base, &dir)
}
fn load_from(base: &Path, dir: &Path) -> Vec<Saved> {
    let peers = base.join("Login peers");
    let legacy = base.join("enrolled-host");
    if let Ok(text) = std::fs::read_to_string(&legacy) {
        let args: Vec<String> = text.lines().map(str::to_owned).collect();
        if let Ok(saved) = Saved::parse(&args, &peers) {
            let _ = save_in(dir, &saved);
        }
        let _ = std::fs::remove_file(legacy);
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut saved: Vec<_> = entries
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|text| {
            let args: Vec<String> = text.lines().map(str::to_owned).collect();
            Saved::parse(&args, &peers).ok()
        })
        .collect();
    saved.sort_by(|a, b| a.name.cmp(&b.name));
    saved
}
fn save_in(dir: &Path, saved: &Saved) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let file = saved.file(dir).context("Invalid enrollment directory")?;
    std::fs::write(file, saved.args().join("\n"))?;
    Ok(())
}

/// The listeners a new pairing replaces: the same pinned guest, or the same
/// computer at the same address under a new identity.
fn replaced(listeners: &[Saved], new: &Saved) -> Vec<usize> {
    listeners
        .iter()
        .enumerate()
        .filter(|(_, l)| l.dir == new.dir || l.name == new.name)
        .map(|(i, _)| i)
        .collect()
}

/// A guest paired again under a new identity, such as its login-screen service,
/// replaces its old one: the old identity may no longer connect.
fn retire(old: &Saved, new: &Saved, records: &Path) {
    if old.dir != new.dir {
        let _ = network::enrollment::forget(&old.dir);
        if let Some(file) = old.file(records) {
            let _ = std::fs::remove_file(file);
        }
    }
}

struct Running {
    updates: mpsc::Receiver<Notice>,
    events: mpsc::SyncSender<Input>,
    cancel: Cancel,
    number: usize,
    started: Instant,
    /// How long the thread ran, set as it ends: timed there, since a busy window
    /// thread may read the end late.
    ran: Arc<std::sync::Mutex<Duration>>,
}

pub(super) struct Listener {
    pub saved: Saved,
    retry_at: Instant,
    trouble: Trouble,
    running: Option<Running>,
    /// The guest slot while its guest is connected.
    slot: Option<usize>,
}

impl Listener {
    pub fn new(saved: Saved) -> Self {
        Self {
            saved,
            retry_at: Instant::now(),
            trouble: Trouble::default(),
            running: None,
            slot: None,
        }
    }
    fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            r.cancel.store(true, Ordering::Release);
        }
    }
    fn start(&mut self) -> Result<()> {
        let peer = network::enrollment::peer(&self.saved.dir)?;
        let identity = network::enrollment::identity(&self.saved.dir)?;
        let preferred = u32::from(self.saved.addr.port() - 48371);
        let number = network::guest_numbers::number_for(peer.as_ref(), preferred)? as usize;
        // Bound on every address like pairing, so the two clash cleanly on a port
        // instead of sharing it; the guest finds the host on any of them.
        let any = |p| SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, p);
        let port = listen_port(self.saved.addr.port(), |p| UdpSocket::bind(any(p)).is_ok())
            .context("every Keyboard Share port is in use by another session or program")?;
        let addr = any(port);
        let (events, queue) = mpsc::sync_channel(512);
        let (tx, updates) = mpsc::channel();
        let cancel: Cancel = Arc::new(AtomicBool::new(false));
        let (c, mode) = (cancel.clone(), self.saved.mode);
        let ran = Arc::new(std::sync::Mutex::new(Duration::ZERO));
        let ran_by = ran.clone();
        thread::spawn(move || {
            let begun = Instant::now();
            let res =
                network::remembered::host(addr.into(), &identity, &peer, mode, &tx, &c, queue);
            if let Ok(mut r) = ran_by.lock() {
                *r = begun.elapsed();
            }
            let _ = tx.send(Notice::End(match res {
                Ok(()) => "Input is local.".into(),
                Err(e) => format!("{e:#}"),
            }));
        });
        self.running = Some(Running {
            updates,
            events,
            cancel,
            number,
            started: Instant::now(),
            ran,
        });
        Ok(())
    }
}

impl App {
    pub(super) fn add_listener(&mut self, saved: Saved) {
        if let Some(dir) = records()
            && let Err(e) = save_in(&dir, &saved)
        {
            self.text(STATUS, &format!("Sign-in guest not saved: {e:#}"));
        }
        let saved_list: Vec<_> = self.listeners.iter().map(|l| l.saved.clone()).collect();
        for i in replaced(&saved_list, &saved).into_iter().rev() {
            let mut old = self.listeners.remove(i);
            old.stop();
            if let Some(dir) = records() {
                retire(&old.saved, &saved, &dir);
            }
        }
        self.listeners.push(Listener::new(saved));
    }
    /// Removes the listener and its record for a forgotten computer.
    pub(super) fn forget_listener(&mut self, name: &str) -> Result<()> {
        if let Some(i) = self.listeners.iter().position(|l| l.saved.name == name) {
            let mut l = self.listeners.remove(i);
            l.stop();
            network::enrollment::forget(&l.saved.dir)?;
            if let Some(file) = records().and_then(|d| l.saved.file(&d)) {
                let _ = std::fs::remove_file(file);
            }
        }
        Ok(())
    }
    pub(super) fn poll_listeners(&mut self) {
        let now = Instant::now();
        for li in 0..self.listeners.len() {
            let l = &mut self.listeners[li];
            if let Some(i) = l.slot {
                if self.slots.get(i).is_some_and(Option::is_some) {
                    continue;
                }
                l.slot = None;
                l.retry_at = now + RETRY;
            }
            if l.running.is_none() {
                if now >= l.retry_at {
                    l.retry_at = now + RETRY;
                    // A busy port is retried quietly at first; a lasting failure is shown.
                    if let Err(e) = l.start() {
                        l.trouble.failed(now, format!("{e:#}"));
                    }
                }
                continue;
            }
            let mut live = None;
            let r = l.running.as_ref().unwrap();
            while let Ok(notice) = r.updates.try_recv() {
                match notice {
                    Notice::Live(mode) => {
                        l.trouble.cleared();
                        live = Some(mode);
                        break;
                    }
                    Notice::End(e) => {
                        let ran = r.ran.lock().map_or(Duration::MAX, |d| *d);
                        l.trouble.ended(now, ran, e);
                        l.running = None;
                        l.retry_at = now + RETRY;
                        break;
                    }
                    _ => {}
                }
            }
            if live.is_none()
                && let Some(r) = &l.running
            {
                l.trouble.running(now, r.started);
            }
            if let Some(mode) = live {
                let r = l.running.take().unwrap();
                let name = l.saved.name.clone();
                let i = self
                    .slots
                    .iter()
                    .position(Option::is_none)
                    .unwrap_or(self.slots.len());
                if i == self.slots.len() {
                    self.slots.push(None);
                }
                self.listeners[li].slot = Some(i);
                self.slots[i] = Some(Device {
                    input: r.events,
                    updates: r.updates,
                    cancel: r.cancel,
                    mode,
                    name,
                    latency: String::new(),
                    approved: mode,
                    digit: 0,
                    number: r.number,
                });
                self.restore_profile(i);
                self.show_slots();
                self.refresh();
            }
        }
        let alert = alert(
            self.listeners
                .iter()
                .filter_map(|l| Some((l.saved.name.as_str(), l.trouble.lasting(now)?))),
        );
        if alert != self.listener_alert {
            if !alert.is_empty() {
                self.text(STATUS, &alert);
            } else if self.status_text() == self.listener_alert {
                self.text(STATUS, "Every saved guest can reconnect again.");
            }
            self.listener_alert = alert;
            self.update_tray();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PEERS: &str = "C:\\Users\\a\\AppData\\Local\\TideDesk Keyboard Share\\Login peers";
    fn guest(n: char) -> String {
        format!("{PEERS}\\{}", n.to_string().repeat(64))
    }
    fn args(port: u16, name: &str) -> Vec<String> {
        [
            "--enrolled-host",
            &guest('a'),
            &format!("192.168.1.20:{port}"),
            name,
            "3",
        ]
        .map(str::to_owned)
        .to_vec()
    }
    #[test]
    fn saved_listeners_accept_only_lan_hosts_app_ports_and_paired_folders() {
        let peers = Path::new(PEERS);
        let s = Saved::parse(&args(48373, "Laptop (192.168.1.30)"), peers).unwrap();
        assert_eq!(Saved::parse(&s.args(), peers).unwrap(), s);
        assert!(Saved::parse(&args(80, "Laptop"), peers).is_err());
        let mut public = args(48372, "Laptop");
        public[2] = "8.8.8.8:48372".into();
        assert!(Saved::parse(&public, peers).is_err());
        assert!(Saved::parse(&args(48372, "Two\nlines"), peers).is_err());
        let mut mode = args(48372, "Laptop");
        mode[4] = "4".into();
        assert!(Saved::parse(&mode, peers).is_err());
        for dir in [
            "C:\\Windows\\System32",
            &format!("{PEERS}\\short"),
            &format!("{PEERS}\\..\\{}", "a".repeat(64)),
        ] {
            let mut elsewhere = args(48372, "Laptop");
            elsewhere[1] = dir.to_owned();
            assert!(Saved::parse(&elsewhere, peers).is_err(), "{dir}");
        }
    }
    #[test]
    fn a_guest_paired_again_replaces_its_old_listener() {
        let peers = Path::new(PEERS);
        let laptop = Saved::parse(&args(48372, "Laptop (192.168.1.30)"), peers).unwrap();
        let mut desk = laptop.clone();
        desk.dir = PathBuf::from(guest('b'));
        desk.name = "Desk (192.168.1.31)".into();
        let mut service = laptop.clone();
        service.dir = PathBuf::from(guest('c'));
        let all = [laptop.clone(), desk.clone()];
        assert_eq!(replaced(&all, &laptop), [0], "same identity");
        assert_eq!(replaced(&all, &service), [0], "same computer, new identity");
        let mut stranger = service.clone();
        stranger.name = "Other (192.168.1.40)".into();
        assert!(replaced(&all, &stranger).is_empty());
    }
    #[test]
    fn a_replaced_identity_is_forgotten_and_the_same_one_kept() {
        let base = tempfile::tempdir().unwrap();
        let peers = base.path().join("Login peers");
        let records = base.path().join("Sign-in guests");
        let peer_cert = tempfile::tempdir().unwrap();
        let cert = network::enrollment::identity(peer_cert.path())
            .unwrap()
            .certificate;
        let make = |c: char| {
            let mut a = args(48372, "Laptop (192.168.1.30)");
            a[1] = peers
                .join(c.to_string().repeat(64))
                .to_string_lossy()
                .into_owned();
            let s = Saved::parse(&a, &peers).unwrap();
            std::fs::create_dir_all(&s.dir).unwrap();
            network::enrollment::enroll(&s.dir, cert.as_ref()).unwrap();
            save_in(&records, &s).unwrap();
            s
        };
        let (app, service) = (make('a'), make('c'));
        retire(&app, &app, &records);
        assert!(
            network::enrollment::peer(&app.dir).is_ok(),
            "same identity kept"
        );
        retire(&app, &service, &records);
        assert!(network::enrollment::peer(&app.dir).is_err());
        assert!(!app.file(&records).unwrap().exists());
        assert!(network::enrollment::peer(&service.dir).is_ok());
        assert!(service.file(&records).unwrap().exists());
    }
    #[test]
    fn listeners_prefer_the_saved_port_and_never_take_the_pairing_port() {
        assert_eq!(listen_port(48373, |_| true), Some(48373));
        assert_eq!(listen_port(48373, |p| p != 48373), Some(48372));
        assert_eq!(listen_port(48375, |_| true), Some(48372), "pairing's port");
        assert_eq!(listen_port(48372, |p| p == 48375), None);
    }
    #[test]
    fn only_a_lasting_failure_is_shown_and_every_guest_is_named() {
        let start = Instant::now();
        let (mut mac, mut laptop) = (Trouble::default(), Trouble::default());
        mac.failed(start, "busy".into());
        laptop.failed(start, "no record".into());
        assert_eq!(
            mac.lasting(start + REPORT_AFTER / 2),
            None,
            "a held port clears soon"
        );
        let later = start + REPORT_AFTER;
        assert_eq!(
            alert([
                ("Mac", mac.lasting(later).unwrap()),
                ("Laptop", laptop.lasting(later).unwrap())
            ]),
            "Mac cannot reconnect: busy · Laptop cannot reconnect: no record"
        );
        mac.failed(later, "still busy".into());
        assert_eq!(mac.lasting(later), Some("still busy"), "the latest reason");
        mac.cleared();
        assert_eq!(mac.lasting(later), None);
        mac.failed(later, "busy".into());
        assert_eq!(
            mac.lasting(later + REPORT_AFTER / 2),
            None,
            "a new failure waits again"
        );
        assert_eq!(
            mac.lasting(later + REPORT_AFTER),
            Some("busy"),
            "and is shown again"
        );
        assert_eq!(alert([]), "");
    }
    #[test]
    fn a_failed_bind_counts_and_a_listener_that_holds_its_port_clears() {
        let start = Instant::now();
        let mut t = Trouble::default();
        t.ended(start, Duration::ZERO, "port taken".into());
        let shown = start + REPORT_AFTER;
        assert_eq!(t.lasting(shown), Some("port taken"), "a failed bind");
        t.running(start + BIND_FAILED_WITHIN / 2, start);
        assert_eq!(t.lasting(shown), Some("port taken"), "too soon to tell");
        let restarted = start + RETRY;
        t.running(restarted + BIND_FAILED_WITHIN, restarted);
        assert_eq!(t.lasting(shown), None, "listening again");
        t.failed(start, "busy".into());
        t.ended(shown, BIND_FAILED_WITHIN, "timed out".into());
        assert_eq!(t.lasting(shown), None, "the idle timeout is no failure");
    }
    #[test]
    fn one_record_per_guest_and_the_old_record_moves_in() {
        let base = tempfile::tempdir().unwrap();
        let peers = base.path().join("Login peers");
        let dir = base.path().join("Sign-in guests");
        let mut laptop = args(48372, "Laptop");
        laptop[1] = peers.join("a".repeat(64)).to_string_lossy().into_owned();
        std::fs::write(base.path().join("enrolled-host"), laptop.join("\n")).unwrap();
        let mut desk = Saved::parse(&laptop, &peers).unwrap();
        desk.dir = peers.join("c".repeat(64));
        desk.name = "Desk".into();
        save_in(&dir, &desk).unwrap();
        let all = load_from(base.path(), &dir);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "Desk");
        assert_eq!(all[1].name, "Laptop");
        assert!(!base.path().join("enrolled-host").exists());
    }
}
