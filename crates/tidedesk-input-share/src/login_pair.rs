use super::*;
use std::{fs, path::PathBuf};

fn program_files() -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Shell::{CSIDL_PROGRAM_FILES, SHGetFolderPathW};
    let mut path = [0u16; 260];
    let hr = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            std::ptr::null_mut(),
            0,
            path.as_mut_ptr(),
        )
    };
    ensure!(hr == 0, "Program Files unavailable");
    let end = path
        .iter()
        .position(|&c| c == 0)
        .context("Invalid Program Files path")?;
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&path[..end])))
}
pub fn packaged() -> bool {
    let mut length = 0;
    unsafe {
        windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName(
            &mut length,
            std::ptr::null_mut(),
        ) == windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER
    }
}
pub fn helper_dir() -> Result<PathBuf> {
    if packaged() {
        return Ok(std::env::current_exe()?
            .parent()
            .context("Missing package path")?
            .to_owned());
    }
    Ok(program_files()?.join("TideDesk Keyboard Share Login"))
}
pub const SERVICE: &str = "TideDeskKeyboardShareLogin";
pub fn service_key(write: bool) -> Result<winreg::RegKey> {
    use winreg::{RegKey, enums::*};
    let flags = if write {
        KEY_READ | KEY_SET_VALUE
    } else {
        KEY_READ
    };
    Ok(RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
        format!(r"SYSTEM\CurrentControlSet\Services\{SERVICE}"),
        flags,
    )?)
}
// The packaged service registration is replaced on MSIX update. Keep grants in
// an administrator-writable key bound to the Windows-managed installation.
pub fn grant_key(write: bool) -> Result<winreg::RegKey> {
    use winreg::{RegKey, enums::*};
    let instance: String = service_key(false)?.get_value("GrantInstance")?;
    ensure!(
        instance.len() == 64 && instance.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid installation identity"
    );
    let path = format!(r"SYSTEM\CurrentControlSet\Control\TideDeskKeyboardShare\{instance}");
    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    if write {
        Ok(root
            .create_subkey_with_flags(path, KEY_READ | KEY_SET_VALUE)?
            .0)
    } else {
        Ok(root.open_subkey_with_flags(path, KEY_READ)?)
    }
}
pub fn usbip_cli() -> Result<PathBuf> {
    Ok(program_files()?.join("USBip/usbip.exe"))
}
pub fn driver_ready() -> bool {
    use windows_service::{
        service::{ServiceAccess, ServiceState},
        service_manager::{ServiceManager, ServiceManagerAccess},
    };
    usbip_cli().is_ok_and(|p| p.is_file())
        && ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .and_then(|manager| manager.open_service("usbip2_ude", ServiceAccess::QUERY_STATUS))
            .and_then(|svc| svc.query_status())
            .is_ok_and(|s| s.current_state == ServiceState::Running)
}
const USBIP_DRIVER: &str = "usbip2_ude";
// Windows sends SET_CONFIGURATION only after it has read the device descriptors.
pub fn sets_configuration(request_type: u8, request: u8, value: u16) -> bool {
    request_type == 0 && request == 9 && value != 0
}
pub(crate) fn multi_sz(buf: &[u16]) -> Vec<String> {
    buf.split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}
