//! Find web links, files and folders in message text so they can be opened.
use std::ops::Range;

/// What a link opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A web address.
    Url(String),
    /// An absolute file or folder path on this computer.
    Path(String),
}

/// A link: the text it covers, as UTF-8 byte offsets, and what it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub target: Target,
}

/// Links in `text`, in order and without overlap. Quoted or backticked paths
/// may contain spaces. A `:line` or `:line:col` suffix stays in the text but
/// not in the path.
pub fn links(text: &str) -> Vec<Link> {
    let mut found: Vec<Link> = Vec::new();
    for quote in ['"', '`'] {
        let mut at = 0;
        for (i, part) in text.split(quote).enumerate() {
            if i % 2 == 1 {
                if let Some(link) = classify(part, at) {
                    push(&mut found, link);
                }
            }
            at += part.len() + quote.len_utf8();
        }
    }
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                if let Some(link) = token(&text[s..i], s) {
                    push(&mut found, link);
                }
                start = None;
            }
            _ => {}
        }
    }
    found.sort_by_key(|link| link.range.start);
    found
}

/// The link under `index`, a UTF-8 byte offset into the text.
pub fn at(links: &[Link], index: usize) -> Option<&Link> {
    links.iter().find(|link| link.range.contains(&index))
}

fn push(found: &mut Vec<Link>, link: Link) {
    let overlaps = found
        .iter()
        .any(|l| l.range.start < link.range.end && link.range.start < l.range.end);
    if !overlaps {
        found.push(link);
    }
}

/// A whitespace-separated word, trimmed of brackets and punctuation.
fn token(word: &str, at: usize) -> Option<Link> {
    // Markdown: [label](https://x.io)
    let (word, at) = match word.rfind("](") {
        Some(i) => (&word[i + 2..], at + i + 2),
        None => (word, at),
    };
    let lead = word.len()
        - word
            .trim_start_matches(['(', '<', '[', '\'', '"', '`'])
            .len();
    let word = &word[lead..];
    let mut end = word.len();
    while let Some(c) = word[..end].chars().next_back() {
        let unbalanced =
            c == ')' && word[..end].matches('(').count() < word[..end].matches(')').count();
        if matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '>' | ']' | '\'' | '"' | '`'
        ) || unbalanced
        {
            end -= c.len_utf8();
        } else {
            break;
        }
    }
    classify(&word[..end], at + lead)
}

fn classify(text: &str, at: usize) -> Option<Link> {
    if text.is_empty() || text.contains(['\n', '\r']) {
        return None;
    }
    let range = at..at + text.len();
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return (text.len() > 8).then(|| Link {
            range,
            target: Target::Url(text.to_owned()),
        });
    }
    if lower.starts_with("www.") && text[4..].contains('.') {
        return Some(Link {
            range,
            target: Target::Url(format!("https://{text}")),
        });
    }
    let path = match text.strip_prefix("file://") {
        Some(url) if url.as_bytes().get(2) == Some(&b':') => &url[1..],
        Some(url) => url,
        None => text,
    };
    absolute(path).then(|| Link {
        range,
        target: Target::Path(without_position(path).to_owned()),
    })
}

/// A Windows drive path, a UNC share, or a Unix path with at least two parts.
fn absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let unc = path.starts_with("\\\\") && path.len() > 2;
    let unix = path.starts_with('/')
        && !path.starts_with("//")
        && path[1..].contains('/')
        && path[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '.' || c == '_');
    drive || unc || unix
}

/// `src/main.rs:42:7` opens `src/main.rs`.
fn without_position(path: &str) -> &str {
    let mut path = path;
    for _ in 0..2 {
        match path.rsplit_once(':') {
            Some((head, tail))
                if !tail.is_empty()
                    && tail.bytes().all(|b| b.is_ascii_digit())
                    && head.len() > 2 =>
            {
                path = head;
            }
            _ => break,
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(text: &str) -> Vec<(&str, Target)> {
        links(text)
            .into_iter()
            .map(|l| (&text[l.range.clone()], l.target))
            .collect()
    }

    #[test]
    fn web_links_drop_trailing_punctuation() {
        assert_eq!(
            targets("See https://x.io/a?b=1, (https://y.dev/c) and www.zed.dev."),
            [
                (
                    "https://x.io/a?b=1",
                    Target::Url("https://x.io/a?b=1".into())
                ),
                ("https://y.dev/c", Target::Url("https://y.dev/c".into())),
                ("www.zed.dev", Target::Url("https://www.zed.dev".into())),
            ]
        );
        assert_eq!(
            targets("https://en.wikipedia.org/wiki/Rust_(language)"),
            [(
                "https://en.wikipedia.org/wiki/Rust_(language)",
                Target::Url("https://en.wikipedia.org/wiki/Rust_(language)".into())
            )]
        );
    }

    #[test]
    fn paths_and_folders_open_without_line_numbers() {
        assert_eq!(
            targets("Fixed C:\\Users\\me\\src\\main.rs:42:7 and /home/me/repo/ too."),
            [
                (
                    "C:\\Users\\me\\src\\main.rs:42:7",
                    Target::Path("C:\\Users\\me\\src\\main.rs".into())
                ),
                ("/home/me/repo/", Target::Path("/home/me/repo/".into())),
            ]
        );
        assert_eq!(
            targets("Saved \"C:\\My Shots\\menu 2.png\" and `D:/a b/`"),
            [
                (
                    "C:\\My Shots\\menu 2.png",
                    Target::Path("C:\\My Shots\\menu 2.png".into())
                ),
                ("D:/a b/", Target::Path("D:/a b/".into())),
            ]
        );
    }

    #[test]
    fn markdown_and_file_urls_link_their_targets() {
        assert_eq!(
            targets("[docs](https://x.io/d) file:///C:/a/b.txt"),
            [
                ("https://x.io/d", Target::Url("https://x.io/d".into())),
                ("file:///C:/a/b.txt", Target::Path("C:/a/b.txt".into())),
            ]
        );
    }

    #[test]
    fn plain_words_and_fractions_are_not_links() {
        assert!(links("and/or 1/2 /s src/main.rs // note http:// https:").is_empty());
    }

    #[test]
    fn the_link_under_a_click_is_found_by_offset() {
        let text = "open https://x.io now";
        let found = links(text);
        assert_eq!(at(&found, 6).map(|l| l.range.clone()), Some(5..17));
        assert!(at(&found, 2).is_none());
        assert!(at(&found, 17).is_none());
    }
}
