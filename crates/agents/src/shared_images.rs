//! Find screenshots and other images an agent names in a message.
//! The phone asks for an image by message and position, never by path.

/// Most images one message can share.
pub const MAX_IMAGES: usize = 4;

const EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Absolute image paths in `body`, in order, without repeats.
/// Accepts quoted or backticked paths, Markdown links and `file:///` URLs.
pub fn image_paths(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut push = |raw: &str| {
        if let Some(path) = clean(raw) {
            if found.len() < MAX_IMAGES && !found.contains(&path) {
                found.push(path);
            }
        }
    };
    // Quoted paths may contain spaces.
    for quote in ['"', '`'] {
        for (i, part) in body.split(quote).enumerate() {
            if i % 2 == 1 {
                push(part);
            }
        }
    }
    for word in body.split_whitespace() {
        // Markdown: ![shot](C:/path/shot.png)
        let word = word.rsplit_once("](").map_or(word, |(_, link)| link);
        push(word);
    }
    // Keep the order the paths appear in the message.
    found.sort_by_key(|path| body.find(path.as_str()).unwrap_or(usize::MAX));
    found
}

fn clean(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['(', '<', '[', '\'', '"', '`'])
        .trim_end_matches([')', '>', ']', '\'', '"', '`', ',', ';', '.', ':', '!', '?']);
    // file:///home/a.png keeps its slash. file:///C:/a.png drops it.
    let path = match trimmed.strip_prefix("file://") {
        Some(url) if url.as_bytes().get(2) == Some(&b':') => &url[1..],
        Some(url) => url,
        None => trimmed,
    };
    let bytes = path.as_bytes();
    let absolute = (bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
        || path.starts_with("\\\\")
        || (path.starts_with('/') && !path.starts_with("//"));
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    (absolute && EXTENSIONS.contains(&extension.as_str()) && !path.contains(['\n', '\r']))
        .then(|| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{image_paths, MAX_IMAGES};

    #[test]
    fn finds_windows_and_unix_screenshots() {
        let body = "Saved C:\\Users\\me\\shot.png, and /tmp/after.JPG.";
        assert_eq!(
            image_paths(body),
            ["C:\\Users\\me\\shot.png", "/tmp/after.JPG"]
        );
    }

    #[test]
    fn quoted_paths_keep_their_spaces() {
        let body = "Screenshot at \"C:\\My Shots\\menu 2.png\" and `D:/a b/c.webp`";
        assert_eq!(
            image_paths(body),
            ["C:\\My Shots\\menu 2.png", "D:/a b/c.webp"]
        );
    }

    #[test]
    fn markdown_links_and_file_urls_work() {
        let body = "![menu](C:/shots/menu.png) or file:///C:/shots/menu.png and file:///home/a.gif";
        assert_eq!(image_paths(body), ["C:/shots/menu.png", "/home/a.gif"]);
    }

    #[test]
    fn relative_paths_folders_and_other_files_are_ignored() {
        let body = "See shots/a.png, C:\\shots\\, notes.txt, //server.png and https://x.io/a.png";
        assert!(image_paths(body).is_empty());
    }

    #[test]
    fn repeats_are_dropped_and_the_count_is_capped() {
        let many: Vec<String> = (0..8).map(|i| format!("C:\\s\\{i}.png")).collect();
        let body = format!("{} C:\\s\\0.png", many.join(" "));
        let found = image_paths(&body);
        assert_eq!(found.len(), MAX_IMAGES);
        assert_eq!(found[0], "C:\\s\\0.png");
    }
}
