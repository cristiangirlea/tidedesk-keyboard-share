use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[cfg(test)]
fn directory() -> Result<PathBuf> {
    static D: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    Ok(D.get_or_init(|| tempfile::tempdir().unwrap())
        .path()
        .to_owned())
}
#[cfg(not(test))]
fn directory() -> Result<PathBuf> {
    let base = std::env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    })
    .context("User directory unavailable")?;
    let dir = PathBuf::from(base)
        .join(if cfg!(windows) {
            "TideDesk Keyboard Share"
        } else {
            ".config/tidedesk-keyboard-share"
        })
        .join("GuestNumbers");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}
fn publish(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    match f.persist_noclobber(dir.join(name)) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.error.into()),
    }
}
// This identifier is used only for display; every fresh pairing still requires approval.
pub(super) fn local_id() -> Result<[u8; 32]> {
    use ring::rand::{SecureRandom, SystemRandom};
    let dir = directory()?;
    let path = dir.join("device.id");
    if !path.exists() {
        let mut id = [0; 32];
        SystemRandom::new()
            .fill(&mut id)
            .map_err(|_| anyhow::anyhow!("Random source unavailable"))?;
        publish(&dir, "device.id", &id)?;
    }
    fs::read(path)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid device identifier"))
}
pub fn number_for(key: &[u8], preferred: u32) -> Result<u32> {
    assign(&directory()?, key, preferred)
}
fn assign(dir: &Path, key: &[u8], preferred: u32) -> Result<u32> {
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("allocation.lock"))?;
    lock.lock()?;
    let mut used = std::collections::BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "guest") {
            continue;
        }
        let n = path
            .file_stem()
            .and_then(|v| v.to_str())
            .and_then(|v| v.parse::<u32>().ok())
            .context("Invalid guest number record")?;
        ensure!(n != 0, "Invalid guest number");
        if fs::read(&path)? == key {
            return Ok(n);
        }
        used.insert(n);
    }
    let n = if preferred > 0 && !used.contains(&preferred) {
        preferred
    } else {
        (1..=u32::MAX)
            .find(|i| !used.contains(i))
            .context("Guest identifiers exhausted")?
    };
    publish(dir, &format!("{n}.guest"), key)?;
    Ok(n)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assignments_survive_reordering_and_extend_past_nine() {
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=12 {
            assert_eq!(assign(dir.path(), &[n], 0).unwrap(), u32::from(n));
        }
        for n in (1..=12).rev() {
            assert_eq!(assign(dir.path(), &[n], 1).unwrap(), u32::from(n));
        }
    }
}
