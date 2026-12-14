//! Read-only source context. Rows align by distance from the selected lines,
//! without claiming that two nearby lines form a diff pair.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextRow {
    pub old: Option<(usize, String)>,
    pub new: Option<(usize, String)>,
}

/// Targets and output line numbers start at one. A missing or invalid target
/// leaves that side blank. Only copy the lines that will be displayed.
pub fn context_lines(
    before: Option<&str>,
    after: Option<&str>,
    old_line: Option<usize>,
    new_line: Option<usize>,
    radius: usize,
) -> Vec<ContextRow> {
    let window = |source: Option<&str>, target: Option<usize>| {
        let (Some(text), Some(line)) = (source, target.filter(|&n| n > 0)) else {
            return (0, Vec::new());
        };
        let start = (line - 1).saturating_sub(radius);
        let lead = line - 1 - start;
        let rows: Vec<_> = text
            .lines()
            .enumerate()
            .skip(start)
            .take(line.saturating_add(radius) - start)
            .map(|(index, text)| (index + 1, text.to_owned()))
            .collect();
        if rows.len() <= lead {
            (0, Vec::new())
        } else {
            (lead, rows)
        }
    };
    let (old_lead, old) = window(before, old_line);
    let (new_lead, new) = window(after, new_line);
    let old_pad = new_lead.saturating_sub(old_lead);
    let new_pad = old_lead.saturating_sub(new_lead);
    let count = (old_pad + old.len()).max(new_pad + new.len());
    let mut old = old.into_iter();
    let mut new = new.into_iter();
    (0..count)
        .map(|row| ContextRow {
            old: if row >= old_pad { old.next() } else { None },
            new: if row >= new_pad { new.next() } else { None },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unequal_edges_keep_the_selected_lines_together() {
        let rows = context_lines(
            Some("old\r\nnext\r\n"),
            Some("a\nb\nnew\n"),
            Some(1),
            Some(3),
            2,
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].old, None);
        assert_eq!(rows[0].new, Some((1, "a".into())));
        assert_eq!(rows[2].old, Some((1, "old".into())));
        assert_eq!(rows[2].new, Some((3, "new".into())));
        assert_eq!(rows[3].old, Some((2, "next".into())));
        assert_eq!(rows[3].new, None);
    }

    #[test]
    fn missing_and_out_of_range_targets_are_blank() {
        assert!(context_lines(None, Some("x"), Some(1), Some(0), 0).is_empty());
        assert!(context_lines(Some("x"), Some("y"), None, Some(usize::MAX), usize::MAX).is_empty());
        let rows = context_lines(None, Some("a\n\nc"), None, Some(2), 0);
        assert_eq!(
            rows,
            [ContextRow {
                old: None,
                new: Some((2, String::new()))
            }]
        );
        let rows = context_lines(Some("a\nb"), None, Some(2), None, usize::MAX);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn large_input_returns_only_requested_window() {
        let text = "value\r\n".repeat(100_000);
        let rows = context_lines(Some(&text), None, Some(90_000), None, 20);
        assert_eq!(rows.len(), 41);
        assert_eq!(rows[0].old, Some((89_980, "value".into())));
        assert_eq!(rows[40].old, Some((90_020, "value".into())));
    }
}
