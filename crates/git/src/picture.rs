//! Read both versions of an image so a reviewer can see what changed.
use crate::{git_command, Repo};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Component, Path},
};

const PICTURE_LIMIT: u64 = 32 * 1024 * 1024;

/// The bytes of an image at the base and on disk, where each exists.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PictureVersions {
    pub before: Option<Vec<u8>>,
    pub now: Option<Vec<u8>>,
}

impl Repo {
    /// Pass an empty `base` when there is no starting commit yet. `before`
    /// stays empty when the image did not change.
    pub fn picture_versions(&self, base: &str, path: &str) -> Result<PictureVersions> {
        ensure!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "Expected a worktree-relative file path"
        );
        let now = self.picture_on_disk(path)?;
        let before = if base.is_empty() {
            None
        } else {
            self.picture_at(base, path)?
        };
        ensure!(before.is_some() || now.is_some(), "The file is gone");
        Ok(PictureVersions {
            before: before.filter(|old| Some(old) != now.as_ref()),
            now,
        })
    }

    fn picture_on_disk(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let root = self.root().canonicalize()?;
        let file = root.join(path);
        let Ok(metadata) = fs::symlink_metadata(&file) else {
            return Ok(None);
        };
        ensure!(metadata.is_file(), "Cannot preview links or special files");
        ensure!(
            file.canonicalize()?.starts_with(&root),
            "Outside the worktree"
        );
        check(metadata.len())?;
        Ok(Some(fs::read(file)?))
    }

    fn picture_at(&self, base: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let sha = self.resolve_base(base)?;
        let entry = self.git(&["--literal-pathspecs", "ls-tree", "-z", &sha, "--", path])?;
        // Mode, type and object ID, then a tab and the path.
        let mut fields = entry.split(['\t', ' ']);
        let (Some(mode), Some("blob"), Some(id)) = (fields.next(), fields.next(), fields.next())
        else {
            return Ok(None);
        };
        if mode == "120000" {
            return Ok(None);
        }
        let size = self.git(&["cat-file", "-s", id])?;
        check(size.trim().parse()?)?;
        // Filters restore large files that Git stores as a pointer.
        let spec = format!("{sha}:{path}");
        let output = git_command(self.root(), &["cat-file", "--filters", &spec])
            .output()
            .context("Could not run git cat-file")?;
        ensure!(output.status.success(), "Could not read the base version");
        Ok(Some(output.stdout))
    }
}

fn check(size: u64) -> Result<()> {
    ensure!(
        size <= PICTURE_LIMIT,
        "Image previews are limited to 32 MiB"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_git;

    #[test]
    fn both_versions_of_a_binary_image_are_read_exactly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        run_git(root, &["init", "-b", "main"])?;
        let repo = Repo::discover(root)?;
        repo.git(&["config", "user.email", "test@example.com"])?;
        repo.git(&["config", "user.name", "Test"])?;
        let old = vec![0x89, b'P', b'N', b'G', 0, 13, 10, 255];
        for name in ["a b.png", "gone.png", "same.png"] {
            fs::write(root.join(name), &old)?;
        }
        repo.git(&["add", "."])?;
        repo.git(&["commit", "-m", "base"])?;
        let base = repo.resolve_base("HEAD")?;
        let new = vec![1, 0, 2];
        fs::write(root.join("a b.png"), &new)?;
        fs::write(root.join("new.png"), &new)?;
        fs::remove_file(root.join("gone.png"))?;

        let read = |name: &str| repo.picture_versions(&base, name);
        let both = |before: Option<&Vec<u8>>, now: Option<&Vec<u8>>| PictureVersions {
            before: before.cloned(),
            now: now.cloned(),
        };
        assert_eq!(read("a b.png")?, both(Some(&old), Some(&new)));
        assert_eq!(read("gone.png")?, both(Some(&old), None));
        assert_eq!(read("new.png")?, both(None, Some(&new)));
        assert_eq!(read("same.png")?, both(None, Some(&old)));
        assert_eq!(
            repo.picture_versions("", "new.png")?,
            both(None, Some(&new))
        );
        assert!(read("missing.png").is_err());
        assert!(read("../outside.png").is_err());
        Ok(())
    }
}
