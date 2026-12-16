//! Show more of the file around one Focus step. The step itself, its priority
//! and its notes never change. Only the window around it grows.
use crate::{
    changeset::FileDiff,
    diff::DiffLine,
    focus::{focus_rows, FocusRow},
};
use std::ops::Range;

/// Extra lines the reviewer can ask for on each side of a change.
pub const STOPS: [u32; 8] = [0, 3, 5, 10, 20, 40, 80, WHOLE];
/// Show the whole file.
pub const WHOLE: u32 = u32::MAX;

/// The closest stop to a saved setting.
pub fn stop(lines: u32) -> usize {
    (0..STOPS.len())
        .min_by_key(|&i| STOPS[i].abs_diff(lines))
        .unwrap_or(0)
}

pub fn stop_label(lines: u32) -> String {
    match lines {
        0 => "Only the change".into(),
        WHOLE => "Whole file".into(),
        n => format!("{n} lines above and below"),
    }
}

/// Rows ready to draw. Row indices point into `lines`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct View {
    pub lines: Vec<DiffLine>,
    pub rows: Vec<FocusRow>,
    /// The rows that belong to the step. The others surround it.
    pub step: Range<usize>,
}

fn numbers(line: &DiffLine) -> (Option<usize>, Option<usize>) {
    match line {
        DiffLine::Context { old, new, .. } => (Some(*old as usize), Some(*new as usize)),
        DiffLine::Removed { old, .. } => (Some(*old as usize), None),
        DiffLine::Added { new, .. } => (None, Some(*new as usize)),
        DiffLine::Header(_) => (None, None),
    }
}

/// First and last line number on one side.
fn span(numbers: impl Iterator<Item = Option<usize>>) -> Option<(usize, usize)> {
    numbers.flatten().fold(None, |span, n| {
        Some(span.map_or((n, n), |(a, b): (usize, usize)| (a.min(n), b.max(n))))
    })
}

