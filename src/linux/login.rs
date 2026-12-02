//! The login-screen service: a root service with its own key that dials the one
//! host an administrator allowed and types through a kernel keyboard and mouse,
//! so the host works at the login screen, before anyone signs in.
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};
use tidedesk_input_share::{
    Input, Notice, Output, enrollment, linux::uinput::UinputOutput, remembered,
    saved_host::SavedHost,
};

/// The virtual devices, and whether writing to them failed.
struct Devices {
    uinput: UinputOutput,
    failed: bool,
}
impl Output for Devices {
    fn apply(&mut self, input: Input) -> Result<()> {
        let r = self.uinput.apply(input);
        self.failed |= r.is_err();
        r
    }
    fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
        let r = self.uinput.apply_moves(moves);
        self.failed |= r.is_err();
        r
    }
}

/// Readable by everyone: the certificate the app offers when it pairs for the service.
const STATE: &str = "/var/lib/tidedesk-keyboard-share";
const CERTIFICATE: &str = "/var/lib/tidedesk-keyboard-share/certificate.der";
/// Root only: the service's private key.
const KEY: &str = "/var/lib/tidedesk-keyboard-share/key";
/// Root only: the host the administrator allowed.
const CONFIG: &str = "/etc/tidedesk-keyboard-share";
const GRANT: &str = "/etc/tidedesk-keyboard-share/allowed-host";
const UNIT: &str = "tidedesk-keyboard-share-login.service";
const UNIT_FILE: &str = "/usr/lib/systemd/system/tidedesk-keyboard-share-login.service";
/// pkexec runs only the packaged binary, never a copy the user could change.
const PACKAGED: &str = "/usr/bin/tidedesk-keyboard-share";

/// Runs a root subcommand when `args` names one.
pub fn command(args: &[String]) -> Option<Result<()>> {
    let run = match args.first().map(String::as_str)? {
        "login-service" => service,
        "login-identity" => identity,
        "login-enable" => enable_from_stdin,
        "login-disable" => disable_now,
        _ => return None,
    };
    Some(root().and_then(|()| run()))
}

fn root() -> Result<()> {
    // SAFETY: geteuid has no preconditions.
    ensure!(
        unsafe { libc::geteuid() } == 0,
        "This command needs administrator rights"
    );
    Ok(())
}

fn private_dir(path: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Writes `bytes` to `path` in one step, readable as `mode` allows.
fn publish(path: &str, bytes: &[u8], mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = Path::new(path).parent().context("Invalid path")?;
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    stage.write_all(bytes)?;
    stage
        .as_file()
        .set_permissions(std::fs::Permissions::from_mode(mode))?;
    stage.as_file().sync_all()?;
    stage.persist(path)?;
    Ok(())
}

/// Creates the service's key once and publishes its certificate.
fn identity() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(STATE)?;
    std::fs::set_permissions(STATE, std::fs::Permissions::from_mode(0o755))?;
    private_dir(KEY)?;
    let id = enrollment::identity(Path::new(KEY))?;
    if std::fs::read(CERTIFICATE).ok().as_deref() != Some(id.certificate.as_ref()) {
        publish(CERTIFICATE, id.certificate.as_ref(), 0o644)?;
    }
    Ok(())
}

/// Reads the host from the app, saves it for the service and starts the service.
fn enable_from_stdin() -> Result<()> {
    let mut text = String::new();
    std::io::stdin().take(16 * 1024).read_to_string(&mut text)?;
    let host = SavedHost::decode(&text).context("Invalid host from the app")?;
    identity()?;
    private_dir(CONFIG)?;
    publish(GRANT, host.encode().as_bytes(), 0o600)?;
    systemctl(&["enable", UNIT])?;
    systemctl(&["restart", UNIT])
}

fn disable_now() -> Result<()> {
    match std::fs::remove_file(GRANT) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    systemctl(&["disable", "--now", UNIT])
}

