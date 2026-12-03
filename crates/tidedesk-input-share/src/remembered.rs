//! Reconnect two explicitly enrolled devices. Callers supply the peer certificate
//! from their protected enrollment store. Discovery data is never a trust source.
use super::*;
use rustls::server::WebPkiClientVerifier;

const NUMBERED: &[u8] = b"tidedesk-input/enrolled/2";
const PROTOCOL: &[u8] = b"tidedesk-input/enrolled/1";

pub struct Identity {
    pub certificate: CertificateDer<'static>,
    pub private_key: PrivatePkcs8KeyDer<'static>,
}

fn roots(peer: &CertificateDer<'static>) -> Result<RootCertStore> {
    let mut roots = RootCertStore::empty();
    roots.add(peer.clone())?;
    Ok(roots)
}

fn server(identity: &Identity, peer: &CertificateDer<'static>) -> Result<ServerConfig> {
    let verifier = WebPkiClientVerifier::builder(Arc::new(roots(peer)?)).build()?;
    let mut tls = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![identity.certificate.clone()],
            identity.private_key.clone_key().into(),
        )?;
    tls.alpn_protocols = vec![NUMBERED.to_vec(), PROTOCOL.to_vec()];
    Ok(tls)
}

fn client(identity: &Identity, peer: &CertificateDer<'static>) -> Result<ClientConfig> {
    let mut tls = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_root_certificates(roots(peer)?)
        .with_client_auth_cert(
            vec![identity.certificate.clone()],
            identity.private_key.clone_key().into(),
        )?;
    tls.alpn_protocols = vec![NUMBERED.to_vec(), PROTOCOL.to_vec()];
    Ok(tls)
}

/// The host grants an enrolled receiver exactly the configured peripheral types.
pub fn host(
    addr: SocketAddr,
    identity: &Identity,
    peer: &CertificateDer<'static>,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    events: Receiver<Input>,
) -> Result<()> {
    ensure!((1..=3).contains(&mode.0), "Invalid device selection");
    let endpoint = quic::server_endpoint(addr, server(identity, peer)?)?;
    // Lets the guest find this host after its address changed. Without the
    // discovery port the guest still reaches the saved address, and the port is
    // retried while this listener waits.
    let port = endpoint.local_addr()?.port();
    let answering = quic::HOST_PORTS.contains(&port).then(|| {
        let (answering, open) = find::answer(find::Answer::Saved {
            guest: find::fingerprint(peer),
            host: find::fingerprint(&identity.certificate),
            port,
        });
        if let Err(e) = open {
            let _ = tx.send(Notice::Status(format!(
                "A saved guest cannot find this computer at a new address yet: {e:#}"
            )));
        }
        answering
    });
    let wire = quic::accept(endpoint, cancel);
    drop(answering);
    serve(wire?, peer, mode, tx, cancel, events)
}

#[cfg(test)]
pub(crate) fn server_config(
    identity: &Identity,
    peer: &CertificateDer<'static>,
) -> Result<ServerConfig> {
    server(identity, peer)
}
#[cfg(test)]
pub(crate) fn serve_on(
    endpoint: quinn::Endpoint,
    peer: &CertificateDer<'static>,
    mode: Mode,
    cancel: &Cancel,
    events: Receiver<Input>,
) -> Result<()> {
    let (tx, _notices) = mpsc::channel();
    serve(
        quic::accept(endpoint, cancel)?,
        peer,
        mode,
        &tx,
        cancel,
        events,
    )
}

fn serve(
    mut wire: quic::Wire,
    peer: &CertificateDer<'static>,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    events: Receiver<Input>,
) -> Result<()> {
    wire.check_leaf(peer)?;
    // The receiver may ask for fewer devices than the host allows, never more.
    let requested = Mode(read::<1>(&mut wire)?[0]);
    ensure!(
        (1..=3).contains(&requested.0) && requested.0 & !mode.0 == 0,
        "Saved device permissions differ"
    );
    send(&mut wire, &[requested.0])?;
    if wire.protocol().as_deref() == Some(NUMBERED) {
        let n = guest_numbers::number_for(peer.as_ref(), 0)?;
        send(&mut wire, &n.to_be_bytes())?;
        tx.send(Notice::GuestNumber(n))?;
    }
    tx.send(Notice::Live(requested))?;
    // A receiver ends the session on any event outside its approved devices.
    let (allowed, filtered) = mpsc::sync_channel(512);
    thread::spawn(move || {
        for e in events {
            if e.allowed(requested) && allowed.send(e).is_err() {
                break;
            }
        }
    });
    let (reader, writer) = wire.halves();
    stream_events(reader, writer, filtered, tx, cancel, true)
}

