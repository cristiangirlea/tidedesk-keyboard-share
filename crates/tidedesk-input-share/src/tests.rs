use super::*;
use std::sync::Mutex;

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Input>>>);
impl Output for Recorder {
    fn route_changed(&mut self, active: bool) {
        self.0.lock().unwrap().push(if active {
            Input::Activate
        } else {
            Input::Release
        });
    }
    fn apply(&mut self, e: Input) -> Result<()> {
        self.0.lock().unwrap().push(e);
        Ok(())
    }
}
fn session_with_events(mode: Mode, approve_both: bool, extra: &[Input]) -> Result<Vec<Input>> {
    let (listener, cert) = quic::listener((Ipv4Addr::LOCALHOST, 0).into())?;
    let p = Peer {
        name: "Test".into(),
        addr: listener.local_addr()?,
        cert,
    };
    let (tx, ui) = mpsc::channel();
    let (tx2, ui2) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel2 = cancel.clone();
    let records = Recorder::default();
    let mut output = records.clone();
    let (q, commands) = mpsc::sync_channel(16);
    let sx = thread::spawn(move || {
        send_inputs(quic::accept(listener, &cancel2)?, &tx2, &cancel2, commands)
    });
    let rx = thread::spawn(move || connect(&p, mode, &tx, &cancel, &mut output));
    ensure!(
        matches!(ui2.recv_timeout(IO)?, Notice::Remote(_)),
        "Missing host peer"
    );
    let Notice::Compare(left, lmode, l) = ui.recv_timeout(IO)? else {
        bail!("Missing receiver comparison")
    };
    let Notice::Compare(right, rmode, r) = ui2.recv_timeout(IO)? else {
        bail!("Missing sender comparison")
    };
    ensure!(
        left == right && lmode == mode && rmode == mode,
        "Code or permissions differed"
    );
    l.send(true)?;
    ensure!(
        ui.recv_timeout(Duration::from_millis(50)).is_err(),
        "Activated after one confirmation"
    );
    ensure!(records.0.lock().unwrap().is_empty(), "Input before consent");
    r.send(approve_both)?;
    if approve_both {
        {
            let Notice::LoginGuest(host_cert, _, granted) = ui.recv_timeout(IO)? else {
                bail!("Guest did not receive the authenticated host identity")
            };
            let Notice::LoginHost(dir, _, allowed) = ui2.recv_timeout(IO)? else {
                bail!("Host did not bind the guest identity")
            };
            ensure!(
                mode == granted && allowed == mode,
                "Saved permissions differ"
            );
            ensure!(enrollment::identity(&dir)?.certificate.as_ref() == host_cert);
            ensure!(enrollment::peer(&dir)?.as_ref() == saved_host::offered_certificate()?);
        }
        let Notice::GuestNumber(n) = ui.recv_timeout(IO)? else {
            bail!("Missing receiver number")
        };
        ensure!(
            matches!(ui2.recv_timeout(IO)?,Notice::GuestNumber(m) if m==n),
            "Guest numbers differ"
        );
        ensure!(
            matches!(ui.recv_timeout(IO)?, Notice::Live(_)),
            "Receiver did not activate"
        );
        ensure!(
            matches!(ui2.recv_timeout(IO)?, Notice::Live(_)),
            "Sender did not activate"
        );
        for event in extra {
            q.send(*event)?;
        }
        if mode.mouse() {
            q.send(Input::Move(600, 400))?;
            q.send(Input::Button(0, true))?;
            q.send(Input::Wheel(120))?;
        }
        if mode.keys() {
            q.send(Input::Key(42, true))?;
        }
    }
    drop(q);
    let s = sx.join().unwrap();
    let _ = rx.join().unwrap();
    ensure!(s.is_ok() == approve_both, "Unexpected sender result: {s:?}");
    let events = records.0.lock().unwrap().clone();
    Ok(events)
}
fn session(mode: Mode, approve_both: bool) -> Result<Vec<Input>> {
    session_with_events(mode, approve_both, &[])
}