// The worker exits with this code when Windows never configured its device.
pub const WORKER_UNCONFIGURED: i32 = 3;
// Windows configures a healthy device within seconds, also during boot; past this the
// keys typed at the sign-in screen go nowhere, so the controller is restarted.
pub const CONFIGURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(12);
// A controller restart drops every USB/IP device on the machine, so it is rare.
pub const RESET_INTERVAL: std::time::Duration = std::time::Duration::from_secs(600);
// Doubles the wait after each short-lived worker, from 2 s up to 15 s, short enough
// for someone waiting at the sign-in screen; a session that lasted a minute was
// healthy, so the next worker starts at once.
pub fn retry_delay(
    previous: std::time::Duration,
    lived: std::time::Duration,
) -> std::time::Duration {
    use std::time::Duration;
    if lived >= Duration::from_secs(60) {
        Duration::ZERO
    } else {
        (previous * 2).clamp(Duration::from_secs(2), Duration::from_secs(15))
    }
}
pub fn reset_due(since_last: Option<std::time::Duration>) -> bool {
    since_last.is_none_or(|d| d >= RESET_INTERVAL)
}
#[derive(Debug, PartialEq)]
pub struct NextWorker {
    pub delay: std::time::Duration,
    pub reset_controller: bool,
}
/// What the service does after a worker ended or was stopped.
pub fn after_worker(
    code: Option<i32>,
    lived: std::time::Duration,
    previous: std::time::Duration,
    since_reset: Option<std::time::Duration>,
) -> NextWorker {
    NextWorker {
        // An unreachable or busy host ends workers at once; retry more slowly.
        delay: retry_delay(previous, lived),
        reset_controller: code == Some(WORKER_UNCONFIGURED) && reset_due(since_reset),
    }
}
/// Reports that arrive before Windows configured the device. A report carries the
/// whole state, so each one replaces the last of its kind; sending a backlog later
/// would replay stale keys or leave one held.
#[derive(Default)]
pub struct HeldReports(Vec<Vec<u8>>);
impl HeldReports {
    pub fn hold(&mut self, report: &[u8]) {
        let Some(&id) = report.first() else {
            return;
        };
        let mut state = report.to_vec();
        // Mouse report 2: keep the buttons, drop the movement.
        if id == 2 && state.len() > 2 {
            state[2..].fill(0);
        }
        match self.0.iter_mut().find(|h| h[0] == id) {
            Some(held) => *held = state,
            None => self.0.push(state),
        }
    }
    pub fn take(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.0)
    }
}
// Windows polls a device's interrupt endpoint only once it is configured, so
// reports queued before then are dropped instead of ending the session.
pub fn queue_report<T>(
    sent: std::result::Result<(), std::sync::mpsc::TrySendError<T>>,
    configured: bool,
) -> Result<()> {
    match sent {
        Err(std::sync::mpsc::TrySendError::Full(_)) if !configured => Ok(()),
        other => Ok(other.map_err(|e| anyhow::anyhow!("HID receiver unavailable: {e}"))?),
    }
}
fn usbip_controllers() -> Result<Vec<(String, u32)>> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    let filter: Vec<u16> = USBIP_DRIVER.encode_utf16().chain([0]).collect();
    let flags =
        CM_GETIDLIST_FILTER_SERVICE | CM_GETIDLIST_FILTER_PRESENT | CM_GETIDLIST_DONOTGENERATE;
    let mut buf = Vec::new();
    for _ in 0..4 {
        let mut len = 0;
        ensure!(
            unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter.as_ptr(), flags) } == CR_SUCCESS,
            "USB/IP controller list unavailable"
        );
        buf = vec![0u16; len as usize + 1];
        match unsafe { CM_Get_Device_ID_ListW(filter.as_ptr(), buf.as_mut_ptr(), len, flags) } {
            CR_SUCCESS => break,
            CR_BUFFER_SMALL => buf.clear(),
            e => anyhow::bail!("USB/IP controller list unavailable ({e})"),
        }
    }
    ensure!(!buf.is_empty(), "USB/IP controller list kept changing");
    let mut nodes = Vec::new();
    for id in multi_sz(&buf) {
        let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
        let mut node = 0;
        ensure!(
            unsafe { CM_Locate_DevNodeW(&mut node, wide.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
                == CR_SUCCESS,
            "USB/IP controller {id} not found"
        );
        nodes.push((id, node));
    }
    ensure!(!nodes.is_empty(), "No USB/IP controller");
    Ok(nodes)
}
// A device whose descriptors failed to read stays failed on its USB/IP port
// until the emulated controller restarts, even across detach and attach.
pub fn reset_usbip_controller() -> Result<()> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    for (id, node) in usbip_controllers()? {
        let disabled = unsafe { CM_Disable_DevNode(node, CM_DISABLE_UI_NOT_OK) };
        // Enable even after a failed disable, so the controller is never left off.
        let enabled = unsafe { CM_Enable_DevNode(node, 0) };
        ensure!(
            disabled == CR_SUCCESS && enabled == CR_SUCCESS,
            "USB/IP controller {id} restart failed ({disabled}, {enabled})"
        );
    }
    Ok(())
}
// Undo a restart that a terminated service left half done.
pub fn enable_usbip_controllers() -> Result<()> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    for (id, node) in usbip_controllers()? {
        let enabled = unsafe { CM_Enable_DevNode(node, 0) };
        ensure!(
            enabled == CR_SUCCESS,
            "USB/IP controller {id} enable failed ({enabled})"
        );
    }
    Ok(())
}