/// The receiver dials the enrolled host. A changed host fails authentication
/// before the supplied output receives any event.
pub fn connect(
    addr: SocketAddr,
    identity: &Identity,
    peer: &CertificateDer<'static>,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    ensure!((1..=3).contains(&mode.0), "Invalid device selection");
    let wire = quic::dial_tls_any(addr, client(identity, peer)?, cancel)?;
    receive(wire, peer, mode, tx, cancel, out)
}

/// An enrolled host and the addresses where it was last seen.
pub struct SavedHost<'a> {
    /// Tried in order before the LAN is asked: the address where the host last
    /// verified, then the address the administrator approved.
    pub addresses: Vec<SocketAddr>,
    pub identity: &'a Identity,
    pub peer: &'a CertificateDer<'static>,
    pub mode: Mode,
}

/// Like [connect], and when the host answers at none of its addresses, asks the LAN
/// which computer holds a listener for this guest and dials that one. Only the
/// pinned certificate is trusted; `moved` gets the address once it has verified,
/// when it is not the first one tried.
pub fn reconnect(
    host: &SavedHost,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
    moved: impl FnOnce(SocketAddr),
) -> Result<()> {
    reconnect_via(host, tx, cancel, out, moved, discovery_targets)
}

fn reconnect_via(
    host: &SavedHost,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
    moved: impl FnOnce(SocketAddr),
    targets: impl FnOnce() -> Result<BTreeSet<Ipv4Addr>>,
) -> Result<()> {
    ensure!((1..=3).contains(&host.mode.0), "Invalid device selection");
    let first = *host.addresses.first().context("No saved host address")?;
    let tls = client(host.identity, host.peer)?;
    let mut tried = Vec::new();
    let mut saved = None;
    for &addr in &host.addresses {
        if tried.contains(&addr) {
            continue;
        }
        tried.push(addr);
        match quic::dial_tls_any(addr, tls.clone(), cancel) {
            Ok(wire) => {
                saved = Some(Ok(wire));
                break;
            }
            Err(e) => {
                check(cancel)?;
                saved.get_or_insert(Err(e));
            }
        }
    }
    let wire = match saved {
        Some(Ok(wire)) => wire,
        Some(Err(e)) => {
            let found = targets().and_then(|t| find_host(host.identity, host.peer, tls, cancel, t));
            found.map_err(|lan| e.context(format!("{lan:#}")))?
        }
        None => unreachable!("at least one address is tried"),
    };
    wire.check_leaf(host.peer)?;
    if wire.dialled() != first {
        moved(wire.dialled());
    }
    receive(wire, host.peer, host.mode, tx, cancel, out)
}

fn find_host(
    identity: &Identity,
    peer: &CertificateDer<'static>,
    tls: ClientConfig,
    cancel: &Cancel,
    targets: BTreeSet<Ipv4Addr>,
) -> Result<quic::Wire> {
    let guest = find::fingerprint(&identity.certificate);
    let host = find::fingerprint(peer);
    let found = find::saved_hosts(&targets, &guest, &host, cancel, Duration::from_secs(3))?;
    ensure!(
        !found.is_empty(),
        "The paired host did not answer on the LAN"
    );
    first_ok(found, cancel, |addr| {
        quic::dial_tls_any(addr, tls.clone(), cancel)
    })
}

/// The first found computer that passes `dial`; a forged answer only costs a dial.
fn first_ok<T>(
    found: Vec<SocketAddr>,
    cancel: &Cancel,
    mut dial: impl FnMut(SocketAddr) -> Result<T>,
) -> Result<T> {
    let mut last = None;
    for addr in found {
        match dial(addr) {
            Ok(v) => return Ok(v),
            Err(e) => last = Some(e),
        }
        check(cancel)?;
    }
    Err(last.unwrap_or_else(|| anyhow!("Host unreachable")))
}

