//! The open project list, restored on the next launch. Stored next to review
//! marks in local app data. Paths only: no review content or secrets.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Project roots in sidebar order.
    pub projects: Vec<PathBuf>,
    /// Index into `projects` of the project in view.
    pub active: usize,
}

const MAX_BYTES: usize = 256 * 1024;

impl Session {
    /// Keep folders that still exist. Clamp the active index to what remains.
    pub fn existing(mut self) -> Self {
        let active = self.projects.get(self.active).cloned();
        self.projects.retain(|p| p.is_dir());
        self.active = active
            .and_then(|a| self.projects.iter().position(|p| *p == a))
            .unwrap_or(0);
        self
    }
}

/// `%LOCALAPPDATA%\STORECode\session-v1.json`.
pub fn default_path() -> Result<PathBuf> {
    Ok(crate::review_store::directory()?
        .parent()
        .context("Invalid app data directory")?
        .join("session-v1.json"))
}

/// A missing file is an empty session. A damaged one is an error.
pub fn load(path: &Path) -> Result<Option<Session>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("Could not read the last session"),
    };
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "Last session file is too large");
    Ok(Some(
        serde_json::from_slice(&bytes).context("Last session file is damaged")?,
    ))
}

/// Replace the file in one step so a crash never leaves half a session.
pub fn save(path: &Path, session: &Session) -> Result<()> {
    let dir = path.parent().context("Invalid session path")?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&serde_json::to_vec_pretty(session)?)?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_drops_missing_folders() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nested").join("session-v1.json");
        assert_eq!(load(&path)?, None);
        let keep = dir.path().join("keep");
        std::fs::create_dir(&keep)?;
        let gone = dir.path().join("gone");
        let session = Session {
            projects: vec![gone.clone(), keep.clone()],
            active: 1,
        };
        save(&path, &session)?;
        save(&path, &session)?;
        let loaded = load(&path)?.unwrap();
        assert_eq!(loaded, session);
        let kept = loaded.existing();
        assert_eq!(kept.projects, vec![keep]);
        assert_eq!(kept.active, 0);
        let fallback = Session {
            projects: vec![gone],
            active: 0,
        }
        .existing();
        assert!(fallback.projects.is_empty());
        std::fs::write(&path, b"{not json")?;
        assert!(load(&path).is_err());
        Ok(())
    }
}
