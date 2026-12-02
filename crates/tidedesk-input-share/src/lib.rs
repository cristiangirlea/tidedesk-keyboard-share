//! LAN discovery and encrypted keyboard/mouse sharing for applications with their own UI.
//! Run blocking operations on worker threads. Display each [Notice::Compare] on its
//! respective computer and submit the user's decision through its response channel.
//! A host supplies [Input] events. A connecting peer supplies an [Output] implementation.
//! Setting [Cancel] ends an operation. Each new connection requires fresh approval.
pub mod enrollment;
pub mod guest_numbers;
pub mod hid;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod login_pair;
#[cfg(target_os = "macos")]
pub mod macos;
mod quic;
pub mod remembered;
pub mod saved_host;
pub mod session_output;
#[cfg(windows)]
pub mod windows;
use anyhow::{Context, Result, anyhow, bail, ensure};
use if_addrs::IfAddr;
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
pub use rustls::pki_types::CertificateDer;
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const PORT: u16 = 48371;
const MAGIC: &[u8] = b"TKS5";
const IO: Duration = Duration::from_secs(4);
const WAIT: Duration = Duration::from_secs(120);
const ALPN: &[u8] = b"tidedesk-input/5";
pub type Cancel = Arc<AtomicBool>;
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub name: String,
    pub addr: SocketAddr,
    cert: Vec<u8>,
}
impl Peer {
    /// Discovery reserves four consecutive ports for the host's guest slots.
    pub fn guest_number(&self) -> Option<usize> {
        let slot = self.addr.port().checked_sub(PORT)?;
        (1..=4).contains(&slot).then_some(usize::from(slot))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode(pub u8);
impl Mode {
    pub fn label(self) -> &'static str {
        match self.0 {
            1 => "keyboard",
            2 => "mouse",
            3 => "keyboard and mouse",
            _ => "none",
        }
    }
    pub fn keys(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn mouse(self) -> bool {
        self.0 & 2 != 0
    }
}
pub enum Notice {
    /// A guest that will dial this host again: its pinned folder, this host's address.
    LoginHost(std::path::PathBuf, SocketAddr, Mode),
    /// The host this guest may dial again: its certificate and address.
    LoginGuest(Vec<u8>, SocketAddr, Mode),
    Found(Peer),
    Compare(String, Mode, Sender<bool>),
    Live(Mode),
    GuestNumber(u32),
    Remote(String),
    Latency(u128, u128),
    Status(String),
    End(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Idle,
    Activate,
    Release,
    Key(u16, bool),
    Move(i16, i16),
    Button(u8, bool),
    Wheel(i16),
}
impl Input {
    pub fn encode(self) -> [u8; 5] {
        let (kind, a, b) = match self {
            Self::Idle => (0, 0, 0),
            Self::Activate => (6, 0, 0),
            Self::Release => (1, 0, 0),
            Self::Key(k, d) => (2, k, d as u16),
            Self::Move(x, y) => (3, x as u16, y as u16),
            Self::Button(b, d) => (4, b as u16, d as u16),
            Self::Wheel(d) => (5, d as u16, 0),
        };
        let [a0, a1] = a.to_be_bytes();
        let [b0, b1] = b.to_be_bytes();
        [kind, a0, a1, b0, b1]
    }
    /// Whether a receiver approved for `mode` accepts this event.
    pub fn allowed(&self, mode: Mode) -> bool {
        match self {
            Self::Idle | Self::Activate | Self::Release => true,
            Self::Key(..) => mode.keys(),
            Self::Move(..) | Self::Button(..) | Self::Wheel(..) => mode.mouse(),
        }
    }
    pub fn decode(buf: [u8; 5], mode: Mode) -> Result<Self> {
        let a = u16::from_be_bytes([buf[1], buf[2]]);
        let b = u16::from_be_bytes([buf[3], buf[4]]);
        Ok(match buf[0] {
            0 if a == 0 && b == 0 => Self::Idle,
            6 if a == 0 && b == 0 => Self::Activate,
            1 if a == 0 && b == 0 => Self::Release,
            2 if mode.keys() && b <= 1 && (1..=0x7f).contains(&(a & 255)) && (a >> 8) <= 1 => {
                Self::Key(a, b == 1)
            }
            3 if mode.mouse() => Self::Move(a as i16, b as i16),
            4 if mode.mouse() && a < 3 && b <= 1 => Self::Button(a as u8, b == 1),
            5 if mode.mouse() && b == 0 => Self::Wheel(a as i16),
            _ => bail!("Unexpected input for approved devices"),
        })
    }
}
pub trait Output {
    fn guest_number(&mut self, _number: u32) {}
    fn idle(&mut self) -> Result<()> {
        Ok(())
    }
    fn route_changed(&mut self, _active: bool) {}
    fn apply(&mut self, event: Input) -> Result<()>;

    /// Deliver an ordered run of relative movements already available on the wire.
    fn apply_moves(&mut self, movements: &[(i16, i16)]) -> Result<()> {
        for &(x, y) in movements {
            self.apply(Input::Move(x, y))?;
        }
        Ok(())
    }
}
fn check(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Stopped");
    Ok(())
}
fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local() || ip.is_loopback()
}
#[cfg(windows)]
fn lan_neighbors() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::{
        NetworkManagement::IpHelper::{FreeMibTable, GetIpNetTable2},
        Networking::WinSock::{AF_INET, NlnsProbe, NlnsReachable},
    };
    let mut table = std::ptr::null_mut();
    unsafe {
        if GetIpNetTable2(AF_INET, &mut table) != 0 || table.is_null() {
            return Vec::new();
        }
        // Windows allocates NumEntries rows following the header.
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let ips = rows
            .iter()
            .filter(|r| (NlnsProbe..=NlnsReachable).contains(&r.State))
            .map(|r| Ipv4Addr::from(r.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()))
            .filter(|ip| private(*ip) && !ip.is_loopback())
            .take(64)
            .collect();
        FreeMibTable(table.cast());
        ips
    }
}
#[cfg(target_os = "linux")]
fn lan_neighbors() -> Vec<Ipv4Addr> {
    // Some Windows networks accept direct discovery requests but discard broadcast.
    let table = std::fs::read_to_string("/proc/net/arp").unwrap_or_default();
    table
        .lines()
        .skip(1)
        .filter_map(|row| {
            let mut fields = row.split_ascii_whitespace();
            let ip: Ipv4Addr = fields.next()?.parse().ok()?;
            let flags = u32::from_str_radix(fields.nth(1)?.trim_start_matches("0x"), 16).ok()?;
            (flags & 2 != 0 && private(ip) && !ip.is_loopback()).then_some(ip)
        })
        .take(64)
        .collect()
}
fn discovery_targets() -> Result<BTreeSet<Ipv4Addr>> {
    let mut targets = BTreeSet::new();
    #[cfg(any(windows, target_os = "linux"))]
    let neighbors = lan_neighbors();
    for nic in if_addrs::get_if_addrs()? {
        if let IfAddr::V4(a) = nic.addr
            && private(a.ip)
            && !a.ip.is_loopback()
            && let Some(b) = a.broadcast
        {
            targets.insert(b);
            #[cfg(any(windows, target_os = "linux"))]
            targets.extend(
                neighbors
                    .iter()
                    .copied()
                    .filter(|ip| (u32::from(*ip) ^ u32::from(a.ip)) & u32::from(a.netmask) == 0),
            );
        }
    }
    ensure!(!targets.is_empty(), "Connect to Wi-Fi or Ethernet first");
    Ok(targets)
}
fn computer_name() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(unix)]
    let name = std::process::Command::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok());
    name.map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Keyboard Share".into())
}
fn advert(port: u16, cert: &[u8], name: &str) -> Vec<u8> {
    let name: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " -_.".contains(*c))
        .take(60)
        .collect();
    let mut out = MAGIC.to_vec();
    out.extend(port.to_be_bytes());
    out.push(name.len() as u8);
    out.extend(name.bytes());
    out.extend(cert);
    out
}
fn peer(data: &[u8], from: SocketAddr) -> Option<Peer> {
    let SocketAddr::V4(src) = from else {
        return None;
    };
    if !private(*src.ip()) || data.len() < 9 || data.len() > 1100 || !data.starts_with(MAGIC) {
        return None;
    }
    let port = u16::from_be_bytes([data[4], data[5]]);
    let end = 7 + data[6] as usize;
    if port == 0 || end > 67 || end >= data.len() {
        return None;
    }
    let name = std::str::from_utf8(&data[7..end]).ok()?;
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || " -_.".contains(c))
    {
        return None;
    }
    Some(Peer {
        name: name.to_string(),
        addr: SocketAddrV4::new(*src.ip(), port).into(),
        cert: data[end..].to_vec(),
    })
}
pub fn search(tx: &Sender<Notice>, cancel: &Cancel) -> Result<()> {
    discover(discovery_targets()?, tx, cancel)
}

