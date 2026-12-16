//! Suggestions only. The full diff and file-level decisions stay independent.
use crate::{
    changeset::Changeset,
    diff::DiffLine,
    focus::{focus_rows, FocusRow},
    priority::classify,
    steps::split_steps,
};

/// How soon a change deserves attention. Sorts with the most urgent first.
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

/// The most urgent level among a file's changes.
pub fn file_level(path: &str, steps: &[Step]) -> Level {
    let steps = steps.iter().map(Step::level).min();
    steps.unwrap_or_else(|| Level::from_rank(classify(path, &[]).rank))
}

impl Step {
    /// A line an agent picked for a decision is always high.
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
}

pub(crate) fn build_steps(
    path: &str,
    lines: &[DiffLine],
    headers: &[usize],
    notes: &[(usize, &str)],
    tests: (Option<usize>, Option<usize>),
) -> Vec<Step> {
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
            for (row, pair) in rows.iter().enumerate() {
                // Adding a final newline can emit the same declaration twice.
                let formatting = matches!((pair.before.map(|i| &slice[i]), pair.after.map(|i| &slice[i])),
                    (Some(DiffLine::Removed {text: a, ..}), Some(DiffLine::Added {text: b, ..})) if a.trim() == b.trim());
                let mut check = |text: &str| {
                    if formatting {
                        return;
                    }
                    if let Some(found) = source.as_ref().and_then(|s| s.decision(text)) {
                        decision.get_or_insert(found);
                        targets.push(row);
                    }
                };
                if let Some(DiffLine::Removed { text, old }) = pair.before.map(|i| &slice[i]) {
                    if tests.0.is_none_or(|start| (*old as usize) < start) {
                        tests_only = false;
                        check(text);
                    }
                    edits.push(text.as_str());
                }
                if let Some(DiffLine::Added { new, text }) = pair.after.map(|i| &slice[i]) {
                    if tests.1.is_none_or(|start| (*new as usize) < start) {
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
            let priority = if tests_only && classify(path, &[]).rank != 0 {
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

/// Pick one concrete design decision per file. Select against the whole diff
/// before filtering reviewed files, so completing one never promotes another.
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
            // A file can have a different block layout after a later edit.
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
