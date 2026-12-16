//! List indexed paths without loading their contents into the review snapshot.
use super::{review::read_working_file, Repo};
use anyhow::{ensure, Result};
use std::path::{Component, Path};

pub(crate) const SOURCE_LIMIT: usize = 2 * 1024 * 1024;
/// Caps for ignored listings, so a huge build folder cannot stall the UI.
const IGNORED_LIMIT: usize = 5000;
const FOLDER_LIMIT: usize = 2000;

impl Repo {
    /// Include clean files and collapse multiple index stages for a conflicted path.
    pub fn tracked_paths(&self) -> Result<Vec<String>> {
        let raw = self.git(&["ls-files", "--cached", "-z"])?;
        Ok(index_paths(&raw))
    }

    /// Files and folders Git ignores, such as `node_modules`. Git does not look
    /// inside ignored folders, which are listed once with a trailing slash.
    pub fn ignored_entries(&self) -> Result<Vec<String>> {
        let raw = self.git(&[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])?;
        let mut paths = index_paths(&raw);
        paths.truncate(IGNORED_LIMIT);
        Ok(paths)
    }

    /// The immediate children of a worktree-relative folder, read from disk
    /// for browsing ignored folders. Folders end with a slash. Bounded.
    pub fn list_folder(&self, folder: &str) -> Result<Vec<String>> {
        let folder = folder.trim_end_matches('/');
        ensure!(
            !folder.is_empty()
                && Path::new(folder)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "Expected a worktree-relative folder"
        );
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.root().join(folder))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            // Do not follow links out of the worktree.
            let kind = entry.file_type()?;
            let dir = kind.is_dir() && !kind.is_symlink();
            out.push(format!("{folder}/{name}{}", if dir { "/" } else { "" }));
            if out.len() == FOLDER_LIMIT {
                break;
            }
        }
        out.sort_unstable();
        Ok(out)
    }

    /// Read one worktree-relative source file at its current on-disk version.
    pub fn read_source(&self, path: &str) -> Result<String> {
        ensure!(
            Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "Expected a worktree-relative file path"
        );
        let root = self.root().canonicalize()?;
        let mut budget = SOURCE_LIMIT;
        read_working_file(&root, path, &mut budget)
    }
}

fn index_paths(raw: &str) -> Vec<String> {
    let mut paths: Vec<_> = raw.split_terminator('\0').map(str::to_owned).collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_git;
    use std::fs;

    #[test]
    fn ignored_folders_are_listed_once_and_browsed_on_demand() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        run_git(root, &["init", "-b", "main"])?;
        let repo = Repo::discover(root)?;
        fs::write(root.join(".gitignore"), "node_modules/\n*.log\n")?;
        fs::create_dir_all(root.join("app/node_modules/react"))?;
        fs::write(root.join("app/node_modules/react/index.js"), "x")?;
        fs::write(root.join("app/node_modules/a.txt"), "x")?;
        fs::write(root.join("debug.log"), "x")?;
        fs::write(root.join("kept.txt"), "x")?;
        fs::create_dir_all(root.join("app/src"))?;
        fs::write(root.join("app/src/main.ts"), "x")?;
        repo.git(&["add", "--", "app/src/main.ts"])?;
        assert_eq!(repo.ignored_entries()?, ["app/node_modules/", "debug.log"]);
        assert_eq!(
            repo.list_folder("app/node_modules/")?,
            ["app/node_modules/a.txt", "app/node_modules/react/"]
        );
        assert!(repo.list_folder("../outside").is_err());
        assert!(repo.list_folder("").is_err());
        Ok(())
    }

    #[test]
    fn index_stages_collapse_without_splitting_names_on_newlines() {
        assert_eq!(index_paths("z\0a\nb\0z\0"), ["a\nb", "z"]);
        assert!(index_paths("").is_empty());
    }

    #[test]
    fn clean_tracked_sources_are_listed_and_read_on_demand() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        run_git(root, &["init", "-b", "main"])?;
        let repo = Repo::discover(root)?;
        repo.git(&["config", "user.email", "test@example.com"])?;
        repo.git(&["config", "user.name", "Test"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        let source = "source files/café.txt";
        fs::create_dir(root.join("source files"))?;
        fs::write(root.join(source), "résumé\n")?;
        fs::write(root.join(".gitignore"), "ignored.txt\n")?;
        repo.git(&["add", "--", ".gitignore", source])?;
        repo.git(&["commit", "--no-gpg-sign", "-m", "base"])?;
        fs::write(root.join("ignored.txt"), "ignored")?;
        fs::write(root.join("untracked.txt"), "untracked")?;

        assert_eq!(repo.tracked_paths()?, [".gitignore", source]);
        assert_eq!(repo.read_source(source)?, "résumé\n");
        fs::write(root.join(source), "updated\r\n")?;
        assert_eq!(repo.read_source(source)?, "updated\r\n");
        Ok(())
    }

    #[test]
    fn source_reads_reject_invalid_text_oversized_files_and_parent_paths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("project");
        fs::create_dir(&root)?;
        run_git(&root, &["init", "-b", "main"])?;
        let repo = Repo::discover(&root)?;
        let file = root.join("file");
        fs::write(&file, [0xff])?;
        assert!(repo.read_source("file").is_err());
        fs::write(&file, b"a\0b")?;
        assert!(repo.read_source("file").is_err());
        fs::write(&file, vec![b'x'; SOURCE_LIMIT + 1])?;
        assert!(repo.read_source("file").is_err());
        fs::write(dir.path().join("outside"), "outside")?;
        assert!(repo.read_source("../outside").is_err());
        Ok(())
    }
}
