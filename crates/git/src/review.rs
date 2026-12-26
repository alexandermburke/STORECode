//! Compare each path to the base commit. Include staged, unstaged and nonignored untracked files.

use super::{git_command, Repo};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Stdio;

const MAX_FILE: usize = 2 * 1024 * 1024;
const MAX_SNAPSHOT: usize = 32 * 1024 * 1024;

pub use store_code_core::review::ReviewFile;

#[derive(Default)]
struct Change {
    old_blob: Option<String>,
    base_executable: bool,
    executable: Option<bool>,
    deleted: bool,
    unsupported: bool,
}

impl Repo {
    /// Pin the empty tree until the first real commit, even on SHA-256 repos.
    pub(crate) fn empty_tree(&self) -> Result<String> {
        Ok(self
            .git(&["hash-object", "-t", "tree", "--stdin"])?
            .trim()
            .to_owned())
    }

    /// Pin the base before agents can move HEAD.
    pub fn resolve_base(&self, rev: &str) -> Result<String> {
        let result = self.git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ]);
        if let Ok(sha) = result {
            return Ok(sha.trim().to_owned());
        }
        // Only a missing branch counts. Keep errors for broken refs and bad revisions.
        if rev == "HEAD" {
            if let Ok(head) = self.git(&["symbolic-ref", "--quiet", "HEAD"]) {
                let head = head.trim();
                if head.starts_with("refs/heads/")
                    && git_command(self.root(), &["show-ref", "--verify", "--quiet", head])
                        .output()?
                        .status
                        .code()
                        == Some(1)
                {
                    return self.empty_tree();
                }
            }
        } else if matches!(rev.len(), 40 | 64) && rev == self.empty_tree()? {
            return Ok(rev.to_owned());
        }
        result
    }

    fn changes(&self, base: &str) -> Result<BTreeMap<String, Change>> {
        let sha = self.resolve_base(base)?;
        // Raw output gives the old blob ID. Split renames to keep one path per record.
        let raw = self.git(&[
            "diff",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
            &sha,
            "--",
        ])?;
        let mut changes = BTreeMap::new();
        let mut fields = raw.split_terminator('\0');
        while let Some(header) = fields.next() {
            let path = fields.next().context("Missing Git diff path")?;
            let mut parts = header.trim_start_matches(':').split_whitespace();
            let old_mode = parts.next().context("Missing old mode")?;
            let new_mode = parts.next().context("Missing new mode")?;
            let blob = parts.next().context("Missing base blob")?;
            let unsupported = [old_mode, new_mode]
                .iter()
                .any(|m| !matches!(*m, "100644" | "100755" | "000000"));
            changes.insert(
                path.to_owned(),
                Change {
                    old_blob: (old_mode != "000000").then(|| blob.to_owned()),
                    base_executable: old_mode == "100755",
                    executable: (new_mode != "000000").then_some(new_mode == "100755"),
                    deleted: new_mode == "000000",
                    unsupported,
                },
            );
        }
        let untracked = self.git(&["ls-files", "-z", "--others", "--exclude-standard"])?;
        for path in untracked.split_terminator('\0') {
            // An untracked file can replace a staged deletion.
            changes.entry(path.to_owned()).or_default().deleted = false;
        }
        Ok(changes)
    }

    /// Report unreadable files individually. A failed scan must return an error.
    pub fn review_files(&self, base: &str) -> Result<Vec<ReviewFile>> {
        let changes = self.changes(base)?;
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let root = self.root().canonicalize()?;
        let mut budget = MAX_SNAPSHOT;
        let mut files = Vec::with_capacity(changes.len());

        // Use one process. Drain each blob before asking for the next to avoid deadlock.
        let mut child = git_command(self.root(), &["cat-file", "--batch-command"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The app's own stderr is invalid after it drops its console.
            .stderr(Stdio::null())
            .spawn()
            .context("Starting git cat-file")?;
        let result = (|| -> Result<()> {
            let mut input = child.stdin.take().context("Missing Git input")?;
            let mut output = BufReader::new(child.stdout.take().context("Missing Git output")?);
            for (path, change) in changes {
                let mut file = ReviewFile {
                    path,
                    before: None,
                    after: None,
                    base_executable: change.base_executable,
                    executable: change.executable.unwrap_or_default(),
                    issue: None,
                };
                let read = (|| -> Result<()> {
                    ensure!(!change.unsupported, "Cannot preview links or submodules");
                    if let Some(id) = &change.old_blob {
                        file.before = Some(read_blob(id, &mut input, &mut output, &mut budget)?);
                    }
                    if !change.deleted {
                        let (text, executable) = working_version(&root, &file.path, &mut budget)?;
                        file.after = Some(text);
                        // Untracked paths have no Git mode, including recreated staged deletions.
                        file.executable = change.executable.unwrap_or(executable);
                    }
                    Ok(())
                })();
                if let Err(error) = read {
                    file.issue = Some(format!("{error:#}"));
                }
                files.push(file);
            }
            Ok(())
        })();
        let status = child.wait()?;
        result?;
        ensure!(status.success(), "git cat-file exited with {status}");
        Ok(files)
    }

    /// NUL separators keep Git from quoting whitespace or Unicode.
    pub fn changed_files(&self, base: &str) -> Result<Vec<String>> {
        Ok(self.changes(base)?.into_keys().collect())
    }
}

fn check_size(size: usize, budget: usize) -> Result<()> {
    ensure!(size <= MAX_FILE, "Preview limited to 2 MiB per version");
    ensure!(size <= budget, "Review exceeds the 32 MiB preview budget");
    Ok(())
}

fn decode(bytes: Vec<u8>, budget: &mut usize) -> Result<String> {
    check_size(bytes.len(), *budget)?;
    ensure!(!bytes.contains(&0), "Binary file");
    let text = String::from_utf8(bytes).context("File is not UTF-8 text")?;
    *budget -= text.len();
    Ok(text)
}

pub(crate) fn read_working_file(root: &Path, name: &str, budget: &mut usize) -> Result<String> {
    Ok(working_version(root, name, budget)?.0)
}

fn working_version(root: &Path, name: &str, budget: &mut usize) -> Result<(String, bool)> {
    let path = root.join(name);
    let metadata = fs::symlink_metadata(&path).context("Cannot inspect working file")?;
    ensure!(metadata.is_file(), "Cannot preview links or special files");
    ensure!(
        path.canonicalize()?.starts_with(root),
        "Outside the worktree"
    );
    check_size(metadata.len().try_into()?, *budget)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)?;
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o100 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    Ok((decode(bytes, budget)?, executable))
}

