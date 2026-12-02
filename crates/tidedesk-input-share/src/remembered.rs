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
    serve(
        quic::accept(endpoint, cancel)?,
        peer,
        mode,
        tx,
        cancel,
        events,
    )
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
    let mut wire = quic::dial_tls_any(addr, client(identity, peer)?, cancel)?;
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
            let saved = (Ipv4Addr::LOCALHOST, port(0)).into();
            let _ = connect(
                saved,
                &laptop,
                &mac.certificate,
                Mode(1),
                &tx,
                &cancel,
                &mut sink,
            );
            cancel.store(true, Ordering::Release);
            let _ = server.join();
        });
        assert!(sink.0.contains(&Input::Key(0x39, true)));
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