/// Look for the same visible host at a specific private LAN address.
pub fn search_address(addr: Ipv4Addr, tx: &Sender<Notice>, cancel: &Cancel) -> Result<()> {
    ensure!(
        private(addr) && !addr.is_loopback(),
        "Enter a private LAN IPv4 address"
    );
    discover(BTreeSet::from([addr]), tx, cancel)
}
fn discover(targets: BTreeSet<Ipv4Addr>, tx: &Sender<Notice>, cancel: &Cancel) -> Result<()> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_broadcast(true)?;
    sock.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut probe = [0u8; 512];
    probe[..4].copy_from_slice(b"TKQ5");
    let mut next = Instant::now();
    let mut until = Instant::now() + Duration::from_secs(9);
    let mut seen = BTreeSet::new();
    let mut buf = [0; 1200];
    while Instant::now() < until {
        check(cancel)?;
        if Instant::now() >= next {
            for destination in &targets {
                let _ = sock.send_to(&probe, (*destination, PORT));
            }
            next = Instant::now() + Duration::from_millis(500);
        }
        match sock.recv_from(&mut buf) {
            Ok((len, src)) => {
                if let Some(p) = peer(&buf[..len], src)
                    && seen.len() < 32
                    && seen.insert(p.cert.clone())
                {
                    until = until.min(Instant::now() + Duration::from_millis(1200));
                    tx.send(Notice::Found(p))?;
                }
            }
            // An individual discovery target can answer a UDP probe with ICMP
            // port-unreachable. Keep receiving replies from the other hosts.
            Err(e)
                if timeout(&e)
                    || matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionRefused
                    ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    ensure!(
        !seen.is_empty(),
        "No computers found. On the other PC choose Host a device. Use the same LAN and allow the app on your private network."
    );
    Ok(())
}
fn timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}
fn send(w: &mut impl Write, buf: &[u8]) -> Result<()> {
    w.write_all(buf)?;
    w.flush()?;
    Ok(())
}
fn read<const N: usize>(r: &mut impl Read) -> Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = digest::Context::new(&digest::SHA256);
    for p in parts {
        h.update(p)
    }
    h.finish().as_ref().try_into().unwrap()
}

