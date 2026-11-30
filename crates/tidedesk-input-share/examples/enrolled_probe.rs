use anyhow::{Result, bail, ensure};
use std::{
    env, fs,
    path::Path,
    sync::{Arc, atomic::AtomicBool, mpsc},
};
use tidedesk_input_share::{Input, Mode, Output, enrollment, remembered};

// Installation diagnostic. Synthetic input terminates in memory.
struct Probe(Vec<Input>);
impl Output for Probe {
    fn apply(&mut self, event: Input) -> Result<()> {
        self.0.push(event);
        Ok(())
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    ensure!(
        args.len() == 3,
        "Expected operation, protected directory, and argument"
    );
    let dir = Path::new(&args[1]);
    let target = &args[2];
    let id = enrollment::identity(dir)?;
    match args[0].as_str() {
        "export" => fs::write(target, id.certificate.as_ref())?,
        "enroll" => enrollment::enroll(dir, &fs::read(target)?)?,
        "movement-probe" | "pointer-probe" => {
            let group_size = if args[0] == "pointer-probe" { 1 } else { 16 };
            let cert = enrollment::peer(dir)?;
            let (notice, notices) = mpsc::channel();
            let (input, events) = mpsc::sync_channel(32);
            let worker = std::thread::spawn(move || -> Result<()> {
                while !matches!(notices.recv()?, tidedesk_input_share::Notice::Live(_)) {}
                std::thread::sleep(std::time::Duration::from_secs(1));
                input.send(Input::Activate)?;
                for sample in 0..400 {
                    for item in 0..group_size {
                        let dx = if (sample * group_size + item) % 2 == 0 {
                            1
                        } else {
                            -1
                        };
                        input.send(Input::Move(dx, 0))?;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                input.send(Input::Release)?;
                drop(input);
                while let Ok(notice) = notices.recv() {
                    if let tidedesk_input_share::Notice::Latency(median, p95) = notice {
                        println!("batch_ack_us median={median} p95={p95}");
                    }
                }
                Ok(())
            });
            remembered::host(
                target.parse()?,
                &id,
                &cert,
                Mode(3),
                &notice,
                &Arc::new(AtomicBool::new(false)),
                events,
            )?;
            drop(notice);
            worker.join().unwrap()?;
        }
        "handoff-probe" => {
            let cert = enrollment::peer(dir)?;
            let (notice, notices) = mpsc::channel();
            let (input, events) = mpsc::sync_channel(4);
            let marker = std::thread::spawn(move || -> Result<()> {
                while let Ok(n) = notices.recv() {
                    if matches!(n, tidedesk_input_share::Notice::Live(_)) {
                        break;
                    }
                }
                input.send(Input::Activate)?;
                for delta in [11, -11].into_iter().cycle().take(30) {
                    input.send(Input::Move(delta, 0))?;
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                input.send(Input::Release)?;
                Ok(())
            });
            remembered::host(
                target.parse()?,
                &id,
                &cert,
                Mode(3),
                &notice,
                &Arc::new(AtomicBool::new(false)),
                events,
            )?;
            drop(notice);
            marker.join().unwrap()?;
        }
        "send-probe" | "receive-probe" => {
            let cert = enrollment::peer(dir)?;
            let (notice, _rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            if args[0] == "send-probe" {
                let (input, events) = mpsc::sync_channel(4);
                for e in [
                    Input::Activate,
                    Input::Key(0x39, true),
                    Input::Move(7, -3),
                    Input::Release,
                ] {
                    input.send(e)?;
                }
                drop(input);
                remembered::host(
                    target.parse()?,
                    &id,
                    &cert,
                    Mode(3),
                    &notice,
                    &cancel,
                    events,
                )?;
            } else {
                let mut sink = Probe(Vec::new());
                let result = remembered::connect(
                    target.parse()?,
                    &id,
                    &cert,
                    Mode(3),
                    &notice,
                    &cancel,
                    &mut sink,
                );
                if sink.0
                    != [
                        Input::Key(0x39, true),
                        Input::Move(7, -3),
                        Input::Key(0x39, false),
                    ]
                {
                    result?;
                    bail!("Probe mismatch");
                }
            }
            println!("Authenticated probe completed");
        }
        _ => bail!("Unknown operation"),
    }
    Ok(())
}
