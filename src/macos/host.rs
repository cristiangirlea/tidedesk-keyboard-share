use super::{string, tks_confirm};
use anyhow::{Result, anyhow};
use std::{
    ffi::{c_char, c_void},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use tidedesk_input_share::{self as net, Cancel, Input, Notice};

unsafe extern "C" {
    fn tks_host_open();
    fn tks_host_access() -> i32;
    fn tks_host_poll() -> i32;
    fn tks_host_message(text: *const c_char);
    fn tks_host_peer(slot: i32, name: *const c_char, mode: u8, context: *mut c_void);
    fn tks_host_remove(slot: i32);
    fn tks_host_local();
    fn tks_host_close();
}
struct OutputQueue {
    input: mpsc::SyncSender<Input>,
    cancel: Cancel,
}
#[unsafe(no_mangle)]
extern "C" fn tks_host_input(ctx: *const c_void, kind: i32, a: i32, b: i32) -> bool {
    if ctx.is_null() {
        return false;
    }
    let queue = unsafe { &*ctx.cast::<OutputQueue>() };
    if queue.cancel.load(Ordering::Acquire) {
        return false;
    }
    let event = match kind {
        0 => Input::Release,
        5 => Input::Activate,
        1 => match net::macos::scan_code(a as u16) {
            Some(scan) => Input::Key(scan, b != 0),
            None => return false,
        },
        2 => Input::Move(a.clamp(-32768, 32767) as i16, b.clamp(-32768, 32767) as i16),
        3 => Input::Button(a as u8, b != 0),
        4 => Input::Wheel(a.clamp(-32768, 32767) as i16),
        _ => return false,
    };
    net::enqueue(&queue.input, &queue.cancel, event);
    !queue.cancel.load(Ordering::Acquire)
}
struct Session {
    queue: Box<OutputQueue>,
    notices: mpsc::Receiver<Notice>,
    worker: thread::JoinHandle<Result<()>>,
    name: String,
    live: bool,
}
fn start(slot: usize) -> Session {
    let cancel = Arc::new(AtomicBool::new(false));
    let (input, events) = mpsc::sync_channel(512);
    let (tx, notices) = mpsc::channel();
    let stop = cancel.clone();
    let worker = thread::spawn(move || net::host(slot, &tx, &stop, events));
    Session {
        queue: Box::new(OutputQueue { input, cancel }),
        notices,
        worker,
        name: String::new(),
        live: false,
    }
}
fn message(s: &str) {
    unsafe { tks_host_message(string(s).as_ptr()) }
}
pub(super) fn run() -> Result<()> {
    let mut slots: [Option<Session>; 4] = Default::default();
    unsafe { tks_host_open() };
    if unsafe { tks_host_access() } == 0 {
        message(
            "In Privacy & Security, allow TideDesk Keyboard Share under Device Control and Data Access (Accessibility on older Macs).",
        );
    }
    loop {
        let action = unsafe { tks_host_poll() };
        if action == -1 {
            break;
        }
        if action == 1 {
            if slots.iter().flatten().any(|s| !s.live) {
                message("Already visible for pairing.");
            } else if let Some(i) = slots.iter().position(Option::is_none) {
                slots[i] = Some(start(i));
            } else {
                message("Disconnect a computer to pair another.");
            }
        }
        if (10..14).contains(&action)
            && let Some(s) = &slots[(action - 10) as usize]
        {
            s.queue.cancel.store(true, Ordering::Release);
        }
        for (index, slot) in slots.iter_mut().enumerate() {
            let Some(s) = slot else { continue };
            for n in s.notices.try_iter() {
                match n {
                    Notice::Remote(name) => s.name = name,
                    Notice::Status(text) => message(&text),
                    Notice::Compare(code, mode, reply) => {
                        unsafe { tks_host_local() };
                        let prompt = format!(
                            "Compare all three groups on {}. Allow {} for this connection?",
                            s.name,
                            mode.label()
                        );
                        let yes = unsafe {
                            tks_confirm(string(&code).as_ptr(), string(&prompt).as_ptr())
                        } != 0;
                        let _ = reply.send(yes);
                    }
                    Notice::Live(mode) => {
                        s.live = true;
                        unsafe {
                            tks_host_peer(
                                index as i32,
                                string(&s.name).as_ptr(),
                                mode.0,
                                (&mut *s.queue as *mut OutputQueue).cast(),
                            )
                        };
                    }
                    _ => {}
                }
            }
            if s.worker.is_finished() {
                unsafe { tks_host_remove(index as i32) };
                let finished = slot.take().unwrap();
                let result = finished
                    .worker
                    .join()
                    .map_err(|_| anyhow!("Host worker stopped"));
                if let Err(err) = result.and_then(|v| v) {
                    message(&format!("Connection ended: {err}"));
                }
            }
        }
    }
    unsafe { tks_host_close() };
    for s in slots.iter().flatten() {
        s.queue.cancel.store(true, Ordering::Release);
    }
    for s in slots.into_iter().flatten() {
        let _ = s.worker.join();
    }
    Ok(())
}
