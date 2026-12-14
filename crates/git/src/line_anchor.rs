//! Keep the same source line in view across snapshots of a diff with a fixed base.
use crate::diff::DiffLine;
use std::{cmp::Reverse, collections::HashSet, mem::discriminant};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key<'a> {
    Base(u32),
    Addition(&'a str),
}

fn key(line: &DiffLine) -> Option<Key<'_>> {
    match line {
        DiffLine::Context { old, .. } | DiffLine::Removed { old, .. } => Some(Key::Base(*old)),
        DiffLine::Added { text, .. } => Some(Key::Addition(text)),
        DiffLine::Header(_) => None,
    }
}

/// Return a row in the new diff. Headers have no source identity. If the
/// anchored line vanished, prefer the next surviving line on a distance tie.
pub fn match_line(old: &[DiffLine], new: &[DiffLine], old_index: usize) -> Option<usize> {
    let target = key(old.get(old_index)?)?;
    if let Some(index) = locate(old, old_index, new, target) {
        return Some(index);
    }

    // Index once on a miss instead of rescanning the diff for every lost row.
    let surviving: HashSet<_> = new.iter().filter_map(key).collect();
    let (index, nearest) = old
        .iter()
        .enumerate()
        .filter_map(|(i, line)| Some((i, key(line)?)))
        .filter(|(_, k)| surviving.contains(k))
        .min_by_key(|&(i, _)| (i.abs_diff(old_index), i < old_index))?;
    locate(old, index, new, nearest)
}

fn locate(old: &[DiffLine], i: usize, new: &[DiffLine], target: Key<'_>) -> Option<usize> {
    new.iter()
        .enumerate()
        .filter(|(_, line)| key(line) == Some(target))
        .min_by_key(|&(j, line)| {
            // Look only two rows each way. Long runs of blank or repeated
            // lines must not turn into a full comparison per candidate.
            let shared = [-2, -1, 1, 2]
                .into_iter()
                .filter(|&offset| {
                    fn neighbor(
                        lines: &[DiffLine],
                        index: usize,
                        offset: isize,
                    ) -> Option<Key<'_>> {
                        index
                            .checked_add_signed(offset)
                            .and_then(|n| lines.get(n))
                            .and_then(key)
                    }
                    neighbor(old, i, offset).is_some_and(|k| neighbor(new, j, offset) == Some(k))
                })
                .count();
            let shift = match (&old[i], line) {
                (DiffLine::Added { new: a, .. }, DiffLine::Added { new: b, .. }) => a.abs_diff(*b),
                _ => 0,
            };
            (
                discriminant(&old[i]) != discriminant(line),
                Reverse(shared),
                shift,
                j.abs_diff(i),
            )
        })
        .map(|(j, _)| j)
}

#[cfg(test)]
mod tests {
    use super::match_line;
    use crate::diff::DiffLine::{self, Added, Context, Header, Removed};

    fn additions(text: &[&str]) -> Vec<DiffLine> {
        text.iter()
            .enumerate()
            .map(|(i, s)| Added {
                new: i as u32,
                text: (*s).into(),
            })
            .collect()
    }

    #[test]
    fn base_number_survives_movement_and_change_of_kind() {
        let old = [Context {
            old: 8,
            new: 9,
            text: "}".into(),
        }];
        let new = [
            Context {
                old: 5,
                new: 9,
                text: "}".into(),
            },
            Removed {
                old: 8,
                text: "}".into(),
            },
        ];
        assert_eq!(match_line(&old, &new, 0), Some(1));
        assert_eq!(match_line(&new, &old, 1), Some(0));
    }

    #[test]
    fn repeated_addition_follows_its_neighbors_past_an_identical_line() {
        let old = additions(&["start", "}", "end"]);
        let new = additions(&["other", "}", "extra", "start", "}", "end"]);
        assert_eq!(match_line(&old, &new, 1), Some(4));
        assert_eq!(match_line(&new, &old, 4), Some(1));
    }

    #[test]
    fn repeated_additions_break_ties_by_working_line_number() {
        let lines = additions(&["", "", "", "", "", "", ""]);
        let old = [lines[5].clone()];
        assert_eq!(match_line(&old, &lines, 0), Some(5));
    }

    #[test]
    fn deleted_anchor_uses_closest_survivor_in_old_reading_order() {
        let old = additions(&["above", "lost", "below", "last"]);
        let new = additions(&["above", "fresh", "fresh", "below", "last"]);
        assert_eq!(match_line(&old, &new, 1), Some(3));
        assert_eq!(match_line(&old, &new[..2], 1), Some(0));
        assert_eq!(match_line(&old, &new[4..], 1), Some(0));
    }

    #[test]
    fn headers_invalid_indices_and_unrelated_rows_do_not_match() {
        let lines = [
            Header("same".into()),
            Added {
                new: 0,
                text: "same".into(),
            },
        ];
        assert_eq!(match_line(&lines, &lines, 0), None);
        assert_eq!(match_line(&lines, &lines[..1], 1), None);
        assert_eq!(match_line(&lines, &lines, usize::MAX), None);
        assert_eq!(match_line(&lines, &additions(&["new"]), 1), None);
        assert_eq!(match_line(&lines, &[], 1), None);
    }
}
