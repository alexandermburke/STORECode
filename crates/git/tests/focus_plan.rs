use anyhow::{ensure, Result};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fmt::Write, fs, process::Command};
use store_code_core::review::ReviewStatus;
use store_code_git::{changeset::Changeset, plan::shortlist, Repo};
use tempfile::TempDir;

const LOGIC: &str = "display.rs";
const SENSITIVE: &str = "permissions.rs";
const DEFERRED: [&str; 3] = ["README.md", "api.generated.ts", "Cargo.lock"];
const REASON: &str = "Check the final label";

fn project() -> Result<(TempDir, Changeset)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let init = Command::new("git")
        .current_dir(root)
        .args(["init", "-b", "main"])
        .output()?;
    ensure!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let repo = Repo::discover(root)?;
    repo.git(&["config", "user.name", "Test"])?;
    repo.git(&["config", "user.email", "test@example.com"])?;
    repo.git(&["config", "core.autocrlf", "false"])?;

    // Four unchanged lines separate two edits in the same display hunk.
    fs::write(root.join(LOGIC), "old\na\nb\nc\nd\nend\n")?;
    for path in [SENSITIVE].into_iter().chain(DEFERRED) {
        fs::write(root.join(path), "original\n")?;
    }
    repo.git(&["add", "-f", "."])?;
    repo.git(&["commit", "--no-gpg-sign", "-m", "base"])?;

    fs::write(root.join(LOGIC), "new\na\nb\nc\nd\nfinal\n")?;
    for path in [SENSITIVE].into_iter().chain(DEFERRED) {
        fs::write(root.join(path), "updated\n")?;
    }
    let mut review = Changeset::default();
    review.refresh(root, "HEAD")?;
    Ok((dir, review))
}

fn write_guide(dir: &TempDir, base: &str) -> Result<()> {
    let mut hash = String::new();
    for byte in Sha256::digest(fs::read(dir.path().join(LOGIC))?).iter() {
        write!(&mut hash, "{byte:02x}")?;
    }
    let guide = json!({
        "base": base,
        "notes": [
            {"path": LOGIC, "line": 2, "reason": "Context only", "sha256": hash},
            {"path": LOGIC, "line": 6, "reason": REASON, "sha256": hash}
        ]
    });
    fs::write(
        dir.path().join(".git/store-code-review.json"),
        guide.to_string(),
    )?;
    Ok(())
}

fn assert_pending(review: &Changeset) {
    assert_eq!(review.files().len(), 5);
    for file in review.files() {
        assert_eq!(
            review.status(&file.path),
            ReviewStatus::Pending,
            "{}",
            file.path
        );
    }
}

#[test]
fn documents_take_no_mark_and_stay_out_of_the_queue() -> Result<()> {
    let (dir, mut review) = project()?;
    let path = "payments.MD";
    fs::write(dir.path().join(path), "delete credentials")?;
    review.refresh(dir.path(), "HEAD")?;
    assert!(!review.listed(path, true));
    assert!(review.listed(path, false));
    assert!(!shortlist(&review, true).iter().any(|p| p.path == path));
    assert!(review.has_change(path));
    review.toggle(path);
    assert_eq!(review.status(path), ReviewStatus::Pending);
    // Six files changed. Only the four that are not Markdown get a mark.
    assert_eq!(review.mark_all(), 4);
    assert_eq!(review.status(path), ReviewStatus::Pending);
    assert_eq!(review.status(LOGIC), ReviewStatus::Reviewed);
    Ok(())
}

#[test]
fn empty_sensitive_path_stays_in_focus_even_with_agent_suggestions() -> Result<()> {
    let (dir, mut review) = project()?;
    write_guide(&dir, &review.base)?;
    fs::create_dir(dir.path().join("migrations"))?;
    fs::write(dir.path().join("migrations/001.sql"), "")?;
    review.refresh(dir.path(), "HEAD")?;
    assert!(shortlist(&review, true)
        .iter()
        .any(|pick| pick.path == "migrations/001.sql"));
    Ok(())
}

#[test]
fn focus_defers_noise_without_hiding_full_diffs_or_marking_files() -> Result<()> {
    let (_dir, review) = project()?;
    for since in [false, true] {
        let picks = shortlist(&review, since);
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].path, SENSITIVE);
        assert_eq!(picks[1].path, LOGIC);
        for path in DEFERRED {
            assert!(review.files().iter().any(|file| file.path == path));
            let diff = review.diff(path, since);
            assert_eq!((diff.removed, diff.added), (1, 1));
        }
    }
    assert_pending(&review);
    Ok(())
}

#[test]
fn exact_added_line_leads_without_displacing_sensitive_changes() -> Result<()> {
    let (dir, mut review) = project()?;
    write_guide(&dir, &review.base)?;
    assert!(review.refresh(dir.path(), "HEAD")?);
    assert!(review.guide_error.is_none());
    let picks = shortlist(&review, true);
    assert_eq!(picks.len(), 2);
    assert_eq!(picks[0].path, LOGIC);
    assert_eq!(picks[0].block, 1);
    assert_eq!(picks[1].path, SENSITIVE);
    let steps = &review.diff(LOGIC, true).blocks;
    assert!(steps[0].notes.is_empty());
    assert_eq!(steps[1].notes, [(6, REASON.to_owned())]);
    assert_pending(&review);
    Ok(())
}

#[test]
fn wrong_base_and_stale_file_bytes_disable_guidance() -> Result<()> {
    let (dir, mut review) = project()?;
    let unguided = shortlist(&review, true);
    write_guide(&dir, &"0".repeat(review.base.len()))?;
    review.refresh(dir.path(), "HEAD")?;
    assert!(review.guide_error.is_none());
    assert_eq!(shortlist(&review, true), unguided);

    write_guide(&dir, &review.base)?;
    assert!(review.refresh(dir.path(), "HEAD")?);
    assert_eq!(shortlist(&review, true)[0].path, LOGIC);

    // Keep the nominated line identical. Only the file digest should invalidate it.
    fs::write(dir.path().join(LOGIC), "revised\na\nb\nc\nd\nfinal\n")?;
    assert!(review.refresh(dir.path(), "HEAD")?);
    assert_eq!(shortlist(&review, true), unguided);
    assert!(review
        .diff(LOGIC, true)
        .blocks
        .iter()
        .all(|step| step.notes.is_empty()));
    assert_pending(&review);
    Ok(())
}