fn receive(
    mut wire: quic::Wire,
    peer: &CertificateDer<'static>,
    mode: Mode,
    tx: &Sender<Notice>,
    cancel: &Cancel,
    out: &mut impl Output,
) -> Result<()> {
    wire.check_leaf(peer)?;
    send(&mut wire, &[mode.0])?;
    ensure!(
        read::<1>(&mut wire)? == [mode.0],
        "Saved device permissions differ"
    );
    if wire.protocol().as_deref() == Some(NUMBERED) {
        let n = u32::from_be_bytes(read::<4>(&mut wire)?);
        ensure!(n != 0, "Invalid guest number");
        out.guest_number(n);
        tx.send(Notice::GuestNumber(n))?;
    }
    tx.send(Notice::Live(mode))?;
    receive_stream(&mut wire, mode, cancel, out)
}

const LAST_ADDRESS: &str = "host-address";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where the pinned host last verified, kept in the guest's enrollment directory.
/// It belongs to one approval (the approved address and devices): another host or
/// any new approval voids it.
pub fn last_address(
    dir: &std::path::Path,
    peer: &CertificateDer,
    approval: &str,
) -> Option<SocketAddr> {
    let text = std::fs::read_to_string(dir.join(LAST_ADDRESS)).ok()?;
    let fields: Vec<_> = text.split_whitespace().collect();
    let [pin, approved, addr] = fields[..] else {
        return None;
    };
    let addr: SocketAddrV4 = addr.parse().ok()?;
    (pin == hex(&find::fingerprint(peer))
        && approved == hex(&hash(&[approval.as_bytes()]))
        && private(*addr.ip())
        && quic::HOST_PORTS.contains(&addr.port()))
    .then_some(addr.into())
}

/// Saves the address where the pinned host verified, for the next start.
pub fn keep_address(
    dir: &std::path::Path,
    peer: &CertificateDer,
    approval: &str,
    addr: SocketAddr,
) -> Result<()> {
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    write!(
        tmp,
        "{} {} {addr}",
        hex(&find::fingerprint(peer)),
        hex(&hash(&[approval.as_bytes()]))
    )?;
    tmp.persist(dir.join(LAST_ADDRESS))?;
    Ok(())
}

