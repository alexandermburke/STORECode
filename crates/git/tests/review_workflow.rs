use anyhow::{ensure, Result};
use std::{fs, process::Command};
use store_code_core::review::ReviewStatus;
use store_code_git::{changeset::Changeset, diff::DiffLine, Repo};
use tempfile::TempDir;

const FILE: &str = "report.txt";

fn project(base: &str) -> Result<(TempDir, Repo, Changeset)> {
    let dir = tempfile::tempdir()?;
    // Repo::discover requires an initialized repository.
    let init = Command::new("git")
        .current_dir(dir.path())
        .args(["init", "-b", "main"])
        .output()?;
    ensure!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let repo = Repo::discover(dir.path())?;
    repo.git(&["config", "user.name", "Test"])?;
    repo.git(&["config", "user.email", "test@example.com"])?;
    repo.git(&["config", "core.autocrlf", "false"])?;
    fs::write(repo.root().join(FILE), base)?;
    repo.git(&["add", "--", FILE])?;
    repo.git(&["commit", "--no-gpg-sign", "-m", "base"])?;

    fs::write(repo.root().join(FILE), "draft\n")?;
    let mut review = Changeset::default();
    review.refresh(repo.root(), "HEAD")?;
    assert_eq!(review.status(FILE), ReviewStatus::Pending);
    Ok((dir, repo, review))
}

fn assert_edit(lines: &[DiffLine], before: &str, after: &str) {
    assert!(
        matches!(
            lines,
            [DiffLine::Header(_), DiffLine::Removed { text: old, .. }, DiffLine::Added { text: new, .. }]
                if old == before && new == after
        ),
        "unexpected diff: {lines:?}"
    );
}

#[test]
fn identical_paths_and_contents_have_independent_project_marks() -> Result<()> {
    let (_dir_a, a, mut first) = project("base\n")?;
    let (_dir_b, b, mut second) = project("base\n")?;
    first.toggle(FILE);
    second.refresh(b.root(), "HEAD")?;
    assert_eq!(second.status(FILE), ReviewStatus::Pending);

    second.toggle(FILE);
    fs::write(a.root().join(FILE), "revised\n")?;
    first.refresh(a.root(), "HEAD")?;
    second.refresh(b.root(), "HEAD")?;
    assert_eq!(first.status(FILE), ReviewStatus::Changed);
    assert_eq!(second.status(FILE), ReviewStatus::Reviewed);
    Ok(())
}

#[test]
fn agent_commits_preserve_the_pinned_base_and_last_reviewed_version() -> Result<()> {
    let (_dir, repo, mut review) = project("base\n")?;
    let base = repo.resolve_base("HEAD")?;
    review.toggle(FILE);
    repo.git(&["commit", "--no-gpg-sign", "-am", "draft"])?;
    review.refresh(repo.root(), "HEAD")?;
    assert_eq!(review.status(FILE), ReviewStatus::Reviewed);

    fs::write(repo.root().join(FILE), "fixed\n")?;
    repo.git(&["commit", "--no-gpg-sign", "-am", "fix"])?;
    review.refresh(repo.root(), "HEAD")?;
    assert_ne!(repo.resolve_base("HEAD")?, base);
    assert_eq!(review.base, base);
    assert_eq!(review.status(FILE), ReviewStatus::Changed);
    assert_edit(&review.diff(FILE, false).lines, "base", "fixed");
    assert_edit(&review.diff(FILE, true).lines, "draft", "fixed");
    Ok(())
}

#[test]
fn reversal_remains_visible_until_acknowledged_even_with_a_clean_diff() -> Result<()> {
    let (_dir, repo, mut review) = project("base\n")?;
    review.toggle(FILE);
    fs::write(repo.root().join(FILE), "base\n")?;
    assert!(repo.changed_files(&review.base)?.is_empty());
    review.refresh(repo.root(), "HEAD")?;
    assert_eq!(review.status(FILE), ReviewStatus::Changed);
    assert!(review.diff(FILE, false).lines.is_empty());
    assert_edit(&review.diff(FILE, true).lines, "draft", "base");

    review.toggle(FILE);
    assert!(review.files().is_empty());
    review.refresh(repo.root(), "HEAD")?;
    assert!(review.files().is_empty());
    Ok(())
}

#[test]
fn failed_refresh_preserves_snapshot_diffs_and_marks_for_retry() -> Result<()> {
    let (_dir, repo, mut review) = project("base\n")?;
    review.toggle(FILE);
    let files = review.files().to_vec();
    let base = review.base.clone();

    // Discovery and branch lookup succeed, but the pinned commit is absent.
    let (_other_dir, other, _) = project("unrelated\n")?;
    other.git(&["switch", "-c", "other"])?;
    assert!(review.refresh(other.root(), "HEAD").is_err());
    assert_eq!(review.base, base);
    assert_eq!(review.branch, "main");
    assert_eq!(review.files(), files);
    assert_eq!(review.status(FILE), ReviewStatus::Reviewed);
    assert_edit(&review.diff(FILE, false).lines, "base", "draft");

    fs::write(repo.root().join(FILE), "fixed\n")?;
    review.refresh(repo.root(), "HEAD")?;
    assert_eq!(review.status(FILE), ReviewStatus::Changed);
    assert_edit(&review.diff(FILE, true).lines, "draft", "fixed");
    Ok(())
}
