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
#[path = "usbip/service.rs"]
mod service;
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
        Input, Mode, Notice, Output, enrollment,
        hid::HidOutput,
        remembered,
        session_output::{Destination, SessionOutput},
    };
    let mut args: Vec<_> = env::args().skip(1).collect();
    let root = env::current_exe()?
        .parent()
        .context("Missing installation directory")?
        .to_owned();
    use tidedesk_input_share::login_pair;
    let mut pinned = None;
    if args.as_slice() == ["service"] {
        return service::dispatch();
    }
    if args.as_slice() == ["service-worker"] {
        use std::io::Read;
        let mut ready = [0u8];
        std::io::stdin().read_exact(&mut ready)?;
        ensure!(ready == [1], "Supervisor unavailable");
        let grant: String = login_pair::grant_key(false)?.get_value("AllowedHost")?;
        let fields: Vec<_> = grant.split_whitespace().collect();
        ensure!(fields.len() == 3, "Invalid authorization");
        pinned = Some(service::decode_pin(fields[2])?);
        args = vec![
            service::private_dir()?.to_string_lossy().into_owned(),
            fields[0].into(),
            fields[1].into(),
        ];
    }
    if login_pair::packaged() && args.is_empty() {
        return service::desktop_agent();
    }
    if args.as_slice() == ["init-key"] {
        let id = enrollment::identity(&root.join("private"))?;
        std::fs::write(root.join("broker.der"), id.certificate.as_ref())?;
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|s| matches!(s.as_str(), "enable" | "disable"))
    {
        if args[0] == "enable" {
            ensure!(
                args.len() == 4,
                "Expected host, permissions and certificate"
            );
            let addr: std::net::SocketAddrV4 = args[1].parse()?;
            ensure!(
                addr.ip().is_private() && (48372..=48375).contains(&addr.port()),
                "Expected a LAN host"
            );
            ensure!(matches!(args[2].as_str(), "1" | "2" | "3"), "Invalid mode");
            ensure!(
                (2..=8192).contains(&args[3].len())
                    && args[3].len() % 2 == 0
                    && args[3].bytes().all(|c| c.is_ascii_hexdigit()),
                "Invalid host certificate"
            );
        } else {
            ensure!(args.len() == 1, "Invalid disable request")
        }
        if login_pair::packaged() {
            return service::configure(&args);
        }
        let mut sys = [0u16; 32768];
        let n = unsafe {
            windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
                sys.as_mut_ptr(),
                sys.len() as u32,
            )
        } as usize;
        ensure!(
            n > 0 && n < sys.len(),
            "Windows system directory unavailable"
        );
        let ps = std::path::PathBuf::from(String::from_utf16(&sys[..n])?)
            .join("WindowsPowerShell/v1.0/powershell.exe");
        let status = Command::new(ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(root.join("login-config.ps1"))
            .args(&args)
            .current_dir(&root)
            .status()?;
        ensure!(status.success(), "Windows sign-in configuration failed");
        return Ok(());
    }
    if args.as_slice() == ["authorized"] {
        let config = std::fs::read_to_string(root.join("enabled.txt"))?;
        let fields: Vec<_> = config.split_whitespace().collect();
        ensure!(fields.len() == 3, "Invalid saved authorization");
        args = vec![
            root.join("private").to_string_lossy().into_owned(),
            fields[0].into(),
            fields[1].into(),
        ];
    }
    if args.as_slice() == ["desktop"] {
        return desktop::agent();
    }
    if args.as_slice() == ["session"] {
        println!("Unlocked console: {:?}", local::unlocked_console());
        return Ok(());
    }
    ensure!(
        matches!(args.len(), 2 | 3),
        "Expected enrollment directory and Mac address"
    );
    let dir = Path::new(&args[0]);
    let mode = Mode(args.get(2).map(|v| v.parse()).transpose()?.unwrap_or(3));
    ensure!((1..=3).contains(&mode.0), "Invalid input selection");
    let peer = match pinned {
        Some(cert) => cert,
        None => enrollment::peer(dir)?,
    };
    let id = enrollment::identity(dir)?;
    let desktop = desktop::Desktop::default();
    let granted: std::net::SocketAddr = args[1].parse()?;
    // The host may have a new LAN address since the grant; the pin stays the trust.
    // A saved address belongs to this approval of address and devices.
    let approval = format!("{granted} {}", mode.0);
    let last = remembered::last_address(dir, &peer, &approval);
    let address = last.unwrap_or(granted);
    let number = address
        .port()
        .checked_sub(48371)
        .filter(|n| (1..=4).contains(n))
        .unwrap_or(0) as u8;
    desktop.listen(local::listen(desktop::PORT)?, &id, number)?;
    let socket = local::listen(0)?;
    let port = socket.local_addr()?.port().to_string();
    let (reports, queue) = mpsc::sync_channel(128);
    let (configured_tx, configured) = mpsc::channel();
    thread::spawn(move || {
        let result = kernel::serve(socket, queue, configured_tx);
        // Without its device this worker can deliver nothing; the supervisor attaches a new one.
        eprintln!("USB/IP ended: {result:?}");
        std::process::exit(2);
    });
    // Only the slot from our own successful, nonpersistent attach is detached.
    struct Attached(std::path::PathBuf, u16);
    impl Drop for Attached {
        fn drop(&mut self) {
            let _ = Command::new(&self.0)
                .args(["detach", "-p", &self.1.to_string()])
                .status();
        }
    }
    fn attach(port: &str) -> Result<Attached> {
        let cli = login_pair::usbip_cli()?;
        let attached = Command::new(&cli)
            .args([
                "-t",
                port,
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
        let slot = std::str::from_utf8(&attached.stdout)?
            .trim()
            .parse::<u16>()?;
        Ok(Attached(cli, slot))
    }
    // Held reports until Windows configures the device; None once it has.
    let held = Arc::new(std::sync::Mutex::new(Some(
        login_pair::HeldReports::default(),
    )));
    let (configured_held, configured_reports) = (held.clone(), reports.clone());
    let (tx, notices) = mpsc::channel();
    // Attach once the host accepts the session, so a refused or unreachable host
    // never adds and removes a USB device on every retry.
    thread::spawn(move || {
        if !notices.iter().any(|n| matches!(n, Notice::Live(_))) {
            return;
        }
        let _attached = match attach(&port) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        };
        let attached_at = std::time::Instant::now();
        if configured
            .recv_timeout(login_pair::CONFIGURE_TIMEOUT)
            .is_err()
        {
            // The supervisor restarts the controller, where no job can kill it halfway.
            eprintln!("Windows did not configure the USB/IP device");
            std::process::exit(login_pair::WORKER_UNCONFIGURED);
        }
        eprintln!(
            "USB/IP device configured in {} ms",
            attached_at.elapsed().as_millis()
        );
        // The current state, not a backlog, reaches the newly configured device.
        let mut held = configured_held.lock().unwrap_or_else(|e| e.into_inner());
        for report in held.take().map(|mut h| h.take()).unwrap_or_default() {
            let _ = configured_reports.try_send(report);
        }
        drop(held);
        // Keep the attach until the session ends and the sender is dropped.
        for _ in notices {}
    });
    let hid = HidOutput::new(mode, move |bytes| {
        let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
        match held.as_mut() {
            Some(h) => {
                h.hold(bytes);
                Ok(())
            }
            None => login_pair::queue_report(reports.try_send(bytes.to_vec()), true),
        }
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
    let saved = remembered::SavedHost {
        addresses: last.into_iter().chain([granted]).collect(),
        identity: &id,
        peer: &peer,
        mode,
    };
    let result = remembered::reconnect(
        &saved,
        &tx,
        &Arc::new(AtomicBool::new(false)),
        &mut out,
        |found| match remembered::keep_address(dir, &peer, &approval, found) {
            Ok(()) => eprintln!("Paired host found at a new address"),
            Err(e) => eprintln!("New host address not saved: {e:#}"),
        },
    );
    // Logged before cleanup, whose USB/IP detach would otherwise end the process first.
    if let Err(e) = &result {
        eprintln!("Session ended: {e:#}");
    }
    result
}
#[cfg(not(windows))]
fn main() {}