/// Removes the saved address once sign-in access is revoked.
pub fn forget_address(dir: &std::path::Path) -> Result<()> {
    match std::fs::remove_file(dir.join(LAST_ADDRESS)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn identity() -> Identity {
        let g = rcgen::generate_simple_self_signed(vec!["keyboard.local".into()]).unwrap();
        Identity {
            certificate: g.cert.der().clone(),
            private_key: g.key_pair.serialize_der().into(),
        }
    }

    #[derive(Default)]
    struct Sink(Vec<Input>);
    impl Output for Sink {
        fn apply(&mut self, event: Input) -> Result<()> {
            self.0.push(event);
            Ok(())
        }
    }

    fn session(
        host: &Identity,
        receiver: &Identity,
        expected_host: &Identity,
        expected_receiver: &Identity,
        host_mode: Mode,
        receiver_mode: Mode,
    ) -> Result<(bool, Sink)> {
        let endpoint = quic::server_endpoint(
            (Ipv4Addr::LOCALHOST, 0).into(),
            server(host, &expected_receiver.certificate)?,
        )?;
        let addr = endpoint.local_addr()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, _notices) = mpsc::channel();
        let (queue, events) = mpsc::sync_channel(4);
        queue.send(Input::Activate)?;
        queue.send(Input::Key(0x39, true))?;
        queue.send(Input::Move(4, -2))?;
        queue.send(Input::Release)?;
        drop(queue);
        let mut sink = Sink::default();
        let success = thread::scope(|scope| {
            let server = scope.spawn(|| {
                serve(
                    quic::accept(endpoint, &cancel)?,
                    &expected_receiver.certificate,
                    host_mode,
                    &tx,
                    &cancel,
                    events,
                )
            });
            let _ = connect(
                addr,
                receiver,
                &expected_host.certificate,
                receiver_mode,
                &tx,
                &cancel,
                &mut sink,
            );
            cancel.store(true, Ordering::Release);
            server.join().unwrap().is_ok()
        });
        Ok((success, sink))
    }

    #[test]
    fn reconnect_after_endpoint_restart() -> Result<()> {
        let mac = identity();
        let laptop = identity();
        for _ in 0..2 {
            let (accepted, sink) = session(&mac, &laptop, &mac, &laptop, Mode(3), Mode(3))?;
            assert!(accepted);
            assert!(sink.0.contains(&Input::Key(0x39, true)));
            assert!(sink.0.contains(&Input::Key(0x39, false)));
            assert!(sink.0.contains(&Input::Move(4, -2)));
        }
        Ok(())
    }

    fn port(n: u16) -> u16 {
        quic::HOST_PORTS.start() + n
    }

    fn no_lan() -> Result<BTreeSet<Ipv4Addr>> {
        bail!("No LAN in this test")
    }

    #[test]
    fn receiver_finds_host_that_moved_to_another_port() -> Result<()> {
        let (mac, laptop, stranger) = (identity(), identity(), identity());
        // A different host now holds the saved port; only the pinned one may win.
        let _impostor = quic::server_endpoint(
            (Ipv4Addr::LOCALHOST, port(0)).into(),
            server(&stranger, &laptop.certificate)?,
        )?;
        let endpoint = quic::server_endpoint(
            (Ipv4Addr::LOCALHOST, port(2)).into(),
            server(&mac, &laptop.certificate)?,
        )?;
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, _notices) = mpsc::channel();
        let (queue, events) = mpsc::sync_channel(4);
        queue.send(Input::Key(0x39, true))?;
        drop(queue);
        let mut sink = Sink::default();
        let mut moved = None;
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                serve(
                    quic::accept(endpoint, &cancel)?,
                    &laptop.certificate,
                    Mode(3),
                    &tx,
                    &cancel,
                    events,
                )
            });
            let saved = SavedHost {
                addresses: vec![(Ipv4Addr::LOCALHOST, port(0)).into()],
                identity: &laptop,
                peer: &mac.certificate,
                mode: Mode(1),
            };
            let _ = reconnect_via(&saved, &tx, &cancel, &mut sink, |a| moved = Some(a), no_lan);
            cancel.store(true, Ordering::Release);
            let _ = server.join();
        });
        assert!(sink.0.contains(&Input::Key(0x39, true)));
        // The new port is kept for the next start.
        assert_eq!(moved, Some((Ipv4Addr::LOCALHOST, port(2)).into()));
        Ok(())
    }

    #[test]
    fn dialing_every_port_stops_on_cancel_and_reports_the_saved_port() -> Result<()> {
        let (mac, laptop) = (identity(), identity());
        let saved = (Ipv4Addr::LOCALHOST, port(1)).into();
        let cancelled = Arc::new(AtomicBool::new(true));
        let started = std::time::Instant::now();
        let e = quic::dial_tls_any(saved, client(&laptop, &mac.certificate)?, &cancelled)
            .err()
            .context("dial succeeded without a host")?;
        assert!(format!("{e:#}").contains("Cancelled"));
        assert!(started.elapsed() < Duration::from_secs(2));
        let open = Arc::new(AtomicBool::new(false));
        let e = quic::dial_tls_any(saved, client(&laptop, &mac.certificate)?, &open)
            .err()
            .context("dial succeeded without a host")?;
        assert!(format!("{e:#}").contains("unreachable"), "{e:#}");
        Ok(())
    }

    /// Runs the pinned host on `port(3)` for one session while the guest reconnects.
    fn moved_host_session(
        mac: &Identity,
        laptop: &Identity,
        addresses: Vec<SocketAddr>,
        lan: impl FnOnce() -> Result<BTreeSet<Ipv4Addr>> + Send,
    ) -> Result<(Sink, Option<SocketAddr>, Duration)> {
        // A dropped endpoint may hold its port for a moment.
        let free = Instant::now() + Duration::from_secs(5);
        while std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, port(3))).is_err() {
            ensure!(Instant::now() < free, "Test port stays busy");
            thread::sleep(Duration::from_millis(50));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, _notices) = mpsc::channel();
        let (queue, events) = mpsc::sync_channel(4);
        queue.send(Input::Key(0x39, true))?;
        drop(queue);
        let mut sink = Sink::default();
        let mut moved = None;
        let took = thread::scope(|scope| {
            let server = scope.spawn(|| {
                host(
                    (Ipv4Addr::LOCALHOST, port(3)).into(),
                    mac,
                    &laptop.certificate,
                    Mode(3),
                    &tx,
                    &cancel,
                    events,
                )
            });
            let saved = SavedHost {
                addresses,
                identity: laptop,
                peer: &mac.certificate,
                mode: Mode(3),
            };
            let started = Instant::now();
            let _ = reconnect_via(&saved, &tx, &cancel, &mut sink, |a| moved = Some(a), lan);
            let took = started.elapsed();
            cancel.store(true, Ordering::Release);
            let _ = server.join();
            took
        });
        Ok((sink, moved, took))
    }

    #[test]
    fn receiver_finds_a_host_whose_address_changed_and_trusts_only_the_pin() -> Result<()> {
        let (mac, laptop, stranger) = (identity(), identity(), identity());
        // Nothing listens at the saved address any more.
        let saved: SocketAddr = (Ipv4Addr::new(127, 0, 0, 2), port(0)).into();
        let lan = || Ok(BTreeSet::from([Ipv4Addr::LOCALHOST]));
        let now: SocketAddr = (Ipv4Addr::LOCALHOST, port(3)).into();

        // A computer answers for this pair without holding the pinned certificate.
        let impostor = quic::server_endpoint(now, server(&stranger, &laptop.certificate)?)?;
        let (forged, open) = find::answer(find::Answer::Saved {
            guest: find::fingerprint(&laptop.certificate),
            host: find::fingerprint(&mac.certificate),
            port: port(3),
        });
        open?;
        let (cancel, (tx, _notices)) = (Arc::new(AtomicBool::new(false)), mpsc::channel());
        let mut sink = Sink::default();
        let mut moved = None;
        let target = SavedHost {
            addresses: vec![saved],
            identity: &laptop,
            peer: &mac.certificate,
            mode: Mode(3),
        };
        // The impostor completes its side of the handshake with its own certificate.
        let stop = Arc::new(AtomicBool::new(false));
        let refused = thread::scope(|scope| {
            scope.spawn(|| quic::accept(impostor, &stop));
            let refused = reconnect_via(&target, &tx, &cancel, &mut sink, |a| moved = Some(a), lan);
            stop.store(true, Ordering::Release);
            refused
        })
        .err()
        .context("an impostor was accepted")?;
        // The forged answer was heard and dialled, and the pinned root refused it.
        let refused = format!("{refused:#}");
        assert!(!refused.contains("did not answer"), "{refused}");
        assert!(refused.contains("certificate"), "{refused}");
        assert!(moved.is_none() && sink.0.is_empty());
        drop(forged);

        // The paired host now listens at another address and answers for itself.
        let (sink, moved, _) = moved_host_session(&mac, &laptop, vec![saved], lan)?;
        assert!(sink.0.contains(&Input::Key(0x39, true)));
        assert_eq!(moved, Some(now));

        // Without discovery, the approved address is still tried after the saved one.
        let (sink, moved, _) = moved_host_session(&mac, &laptop, vec![saved, now], no_lan)?;
        assert!(sink.0.contains(&Input::Key(0x39, true)));
        assert_eq!(moved, Some(now));

        // The first address that answers wins: a dead second one is never waited for
        // (one dial there takes four seconds), and nothing is reported as moved.
        let (sink, moved, took) = moved_host_session(&mac, &laptop, vec![now, saved], no_lan)?;
        assert!(sink.0.contains(&Input::Key(0x39, true)));
        assert_eq!(moved, None);
        assert!(took < Duration::from_secs(3), "{took:?}");
        Ok(())
    }

    #[test]
    fn a_listener_outside_the_host_ports_does_not_answer() -> Result<()> {
        let (mac, laptop) = (identity(), identity());
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, _notices) = mpsc::channel();
        let (_queue, events) = mpsc::sync_channel(1);
        let (guest, pinned) = (
            find::fingerprint(&laptop.certificate),
            find::fingerprint(&mac.certificate),
        );
        let lan = BTreeSet::from([Ipv4Addr::LOCALHOST]);
        let found = thread::scope(|scope| {
            scope.spawn(|| {
                host(
                    (Ipv4Addr::LOCALHOST, port(3) + 10).into(),
                    &mac,
                    &laptop.certificate,
                    Mode(3),
                    &tx,
                    &cancel,
                    events,
                )
            });
            let found = find::saved_hosts(&lan, &guest, &pinned, &cancel, Duration::from_secs(1));
            cancel.store(true, Ordering::Release);
            found
        })?;
        assert!(found.is_empty());
        Ok(())
    }

    #[test]
    fn the_last_verified_address_is_kept_for_its_host_and_approval_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mac, other) = (identity(), identity());
        let approval = "192.168.1.52:48473 3";
        assert_eq!(last_address(dir.path(), &mac.certificate, approval), None);
        let moved: SocketAddr = (Ipv4Addr::new(192, 168, 1, 55), port(1)).into();
        keep_address(dir.path(), &mac.certificate, approval, moved)?;
        assert_eq!(
            last_address(dir.path(), &mac.certificate, approval),
            Some(moved)
        );
        assert_eq!(last_address(dir.path(), &other.certificate, approval), None);
        // Any new approval starts again from its own address, also one that only
        // changes the devices.
        for again in ["192.168.1.60:48473 3", "192.168.1.52:48473 1"] {
            assert_eq!(last_address(dir.path(), &mac.certificate, again), None);
        }
        // Only a LAN address on a host port is used.
        for bad in ["8.8.8.8:48473", "192.168.1.55:80"] {
            keep_address(dir.path(), &mac.certificate, approval, bad.parse()?)?;
            assert_eq!(
                last_address(dir.path(), &mac.certificate, approval),
                None,
                "{bad}"
            );
        }
        forget_address(dir.path())?;
        forget_address(dir.path())?;
        assert!(!dir.path().join(LAST_ADDRESS).exists());
        Ok(())
    }

    #[test]
    fn a_found_computer_that_fails_the_pin_does_not_stop_the_search() -> Result<()> {
        let cancel = Arc::new(AtomicBool::new(false));
        let forged: SocketAddr = "192.168.1.9:48472".parse()?;
        let real: SocketAddr = "192.168.1.55:48472".parse()?;
        let mut dialled = Vec::new();
        let got = first_ok(vec![forged, real], &cancel, |a| {
            dialled.push(a);
            ensure!(a == real, "Peer identity changed");
            Ok(a)
        })?;
        assert_eq!((got, dialled), (real, vec![forged, real]));
        let none = first_ok(vec![forged], &cancel, |_| -> Result<()> {
            bail!("Peer identity changed")
        });
        assert!(format!("{:#}", none.err().context("accepted")?).contains("identity"));
        Ok(())
    }

    #[test]
    fn receiver_approved_for_fewer_devices_gets_only_those() -> Result<()> {
        let mac = identity();
        let laptop = identity();
        let (accepted, sink) = session(&mac, &laptop, &mac, &laptop, Mode(3), Mode(1))?;
        assert!(accepted);
        assert!(sink.0.contains(&Input::Key(0x39, true)));
        assert!(sink.0.contains(&Input::Key(0x39, false)));
        assert!(!sink.0.iter().any(|e| matches!(e, Input::Move(..))));
        Ok(())
    }

    #[test]
    fn changed_identity_or_permissions_cannot_deliver_input() -> Result<()> {
        let mac = identity();
        let laptop = identity();
        let stranger = identity();
        for (host, receiver, host_mode, mode) in [
            (&stranger, &laptop, Mode(3), Mode(3)),
            (&mac, &stranger, Mode(3), Mode(3)),
            // A receiver asking for more devices than the host allows.
            (&mac, &laptop, Mode(1), Mode(3)),
            (&mac, &laptop, Mode(1), Mode(2)),
            // No devices, or bits outside keyboard and mouse.
            (&mac, &laptop, Mode(3), Mode(0)),
            (&mac, &laptop, Mode(3), Mode(4)),
        ] {
            let (accepted, sink) = session(host, receiver, &mac, &laptop, host_mode, mode)?;
            assert!(!accepted);
            assert!(sink.0.is_empty());
        }
        Ok(())
    }
}
