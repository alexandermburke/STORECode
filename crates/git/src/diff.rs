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
    let input = InternedInput::new(before, after);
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

    for h in hunks(before, after) {
        let ctx_start = h.before.start.saturating_sub(context);
        let lead = h.before.start - ctx_start;
        let new_ctx_start = h.after.start.saturating_sub(lead);
        let trail_end = (h.before.end + context).min(old.len() as u32);
        let trail = trail_end - h.before.end;

        out.push(DiffLine::Header(format!(
            "@@ -{},{} +{},{} @@",
            ctx_start + 1,
            (trail_end - ctx_start),
            new_ctx_start + 1,
            (h.after.end + trail) - new_ctx_start
        )));
        for i in 0..lead {
            out.push(DiffLine::Context {
                old: ctx_start + i,
                new: new_ctx_start + i,
                text: old[(ctx_start + i) as usize].to_string(),
            });
        }
        for i in h.before.clone() {
            out.push(DiffLine::Removed {
                old: i,
                text: old[i as usize].to_string(),
            });
        }
        for i in h.after.clone() {
            out.push(DiffLine::Added {
                new: i,
                text: new[i as usize].to_string(),
            });
        }
        for i in 0..trail {
            let o = h.before.end + i;
            let n = h.after.end + i;
            if (n as usize) < new.len() {
                out.push(DiffLine::Context {
                    old: o,
                    new: n,
                    text: old[o as usize].to_string(),
                });
            }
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
    fn identical_is_empty() {
        assert!(unified("same\n", "same\n", 3).is_empty());
    }
}
