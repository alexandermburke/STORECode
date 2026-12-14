/// Find the next or previous change in ascending header rows, wrapping at either end.
/// Skip all headers on the current row before wrapping.
pub fn next_header(headers: &[usize], current: usize, backwards: bool) -> Option<usize> {
    if backwards {
        let end = headers.partition_point(|&row| row < current);
        headers[..end].last().or(headers.last()).copied()
    } else {
        let start = headers.partition_point(|&row| row <= current);
        headers.get(start).or(headers.first()).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::next_header;

    #[test]
    fn skips_headers_on_the_current_row() {
        let headers = [2, 7, 7, 13];
        assert_eq!(next_header(&headers, 7, false), Some(13));
        assert_eq!(next_header(&headers, 7, true), Some(2));
    }

    #[test]
    fn selects_the_nearest_header_in_each_direction() {
        let headers = [2, 7, 13, 18];
        assert_eq!(next_header(&headers, 9, false), Some(13));
        assert_eq!(next_header(&headers, 9, true), Some(7));
    }

    #[test]
    fn wraps_at_and_beyond_the_edges() {
        let headers = [2, 7, 13];
        assert_eq!(next_header(&headers, 13, false), Some(2));
        assert_eq!(next_header(&headers, usize::MAX, false), Some(2));
        assert_eq!(next_header(&headers, 2, true), Some(13));
        assert_eq!(next_header(&headers, 0, true), Some(13));
    }

    #[test]
    fn handles_empty_and_single_change_diffs() {
        for backwards in [false, true] {
            assert_eq!(next_header(&[], 0, backwards), None);
            assert_eq!(next_header(&[0], 0, backwards), Some(0));
        }
    }
}
