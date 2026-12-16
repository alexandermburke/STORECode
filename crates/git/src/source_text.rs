//! Edit source text without changing its line endings or byte order mark.
use crate::{inventory::SOURCE_LIMIT, Repo};
use anyhow::{ensure, Context, Result};
use std::path::{Component, Path};

/// One version of a file on disk and how to write edits back in its format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceText {
    /// Exact contents on disk.
    pub raw: String,
    /// What the editor shows, with LF line endings and no byte order mark.
    pub text: String,
    crlf: bool,
    bom: bool,
    mixed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// The file no longer matches the version the edit started from.
    Conflict,
}

impl SourceText {
    pub fn parse(raw: String) -> Self {
        let body = raw.strip_prefix('\u{feff}');
        let bom = body.is_some();
        let body = body.unwrap_or(&raw);
        let pairs = body.matches("\r\n").count();
        let feeds = body.matches('\n').count();
        let returns = body.matches('\r').count();
        Self {
            text: body.replace("\r\n", "\n"),
            crlf: pairs > 0,
            bom,
            mixed: returns != pairs || (pairs > 0 && feeds != pairs),
            raw,
        }
    }

    /// Saving a file with mixed line endings would rewrite untouched lines.
    pub fn editable(&self) -> bool {
        !self.mixed
    }

    pub fn encode(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        let body = if self.crlf {
            text.replace('\n', "\r\n")
        } else {
            text
        };
        if self.bom {
            format!("\u{feff}{body}")
        } else {
            body
        }
    }
}

impl Repo {
    /// Write an edited source file. `expected` is the version the edit started
    /// from. Pass `None` only after the user chose to overwrite a newer one.
    pub fn write_source(
        &self,
        path: &str,
        expected: Option<&str>,
        text: &str,
    ) -> Result<SaveOutcome> {
        ensure!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "Expected a worktree-relative file path"
        );
        ensure!(text.len() <= SOURCE_LIMIT, "Editing is limited to 2 MiB");
        let root = self.root().canonicalize()?;
        let target = root.join(path);
        let parent = target.parent().context("Missing parent folder")?;
        ensure!(
            parent.canonicalize()?.starts_with(&root),
            "Outside the worktree"
        );
        if let Ok(metadata) = std::fs::symlink_metadata(&target) {
            ensure!(metadata.is_file(), "Cannot edit links or special files");
        }
        if let Some(expected) = expected {
            if self.read_source(path).ok().as_deref() != Some(expected) {
                return Ok(SaveOutcome::Conflict);
            }
        }
        std::fs::write(&target, text).context("Could not save the file")?;
        Ok(SaveOutcome::Saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn edits_round_trip_line_endings_and_byte_order_marks() {
        for raw in ["", "a\nb\n", "a\r\nb\r\n", "\u{feff}a\r\nb", "no newline"] {
            let source = SourceText::parse(raw.into());
            assert!(source.editable(), "{raw:?}");
            assert!(!source.text.contains('\r'));
            assert_eq!(source.encode(&source.text), raw);
        }
        let windows = SourceText::parse("a\r\n".into());
        assert_eq!(windows.encode("a\nb\r\nc\n"), "a\r\nb\r\nc\r\n");
        for mixed in ["a\r\nb\n", "a\rb", "a\rb\r\n"] {
            assert!(!SourceText::parse(mixed.into()).editable(), "{mixed:?}");
        }
    }

    #[test]
    fn saving_never_replaces_a_newer_version_without_consent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("project");
        fs::create_dir(&root)?;
        crate::run_git(&root, &["init", "-b", "main"])?;
        let repo = Repo::discover(&root)?;
        let file = root.join("a.txt");
        fs::write(&file, "one")?;
        assert_eq!(
            repo.write_source("a.txt", Some("one"), "two")?,
            SaveOutcome::Saved
        );
        fs::write(&file, "agent")?;
        assert_eq!(
            repo.write_source("a.txt", Some("two"), "mine")?,
            SaveOutcome::Conflict
        );
        assert_eq!(fs::read_to_string(&file)?, "agent");
        repo.write_source("a.txt", None, "mine")?;
        assert_eq!(fs::read_to_string(&file)?, "mine");
        fs::remove_file(&file)?;
        assert_eq!(
            repo.write_source("a.txt", Some("mine"), "x")?,
            SaveOutcome::Conflict
        );
        assert!(!file.exists());
        assert!(repo.write_source("../outside", None, "x").is_err());
        assert!(repo.write_source("", None, "x").is_err());
        Ok(())
    }
}
