//! Load evidence per worktree. Only the CLI runs checks, with explicit arguments.
use crate::Repo;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use store_code_core::review::ReviewFile;

const MAX_RECORD: usize = 4 * 1024 * 1024;
const MAX_LOG: usize = 16 * 1024;
/// Match the team goal limit. Agents read long goals from the relay.
const MAX_GOAL: usize = 64 * 1024;
const USAGE: &str = "store-code review --base REVISION goal TEXT | walkthrough TEXT | check -- PROGRAM ARGS... | record-edit PATH TOOL_EVENT_ID";
type Hash = [u8; 32];

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub goal: String,
    pub walkthrough: String,
    pub checks: Vec<Check>,
    pub authors: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub success: bool,
    pub stale: bool,
    pub output: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    goal: String,
    walkthrough: String,
    checks: Vec<Run>,
    edits: BTreeMap<String, Edit>,
}

#[derive(Serialize, Deserialize)]
struct Run {
    args: Vec<String>,
    exit: Option<i32>,
    revision: Option<Hash>,
    changed: bool,
    output: String,
}

#[derive(Serialize, Deserialize)]
struct Edit {
    agent: String,
    event: String,
    #[serde(default)]
    executable: bool,
    hash: Hash,
}

// Git sorts net changes, including nonignored untracked files.
// Length and presence keep paths, empty files and deletions distinct.
fn revision(base: &str, files: &[ReviewFile]) -> Option<Hash> {
    let mut hash = Sha256::new();
    hash.update(base.as_bytes());
    for file in files {
        if file.issue.is_some() {
            return None;
        }
        hash.update((file.path.len() as u64).to_le_bytes());
        hash.update(file.path.as_bytes());
        // Preserve existing hashes for deletions (0) and non-executable files (1).
        let mode = match (&file.after, file.executable) {
            (None, _) => 0,
            (Some(_), false) => 1,
            (Some(_), true) => 2,
        };
        hash.update([mode]);
        if let Some(text) = &file.after {
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
        }
    }
    Some(hash.finalize().into())
}

fn location(repo: &Repo, base: &str) -> Result<PathBuf> {
    ensure!(
        matches!(base.len(), 40 | 64) && base.bytes().all(|b| b.is_ascii_hexdigit()),
        "Expected a pinned commit"
    );
    let name = format!("store-code-evidence-{base}.json");
    let path = repo.git(&["rev-parse", "--git-path", &name])?;
    Ok(repo.root().join(path.trim_end_matches(['\r', '\n'])))
}

fn read(path: &Path) -> Result<Record> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Record::default()),
        other => other?,
    };
    ensure!(meta.is_file(), "Evidence must be a regular file");
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_RECORD as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_RECORD, "Evidence exceeds 4 MiB");
    serde_json::from_slice(&bytes).context("Invalid review evidence")
}

// Lock only the record update so tools can run in parallel. Readers get a complete record.
fn update(path: &Path, apply: impl FnOnce(&mut Record)) -> Result<()> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut record = read(path)?;
    apply(&mut record);
    let bytes = serde_json::to_vec(&record)?;
    ensure!(bytes.len() <= MAX_RECORD, "Evidence exceeds 4 MiB");
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = (|| -> io::Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.context("Could not publish review evidence")
}

