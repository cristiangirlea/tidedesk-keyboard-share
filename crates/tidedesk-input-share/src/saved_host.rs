//! The certificate swap that lets a paired guest dial its host again on its own,
//! and the record a Ubuntu or Mac guest keeps of that host. The swap runs only
//! after both people approved the pairing code, on the channel the code bound.
use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

const HEADER: &str = "tidedesk-saved-host 1";
const MAX_CERT: usize = 4096;

pub fn fingerprint(cert: &[u8]) -> String {
    digest::digest(&digest::SHA256, cert)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn receive_cert(w: &mut impl Read) -> Result<Vec<u8>> {
    let n = usize::from(u16::from_be_bytes(read::<2>(w)?));
    ensure!(
        (1..=MAX_CERT).contains(&n),
        "Invalid peer certificate length"
    );
    let mut cert = vec![0; n];
    w.read_exact(&mut cert)?;
    valid_cert(&cert)?;
    Ok(cert)
}
pub(crate) fn send_cert(w: &mut impl Write, cert: &[u8]) -> Result<()> {
    send(w, &u16::try_from(cert.len())?.to_be_bytes())?;
    send(w, cert)
}
pub fn check_certificate(cert: &[u8]) -> Result<()> {
    valid_cert(cert)
}
fn valid_cert(cert: &[u8]) -> Result<()> {
    ensure!((1..=MAX_CERT).contains(&cert.len()), "Invalid certificate");
    RootCertStore::empty().add(CertificateDer::from(cert))?;
    Ok(())
}

/// A host this guest may dial without a new pairing: its pinned certificate, the
/// address it was paired at, the devices approved for it and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedHost {
    pub cert: Vec<u8>,
    pub addr: SocketAddr,
    pub mode: Mode,
    pub name: String,
}

fn valid_name(name: &str) -> bool {
    name.len() <= 63
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " -_.()".contains(c))
}

