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
const REASON: &str = "Which clients implement the new service contract?";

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

    fs::write(
        root.join(LOGIC),
        "new\na\nb\nc\nd\npub trait SearchService {}\n",
    )?;
    for path in [SENSITIVE].into_iter().chain(DEFERRED) {
        fs::write(root.join(path), "updated\n")?;
    }
    fs::write(root.join(SENSITIVE), "require_permission(user, scope)?;")?;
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
fn empty_sensitive_path_has_no_decision() -> Result<()> {
    let (dir, mut review) = project()?;
    write_guide(&dir, &review.base)?;
    fs::create_dir(dir.path().join("migrations"))?;
    fs::write(dir.path().join("migrations/001.sql"), "")?;
    review.refresh(dir.path(), "HEAD")?;
    assert!(!shortlist(&review, true)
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
    fs::write(
        dir.path().join(LOGIC),
        "revised\na\nb\nc\nd\npub trait SearchService {}\n",
    )?;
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

#[test]
fn focus_can_be_empty_even_with_guidance_sensitive_names_and_new_edits() -> Result<()> {
    let (dir, mut review) = project()?;
    let root = dir.path();
    fs::write(root.join(LOGIC), "new\na\nb\nc\nd\nreturn button;\n")?;
    fs::write(root.join(SENSITIVE), "if is_admin { show_button(); }")?;
    fs::write(
        root.join("Payment.tsx"),
        "return <Button onClick={() => deleteInvoice(id)}>Delete</Button>",
    )?;
    fs::write(root.join("auth.ts"), "const message = 'requireAuth()';")?;
    fs::write(root.join("schema.test.ts"), "await db.transaction(work);")?;
    fs::write(root.join("styles.css"), "body { display: flex; }")?;
    write_guide(&dir, &review.base)?;
    review.refresh(root, "HEAD")?;
    assert!(shortlist(&review, true).is_empty());
    assert!(shortlist(&review, false).is_empty());
    assert!(review.listed(LOGIC, true));
    assert!(!review.diff(LOGIC, true).blocks[1].notes.is_empty());
    review.toggle(LOGIC);
    fs::write(root.join(LOGIC), "return updated_button;")?;
    review.refresh(root, "HEAD")?;
    assert_eq!(review.status(LOGIC), ReviewStatus::Changed);
    assert!(shortlist(&review, true).is_empty());
    Ok(())
}

#[test]
fn review_shrinks_without_backfilling_and_only_new_decisions_return() -> Result<()> {
    let (dir, mut review) = project()?;
    let root = dir.path();
    for n in 0..8 {
        fs::write(root.join(format!("{n}.sql")),
          "CREATE TABLE events (id INT);\na\nb\nc\nd\ne\nf\ng\nALTER TABLE events ADD COLUMN ts INT;")?;
    }
    review.refresh(root, "HEAD")?;
    let original = shortlist(&review, true);
    assert_eq!(original.len(), 3);
    for (i, pick) in original.iter().enumerate() {
        review.toggle(&pick.path);
        assert_eq!(shortlist(&review, true), original[i + 1..]);
        assert_eq!(shortlist(&review, false), original);
    }
    assert!(
        review
            .files()
            .iter()
            .filter(|f| review.listed(&f.path, true))
            .count()
            > 3
    );
    let path = &original[0].path;
    let contents = fs::read_to_string(root.join(path))?;
    fs::write(root.join(path), format!("{contents}\n// label"))?;
    review.refresh(root, "HEAD")?;
    assert!(shortlist(&review, true).is_empty());
    let next = if path.ends_with(".rs") {
        "pub trait MessageGateway {}"
    } else {
        "ALTER TABLE events DROP COLUMN ts;"
    };
    fs::write(root.join(path), format!("{contents}\n{next}"))?;
    review.refresh(root, "HEAD")?;
    let again = shortlist(&review, true);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].path, *path);
    Ok(())
}
