//! Snapshot the whole review away from the UI thread. A commit by the agent
//! must never move the reviewer's starting point.
use crate::{
    diff::{unified, DiffLine},
    guidance::Guide,
    plan::{build_steps, Step},
    Repo,
};
use anyhow::Result;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use store_code_core::review::{ReviewFile, ReviewSession, ReviewStatus};

#[derive(Default, Clone)]
pub struct Changeset {
    guide: Guide,
    pub guide_error: Option<String>,
    pub base: String,
    pub branch: String,
    pub root: PathBuf,
    pub unchanged: Arc<Vec<String>>,
    session: ReviewSession,
    diffs: HashMap<String, Arc<Comparisons>>,
}

struct Comparisons {
    full: FileDiff,
    since: Option<FileDiff>,
}

pub struct FileDiff {
    pub blocks: Vec<Step>,
    pub lines: Vec<DiffLine>,
    pub hunk_rows: Vec<usize>,
    pub kind: &'static str,
    pub added: usize,
    pub removed: usize,
    pub note: Option<String>,
    pub widest: (usize, usize),
}

impl FileDiff {
    fn build(before: Option<&str>, file: &ReviewFile, notes: &[(usize, &str)]) -> Self {
        let after = file.after.as_deref();
        let lines = if file.issue.is_none() {
            unified(before.unwrap_or_default(), after.unwrap_or_default(), 3)
        } else {
            Vec::new()
        };
        let mut added = 0;
        let mut removed = 0;
        let mut widest = (0, 0);
        let mut hunk_rows = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let text = match line {
                DiffLine::Added { text, .. } => {
                    added += 1;
                    text
                }
                DiffLine::Removed { text, .. } => {
                    removed += 1;
                    text
                }
                DiffLine::Context { text, .. } => text,
                DiffLine::Header(text) => {
                    hunk_rows.push(index);
                    text
                }
            };
            if text.len() > widest.1 {
                widest = (index, text.len());
            }
        }
        let note = file.issue.clone().or_else(|| {
            lines.is_empty().then(|| {
                match (before, after) {
                    (None, Some(_)) => "Empty file added.",
                    (Some(_), None) => "Empty file deleted.",
                    (a, b) if a != b => "Only line endings changed.",
                    _ => "No text changes from the base.",
                }
                .to_owned()
            })
        });
        let blocks = build_steps(&file.path, &lines, &hunk_rows, notes);
        Self {
            blocks,
            kind: match (before, after) {
                _ if file.issue.is_some() => "Unavailable",
                (None, Some(_)) => "Added",
                (Some(_), None) => "Deleted",
                (a, b) if a == b => "Back to base",
                _ => "Modified",
            },
            hunk_rows,
            lines,
            added,
            removed,
            note,
            widest,
        }
    }
}

impl Changeset {
    /// Only publish a successful full scan. Keep the last marks on error.
    pub fn refresh(&mut self, path: &Path, revision: &str) -> Result<bool> {
        let repo = Repo::discover(path)?;
        if self.base.is_empty() {
            self.base = repo.resolve_base(revision)?;
        }
        let branch = repo.current_branch()?;
        let files = repo.review_files(&self.base)?;
        let mut paths = repo.tracked_paths()?;
        let (guide, error) = match Guide::load(&repo, &self.base) {
            Ok(guide) => (guide, None),
            Err(err) => (Guide::default(), Some(err.to_string())),
        };
        let changed = branch != self.branch
            || files != self.files()
            || self.guide != guide
            || self.guide_error != error;
        self.guide = guide;
        self.guide_error = error;
        if changed {
            self.replace(files);
        }
        paths.retain(|path| !self.diffs.contains_key(path));
        let inventory_changed = *self.unchanged != paths;
        if inventory_changed {
            self.unchanged = Arc::new(paths);
        }
        self.branch = branch;
        self.root = repo.root().to_owned();
        Ok(changed || inventory_changed)
    }

    fn replace(&mut self, files: Vec<ReviewFile>) {
        self.session.replace(files);
        self.diffs.clear();
        for file in self.session.files() {
            let notes = self.guide.for_file(&file.path, file.after.as_deref());
            let full = FileDiff::build(file.before.as_deref(), file, &notes);
            let since = self
                .session
                .reviewed_version(&file.path)
                .filter(|_| self.status(&file.path) == ReviewStatus::Changed)
                .map(|before| FileDiff::build(before, file, &notes));
            self.diffs
                .insert(file.path.clone(), Arc::new(Comparisons { full, since }));
        }
    }

    pub fn files(&self) -> &[ReviewFile] {
        self.session.files()
    }

    pub fn status(&self, path: &str) -> ReviewStatus {
        self.session.status(path)
    }

    pub fn has_change(&self, path: &str) -> bool {
        self.diffs.contains_key(path)
    }

    pub fn diff(&self, path: &str, since_review: bool) -> &FileDiff {
        let pair = &self.diffs[path];
        if since_review && self.status(path) == ReviewStatus::Changed {
            pair.since.as_ref().unwrap_or(&pair.full)
        } else {
            &pair.full
        }
    }

    pub fn toggle(&mut self, path: &str) {
        self.session.toggle(path);
        if self.status(path) == ReviewStatus::Unavailable
            && !self.files().iter().any(|f| f.path == path)
        {
            self.diffs.remove(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_diff_is_independent_of_base_and_survives_a_revert() {
        let file = |text: &str| ReviewFile {
            path: "lib.rs".into(),
            before: Some("start".into()),
            after: Some(text.into()),
            issue: None,
        };
        let mut changes = Changeset::default();
        changes.replace(vec![file("first")]);
        changes.toggle("lib.rs");
        changes.replace(vec![file("second")]);
        let removed = |view: &FileDiff| {
            view.lines
                .iter()
                .find_map(|l| match l {
                    DiffLine::Removed { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(removed(changes.diff("lib.rs", true)), "first");
        assert_eq!(removed(changes.diff("lib.rs", false)), "start");
        changes.replace(vec![]);
        assert_eq!(removed(changes.diff("lib.rs", true)), "first");
        changes.toggle("lib.rs");
        assert!(changes.files().is_empty());
    }
}