// Commit before either nonce is revealed. Bind the comparison to the TLS session,
// the two distinct roles and the exact capabilities the user is approving.
fn compare<S: Read + Write>(
    s: &mut S,
    binding: &[u8; 32],
    sender: bool,
    mode: Mode,
) -> Result<String> {
    let mut ours = [0; 32];
    SystemRandom::new()
        .fill(&mut ours)
        .map_err(|_| anyhow!("Random source unavailable"))?;
    let role = [sender as u8, mode.0];
    let other = [(!sender) as u8, mode.0];
    send(s, &hash(&[binding, &role, &ours]))?;
    let commitment = read::<32>(s)?;
    send(s, &ours)?;
    let theirs = read::<32>(s)?;
    ensure!(
        commitment == hash(&[binding, &other, &theirs]),
        "Pairing verification failed"
    );
    let (a, b) = if sender {
        (&ours, &theirs)
    } else {
        (&theirs, &ours)
    };
    let value = hash(&[b"TKS5 display", binding, &[mode.0], a, b]);
    Ok(format!(
        "{:02X}{:02X} {:02X}{:02X} {:02X}{:02X}",
        value[0], value[1], value[2], value[3], value[4], value[5]
    ))
}
fn approve<S: Read + Write>(
    s: &mut S,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    code: String,
    mode: Mode,
) -> Result<()> {
    let (choice, rx) = mpsc::channel();
    tx.send(Notice::Compare(code, mode, choice))?;
    let until = Instant::now() + Duration::from_secs(60);
    let ok = loop {
        check(cancel)?;
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(x) => break x,
            Err(mpsc::RecvTimeoutError::Disconnected) => break false,
            _ => {}
        }
        if Instant::now() >= until {
            break false;
        }
    };
    send(s, &[ok as u8])?;
    ensure!(ok, "Pairing declined or expired");
    ensure!(read::<1>(s)? == [1], "Other computer declined pairing");
    Ok(())
}
fn receive_stream(
    s: &mut impl ReadWrite,
    mode: Mode,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    let mut keys = BTreeSet::new();
    let mut buttons = BTreeSet::new();
    let mut result = (|| -> Result<()> {
        let mut frames = [0u8; BATCH * 5];
        let mut partial = 0;
        let mut movements = Vec::with_capacity(BATCH);
        loop {
            check(cancel)?;
            let n = s.read(&mut frames[partial..])?;
            ensure!(n > 0, "Receiver disconnected");
            let bytes = partial + n;
            let count = bytes / 5;
            for frame in frames[..bytes].as_chunks::<5>().0 {
                let event = Input::decode(*frame, mode)?;
                if let Input::Move(x, y) = event {
                    movements.push((x, y));
                    continue;
                }
                if !movements.is_empty() {
                    out.apply_moves(&movements)?;
                    movements.clear();
                }
                match event {
                    Input::Activate => out.route_changed(true),
                    Input::Release => {
                        for k in keys.clone() {
                            out.apply(Input::Key(k, false))?;
                            keys.remove(&k);
                        }
                        for b in buttons.clone() {
                            out.apply(Input::Button(b, false))?;
                            buttons.remove(&b);
                        }
                        out.route_changed(false);
                    }
                    Input::Key(k, true) => {
                        keys.insert(k);
                        out.apply(event)?;
                    }
                    Input::Key(k, false) => {
                        if keys.contains(&k) {
                            out.apply(event)?;
                            keys.remove(&k);
                        }
                    }
                    Input::Button(b, true) => {
                        buttons.insert(b);
                        out.apply(event)?;
                    }
                    Input::Button(b, false) => {
                        if buttons.contains(&b) {
                            out.apply(event)?;
                            buttons.remove(&b);
                        }
                    }
                    Input::Idle => out.idle()?,
                    _ => out.apply(event)?,
                }
            }
            if !movements.is_empty() {
                out.apply_moves(&movements)?;
                movements.clear();
            }
            if count > 0 {
                send(s, &[1; BATCH][..count])?;
            }
            frames.copy_within(count * 5..bytes, 0);
            partial = bytes % 5;
        }
    })();
    for e in keys
        .into_iter()
        .map(|k| Input::Key(k, false))
        .chain(buttons.into_iter().map(|b| Input::Button(b, false)))
    {
        if let Err(err) = out.apply(e) {
            result = Err(err)
        }
    }
    result
}
trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}
fn receive(
    mut s: quic::Wire,
    offer: Option<&[u8]>,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    let name = computer_name();
    let name: Vec<u8> = name
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .take(63)
        .collect();
    send(&mut s, &[mode.0, name.len() as u8])?;
    send(&mut s, &name)?;
    ensure!((1..=3).contains(&mode.0), "Unknown device choice");
    let binding = s.binding()?;
    let code = compare(&mut s, &binding, false, mode)?;
    s.limit = Duration::from_secs(65);
    approve(&mut s, tx, cancel, code, mode)?;
    s.limit = IO;
    if s.numbered() {
        send(&mut s, &guest_numbers::local_id()?)?;
        if s.protocol().as_deref() == Some(b"tidedesk-input/8") {
            saved_host::guest(&mut s, offer.context("No guest certificate")?, tx, mode)?;
        }
        let n = u32::from_be_bytes(read::<4>(&mut s)?);
        ensure!(n != 0, "Invalid guest number");
        out.guest_number(n);
        tx.send(Notice::GuestNumber(n))?;
    }
    tx.send(Notice::Live(mode))?;
    receive_stream(&mut s, mode, cancel, out)
}
pub fn host(
    slot: usize,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    events: Receiver<Input>,
) -> Result<()> {
    // Multiplex additional QUIC sessions on the fourth existing firewall port.
    type Listener = (quinn::Endpoint, Vec<u8>);
    static SHARED: std::sync::Mutex<std::sync::Weak<Listener>> =
        std::sync::Mutex::new(std::sync::Weak::new());
    let preferred_port = PORT + 1 + slot.min(3) as u16;
    let open = |port| quic::listener((Ipv4Addr::UNSPECIFIED, port).into()).map(Arc::new);
    let shared = || -> Result<Arc<Listener>> {
        let mut weak = SHARED.lock().map_err(|_| anyhow!("Listener unavailable"))?;
        if let Some(endpoint) = weak.upgrade() {
            return Ok(endpoint);
        }
        let endpoint = open(PORT + 4)?;
        *weak = Arc::downgrade(&endpoint);
        Ok(endpoint)
    };
    let listener = if slot >= 3 {
        shared()?
    } else {
        open(preferred_port).or_else(|_| shared())?
    };
    let (ep, cert) = listener.as_ref();
    let discovery =
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).context("Discovery port in use")?;
    discovery.set_read_timeout(Some(Duration::from_millis(200)))?;
    let name = computer_name();
    let msg = advert(ep.local_addr()?.port(), cert, &name);
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let worker = thread::spawn(move || {
        let mut buf = [0; 513];
        while !flag.load(Ordering::Acquire) {
            if let Ok((512, SocketAddr::V4(a))) = discovery.recv_from(&mut buf)
                && private(*a.ip())
                && &buf[..4] == b"TKQ5"
                && msg.len() <= 512
            {
                let _ = discovery.send_to(&msg, a);
            }
        }
    });
    let result = (|| {
        tx.send(Notice::Status(
            "Visible for two minutes. On the laptop choose Search hosts.".into(),
        ))?;
        quic::accept(ep.clone(), cancel)
    })();
    done.store(true, Ordering::Release);
    let _ = worker.join();
    send_inputs_numbered(result?, tx, cancel, events, u32::try_from(slot + 1)?)
}
pub fn connect(
    p: &Peer,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    let offer = saved_host::offered_certificate().ok();
    let wire = quic::dial(p, cancel, offer.is_some())?;
    receive(wire, offer.as_deref(), mode, tx, cancel, out)
}
/// Like [connect], but offers `guest_cert` in the certificate swap, so that the
/// holder of its key, such as a login-screen service, dials the host later.
pub fn connect_as(
    p: &Peer,
    guest_cert: &[u8],
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    saved_host::check_certificate(guest_cert)?;
    let wire = quic::dial(p, cancel, true)?;
    receive(wire, Some(guest_cert), mode, tx, cancel, out)
}
#[cfg(test)]
fn send_inputs(
    s: quic::Wire,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    events: Receiver<Input>,
) -> Result<()> {
    send_inputs_numbered(s, tx, cancel, events, 1)
}
fn send_inputs_numbered(
    mut s: quic::Wire,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    events: Receiver<Input>,
    preferred: u32,
) -> Result<()> {
    let mode = Mode(read::<1>(&mut s)?[0]);
    ensure!((1..=3).contains(&mode.0), "Unknown device choice");
    let len = read::<1>(&mut s)?[0] as usize;
    ensure!(len <= 63, "Invalid computer name");
    let mut name = vec![0; len];
    s.read_exact(&mut name)?;
    ensure!(
        name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-'),
        "Invalid computer name"
    );
    tx.send(Notice::Remote(format!(
        "{} ({})",
        String::from_utf8(name)?,
        s.remote_ip()
    )))?;
    let binding = s.binding()?;
    let code = compare(&mut s, &binding, true, mode)?;
    s.limit = Duration::from_secs(65);
    approve(&mut s, tx, cancel, code, mode)?;
    s.limit = IO;
    if s.numbered() {
        let id = read::<32>(&mut s)?;
        let login_cert = if s.protocol().as_deref() == Some(b"tidedesk-input/8") {
            Some(saved_host::host(&mut s, tx, mode)?)
        } else {
            None
        };
        let n = match login_cert.as_deref() {
            Some(cert) => guest_numbers::number_moving(cert, &id, preferred)?,
            None => guest_numbers::number_for(&id, preferred)?,
        };
        send(&mut s, &n.to_be_bytes())?;
        tx.send(Notice::GuestNumber(n))?;
    }
    tx.send(Notice::Live(mode))?;
    let reports_route = s.reports_route();
    let (reader, writer) = s.halves();
    stream_events(reader, writer, events, tx, cancel, reports_route)
}
const BATCH: usize = 32;

