use anyhow::{Context, Result, ensure};
use rustls::pki_types::CertificateDer;
use std::{
    ffi::OsString,
    os::windows::io::AsRawHandle,
    path::PathBuf,
    process::{Child, Command},
    sync::mpsc,
    time::Duration,
};
use tidedesk_input_share::{enrollment, login_pair};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};
use winreg::{RegValue, enums::REG_BINARY};

define_windows_service!(service_entry, start);

pub fn dispatch() -> Result<()> {
    Ok(service_dispatcher::start(
        login_pair::SERVICE,
        service_entry,
    )?)
}

pub fn private_dir() -> Result<PathBuf> {
    // Only the SCM service writes here, in the protected LocalSystem profile.
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("System profile unavailable")?)
            .join("TideDeskKeyboardShare")
            .join("Identity"),
    )
}

pub fn decode_pin(hex: &str) -> Result<CertificateDer<'static>> {
    ensure!(
        (2..=8192).contains(&hex.len())
            && hex.len().is_multiple_of(2)
            && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid host certificate"
    );
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<_, _>>()?;
    let cert = CertificateDer::from(bytes);
    rustls::RootCertStore::empty().add(cert.clone())?;
    Ok(cert)
}

pub fn configure(args: &[String]) -> Result<()> {
    let key = login_pair::grant_key(true)?;
    if args[0] == "disable" {
        match key.delete_value("AllowedHost") {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            result => result?,
        }
    } else {
        ensure!(login_pair::driver_ready(), "USBip controller unavailable");
        let cert = decode_pin(&args[3])?;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let message: Vec<u16> = format!(
            "Authorize paired host {} for {} at Windows sign-in?\n\nFingerprint: {}\0",
            args[1],
            tidedesk_input_share::Mode(args[2].parse()?).label(),
            login_pair::fingerprint(&cert)
        )
        .encode_utf16()
        .collect();
        let title: Vec<u16> = "TideDesk sign-in authorization\0".encode_utf16().collect();
        ensure!(
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_YESNO | MB_DEFBUTTON2,
                )
            } == IDYES,
            "Authorization cancelled"
        );
        key.set_value("AllowedHost", &args[1..].join(" "))?;
    }
    Ok(())
}

/// A computer that hosts a sign-in guest starts Keyboard Share in the tray at sign-in,
/// so the guest finds it after either computer restarts.
fn start_host_app() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let app = std::path::Path::new(&local).join("TideDesk Keyboard Share");
    if login_pair::hosts_sign_in_guests(&app)
        && let Ok(exe) = std::env::current_exe()
    {
        let _ = Command::new(exe.with_file_name("TideDeskKeyboardShare.exe"))
            .arg("--tray")
            .spawn();
    }
}

pub fn desktop_agent() -> Result<()> {
    start_host_app();
    // Without a grant there is nothing to do; Settings starts the agent after enabling.
    // A windowless wait would also stall package updates, which wait for it to close.
    if login_pair::grant_key(false)
        .and_then(|k| Ok(k.get_value::<String, _>("AllowedHost")?))
        .is_err()
    {
        return Ok(());
    }
    super::desktop::agent()
}

fn start(_: Vec<OsString>) {
    let (stop, rx) = mpsc::channel();
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(login_pair::SERVICE, handler) else {
        return;
    };
    let report = |state, exit_code| {
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(exit_code),
            checkpoint: 0,
            wait_hint: Duration::ZERO,
            process_id: None,
        })
    };
    if report(ServiceState::Running, 0).is_err() {
        return;
    }
    let result = supervise(rx);
    let _ = report(ServiceState::Stopped, if result.is_ok() { 0 } else { 1 });
}

fn installation_identity(cert: &[u8]) -> Result<String> {
    use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt};
    use windows_sys::Win32::{
        Storage::{FileSystem::*, Packaging::Appx::GetCurrentPackageFamilyName},
        UI::Shell::{CSIDL_COMMON_APPDATA, SHGetFolderPathW},
    };
    let mut name = [0u16; 256];
    let mut len = name.len() as u32;
    ensure!(
        unsafe { GetCurrentPackageFamilyName(&mut len, name.as_mut_ptr()) } == 0 && len > 1,
        "Missing package family"
    );
    let family = String::from_utf16(&name[..len as usize - 1])?;
    ensure!(
        family
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
        "Invalid package family"
    );
    let mut data = [0u16; 260];
    ensure!(
        unsafe {
            SHGetFolderPathW(
                std::ptr::null_mut(),
                CSIDL_COMMON_APPDATA as i32,
                std::ptr::null_mut(),
                0,
                data.as_mut_ptr(),
            )
        } == 0,
        "ProgramData unavailable"
    );
    let end = data
        .iter()
        .position(|&n| n == 0)
        .context("Invalid ProgramData path")?;
    let path = PathBuf::from(OsString::from_wide(&data[..end]))
        .join("Packages")
        .join(&family);
    // Inspect the OS-owned directory using a handle without following a reparse point.
    let folder = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    ensure!(
        unsafe { GetFileInformationByHandle(folder.as_raw_handle(), &mut info) } != 0
            && info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
                == FILE_ATTRIBUTE_DIRECTORY,
        "Invalid package installation directory"
    );
    let mut id = cert.to_vec();
    id.extend(family.bytes());
    for n in [
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime,
    ] {
        id.extend(n.to_le_bytes());
    }
    Ok(login_pair::fingerprint(&id))
}

