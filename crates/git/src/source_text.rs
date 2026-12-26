//! Keep line endings and the byte order mark on save.
use crate::{inventory::SOURCE_LIMIT, Repo};
use anyhow::{ensure, Context, Result};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path};

/// File contents and original format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceText {
    /// Original text on disk.
    pub raw: String,
    /// Editor text with LF endings and no byte order mark.
    pub text: String,
    crlf: bool,
    bom: bool,
    mixed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// The file changed on disk during editing.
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

    /// Mixed endings would change untouched lines on save.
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
    /// Pass the original text in `expected`. Use `None` only after the user confirms an overwrite.
    pub fn write_source(
        &self,
        path: &str,
        expected: Option<&str>,
        text: &str,
    ) -> Result<SaveOutcome> {
        ensure!(text.len() <= SOURCE_LIMIT, "Editing is limited to 2 MiB");
        self.save_with(path, expected, |file| file.write_all(text.as_bytes()))
    }

    fn save_with(
        &self,
        path: &str,
        expected: Option<&str>,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<SaveOutcome> {
        ensure!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "Expected a worktree-relative file path"
        );
        let root = self.root().canonicalize()?;
        let target = root.join(path);
        let parent = target.parent().context("Missing parent folder")?;
        ensure!(
            parent.canonicalize()?.starts_with(&root),
            "Outside the worktree"
        );
        let permissions = || -> Result<_> {
            match fs::symlink_metadata(&target) {
                Ok(metadata) => {
                    ensure!(metadata.is_file(), "Cannot edit links or special files");
                    Ok(Some(metadata.permissions()))
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            }
        };
        let original = permissions()?;
        let matches = || expected.is_none() || self.read_source(path).ok().as_deref() == expected;
        if !matches() {
            return Ok(SaveOutcome::Conflict);
        }
        if original.is_some() {
            // A writable directory alone must not grant permission to edit a read-only file.
            File::options().write(true).open(&target)?;
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        write(temp.as_file_mut()).context("Could not write the temporary file")?;
        if let Some(mode) = &original {
            temp.as_file().set_permissions(mode.clone())?;
        }
        temp.as_file().sync_all()?;
        // Check again after the slow I/O. Rename publishes only the complete file.
        if permissions()? != original || !matches() {
            return Ok(SaveOutcome::Conflict);
        }
        temp.persist(&target)
            .context("Could not replace the file")?;
        Ok(SaveOutcome::Saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_or_superseded_writes_never_publish_the_temporary_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        crate::run_git(dir.path(), &["init", "-b", "main"])?;
        let repo = Repo::discover(dir.path())?;
        let path = dir.path().join("script");
        fs::write(&path, "original")?;
        let failed = repo.save_with("script", Some("original"), |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("simulated write failure"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_to_string(&path)?, "original");
        let result = repo.save_with("script", Some("original"), |file| {
            file.write_all(b"mine")?;
            fs::write(&path, "concurrent edit")
        })?;
        assert_eq!(result, SaveOutcome::Conflict);
        assert_eq!(fs::read_to_string(&path)?, "concurrent edit");
        assert_eq!(fs::read_dir(dir.path())?.count(), 2); // .git and script
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn replacement_preserves_executable_permissions() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        crate::run_git(dir.path(), &["init", "-b", "main"])?;
        let repo = Repo::discover(dir.path())?;
        let path = dir.path().join("script");
        fs::write(&path, "old")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o751))?;
        assert_eq!(
            repo.write_source("script", Some("old"), "new")?,
            SaveOutcome::Saved
        );
        assert_eq!(fs::metadata(path)?.permissions().mode() & 0o777, 0o751);
        Ok(())
    }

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
