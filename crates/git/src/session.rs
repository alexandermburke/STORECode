//! Restore projects and settings from local app data. Keep review contents and secrets out.
use crate::topics::Topic;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use store_code_core::AgentSettings;

/// Last choices for new sessions. Open terminal IDs belong to the live dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamRoster {
    pub lead_claude: bool,
    pub codex: usize,
    pub claude: usize,
    /// Start from open agents instead of new sessions.
    pub open_agents: bool,
}

impl Default for TeamRoster {
    fn default() -> Self {
        Self {
            lead_claude: false,
            codex: 0,
            claude: 1,
            open_agents: false,
        }
    }
}

impl TeamRoster {
    pub const MAX_WORKERS: usize = 4;

    pub fn adjust(&mut self, claude: bool, add: bool) {
        let total = self.codex + self.claude;
        let count = if claude {
            &mut self.claude
        } else {
            &mut self.codex
        };
        if add && total < Self::MAX_WORKERS {
            *count += 1;
        } else if !add {
            *count = count.saturating_sub(1);
        }
    }
}

/// Shared project settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Highlight syntax in diffs and the editor.
    pub syntax: bool,
    /// Wrap long editor lines.
    pub wrap: bool,
    /// Save when typing pauses.
    pub auto_save: bool,
    /// Animate the Orchestrate lotus.
    pub lotus: bool,
    /// Lines of context on each side in Focus.
    pub context: u32,
    /// Keep the original top-level access field in existing session files.
    #[serde(flatten)]
    pub agents: AgentSettings,
    /// One warning across all projects.
    pub team_usage_acknowledged: bool,
    pub team: TeamRoster,
    /// None keeps the automatic shortlist.
    pub focus_topics: Option<BTreeSet<Topic>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            syntax: true,
            wrap: false,
            auto_save: true,
            lotus: true,
            context: 10,
            agents: AgentSettings::default(),
            team_usage_acknowledged: false,
            team: TeamRoster::default(),
            focus_topics: None,
        }
    }
}

/// View choices to restore on the next launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Sort the review queue by priority.
    pub by_priority: bool,
    /// Since review instead of All changes.
    pub since: bool,
    /// Focus instead of Continuous.
    pub focused: bool,
    /// Show the projects sidebar.
    pub sidebar: bool,
    /// Sidebar width in pixels. `None` follows the window.
    pub side_width: Option<u32>,
    /// Terminal panel height in pixels. `None` keeps the default.
    pub dock_height: Option<u32>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            by_priority: false,
            since: true,
            focused: true,
            sidebar: true,
            side_width: None,
            dock_height: None,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Project paths in sidebar order.
    pub projects: Vec<PathBuf>,
    /// Active index in `projects`.
    pub active: usize,
    /// Save open folders by [`project_key`] even after removal so they reopen when added back.
    #[serde(default)]
    pub folders: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub layout: Layout,
}

/// Keep one key per checkout across Windows path variants.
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
    /// Drop missing folders and clamp the active index.
    pub fn existing(mut self) -> Self {
        let active = self.projects.get(self.active).cloned();
        self.projects.retain(|p| p.is_dir());
        self.active = active
            .and_then(|a| self.projects.iter().position(|p| *p == a))
            .unwrap_or(0);
        self
    }
}

/// Local session file next to encrypted reviews.
pub fn default_path() -> Result<PathBuf> {
    Ok(crate::review_store::directory()?
        .parent()
        .context("Invalid app data directory")?
        .join("session-v1.json"))
}

/// Start empty if missing. Report corruption.
pub fn load(path: &Path) -> Result<Option<Session>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("Could not read the last session"),
    };
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "Last session file is too large");
    let mut session: Session =
        serde_json::from_slice(&bytes).context("Last session file is damaged")?;
    let team = &mut session.settings.team;
    // A hand-edited session must never launch an oversized team.
    if team.codex.saturating_add(team.claude) > TeamRoster::MAX_WORKERS {
        *team = TeamRoster::default();
    }
    Ok(Some(session))
}

/// Replace atomically so a crash can't leave a partial session.
pub fn save(path: &Path, session: &Session) -> Result<()> {
    let dir = path.parent().context("Invalid session path")?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    let mut bytes = serde_json::to_vec_pretty(session)?;
    if bytes.len() > MAX_BYTES {
        // Only save what we can load next time.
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
    fn old_permissions_survive_model_settings_upgrade() {
        let settings: Settings = serde_json::from_str(r#"{"access":"approve_for_me"}"#).unwrap();
        assert_eq!(
            settings.agents.access,
            store_code_core::AgentAccess::ApproveForMe
        );
        assert_eq!(settings.agents.codex, Default::default());
        assert_eq!(settings.agents.claude, Default::default());
    }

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
                agents: AgentSettings {
                    access: store_code_core::AgentAccess::Full,
                    codex: store_code_core::ModelSettings {
                        model: "example".into(),
                        ..Default::default()
                    },
                    claude: store_code_core::ModelSettings {
                        effort: "high".into(),
                        ..Default::default()
                    },
                },
                team_usage_acknowledged: true,
                team: TeamRoster {
                    lead_claude: true,
                    codex: 2,
                    claude: 1,
                    open_agents: true,
                },
                focus_topics: Some(BTreeSet::from([Topic::Ui, Topic::Math])),
            },
            layout: Layout {
                by_priority: true,
                since: false,
                focused: false,
                sidebar: false,
                side_width: Some(260),
                dock_height: Some(410),
            },
        };
        save(&path, &session)?;
        save(&path, &session)?;
        let loaded = load(&path)?.unwrap();
        assert_eq!(loaded, session);
        let kept = loaded.existing();
        assert!(kept.settings.team_usage_acknowledged);
        assert_eq!(kept.projects, vec![keep]);
        assert_eq!(kept.active, 0);
        let fallback = Session {
            projects: vec![gone],
            ..Default::default()
        }
        .existing();
        assert!(fallback.projects.is_empty());
        // Older sessions lack folders and settings.
        std::fs::write(&path, br#"{"projects":[],"active":0}"#)?;
        assert_eq!(load(&path)?, Some(Session::default()));
        std::fs::write(
            &path,
            br#"{"projects":[],"active":0,"settings":{"wrap":false}}"#,
        )?;
        let legacy = load(&path)?.unwrap();
        assert!(!legacy.settings.team_usage_acknowledged);
        assert_eq!(legacy.settings.team, TeamRoster::default());
        assert_eq!(legacy.settings.focus_topics, None);
        assert!(!legacy.settings.wrap);
        // Older sessions open in Focus, Since review, with the sidebar shown.
        assert_eq!(legacy.layout, Layout::default());
        assert!(legacy.layout.since && legacy.layout.focused && legacy.layout.sidebar);
        std::fs::write(
            &path,
            br#"{"projects":[],"active":0,"layout":{"by_priority":true}}"#,
        )?;
        let partial = load(&path)?.unwrap();
        assert!(partial.layout.by_priority && partial.layout.since);
        assert_eq!(partial.layout.dock_height, None);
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

    #[test]
    fn oversized_team_does_not_discard_other_settings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.json");
        let mut session = Session::default();
        session.settings.wrap = true;
        session.settings.team.codex = usize::MAX;
        save(&path, &session)?;
        let restored = load(&path)?.unwrap();
        assert!(restored.settings.wrap);
        assert_eq!(restored.settings.team, TeamRoster::default());
        Ok(())
    }
}
