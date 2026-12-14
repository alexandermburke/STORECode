//! Line diffs using imara-diff (Histogram algorithm, same family as git).

use imara_diff::{Algorithm, Diff, InternedInput};
use std::ops::Range;

/// One changed region between two versions of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// Line range in the old text (0-based, end exclusive).
    pub before: Range<u32>,
    /// Line range in the new text (0-based, end exclusive).
    pub after: Range<u32>,
}

/// A single rendered diff line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Context {
        old: u32,
        new: u32,
        text: String,
    },
    Removed {
        old: u32,
        text: String,
    },
    Added {
        new: u32,
        text: String,
    },
    /// Start of a hunk, e.g. `@@ -3,4 +3,6 @@`.
    Header(String),
}

/// Compute hunks between two texts.
pub fn hunks(before: &str, after: &str) -> Vec<Hunk> {
    // Keep original text in the review snapshots. Compare canonical line
    // endings so a Windows checkout does not turn edits into whole-file diffs.
    let normalize = |text: &str| text.contains("\r\n").then(|| text.replace("\r\n", "\n"));
    let old = normalize(before);
    let new = normalize(after);
    let input = InternedInput::new(
        old.as_deref().unwrap_or(before),
        new.as_deref().unwrap_or(after),
    );
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    diff.hunks()
        .map(|h| Hunk {
            before: h.before,
            after: h.after,
        })
        .collect()
}

/// Build a unified-style list of lines with `context` lines around each hunk.
pub fn unified(before: &str, after: &str, context: u32) -> Vec<DiffLine> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let mut out = Vec::new();

    let changes = hunks(before, after);
    // Context windows that touch or overlap form one display hunk. Otherwise
    // adjacent edits can appear a second time as supposedly unchanged text.
    for group in changes.chunk_by(|a, b| b.before.start - a.before.end <= context.saturating_mul(2))
    {
        let first = &group[0];
        let last = &group[group.len() - 1];
        let lead = context.min(first.before.start);
        let trail = context.min(old.len() as u32 - last.before.end);
        let mut old_cursor = first.before.start - lead;
        let mut new_cursor = first.after.start - lead;
        let old_count = last.before.end + trail - old_cursor;
        let new_count = last.after.end + trail - new_cursor;
        out.push(DiffLine::Header(format!(
            "@@ -{},{} +{},{} @@",
            old_cursor + u32::from(old_count > 0),
            old_count,
            new_cursor + u32::from(new_count > 0),
            new_count
        )));

        for h in group {
            for i in old_cursor..h.before.start {
                out.push(DiffLine::Context {
                    old: i,
                    new: new_cursor + (i - old_cursor),
                    text: old[i as usize].to_owned(),
                });
            }
            for i in h.before.clone() {
                out.push(DiffLine::Removed {
                    old: i,
                    text: old[i as usize].to_owned(),
                });
            }
            for i in h.after.clone() {
                out.push(DiffLine::Added {
                    new: i,
                    text: new[i as usize].to_owned(),
                });
            }
            old_cursor = h.before.end;
            new_cursor = h.after.end;
        }
        for i in 0..trail {
            out.push(DiffLine::Context {
                old: old_cursor + i,
                new: new_cursor + i,
                text: old[(old_cursor + i) as usize].to_owned(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_single_change() {
        let h = hunks("a\nb\nc\n", "a\nB\nc\n");
        assert_eq!(
            h,
            vec![Hunk {
                before: 1..2,
                after: 1..2
            }]
        );
    }

    #[test]
    fn unified_has_context() {
        let lines = unified("a\nb\nc\nd\n", "a\nb\nX\nd\n", 1);
        assert!(matches!(lines[0], DiffLine::Header(_)));
        assert!(lines.contains(&DiffLine::Removed {
            old: 2,
            text: "c".into()
        }));
        assert!(lines.contains(&DiffLine::Added {
            new: 2,
            text: "X".into()
        }));
        assert!(lines.contains(&DiffLine::Context {
            old: 1,
            new: 1,
            text: "b".into()
        }));
    }

    #[test]
    fn nearby_edits_show_shared_context_once_and_follow_line_numbers() {
        let lines = unified("a\nb\nc\nd\ne\n", "a\nB\nB2\nc\nD\ne\n", 3);
        assert_eq!(lines[0], DiffLine::Header("@@ -1,5 +1,6 @@".into()));
        let context: Vec<_> = lines
            .iter()
            .filter_map(|line| match line {
                DiffLine::Context { old, new, text } => Some((*old, *new, text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(context, vec![(0, 0, "a"), (2, 3, "c"), (4, 5, "e")]);
        assert_eq!(lines.len(), 9);
    }

    #[test]
    fn distant_edits_keep_separate_context_and_zero_length_ranges() {
        let lines = unified("a\nb\nc\nd\n", "start\na\nb\nc\n", 0);
        assert_eq!(lines[0], DiffLine::Header("@@ -0,0 +1,1 @@".into()));
        assert_eq!(lines[2], DiffLine::Header("@@ -4,1 +4,0 @@".into()));
    }

    #[test]
    fn windows_checkout_keeps_unchanged_lines() {
        assert_eq!(
            hunks("a\nb\nc\n", "a\r\nB\r\nc\r\n"),
            vec![Hunk {
                before: 1..2,
                after: 1..2
            }]
        );
        assert!(unified("a\nb\n", "a\r\nb\r\n", 3).is_empty());
    }

    #[test]
    fn identical_is_empty() {
        assert!(unified("same\n", "same\n", 3).is_empty());
    }
}