fn read_blob(
    id: &str,
    input: &mut impl Write,
    output: &mut impl BufRead,
    budget: &mut usize,
) -> Result<String> {
    // Check size first to keep large binaries out of the pipe.
    let mut line = String::new();
    writeln!(input, "info {id}")?;
    output.read_line(&mut line)?;
    let Some(size) = line.trim_end().strip_prefix(&format!("{id} blob ")) else {
        bail!("Missing base blob {id}");
    };
    let size = size.parse::<usize>()?;
    check_size(size, *budget)?;
    writeln!(input, "contents {id}")?;
    let mut header = String::new();
    output.read_line(&mut header)?;
    ensure!(header == line, "Base object changed during read");
    let mut bytes = vec![0; size + 1];
    output.read_exact(&mut bytes)?;
    ensure!(bytes.pop() == Some(b'\n'), "Truncated base object");
    decode(bytes, budget)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_git;

    #[test]
    fn snapshot_keeps_commits_and_working_changes_against_pinned_base() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        run_git(root, &["init", "-b", "main"])?;
        let repo = Repo::discover(root)?;
        repo.git(&["config", "user.email", "test@example.com"])?;
        repo.git(&["config", "user.name", "Test"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        fs::write(root.join("name with spaces.txt"), "base\n")?;
        fs::write(root.join("empty"), "")?;
        fs::write(root.join("gone"), "old")?;
        fs::write(root.join(".gitignore"), "ignored\n")?;
        repo.git(&["add", "."])?;
        repo.git(&["commit", "-m", "base"])?;
        let base = repo.resolve_base("HEAD")?;

        fs::write(root.join("added"), "")?;
        fs::remove_file(root.join("empty"))?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-m", "agent"])?;
        fs::write(root.join("name with spaces.txt"), "staged\n")?;
        fs::remove_file(root.join("gone"))?;
        repo.git(&["add", "-A"])?;
        fs::write(root.join("gone"), "restored")?;
        fs::write(root.join("name with spaces.txt"), "changed\r\n")?;
        fs::write(root.join("ignored"), "secret")?;
        fs::write(root.join("café.txt"), "hi")?;
        fs::write(root.join("binary"), [0, 1])?;
        fs::write(root.join("oversized"), vec![0; MAX_FILE + 1])?;
        let files = repo.review_files(&base)?;
        assert_eq!(files.len(), 7);
        let find = |path: &str| files.iter().find(|f| f.path == path).unwrap();
        for (path, before, after) in [
            ("added", None, Some("")),
            ("café.txt", None, Some("hi")),
            ("empty", Some(""), None),
            ("gone", Some("old"), Some("restored")),
            ("name with spaces.txt", Some("base\n"), Some("changed\r\n")),
        ] {
            let file = find(path);
            assert_eq!(file.issue, None, "{path}");
            assert_eq!(file.before.as_deref(), before, "{path}");
            assert_eq!(file.after.as_deref(), after, "{path}");
        }
        assert!(find("binary").issue.is_some());
        assert!(find("oversized").issue.is_some());
        assert!(repo.review_files("invalid-base").is_err());
        Ok(())
    }

    #[test]
    fn rejects_invalid_utf8_and_limits_total_memory() -> Result<()> {
        let mut budget = 2;
        assert!(decode(vec![255], &mut budget).is_err());
        assert_eq!(decode(vec![65, 66], &mut budget)?, "AB");
        assert!(decode(vec![67], &mut budget).is_err());
        Ok(())
    }
}
