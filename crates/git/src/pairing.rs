//! Encrypted desktop pairing, separate from the project session JSON. Use the
//! same per-user OS protection as review snapshots with a distinct record type.
use crate::{review_store::protect, session};
use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::PathBuf,
};

const TAG: &[u8] = b"STORECode/phone-v1\0";
const LIMIT: u64 = 64 * 1024;

pub struct PairingStore {
    path: PathBuf,
    _lock: File,
}

impl PairingStore {
    pub fn open() -> Result<Self> {
        Self::at(session::default_path()?.with_file_name("phone-v1.bin"))
    }

    fn at(path: PathBuf) -> Result<Self> {
        fs::create_dir_all(path.parent().context("Missing app data folder")?)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.try_lock()
            .context("Another STORE Code window is controlling phone access")?;
        Ok(Self { path, _lock: lock })
    }

    pub fn load(&self) -> Result<Vec<u8>> {
        let mut ciphertext = Vec::new();
        File::open(&self.path)
            .context("No saved iPhone. Choose Pair iPhone first.")?
            .take(LIMIT + 1)
            .read_to_end(&mut ciphertext)?;
        ensure!(ciphertext.len() as u64 <= LIMIT, "Invalid pairing record");
        let clear = protect(&ciphertext, false)?;
        Ok(clear
            .strip_prefix(TAG)
            .context("Wrong pairing record")?
            .to_vec())
    }

    pub fn save(&self, payload: &[u8]) -> Result<()> {
        let encrypted = protect(&[TAG, payload].concat(), true)?;
        ensure!(encrypted.len() as u64 <= LIMIT, "Pairing record too large");
        let mut file = tempfile::NamedTempFile::new_in(
            self.path.parent().context("Missing app data folder")?,
        )?;
        file.write_all(&encrypted)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }

    pub fn forget(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

#[test]
fn pairing_is_encrypted_exclusive_and_revocable() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("phone.bin");
    let store = PairingStore::at(path.clone())?;
    assert!(PairingStore::at(path.clone()).is_err());
    let private = b"test-device-resume-credential";
    store.save(private)?;
    assert!(!fs::read(&path)?
        .windows(private.len())
        .any(|chunk| chunk == private));
    drop(store);
    let reopened = PairingStore::at(path.clone())?;
    assert_eq!(reopened.load()?, private);
    fs::write(path, protect(b"unrelated", true)?)?;
    assert!(reopened.load().is_err());
    reopened.forget()?;
    assert!(reopened.load().is_err());
    Ok(())
}
