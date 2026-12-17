//! Encrypt marks per repo, checkout, branch and task. Use workers and rescan after restore.
use crate::Repo;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use store_code_core::review::ReviewMarks;

const MAX_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    scope: String,
    base: String,
    marks: ReviewMarks,
}

#[derive(Clone)]
pub(crate) struct ReviewStore {
    path: PathBuf,
    scope: String,
    saved: Arc<Mutex<Saved>>,
}

struct Saved {
    generation: u64,
    digest: Option<[u8; 32]>,
}

pub(crate) fn directory() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    let local = std::env::home_dir()
        .context("Home directory is unavailable")?
        .join("Library/Application Support");
    #[cfg(not(target_os = "macos"))]
    let local = std::env::var_os("LOCALAPPDATA").context("Local app data is unavailable")?;
    let root = Path::new(&local);
    ensure!(root.is_absolute(), "Invalid local app data directory");
    Ok(root.join("STORECode").join("reviews-v1"))
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Review history exceeds 128 MiB"
    );
    Ok(Some(bytes))
}

fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

impl ReviewStore {
    pub(crate) fn open(
        dir: &Path,
        repo: &Repo,
        task: &str,
        branch: &str,
        revision: &str,
        requested: &str,
    ) -> Result<(Self, String, ReviewMarks)> {
        ensure!(!task.trim().is_empty(), "Missing review task");
        let root = repo.root().canonicalize()?;
        let common = repo.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let git_dir = repo.git(&["rev-parse", "--absolute-git-dir"])?;
        // Default HEAD keeps the original review across commits. Explicit bases get separate marks.
        let selector = if revision == "HEAD" {
            "HEAD"
        } else {
            requested
        };
        let key = serde_json::to_vec(&(
            &root,
            common.trim_end(),
            git_dir.trim_end(),
            branch,
            task,
            selector,
        ))?;
        let mut scope = String::with_capacity(64);
        for byte in digest(&key) {
            write!(scope, "{byte:02x}")?;
        }
        ensure!(
            !dir.starts_with(&root),
            "Review storage must be outside the checkout"
        );
        let path = dir.join(format!("{scope}.bin"));
        let bytes = read(&path)?;
        let saved = Saved {
            generation: 0,
            digest: bytes.as_deref().map(digest),
        };
        let (base, marks) = match bytes {
            None => (requested.to_owned(), ReviewMarks::default()),
            Some(bytes) => {
                let clear = protect(&bytes, false).context("Can't decrypt saved review")?;
                let data: Snapshot =
                    serde_json::from_slice(&clear).context("Invalid saved review")?;
                ensure!(
                    data.scope == scope
                        && data.base.len() == requested.len()
                        && data.base.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Review identity mismatch"
                );
                if data.base != requested {
                    ensure!(
                        revision == "HEAD"
                            && (data.base == repo.empty_tree()?
                                || repo
                                    .git(&["merge-base", "--is-ancestor", &data.base, requested])
                                    .is_ok()),
                        "Saved base is missing or diverged. Reopen with --base and a commit ID"
                    );
                }
                (data.base, data.marks)
            }
        };
        Ok((
            Self {
                path,
                scope,
                saved: Arc::new(Mutex::new(saved)),
            },
            base,
            marks,
        ))
    }

    /// Reject stale saves from other workers or windows.
    pub(crate) fn save(&self, generation: u64, base: &str, marks: ReviewMarks) -> Result<()> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| anyhow::anyhow!("Review storage lock failed"))?;
        if generation <= saved.generation {
            return Ok(());
        }
        let data = Snapshot {
            scope: self.scope.clone(),
            base: base.to_owned(),
            marks,
        };
        let clear = serde_json::to_vec(&data)?;
        ensure!(
            clear.len() as u64 <= MAX_BYTES,
            "Review history exceeds 128 MiB"
        );
        let bytes = protect(&clear, true).context("Can't encrypt review marks")?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "Encrypted history exceeds 128 MiB"
        );
        let dir = self.path.parent().context("Missing storage directory")?;
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.path.with_extension("lock"))?;
        lock.try_lock()
            .context("Another window is saving this review")?;
        ensure!(
            read(&self.path)?.as_deref().map(digest) == saved.digest,
            "Another window changed the saved review. Reopen this checkout"
        );
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path)
            .context("Cannot replace saved review")?;
        saved.digest = Some(digest(&bytes));
        saved.generation = generation;
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads input synchronously and allocates output on success.
    // Use the current user without prompts. Copy the result before calling LocalFree.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(!output.pbData.is_null(), "Missing DPAPI output");
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::protect;