/// Pass the net snapshot before adding re-review entries.
pub fn load(repo: &Repo, base: &str, files: &[ReviewFile]) -> Result<Evidence> {
    let record = read(&location(repo, base)?)?;
    let mut evidence = Evidence {
        goal: record.goal,
        walkthrough: record.walkthrough,
        ..Evidence::default()
    };
    if !record.checks.is_empty() {
        let current = revision(base, files);
        for run in record.checks {
            let name = run
                .args
                .iter()
                .map(|arg| {
                    if arg.is_empty() || arg.contains(char::is_whitespace) || arg.contains('"') {
                        format!("{arg:?}")
                    } else {
                        arg.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            evidence.checks.push(Check {
                name,
                success: run.exit == Some(0),
                stale: run.changed || current.is_none() || run.revision != current,
                output: run.output,
            });
        }
    }
    for file in files {
        if let (Some(edit), Some(after), None) =
            (record.edits.get(&file.path), &file.after, &file.issue)
        {
            let digest: Hash = Sha256::digest(after.as_bytes()).into();
            if edit.hash == digest && edit.executable == file.executable {
                evidence.authors.insert(
                    file.path.clone(),
                    format!("{} (self-reported, event {})", edit.agent, edit.event),
                );
            }
        }
    }
    Ok(evidence)
}

// Drain the pipe even after the preview fills so checks can finish.
fn capture(mut reader: impl Read) -> io::Result<String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(MAX_LOG as u64 + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > MAX_LOG;
    bytes.truncate(MAX_LOG);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        io::copy(&mut reader, &mut io::sink())?;
        text.push_str("\n[Output truncated]");
    }
    Ok(text)
}

fn check(repo: &Repo, base: &str, path: &Path, args: &[String]) -> Result<()> {
    let program = args.first().context(USAGE)?;
    ensure!(
        args.iter().map(String::len).sum::<usize>() <= 8192,
        "Check command exceeds 8192 bytes"
    );
    let before = revision(base, &repo.review_files(base)?);
    let (reader, writer) = io::pipe()?;
    let mut child = Command::new(program)
        .args(&args[1..])
        .current_dir(repo.root())
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()
        .with_context(|| format!("Could not run {program}"))?;
    let log = capture(reader);
    let status = child.wait()?;
    let output = format!("{status}\n{}", log?);
    let after = repo.review_files(base);
    let changed =
        before.is_none() || after.as_ref().ok().and_then(|files| revision(base, files)) != before;
    let run = Run {
        args: args.to_owned(),
        exit: status.code(),
        revision: before,
        changed,
        output,
    };
    update(path, |record| {
        record.checks.insert(0, run);
        record.checks.truncate(12);
    })?;
    after?;
    ensure!(status.success(), "Check failed with {status}");
    ensure!(
        !changed,
        "Source changed or could not be verified. Check recorded as stale."
    );
    Ok(())
}

fn execute(repo: &Repo, base: &str, args: &[String], agent: Option<&str>) -> Result<()> {
    let path = location(repo, base)?;
    let (action, tail) = args.split_first().context(USAGE)?;
    match action.as_str() {
        "goal" | "walkthrough" => {
            let text = tail.join(" ");
            ensure!(
                !text.trim().is_empty() && text.len() <= 8192,
                "Expected 1 to 8192 bytes of text"
            );
            update(&path, |record| {
                if action == "goal" {
                    record.goal = text;
                } else {
                    record.walkthrough = text;
                }
            })
        }
        "record-edit" => {
            let [name, event] = tail else { bail!(USAGE) };
            let agent = agent.context("record-edit requires STORE_CODE_AGENT_ID")?;
            for id in [agent, event.as_str()] {
                ensure!(
                    !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control),
                    "Expected a nonempty agent and tool event ID"
                );
            }
            let file = repo
                .review_files(base)?
                .into_iter()
                .find(|file| file.path == *name && file.issue.is_none())
                .context("Expected a changed, readable file at a repository-relative Git path")?;
            let text = file
                .after
                .context("Cannot record an edit for a deleted file")?;
            let edit = Edit {
                agent: agent.into(),
                event: event.clone(),
                executable: file.executable,
                hash: Sha256::digest(text.as_bytes()).into(),
            };
            update(&path, |record| {
                record.edits.insert(name.clone(), edit);
            })
        }
        "check" if tail.first().is_some_and(|arg| arg == "--") => {
            check(repo, base, &path, &tail[1..])
        }
        _ => bail!(USAGE),
    }
}

pub fn save_text(root: &Path, base: &str, goal: &str, walkthrough: &str) -> Result<()> {
    ensure!(
        goal.len() <= MAX_GOAL && walkthrough.len() <= 8192,
        "Use up to 64 KiB for the goal and 8192 bytes for the walkthrough"
    );
    let path = location(&Repo::discover(root)?, base)?;
    update(&path, |record| {
        record.goal = goal.to_owned();
        record.walkthrough = walkthrough.to_owned();
    })
}

/// Update just the goal to preserve concurrent walkthrough edits.
pub fn save_goal(root: &Path, base: &str, goal: &str) -> Result<()> {
    ensure!(goal.len() <= MAX_GOAL, "Use up to 64 KiB for the goal");
    let path = location(&Repo::discover(root)?, base)?;
    update(&path, |record| record.goal = goal.to_owned())
}

pub fn run(args: impl IntoIterator<Item = String>) -> Result<()> {
    let mut args = args.into_iter();
    let first = args.next();
    if matches!(first.as_deref(), None | Some("help" | "-h" | "--help")) {
        println!("{USAGE}");
        return Ok(());
    }
    ensure!(first.as_deref() == Some("--base"), USAGE);
    let rev = args.next().context(USAGE)?;
    let repo = Repo::discover(".")?;
    let base = repo.resolve_base(&rev)?;
    execute(
        &repo,
        &base,
        &args.collect::<Vec<_>>(),
        std::env::var("STORE_CODE_AGENT_ID").ok().as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Result<(tempfile::TempDir, Repo, String)> {
        let dir = tempfile::tempdir()?;
        crate::run_git(dir.path(), &["init", "-b", "main"])?;
        let repo = Repo::discover(dir.path())?;
        repo.git(&[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=Test",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ])?;
        let base = repo.resolve_base("HEAD")?;
        fs::write(dir.path().join("changed.txt"), "alpha\r\n")?;
        Ok((dir, repo, base))
    }

    #[test]
    fn saving_the_goal_keeps_the_walkthrough() -> Result<()> {
        let (dir, repo, base) = setup()?;
        save_text(dir.path(), &base, "old goal", "what changed")?;
        save_goal(dir.path(), &base, "team goal\nwith details")?;
        let saved = load(&repo, &base, &[])?;
        assert_eq!(saved.goal, "team goal\nwith details");
        assert_eq!(saved.walkthrough, "what changed");
        // Long team goals still reach review notes.
        let long = "x".repeat(MAX_GOAL);
        save_goal(dir.path(), &base, &long)?;
        assert_eq!(load(&repo, &base, &[])?.goal, long);
        save_goal(dir.path(), &base, &saved.goal)?;
        assert!(save_goal(dir.path(), &base, &"x".repeat(MAX_GOAL + 1)).is_err());
        assert_eq!(load(&repo, &base, &[])?.goal, saved.goal);
        Ok(())
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn attribution_is_explicit_and_bound_to_path_and_exact_bytes() -> Result<()> {
        let (_dir, repo, base) = setup()?;
        let edit = args(&["record-edit", "changed.txt", "tool-123"]);
        assert!(execute(&repo, &base, &edit, None).is_err());
        assert!(execute(
            &repo,
            &base,
            &args(&["record-edit", "changed.txt", " "]),
            Some("worker")
        )
        .is_err());
        execute(&repo, &base, &edit, Some("worker"))?;
        execute(&repo, &base, &args(&["goal", "Improve", "coverage"]), None)?;
        execute(&repo, &base, &args(&["walkthrough", "Added tests"]), None)?;
        let files = repo.review_files(&base)?;
        let view = load(&repo, &base, &files)?;
        assert_eq!(view.goal, "Improve coverage");
        assert_eq!(view.walkthrough, "Added tests");
        assert_eq!(
            view.authors["changed.txt"],
            "worker (self-reported, event tool-123)"
        );
        assert_eq!(load(&repo, &"a".repeat(40), &files)?, Evidence::default());
        fs::write(repo.root().join("changed.txt"), "alpha\n")?;
        fs::write(repo.root().join("other.txt"), "alpha\r\n")?;
        assert!(load(&repo, &base, &repo.review_files(&base)?)?
            .authors
            .is_empty());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn chmod_invalidates_review_checks_and_attribution_until_reverted() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        use store_code_core::review::{ReviewSession, ReviewStatus};
        let (_dir, repo, base) = setup()?;
        let path = repo.root().join("changed.txt");
        repo.git(&["config", "core.filemode", "true"])?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        for tracked in [false, true] {
            if tracked {
                repo.git(&["add", "changed.txt"])?;
            }
            let mut session = ReviewSession::default();
            session.replace(repo.review_files(&base)?);
            session.toggle("changed.txt");
            execute(
                &repo,
                &base,
                &args(&["record-edit", "changed.txt", "event"]),
                Some("worker"),
            )?;
            execute(
                &repo,
                &base,
                &args(&["check", "--", "git", "--version"]),
                None,
            )?;
            for (mode, changed) in [(0o755, true), (0o644, false)] {
                fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
                let files = repo.review_files(&base)?;
                let evidence = load(&repo, &base, &files)?;
                assert_eq!(evidence.checks[0].stale, changed);
                assert_eq!(evidence.authors.is_empty(), changed);
                session.replace(files);
                let expected = if changed {
                    ReviewStatus::Changed
                } else {
                    ReviewStatus::Reviewed
                };
                assert_eq!(session.status("changed.txt"), expected);
            }
        }
        Ok(())
    }

    #[test]
    fn check_results_follow_source_and_mutating_checks_stay_stale() -> Result<()> {
        let (_dir, repo, base) = setup()?;
        let view = || load(&repo, &base, &repo.review_files(&base)?);
        assert!(execute(&repo, &base, &args(&["check", "git", "--version"]), None).is_err());
        execute(
            &repo,
            &base,
            &args(&["check", "--", "git", "--version"]),
            None,
        )?;
        let snapshot = view()?;
        assert!(snapshot.checks[0].success);
        assert!(!snapshot.checks[0].stale);
        assert!(snapshot.checks[0].output.contains("git version"));
        fs::write(repo.root().join("changed.txt"), "second")?;
        assert!(view()?.checks[0].stale);
        fs::write(repo.root().join("changed.txt"), "alpha\r\n")?;
        assert!(!view()?.checks[0].stale);
        assert!(execute(
            &repo,
            &base,
            &args(&["check", "--", "git", "rev-parse", "--verify", "missing-ref"]),
            None
        )
        .is_err());
        assert!(!view()?.checks[0].success);
        assert!(execute(
            &repo,
            &base,
            &args(&["check", "--", "git", "archive", "-o", "result.zip", "HEAD"]),
            None
        )
        .is_err());
        let snapshot = view()?;
        assert!(snapshot.checks[0].success && snapshot.checks[0].stale);
        assert!(snapshot.checks.iter().all(|c| c.stale));
        fs::remove_file(repo.root().join("result.zip"))?;
        assert!(view()?.checks[0].stale);
        Ok(())
    }

    #[test]
    fn bounded_log_and_distinct_revisions() -> Result<()> {
        let output = capture(vec![b'a'; MAX_LOG * 4].as_slice())?;
        assert!(output.ends_with("[Output truncated]"));
        assert!(output.len() < MAX_LOG + 64);
        let mut files = [ReviewFile {
            path: "a".into(),
            before: Some("base".into()),
            after: None,
            base_executable: false,
            executable: false,
            issue: None,
        }];
        let deletion = revision("base", &files);
        files[0].after = Some(String::new());
        assert_ne!(deletion, revision("base", &files));
        files[0].issue = Some("Unavailable".into());
        assert_eq!(revision("base", &files), None);
        Ok(())
    }
}
