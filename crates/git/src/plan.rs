//! Suggestions leave the full diff and file decisions alone.
use crate::{
    changeset::Changeset,
    diff::DiffLine,
    focus::{focus_rows, FocusRow},
    imports::Imports,
    priority::classify,
    steps::split_steps,
    topics::{Matches, Topic},
};
use std::collections::BTreeSet;

/// Review priority, highest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    High,
    Medium,
    Low,
}

impl Level {
    fn from_rank(rank: u8) -> Self {
        match rank {
            0 => Level::High,
            1 => Level::Medium,
            _ => Level::Low,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::High => "High",
            Level::Medium => "Medium",
            Level::Low => "Low",
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            Level::High => "Sensitive code, or an agent asked for a decision",
            Level::Medium => "Changes how the program behaves",
            Level::Low => "Tests, settings, docs or generated files",
        }
    }
}

/// Docs, lockfiles and generated files.
pub fn deferred(path: &str) -> bool {
    classify(path, &[]).deferred
}

/// Highest priority in the file.
pub fn file_level(path: &str, steps: &[Step]) -> Level {
    let steps = steps.iter().map(Step::level).min();
    steps.unwrap_or_else(|| Level::from_rank(classify(path, &[]).rank))
}

impl Step {
    /// Only exact-version notes anchored to an edit can introduce it.
    pub fn agent_note(&self) -> Option<String> {
        self.notes
            .first()
            .map(|(line, text)| format!("Agent note · Line {line} — {text}"))
    }

    /// Docs, generated files, comments and copy edits stay out of Focus.
    pub fn worth_focus(&self) -> bool {
        self.decision || !self.notes.is_empty() || !self.topics.is_empty()
    }

    /// Agent picks always get high priority.
    pub fn level(&self) -> Level {
        if self.notes.is_empty() {
            Level::from_rank(self.rank)
        } else {
            Level::High
        }
    }
}

pub struct Step {
    pub spotlight: std::ops::Range<usize>,
    pub rows: Vec<FocusRow>,
    pub header: usize,
    pub label: &'static str,
    pub question: &'static str,
    pub notes: Vec<(usize, String)>,
    pub rank: u8,
    pub decision: bool,
    pub topics: Vec<Topic>,
}

pub(crate) fn build_steps(
    path: &str,
    lines: &[DiffLine],
    headers: &[usize],
    notes: &[(usize, &str)],
    versions: (Option<&str>, Option<&str>),
) -> Vec<Step> {
    let inspect = |text: Option<&str>| {
        let text = text.unwrap_or_default();
        (
            Imports::scan(path, text),
            crate::test_context::test_start(path, text),
        )
    };
    let (old_imports, old_tests) = inspect(versions.0);
    let (new_imports, new_tests) = inspect(versions.1);
    let source = crate::decision::Source::new(path);
    let mut steps = Vec::new();
    for (index, &header) in headers.iter().enumerate() {
        let slice = &lines[header..headers.get(index + 1).copied().unwrap_or(lines.len())];
        let aligned = focus_rows(slice);
        for range in split_steps(slice, &aligned) {
            let mut edits = Vec::new();
            let mut tests_only = true;
            let mut suggestions = Vec::new();
            let rows = aligned[range].to_vec();
            let mut targets = Vec::new();
            let mut decision = None;
            let mut topics = Matches::default();
            for (row, pair) in rows.iter().enumerate() {
                // A new trailing newline can repeat the declaration.
                let formatting = matches!((pair.before.map(|i| &slice[i]), pair.after.map(|i| &slice[i])),
                    (Some(DiffLine::Removed {text: a, ..}), Some(DiffLine::Added {text: b, ..})) if a.trim() == b.trim() || crate::topics::cosmetic(a, b));
                let mut check = |text: &str| {
                    if formatting {
                        return;
                    }
                    let found = source.as_ref().and_then(|s| s.decision(text));
                    topics.record(text, found);
                    if let Some(found) = found {
                        decision.get_or_insert(found);
                        targets.push(row);
                    }
                };
                if let Some(DiffLine::Removed { text, old }) = pair.before.map(|i| &slice[i]) {
                    if !old_imports.contains(*old) {
                        if old_tests.is_none_or(|start| (*old as usize) < start) {
                            tests_only = false;
                            check(text);
                        }
                        edits.push(text.as_str());
                    }
                }
                if let Some(DiffLine::Added { new, text }) = pair.after.map(|i| &slice[i]) {
                    if new_imports.contains(*new) {
                        continue;
                    }
                    if new_tests.is_none_or(|start| (*new as usize) < start) {
                        tests_only = false;
                        check(text);
                    }
                    edits.push(text.as_str());
                    for &(line, why) in notes {
                        if line == *new as usize + 1 {
                            suggestions.push((line, why.to_owned()));
                            targets.push(row);
                        }
                    }
                }
            }
            let priority = if !edits.is_empty() && tests_only && classify(path, &[]).rank != 0 {
                classify("tests/module.rs", &[])
            } else {
                classify(path, &edits)
            };
            if priority.deferred {
                decision = None;
            }
            let spotlight = match (targets.first(), targets.last()) {
                (Some(&a), Some(&b)) => a.saturating_sub(2)..(b + 3).min(rows.len()),
                _ => 0..rows.len(),
            };
            steps.push(Step {
                spotlight,
                rows,
                header,
                label: decision.map_or(priority.label, |d| d.label),
                question: decision.map_or(priority.reason, |d| d.question),
                notes: suggestions,
                rank: if decision.is_some() {
                    priority.rank.min(1)
                } else {
                    priority.rank
                },
                decision: decision.is_some(),
                topics: if edits.is_empty() {
                    Vec::new()
                } else {
                    topics.finish(path, tests_only, &priority)
                },
            });
        }
    }
    steps
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub path: String,
    pub block: usize,
}

