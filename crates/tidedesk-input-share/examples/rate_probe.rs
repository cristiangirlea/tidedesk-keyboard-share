//! Synthetic pointer diagnostic for two already enrolled computers.
//! Run in a logged-in desktop. Only alternating one-unit movements are accepted.
use anyhow::{Result, ensure};
use std::{
    fs,
    path::Path,
    sync::{Arc, atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tidedesk_input_share::{Input, Mode, Notice, enrollment, remembered};
fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}
#[cfg(windows)]
#[derive(Default)]
struct Recorder {
    times: Vec<u128>,
}
#[cfg(windows)]
impl tidedesk_input_share::Output for Recorder {
    fn apply(&mut self, _: Input) -> Result<()> {
        anyhow::bail!("Unexpected diagnostic input")
    }
    fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
        ensure!(self.times.len() + moves.len() <= 12000, "Diagnostic limit");
        for (i, delta) in moves.iter().enumerate() {
            let sign = if (self.times.len() + i).is_multiple_of(2) {
                1
            } else {
                -1
            };
            ensure!(*delta == (sign, 0), "Unexpected movement");
        }
        tidedesk_input_share::windows::WindowsOutput.apply_moves(moves)?;
        self.times.resize(self.times.len() + moves.len(), stamp());
        Ok(())
    }
}
fn main() -> Result<()> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        a.len() == 5,
        "Expected send/receive, identity directory, endpoint, Hz and output"
    );
    let dir = Path::new(&a[1]);
    let id = enrollment::identity(dir)?;
    let peer = enrollment::peer(dir)?;
    let addr = a[2].parse()?;
    let hz: u32 = a[3].parse()?;
    ensure!(matches!(hz, 500 | 1000), "Unsupported test rate");
    let (notice, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let times = match a[0].as_str() {
        "send" => {
            let (tx, events) = mpsc::sync_channel(512);
            let worker = thread::spawn(move || -> Result<Vec<u128>> {
                while !matches!(rx.recv()?, Notice::Live(_)) {}
                tx.send(Input::Activate)?;
                thread::sleep(Duration::from_millis(300));
                let period = Duration::from_nanos(1_000_000_000 / u64::from(hz));
                let start = Instant::now();
                let mut times = Vec::new();
                let mut next = start;
                while next - start < Duration::from_secs(5) {
                    while Instant::now() < next {
                        std::hint::spin_loop();
                    }
                    let delta = if times.len() % 2 == 0 { 1 } else { -1 };
                    times.push(stamp());
                    if tx.try_send(Input::Move(delta, 0)).is_err() {
                        times.pop();
                        eprintln!("Host input queue saturated");
                        break;
                    }
                    next += period;
                    while next <= Instant::now() {
                        next += period;
                    }
                }
                tx.send(Input::Release)?;
                drop(tx);
                while let Ok(n) = rx.recv() {
                    if let Notice::Latency(m, p) = n {
                        println!("ack_us {m} {p}");
                    }
                }
                Ok(times)
            });
            let result = remembered::host(addr, &id, &peer, Mode(3), &notice, &cancel, events);
            drop(notice);
            let times = worker.join().unwrap()?;
            result?;
            times
        }
        #[cfg(windows)]
        "receive" => {
            let mut out = Recorder::default();
            let r = remembered::connect(addr, &id, &peer, Mode(3), &notice, &cancel, &mut out);
            eprintln!("Session ended: {r:?}");
            ensure!(!out.times.is_empty(), "No input delivered");
            out.times
        }
        _ => anyhow::bail!("Unsupported operation"),
    };
    println!("movements {}", times.len());
    fs::write(
        &a[4],
        times.iter().map(|t| format!("{t}\n")).collect::<String>(),
    )?;
    Ok(())
}
