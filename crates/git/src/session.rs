//! The open project list, restored on the next launch. Stored next to review
//! marks in local app data. Paths only: no review content or secrets.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use store_code_core::AgentAccess;

/// Preferences shared by every project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Color code by language in diffs and the editor.
    pub syntax: bool,
    /// Wrap long lines in the editor.
    pub wrap: bool,
    /// Save edited files after a pause in typing.
    pub auto_save: bool,
    /// Animate the lotus behind Orchestrate.
    pub lotus: bool,
    /// Extra lines Focus shows on each side of a change.
    pub context: u32,
    /// Permissions for new Codex and Claude sessions.
    pub access: AgentAccess,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            syntax: true,
            wrap: false,
            auto_save: true,
            lotus: true,
            context: 10,
            access: AgentAccess::Ask,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Project roots in sidebar order.
    pub projects: Vec<PathBuf>,
    /// Index into `projects` of the project in view.
    pub active: usize,
    /// Open folders in the Folder view, keyed by [`project_key`]. Removed
    /// projects keep theirs so adding one again restores it.
    #[serde(default)]
    pub folders: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub settings: Settings,
}

/// One key per checkout, however Windows spells its path.
pub fn project_key(root: &Path) -> String {
    let path = root.to_string_lossy().replace('\\', "/");
    let path = path.trim_end_matches('/');
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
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

/// Session file beside the encrypted review directory in local app data.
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
    let mut bytes = serde_json::to_vec_pretty(session)?;
    if bytes.len() > MAX_BYTES {
        // Never write a file that the next launch would refuse to read.
        bytes = serde_json::to_vec_pretty(&Session {
            folders: BTreeMap::new(),
            ..session.clone()
        })?;
    }
    file.write_all(&bytes)?;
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
            folders: [(project_key(&keep), vec!["src/lib".to_owned()])].into(),
            settings: Settings {
                syntax: false,
                wrap: true,
                auto_save: false,
                lotus: false,
                context: 40,
                access: AgentAccess::Full,
            },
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
            ..Default::default()
        }
        .existing();
        assert!(fallback.projects.is_empty());
        // Files from before folders and settings existed still load.
        std::fs::write(&path, br#"{"projects":[],"active":0}"#)?;
        assert_eq!(load(&path)?, Some(Session::default()));
        let huge = Session {
            folders: [("a".to_owned(), vec!["x".repeat(MAX_BYTES)])].into(),
            ..Default::default()
        };
        save(&path, &huge)?;
        assert_eq!(load(&path)?, Some(Session::default()));
        #[cfg(windows)]
        assert_eq!(
            project_key(Path::new(r"C:\Work\Repo")),
            project_key(Path::new("c:/work/repo/"))
        );
        std::fs::write(&path, b"{not json")?;
        assert!(load(&path).is_err());
        Ok(())
    }
}
