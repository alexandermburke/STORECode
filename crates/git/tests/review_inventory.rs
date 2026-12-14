use anyhow::{ensure, Result};
use std::{fs, process::Command};
use store_code_core::review::ReviewStatus;
use store_code_git::{changeset::Changeset, Repo};
use tempfile::TempDir;

const REPORT: &str = "résumé 2026.txt";
const BASE: &str = "original\n";

fn project(paths: &[&str]) -> Result<TempDir> {
    let dir = tempfile::tempdir()?;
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
    for path in paths {
        fs::write(dir.path().join(path), BASE)?;
    }
    repo.git(&["add", "."])?;
    repo.git(&["commit", "--no-gpg-sign", "-m", "base"])?;
    Ok(dir)
}

#[test]
fn inventory_separates_file_kinds_from_review_marks() -> Result<()> {
    let dir = project(&["clean.txt", "deleted.txt", REPORT])?;
    let root = dir.path();
    let mut review = Changeset::default();
    assert!(review.refresh(root, "HEAD")?);
    assert!(review.files().is_empty());
    assert_eq!(
        review.unchanged.as_slice(),
        ["clean.txt", "deleted.txt", REPORT]
    );
    assert!(!review.refresh(root, "HEAD")?);

    fs::write(root.join("added.txt"), "new\n")?;
    fs::write(root.join(REPORT), "edited\n")?;
    fs::remove_file(root.join("deleted.txt"))?;
    assert!(review.refresh(root, "HEAD")?);
    assert_eq!(review.unchanged.as_slice(), ["clean.txt"]);
    assert_eq!(review.files().len(), 3);
    for (path, kind) in [
        ("added.txt", "Added"),
        (REPORT, "Modified"),
        ("deleted.txt", "Deleted"),
    ] {
        assert!(review.files().iter().any(|file| file.path == path));
        assert_eq!(review.diff(path, false).kind, kind);
        assert_eq!(review.status(path), ReviewStatus::Pending);
    }

    review.toggle(REPORT);
    assert!(!review.refresh(root, "HEAD")?);
    assert_eq!(review.status(REPORT), ReviewStatus::Reviewed);
    assert_eq!(review.diff(REPORT, false).kind, "Modified");
    assert_eq!(review.files().len(), 3);
    assert_eq!(review.unchanged.as_slice(), ["clean.txt"]);
    Ok(())
}

#[test]
fn reverted_file_returns_to_unchanged_only_after_acknowledgment() -> Result<()> {
    let dir = project(&[REPORT])?;
    let root = dir.path();
    let mut review = Changeset::default();
    fs::write(root.join(REPORT), "draft\n")?;
    assert!(review.refresh(root, "HEAD")?);
    review.toggle(REPORT);
    assert_eq!(review.status(REPORT), ReviewStatus::Reviewed);

    fs::write(root.join(REPORT), BASE)?;
    assert!(review.refresh(root, "HEAD")?);
    assert!(review.unchanged.is_empty());
    assert_eq!(review.files().len(), 1);
    assert_eq!(review.status(REPORT), ReviewStatus::Changed);
    assert_eq!(review.diff(REPORT, false).kind, "Back to base");
    assert_eq!(review.diff(REPORT, true).kind, "Modified");

    review.toggle(REPORT);
    assert!(review.refresh(root, "HEAD")?);
    assert!(review.files().is_empty());
    assert_eq!(review.unchanged.as_slice(), [REPORT]);
    assert!(!review.refresh(root, "HEAD")?);
    Ok(())
}
