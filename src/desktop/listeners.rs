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
// An ended session may hold its port for a moment.
const RETRY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Saved {
    pub dir: PathBuf,
    pub addr: SocketAddrV4,
    pub name: String,
    pub mode: Mode,
}

impl Saved {
    /// `--enrolled-host <directory> <address> <name> [mode]`, as saved and as accepted
    /// on the command line.
    pub fn parse(args: &[String]) -> Result<Self> {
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
        Ok(Self {
            dir: PathBuf::from(&args[1]),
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
    let legacy = base.join("enrolled-host");
    if let Ok(text) = std::fs::read_to_string(&legacy) {
        let args: Vec<String> = text.lines().map(str::to_owned).collect();
        if let Ok(saved) = Saved::parse(&args) {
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
            Saved::parse(&args).ok()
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

struct Running {
    updates: mpsc::Receiver<Notice>,
    events: mpsc::SyncSender<Input>,
    cancel: Cancel,
    number: usize,
}

pub(super) struct Listener {
    pub saved: Saved,
    retry_at: Instant,
    running: Option<Running>,
    /// The guest slot while its guest is connected.
    slot: Option<usize>,
}

impl Listener {
    pub fn new(saved: Saved) -> Self {
        Self {
            saved,
            retry_at: Instant::now(),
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
        // The saved port first; the guest finds the host on any of them.
        let saved = self.saved.addr;
        let addr = std::iter::once(saved.port())
            .chain(PORTS.filter(|&p| p != saved.port()))
            .map(|p| SocketAddrV4::new(*saved.ip(), p))
            .find(|a| UdpSocket::bind(a).is_ok())
            .context("Every Keyboard Share port is in use")?;
        let (events, queue) = mpsc::sync_channel(512);
        let (tx, updates) = mpsc::channel();
        let cancel: Cancel = Arc::new(AtomicBool::new(false));
        let (c, mode) = (cancel.clone(), self.saved.mode);
        thread::spawn(move || {
            let res =
                network::remembered::host(addr.into(), &identity, &peer, mode, &tx, &c, queue);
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
        if let Some(i) = self.listeners.iter().position(|l| l.saved.dir == saved.dir) {
            self.listeners[i].stop();
            self.listeners.remove(i);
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
                    // A busy port or missing record is retried quietly.
                    let _ = l.start();
                }
                continue;
            }
            let mut live = None;
            let r = l.running.as_ref().unwrap();
            while let Ok(notice) = r.updates.try_recv() {
                match notice {
                    Notice::Live(mode) => {
                        live = Some(mode);
                        break;
                    }
                    Notice::End(_) => {
                        l.running = None;
                        l.retry_at = now + RETRY;
                        break;
                    }
                    _ => {}
                }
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(port: u16, name: &str) -> Vec<String> {
        [
            "--enrolled-host",
            "C:\\peers\\ab12",
            &format!("192.168.1.20:{port}"),
            name,
            "3",
        ]
        .map(str::to_owned)
        .to_vec()
    }
    #[test]
    fn saved_listeners_accept_only_lan_hosts_and_app_ports() {
        let s = Saved::parse(&args(48373, "Laptop (192.168.1.30)")).unwrap();
        assert_eq!(Saved::parse(&s.args()).unwrap(), s);
        assert!(Saved::parse(&args(80, "Laptop")).is_err());
        let mut public = args(48372, "Laptop");
        public[2] = "8.8.8.8:48372".into();
        assert!(Saved::parse(&public).is_err());
        assert!(Saved::parse(&args(48372, "Two\nlines")).is_err());
        let mut mode = args(48372, "Laptop");
        mode[4] = "4".into();
        assert!(Saved::parse(&mode).is_err());
    }
    #[test]
    fn one_record_per_guest_and_the_old_record_moves_in() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("Sign-in guests");
        std::fs::write(
            base.path().join("enrolled-host"),
            args(48372, "Laptop").join("\n"),
        )
        .unwrap();
        let mut other = Saved::parse(&args(48373, "Desk")).unwrap();
        other.dir = PathBuf::from("C:\\peers\\cd34");
        save_in(&dir, &other).unwrap();
        let all = load_from(base.path(), &dir);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "Desk");
        assert_eq!(all[1].name, "Laptop");
        assert!(!base.path().join("enrolled-host").exists());
    }
}
