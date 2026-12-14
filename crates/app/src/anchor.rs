use std::collections::HashMap;

/// Restore the top row after refresh. Each slice lists file headers in row order.
pub fn restore_row(
    old: &[(&str, usize)],
    new: &[(&str, usize)],
    top: usize,
    total_new_rows: usize,
) -> usize {
    if new.is_empty() || total_new_rows == 0 {
        return 0;
    }

    let split = old.partition_point(|&(_, row)| row <= top);
    let Some((&(path, start), earlier)) = old[..split].split_last() else {
        return 0;
    };

    if let Some(index) = new.iter().position(|&(name, _)| name == path) {
        let end = new
            .get(index + 1)
            .map_or(total_new_rows, |&(_, row)| row.min(total_new_rows));
        return new[index]
            .1
            .saturating_add(top - start)
            .min(end.saturating_sub(1));
    }

    // Search in the old reading order even if the refresh reordered the files.
    let rows: HashMap<_, _> = new.iter().copied().collect();
    old[split..]
        .iter()
        .chain(earlier.iter().rev())
        .find_map(|(name, _)| rows.get(name).copied())
        .unwrap_or(0)
        .min(total_new_rows - 1)
}

#[cfg(test)]
mod tests {
    use super::restore_row;

    #[test]
    fn follows_the_file_and_its_offset_when_earlier_rows_change() {
        let old = [("a", 0), ("b", 5), ("c", 12)];
        let new = [("c", 0), ("a", 4), ("b", 10)];
        assert_eq!(restore_row(&old, &new, 5, 20), 10);
        assert_eq!(restore_row(&old, &new, 8, 20), 13);
        assert_eq!(restore_row(&old, &new, 14, 20), 2);
    }

    #[test]
    fn clamps_to_the_last_row_of_a_shortened_file() {
        let old = [("a", 0), ("b", 10)];
        let new = [("a", 0), ("b", 3)];
        assert_eq!(restore_row(&old, &new, 8, 4), 2);
        assert_eq!(restore_row(&old, &new, 16, 4), 3);
    }

    #[test]
    fn prefers_the_next_surviving_old_header_then_the_previous_one() {
        let old = [("a", 0), ("b", 5), ("c", 9), ("d", 12), ("e", 17)];
        let new = [("x", 0), ("e", 3), ("a", 6), ("d", 11)];
        assert_eq!(restore_row(&old, &new, 7, 20), 11);
        let new = [("x", 0), ("b", 3), ("a", 8)];
        assert_eq!(restore_row(&old, &new, 14, 20), 3);
    }

    #[test]
    fn returns_zero_without_an_anchor_or_visible_rows() {
        let files = [("a", 2)];
        assert_eq!(restore_row(&[], &files, 4, 8), 0);
        assert_eq!(restore_row(&files, &[], 4, 8), 0);
        assert_eq!(restore_row(&files, &files, 4, 0), 0);
        assert_eq!(restore_row(&files, &files, 1, 8), 0);
        assert_eq!(restore_row(&files, &[("x", 2)], 4, 8), 0);
    }
}
