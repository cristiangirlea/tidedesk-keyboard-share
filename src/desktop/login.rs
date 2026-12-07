use super::*;
use anyhow::{Context, ensure};
use std::{fs, net::SocketAddr, path::PathBuf};
use windows_sys::Win32::{System::Threading::*, UI::Shell::*};
pub(super) const ALLOW: i32 = 124;
pub(super) const APPLY: i32 = 125;
pub(super) struct Grant {
    pub cert: Vec<u8>,
    pub addr: SocketAddr,
    pub mode: Mode,
}
fn record() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("User profile unavailable")?)
            .join("TideDesk Keyboard Share")
            .join("sign-in-host"),
    )
}
impl Grant {
    pub fn save(&self) -> Result<()> {
        self.save_to(&record()?)
    }
    pub fn load() -> Result<Self> {
        Self::load_from(&record()?)
    }
    fn save_to(&self, path: &std::path::Path) -> Result<()> {
        use std::io::Write;
        let dir = path.parent().context("Invalid record path")?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        writeln!(tmp, "{} {}", self.addr, self.mode.0)?;
        tmp.write_all(&self.cert)?;
        tmp.persist(path)?;
        Ok(())
    }
    fn load_from(path: &std::path::Path) -> Result<Self> {
        let b = fs::read(path)?;
        let i = b.iter().position(|&c| c == 10).context("Invalid host")?;
        let (addr, mode) = std::str::from_utf8(&b[..i])?
            .split_once(' ')
            .context("Invalid host")?;
        Ok(Self {
            cert: b[i + 1..].to_vec(),
            addr: addr.parse()?,
            mode: Mode(mode.parse()?),
        })
    }
}
/// The authorization the sign-in receiver uses now: "address mode certificate".
fn current() -> Option<String> {
    let line = if network::login_pair::packaged() {
        network::login_pair::grant_key(false)
            .and_then(|k| Ok(k.get_value::<String, _>("AllowedHost")?))
            .ok()?
    } else {
        fs::read_to_string(network::login_pair::helper_dir().ok()?.join("enabled.txt")).ok()?
    };
    Some(line.split_whitespace().collect::<Vec<_>>().join(" "))
}
fn enabled() -> bool {
    current().is_some()
}
impl Grant {
    fn authorization(&self) -> String {
        let cert: String = self.cert.iter().map(|c| format!("{c:02x}")).collect();
        format!("{} {} {}", self.addr, self.mode.0, cert)
    }
}
/// Address, devices and host fingerprint of an authorization line. The service
/// stores the certificate; the standalone installer stores its fingerprint.
fn comparable(line: &str) -> Option<(String, u8, String)> {
    let fields: Vec<_> = line.split_whitespace().collect();
    let [addr, mode, host] = fields[..] else {
        return None;
    };
    ensure_hex(host)?;
    let fingerprint = if host.len() == 64 {
        host.to_ascii_lowercase()
    } else {
        let cert: Vec<u8> = (0..host.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&host[i..i + 2], 16))
            .collect::<Result<_, _>>()
            .ok()?;
        network::login_pair::fingerprint(&cert)
    };
    Some((addr.to_owned(), mode.parse().ok()?, fingerprint))
}
fn ensure_hex(s: &str) -> Option<()> {
    (s.len().is_multiple_of(2) && !s.is_empty() && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .then_some(())
}
/// Says so when sign-in still uses an older pairing's devices or host.
pub(super) fn outdated(app: &App) -> Option<String> {
    // Without the receiver Apply is disabled, so never ask for it.
    receiver()?;
    let (now, g) = (current()?, app.login_guest.as_ref()?);
    stale(&now, &g.authorization())
}
/// Whether Apply would change nothing: the same address, devices and host.
fn applied(app: &App) -> bool {
    same(
        current().as_deref(),
        app.login_guest
            .as_ref()
            .map(Grant::authorization)
            .as_deref(),
    )
}
fn same(now: Option<&str>, wanted: Option<&str>) -> bool {
    match (now, wanted) {
        (Some(now), Some(wanted)) => {
            comparable(now).is_some_and(|now| Some(now) == comparable(wanted))
        }
        (now, None) => now.is_some(),
        (None, Some(_)) => false,
    }
}
/// The note leaves the address out: the guest finds its pinned host when the
/// address changes, so only other devices or another host need a new approval.
fn stale(now: &str, wanted: &str) -> Option<String> {
    let trust = |(_, mode, host): (String, u8, String)| (mode, host);
    let (now, wanted) = (comparable(now).map(trust), comparable(wanted).map(trust)?);
    (now.as_ref() != Some(&wanted)).then(|| match now {
        Some((old, _)) if old != wanted.0 => format!(
            "Windows sign-in still allows the {}. Choose Apply sign-in setting to allow the {} instead.",
            Mode(old).label(),
            Mode(wanted.0).label()
        ),
        _ => "Windows sign-in uses an earlier pairing. Choose Apply sign-in setting to update it."
            .into(),
    })
}
// The driver release this app was tested with, shipped beside the app in the package.
const DRIVER_INSTALLER: &str = "USBip-0.9.8.1-x64.exe";
const DRIVER_PAGE: &str = "https://github.com/vadimgrn/usbip-win2/releases/tag/v.0.9.8.1";
fn offer_driver(app: &App) {
    let installer = network::login_pair::helper_dir()
        .map(|d| d.join(DRIVER_INSTALLER))
        .ok()
        .filter(|p| p.is_file());
    let (text, verb, target) = match &installer {
        Some(path) => (
            "Using this keyboard at Windows sign-in needs the free USBip-win2 driver, \
             which is included with Keyboard Share.\n\nInstall it now? Windows will ask \
             for administrator approval. Restart if the installer asks, then apply again.",
            "runas",
            path.to_string_lossy().into_owned(),
        ),
        None => (
            "Using this keyboard at Windows sign-in needs the free USBip-win2 driver.\n\n\
             Open its download page? Download USBip-0.9.8.1-x64.exe, run it, and restart \
             if it asks. Then return here and apply again.",
            "open",
            DRIVER_PAGE.to_owned(),
        ),
    };
    unsafe {
        let answer = MessageBoxW(
            app.hwnd,
            wide(text).as_ptr(),
            wide("USBip driver needed").as_ptr(),
            MB_YESNO | MB_ICONINFORMATION,
        );
        if answer == IDYES {
            ShellExecuteW(
                app.hwnd,
                wide(verb).as_ptr(),
                wide(&target).as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
}
pub(super) const ALLOW_LABEL: &str = "Allow paired host at Windows sign-in";
const MISSING_LABEL: &str = "Sign-in access needs the installer from the website";
// The MSI and the Store package do not install the sign-in service, so its absence must not reach Apply.
fn receiver_in(dir: &std::path::Path) -> Option<PathBuf> {
    Some(dir.join("LoginReceiver.exe")).filter(|p| p.is_file())
}
fn receiver() -> Option<PathBuf> {
    receiver_in(&network::login_pair::helper_dir().ok()?)
}
pub(super) fn refresh(app: &App) {
    if app.login_change.is_some() {
        app.enabled(ALLOW, false);
        app.enabled(APPLY, false);
        return;
    }
    if receiver().is_none() {
        app.text(ALLOW, MISSING_LABEL);
        app.enabled(ALLOW, false);
        app.enabled(APPLY, false);
        unsafe {
            SendDlgItemMessageW(app.hwnd, ALLOW, BM_SETCHECK, 0, 0);
        }
        return;
    }
    app.text(ALLOW, ALLOW_LABEL);
    let on = enabled();
    app.enabled(ALLOW, on || app.login_guest.is_some());
    app.enabled(APPLY, on || app.login_guest.is_some());
    unsafe {
        SendDlgItemMessageW(app.hwnd, ALLOW, BM_SETCHECK, on as usize, 0);
    }
}
pub(super) fn apply(app: &mut App) -> Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    if app.login_change.is_some() {
        return Ok(());
    }
    let path = receiver().context(MISSING_LABEL)?;
    let on = unsafe { SendDlgItemMessageW(app.hwnd, ALLOW, BM_GETCHECK, 0, 0) } != 0;
    // A newer pairing changes the devices, host or address, so compare all of it.
    if on == enabled() && (!on || applied(app)) {
        // Say so, so an unchanged Apply is never mistaken for a saved change.
        app.text(
            STATUS,
            if on {
                "Access at Windows sign-in is already enabled."
            } else {
                "Access at Windows sign-in is off. Tick the box above to allow the paired host."
            },
        );
        return Ok(());
    }
    let args = if on {
        if !network::login_pair::driver_ready() {
            // Keep the box ticked, so Apply after installing the driver enables access.
            offer_driver(app);
            anyhow::bail!("Install the USBip driver, restart if it asks, then apply again.");
        }
        let g = app
            .login_guest
            .as_ref()
            .context("Pair with the host first")?;
        ensure!(
            (1..=4096).contains(&g.cert.len()) && (1..=3).contains(&g.mode.0),
            "Invalid saved host"
        );
        if unsafe {
            MessageBoxW(
                app.hwnd,
                wide(&format!(
                    "Allow {} from {} at Windows sign-in?\n\nHost fingerprint: {}",
                    g.mode.label(),
                    g.addr,
                    network::login_pair::fingerprint(&g.cert)
                ))
                .as_ptr(),
                wide("Allow paired host").as_ptr(),
                MB_YESNO | MB_DEFBUTTON2,
            )
        } != IDYES
        {
            refresh(app);
            return Ok(());
        }
        format!("enable {}", g.authorization())
    } else {
        "disable".into()
    };
    let file = wide(path.to_str().context("Invalid receiver path")?);
    let verb = wide("runas");
    let args = wide(&args);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.hwnd = app.hwnd;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            let e = std::io::Error::last_os_error();
            refresh(app);
            return Err(e.into());
        }
        app.login_change = Some((OwnedHandle::from_raw_handle(info.hProcess), on));
    }
    refresh(app);
    app.text(STATUS, "Applying the Windows sign-in setting…");
    Ok(())
}

// The startup task only runs at sign-in, so the first grant starts the desktop agent here.
fn start_agent() {
    if let Some(path) = receiver() {
        let _ = std::process::Command::new(path).spawn();
    }
}
pub(super) fn poll(app: &mut App) {
    use std::os::windows::io::AsRawHandle;
    let Some((handle, on)) = app.login_change.as_ref() else {
        return;
    };
    let mut code = 1;
    unsafe {
        if WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_TIMEOUT {
            return;
        }
        GetExitCodeProcess(handle.as_raw_handle(), &mut code);
    }
    let on = *on;
    app.login_change = None;
    if on && code == 0 && enabled() && network::login_pair::packaged() {
        start_agent();
    }
    refresh(app);
    app.text(
        STATUS,
        if code != 0 || enabled() != on {
            "Windows could not apply the sign-in setting."
        } else if on {
            "Access at Windows sign-in is enabled."
        } else {
            "Access at Windows sign-in is off."
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grant(mode: u8) -> Grant {
        Grant {
            cert: vec![0x30, 0x82, 0x01, 0x0a],
            addr: "192.0.2.10:48372".parse().unwrap(),
            mode: Mode(mode),
        }
    }
    #[test]
    fn service_and_installer_authorizations_compare_by_fingerprint() {
        let wanted = grant(3).authorization();
        assert_eq!(stale(&wanted, &wanted), None);
        // The standalone installer saves the uppercase fingerprint instead of the certificate.
        let fp = network::login_pair::fingerprint(&grant(3).cert).to_uppercase();
        assert_eq!(stale(&format!("192.0.2.10:48372 3 {fp}"), &wanted), None);
        let fewer = stale(&grant(1).authorization(), &wanted).unwrap();
        assert!(fewer.contains("allows the keyboard.") && fewer.contains("keyboard and mouse"));
        // A host with a new address needs no new approval; another host does.
        assert_eq!(stale("192.0.2.55:48373 3 3082010a", &wanted), None);
        let other = stale("192.0.2.10:48372 3 3082010b", &wanted).unwrap();
        assert!(other.contains("earlier pairing"));
        assert!(stale("garbage", &wanted).is_some());
        assert!(comparable("192.0.2.10:48372 3 +f").is_none());
        // Apply still writes a new address, though the note does not ask for it.
        assert!(same(Some(&wanted), Some(&wanted)));
        assert!(same(
            Some(&format!("192.0.2.10:48372 3 {fp}")),
            Some(&wanted)
        ));
        assert!(!same(Some("192.0.2.55:48373 3 3082010a"), Some(&wanted)));
        assert!(!same(Some(&grant(1).authorization()), Some(&wanted)));
        assert!(!same(None, Some(&wanted)));
        assert!(same(Some(&wanted), None) && !same(None, None));
    }
    #[test]
    fn sign_in_needs_the_installed_receiver() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(receiver_in(dir.path()), None);
        std::fs::create_dir(dir.path().join("LoginReceiver.exe")).unwrap();
        assert_eq!(
            receiver_in(dir.path()),
            None,
            "a folder is not the receiver"
        );
        std::fs::remove_dir(dir.path().join("LoginReceiver.exe")).unwrap();
        std::fs::write(dir.path().join("LoginReceiver.exe"), b"").unwrap();
        assert_eq!(
            receiver_in(dir.path()),
            Some(dir.path().join("LoginReceiver.exe"))
        );
    }
    #[test]
    fn saved_pairing_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sign-in-host");
        grant(3).save_to(&path).unwrap();
        let back = Grant::load_from(&path).unwrap();
        assert_eq!(back.authorization(), grant(3).authorization());
    }
    #[test]
    fn worker_reads_the_authorization_it_is_given() {
        let line = grant(2).authorization();
        let fields: Vec<_> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[2], "3082010a");
    }
}
