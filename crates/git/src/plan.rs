//! Suggestions only. The full diff and file-level decisions stay independent.
use crate::{
    changeset::Changeset,
    diff::DiffLine,
    focus::{focus_rows, FocusRow},
    priority::classify,
    steps::split_steps,
};
use store_code_core::review::ReviewStatus;

pub struct Step {
    pub spotlight: std::ops::Range<usize>,
    pub rows: Vec<FocusRow>,
    pub header: usize,
    pub label: &'static str,
    pub question: &'static str,
    pub notes: Vec<(usize, String)>,
    pub rank: u8,
    pub deferred: bool,
    pub decision: bool,
}

pub(crate) fn build_steps(
    path: &str,
    lines: &[DiffLine],
    headers: &[usize],
    notes: &[(usize, &str)],
    tests: (Option<usize>, Option<usize>),
) -> Vec<Step> {
    let mut steps = Vec::new();
    for (index, &header) in headers.iter().enumerate() {
        let slice = &lines[header..headers.get(index + 1).copied().unwrap_or(lines.len())];
        let aligned = focus_rows(slice);
        for range in split_steps(slice, &aligned) {
            let mut edits = Vec::new();
            let mut tests_only = true;
            let mut suggestions = Vec::new();
            let rows = aligned[range].to_vec();
            for pair in &rows {
                if let Some(DiffLine::Removed { text, old }) = pair.before.map(|i| &slice[i]) {
                    tests_only &= tests.0.is_some_and(|start| *old as usize >= start);
                    edits.push(text.as_str());
                }
                if let Some(DiffLine::Added { new, text }) = pair.after.map(|i| &slice[i]) {
                    tests_only &= tests.1.is_some_and(|start| *new as usize >= start);
                    edits.push(text.as_str());
                    for &(line, why) in notes {
                        if line == *new as usize + 1 {
                            suggestions.push((line, why.to_owned()));
                        }
                    }
                }
            }
            let priority = if tests_only && classify(path, &[]).rank != 0 {
                classify("tests/module.rs", &[])
            } else {
                classify(path, &edits)
            };
            let is_decision = |s: &str| {
                let line = s.trim_start();
                [
                    "if ", "if(", "else ", "match ", "return ", "throw ", "case ", "assert",
                    "ensure!", "WHERE ", "where ",
                ]
                .iter()
                .any(|key| line.starts_with(key))
                    || line.contains("=>")
                    || line.contains("?.")
            };
            let decision = edits.iter().any(|s| is_decision(s));
            let mut targets = Vec::new();
            for (i, row) in rows.iter().enumerate() {
                for ix in [row.before, row.after].into_iter().flatten() {
                    let text = match &slice[ix] {
                        DiffLine::Added { new, text } => {
                            if suggestions.iter().any(|(n, _)| *n == *new as usize + 1) {
                                targets.push(i);
                            }
                            text
                        }
                        DiffLine::Removed { text, .. } => text,
                        _ => continue,
                    };
                    if priority.rank == 0 && classify("source", &[text]).rank == 0 {
                        targets.push(i);
                    }
                }
            }
            if targets.is_empty() && priority.rank != 0 {
                if let Some(i) = rows.iter().position(|r| {
                    [r.before, r.after]
                        .into_iter()
                        .flatten()
                        .any(|idx| match &slice[idx] {
                            DiffLine::Added { text, .. } | DiffLine::Removed { text, .. } => {
                                is_decision(text)
                            }
                            _ => false,
                        })
                }) {
                    targets.push(i);
                }
            }
            let spotlight = match (targets.first(), targets.last()) {
                (Some(&a), Some(&b)) => a.saturating_sub(2)..(b + 3).min(rows.len()),
                _ => 0..rows.len(),
            };
            steps.push(Step {
                spotlight,
                rows,
                header,
                label: priority.label,
                question: priority.reason,
                notes: suggestions,
                rank: priority.rank,
                deferred: priority.deferred,
                decision,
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

/// Keep every sensitive or agent-nominated step. Without an agent guide,
/// surface a small set of representative decisions across different files.
pub fn shortlist(changes: &Changeset, since: bool) -> Vec<Pick> {
    let mut required = Vec::new();
    let mut candidates = Vec::new();
    let mut guided = false;
    for file in changes.files() {
        let path = &file.path;
        let status = changes.status(path);
        if since && status == ReviewStatus::Reviewed {
            continue;
        }
        let diff = changes.diff(path, since);
        if crate::priority::markdown(path) && !diff.blocks.iter().any(|s| !s.notes.is_empty()) {
            continue;
        }
        let mut best = None;
        let mut flagged = false;
        for (block, step) in diff.blocks.iter().enumerate() {
            if !step.notes.is_empty() || step.rank == 0 {
                guided |= !step.notes.is_empty();
                required.push((
                    step.notes.is_empty(),
                    Pick {
                        path: path.clone(),
                        block,
                    },
                ));
                flagged = true;
            } else if !step.deferred {
                let key = (!step.decision, step.rank, block);
                if best.is_none_or(|current| key < current) {
                    best = Some(key);
                }
            }
        }
        let sensitive_path = diff.blocks.is_empty() && classify(path, &[]).rank == 0;
        if sensitive_path
            || status == ReviewStatus::Unavailable
            || (status == ReviewStatus::Changed && !flagged)
        {
            required.push((
                true,
                Pick {
                    path: path.clone(),
                    block: best.map_or(0, |(_, _, i)| i),
                },
            ));
        } else if !flagged {
            if let Some((weak, rank, block)) = best {
                candidates.push((
                    (weak, rank),
                    Pick {
                        path: path.clone(),
                        block,
                    },
                ));
            }
        }
    }
    required.sort_by_key(|(key, _)| *key);
    let mut picks: Vec<_> = required.into_iter().map(|(_, pick)| pick).collect();
    if !guided {
        candidates.sort_by_key(|(key, _)| *key);
        picks.extend(
            candidates
                .into_iter()
                .take(5usize.saturating_sub(picks.len()))
                .map(|(_, p)| p),
        );
    }
    picks
}
