use super::local;
use anyhow::{Result, ensure};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tidedesk_input_share::{Input, Mode, Output, windows::WindowsOutput};

use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::CertificateDer,
};
type ServerStream = StreamOwned<ServerConnection, TcpStream>;

const NUMBERED: &[u8] = b"tks-desktop-status/2";
const STATUS_PROTOCOL: &[u8] = b"tks-desktop-status/1";
pub const PORT: u16 = 48393;
#[derive(Clone, Default)]
pub struct Desktop(
    Arc<Mutex<Option<(u32, ServerStream)>>>,
    Arc<std::sync::atomic::AtomicU32>,
);
impl Desktop {
    pub fn listen(
        &self,
        listener: TcpListener,
        id: &tidedesk_input_share::remembered::Identity,
        number: u8,
    ) -> Result<()> {
        let mut config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_no_client_auth()
            .with_single_cert(
                vec![id.certificate.clone()],
                id.private_key.clone_key().into(),
            )?;
        config.alpn_protocols = vec![NUMBERED.to_vec(), STATUS_PROTOCOL.to_vec()];
        self.1
            .store(u32::from(number), std::sync::atomic::Ordering::Release);
        let label = self.1.clone();
        let config = Arc::new(config);
        let slot = self.0.clone();
        thread::spawn(move || {
            for result in listener.incoming() {
                let Ok(stream) = result else { break };
                let Some(session) = local::unlocked_console() else {
                    continue;
                };
                if local::same_binary(&stream, session).is_err() {
                    continue;
                }
                if stream.set_nodelay(true).is_err()
                    || stream
                        .set_read_timeout(Some(Duration::from_secs(1)))
                        .is_err()
                    || stream
                        .set_write_timeout(Some(Duration::from_secs(1)))
                        .is_err()
                {
                    continue;
                }
                let Ok(tls) = ServerConnection::new(config.clone()) else {
                    continue;
                };
                let mut stream = StreamOwned::new(tls, stream);
                let mut ready = [0];
                if stream.read_exact(&mut ready).is_ok() && ready == [1] {
                    let mut current = slot.lock().unwrap();
                    let number = label.load(std::sync::atomic::Ordering::Acquire);
                    let bytes = number.to_be_bytes();
                    let legacy = [if number <= 4 { number as u8 } else { 0 }];
                    let header = match stream.conn.alpn_protocol() {
                        Some(p) if p == NUMBERED => bytes.as_slice(),
                        Some(p) if p == STATUS_PROTOCOL => legacy.as_slice(),
                        _ => &[],
                    };
                    if stream.write_all(header).is_err() || stream.flush().is_err() {
                        continue;
                    }
                    *current = Some((session, stream));
                }
            }
        });
        Ok(())
    }
    pub fn guest_number(&self, n: u32) {
        let mut current = self.0.lock().unwrap();
        if self.1.swap(n, std::sync::atomic::Ordering::AcqRel) != n {
            current.take();
        }
    }
    pub fn close(&self) {
        self.0.lock().unwrap().take();
    }
    pub fn ready(&self, session: u32) -> bool {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(id, _)| *id == session)
    }
}
const MOVE_BATCH: u8 = 7;
const MAX_MOVES: usize = 32;
impl Desktop {
    fn deliver(&self, frame: &[u8], motion: bool) -> Result<()> {
        let mut slot = self.0.lock().unwrap();
        let Some((session, s)) = slot.as_mut() else {
            return Ok(());
        };
        let console = if motion {
            local::motion_console()
        } else {
            local::unlocked_console()
        };
        if console != Some(*session) {
            return Ok(());
        }
        let mut ack = [0];
        let result = s
            .write_all(frame)
            .and_then(|_| s.flush())
            .and_then(|_| s.read_exact(&mut ack));
        if result.is_err() || ack != [1] {
            *slot = None;
            // Delivery is ambiguous after disconnect. Do not replay this event;
            // the next refresh selects HID and releases/suppresses held inputs.
        }
        Ok(())
    }
}
impl Output for Desktop {
    fn route_changed(&mut self, active: bool) {
        if !active {
            let _ = self.apply(Input::Release);
        }
    }
    fn apply(&mut self, event: Input) -> Result<()> {
        self.deliver(&event.encode(), matches!(event, Input::Move(..)))
    }
    fn apply_moves(&mut self, movements: &[(i16, i16)]) -> Result<()> {
        for chunk in movements.chunks(MAX_MOVES) {
            if let [single] = chunk {
                self.apply(Input::Move(single.0, single.1))?;
                continue;
            }
            let mut frame = [0u8; 5 + 4 * MAX_MOVES];
            frame[0] = MOVE_BATCH;
            frame[1] = chunk.len() as u8;
            for (bytes, (x, y)) in frame[5..].as_chunks_mut::<4>().0.iter_mut().zip(chunk) {
                bytes[..2].copy_from_slice(&x.to_be_bytes());
                bytes[2..].copy_from_slice(&y.to_be_bytes());
            }
            self.deliver(&frame[..5 + 4 * chunk.len()], true)?;
        }
        Ok(())
    }
}
pub fn agent() -> Result<()> {
    use std::collections::BTreeSet;
    super::indicator::start();
    loop {
        let Some(session) = local::unlocked_console() else {
            thread::sleep(Duration::from_millis(250));
            continue;
        };
        let Ok(s) = TcpStream::connect(("127.0.0.1", PORT)) else {
            // Revoked access ends the agent; Settings starts a new one if it is enabled again.
            use tidedesk_input_share::login_pair;
            if login_pair::packaged()
                && login_pair::grant_key(false)
                    .and_then(|k| Ok(k.get_value::<String, _>("AllowedHost")?))
                    .is_err()
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(250));
            continue;
        };
        let mut roots = RootCertStore::empty();
        let cert = tidedesk_input_share::login_pair::guest_certificate()?;
        roots.add(CertificateDer::from(cert))?;
        let mut client = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_root_certificates(roots)
            .with_no_client_auth();
        client.alpn_protocols = vec![NUMBERED.to_vec(), STATUS_PROTOCOL.to_vec()];
        let tls = ClientConnection::new(Arc::new(client), "keyboard.local".try_into()?)?;
        s.set_nodelay(true)?;
        let mut s = StreamOwned::new(tls, s);
        s.write_all(&[1])?;
        s.flush()?;
        let mut keys = BTreeSet::new();
        let mut buttons = BTreeSet::new();
        let mut output = WindowsOutput;
        let mut motion = super::motion::Motion::new(session);
        let result = (|| -> Result<()> {
            let mut bytes = [0; 4];
            match s.conn.alpn_protocol() {
                Some(p) if p == NUMBERED => s.read_exact(&mut bytes)?,
                Some(p) if p == STATUS_PROTOCOL => s.read_exact(&mut bytes[3..])?,
                _ => {}
            }
            super::indicator::connected(Some(u32::from_be_bytes(bytes)));
            loop {
                let mut frame = [0; 5];
                s.read_exact(&mut frame)?;
                if frame[0] == MOVE_BATCH {
                    let count = usize::from(frame[1]);
                    ensure!(
                        (1..=MAX_MOVES).contains(&count) && frame[2..] == [0, 0, 0],
                        "Invalid movement batch"
                    );
                    let mut bytes = [0; 4 * MAX_MOVES];
                    s.read_exact(&mut bytes[..4 * count])?;
                    let mut moves = [(0, 0); MAX_MOVES];
                    for (dest, b) in moves[..count].iter_mut().zip(bytes.as_chunks::<4>().0) {
                        *dest = (
                            i16::from_be_bytes([b[0], b[1]]),
                            i16::from_be_bytes([b[2], b[3]]),
                        );
                    }
                    ensure!(local::motion_console() == Some(session), "Session changed");
                    for &(x, y) in &moves[..count] {
                        motion.push(x, y)?;
                    }
                    s.write_all(&[1])?;
                    s.flush()?;
                    continue;
                }
                let e = Input::decode(frame, Mode(3))?;
                let console = if matches!(e, Input::Move(..)) {
                    local::motion_console()
                } else {
                    local::unlocked_console()
                };
                ensure!(console == Some(session), "Session changed");
                if let Input::Move(x, y) = e {
                    motion.push(x, y)?;
                } else {
                    motion.flush()?;
                    output.apply(e)?;
                }
                match e {
                    Input::Key(k, true) => {
                        keys.insert(k);
                    }
                    Input::Key(k, false) => {
                        keys.remove(&k);
                    }
                    Input::Button(b, true) => {
                        buttons.insert(b);
                    }
                    Input::Button(b, false) => {
                        buttons.remove(&b);
                    }
                    _ => {}
                }
                s.write_all(&[1])?;
                s.flush()?;
            }
        })();
        super::indicator::connected(None);
        drop(motion);
        drop(s);
        if !keys.is_empty() || !buttons.is_empty() {
            while local::unlocked_console() != Some(session) {
                thread::sleep(Duration::from_millis(250));
            }
            for k in keys {
                let _ = output.apply(Input::Key(k, false));
            }
            for b in buttons {
                let _ = output.apply(Input::Button(b, false));
            }
        }
        if result.is_err() {
            thread::sleep(Duration::from_millis(200));
        }
    }
}
