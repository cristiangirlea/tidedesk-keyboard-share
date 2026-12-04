use super::*;
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{Connection, Endpoint, RecvStream, SendStream, TransportConfig};
use std::{future::Future, io, sync::OnceLock};
use tokio::runtime::{Builder, Runtime};

fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("QUIC runtime")
    })
}
fn transport() -> Arc<TransportConfig> {
    let mut t = TransportConfig::default();
    t.max_concurrent_bidi_streams(1u8.into())
        .max_concurrent_uni_streams(0u8.into())
        .receive_window(8192u32.into())
        .stream_receive_window(8192u32.into())
        .keep_alive_interval(Some(Duration::from_secs(1)))
        // With a keep-alive every second, five silent seconds mean the peer restarted or
        // left; the host then listens again instead of holding a dead guest for 30 s.
        .max_idle_timeout(Some(
            quinn::IdleTimeout::try_from(Duration::from_secs(5)).expect("valid idle timeout"),
        ));
    Arc::new(t)
}
pub(super) fn listener(addr: SocketAddr) -> Result<(Endpoint, Vec<u8>)> {
    let generated = rcgen::generate_simple_self_signed(vec!["keyboard.local".into()])?;
    let cert = generated.cert.der().clone();
    let mut tls = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.clone()],
            PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()).into(),
        )?;
    tls.alpn_protocols = vec![
        b"tidedesk-input/7".to_vec(),
        b"tidedesk-input/6".to_vec(),
        ALPN.to_vec(),
    ];
    // Only a Windows host keeps listeners for guests that dial it again.
    #[cfg(any(windows, test))]
    tls.alpn_protocols.insert(0, b"tidedesk-input/8".to_vec());
    Ok((server_endpoint(addr, tls)?, cert.to_vec()))
}
pub(super) fn server_endpoint(addr: SocketAddr, tls: ServerConfig) -> Result<Endpoint> {
    let mut conf = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    conf.transport_config(transport());
    conf.max_incoming(8);
    let _guard = runtime().enter();
    Ok(Endpoint::server(conf, addr)?)
}
fn wait<T>(f: impl Future<Output = T>, cancel: &Cancel, limit: Duration) -> io::Result<T> {
    runtime().block_on(async {
        let end = tokio::time::Instant::now() + limit;
        tokio::pin!(f);
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Stopped"));
            }
            let step = (tokio::time::Instant::now() + Duration::from_millis(100)).min(end);
            if let Ok(v) = tokio::time::timeout_at(step, &mut f).await {
                return Ok(v);
            }
            if tokio::time::Instant::now() >= end {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
    })
}
pub(super) struct Wire {
    _endpoint: Endpoint,
    conn: Connection,
    /// The address this side dialled or accepted from.
    dialled: SocketAddr,
    send: SendStream,
    recv: RecvStream,
    cancel: Cancel,
    pub(super) limit: Duration,
}
impl Wire {
    pub(super) fn local_port(&self) -> Result<u16> {
        Ok(self._endpoint.local_addr()?.port())
    }
    pub(super) fn remote(&self) -> SocketAddr {
        self.conn.remote_address()
    }
    /// Where this side reached the peer. A host can answer from another of its
    /// addresses, so this, not the connection's current address, is worth saving.
    pub(super) fn dialled(&self) -> SocketAddr {
        self.dialled
    }
    pub(super) fn halves(&mut self) -> (impl Read + Send + '_, impl Write + '_) {
        (
            StreamReader(&mut self.recv, &self.cancel, self.limit),
            StreamWriter(&mut self.send, &self.cancel, self.limit),
        )
    }
    pub(super) fn check_leaf(&self, expected: &CertificateDer) -> Result<()> {
        let chain = self
            .conn
            .peer_identity()
            .and_then(|p| p.downcast::<Vec<CertificateDer>>().ok())
            .context("No authenticated peer certificate")?;
        ensure!(chain.first() == Some(expected), "Peer identity changed");
        Ok(())
    }
    pub(super) fn remote_ip(&self) -> std::net::IpAddr {
        self.conn.remote_address().ip()
    }
    pub(super) fn protocol(&self) -> Option<Vec<u8>> {
        self.conn
            .handshake_data()
            .and_then(|data| data.downcast::<quinn::crypto::rustls::HandshakeData>().ok())
            .and_then(|data| data.protocol)
    }
    pub(super) fn reports_route(&self) -> bool {
        matches!(
            self.protocol().as_deref(),
            Some(b"tidedesk-input/6" | b"tidedesk-input/7" | b"tidedesk-input/8")
        )
    }
    pub(super) fn numbered(&self) -> bool {
        matches!(
            self.protocol().as_deref(),
            Some(b"tidedesk-input/7" | b"tidedesk-input/8")
        )
    }
    pub(super) fn binding(&self) -> Result<[u8; 32]> {
        let mut key = [0; 32];
        self.conn
            .export_keying_material(&mut key, ALPN, b"")
            .map_err(|_| anyhow!("QUIC binding unavailable"))?;
        Ok(key)
    }
}
struct StreamReader<'a>(&'a mut RecvStream, &'a Cancel, Duration);
struct StreamWriter<'a>(&'a mut SendStream, &'a Cancel, Duration);

impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.halves().0.read(b)
    }
}
impl Read for StreamReader<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        wait(self.0.read(b), self.1, self.2)?
            .map(|n| n.unwrap_or(0))
            .map_err(io::Error::other)
    }
}
impl Write for Wire {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.halves().1.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Write for StreamWriter<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        wait(self.0.write(b), self.1, self.2)?.map_err(io::Error::other)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.send.finish();
    }
}
pub(super) fn accept(ep: Endpoint, cancel: &Cancel) -> Result<Wire> {
    let conn = wait(
        async {
            loop {
                let incoming = ep.accept().await.context("Receiver closed")?;
                if !matches!(incoming.remote_address(),SocketAddr::V4(a) if private(*a.ip())) {
                    incoming.refuse();
                    continue;
                }
                if !incoming.remote_address_validated() {
                    let _ = incoming.retry();
                    continue;
                }
                if let Ok(Ok(c)) = tokio::time::timeout(IO, incoming).await {
                    return Ok::<_, anyhow::Error>(c);
                }
            }
        },
        cancel,
        WAIT,
    )??;
    let (send, recv) = wait(conn.accept_bi(), cancel, IO)??;
    Ok(Wire {
        _endpoint: ep,
        dialled: conn.remote_address(),
        conn,
        send,
        recv,
        cancel: cancel.clone(),
        limit: IO,
    })
}
/// `offer_saved` asks to swap certificates, so the guest can dial the host again.
pub(super) fn dial(p: &Peer, cancel: &Cancel, offer_saved: bool) -> Result<Wire> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(p.cert.clone()))?;
    let mut tls = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![
        b"tidedesk-input/7".to_vec(),
        b"tidedesk-input/6".to_vec(),
        ALPN.to_vec(),
    ];
    if offer_saved {
        tls.alpn_protocols.insert(0, b"tidedesk-input/8".to_vec());
    }
    dial_tls(p.addr, tls, cancel)
}
#[cfg(not(test))]
pub(super) const HOST_PORTS: std::ops::RangeInclusive<u16> = 48372..=48375;
// Tests use their own range, so a running app's listener never meets them.
#[cfg(test)]
pub(super) const HOST_PORTS: std::ops::RangeInclusive<u16> = 48472..=48475;
/// Dials every host port at once. A port busy at pairing time moves the host's
/// listener, and only the pinned peer can complete the TLS handshake on any of them.
pub(super) fn dial_tls_any(addr: SocketAddr, tls: ClientConfig, cancel: &Cancel) -> Result<Wire> {
    if !HOST_PORTS.contains(&addr.port()) {
        return dial_tls(addr, tls, cancel);
    }
    let (tx, rx) = mpsc::channel();
    let mut attempts = Vec::new();
    for port in std::iter::once(addr.port()).chain(HOST_PORTS.filter(|&p| p != addr.port())) {
        let stop: Cancel = Arc::new(AtomicBool::new(false));
        let (tx, tls, attempt) = (tx.clone(), tls.clone(), stop.clone());
        thread::spawn(move || {
            let _ = tx.send((
                port,
                dial_tls(SocketAddr::new(addr.ip(), port), tls, &attempt),
            ));
        });
        attempts.push(stop);
    }
    drop(tx);
    let stop_all = || {
        attempts
            .iter()
            .for_each(|s| s.store(true, Ordering::Release))
    };
    let mut first_error = None;
    loop {
        if cancel.load(Ordering::Acquire) {
            stop_all();
            bail!("Cancelled");
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((_, Ok(mut wire))) => {
                stop_all();
                wire.cancel = cancel.clone();
                return Ok(wire);
            }
            Ok((port, Err(e))) => {
                if port == addr.port() || first_error.is_none() {
                    first_error = Some(e);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(first_error.unwrap_or_else(|| anyhow!("Host unreachable")));
            }
        }
    }
}
pub(super) fn dial_tls(addr: SocketAddr, tls: ClientConfig, cancel: &Cancel) -> Result<Wire> {
    let mut cfg = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(transport());
    let (ep, pending) = {
        let _guard = runtime().enter();
        let mut ep = Endpoint::client("0.0.0.0:0".parse()?)?;
        ep.set_default_client_config(cfg);
        let pending = ep.connect(addr, "keyboard.local")?;
        (ep, pending)
    };
    let conn = wait(pending, cancel, IO)
        .context("QUIC receiver unreachable. Check visibility and Windows Firewall")??;
    let (send, recv) = wait(conn.open_bi(), cancel, IO)??;
    Ok(Wire {
        _endpoint: ep,
        dialled: addr,
        conn,
        send,
        recv,
        cancel: cancel.clone(),
        limit: IO,
    })
}
