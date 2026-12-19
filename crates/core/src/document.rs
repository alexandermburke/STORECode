//! Open Markdown as a formatted page.

/// Markdown extensions. Read mode and the prose filter both use this list.
pub const MARKDOWN: [&str; 4] = ["md", "markdown", "mdown", "mkd"];

/// Prose formats with no Read mode.
const OTHER_PROSE: [&str; 2] = ["rst", "adoc"];

fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, extension)| extension)
}

/// True for Markdown files of any known extension.
pub fn markdown(path: &str) -> bool {
    extension(path).is_some_and(|e| MARKDOWN.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// Skip review marks and counts for prose. Keep MDX and text files since builds can use them.
pub fn untracked(path: &str) -> bool {
    markdown(path)
        || extension(path).is_some_and(|e| {
            OTHER_PROSE
                .iter()
                .any(|known| e.eq_ignore_ascii_case(known))
        })
}

/// Label agent instructions and plans separately. Return `None` for non-documents.
pub fn document(path: &str) -> Option<&'static str> {
    let path = path.replace('\\', "/").to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    if !markdown(name) {
        return None;
    }
    let (stem, _) = name.rsplit_once('.')?;
    let in_folder = |folder: &str| path.split('/').rev().skip(1).any(|part| part == folder);
    let agent = matches!(
        stem,
        "agents" | "claude" | "claude.local" | "gemini" | "skill" | "copilot-instructions"
    );
    if agent
        || [".claude", ".codex", ".cursor", ".agents"]
            .into_iter()
            .any(in_folder)
    {
        return Some("Agent instructions");
    }
    let words: Vec<_> = stem.split(|c: char| !c.is_alphanumeric()).collect();
    let planning = [
        "roadmap",
        "plan",
        "todo",
        "tasks",
        "task",
        "lessons",
        "spec",
        "prd",
        "design",
        "architecture",
        "requirements",
        "decisions",
        "backlog",
        "milestones",
    ];
    if in_folder("tasks") || words.iter().any(|word| planning.contains(word)) {
        return Some("Project planning");
    }
    Some("Document")
}

/// Document link destination.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Web,
    /// File relative to the repo root.
    File(String),
}

/// Resolve links relative to the document. Allow only HTTP(S) and files inside the repo.
pub fn link(from: &str, url: &str) -> Option<Target> {
    if url.starts_with("https://") || url.starts_with("http://") {
        return Some(Target::Web);
    }
    let file = url.split(['#', '?']).next().unwrap_or_default();
    if file.is_empty() || file.contains(':') || file.contains('\\') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    if !file.starts_with('/') {
        parts.extend(from.split('/'));
        parts.pop();
    }
    for part in file.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| Target::File(parts.join("/").replace("%20", " ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_is_untracked_but_build_inputs_are_not() {
        for path in ["AGENTS.md", "docs/Payments.MD", "guide.rst", "a.adoc"] {
            assert!(untracked(path), "{path}");
        }
        for path in ["src/main.rs", "page.mdx", "requirements.txt", "md"] {
            assert!(!untracked(path), "{path}");
        }
    }

    #[test]
    fn markdown_is_labeled_by_its_purpose() {
        for path in [
            "AGENTS.md",
            "app/CLAUDE.md",
            ".claude/commands/ship.md",
            "skills/x/SKILL.md",
        ] {
            assert_eq!(document(path), Some("Agent instructions"), "{path}");
        }
        for path in [
            "docs/ROADMAP.md",
            "tasks/notes.md",
            "docs/game-design.md",
            "PLAN.md",
        ] {
            assert_eq!(document(path), Some("Project planning"), "{path}");
        }
        assert_eq!(document("README.md"), Some("Document"));
        assert_eq!(document("docs/planet.markdown"), Some("Document"));
        for path in ["src/main.rs", "page.mdx", "md", "notes.txt"] {
            assert_eq!(document(path), None, "{path}");
        }
    }

    #[test]
    fn every_markdown_extension_opens_in_read_mode() {
        for path in [
            "notes.md",
            "a/b.markdown",
            "c.mdown",
            "D.MKD",
            "docs\\x.Mkd",
        ] {
            assert!(untracked(path), "{path}");
            assert_eq!(document(path), Some("Document"), "{path}");
        }
        assert_eq!(document("todo.mkd"), Some("Project planning"));
        for path in ["guide.rst", "a.adoc"] {
            assert!(untracked(path), "{path}");
            assert_eq!(document(path), None, "{path}");
        }
        assert!(!untracked("v1.2/readme"));
    }

    #[test]
    fn links_stay_in_the_repository_or_open_the_web() {
        let file = |path: &str| Some(Target::File(path.into()));
        assert_eq!(link("docs/a.md", "https://example.com"), Some(Target::Web));
        assert_eq!(link("docs/a.md", "b.md#part"), file("docs/b.md"));
        assert_eq!(link("docs/a.md", "../src/main.rs"), file("src/main.rs"));
        assert_eq!(link("docs/a.md", "/README.md"), file("README.md"));
        for url in [
            "../../x.exe",
            "file:///C:/x.exe",
            "C:/x.exe",
            "..\\..\\x.exe",
            "#part",
            "javascript:1",
        ] {
            assert_eq!(link("docs/a.md", url), None, "{url}");
        }
    }
}
