// Single-device, interrupt/control-only USB/IP session. Before reading any
// protocol data, verify that the connected socket belongs to the local kernel.
use super::{local, model::Fixture};
use anyhow::{Result, bail, ensure};
use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};
use vusb::{
    bus::{Bus, Completion, Status, Unlink, Urb},
    device::Device,
    model::{DeviceModel, Setup},
    transport::usbip::device_record,
};

fn field(h: &[u8], i: usize) -> u32 {
    u32::from_be_bytes(h[i..i + 4].try_into().unwrap())
}
enum Request {
    Data(Urb),
    Cancel(u32, u32),
}
fn request(s: &mut TcpStream) -> Result<Request> {
    let mut h = [0; 48];
    s.read_exact(&mut h)?;
    let seq = field(&h, 4);
    if field(&h, 0) == 2 {
        return Ok(Request::Cancel(seq, field(&h, 20)));
    }
    ensure!(
        field(&h, 0) == 1 && field(&h, 8) == 0x10001,
        "Unexpected request"
    );
    let ep = field(&h, 16);
    let length = field(&h, 24) as usize;
    ensure!(
        ep <= 1 && length <= 65535 && field(&h, 12) <= 1 && matches!(field(&h, 32), 0 | u32::MAX),
        "Unsupported transfer"
    );
    let is_in = field(&h, 12) == 1;
    let mut data = if is_in { Vec::new() } else { vec![0; length] };
    s.read_exact(&mut data)?;
    let setup = (ep == 0).then(|| Setup::from_bytes(h[40..48].try_into().unwrap()));
    Ok(Request::Data(Urb {
        seqnum: seq,
        ep: ep as u8,
        is_in,
        setup,
        length,
        data,
        iso: Vec::new(),
    }))
}
fn reply(
    s: &mut TcpStream,
    command: u32,
    seq: u32,
    status: i32,
    count: u32,
    data: &[u8],
) -> Result<()> {
    let mut head = [0; 48];
    head[0..4].copy_from_slice(&command.to_be_bytes());
    head[4..8].copy_from_slice(&seq.to_be_bytes());
    head[20..24].copy_from_slice(&status.to_be_bytes());
    head[24..28].copy_from_slice(&count.to_be_bytes());
    s.write_all(&head)?;
    s.write_all(data)?;
    Ok(())
}
fn complete(s: &mut TcpStream, c: Completion) -> Result<()> {
    let errno = match c.status {
        Status::Ok => 0,
        Status::Stall => -32,
        Status::Babble => -75,
        Status::Unlinked => -104,
        Status::Missed => -18,
        _ => bail!("Unknown USB completion"),
    };
    reply(s, 3, c.seqnum, errno, c.actual as u32, &c.data)
}
pub fn serve(
    listener: TcpListener,
    reports: mpsc::Receiver<Vec<u8>>,
    configured: mpsc::Sender<()>,
) -> Result<()> {
    let mut s = loop {
        let (candidate, _) = listener.accept()?;
        if local::peer_pid(&candidate).ok() == Some(4) {
            break candidate;
        }
    };
    drop(listener);
    s.set_nodelay(true)?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let model = Fixture::new(Some(reports), false);
    let record = device_record(model.descriptors(), "/tidedesk/hid", "1-1", 1, 1);
    let mut bus = Bus::new(Device::new(Box::new(model)));
    let mut import = [0; 40];
    s.read_exact(&mut import)?;
    ensure!(
        import[..8] == [1, 17, 128, 3, 0, 0, 0, 0] && &import[8..11] == b"1-1" && import[11] == 0,
        "Expected USB/IP import"
    );
    s.write_all(&[1, 17, 0, 3, 0, 0, 0, 0])?;
    s.write_all(&record)?;
    let mut reader = s.try_clone()?;
    let (tx, rx) = mpsc::sync_channel(32);
    let worker = thread::spawn(move || {
        while let Ok(req) = request(&mut reader) {
            if tx.send(req).is_err() {
                break;
            }
        }
    });
    // Sequence number of a SET_CONFIGURATION that has not completed yet.
    let mut pending = None;
    let note = |pending: &mut Option<u32>, c: &Completion| {
        if *pending == Some(c.seqnum) {
            *pending = None;
            if matches!(c.status, Status::Ok) {
                let _ = configured.send(());
            }
        }
    };
    let result = (|| -> Result<()> {
        loop {
            match rx.recv_timeout(Duration::from_millis(2)) {
                Ok(Request::Data(urb)) => {
                    if urb.setup.as_ref().is_some_and(|s| {
                        tidedesk_input_share::login_pair::sets_configuration(
                            s.request_type,
                            s.request,
                            s.value,
                        )
                    }) {
                        pending = Some(urb.seqnum);
                    }
                    for c in bus.submit(urb).completions {
                        note(&mut pending, &c);
                        complete(&mut s, c)?
                    }
                }
                Ok(Request::Cancel(seq, target)) => {
                    let status = match bus.unlink(target) {
                        Unlink::NotHeld => 0,
                        Unlink::Cancelled => -104,
                        Unlink::Completed(c) => {
                            note(&mut pending, &c);
                            complete(&mut s, c)?;
                            0
                        }
                        _ => bail!("Unknown USB unlink result"),
                    };
                    reply(&mut s, 4, seq, status, 0, &[])?
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => bail!("USB/IP driver disconnected"),
            }
            for c in bus.poll().completions {
                note(&mut pending, &c);
                complete(&mut s, c)?
            }
        }
    })();
    drop(rx);
    let _ = s.shutdown(Shutdown::Both);
    let _ = worker.join();
    result
}
