//! Open an existing checkout or start an empty local project.
use crate::Repo;
use anyhow::{ensure, Context, Result};
use std::{fs, path::Path};

impl Repo {
    /// None means the folder is empty and needs Git setup.
    pub fn project_folder(folder: &Path) -> Result<Option<Self>> {
        match Self::discover(folder) {
            Ok(repo) => {
                repo.resolve_base("HEAD")?;
                Ok(Some(repo))
            }
            Err(_) if empty(folder)? => Ok(None),
            Err(error) => Err(error.context("Choose a Git checkout or an empty folder")),
        }
    }

    pub fn create_project(parent: &Path, name: &str) -> Result<Self> {
        ensure!(
            Path::new(name).file_name().is_some_and(|part| part == name)
                && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
                && !name.chars().any(char::is_control)
                && !name.ends_with(['.', ' '])
                && !name.eq_ignore_ascii_case(".git"),
            "Enter a single folder name"
        );
        let folder = parent.join(name);
        fs::create_dir(&folder)
            .with_context(|| format!("Could not create {}", folder.display()))?;
        Self::init_empty(&folder)
    }

    pub fn init_empty(folder: &Path) -> Result<Self> {
        // The folder can change while the confirmation is open.
        ensure!(empty(folder)?, "Choose an empty folder");
        ensure!(
            ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"]
                .iter()
                .all(|key| std::env::var_os(key).is_none()),
            "Clear Git directory overrides before starting a project"
        );
        let repo = Self {
            root: folder.to_owned(),
        };
        repo.git(&["init", "--quiet", "-b", "main"])?;
        Self::discover(folder)
    }
}

fn empty(folder: &Path) -> Result<bool> {
    Ok(fs::read_dir(folder)?.next().transpose()?.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changeset::Changeset;

    #[test]
    fn an_empty_folder_can_start_a_review_without_a_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        assert!(Repo::project_folder(path)?.is_none());
        assert!(!path.join(".git").exists());
        let repo = Repo::init_empty(path)?;
        assert_eq!(repo.current_branch()?, "main");
        assert!(repo.resolve_base("missing").is_err());
        let mut review = Changeset::default();
        review.refresh(path, "HEAD")?;
        assert!(review.files().is_empty());
        let base = review.base.clone();
        assert!(repo.git(&["rev-parse", "--verify", "HEAD"]).is_err());
        assert!(Repo::project_folder(path)?.is_some());
        fs::write(path.join("first.txt"), "first")?;
        review.refresh(path, "HEAD")?;
        assert_eq!(review.diff("first.txt", false).kind, "Added");
        repo.git(&["add", "first.txt"])?;
        assert_eq!(repo.changed_files(&base)?, ["first.txt"]);
        repo.git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--no-gpg-sign",
            "-m",
            "First",
        ])?;
        review.refresh(path, "HEAD")?;
        assert_eq!(review.base, base);
        assert_eq!(review.files().len(), 1);
        assert!(repo.changed_files("HEAD")?.is_empty());
        Ok(())
    }

    #[test]
    fn create_only_uses_a_fresh_child_folder() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let parent = dir.path();
        for invalid in ["", ".", "..", ".git", "a/b", r"a\b", "C:other"] {
            assert!(Repo::create_project(parent, invalid).is_err());
        }
        let repo = Repo::create_project(parent, "Project 2")?;
        assert_eq!(
            repo.root().canonicalize()?,
            parent.join("Project 2").canonicalize()?
        );
        assert!(Repo::create_project(parent, "Project 2").is_err());
        assert!(Repo::init_empty(parent).is_err());
        assert!(Repo::project_folder(parent).is_err());
        assert!(!parent.join(".git").exists());
        let sub = repo.root().join("sub");
        fs::create_dir(&sub)?;
        assert_eq!(Repo::project_folder(&sub)?.unwrap().root(), repo.root());
        Ok(())
    }
}
