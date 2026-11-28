use super::*;
use std::sync::Mutex;

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Input>>>);
impl Output for Recorder {
    fn apply(&mut self, e: Input) -> Result<()> {
        self.0.lock().unwrap().push(e);
        Ok(())
    }
}
fn session(mode: Mode, approve_both: bool) -> Result<Vec<Input>> {
    let (config, cert) = config_server()?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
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
    let rx = thread::spawn(move || {
        server(
            listener.accept().unwrap().0,
            config,
            &tx,
            &cancel2,
            &mut output,
        )
    });
    let (q, commands) = mpsc::sync_channel(16);
    let sx = thread::spawn(move || connect(&p, mode, &tx2, &cancel, commands));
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
        ensure!(
            matches!(ui.recv_timeout(IO)?, Notice::Live(_)),
            "Receiver did not activate"
        );
        ensure!(
            matches!(ui2.recv_timeout(IO)?, Notice::Live(_)),
            "Sender did not activate"
        );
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
fn either_side_can_refuse() -> Result<()> {
    assert!(session(Mode(1), false)?.is_empty());
    Ok(())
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
    let (config, cert) = config_server()?;
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let p = Peer {
        name: String::new(),
        addr: l.local_addr()?,
        cert,
    };
    let t = thread::spawn(move || -> Result<()> {
        let tcp = l.accept()?.0;
        socket(&tcp)?;
        let mut s = StreamOwned::new(ServerConnection::new(config)?, tcp);
        for _ in 0..2100 {
            read::<5>(&mut s)?;
            send(&mut s, &[1])?;
        }
        Ok(())
    });
    let mut s = client_stream(&p)?;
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
        "2000 loopback TLS RTTs, median {:.3} ms, p95 {:.3} ms, p99 {:.3} ms",
        times[999], times[1899], times[1979]
    );
    t.join().unwrap()
}