/// Pairing hands the guest what it needs to dial the host again, and the host the
/// pinned guest its listener accepts; the saved session then carries input.
#[test]
fn paired_guest_dials_its_host_again_from_the_saved_record() -> Result<()> {
    let (listener, cert) = quic::listener((Ipv4Addr::LOCALHOST, 0).into())?;
    let p = Peer {
        name: "Desk".into(),
        addr: listener.local_addr()?,
        cert,
    };
    let (tx, ui) = mpsc::channel();
    let (tx2, ui2) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (c1, c2) = (cancel.clone(), cancel.clone());
    let (_q, commands) = mpsc::sync_channel::<Input>(1);
    let sx = thread::spawn(move || send_inputs(quic::accept(listener, &c2)?, &tx2, &c2, commands));
    let rx = thread::spawn(move || connect(&p, Mode(3), &tx, &c1, &mut Recorder::default()));
    let (mut saved, mut pinned) = (None, None);
    while saved.is_none() || pinned.is_none() {
        match ui.recv_timeout(IO).or_else(|_| ui2.recv_timeout(IO))? {
            Notice::Compare(_, _, ok) => ok.send(true)?,
            Notice::LoginGuest(cert, addr, mode) => {
                saved = Some(saved_host::SavedHost::new(cert, addr, mode, "Desk")?)
            }
            Notice::LoginHost(dir, _, mode) => pinned = Some((dir, mode)),
            _ => {}
        }
        while let Ok(n) = ui2.try_recv() {
            match n {
                Notice::Compare(_, _, ok) => ok.send(true)?,
                Notice::LoginHost(dir, _, mode) => pinned = Some((dir, mode)),
                _ => {}
            }
        }
    }
    cancel.store(true, Ordering::Release);
    let _ = (sx.join(), rx.join());
    let (saved, (dir, mode)) = (saved.unwrap(), pinned.unwrap());
    ensure!(saved.mode == mode, "Saved permissions differ");
    let folder = tempfile::tempdir()?;
    let store = saved_host::GuestStore::at(folder.path())?;
    store.save(&saved)?;
    let saved = store.load()?.context("Saved host missing")?;

    // The host listens where the guest saved it.
    let listen = saved.addr;
    let cancel = Arc::new(AtomicBool::new(false));
    let (q, events) = mpsc::sync_channel(4);
    q.send(Input::Key(30, true))?;
    drop(q);
    let (tx, _ui) = mpsc::channel();
    let records = Recorder::default();
    let mut out = records.clone();
    let host_cancel = cancel.clone();
    let host = thread::spawn(move || -> Result<()> {
        let (identity, peer) = (enrollment::identity(&dir)?, enrollment::peer(&dir)?);
        // The pairing endpoint may still hold the port for a moment.
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match quic::server_endpoint(listen, remembered::server_config(&identity, &peer)?) {
                Ok(endpoint) => {
                    return remembered::serve_on(endpoint, &peer, mode, &host_cancel, events);
                }
                Err(e) if Instant::now() > until => return Err(e),
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    });
    // Dial until the host listens.
    let until = Instant::now() + Duration::from_secs(10);
    let connected = loop {
        let r = remembered::connect(
            saved.addr,
            &saved_host::offered_identity()?,
            &CertificateDer::from(saved.cert.clone()),
            saved.mode,
            &tx,
            &cancel,
            &mut out,
        );
        if records.0.lock().unwrap().contains(&Input::Key(30, true)) || Instant::now() > until {
            break r;
        }
        thread::sleep(Duration::from_millis(100));
    };
    cancel.store(true, Ordering::Release);
    let _ = host.join();
    ensure!(
        records.0.lock().unwrap().contains(&Input::Key(30, true)),
        "Saved session carried no input: {connected:?}"
    );
    Ok(())
}

/// A login-screen service's certificate offered by the app is the one the host pins.
#[test]
fn connect_as_makes_the_host_pin_the_offered_certificate() -> Result<()> {
    let service_dir = tempfile::tempdir()?;
    let service_id = enrollment::identity(service_dir.path())?;
    let service = service_id.certificate.to_vec();
    assert!(
        connect_as(
            &Peer {
                name: "x".into(),
                addr: "127.0.0.1:9".parse()?,
                cert: vec![]
            },
            &[1, 2, 3],
            Mode(3),
            &mpsc::channel().0,
            &Arc::new(AtomicBool::new(true)),
            &mut Recorder::default()
        )
        .is_err(),
        "an invalid certificate is refused"
    );
    let (listener, cert) = quic::listener((Ipv4Addr::LOCALHOST, 0).into())?;
    let p = Peer {
        name: "Desk".into(),
        addr: listener.local_addr()?,
        cert,
    };
    let (tx, ui) = mpsc::channel();
    let (tx2, ui2) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (c1, c2) = (cancel.clone(), cancel.clone());
    let (_q, commands) = mpsc::sync_channel::<Input>(1);
    let sx = thread::spawn(move || send_inputs(quic::accept(listener, &c2)?, &tx2, &c2, commands));
    let offered = service.clone();
    let rx = thread::spawn(move || {
        connect_as(&p, &offered, Mode(1), &tx, &c1, &mut Recorder::default())
    });
    let (mut guest, mut host) = (None, None);
    let until = Instant::now() + Duration::from_secs(10);
    while !(guest.is_some() && host.is_some()) && Instant::now() < until {
        for n in ui.try_iter().chain(ui2.try_iter()) {
            match n {
                Notice::Compare(_, _, ok) => ok.send(true)?,
                Notice::LoginGuest(cert, addr, mode) => guest = Some((cert, addr, mode)),
                Notice::LoginHost(dir, _, _) => host = Some(dir),
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    cancel.store(true, Ordering::Release);
    let _ = (sx.join(), rx.join());
    let (host_cert, addr, mode) = guest.context("Guest got no host certificate")?;
    let dir = host.context("Host pinned nothing")?;
    ensure!(enrollment::peer(&dir)?.as_ref() == service.as_slice());
    // The service's own key then reaches the host the app paired with.
    ensure!(
        saved_session(&dir, &service_id, host_cert, addr, mode)?,
        "Service session carried no input"
    );
    Ok(())
}

/// Runs the host's saved listener for `dir` and dials it as `guest`; true when input arrived.
fn saved_session(
    dir: &std::path::Path,
    guest: &remembered::Identity,
    host_cert: Vec<u8>,
    addr: SocketAddr,
    mode: Mode,
) -> Result<bool> {
    let cancel = Arc::new(AtomicBool::new(false));
    let (q, events) = mpsc::sync_channel(4);
    q.send(Input::Key(30, true))?;
    drop(q);
    let (tx, _ui) = mpsc::channel();
    let records = Recorder::default();
    let mut out = records.clone();
    let host_cancel = cancel.clone();
    let dir = dir.to_owned();
    let host = thread::spawn(move || -> Result<()> {
        let (identity, peer) = (enrollment::identity(&dir)?, enrollment::peer(&dir)?);
        // The pairing endpoint may still hold the port for a moment.
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match quic::server_endpoint(addr, remembered::server_config(&identity, &peer)?) {
                Ok(endpoint) => {
                    return remembered::serve_on(endpoint, &peer, mode, &host_cancel, events);
                }
                Err(e) if Instant::now() > until => return Err(e),
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    });
    let until = Instant::now() + Duration::from_secs(10);
    let pinned = CertificateDer::from(host_cert);
    while !records.0.lock().unwrap().contains(&Input::Key(30, true)) && Instant::now() < until {
        let _ = remembered::connect(addr, guest, &pinned, mode, &tx, &cancel, &mut out);
        thread::sleep(Duration::from_millis(100));
    }
    cancel.store(true, Ordering::Release);
    let _ = host.join();
    let got = records.0.lock().unwrap().contains(&Input::Key(30, true));
    Ok(got)
}

#[test]
fn second_report_reaches_receiver_before_first_ack() -> Result<()> {
    use std::net::{TcpListener, TcpStream};

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let writer = TcpStream::connect(listener.local_addr()?)?;
    let reader = writer.try_clone()?;
    reader.set_read_timeout(Some(IO))?;
    let (mut peer, _) = listener.accept()?;
    peer.set_read_timeout(Some(IO))?;
    let (input, events) = mpsc::sync_channel(2);
    let (tx, _notices) = mpsc::channel();
    let worker = thread::spawn(move || {
        stream_events(
            reader,
            writer,
            events,
            &tx,
            &Arc::new(AtomicBool::new(false)),
            true,
        )
    });
    let first = Input::Move(3, -2);
    let second = Input::Move(-7, 9);
    input.send(first)?;
    assert_eq!(read::<5>(&mut peer)?, first.encode());
    input.send(second)?;
    assert_eq!(read::<5>(&mut peer)?, second.encode());
    drop(input);
    send(&mut peer, &[1, 1])?;
    worker.join().unwrap()
}

#[test]
fn receive_batches_only_adjacent_complete_moves() {
    struct Fragments {
        reads: std::collections::VecDeque<Vec<u8>>,
        acks: Vec<u8>,
    }
    impl Read for Fragments {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let Some(bytes) = self.reads.pop_front() else {
                return Ok(0);
            };
            buf[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        }
    }
    impl Write for Fragments {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.acks.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    #[derive(Default)]
    struct Groups(Vec<Vec<Input>>);
    impl Output for Groups {
        fn apply(&mut self, event: Input) -> Result<()> {
            self.0.push(vec![event]);
            Ok(())
        }
        fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
            self.0
                .push(moves.iter().map(|&(x, y)| Input::Move(x, y)).collect());
            Ok(())
        }
    }
    let events = [
        Input::Move(1, 2),
        Input::Move(-3, 4),
        Input::Button(0, true),
        Input::Move(9, -1),
        Input::Button(0, false),
    ];
    let wire: Vec<_> = events.iter().flat_map(|e| e.encode()).collect();
    let mut stream = Fragments {
        reads: [
            wire[..2].to_vec(),
            wire[2..13].to_vec(),
            wire[13..].to_vec(),
        ]
        .into(),
        acks: vec![],
    };
    let mut groups = Groups::default();
    let cancel = Arc::new(AtomicBool::new(false));
    assert!(receive_stream(&mut stream, Mode(2), &cancel, &mut groups).is_err());
    assert_eq!(
        groups.0,
        [
            events[..2].to_vec(),
            vec![events[2]],
            vec![events[3]],
            vec![events[4]]
        ]
    );
    assert_eq!(stream.acks, [1; 5]);
}

#[test]
fn burst_preserves_every_move_and_button_boundary() -> Result<()> {
    let mut burst = vec![Input::Button(0, true)];
    burst.extend((0..250).map(|i| Input::Move(i, -i)));
    burst.push(Input::Button(0, false));
    let events = session_with_events(Mode(2), true, &burst)?;
    assert_eq!(&events[..burst.len()], burst.as_slice());
    Ok(())
}

#[test]
fn both_confirm_and_held_inputs_are_released() -> Result<()> {
    assert_eq!(
        session(Mode(3), true)?,
        vec![
            Input::Move(600, 400),
            Input::Button(0, true),
            Input::Wheel(120),
            Input::Key(42, true),
            Input::Key(42, false),
            Input::Button(0, false)
        ]
    );
    Ok(())
}
#[test]
fn route_changes_arrive_without_typing_and_release_held_keys() -> Result<()> {
    let input = [
        Input::Activate,
        Input::Key(30, true),
        Input::Release,
        Input::Activate,
    ];
    let received = session_with_events(Mode(1), true, &input)?;
    assert_eq!(
        &received[..5],
        &[
            Input::Activate,
            Input::Key(30, true),
            Input::Key(30, false),
            Input::Release,
            Input::Activate
        ]
    );
    Ok(())
}
#[test]
fn either_side_can_refuse() -> Result<()> {
    assert!(session(Mode(1), false)?.is_empty());
    Ok(())
}
#[test]
fn right_shift_is_never_extended() {
    assert_eq!(key_code(0x36, true), 0x36);
    assert_eq!(key_code(0x36, false), 0x36);
    assert_eq!(key_code(0x1d, true), 0x11d);
    assert_eq!(key_code(0x2a, false), 0x2a);
    // A host that still sends the extended bit reaches every guest as right Shift.
    let wire = Input::Key(0x136, true).encode();
    assert_eq!(
        Input::decode(wire, Mode(1)).unwrap(),
        Input::Key(0x36, true)
    );
    assert_eq!(
        Input::decode(Input::Key(0x11d, false).encode(), Mode(1)).unwrap(),
        Input::Key(0x11d, false)
    );
}
#[test]
fn capabilities_enforced() {
    assert!(Input::decode(Input::Key(32, true).encode(), Mode(2)).is_err());
    assert!(Input::decode(Input::Button(0, true).encode(), Mode(1)).is_err());
}
#[test]
fn mouse_only_works() -> Result<()> {
    assert_eq!(session(Mode(2), true)?.len(), 4);
    Ok(())
}
#[test]
fn keyboard_only_works() -> Result<()> {
    assert_eq!(session(Mode(1), true)?.len(), 2);
    Ok(())
}
#[test]
fn offers_are_bounded() {
    let from = "192.168.1.10:49000".parse().unwrap();
    let data = advert(12, b"cert", "Test PC");
    let p = peer(&data, from).unwrap();
    assert_eq!(p.name, "Test PC");
    assert_eq!(p.addr.port(), 12);
    assert!(peer(&data, "8.8.8.8:49000".parse().unwrap()).is_none());
    assert!(peer(&data[..6], from).is_none());
}
#[test]
fn loopback_rtt() -> Result<()> {
    let (ep, cert) = quic::listener((Ipv4Addr::LOCALHOST, 0).into())?;
    let p = Peer {
        name: String::new(),
        addr: ep.local_addr()?,
        cert,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let t = thread::spawn(move || -> Result<()> {
        let mut s = quic::accept(ep, &c)?;
        for _ in 0..2100 {
            read::<5>(&mut s)?;
            send(&mut s, &[1])?;
        }
        let _ = read::<1>(&mut s);
        Ok(())
    });
    let mut s = quic::dial(&p, &cancel, false)?;
    let mut times = Vec::new();
    for i in 0..2100 {
        let start = Instant::now();
        send(&mut s, &Input::Idle.encode())?;
        read::<1>(&mut s)?;
        if i >= 100 {
            times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(|a, b| a.total_cmp(b));
    println!(
        "2000 loopback QUIC RTTs, median {:.3} ms, p95 {:.3} ms, p99 {:.3} ms",
        times[999], times[1899], times[1979]
    );
    drop(s);
    t.join().unwrap()
}

#[cfg(windows)]
#[test]
fn usbip_configuration_and_device_lists() {
    use login_pair::{multi_sz, sets_configuration};
    assert!(sets_configuration(0, 9, 1));
    assert!(
        !sets_configuration(0, 9, 0),
        "unconfigure is not enumeration"
    );
    assert!(!sets_configuration(0x80, 6, 0x100), "GET_DESCRIPTOR");
    assert!(!sets_configuration(0x21, 9, 0x200), "HID SET_REPORT");
    let list: Vec<u16> = "ROOT\\USB\\0002\0ROOT\\USB\\0003\0\0"
        .encode_utf16()
        .collect();
    assert_eq!(multi_sz(&list), [r"ROOT\USB\0002", r"ROOT\USB\0003"]);
    assert!(multi_sz(&[0, 0]).is_empty());
}

#[cfg(windows)]
#[test]
fn usbip_reports_and_controller_resets() {
    use login_pair::{RESET_INTERVAL, queue_report, reset_due};
    use std::{sync::mpsc, time::Duration};
    let (tx, rx) = mpsc::sync_channel::<u8>(1);
    tx.try_send(0).unwrap();
    assert!(
        queue_report(tx.try_send(1), false).is_ok(),
        "full before configuration"
    );
    assert!(
        queue_report(tx.try_send(1), true).is_err(),
        "full once configured"
    );
    drop(rx);
    assert!(queue_report(tx.try_send(1), false).is_err(), "server gone");
    let (tx, _rx) = mpsc::sync_channel::<u8>(1);
    assert!(queue_report(tx.try_send(1), true).is_ok());
    assert!(reset_due(None));
    assert!(!reset_due(Some(Duration::from_secs(30))));
    assert!(!reset_due(Some(RESET_INTERVAL - Duration::from_secs(1))));
    assert!(reset_due(Some(RESET_INTERVAL)));
}

#[cfg(windows)]
#[test]
fn usbip_reports_before_configuration_keep_only_the_current_state() {
    let mut held = login_pair::HeldReports::default();
    held.hold(&[1, 0, 0, 4, 0, 0, 0, 0, 0]);
    held.hold(&[2, 1, 5, 0, 7, 0, 1, 0]);
    held.hold(&[1, 0, 0, 0, 0, 0, 0, 0, 0]);
    held.hold(&[]);
    assert_eq!(
        held.take(),
        [
            vec![1, 0, 0, 0, 0, 0, 0, 0, 0],
            vec![2, 1, 0, 0, 0, 0, 0, 0]
        ],
        "keys released, mouse button kept without movement"
    );
    assert!(held.take().is_empty());
}

#[cfg(windows)]
#[test]
fn usbip_service_after_worker() {
    use login_pair::{NextWorker, RESET_INTERVAL, WORKER_UNCONFIGURED, after_worker};
    use std::time::Duration;
    let s = Duration::from_secs;
    assert_eq!(
        after_worker(Some(WORKER_UNCONFIGURED), s(15), s(0), None),
        NextWorker {
            delay: s(2),
            reset_controller: true
        }
    );
    assert!(!after_worker(Some(WORKER_UNCONFIGURED), s(15), s(2), Some(s(30))).reset_controller);
    assert!(
        after_worker(Some(WORKER_UNCONFIGURED), s(15), s(2), Some(RESET_INTERVAL)).reset_controller
    );
    assert!(
        !after_worker(Some(2), s(5), s(2), None).reset_controller,
        "unreachable host"
    );
    assert!(
        !after_worker(None, s(5), s(2), None).reset_controller,
        "grant changed"
    );
    assert_eq!(
        after_worker(Some(0), s(120), s(15), None).delay,
        s(0),
        "healthy session"
    );
}

#[cfg(windows)]
#[test]
fn host_starts_at_sign_in_only_with_sign_in_guests() {
    use login_pair::hosts_sign_in_guests;
    let app = tempfile::tempdir().unwrap();
    assert!(!hosts_sign_in_guests(app.path()));
    std::fs::create_dir(app.path().join("Sign-in guests")).unwrap();
    assert!(!hosts_sign_in_guests(app.path()), "empty folder");
    std::fs::write(app.path().join("Sign-in guests").join("ab"), "record").unwrap();
    assert!(hosts_sign_in_guests(app.path()), "migrated record");
    let old = tempfile::tempdir().unwrap();
    std::fs::write(old.path().join("enrolled-host"), "record").unwrap();
    assert!(
        hosts_sign_in_guests(old.path()),
        "record of an earlier version"
    );
}

#[cfg(windows)]
#[test]
fn usbip_worker_retry_backoff() {
    use login_pair::retry_delay;
    use std::time::Duration;
    let short = Duration::from_secs(3);
    let mut d = Duration::ZERO;
    let mut seen = Vec::new();
    for _ in 0..6 {
        d = retry_delay(d, short);
        seen.push(d.as_secs());
    }
    assert_eq!(seen, [2, 4, 8, 15, 15, 15]);
    assert_eq!(
        retry_delay(Duration::from_secs(15), Duration::from_secs(60)),
        Duration::ZERO
    );
}