fn log(dir: &std::path::Path, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("worker.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}
// Worker errors go to the protected service profile; the log restarts past 1 MiB.
fn worker_log(dir: &std::path::Path) -> std::process::Stdio {
    let path = dir.join("worker.log");
    let full = std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20);
    std::fs::OpenOptions::new()
        .create(true)
        .append(!full)
        .write(true)
        .truncate(full)
        .open(path)
        .map_or_else(
            |_| std::process::Stdio::null(),
            |mut f| {
                use std::io::Write;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let _ = writeln!(f, "Worker started at {now} (Unix time)");
                f.into()
            },
        )
}
fn supervise(stop: mpsc::Receiver<()>) -> Result<()> {
    let dir = private_dir()?;
    std::fs::create_dir_all(&dir)?;
    let identity = enrollment::identity(&dir)?;
    let key = login_pair::service_key(true)?;
    key.set_raw_value(
        "BrokerCertificate",
        &RegValue {
            vtype: REG_BINARY,
            bytes: identity.certificate.to_vec(),
        },
    )?;
    key.set_value(
        "GrantInstance",
        &installation_identity(&identity.certificate)?,
    )?;
    let key = login_pair::grant_key(true)?;
    if login_pair::usbip_cli().is_ok_and(|p| p.is_file())
        && let Err(e) = login_pair::enable_usbip_controllers()
    {
        log(&dir, &format!("USB/IP controller enable: {e}"));
    }
    let mut last_reset: Option<std::time::Instant> = None;
    let (mut delay, mut next) = (Duration::ZERO, std::time::Instant::now());
    // Each worker and its USBip children die with the service or grant.
    let mut active: Option<(String, Child, win32job::Job, std::time::Instant)> = None;
    // Errors inside the loop are logged and retried: a stopped service would leave
    // the sign-in screen without input until the next restart.
    loop {
        let grant = key.get_value::<String, _>("AllowedHost").ok();
        if let Some((prior, child, _, _)) = active.as_mut() {
            // Some(code) once the worker ended; a worker whose state cannot be read
            // is treated as ended.
            let ended = match child.try_wait() {
                Ok(status) => status.map(|s| s.code()),
                Err(e) => {
                    log(&dir, &format!("Worker state unavailable: {e}"));
                    Some(None)
                }
            };
            if grant.as_ref() != Some(prior) || ended.is_some() {
                let (_, mut child, job, started) = active.take().unwrap();
                drop(job);
                let _ = child.kill();
                let _ = child.wait();
                let next_step = login_pair::after_worker(
                    ended.flatten(),
                    started.elapsed(),
                    delay,
                    last_reset.map(|t| t.elapsed()),
                );
                delay = next_step.delay;
                next = std::time::Instant::now() + delay;
                if next_step.reset_controller {
                    last_reset = Some(std::time::Instant::now());
                    log(&dir, "Restarting the USB/IP controller");
                    if let Err(e) = login_pair::reset_usbip_controller() {
                        log(&dir, &format!("USB/IP controller restart: {e}"));
                    }
                }
            }
        }
        if grant.is_none() && active.is_none() {
            // Revoked access keeps no trace of where the host was; the worker that
            // could still write it has been stopped above.
            let _ = tidedesk_input_share::remembered::forget_address(&dir);
        }
        if active.is_none()
            && std::time::Instant::now() >= next
            && let Some(grant) = grant
            && login_pair::driver_ready()
        {
            match start_worker(&dir) {
                Ok((child, job)) => active = Some((grant, child, job, std::time::Instant::now())),
                Err(e) => {
                    log(&dir, &format!("Worker did not start: {e:#}"));
                    delay = login_pair::retry_delay(delay, Duration::ZERO);
                    next = std::time::Instant::now() + delay;
                }
            }
        }
        if !matches!(
            stop.recv_timeout(Duration::from_millis(500)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
    drop(active);
    Ok(())
}

fn start_worker(dir: &std::path::Path) -> Result<(Child, win32job::Job)> {
    let mut limits = win32job::ExtendedLimitInfo::new();
    let job = win32job::Job::create_with_limit_info(limits.limit_kill_on_job_close())?;
    // Wait for a byte from this supervisor before accessing the grant.
    // A supervisor crash before job assignment closes stdin instead.
    let mut child = Command::new(std::env::current_exe()?)
        .arg("service-worker")
        .stdin(std::process::Stdio::piped())
        .stderr(worker_log(dir))
        .spawn()?;
    let ready = (|| -> Result<()> {
        job.assign_process(child.as_raw_handle() as isize)?;
        use std::io::Write;
        child
            .stdin
            .take()
            .context("worker pipe unavailable")?
            .write_all(&[1])?;
        Ok(())
    })();
    if let Err(e) = ready {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    Ok((child, job))
}
