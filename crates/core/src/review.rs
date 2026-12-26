//! Compare each project snapshot against the same base.
use crate::document::untracked;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

/// Missing text means the file is absent unless there's a read issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFile {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Git's executable bit for the base and working versions. Absent files use false.
    pub base_executable: bool,
    pub executable: bool,
    pub issue: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewStatus {
    Pending,
    Reviewed,
    Changed,
    Unavailable,
}

impl ReviewStatus {
    /// Mark shown beside a file in the review queue and folder view.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Pending => "•",
            Self::Reviewed => "✓",
            Self::Changed => "↻",
            Self::Unavailable => "!",
        }
    }

    /// Plain words for the mark, used in tooltips.
    pub fn description(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Reviewed => "Reviewed",
            Self::Changed => "Changed since review",
            Self::Unavailable => "Unavailable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    base: Option<Arc<str>>,
    version: Option<Arc<str>>,
    #[serde(default)]
    base_executable: bool,
    #[serde(default)]
    executable: bool,
    #[serde(skip)]
    reverted: bool,
}

/// Save reviewed versions. Recheck status on the next scan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReviewMarks(HashMap<String, Mark>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewSession {
    files: Arc<Vec<ReviewFile>>,
    marks: HashMap<String, Mark>,
    // Compare once per refresh to keep rendering cheap.
    statuses: HashMap<String, ReviewStatus>,
}

impl ReviewSession {
    pub fn marks(&self) -> ReviewMarks {
        ReviewMarks(self.marks.clone())
    }

    pub fn from_marks(marks: ReviewMarks) -> Self {
        Self {
            marks: marks.0,
            ..Self::default()
        }
    }

    /// Pass the full diff from the pinned base, including read errors.
    /// If the scan fails, keep the last snapshot.
    pub fn replace(&mut self, mut files: Vec<ReviewFile>) {
        self.statuses.clear();
        // Drop old document marks.
        self.marks.retain(|path, _| !untracked(path));
        for file in &files {
            let status = match self.marks.get(&file.path) {
                _ if file.issue.is_some() => ReviewStatus::Unavailable,
                None => ReviewStatus::Pending,
                Some(mark)
                    if mark.version.as_deref() == file.after.as_deref()
                        && mark.executable == file.executable =>
                {
                    ReviewStatus::Reviewed
                }
                Some(_) => ReviewStatus::Changed,
            };
            self.statuses.insert(file.path.clone(), status);
        }

        // If a marked path drops out of the diff, keep the revert visible until reviewed.
        let original_len = files.len();
        for (path, mark) in &mut self.marks {
            mark.reverted = !self.statuses.contains_key(path);
            if mark.reverted {
                self.statuses.insert(path.clone(), ReviewStatus::Changed);
                files.push(ReviewFile {
                    path: path.clone(),
                    before: mark.base.as_deref().map(str::to_owned),
                    after: mark.base.as_deref().map(str::to_owned),
                    base_executable: mark.base_executable,
                    executable: mark.base_executable,
                    issue: None,
                });
            }
        }
        if files.len() != original_len {
            files.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        }
        self.files = Arc::new(files);
    }

    pub fn files(&self) -> &[ReviewFile] {
        &self.files
    }

    pub fn status(&self, path: &str) -> ReviewStatus {
        self.statuses
            .get(path)
            .copied()
            .unwrap_or(ReviewStatus::Unavailable)
    }

    /// `None` means unreviewed. `Some(None)` marks a deletion. Empty files keep their text.
    pub fn reviewed_version(&self, path: &str) -> Option<Option<&str>> {
        self.marks.get(path).map(|mark| mark.version.as_deref())
    }

    /// Toggle the mark on the displayed version. Skip documents.
    pub fn toggle(&mut self, path: &str) {
        if untracked(path) {
            return;
        }
        match self.status(path) {
            ReviewStatus::Unavailable => {}
            ReviewStatus::Reviewed => {
                self.marks.remove(path);
                self.statuses.insert(path.to_owned(), ReviewStatus::Pending);
            }
            ReviewStatus::Changed if self.marks[path].reverted => {
                Arc::make_mut(&mut self.files).retain(|file| file.path != path);
                self.marks.remove(path);
                self.statuses.remove(path);
            }
            ReviewStatus::Pending | ReviewStatus::Changed => {
                let Some(file) = self.files.iter().find(|file| file.path == path) else {
                    return;
                };
                self.marks.insert(
                    path.to_owned(),
                    Mark {
                        base: file.before.as_deref().map(Arc::from),
                        version: file.after.as_deref().map(Arc::from),
                        base_executable: file.base_executable,
                        executable: file.executable,
                        reverted: false,
                    },
                );
                self.statuses
                    .insert(path.to_owned(), ReviewStatus::Reviewed);
            }
        }
    }

