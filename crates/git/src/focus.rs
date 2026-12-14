use crate::diff::DiffLine;
use std::ops::Range;

/// Indices into one unified hunk, with UTF-8 byte ranges for paired changes.
/// A missing index is a gap. An empty range marks an insertion point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusRow {
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub before_span: Option<Range<usize>>,
    pub after_span: Option<Range<usize>>,
}

/// Align each run of removals with the following additions in display order.
pub fn focus_rows(lines: &[DiffLine]) -> Vec<FocusRow> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        match lines[i] {
            DiffLine::Header(_) => i += 1,
            DiffLine::Context { .. } => {
                rows.push(FocusRow {
                    before: Some(i),
                    after: Some(i),
                    ..FocusRow::default()
                });
                i += 1;
            }
            DiffLine::Removed { .. } | DiffLine::Added { .. } => {
                let start = i;
                while matches!(lines.get(i), Some(DiffLine::Removed { .. })) {
                    i += 1;
                }
                let mut removed = start..i;
                while let Some(DiffLine::Added { text: new, .. }) = lines.get(i) {
                    let mut row = FocusRow {
                        before: removed.next(),
                        after: Some(i),
                        ..FocusRow::default()
                    };
                    if let Some(DiffLine::Removed { text: old, .. }) = row.before.map(|j| &lines[j])
                    {
                        let (before, after) = changed_spans(old, new);
                        row.before_span = Some(before);
                        row.after_span = Some(after);
                    }
                    rows.push(row);
                    i += 1;
                }
                rows.extend(removed.map(|j| FocusRow {
                    before: Some(j),
                    ..FocusRow::default()
                }));
            }
        }
    }
    rows
}

fn changed_spans(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    // Exclude the prefix so repeated characters cannot overlap the suffix.
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    (prefix..old.len() - suffix, prefix..new.len() - suffix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::unified;

    #[test]
    fn aligns_replacements_and_keeps_context_shared() {
        let lines = unified("a\nb\nc\nd\ne\n", "a\nB\nB2\nc\nD\ne\n", 3);
        let rows = focus_rows(&lines);
        let indices: Vec<_> = rows.iter().map(|r| (r.before, r.after)).collect();
        assert_eq!(
            indices,
            [
                (Some(1), Some(1)),
                (Some(2), Some(3)),
                (None, Some(4)),
                (Some(5), Some(5)),
                (Some(6), Some(7)),
                (Some(8), Some(8)),
            ]
        );
        for i in [0, 2, 3, 5] {
            assert_eq!(rows[i].before_span, None);
            assert_eq!(rows[i].after_span, None);
        }
    }

    #[test]
    fn keeps_extra_removals_on_the_left() {
        let rows = focus_rows(&unified("one\ntwo\nthree\n", "four\nfive\n", 0));
        assert_eq!(rows[0].after, Some(4));
        assert_eq!(rows[1].after, Some(5));
        assert_eq!(
            rows[2],
            FocusRow {
                before: Some(3),
                ..FocusRow::default()
            }
        );
    }

    #[test]
    fn ignores_headers_and_leaves_one_sided_edits_unpaired() {
        assert!(focus_rows(&[]).is_empty());
        let header = DiffLine::Header("@@".into());
        assert!(focus_rows(std::slice::from_ref(&header)).is_empty());
        let rows = focus_rows(&[
            DiffLine::Removed {
                old: 0,
                text: "old".into(),
            },
            header,
            DiffLine::Added {
                new: 0,
                text: "new".into(),
            },
        ]);
        assert_eq!(
            rows,
            [
                FocusRow {
                    before: Some(0),
                    ..FocusRow::default()
                },
                FocusRow {
                    after: Some(2),
                    ..FocusRow::default()
                },
            ]
        );
    }

    #[test]
    fn highlights_whole_characters_with_shared_utf8_bytes() {
        let rows = focus_rows(&unified("π🙂é尾\n", "π🙃ê!尾\n", 0));
        assert_eq!(rows[0].before_span, Some(2..8));
        assert_eq!(rows[0].after_span, Some(2..9));
    }

    #[test]
    fn keeps_prefix_and_suffix_disjoint_for_inserts_and_deletes() {
        assert_eq!(changed_spans("abba", "abbba"), (3..3, 3..4));
        assert_eq!(changed_spans("abbba", "abba"), (3..4, 3..3));
        assert_eq!(changed_spans("", "é"), (0..0, 0..2));
    }
}
