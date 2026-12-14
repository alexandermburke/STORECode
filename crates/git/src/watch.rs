//! Native notifications are hints. The caller drains a single dirty bit and
//! refreshes from Git, so bursts and dropped OS events need no event replay.

use crate::Repo;
use anyhow::{Context, Result};
use notify::event::{AccessKind, AccessMode};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct ReviewWatch {
    _watcher: RecommendedWatcher,
}

impl ReviewWatch {
    /// Start on a background thread. Dropping this handle stops observation.
    pub fn start(path: &Path, dirty: Arc<AtomicBool>) -> Result<Self> {
        let repo = Repo::discover(path)?;
        let dirs = repo.git(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ])?;
        let mut lines = dirs.lines();
        let paths = Paths {
            root: repo.root().to_owned(),
            git: lines.next().context("Missing Git directory")?.into(),
            common: lines.next().context("Missing shared Git directory")?.into(),
        };
        let filter = paths.clone();
        let mut watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                if result.as_ref().map_or(true, |event| filter.changed(event)) {
                    dirty.store(true, Ordering::Relaxed);
                }
            },
            Config::default().with_follow_symlinks(false),
        )?;
        watcher.watch(&paths.root, RecursiveMode::Recursive)?;

        // A linked worktree keeps its index and HEAD outside the worktree.
        // The shared repository also owns the branch refs and packed-refs.
        if !paths.git.starts_with(&paths.root) {
            watcher.watch(&paths.git, RecursiveMode::NonRecursive)?;
        }
        if !paths.common.starts_with(&paths.root) {
            if paths.common != paths.git {
                watcher.watch(&paths.common, RecursiveMode::NonRecursive)?;
            }
            let refs = paths.common.join("refs");
            if refs.is_dir() {
                watcher.watch(&refs, RecursiveMode::Recursive)?;
            }
        }
        Ok(Self { _watcher: watcher })
    }
}

#[derive(Clone)]
struct Paths {
    root: PathBuf,
    git: PathBuf,
    common: PathBuf,
}

impl Paths {
    fn changed(&self, event: &Event) -> bool {
        if event.need_rescan() {
            return true;
        }
        if let EventKind::Access(access) = event.kind {
            if access != AccessKind::Close(AccessMode::Write) {
                return false;
            }
        }
        // A move between trees can include both source and destination paths.
        event.paths.is_empty() || event.paths.iter().any(|path| self.relevant(path))
    }

    fn relevant(&self, path: &Path) -> bool {
        if let Ok(name) = path
            .strip_prefix(&self.git)
            .or_else(|_| path.strip_prefix(&self.common))
        {
            return matches!(
                name.to_str(),
                Some("" | "HEAD" | "index" | "packed-refs" | "config" | "store-code-review.json")
            ) || name
                .to_str()
                .is_some_and(|s| s.starts_with("store-code-evidence-") && s.ends_with(".json"))
                || name.starts_with("refs")
                || name.starts_with("reftable")
                || name == Path::new("info/exclude");
        }
        let Ok(name) = path.strip_prefix(&self.root) else {
            return true;
        };
        !name.iter().any(|part| {
            matches!(
                part.to_str(),
                Some("target" | "node_modules" | ".next" | ".agents")
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_git;
    use notify::event::Flag;
    use std::time::{Duration, Instant};

    #[test]
    fn filters_reads_and_noise_but_keeps_git_and_rescan_events() {
        let paths = Paths {
            root: "project".into(),
            git: "project/.git".into(),
            common: "project/.git".into(),
        };
        let event = |name: &str| Event::new(EventKind::Any).add_path(paths.root.join(name));
        for name in [
            "target/debug/app",
            "pkg/node_modules/x",
            ".git/objects/ab/cd",
            ".git/index.lock",
            ".git/logs/HEAD",
        ] {
            assert!(!paths.changed(&event(name)), "{name}");
        }
        for name in [
            "src/main.rs",
            ".git/HEAD",
            ".git/index",
            ".git/packed-refs",
            ".git/refs/heads/main",
        ] {
            assert!(paths.changed(&event(name)), "{name}");
        }
        assert!(paths.changed(&event("target").set_flag(Flag::Rescan)));
        assert!(paths.changed(&event("target/file").add_path("project/src/file".into())));
        assert!(!paths.changed(&Event::new(EventKind::Access(AccessKind::Read))));
    }

    #[test]
    fn observes_edits_and_deletions_across_the_worktree() -> Result<()> {
        let dir = tempfile::tempdir()?;
        run_git(dir.path(), &["init", "-b", "main"])?;
        let src = dir.path().join("src");
        std::fs::create_dir(&src)?;
        let file = dir.path().join("tests/check.txt");
        std::fs::create_dir(file.parent().unwrap())?;
        std::fs::write(&file, "original")?;

        // Separate registrations prevent any duplicate write events from
        // satisfying the deletion check.
        for delete in [false, true] {
            let dirty = Arc::new(AtomicBool::new(false));
            let _watch = ReviewWatch::start(&src, dirty.clone())?;
            if delete {
                std::fs::remove_file(&file)?;
            } else {
                std::fs::write(&file, "modified text")?;
            }
            let start = Instant::now();
            while !dirty.load(Ordering::Relaxed) {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "Missing event, delete={delete}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(())
    }
}