    /// Mark pending files and acknowledge reverts. Skip documents and unavailable files.
    /// Return the count of new marks.
    pub fn mark_all(&mut self) -> usize {
        let mut count = 0;
        let mut reverted = false;
        for file in self.files.iter().filter(|f| !untracked(&f.path)) {
            match self.status(&file.path) {
                ReviewStatus::Unavailable | ReviewStatus::Reviewed => continue,
                ReviewStatus::Changed if self.marks[&file.path].reverted => {
                    self.marks.remove(&file.path);
                    self.statuses.remove(&file.path);
                    reverted = true;
                }
                ReviewStatus::Pending | ReviewStatus::Changed => {
                    self.marks.insert(
                        file.path.clone(),
                        Mark {
                            base: file.before.as_deref().map(Arc::from),
                            version: file.after.as_deref().map(Arc::from),
                            base_executable: file.base_executable,
                            executable: file.executable,
                            reverted: false,
                        },
                    );
                    self.statuses
                        .insert(file.path.clone(), ReviewStatus::Reviewed);
                }
            }
            count += 1;
        }
        if reverted {
            let statuses = &self.statuses;
            Arc::make_mut(&mut self.files).retain(|file| statuses.contains_key(&file.path));
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_status_has_its_own_mark_and_words() {
        use ReviewStatus::*;
        let all = [Pending, Reviewed, Changed, Unavailable];
        let glyphs: std::collections::HashSet<_> = all.iter().map(|s| s.glyph()).collect();
        assert_eq!(glyphs.len(), all.len());
        assert_eq!(Reviewed.glyph(), "✓");
        assert_eq!(Changed.description(), "Changed since review");
        assert!(all.iter().all(|s| !s.description().is_empty()));
    }

    fn file(path: &str, before: Option<&str>, after: Option<&str>) -> ReviewFile {
        ReviewFile {
            path: path.into(),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
            base_executable: false,
            executable: false,
            issue: None,
        }
    }

    #[test]
    fn executable_marks_survive_restore_and_requeue_on_mode_only_changes() {
        let mut script = file("run", Some("same"), Some("same"));
        script.executable = true;
        let mut session = ReviewSession::default();
        session.replace(vec![script.clone()]);
        assert_eq!(session.mark_all(), 1);
        let mut restored = ReviewSession::from_marks(session.marks());
        restored.replace(vec![script.clone()]);
        assert_eq!(restored.status("run"), ReviewStatus::Reviewed);
        restored.replace(Vec::new());
        assert_eq!(restored.status("run"), ReviewStatus::Changed);
        assert!(!restored.files()[0].executable);
        restored.replace(vec![script]);
        assert_eq!(restored.status("run"), ReviewStatus::Reviewed);
    }

    #[test]
    fn restored_marks_require_a_fresh_scan_and_distinguish_empty_from_deleted() {
        let mut review = ReviewSession::default();
        review.replace(vec![
            file("one", Some("base"), None),
            file("two", None, Some("")),
        ]);
        review.toggle("one");
        review.toggle("two");
        let mut restored = ReviewSession::from_marks(review.marks());
        assert!(restored.files().is_empty());
        assert_eq!(restored.status("one"), ReviewStatus::Unavailable);
        restored.replace(vec![file("one", Some("base"), Some(""))]);
        assert_eq!(restored.status("one"), ReviewStatus::Changed);
        assert_eq!(restored.reviewed_version("one"), Some(None));
        assert_eq!(restored.reviewed_version("two"), Some(Some("")));
        restored.toggle("two");
        assert_eq!(restored.reviewed_version("two"), None);
    }

    #[test]
    fn marks_follow_paths_and_exact_contents_across_refreshes() {
        let mut review = ReviewSession::default();
        let old = file("b", Some("base"), Some("one\n"));
        review.replace(vec![old.clone()]);
        assert_eq!(review.status("b"), ReviewStatus::Pending);
        review.toggle("b");
        review.replace(vec![file("a", None, Some("new")), old.clone()]);
        assert_eq!(review.status("b"), ReviewStatus::Reviewed);
        assert_eq!(review.status("a"), ReviewStatus::Pending);
        review.replace(vec![file("b", Some("base"), Some("one"))]);
        assert_eq!(review.status("b"), ReviewStatus::Changed);
        assert_eq!(review.reviewed_version("b"), Some(Some("one\n")));
        review.toggle("b");
        assert_eq!(review.reviewed_version("b"), Some(Some("one")));
        review.replace(vec![old]);
        assert_eq!(review.status("b"), ReviewStatus::Changed);
        review.toggle("b");
        review.toggle("b");
        assert_eq!(review.status("b"), ReviewStatus::Pending);
        assert_eq!(review.reviewed_version("b"), None);
    }

    #[test]
    fn mark_all_keeps_marks_skips_unavailable_and_acknowledges_reversals() {
        let mut review = ReviewSession::default();
        review.replace(vec![
            file("again", Some("base"), Some("one")),
            file("kept", None, Some("kept")),
            file("reverted", Some("base"), Some("edit")),
        ]);
        assert_eq!(review.mark_all(), 3);
        let mut unreadable = file("broken", None, None);
        unreadable.issue = Some("Unavailable".into());
        review.replace(vec![
            file("again", Some("base"), Some("two")),
            unreadable,
            file("deleted", Some("base"), None),
            file("kept", None, Some("kept")),
        ]);
        assert_eq!(review.status("reverted"), ReviewStatus::Changed);
        assert_eq!(review.mark_all(), 3);
        for path in ["again", "deleted", "kept"] {
            assert_eq!(review.status(path), ReviewStatus::Reviewed);
        }
        assert_eq!(review.reviewed_version("again"), Some(Some("two")));
        assert_eq!(review.reviewed_version("deleted"), Some(None));
        assert_eq!(review.reviewed_version("reverted"), None);
        assert!(review.files().iter().all(|f| f.path != "reverted"));
        assert_eq!(review.status("broken"), ReviewStatus::Unavailable);
        assert_eq!(review.reviewed_version("broken"), None);
        assert_eq!(review.mark_all(), 0);
    }

    #[test]
    fn empty_file_is_distinct_from_a_reviewed_deletion() {
        let mut review = ReviewSession::default();
        let deleted = file("a", Some("base"), None);
        review.replace(vec![deleted.clone()]);
        review.toggle("a");
        assert_eq!(review.reviewed_version("a"), Some(None));
        review.replace(vec![file("a", Some("base"), Some(""))]);
        assert_eq!(review.status("a"), ReviewStatus::Changed);
        review.replace(vec![deleted]);
        assert_eq!(review.status("a"), ReviewStatus::Reviewed);
    }

    #[test]
    fn reverted_additions_edits_and_deletions_need_acknowledgment_once() {
        for (base, changed) in [(None, Some("")), (Some("a"), Some("b")), (Some("a"), None)] {
            let mut review = ReviewSession::default();
            review.replace(vec![file("a", base, changed)]);
            review.toggle("a");
            review.replace(vec![]);
            review.replace(vec![]);
            assert_eq!(review.status("a"), ReviewStatus::Changed);
            assert_eq!(review.reviewed_version("a"), Some(changed));
            assert_eq!(review.files(), &[file("a", base, base)]);
            review.toggle("a");
            assert!(review.files().is_empty());
            review.replace(vec![]);
            assert!(review.files().is_empty());
            assert_eq!(review.reviewed_version("a"), None);
        }
    }

    #[test]
    fn failed_reads_cannot_erase_or_advance_marks() {
        let mut review = ReviewSession::default();
        review.replace(vec![file("a", Some("base"), Some("one"))]);
        review.toggle("a");
        let mut unreadable = file("a", None, None);
        unreadable.issue = Some("Unavailable".into());
        review.replace(vec![unreadable]);
        review.toggle("a");
        review.toggle("unknown");
        assert_eq!(review.status("a"), ReviewStatus::Unavailable);
        assert_eq!(review.reviewed_version("a"), Some(Some("one")));
        assert_eq!(review.reviewed_version("unknown"), None);
        review.replace(vec![]);
        assert_eq!(review.files(), &[file("a", Some("base"), Some("base"))]);
        review.replace(vec![file("a", Some("base"), Some("two"))]);
        review.toggle("a");
        assert_eq!(review.status("a"), ReviewStatus::Reviewed);
    }
}
