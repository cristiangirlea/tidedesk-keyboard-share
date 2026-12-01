use crate::remembered::Identity;
use anyhow::{Context, Result, ensure};
use rustls::pki_types::CertificateDer;
use std::io::Write;
use std::{fs, path::Path};

/// The caller must provide an existing, OS-protected enrollment directory.
/// Publish by hard link so concurrent creators and interrupted writes never
/// replace an identity or expose a partially written record.
fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("Enrollment directory missing")?;
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    stage.write_all(bytes)?;
    stage.as_file().sync_all()?;
    fs::hard_link(stage.path(), path)?;
    Ok(())
}

pub fn identity(dir: &Path) -> Result<Identity> {
    let path = dir.join("identity.bin");
    if !path.try_exists()? {
        let generated = rcgen::generate_simple_self_signed(vec!["keyboard.local".into()])?;
        let cert = generated.cert.der();
        let mut data = u32::try_from(cert.len())?.to_be_bytes().to_vec();
        data.extend(cert.as_ref());
        data.extend(generated.key_pair.serialize_der());
        if let Err(err) = publish(&path, &data)
            && !path.try_exists()?
        {
            return Err(err);
        }
    }
    let data = fs::read(path)?;
    let len = u32::from_be_bytes(data.get(..4).context("Invalid identity")?.try_into()?) as usize;
    let (cert, key) = data[4..]
        .split_at_checked(len)
        .context("Invalid identity length")?;
    ensure!(!key.is_empty() && !cert.is_empty(), "Incomplete identity");
    Ok(Identity {
        certificate: cert.to_vec().into(),
        private_key: key.to_vec().into(),
    })
}

/// Provision with the peer certificate delivered by an authenticated channel.
/// Repeating the same enrollment is harmless. Replacement requires revocation.
pub fn enroll(dir: &Path, cert: &[u8]) -> Result<()> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert))?;
    let path = dir.join("peer.der");
    if let Err(err) = publish(&path, cert) {
        if !path.try_exists()? {
            return Err(err);
        }
        ensure!(fs::read(path)? == cert, "A different peer is enrolled");
    }
    Ok(())
}

pub fn peer(dir: &Path) -> Result<CertificateDer<'static>> {
    Ok(fs::read(dir.join("peer.der"))?.into())
}

/// Revoke this enrollment while keeping the local device identity.
pub fn forget(dir: &Path) -> Result<()> {
    match fs::remove_file(dir.join("peer.der")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgetting_survives_reopen_and_keeps_local_identity() {
        let local = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let id = identity(local.path()).unwrap();
        enroll(
            local.path(),
            identity(remote.path()).unwrap().certificate.as_ref(),
        )
        .unwrap();
        forget(local.path()).unwrap();
        forget(local.path()).unwrap();
        assert!(peer(local.path()).is_err());
        assert_eq!(identity(local.path()).unwrap().certificate, id.certificate);
    }

    #[test]
    fn same_identity_survives_concurrent_first_start() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            let readers: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| identity(dir.path()).unwrap().certificate))
                .collect();
            let certs: Vec<_> = readers
                .into_iter()
                .map(|reader| reader.join().unwrap())
                .collect();
            assert!(certs.iter().all(|cert| cert == &certs[0]));
        });
    }

    #[test]
    fn enrollment_rejects_replacement_and_corrupt_identity() {
        let local = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let original = identity(local.path()).unwrap();
        let other = identity(remote.path()).unwrap();
        enroll(local.path(), other.certificate.as_ref()).unwrap();
        enroll(local.path(), other.certificate.as_ref()).unwrap();
        assert!(enroll(local.path(), original.certificate.as_ref()).is_err());
        assert_eq!(peer(local.path()).unwrap(), other.certificate);
        fs::write(local.path().join("identity.bin"), [0; 2]).unwrap();
        assert!(identity(local.path()).is_err());
    }
}
