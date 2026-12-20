//! Find screenshots, recordings and other media an agent names in a message.
//! The phone asks for media by message and position, never by path.

/// Most images one message can share.
pub const MAX_IMAGES: usize = 4;
/// Most videos one message can share.
pub const MAX_VIDEOS: usize = 4;

const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const VIDEOS: [&str; 4] = ["mp4", "mov", "m4v", "webm"];

/// What a shared file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
}

/// Whether `path` names an image or a video, by its extension.
pub fn kind(path: &str) -> Option<Kind> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    if IMAGES.contains(&extension.as_str()) {
        Some(Kind::Image)
    } else if VIDEOS.contains(&extension.as_str()) {
        Some(Kind::Video)
    } else {
        None
    }
}

/// Absolute image paths in `body`, in order, without repeats.
/// Accepts quoted or backticked paths, Markdown links and `file:///` URLs.
pub fn image_paths(body: &str) -> Vec<String> {
    paths(body, Kind::Image, MAX_IMAGES)
}

/// Absolute video paths in `body`, found the same way as images.
pub fn video_paths(body: &str) -> Vec<String> {
    paths(body, Kind::Video, MAX_VIDEOS)
}

/// Show Markdown links to media by their label, so long paths don't bury the
/// text. `[Menu](C:/shots/menu.mp4)` reads `Menu`. Other links stay as written.
pub fn readable(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(mid) = rest.find("](") {
        let close = rest[mid + 2..].find(')').map(|i| mid + 2 + i);
        let open = rest[..mid]
            .rfind('[')
            .filter(|&i| !rest[i..mid].contains('\n'));
        let (Some(open), Some(close)) = (open, close) else {
            out.push_str(&rest[..mid + 2]);
            rest = &rest[mid + 2..];
            continue;
        };
        let target = &rest[mid + 2..close];
        if clean(target).is_none() {
            out.push_str(&rest[..close + 1]);
            rest = &rest[close + 1..];
            continue;
        }
        let start = if open > 0 && rest.as_bytes()[open - 1] == b'!' {
            open - 1
        } else {
            open
        };
        out.push_str(&rest[..start]);
        let label = rest[open + 1..mid].trim();
        if label.is_empty() {
            out.push_str(file_name(target));
        } else {
            out.push_str(label);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The Markdown label an agent gave `path`, as in `[Menu](C:/menu.mp4)`.
pub fn label<'a>(body: &'a str, path: &str) -> Option<&'a str> {
    let at = body
        .find(&format!("]({path}"))
        .or_else(|| body.find("](file://").filter(|&i| body[i..].contains(path)))?;
    let open = body[..at].rfind('[')?;
    let text = body[open + 1..at].trim();
    (!text.is_empty() && !text.contains('\n')).then_some(text)
}

/// The last part of a path, for a label.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

fn paths(body: &str, want: Kind, max: usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut push = |raw: &str| {
        if let Some(path) = clean(raw).filter(|path| kind(path) == Some(want)) {
            if found.len() < max && !found.contains(&path) {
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
    (absolute && kind(path).is_some() && !path.contains(['\n', '\r'])).then(|| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{file_name, image_paths, label, readable, video_paths, MAX_IMAGES};

    #[test]
    fn recordings_are_found_apart_from_screenshots() {
        let body = "[Everest menu](C:/tmp/wob-1.mp4) · [Banner](C:/tmp/wob-2.MOV) and C:/s/a.png";
        assert_eq!(video_paths(body), ["C:/tmp/wob-1.mp4", "C:/tmp/wob-2.MOV"]);
        assert_eq!(image_paths(body), ["C:/s/a.png"]);
    }

    #[test]
    fn media_links_read_as_their_labels() {
        let body = "[Everest menu and map](C:/tmp/wob-1.mp4) · ![](C:/s/shot.png). See [docs](https://x.io).";
        assert_eq!(
            readable(body),
            "Everest menu and map · shot.png. See [docs](https://x.io)."
        );
        assert_eq!(readable("a [b] c](d e"), "a [b] c](d e");
        assert_eq!(file_name("C:\\a\\b.mp4"), "b.mp4");
        assert_eq!(
            label(body, "C:/tmp/wob-1.mp4"),
            Some("Everest menu and map")
        );
        assert_eq!(label(body, "C:/s/shot.png"), None);
    }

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
