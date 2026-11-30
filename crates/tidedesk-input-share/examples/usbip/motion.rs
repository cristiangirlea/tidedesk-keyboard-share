use super::local;
use anyhow::{Result, anyhow, ensure};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use tidedesk_input_share::{Output, windows::WindowsOutput};

enum Work {
    Move(i16, i16),
    Fence(mpsc::SyncSender<()>),
}

// One bounded mouse queue for one authenticated desktop stream. Button/key
// changes wait on a fence. Never retry a partially delivered SendInput call.
pub struct Motion {
    tx: Option<mpsc::SyncSender<Work>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    pending: bool,
}
impl Motion {
    pub fn new(session: u32) -> Self {
        let (tx, rx) = mpsc::sync_channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let end = stop.clone();
        let worker = thread::spawn(move || {
            let mut out = WindowsOutput;
            while let Ok(first) = rx.recv() {
                let mut moves = Vec::with_capacity(32);
                let mut next = Some(first);
                let mut fence = None;
                while let Some(event) = next {
                    match event {
                        Work::Move(x, y) => moves.push((x, y)),
                        Work::Fence(done) => {
                            fence = Some(done);
                            break;
                        }
                    }
                    if moves.len() == 32 {
                        break;
                    }
                    next = rx.try_recv().ok();
                }
                if end.load(Ordering::Acquire) || local::motion_console() != Some(session) {
                    break;
                }
                if !moves.is_empty() && out.apply_moves(&moves).is_err() {
                    break;
                }
                if let Some(done) = fence {
                    let _ = done.send(());
                }
            }
        });
        Self {
            tx: Some(tx),
            stop,
            worker: Some(worker),
            pending: false,
        }
    }
    pub fn push(&mut self, x: i16, y: i16) -> Result<()> {
        self.tx
            .as_ref()
            .unwrap()
            .send(Work::Move(x, y))
            .map_err(|_| anyhow!("Motion worker stopped"))?;
        self.pending = true;
        Ok(())
    }
    pub fn flush(&mut self) -> Result<()> {
        if self.pending {
            let (ack, done) = mpsc::sync_channel(1);
            self.tx
                .as_ref()
                .unwrap()
                .send(Work::Fence(ack))
                .map_err(|_| anyhow!("Motion worker stopped"))?;
            ensure!(done.recv().is_ok(), "Motion delivery interrupted");
            self.pending = false;
        }
        Ok(())
    }
}
impl Drop for Motion {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