#[cfg(not(any(windows, target_os = "macos")))]
fn protect(_bytes: &[u8], _encrypt: bool) -> Result<Vec<u8>> {
    anyhow::bail!("Encrypted review storage requires Windows or macOS")
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use crate::{changeset::Changeset, diff::DiffLine, run_git};
    use store_code_core::review::ReviewStatus;

    const FILE: &str = "report.txt";

    fn checkout(root: &Path) -> Result<Repo> {
        fs::create_dir(root)?;
        run_git(root, &["init", "-b", "main"])?;
        let repo = Repo::discover(root)?;
        repo.git(&["config", "user.email", "test@example.com"])?;
        repo.git(&["config", "user.name", "Test"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        fs::write(root.join(FILE), "base\n")?;
        repo.git(&["add", "--", FILE])?;
        repo.git(&["commit", "--no-gpg-sign", "-m", "base"])?;
        Ok(repo)
    }

    fn open(repo: &Repo, dir: &Path, revision: &str, task: &str) -> Result<Changeset> {
        let mut review = Changeset::default();
        review.refresh_at(repo.root(), revision, task, Ok(dir.to_owned()))?;
        ensure!(review.storage_error.is_none(), "{:?}", review.storage_error);
        Ok(review)
    }

    fn encrypted_file(dir: &Path) -> Result<PathBuf> {
        fs::read_dir(dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "bin"))
            .context("No encrypted snapshot written")
    }

    #[test]
    fn a_review_started_before_the_first_commit_survives_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = Repo::create_project(temp.path(), "empty")?;
        let cache = temp.path().join("cache");
        fs::write(repo.root().join(FILE), "first\n")?;
        let mut initial = open(&repo, &cache, "HEAD", "local")?;
        initial.toggle(FILE);
        initial.save_review()?;
        repo.git(&["add", FILE])?;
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
        let resumed = open(&repo, &cache, "HEAD", "local")?;
        assert_eq!(resumed.base, initial.base);
        assert_eq!(resumed.status(FILE), ReviewStatus::Reviewed);
        Ok(())
    }

    #[test]
    fn restart_keeps_pinned_base_and_exact_dirty_versions_after_agent_commit() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = checkout(&temp.path().join("project"))?;
        let cache = temp.path().join("cache");
        let file = repo.root().join(FILE);
        fs::write(&file, "staged\n")?;
        repo.git(&["add", FILE])?;
        fs::write(&file, "private draft\r\n")?;
        fs::write(repo.root().join("new.txt"), "")?;
        let base = repo.resolve_base("HEAD")?;
        let mut initial = open(&repo, &cache, "HEAD", "local")?;
        initial.toggle(FILE);
        initial.toggle("new.txt");
        // The file can change before the worker saves the mark.
        fs::write(&file, "agent fix\n")?;
        initial.save_review()?;
        let bytes = fs::read(encrypted_file(&cache)?)?;
        assert!(!bytes
            .windows(b"private draft".len())
            .any(|s| s == b"private draft"));
        assert_eq!(repo.git(&["show", ":report.txt"])?, "staged\n");
        repo.git(&["commit", "--no-gpg-sign", "-am", "agent"])?;
        let resumed = open(&repo, &cache, "HEAD", "local")?;
        assert_eq!(resumed.base, base);
        assert_eq!(resumed.status(FILE), ReviewStatus::Changed);
        assert_eq!(resumed.status("new.txt"), ReviewStatus::Reviewed);
        assert!(resumed
            .diff(FILE, true)
            .lines
            .iter()
            .any(|line| matches!(line, DiffLine::Removed {text, ..} if text == "private draft")));
        fs::write(&file, "private draft\n")?;
        assert_eq!(
            open(&repo, &cache, "HEAD", "local")?.status(FILE),
            ReviewStatus::Changed
        );
        fs::write(&file, "private draft\r\n")?;
        assert_eq!(
            open(&repo, &cache, "HEAD", "local")?.status(FILE),
            ReviewStatus::Reviewed
        );
        Ok(())
    }

    #[test]
    fn restored_deletion_reversal_requires_one_acknowledgment() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = checkout(&temp.path().join("project"))?;
        let cache = temp.path().join("cache");
        let path = repo.root().join(FILE);
        fs::remove_file(&path)?;
        let mut initial = open(&repo, &cache, "HEAD", "local")?;
        initial.toggle(FILE);
        initial.save_review()?;
        fs::write(&path, "base\n")?;
        let mut resumed = open(&repo, &cache, "HEAD", "local")?;
        assert_eq!(resumed.status(FILE), ReviewStatus::Changed);
        assert_eq!(resumed.diff(FILE, true).added, 1);
        resumed.toggle(FILE);
        resumed.save_review()?;
        assert!(open(&repo, &cache, "HEAD", "local")?.files().is_empty());
        Ok(())
    }

    #[test]
    fn independent_checkout_task_and_explicit_base_cannot_inherit_marks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let first = checkout(&temp.path().join("one"))?;
        let second = checkout(&temp.path().join("two"))?;
        let cache = temp.path().join("cache");
        let linked_path = temp.path().join("linked");
        first.add_worktree(&linked_path, "linked", "HEAD")?;
        let linked = Repo::discover(&linked_path)?;
        for repo in [&first, &second, &linked] {
            fs::write(repo.root().join(FILE), "same\n")?;
        }
        let mut review = open(&first, &cache, "HEAD", "task")?;
        review.toggle(FILE);
        review.save_review()?;
        for repo in [&linked, &second] {
            assert_eq!(
                open(repo, &cache, "HEAD", "task")?.status(FILE),
                ReviewStatus::Pending
            );
        }
        assert_eq!(
            open(&first, &cache, "HEAD", "other")?.status(FILE),
            ReviewStatus::Pending
        );
        first.git(&["commit", "--allow-empty", "--no-gpg-sign", "-m", "later"])?;
        let now = first.resolve_base("HEAD")?;
        assert_eq!(
            open(&first, &cache, &now, "task")?.status(FILE),
            ReviewStatus::Pending
        );
        assert_eq!(
            open(&first, &cache, "HEAD", "task")?.status(FILE),
            ReviewStatus::Reviewed
        );
        Ok(())
    }

    #[test]
    fn stale_workers_other_windows_and_unreadable_history_cannot_clobber_marks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = checkout(&temp.path().join("project"))?;
        let cache = temp.path().join("cache");
        fs::write(repo.root().join(FILE), "dirty\n")?;
        let mut initial = open(&repo, &cache, "HEAD", "local")?;
        let mut other = open(&repo, &cache, "HEAD", "local")?;
        initial.toggle(FILE);
        let delayed = initial.clone();
        initial.toggle(FILE);
        initial.save_review()?;
        delayed.save_review()?;
        assert_eq!(
            open(&repo, &cache, "HEAD", "local")?.status(FILE),
            ReviewStatus::Pending
        );
        other.toggle(FILE);
        assert!(other.save_review().is_err());
        let path = encrypted_file(&cache)?;
        fs::write(&path, b"truncated")?;
        let mut fallback = Changeset::default();
        fallback.refresh_at(repo.root(), "HEAD", "local", Ok(cache))?;
        assert!(fallback.storage_error.is_some());
        assert_eq!(fallback.status(FILE), ReviewStatus::Pending);
        fallback.toggle(FILE);
        fallback.save_review()?;
        assert_eq!(fs::read(path)?, b"truncated");
        Ok(())
    }
}
