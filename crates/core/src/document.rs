//! Markdown documents that open as a formatted page instead of code.

/// Prose that is read, not reviewed. It gets no review mark and never counts
/// as pending. MDX and plain text stay tracked, since both can drive a build.
pub fn untracked(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["md", "markdown", "mdown", "mkd", "rst", "adoc"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// What kind of document a path is, or `None` for code and other files.
/// Instructions for agents and planning documents get their own label.
pub fn document(path: &str) -> Option<&'static str> {
    let path = path.replace('\\', "/").to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    let stem = name
        .strip_suffix(".md")
        .or_else(|| name.strip_suffix(".markdown"))?;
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

/// Where a link in a document leads.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Web,
    /// A repository-relative file.
    File(String),
}

/// Resolve a link from the document at `from`. Other schemes and paths that
/// leave the repository lead nowhere, so a document cannot start a program.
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