impl SavedHost {
    pub fn new(cert: Vec<u8>, addr: SocketAddr, mode: Mode, name: &str) -> Result<Self> {
        let name: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || " -_.()".contains(*c))
            .take(63)
            .collect();
        let saved = Self {
            cert,
            addr,
            mode,
            name,
        };
        saved.check()?;
        Ok(saved)
    }
    fn check(&self) -> Result<()> {
        valid_cert(&self.cert)?;
        ensure!(
            matches!(self.addr, SocketAddr::V4(a) if private(*a.ip()) && a.port() != 0),
            "Saved host is not on the local network"
        );
        ensure!((1..=3).contains(&self.mode.0), "Invalid device selection");
        ensure!(valid_name(&self.name), "Invalid host name");
        Ok(())
    }
    pub fn encode(&self) -> String {
        let cert: String = self.cert.iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "{HEADER}\naddr={}\nmode={}\nname={}\ncert={cert}\n",
            self.addr, self.mode.0, self.name
        )
    }
    pub fn decode(text: &str) -> Result<Self> {
        let mut lines = text.lines();
        ensure!(lines.next() == Some(HEADER), "Unknown saved host format");
        let mut field = |key: &str| -> Result<&str> {
            lines
                .next()
                .and_then(|l| l.strip_prefix(key)?.strip_prefix('='))
                .with_context(|| format!("Saved host has no {key}"))
        };
        let addr = field("addr")?.parse()?;
        let mode = Mode(field("mode")?.parse()?);
        let name = field("name")?.to_owned();
        let hex = field("cert")?;
        ensure!(
            hex.len() % 2 == 0 && hex.len() <= MAX_CERT * 2,
            "Invalid saved certificate"
        );
        let cert = (0..hex.len())
            .step_by(2)
            .map(|i| {
                let pair = hex.get(i..i + 2).context("Invalid saved certificate")?;
                Ok(u8::from_str_radix(pair, 16)?)
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(lines.next().is_none(), "Unexpected saved host data");
        let saved = Self {
            cert,
            addr,
            mode,
            name,
        };
        saved.check()?;
        Ok(saved)
    }
}

/// The folder that holds this guest's own identity and its saved host. Only the
/// signed-in user can read it.
pub struct GuestStore(PathBuf);

impl GuestStore {
    pub fn at(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(dir))
    }
    /// The signed-in user's store: `~/.local/share` on Ubuntu, Application Support on a Mac.
    #[cfg(unix)]
    pub fn user() -> Result<Self> {
        #[cfg(test)]
        return Self::at(test_dir().join("guest"));
        #[cfg(not(test))]
        {
            let home = PathBuf::from(std::env::var_os("HOME").context("Home folder unavailable")?);
            #[cfg(target_os = "macos")]
            let dir = home.join("Library/Application Support/TideDesk Keyboard Share/Guest");
            #[cfg(not(target_os = "macos"))]
            let dir = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".local/share"))
                .join("tidedesk-keyboard-share/guest");
            Self::at(dir)
        }
    }
    pub fn dir(&self) -> &Path {
        &self.0
    }
    pub fn identity(&self) -> Result<remembered::Identity> {
        enrollment::identity(&self.0)
    }
    fn host_file(&self) -> PathBuf {
        self.0.join("host.txt")
    }
    /// A new pairing replaces the saved host.
    pub fn save(&self, host: &SavedHost) -> Result<()> {
        host.check()?;
        let mut stage = tempfile::NamedTempFile::new_in(&self.0)?;
        stage.write_all(host.encode().as_bytes())?;
        stage.as_file().sync_all()?;
        stage.persist(self.host_file())?;
        Ok(())
    }
    pub fn load(&self) -> Result<Option<SavedHost>> {
        match fs::read_to_string(self.host_file()) {
            Ok(text) => Ok(Some(SavedHost::decode(&text)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    /// Revokes the saved host on this guest. The host forgets the guest on its own side.
    pub fn forget(&self) -> Result<()> {
        match fs::remove_file(self.host_file()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
pub(crate) fn test_dir() -> &'static Path {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

/// The identity behind [offered_certificate] in tests.
#[cfg(test)]
pub(crate) fn offered_identity() -> Result<remembered::Identity> {
    #[cfg(windows)]
    return enrollment::identity(test_dir());
    #[cfg(unix)]
    return GuestStore::user()?.identity();
}

/// The certificate this guest offers in the swap, if it has one.
pub(crate) fn offered_certificate() -> Result<Vec<u8>> {
    #[cfg(windows)]
    return login_pair::guest_certificate();
    #[cfg(unix)]
    return Ok(GuestStore::user()?.identity()?.certificate.to_vec());
    #[allow(unreachable_code)]
    {
        bail!("No guest identity on this system")
    }
}

// Only called after bilateral approval on the established pairing channel.
pub(crate) fn guest(
    w: &mut quic::Wire,
    offer: &[u8],
    tx: &Sender<Notice>,
    mode: Mode,
) -> Result<()> {
    send_cert(w, offer)?;
    let cert = receive_cert(w)?;
    tx.send(Notice::LoginGuest(cert, w.remote(), mode))?;
    Ok(())
}

fn host_base() -> Result<PathBuf> {
    #[cfg(test)]
    return Ok(test_dir().join("host"));
    #[cfg(all(windows, not(test)))]
    return Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA").context("Local profile unavailable")?,
    )
    .join("TideDesk Keyboard Share"));
    #[allow(unreachable_code)]
    {
        bail!("Only a Windows host keeps guests that dial it")
    }
}

/// Pins the guest's certificate in its own folder, answers with this host's
/// identity for that guest and reports where the guest can find this host.
pub(crate) fn host(w: &mut quic::Wire, tx: &Sender<Notice>, mode: Mode) -> Result<Vec<u8>> {
    let cert = receive_cert(w)?;
    let dir = host_base()?.join("Login peers").join(fingerprint(&cert));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cert() -> Vec<u8> {
        rcgen::generate_simple_self_signed(vec!["keyboard.local".into()])
            .unwrap()
            .cert
            .der()
            .to_vec()
    }
    fn host() -> SavedHost {
        SavedHost::new(
            cert(),
            "192.168.0.20:48373".parse().unwrap(),
            Mode(3),
            "DESK-1",
        )
        .unwrap()
    }

    #[test]
    fn saved_host_round_trips_and_rejects_bad_records() {
        let h = host();
        assert_eq!(SavedHost::decode(&h.encode()).unwrap(), h);
        let text = h.encode();
        for bad in [
            text.replace(HEADER, "tidedesk-saved-host 9"),
            text.replace("192.168.0.20", "8.8.8.8"),
            text.replace(":48373", ":0"),
            text.replace("mode=3", "mode=4"),
            text.replace("mode=3", "mode=0"),
            text.replace("name=DESK-1", "name=a\u{7}b"),
            text.replace("cert=", "cert=0"),
            text.replace("cert=", "cert=zz"),
            format!("{text}extra=1\n"),
            text.lines().take(3).collect::<Vec<_>>().join("\n"),
        ] {
            assert!(SavedHost::decode(&bad).is_err(), "{bad}");
        }
        let junk = SavedHost::new(vec![1, 2, 3], h.addr, Mode(3), "x");
        assert!(junk.is_err(), "a certificate that does not parse");
        let v6 = SavedHost::new(cert(), "[fe80::1]:48372".parse().unwrap(), Mode(1), "x");
        assert!(v6.is_err());
    }

    #[test]
    fn names_from_the_wire_are_cleaned() {
        let h = SavedHost::new(
            cert(),
            "10.0.0.2:48372".parse().unwrap(),
            Mode(1),
            "PC\nevil=1",
        )
        .unwrap();
        assert_eq!(h.name, "PCevil1");
        assert_eq!(SavedHost::decode(&h.encode()).unwrap(), h);
    }

    #[test]
    fn store_keeps_one_host_and_forgets_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = GuestStore::at(dir.path().join("guest")).unwrap();
        assert_eq!(store.load().unwrap(), None);
        let (first, second) = (host(), host());
        store.save(&first).unwrap();
        store.save(&second).unwrap();
        assert_eq!(store.load().unwrap(), Some(second));
        let id = store.identity().unwrap();
        store.forget().unwrap();
        store.forget().unwrap();
        assert_eq!(store.load().unwrap(), None);
        assert_eq!(store.identity().unwrap().certificate, id.certificate);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(store.dir()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn corrupt_saved_host_is_an_error_not_a_host() {
        let dir = tempfile::tempdir().unwrap();
        let store = GuestStore::at(dir.path()).unwrap();
        fs::write(store.host_file(), "tidedesk-saved-host 1\naddr=junk\n").unwrap();
        assert!(store.load().is_err());
    }
}