/// Widen `shown`, a range of the step's rows, by `radius` rows on each side.
/// Unchanged lines between hunks come from `before`, the text the diff started from.
pub fn surround(
    diff: &FileDiff,
    block: usize,
    shown: Range<usize>,
    before: Option<&str>,
    radius: usize,
) -> View {
    let Some(step) = diff.blocks.get(block) else {
        return View::default();
    };
    let ends = diff.hunk_rows.iter().skip(1).copied();
    let hunks: Vec<_> = diff
        .hunk_rows
        .iter()
        .copied()
        .zip(ends.chain([diff.lines.len()]))
        .collect();
    let rows = &step.rows[shown];
    let plain = || {
        let end = hunks.iter().find(|h| h.0 == step.header).map(|h| h.1);
        View {
            lines: diff.lines[step.header..end.unwrap_or(diff.lines.len())].to_vec(),
            rows: rows.to_vec(),
            step: 0..rows.len(),
        }
    };
    let Some(first) = rows.first().filter(|_| radius > 0) else {
        return plain();
    };
    let picked = || {
        rows.iter()
            .flat_map(|r| [r.before, r.after])
            .flatten()
            .map(|i| numbers(&diff.lines[step.header + i]))
    };
    let old_span = span(picked().map(|n| n.0));
    let new_span = span(picked().map(|n| n.1));
    let near = |side: Option<(usize, usize)>, from: usize, to: usize| {
        side.is_some_and(|(a, b)| {
            to >= a.saturating_sub(radius) && from <= b.saturating_add(radius)
        })
    };

    let text: Vec<&str> = before.unwrap_or_default().lines().collect();
    let mut lines = Vec::new();
    let (mut old, mut new) = (0, 0);
    let mut anchor = None;
    let gap = |lines: &mut Vec<DiffLine>, old: usize, new: usize, count: usize| {
        for k in 0..count {
            if near(old_span, old + k, old + k) || near(new_span, new + k, new + k) {
                if let Some(text) = text.get(old + k) {
                    lines.push(DiffLine::Context {
                        old: (old + k) as u32,
                        new: (new + k) as u32,
                        text: (*text).to_owned(),
                    });
                }
            }
        }
    };
    for &(header, end) in &hunks {
        let body = &diff.lines[header + 1..end];
        let Some(start) = body.first() else { continue };
        let skipped = match numbers(start) {
            (Some(n), _) => n.saturating_sub(old),
            (_, Some(n)) => n.saturating_sub(new),
            _ => 0,
        };
        gap(&mut lines, old, new, skipped);
        let olds = span(body.iter().map(|l| numbers(l).0));
        let news = span(body.iter().map(|l| numbers(l).1));
        if olds.is_some_and(|(a, b)| near(old_span, a, b))
            || news.is_some_and(|(a, b)| near(new_span, a, b))
        {
            if header == step.header {
                let index = |i: Option<usize>| i.map(|i| lines.len() + i - 1);
                anchor = Some((index(first.before), index(first.after)));
            }
            lines.extend_from_slice(body);
        }
        old = olds.map_or(old + skipped, |(_, b)| b + 1);
        new = news.map_or(new + skipped, |(_, b)| b + 1);
    }
    gap(&mut lines, old, new, text.len().saturating_sub(old));

    let all = focus_rows(&lines);
    let Some(start) = anchor.and_then(|at| all.iter().position(|r| (r.before, r.after) == at))
    else {
        return plain();
    };
    let end = start + rows.len();
    let low = start.saturating_sub(radius);
    let high = end.saturating_add(radius).min(all.len());
    View {
        rows: all[low..high].to_vec(),
        step: start - low..end - low,
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::unified;
    use store_code_core::review::ReviewFile;

    fn numbered(count: usize, edit: impl Fn(usize) -> Option<String>) -> String {
        (0..count)
            .filter_map(|i| edit(i).map(|s| s + "\n"))
            .collect()
    }

    fn check(before: &str, after: &str) {
        let file = ReviewFile {
            path: "src/a.rs".into(),
            before: Some(before.into()),
            after: Some(after.into()),
            issue: None,
        };
        let diff = FileDiff::build(Some(before), &file, &[]);
        let full = unified(before, after, 100_000);
        let aligned = focus_rows(&full);
        let show = |lines: &[DiffLine], row: &FocusRow| {
            [row.before, row.after].map(|i| i.map(|i| lines[i].clone()))
        };
        let expected: Vec<_> = aligned.iter().map(|r| show(&full, r)).collect();
        for (block, step) in diff.blocks.iter().enumerate() {
            let own: Vec<_> = step
                .rows
                .iter()
                .map(|r| show(&diff.lines[step.header..], r))
                .collect();
            for radius in [0, 1, 5, 12, WHOLE as usize] {
                let view = surround(&diff, block, 0..step.rows.len(), Some(before), radius);
                let rows: Vec<_> = view.rows.iter().map(|r| show(&view.lines, r)).collect();
                assert_eq!(rows[view.step.clone()], own[..], "{block} {radius}");
                let at = expected.windows(own.len()).position(|w| w == own).unwrap();
                let low = at.saturating_sub(radius);
                let high = at.saturating_add(own.len() + radius).min(expected.len());
                let high = if radius > expected.len() {
                    expected.len()
                } else {
                    high
                };
                assert_eq!(rows[..], expected[low..high], "{block} {radius}");
            }
        }
    }

    #[test]
    fn widens_into_gaps_and_neighboring_changes() {
        let before = numbered(120, |i| Some(format!("line {i}")));
        let after = numbered(120, |i| match i {
            0 | 40 | 119 => Some(format!("changed {i}")),
            60..=63 => None,
            80 => Some("line 80\nextra a\nextra b".into()),
            _ => Some(format!("line {i}")),
        });
        check(&before, &after);
        check(&before.replace('\n', "\r\n"), &after);
        check(&before, &format!("first\n{before}last\n"));
    }

    #[test]
    fn new_files_have_nothing_else_to_add() {
        let file = ReviewFile {
            path: "src/a.rs".into(),
            before: None,
            after: Some("a\nb\n".into()),
            issue: None,
        };
        let diff = FileDiff::build(None, &file, &[]);
        let view = surround(&diff, 0, 1..2, None, 5);
        assert_eq!((view.rows.len(), view.step), (2, 1..2));
        assert_eq!(surround(&diff, 9, 0..0, None, 5), View::default());
    }

    #[test]
    fn saved_values_snap_to_a_stop() {
        assert_eq!(STOPS[stop(11)], 10);
        assert_eq!(STOPS[stop(WHOLE)], WHOLE);
        assert_eq!(stop_label(0), "Only the change");
        assert_eq!(stop_label(10), "10 lines above and below");
        assert_eq!(stop_label(WHOLE), "Whole file");
    }
}