fn systemctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl").args(args).status()?;
    ensure!(status.success(), "systemctl {} failed", args.join(" "));
    Ok(())
}

/// The service: dials the allowed host until it is stopped.
fn service() -> Result<()> {
    let identity = enrollment::identity(Path::new(KEY)).context("The service has no key")?;
    let mut output: Option<Devices> = None;
    let mut delay = Duration::ZERO;
    loop {
        let host = SavedHost::decode(&std::fs::read_to_string(GRANT).context("No allowed host")?)?;
        // A failed write means the virtual devices are gone; make new ones.
        if output.as_ref().is_none_or(|o| o.failed) {
            output = Some(Devices {
                uinput: UinputOutput::open(host.mode)?,
                failed: false,
            });
        }
        let out = output.as_mut().expect("output opened above");
        eprintln!("Connecting to {} at {}", host.name, host.addr);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let started = Instant::now();
        let result = remembered::connect(
            host.addr,
            &identity,
            &host.cert.clone().into(),
            host.mode,
            &tx,
            &cancel,
            out,
        );
        if rx.try_iter().any(|n| matches!(n, Notice::Live(_))) {
            eprintln!("Session with {} ended", host.name);
        }
        if let Err(e) = result {
            eprintln!("{e:#}");
        }
        delay = super::retry_delay(delay, started.elapsed());
        std::thread::sleep(delay);
    }
}

/// Whether this computer has the login-screen service: the Ubuntu package installs it.
pub fn available() -> bool {
    Path::new(UNIT_FILE).is_file() && Path::new(PACKAGED).is_file()
}

/// Whether the service is turned on.
pub fn enabled() -> bool {
    Command::new("systemctl")
        .args(["is-enabled", "--quiet", UNIT])
        .status()
        .is_ok_and(|s| s.success())
}

/// The certificate the app offers when it pairs for the service.
pub fn certificate() -> Result<Vec<u8>> {
    let cert = std::fs::read(CERTIFICATE)
        .context("The login-screen service has no certificate. Reinstall the Ubuntu package")?;
    tidedesk_input_share::saved_host::check_certificate(&cert)?;
    Ok(cert)
}

/// Asks an administrator to let `host` type at the login screen.
pub fn enable(host: &SavedHost) -> Result<()> {
    let mut child = Command::new("pkexec")
        .args([PACKAGED, "login-enable"])
        .stdin(Stdio::piped())
        .spawn()
        .context("Running pkexec")?;
    child
        .stdin
        .take()
        .context("pkexec input")?
        .write_all(host.encode().as_bytes())?;
    admin_result(child.wait()?.code())
}

/// Asks an administrator to turn the service off and remove the allowed host.
pub fn disable() -> Result<()> {
    admin_result(
        Command::new("pkexec")
            .args([PACKAGED, "login-disable"])
            .status()
            .context("Running pkexec")?
            .code(),
    )
}

fn admin_result(code: Option<i32>) -> Result<()> {
    match code {
        Some(0) => Ok(()),
        Some(126) => bail!("An administrator did not approve the change"),
        Some(code) => bail!("Changing the login-screen service failed ({code})"),
        None => bail!("Changing the login-screen service was interrupted"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_named_subcommands_run_and_they_need_root() {
        assert!(command(&[]).is_none());
        assert!(command(&["--reconnect".into()]).is_none());
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            for name in [
                "login-service",
                "login-identity",
                "login-enable",
                "login-disable",
            ] {
                let e = command(&[name.into()]).unwrap().unwrap_err();
                assert!(e.to_string().contains("administrator"), "{name}");
            }
        }
    }

    #[test]
    fn administrator_answers_are_explained() {
        assert!(admin_result(Some(0)).is_ok());
        assert!(
            admin_result(Some(126))
                .unwrap_err()
                .to_string()
                .contains("did not approve")
        );
        assert!(admin_result(Some(1)).is_err());
        assert!(admin_result(None).is_err());
    }
}