fn stream_events(
    reader: impl Read + Send,
    mut writer: impl Write,
    events: Receiver<Input>,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    reports_route: bool,
) -> Result<()> {
    let encode = |event: Input| {
        if event == Input::Activate && !reports_route {
            Input::Idle.encode()
        } else {
            event.encode()
        }
    };
    // Cap unacknowledged batches while allowing fresh motion to travel during a round trip.
    let (pending, batches) = mpsc::sync_channel(4);
    thread::scope(|scope| {
        let worker = scope.spawn(move || read_acks(reader, batches, tx));
        let sent = (move || -> Result<()> {
            loop {
                check(cancel)?;
                let event = match events.recv_timeout(Duration::from_millis(350)) {
                    Ok(e) => e,
                    Err(mpsc::RecvTimeoutError::Timeout) => Input::Idle,
                    Err(_) => break,
                };
                // Send queued events together. Waiting for one round trip per movement
                // can otherwise fill the host queue on a high-polling-rate mouse.
                let mut bytes = [0u8; BATCH * 5];
                bytes[..5].copy_from_slice(&encode(event));
                let mut count = 1;
                while count < BATCH {
                    let Ok(next) = events.try_recv() else {
                        break;
                    };
                    bytes[count * 5..(count + 1) * 5].copy_from_slice(&encode(next));
                    count += 1;
                }
                let started = Instant::now();
                send(&mut writer, &bytes[..count * 5])?;
                pending.send((started, count))?;
            }
            Ok(())
        })();
        let received = worker
            .join()
            .map_err(|_| anyhow!("Acknowledgement worker stopped"))?;
        received.and(sent)
    })
}

fn read_acks(
    mut reader: impl Read,
    batches: Receiver<(Instant, usize)>,
    tx: &Sender<Notice>,
) -> Result<()> {
    let mut latency = Vec::with_capacity(32);
    let mut last_report = Instant::now();
    for (started, count) in batches {
        let mut acknowledgements = [0; BATCH];
        reader.read_exact(&mut acknowledgements[..count])?;
        ensure!(
            acknowledgements[..count].iter().all(|a| *a == 1),
            "Receiver disconnected"
        );
        latency.push(started.elapsed().as_micros());
        if latency.len() == 32 {
            if last_report.elapsed() >= Duration::from_secs(1) {
                latency.sort_unstable();
                tx.send(Notice::Latency(latency[15], latency[30]))?;
                last_report = Instant::now();
            }
            latency.clear();
        }
    }
    Ok(())
}
pub fn enqueue(q: &SyncSender<Input>, cancel: &Cancel, event: Input) {
    if q.try_send(event).is_err() {
        cancel.store(true, Ordering::Release)
    }
}

#[cfg(test)]
mod tests;
