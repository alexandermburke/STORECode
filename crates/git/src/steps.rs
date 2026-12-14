//! Break a single aligned hunk into short, nonoverlapping review steps.
use crate::{diff::DiffLine, focus::FocusRow};
use std::ops::Range;

const LIMIT: usize = 24;
const CONTEXT: usize = 2;

fn changed(row: &FocusRow) -> bool {
    // Only context shares the same input index on both sides.
    row.before != row.after
}

/// Return ranges into the aligned rows. Only unchanged rows can be omitted.
pub fn split_steps(lines: &[DiffLine], rows: &[FocusRow]) -> Vec<Range<usize>> {
    let mut steps = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = rows[cursor..].iter().position(changed) {
        let first = cursor + offset;
        let mut start = cursor.max(first.saturating_sub(CONTEXT));
        let mut last = first;
        // One extra change beyond the limit distinguishes a long edit from
        // an edit that fits if we trim its leading context.
        for (i, row) in rows.iter().enumerate().skip(first + 1) {
            if i - last > 2 * CONTEXT {
                break;
            }
            if changed(row) {
                last = i;
                if last - first >= LIMIT {
                    break;
                }
            }
        }

        let end = if last - first < LIMIT {
            start = start.max((last + 1).saturating_sub(LIMIT));
            (last + 1 + CONTEXT).min(rows.len()).min(start + LIMIT)
        } else {
            let cut = (start + LIMIT / 2..=start + LIMIT)
                .rev()
                .find(|&i| boundary(lines, &rows[i - 1], &rows[i]))
                .unwrap_or(start + LIMIT);
            // A cut can land in a short run of unchanged lines.
            let trailing = rows[start..cut]
                .iter()
                .rev()
                .take_while(|r| !changed(r))
                .count();
            cut - trailing.saturating_sub(CONTEXT)
        };
        steps.push(start..end);
        cursor = end;
    }
    steps
}

fn boundary(lines: &[DiffLine], previous: &FocusRow, next: &FocusRow) -> bool {
    let text = |row: &FocusRow| match row.after.or(row.before).and_then(|i| lines.get(i)) {
        Some(
            DiffLine::Added { text, .. }
            | DiffLine::Removed { text, .. }
            | DiffLine::Context { text, .. },
        ) => text.trim(),
        _ => "",
    };
    let prior = text(previous);
    let current = text(next);
    prior.is_empty()
        || matches!(prior, "}" | "};" | "}," | "end")
        || [
            "fn ",
            "pub fn ",
            "async fn ",
            "pub async fn ",
            "def ",
            "function ",
            "class ",
            "impl ",
        ]
        .iter()
        .any(|prefix| current.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus::focus_rows;

    fn context() -> DiffLine {
        DiffLine::Context {
            old: 0,
            new: 0,
            text: "same".into(),
        }
    }

    fn added(text: &str) -> DiffLine {
        DiffLine::Added {
            new: 0,
            text: text.into(),
        }
    }

    fn check(lines: &[DiffLine]) -> Vec<Range<usize>> {
        let rows = focus_rows(lines);
        let steps = split_steps(lines, &rows);
        let mut cursor = 0;
        for step in &steps {
            assert!(step.start >= cursor && step.len() <= 24);
            assert!(!rows[cursor..step.start].iter().any(changed));
            let slice = &rows[step.clone()];
            assert!(slice.iter().position(changed).unwrap() <= 2);
            assert!(slice.iter().rev().position(changed).unwrap() <= 2);
            cursor = step.end;
        }
        assert!(!rows[cursor..].iter().any(changed));
        steps
    }

    #[test]
    fn skips_context_only_and_trims_edges() {
        assert!(check(&[]).is_empty());
        let mut lines = vec![context(); 14];
        assert!(check(&lines).is_empty());
        lines[4] = added("a");
        lines[8] = added("b");
        let steps = check(&lines);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0], 2..11);
        lines[8] = context();
        lines[9] = added("b");
        assert_eq!(check(&lines), [2..7, 7..12]);
    }

    #[test]
    fn counts_aligned_replacements_once_and_trims_context_before_splitting() {
        let mut lines = vec![DiffLine::Header("@@".into()), context(), context()];
        lines.extend(vec![
            DiffLine::Removed {
                old: 0,
                text: "old".into()
            };
            24
        ]);
        lines.extend(vec![added("new"); 24]);
        lines.push(context());
        let steps = check(&lines);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0], 2..26);
    }

    #[test]
    fn prefers_function_starts_blanks_and_block_ends() {
        for (index, marker) in [(18, "pub fn next() {"), (17, "  "), (17, "    }")] {
            let mut lines = vec![added("work"); 38];
            lines[index] = added(marker);
            assert_eq!(check(&lines), [0..18, 18..38]);
        }
    }

    #[test]
    fn long_runs_cover_every_change_even_near_short_context_gaps() {
        let removed = DiffLine::Removed {
            old: 0,
            text: "old".into(),
        };
        assert_eq!(check(&vec![removed.clone(); 49]), [0..24, 24..48, 48..49]);
        for gap in 0..=6 {
            for first in 1..=50 {
                let mut lines = vec![removed.clone(); first];
                lines.extend(vec![context(); gap]);
                lines.extend(vec![removed.clone(); 31]);
                check(&lines);
            }
        }
    }
}
