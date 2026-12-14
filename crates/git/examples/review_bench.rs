//! Time the review engine on the four repositories from New-ReviewBenchmarks.ps1.
//! Run with cargo run -p store_code_git --example review_bench -- <repo-1> ... <repo-4>.
//! These are sequential scans with fresh in-memory state, excluding UI and watcher latency.
use anyhow::{ensure, Context, Result};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use store_code_core::review::ReviewStatus;
use store_code_git::{changeset::Changeset, diff::DiffLine, plan::shortlist, Repo};

const TRIALS: usize = 5;
const EDIT: &str = "005.txt";

struct Fixture {
    root: PathBuf,
    base: String,
}

fn fixture(path: &Path, number: usize) -> Result<Fixture> {
    let repo = Repo::discover(path)?;
    let root = repo.root().to_owned();
    ensure!(
        root.canonicalize()? == path.canonicalize()? && root.ends_with(format!("repo-{number}")),
        "Expected the root of fixture repo-{number}"
    );
    let git = root.join(".git");
    let marker = git.join("store-code-benchmark-base");
    ensure!(
        fs::symlink_metadata(&git)?.is_dir() && fs::symlink_metadata(&marker)?.is_file(),
        "Expected a local benchmark marker"
    );
    let base = repo.resolve_base("HEAD")?;
    ensure!(
        fs::read_to_string(marker)? == base,
        "Benchmark base changed"
    );
    ensure!(
        repo.git(&["diff", "--cached", "--name-only", "HEAD"])?
            .is_empty(),
        "Index has edits"
    );
    ensure!(
        repo.tracked_paths()? == (1..=100).map(name).collect::<Vec<_>>(),
        "Unexpected inventory"
    );
    Ok(Fixture { root, base })
}

fn name(n: usize) -> String {
    format!("{n:03}.txt")
}

fn contents(prefix: &str) -> String {
    (1..=50).map(|i| format!("{prefix} {i}\n")).collect()
}

fn verify(review: &Changeset, fixture: &Fixture, old: &str, draft: &str) -> Result<()> {
    ensure!(
        review.base == fixture.base && review.files().len() == 100,
        "Unexpected fixture snapshot"
    );
    for (i, file) in review.files().iter().enumerate() {
        ensure!(
            file.path == name(i + 1)
                && file.issue.is_none()
                && file.before.as_deref() == Some(old)
                && file.after.as_deref() == Some(draft),
            "Fixture differs at {}. Restore the benchmark before running.",
            file.path
        );
    }
    Ok(())
}

// Write a complete replacement in the same directory. Never truncate a linked
// file or overwrite an unexpected edit when restoring after a failed scan.
fn replace(path: &Path, expected: &str, next: &str) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Missing parent")?)?;
    temp.write_all(next.as_bytes())?;
    ensure!(
        fs::symlink_metadata(path)?.is_file() && fs::read(path)? == expected.as_bytes(),
        "Refusing to overwrite unexpected contents of {}",
        path.display()
    );
    temp.persist(path)?;
    Ok(())
}

fn scan(review: &mut Changeset, root: &Path) -> Result<()> {
    review.refresh(root, "HEAD")?;
    std::hint::black_box(shortlist(review, true));
    Ok(())
}

fn re_review(review: &mut Changeset, root: &Path, draft: &str) -> Result<Duration> {
    for i in 1..=10 {
        review.toggle(&name(i));
        ensure!(
            review.status(&name(i)) == ReviewStatus::Reviewed,
            "Missing review mark"
        );
    }
    let path = root.join(EDIT);
    let revision = draft.replace("new 25\n", "updated 25\n");
    replace(&path, draft, &revision)?;
    let start = Instant::now();
    let result = scan(review, root);
    let elapsed = start.elapsed();
    replace(&path, &revision, draft).context("Could not restore repo-1/005.txt")?;
    result?;

    for i in 1..=10 {
        let expected = if i == 5 {
            ReviewStatus::Changed
        } else {
            ReviewStatus::Reviewed
        };
        ensure!(
            review.status(&name(i)) == expected,
            "Unexpected review status for {}",
            name(i)
        );
    }
    let diff = review.diff(EDIT, true);
    ensure!(
        diff.added == 1
            && diff.removed == 1
            && diff
                .lines
                .iter()
                .any(|l| matches!(l, DiffLine::Added { new:24, text } if text=="updated 25"))
            && diff
                .lines
                .iter()
                .any(|l| matches!(l, DiffLine::Removed { old:24, text } if text=="new 25")),
        "Expected a one-line change at line 25"
    );
    Ok(elapsed)
}

fn report(label: &str, mut samples: [Duration; TRIALS]) {
    samples.sort_unstable();
    let [min, _, median, _, max] = samples.map(milliseconds);
    println!("{label} (ms) median {median:.3}, range {min:.3} to {max:.3}");
}

fn milliseconds(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    ensure!(
        args.len() == 4,
        "Pass repo-1 through repo-4 in order from New-ReviewBenchmarks.ps1"
    );
    let fixtures = args
        .iter()
        .enumerate()
        .map(|(i, path)| fixture(Path::new(path), i + 1))
        .collect::<Result<Vec<_>>>()?;
    let old = contents("old");
    let draft = contents("new");
    let mut first = [Duration::ZERO; TRIALS];
    let mut all = first;
    let mut again = first;
    println!("trial,first_project_ms,four_projects_including_first_ms,re_review_ms");
    for trial in 0..TRIALS {
        let mut projects: [Changeset; 4] = Default::default();
        let start = Instant::now();
        for (i, (review, fixture)) in projects.iter_mut().zip(&fixtures).enumerate() {
            scan(review, &fixture.root)?;
            if i == 0 {
                first[trial] = start.elapsed();
            }
        }
        all[trial] = start.elapsed();
        for (review, fixture) in projects.iter().zip(&fixtures) {
            verify(review, fixture, &old, &draft)?;
        }
        again[trial] = re_review(&mut projects[0], &fixtures[0].root, &draft)?;
        println!(
            "{},{:.3},{:.3},{:.3}",
            trial + 1,
            milliseconds(first[trial]),
            milliseconds(all[trial]),
            milliseconds(again[trial])
        );
    }
    report("First project", first);
    report("Four projects including first", all);
    report("Re-review", again);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_clobber_an_unexpected_edit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(EDIT);
        fs::write(&file, "local edit")?;
        assert!(replace(&file, "expected", "replacement").is_err());
        assert_eq!(fs::read_to_string(file)?, "local edit");
        Ok(())
    }
}
