#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
#[path = "usbip/desktop.rs"]
mod desktop;
#[cfg(windows)]
#[path = "usbip/indicator.rs"]
mod indicator;
#[cfg(windows)]
#[path = "usbip/kernel.rs"]
mod kernel;
#[cfg(windows)]
#[path = "usbip/local.rs"]
mod local;
#[cfg(windows)]
#[path = "usbip/model.rs"]
mod model;
#[cfg(windows)]
#[path = "usbip/motion.rs"]
mod motion;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, Result, ensure};
    use std::{
        env,
        path::Path,
        process::Command,
        sync::{Arc, atomic::AtomicBool, mpsc},
        thread,
    };
    use tidedesk_input_share::{
        Input, Mode, Output, enrollment,
        hid::HidOutput,
        remembered,
        session_output::{Destination, SessionOutput},
    };
    let args: Vec<_> = env::args().skip(1).collect();
    if args.as_slice() == ["desktop"] {
        return desktop::agent();
    }
    if args.as_slice() == ["session"] {
        println!("Unlocked console: {:?}", local::unlocked_console());
        return Ok(());
    }
    ensure!(
        args.len() == 2,
        "Expected enrollment directory and Mac address"
    );
    let dir = Path::new(&args[0]);
    let peer = enrollment::peer(dir)?;
    let id = enrollment::identity(dir)?;
    let desktop = desktop::Desktop::default();
    let address: std::net::SocketAddr = args[1].parse()?;
    let number = address
        .port()
        .checked_sub(48371)
        .filter(|n| (1..=4).contains(n))
        .unwrap_or(0) as u8;
    desktop.listen(local::listen(desktop::PORT)?, &id, number)?;
    let socket = local::listen(0)?;
    let port = socket.local_addr()?.port().to_string();
    let (reports, queue) = mpsc::sync_channel(128);
    thread::spawn(move || {
        if let Err(e) = kernel::serve(socket, queue) {
            eprintln!("USB/IP ended: {e}")
        }
    });
    let cli = Path::new(&env::var_os("ProgramFiles").context("ProgramFiles missing")?)
        .join("USBip/usbip.exe");
    let attached = Command::new(&cli)
        .args([
            "-t",
            &port,
            "attach",
            "-r",
            "127.0.0.1",
            "-b",
            "1-1",
            "--once",
            "--terse",
        ])
        .output()?;
    ensure!(
        attached.status.success(),
        "USB/IP attach failed: {}",
        String::from_utf8_lossy(&attached.stderr)
    );
    let attached_port = std::str::from_utf8(&attached.stdout)?
        .trim()
        .parse::<u16>()?;
    // Only the slot from our own successful, nonpersistent attach is detached.
    struct Attached(std::path::PathBuf, u16);
    impl Drop for Attached {
        fn drop(&mut self) {
            let _ = Command::new(&self.0)
                .args(["detach", "-p", &self.1.to_string()])
                .status();
        }
    }
    let _attached = Attached(cli, attached_port);
    let hid = HidOutput::new(Mode(3), move |bytes| {
        reports
            .try_send(bytes.to_vec())
            .context("HID receiver unavailable")
    });
    struct Route<L> {
        output: SessionOutput<L, desktop::Desktop>,
        desktop: desktop::Desktop,
        selected: Option<Destination>,
    }
    impl<L: Output> Route<L> {
        fn refresh(&mut self, console: Option<u32>) -> Result<()> {
            if console.is_none() {
                self.desktop.close();
            }
            let dest = if console.is_some_and(|s| self.desktop.ready(s)) {
                Destination::Desktop
            } else {
                Destination::Login
            };
            if self.selected != Some(dest) {
                self.output.switch_to(dest)?;
                self.selected = Some(dest);
                eprintln!(
                    "Route: {}",
                    if dest == Destination::Login {
                        "HID"
                    } else {
                        "desktop"
                    }
                );
            }
            Ok(())
        }
    }
    impl<L: Output> Output for Route<L> {
        fn guest_number(&mut self, n: u32) {
            self.desktop.guest_number(n);
        }
        fn idle(&mut self) -> Result<()> {
            self.refresh(local::unlocked_console())
        }
        fn route_changed(&mut self, a: bool) {
            self.output.route_changed(a)
        }
        fn apply_moves(&mut self, movements: &[(i16, i16)]) -> Result<()> {
            self.refresh(local::motion_console())?;
            self.output.apply_moves(movements)
        }
        fn apply(&mut self, e: Input) -> Result<()> {
            self.refresh(local::unlocked_console())?;
            self.output.apply(e)
        }
    }
    let mut out = Route {
        output: SessionOutput::new(hid, desktop.clone(), Destination::Login),
        desktop,
        selected: None,
    };
    let (tx, _rx) = mpsc::channel();
    remembered::connect(
        address,
        &id,
        &peer,
        Mode(3),
        &tx,
        &Arc::new(AtomicBool::new(false)),
        &mut out,
    )
}
#[cfg(not(windows))]
fn main() {}
