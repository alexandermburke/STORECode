//! Git layer for STORE Code.
//!
//! Rule from the tech stack report: writes (worktree add/remove, commit, merge)
//! go through the git CLI so behavior always matches real git. Fast reads can
//! move to gitoxide (`gix`) later where profiling shows a need.

pub mod changeset;
pub mod context;
mod decision;
pub mod diff;
pub mod evidence;
pub mod focus;
mod guidance;
mod inventory;
pub mod line_anchor;
#[cfg(any(windows, target_os = "macos"))]
pub mod pairing;
pub mod picture;
pub mod plan;
mod priority;
pub mod related;
mod review;
mod review_store;
pub mod session;
pub mod source_text;
mod steps;
pub mod surround;
mod test_context;
pub mod watch;

pub use review::ReviewFile;

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A handle to a repository on disk.
#[derive(Debug, Clone)]
pub struct Repo {
    root: PathBuf,
}

/// One entry from `git worktree list --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
}

impl Repo {
    /// Open the repository that contains `path`.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self> {
        let out = run_git(path.as_ref(), &["rev-parse", "--show-toplevel"])?;
        Ok(Self {
            root: PathBuf::from(out.trim_end_matches(['\r', '\n'])),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn git(&self, args: &[&str]) -> Result<String> {
        run_git(&self.root, args)
    }

    pub fn current_branch(&self) -> Result<String> {
        Ok(self
            .git(&["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_string())
    }

    /// Create a worktree with a new branch based on `base`.
    pub fn add_worktree(&self, path: &Path, branch: &str, base: &str) -> Result<()> {
        let p = path.to_string_lossy();
        self.git(&["worktree", "add", "-b", branch, &p, base])?;
        Ok(())
    }

    pub fn remove_worktree(&self, path: &Path, force: bool) -> Result<()> {
        let p = path.to_string_lossy();
        if force {
            self.git(&["worktree", "remove", "--force", &p])?;
        } else {
            self.git(&["worktree", "remove", &p])?;
        }
        Ok(())
    }

    pub fn list_worktrees(&self) -> Result<Vec<Worktree>> {
        let out = self.git(&["worktree", "list", "--porcelain"])?;
        Ok(parse_worktree_list(&out))
    }

    /// File contents at a revision, or `None` if it does not exist there.
    pub fn show_file(&self, rev: &str, path: &str) -> Result<Option<String>> {
        let sha = self.resolve_base(rev)?;
        let entry = self.git(&["--literal-pathspecs", "ls-tree", "-z", &sha, "--", path])?;
        if entry.is_empty() {
            return Ok(None);
        }
        self.git(&["cat-file", "blob", &format!("{sha}:{path}")])
            .map(Some)
    }
}

fn git_command(cwd: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String> {
    let output = git_command(cwd, args)
        .output()
        .with_context(|| format!("failed to run git {}", args.join(" ")))?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout).context("Git output is not valid UTF-8")
}

fn parse_worktree_list(out: &str) -> Vec<Worktree> {
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(w) = cur.take() {
                list.push(w);
            }
            cur = Some(Worktree {
                path: PathBuf::from(p),
                head: String::new(),
                branch: None,
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(w) = cur.as_mut() {
                w.head = h.to_string();
            }
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(w) = cur.as_mut() {
                w.branch = Some(b.trim_start_matches("refs/heads/").to_string());
            }
        }
    }
    if let Some(w) = cur {
        list.push(w);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktree_porcelain() {
        let out = "worktree C:/repo\nHEAD abc\nbranch refs/heads/main\n\nworktree C:/repo/.agents/1\nHEAD def\nbranch refs/heads/agent/1\n";
        let list = parse_worktree_list(out);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].branch.as_deref(), Some("agent/1"));
    }

    #[test]
    fn worktree_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        run_git(root, &["init", "-b", "main"])?;
        run_git(root, &["config", "user.email", "test@example.com"])?;
        run_git(root, &["config", "user.name", "Test"])?;
        std::fs::write(root.join("a.txt"), "one\n")?;
        run_git(root, &["add", "."])?;
        run_git(root, &["commit", "-m", "init"])?;

        let repo = Repo::discover(root)?;
        let wt = root.join("wt1");
        repo.add_worktree(&wt, "agent/1", "main")?;
        std::fs::write(wt.join("a.txt"), "one\ntwo\n")?;

        let agent_repo = Repo::discover(&wt)?;
        assert_eq!(agent_repo.changed_files("main")?, vec!["a.txt".to_string()]);
        assert_eq!(repo.list_worktrees()?.len(), 2);

        repo.remove_worktree(&wt, true)?;
        assert_eq!(repo.list_worktrees()?.len(), 1);
        Ok(())
    }
}