/// Include every matching step once, even if several topics match.
pub fn topic_picks(changes: &Changeset, since: bool, selected: &BTreeSet<Topic>) -> Vec<Pick> {
    let mut matches = Vec::new();
    if !selected.is_empty() {
        for file in changes
            .files()
            .iter()
            .filter(|f| changes.listed(&f.path, since))
        {
            let path = file.path.as_str();
            for (block, step) in changes.diff(path, since).blocks.iter().enumerate() {
                if step.topics.iter().any(|topic| selected.contains(topic)) {
                    matches.push((step.notes.is_empty(), step.level(), path, block));
                }
            }
        }
    }
    matches.sort_unstable();
    matches
        .into_iter()
        .map(|(_, _, path, block)| Pick {
            path: path.to_owned(),
            block,
        })
        .collect()
}

/// Pick one decision per file before filtering so a review won't promote another file.
pub fn shortlist(changes: &Changeset, since: bool) -> Vec<Pick> {
    const LIMIT: usize = 3;
    let best = |steps: &[Step]| {
        steps
            .iter()
            .enumerate()
            .filter(|(_, step)| step.decision)
            .map(|(index, step)| (step.notes.is_empty(), step.level(), index))
            .min()
    };
    let mut files: Vec<_> = changes
        .files()
        .iter()
        .filter_map(|file| {
            let path = file.path.as_str();
            let (local, level, _) = best(&changes.diff(path, false).blocks)?;
            Some((local, level, path))
        })
        .collect();
    files.sort_unstable();
    let mut picks: Vec<_> = files
        .into_iter()
        .take(LIMIT)
        .filter(|(_, _, path)| changes.listed(path, since))
        .filter_map(|(_, _, path)| {
            // Later edits can move blocks.
            let (local, level, block) = best(&changes.diff(path, since).blocks)?;
            Some((
                local,
                level,
                Pick {
                    path: path.to_owned(),
                    block,
                },
            ))
        })
        .collect();
    picks.sort_by_key(|(local, level, _)| (*local, *level));
    picks.into_iter().map(|(_, _, pick)| pick).collect()
}

#[cfg(test)]
mod tests {
    use super::{build_steps, file_level, Level};
    use crate::diff::DiffLine;

    #[test]
    fn levels_follow_risk_and_agent_notes() {
        let level = |path: &str, text: &str, notes: &[(usize, &str)]| {
            let lines = [
                DiffLine::Header("@@ -0,0 +1 @@".into()),
                DiffLine::Added {
                    new: 0,
                    text: text.into(),
                },
            ];
            file_level(path, &build_steps(path, &lines, &[0], notes, (None, None)))
        };
        let code = "let total = a + b;";
        assert_eq!(level("src/sum.rs", code, &[]), Level::Medium);
        assert_eq!(level("src/sum.rs", code, &[(1, "why")]), Level::High);
        assert_eq!(level("migrations/1.sql", "select 1", &[]), Level::High);
        assert_eq!(level("tests/sum.rs", code, &[]), Level::Low);
        assert_eq!(file_level(".env", &[]), Level::High);
        assert_eq!(file_level("Cargo.lock", &[]), Level::Low);
        assert!(Level::High < Level::Medium && Level::Medium < Level::Low);
    }
}