/// Whether this computer hosts a guest that dials it on its own: a saved listener
/// in the app's folder, or the single record an earlier version kept.
pub fn hosts_sign_in_guests(app_dir: &std::path::Path) -> bool {
    app_dir.join("enrolled-host").is_file()
        || fs::read_dir(app_dir.join("Sign-in guests"))
            .is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.path().is_file())))
}

pub fn guest_certificate() -> Result<Vec<u8>> {
    #[cfg(test)]
    let bytes = enrollment::identity(test_dir())?.certificate.to_vec();
    #[cfg(not(test))]
    let bytes = if packaged() {
        service_key(false)?
            .get_raw_value("BrokerCertificate")?
            .bytes
    } else {
        fs::read(helper_dir()?.join("broker.der"))?
    };
    ensure!(
        (1..=4096).contains(&bytes.len()),
        "Invalid receiver certificate"
    );
    Ok(bytes)
}

#[cfg(test)]
fn test_dir() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

pub fn fingerprint(cert: &[u8]) -> String {
    digest::digest(&digest::SHA256, cert)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn receive_cert(w: &mut quic::Wire) -> Result<Vec<u8>> {
    let n = usize::from(u16::from_be_bytes(read::<2>(w)?));
    ensure!((1..=4096).contains(&n), "Invalid peer certificate length");
    let mut cert = vec![0; n];
    w.read_exact(&mut cert)?;
    RootCertStore::empty().add(CertificateDer::from(cert.as_slice()))?;
    Ok(cert)
}
fn send_cert(w: &mut quic::Wire, cert: &[u8]) -> Result<()> {
    send(w, &u16::try_from(cert.len())?.to_be_bytes())?;
    send(w, cert)
}

// Only called after bilateral approval on the established pairing channel.
pub(super) fn guest(w: &mut quic::Wire, tx: &Sender<Notice>, mode: Mode) -> Result<()> {
    send_cert(w, &guest_certificate()?)?;
    let cert = receive_cert(w)?;
    tx.send(Notice::LoginGuest(cert, w.remote(), mode))?;
    Ok(())
}
pub(super) fn host(w: &mut quic::Wire, tx: &Sender<Notice>, mode: Mode) -> Result<Vec<u8>> {
    let cert = receive_cert(w)?;
    #[cfg(test)]
    let base = test_dir().to_owned();
    #[cfg(not(test))]
    let base =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Local profile unavailable")?);
    let dir = base
        .join("TideDesk Keyboard Share")
        .join("Login peers")
        .join(fingerprint(&cert));
    fs::create_dir_all(&dir)?;
    let id = enrollment::identity(&dir)?;
    enrollment::enroll(&dir, &cert)?;
    send_cert(w, id.certificate.as_ref())?;
    let route = UdpSocket::bind("0.0.0.0:0")?;
    route.connect(w.remote())?;
    tx.send(Notice::LoginHost(
        dir,
        SocketAddr::new(route.local_addr()?.ip(), w.local_port()?),
        mode,
    ))?;
    Ok(cert)
}
