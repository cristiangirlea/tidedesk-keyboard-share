use anyhow::{Context, Result, anyhow, bail, ensure};
use if_addrs::IfAddr;
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const PORT: u16 = 48371;
const MAGIC: &[u8] = b"TKS2";
const IO: Duration = Duration::from_secs(4);
const WAIT: Duration = Duration::from_secs(120);
const ALPN: &[u8] = b"tidedesk-input/2";
pub type Cancel = Arc<AtomicBool>;
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub name: String,
    pub addr: SocketAddr,
    cert: Vec<u8>,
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
    Found(Peer),
    Compare(String, Mode, Sender<bool>),
    Live(Mode),
    Status(String),
    End(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Idle,
    Release,
    Key(u16, bool),
    Move(u16, u16),
    Button(u8, bool),
    Wheel(i16),
}
impl Input {
    fn encode(self) -> [u8; 5] {
        let (kind, a, b) = match self {
            Self::Idle => (0, 0, 0),
            Self::Release => (1, 0, 0),
            Self::Key(k, d) => (2, k, d as u16),
            Self::Move(x, y) => (3, x, y),
            Self::Button(b, d) => (4, b as u16, d as u16),
            Self::Wheel(d) => (5, d as u16, 0),
        };
        let [a0, a1] = a.to_be_bytes();
        let [b0, b1] = b.to_be_bytes();
        [kind, a0, a1, b0, b1]
    }
    fn decode(buf: [u8; 5], mode: Mode) -> Result<Self> {
        let a = u16::from_be_bytes([buf[1], buf[2]]);
        let b = u16::from_be_bytes([buf[3], buf[4]]);
        Ok(match buf[0] {
            0 if a == 0 && b == 0 => Self::Idle,
            1 if a == 0 && b == 0 => Self::Release,
            2 if mode.keys() && b <= 1 && (1..=0x7f).contains(&(a & 255)) && (a >> 8) <= 1 => {
                Self::Key(a, b == 1)
            }
            3 if mode.mouse() => Self::Move(a, b),
            4 if mode.mouse() && a < 3 && b <= 1 => Self::Button(a as u8, b == 1),
            5 if mode.mouse() && b == 0 => Self::Wheel(a as i16),
            _ => bail!("Unexpected input for approved devices"),
        })
    }
}
pub trait Output {
    fn apply(&mut self, event: Input) -> Result<()>;
}
fn check(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Stopped");
    Ok(())
}
fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local() || ip.is_loopback()
}
fn routes() -> Result<Vec<(Ipv4Addr, Ipv4Addr)>> {
    let mut res = Vec::new();
    for nic in if_addrs::get_if_addrs()? {
        if let IfAddr::V4(a) = nic.addr
            && private(a.ip)
            && !a.ip.is_loopback()
            && let Some(b) = a.broadcast
        {
            res.push((a.ip, b));
        }
    }
    ensure!(!res.is_empty(), "Connect to Wi-Fi or Ethernet first");
    Ok(res)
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
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))
        .context("Could not open nearby search. Close other search windows")?;
    sock.set_read_timeout(Some(Duration::from_millis(250)))?;
    let mut until = Instant::now() + Duration::from_secs(9);
    let mut seen = BTreeSet::new();
    let mut buf = [0; 1200];
    while Instant::now() < until {
        check(cancel)?;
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
            Err(e) if timeout(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }
    ensure!(
        !seen.is_empty(),
        "No computers found. On the other PC choose Make visible. Use the same LAN and allow the app on your private network."
    );
    Ok(())
}
fn timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}
fn socket(s: &TcpStream) -> Result<()> {
    // Windows accepted sockets inherit nonblocking mode from the discovery listener.
    s.set_nonblocking(false)?;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(IO))?;
    s.set_write_timeout(Some(IO))?;
    Ok(())
}
// Wake a blocked handshake, confirmation read, or input read when the user presses Stop.
struct Interrupt(mpsc::Sender<()>);
impl Interrupt {
    fn watch(s: &TcpStream, cancel: &Cancel) -> Result<Self> {
        let socket = s.try_clone()?;
        let stop = cancel.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            while matches!(
                rx.recv_timeout(Duration::from_millis(80)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                if stop.load(Ordering::Acquire) {
                    let _ = socket.shutdown(std::net::Shutdown::Both);
                    break;
                }
            }
        });
        Ok(Self(tx))
    }
}
impl Drop for Interrupt {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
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
    let value = hash(&[b"TKS2 display", binding, &[mode.0], a, b]);
    let n = u64::from_be_bytes(value[..8].try_into().unwrap()) % 1_000_000;
    Ok(format!("{:03} {:03}", n / 1000, n % 1000))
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
fn config_server() -> Result<(Arc<ServerConfig>, Vec<u8>)> {
    let generated = rcgen::generate_simple_self_signed(vec!["keyboard.local".to_string()])?;
    let cert = generated.cert.der().clone();
    let mut config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.clone()],
            PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()).into(),
        )?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    Ok((Arc::new(config), cert.to_vec()))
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
        loop {
            check(cancel)?;
            let event = Input::decode(read(s)?, mode)?;
            match event {
                Input::Release => {
                    for k in keys.clone() {
                        out.apply(Input::Key(k, false))?;
                        keys.remove(&k);
                    }
                    for b in buttons.clone() {
                        out.apply(Input::Button(b, false))?;
                        buttons.remove(&b);
                    }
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
                Input::Idle => {}
                _ => out.apply(event)?,
            }
            send(s, &[1])?;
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
fn server(
    tcp: TcpStream,
    cfg: Arc<ServerConfig>,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    socket(&tcp)?;
    let _interrupt = Interrupt::watch(&tcp, cancel)?;
    let mut s = StreamOwned::new(ServerConnection::new(cfg)?, tcp);
    let mode = Mode(read::<1>(&mut s)?[0]);
    ensure!((1..=3).contains(&mode.0), "Unknown device choice");
    ensure!(
        s.conn.alpn_protocol() == Some(ALPN),
        "Incompatible keyboard sharing version"
    );
    let binding = s.conn.export_keying_material([0u8; 32], ALPN, None)?;
    let code = compare(&mut s, &binding, false, mode)?;
    s.sock.set_read_timeout(Some(Duration::from_secs(65)))?;
    approve(&mut s, tx, cancel, code, mode)?;
    socket(&s.sock)?;
    tx.send(Notice::Live(mode))?;
    receive_stream(&mut s, mode, cancel, out)
}
pub fn visible(tx: &Sender<Notice>, cancel: &Cancel, out: &mut impl Output) -> Result<()> {
    let (conf, cert) = config_server()?;
    let mut listeners = Vec::new();
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Keyboard Share".into());
    for (ip, broadcast) in routes()? {
        let Ok(tcp) = TcpListener::bind((ip, 0)) else {
            continue;
        };
        tcp.set_nonblocking(true)?;
        let Ok(udp) = UdpSocket::bind((ip, 0)) else {
            continue;
        };
        udp.set_broadcast(true)?;
        let bytes = advert(tcp.local_addr()?.port(), &cert, &name);
        listeners.push((tcp, udp, broadcast, bytes))
    }
    ensure!(!listeners.is_empty(), "No usable network interface");
    tx.send(Notice::Status(
        "Visible for two minutes. Search from the other PC.".into(),
    ))?;
    let until = Instant::now() + WAIT;
    let mut announce = Instant::now();
    while Instant::now() < until {
        check(cancel)?;
        let now = Instant::now();
        for (tcp, udp, dest, msg) in &listeners {
            if now >= announce {
                let _ = udp.send_to(msg, (*dest, PORT));
            }
            match tcp.accept() {
                Ok((s, SocketAddr::V4(a))) if private(*a.ip()) => {
                    drop(listeners);
                    return server(s, conf, tx, cancel, out);
                }
                Ok(_) => {}
                Err(e) if timeout(&e) => {}
                Err(e) => return Err(e.into()),
            }
        }
        if now >= announce {
            announce = now + Duration::from_millis(500)
        }
        thread::sleep(Duration::from_millis(40));
    }
    bail!("Visibility expired. Choose Make visible to try again.")
}
fn client_stream(p: &Peer) -> Result<StreamOwned<ClientConnection, TcpStream>> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(p.cert.clone()))?;
    let mut config = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec()];
    let tcp = TcpStream::connect_timeout(&p.addr, IO)
        .context("Receiver unavailable. Make it visible and search again")?;
    socket(&tcp)?;
    Ok(StreamOwned::new(
        ClientConnection::new(Arc::new(config), ServerName::try_from("keyboard.local")?)?,
        tcp,
    ))
}
pub fn connect(
    p: &Peer,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    events: Receiver<Input>,
) -> Result<()> {
    let mut s = client_stream(p)?;
    let _interrupt = Interrupt::watch(&s.sock, cancel)?;
    send(&mut s, &[mode.0])?;
    ensure!(s.conn.alpn_protocol() == Some(ALPN), "Incompatible version");
    let binding = s.conn.export_keying_material([0u8; 32], ALPN, None)?;
    let code = compare(&mut s, &binding, true, mode)?;
    s.sock.set_read_timeout(Some(Duration::from_secs(65)))?;
    approve(&mut s, tx, cancel, code, mode)?;
    socket(&s.sock)?;
    tx.send(Notice::Live(mode))?;
    loop {
        check(cancel)?;
        let event = match events.recv_timeout(Duration::from_millis(350)) {
            Ok(e) => e,
            Err(mpsc::RecvTimeoutError::Timeout) => Input::Idle,
            Err(_) => break,
        };
        send(&mut s, &event.encode())?;
        ensure!(read::<1>(&mut s)? == [1], "Receiver disconnected");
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
