//! Snapshot the whole review away from the UI thread. A commit by the agent
//! must never move the reviewer's starting point.
use crate::{
    diff::{unified, DiffLine},
    guidance::Guide,
    plan::{build_steps, Step},
    review_store::{self, ReviewStore},
    Repo,
};
use anyhow::Result;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use store_code_core::document::untracked;
use store_code_core::review::{ReviewFile, ReviewSession, ReviewStatus};

#[derive(Default, Clone)]
pub struct Changeset {
    pub evidence: crate::evidence::Evidence,
    pub evidence_error: Option<String>,
    store: Option<ReviewStore>,
    generation: u64,
    pub storage_error: Option<String>,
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
    pub(crate) fn build(before: Option<&str>, file: &ReviewFile, notes: &[(usize, &str)]) -> Self {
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
        let tests = (
            before.and_then(|t| crate::test_context::test_start(&file.path, t)),
            after.and_then(|t| crate::test_context::test_start(&file.path, t)),
        );
        let blocks = build_steps(&file.path, &lines, &hunk_rows, notes, tests);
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
    /// Initialize encrypted history once on the background executor. Missing or
    /// unreadable storage never prevents a local review or overwrites prior data.
    pub fn refresh_persistent(&mut self, path: &Path, revision: &str, task: &str) -> Result<bool> {
        self.refresh_at(path, revision, task, review_store::directory())
    }

    pub(crate) fn refresh_at(
        &mut self,
        path: &Path,
        revision: &str,
        task: &str,
        dir: Result<PathBuf>,
    ) -> Result<bool> {
        let repo = Repo::discover(path)?;
        let branch = repo.current_branch()?;
        if !self.base.is_empty() {
            anyhow::ensure!(
                self.root == repo.root() && self.branch == branch,
                "Checkout or branch changed. Reopen the project to start a separate review"
            );
            return self.scan(&repo, branch);
        }
        let requested = repo.resolve_base(revision)?;
        let mut initial = Self::default();
        match dir
            .and_then(|dir| ReviewStore::open(&dir, &repo, task, &branch, revision, &requested))
        {
            Ok((store, base, marks)) => {
                initial.store = Some(store);
                initial.base = base;
                initial.session = ReviewSession::from_marks(marks);
            }
            Err(error) => {
                initial.base = requested;
                initial.storage_error = Some(format!("Using session-only marks. {error}"));
            }
        }
        initial.scan(&repo, branch)?;
        *self = initial;
        Ok(true)
    }

    /// Run on a worker with a clone of the exact state displayed after a mark.
    pub fn save_review(&self) -> Result<()> {
        if let Some(store) = &self.store {
            store.save(self.generation, &self.base, self.session.marks())?;
        }
        Ok(())
    }

    pub fn review_generation(&self) -> u64 {
        self.generation
    }

    /// Only publish a successful full scan. Keep the last marks on error.
    pub fn refresh(&mut self, path: &Path, revision: &str) -> Result<bool> {
        let repo = Repo::discover(path)?;
        if self.base.is_empty() {
            self.base = repo.resolve_base(revision)?;
        }
        self.scan(&repo, repo.current_branch()?)
    }

    fn scan(&mut self, repo: &Repo, branch: String) -> Result<bool> {
        let files = repo.review_files(&self.base)?;
        let mut paths = repo.tracked_paths()?;
        let (evidence, evidence_error) = match crate::evidence::load(repo, &self.base, &files) {
            Ok(data) => (data, None),
            Err(e) => (
                Default::default(),
                Some(format!("Evidence unavailable. {e:#}")),
            ),
        };
        let evidence_changed = self.evidence != evidence || self.evidence_error != evidence_error;
        self.evidence = evidence;
        self.evidence_error = evidence_error;
        let (guide, error) = match Guide::load(repo, &self.base) {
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
        Ok(changed || inventory_changed || evidence_changed)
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

    /// Whether a file belongs in the review. The queue leaves out reviewed
    /// files, documents, and files such as images that have no text to mark.
    pub fn listed(&self, path: &str, since: bool) -> bool {
        !since
            || (!untracked(path)
                && matches!(
                    self.status(path),
                    ReviewStatus::Pending | ReviewStatus::Changed
                ))
    }

    pub fn before(&self, path: &str, since: bool) -> Option<&str> {
        if since && self.status(path) == ReviewStatus::Changed {
            return self.session.reviewed_version(path).flatten();
        }
        self.files()
            .iter()
            .find(|f| f.path == path)?
            .before
            .as_deref()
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
        if self.status(path) == ReviewStatus::Unavailable {
            return;
        }
        self.session.toggle(path);
        self.generation += 1;
        if self.status(path) == ReviewStatus::Unavailable
            && !self.files().iter().any(|f| f.path == path)
        {
            self.diffs.remove(path);
        }
    }

    /// Mark every displayed version that still needs review.
    pub fn mark_all(&mut self) -> usize {
        let count = self.session.mark_all();
        if count > 0 {
            self.generation += 1;
            let shown: std::collections::HashSet<&str> = self
                .session
                .files()
                .iter()
                .map(|f| f.path.as_str())
                .collect();
            self.diffs.retain(|path, _| shown.contains(path.as_str()));
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_all_drops_acknowledged_reversals_and_advances_once() {
        let file = |path: &str| ReviewFile {
            path: path.into(),
            before: None,
            after: Some("text".into()),
            issue: None,
        };
        let mut changes = Changeset::default();
        changes.replace(vec![file("a"), file("b")]);
        assert_eq!(changes.mark_all(), 2);
        assert_eq!(changes.review_generation(), 1);
        changes.replace(vec![file("a")]);
        assert_eq!(changes.mark_all(), 1);
        assert!(changes.has_change("a"));
        assert!(!changes.has_change("b"));
        assert_eq!(changes.mark_all(), 0);
        assert_eq!(changes.review_generation(), 2);
    }

    #[test]
    fn files_without_text_stay_out_of_the_queue_until_they_can_be_read() {
        let file = |path: &str, issue: Option<&str>| ReviewFile {
            path: path.into(),
            before: None,
            after: issue.is_none().then(|| "text".into()),
            issue: issue.map(str::to_owned),
        };
        let queue = |changes: &Changeset| -> Vec<String> {
            crate::plan::shortlist(changes, true)
                .into_iter()
                .map(|pick| pick.path)
                .collect()
        };
        let mut changes = Changeset::default();
        changes.replace(vec![
            file("a.rs", None),
            file("wear.png", Some("Binary file")),
        ]);
        assert_eq!(queue(&changes), ["a.rs"]);
        assert!(!changes.listed("wear.png", true));
        assert!(changes.listed("wear.png", false));
        assert!(crate::plan::shortlist(&changes, false)
            .iter()
            .any(|pick| pick.path == "wear.png"));
        changes.toggle("a.rs");
        assert!(queue(&changes).is_empty());
        changes.replace(vec![file("a.rs", None), file("wear.png", None)]);
        assert!(changes.listed("wear.png", true));
    }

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
