//! Review a sequence of complete snapshots from one project at one pinned base.
use crate::document::untracked;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

/// Missing text denotes an absent file unless the snapshot reports an issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFile {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub issue: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewStatus {
    Pending,
    Reviewed,
    Changed,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    base: Option<Arc<str>>,
    version: Option<Arc<str>>,
    #[serde(skip)]
    reverted: bool,
}

/// Persist only the versions the reviewer saw. Recompute status from a fresh scan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReviewMarks(HashMap<String, Mark>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewSession {
    files: Arc<Vec<ReviewFile>>,
    marks: HashMap<String, Mark>,
    // Compare text once per refresh, never on each rendered frame.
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

    /// Supply all changes relative to the original base, including unreadable
    /// files with an issue. Keep the old snapshot if the scan itself failed.
    pub fn replace(&mut self, mut files: Vec<ReviewFile>) {
        self.statuses.clear();
        // Drop marks saved before documents left the review.
        self.marks.retain(|path, _| !untracked(path));
        for file in &files {
            let status = match self.marks.get(&file.path) {
                _ if file.issue.is_some() => ReviewStatus::Unavailable,
                None => ReviewStatus::Pending,
                Some(mark) if mark.version.as_deref() == file.after.as_deref() => {
                    ReviewStatus::Reviewed
                }
                Some(_) => ReviewStatus::Changed,
            };
            self.statuses.insert(file.path.clone(), status);
        }

        // A path that vanished from a complete diff has returned to base.
        // Show that reversal until the reviewer explicitly acknowledges it.
        let original_len = files.len();
        for (path, mark) in &mut self.marks {
            mark.reverted = !self.statuses.contains_key(path);
            if mark.reverted {
                self.statuses.insert(path.clone(), ReviewStatus::Changed);
                files.push(ReviewFile {
                    path: path.clone(),
                    before: mark.base.as_deref().map(str::to_owned),
                    after: mark.base.as_deref().map(str::to_owned),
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

    /// The outer option indicates a mark. The inner option is absent for
    /// a reviewed deletion, which differs from a reviewed empty file.
    pub fn reviewed_version(&self, path: &str) -> Option<Option<&str>> {
        self.marks.get(path).map(|mark| mark.version.as_deref())
    }

    /// Mark the displayed version, or clear its mark if already reviewed.
    /// Documents take no mark.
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
                        reverted: false,
                    },
                );
                self.statuses
                    .insert(path.to_owned(), ReviewStatus::Reviewed);
            }
        }
    }

    /// Mark every displayed version that still needs review. Keep existing
    /// marks, skip documents and unavailable files, and acknowledge reversals. Return the
    /// number of files marked.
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

    fn file(path: &str, before: Option<&str>, after: Option<&str>) -> ReviewFile {
        ReviewFile {
            path: path.into(),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
            issue: None,
        }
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
