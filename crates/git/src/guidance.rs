//! Treat agent notes as untrusted. Only use manifest paths as lookup keys, never for file reads.

use crate::Repo;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guide {
    by_path: BTreeMap<String, Vec<Note>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    base: String,
    notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Note {
    path: String,
    sha256: String,
    line: usize,
    reason: String,
}

fn digest(text: &str) -> String {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()).iter() {
        write!(&mut hash, "{byte:02x}").expect("writing to a String");
    }
    hash
}

fn plain(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
    })
}

impl Note {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.path.len() <= 4096
                && plain(&self.path)
                && !self.path.contains(['\\', ':'])
                && self
                    .path
                    .split('/')
                    .all(|part| !matches!(part, "" | "." | "..")
                        && !part.eq_ignore_ascii_case(".git")),
            "Expected a relative Git path in review guide"
        );
        ensure!(self.line > 0, "Review guide lines start at 1");
        ensure!(
            !self.reason.trim().is_empty()
                && self.reason.chars().count() <= 280
                && plain(&self.reason),
            "Expected a plain text reason up to 280 characters"
        );
        Ok(())
    }
}

fn location(repo: &Repo) -> Result<PathBuf> {
    let name = repo.git(&["rev-parse", "--git-path", "store-code-review.json"])?;
    Ok(repo.root().join(name.trim_end_matches(['\r', '\n'])))
}

// Keep agent notes for different review bases independent, like review evidence.
// The PowerShell importer still publishes a single worktree-wide guide.
fn scoped(path: &Path, base: &str) -> Result<PathBuf> {
    ensure!(
        matches!(base.len(), 40 | 64) && base.bytes().all(|b| b.is_ascii_hexdigit()),
        "Expected a pinned commit"
    );
    Ok(path.with_file_name(format!("store-code-review-{base}.json")))
}

fn read(path: &Path) -> Result<Option<Manifest>> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        result => result.context("Cannot inspect review guide")?,
    };
    ensure!(metadata.is_file(), "Review guide must be a regular file");
    ensure!(metadata.len() <= MAX_BYTES, "Review guide exceeds 256 KiB");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Review guide exceeds 256 KiB"
    );
    let manifest: Manifest = serde_json::from_slice(&bytes).context("Invalid review guide JSON")?;
    ensure!(
        manifest.notes.len() <= 256,
        "Review guide exceeds 256 notes"
    );
    for note in &manifest.notes {
        ensure!(
            note.sha256.len() == 64 && note.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "Expected a SHA-256 digest in review guide"
        );
        note.validate()?;
    }
    Ok(Some(manifest))
}

impl Repo {
    /// Merge a note using the review guide format and lock convention. Only the
    /// explicit tool argument is read from disk, never paths in the manifest.
    pub fn review_note(&self, base: &str, path: &str, line: usize, reason: &str) -> Result<()> {
        let base = self.resolve_base(base)?;
        let mut note = Note {
            path: path.to_owned(),
            sha256: String::new(),
            line,
            reason: reason.trim().to_owned(),
        };
        note.validate()?;
        let text = self.read_source(path)?;
        let before = self.show_file(&base, path)?.unwrap_or_default();
        let index = u32::try_from(line - 1)?;
        ensure!(
            !crate::imports::Imports::scan(path, &text).contains(index)
                && crate::diff::hunks(&before, &text)
                    .iter()
                    .any(|h| h.after.contains(&index)),
            "Choose a changed, non-import line in the current file"
        );
        note.sha256 = digest(&text);

        let target = scoped(&location(self)?, &base)?;
        let lock = target.with_extension("json.lock");
        fs::File::create_new(&lock)
            .context("Review guide busy. Retry after the other agent finishes")?;
        let _cleanup = tempfile::TempPath::try_from_path(lock)?;
        let mut manifest = match read(&target)? {
            Some(previous) => {
                ensure!(
                    previous.base == base,
                    "Review guide belongs to another base"
                );
                previous
            }
            None => Manifest {
                base,
                notes: Vec::new(),
            },
        };
        // Replace an earlier explanation for this line. Never carry another
        // explanation forward by relabeling it with a newer file digest.
        manifest.notes.retain(|n| {
            n.path != path || (n.line != line && n.sha256.eq_ignore_ascii_case(&note.sha256))
        });
        manifest.notes.push(note);
        ensure!(
            manifest.notes.len() <= 256,
            "Review guide exceeds 256 notes"
        );
        let bytes = serde_json::to_vec(&manifest)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "Review guide exceeds 256 KiB"
        );
        let mut temp =
            tempfile::NamedTempFile::new_in(target.parent().context("Missing Git directory")?)?;
        temp.write_all(&bytes)?;
        temp.persist(target)?;
        Ok(())
    }
}

impl Guide {
    pub fn load(repo: &Repo, base: &str) -> Result<Self> {
        let mut guide = Self::default();
        let shared = location(repo)?;
        for path in [scoped(&shared, base)?, shared] {
            let Some(manifest) = read(&path)? else {
                continue;
            };
            if manifest.base == base {
                for note in manifest.notes {
                    guide
                        .by_path
                        .entry(note.path.clone())
                        .or_default()
                        .push(note);
                }
            }
        }
        Ok(guide)
    }

    /// Match every byte, including CRLF, before showing a note.
    pub fn for_file<'a>(&'a self, path: &str, after: Option<&str>) -> Vec<(usize, &'a str)> {
        let (Some(notes), Some(text)) = (self.by_path.get(path), after) else {
            return Vec::new();
        };
        let hash = digest(text);
        let lines = text.lines().count();
        notes
            .iter()
            .filter(|n| n.line <= lines && n.sha256.eq_ignore_ascii_case(&hash))
            .map(|n| (n.line, n.reason.as_str()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guide_binds_notes_to_base_path_exact_contents_and_existing_lines() -> Result<()> {
        let dir = tempfile::tempdir()?;
        crate::run_git(dir.path(), &["init", "-b", "main"])?;
        let repo = Repo::discover(dir.path())?;
        let guide_path = dir.path().join(".git/store-code-review.json");
        let base = "a".repeat(40);
        assert_eq!(Guide::load(&repo, &base)?, Guide::default());

        let note = json!({
            "path": "src/a.rs",
            "line": 2,
            "reason": "Verify rounding",
            "sha256": "58055bdcc73787eb88c78d36f0b4939e9c5dc1c3ad17e25cc85a6833cf1a0cab"
        });
        let mut beyond = note.clone();
        beyond["line"] = json!(3);
        let mut manifest = json!({"base": base, "notes": [note, beyond]});
        fs::write(&guide_path, manifest.to_string())?;
        assert_eq!(Guide::load(&repo, &"b".repeat(40))?, Guide::default());
        let guide = Guide::load(&repo, &base)?;
        let bytes = Some("a\r\nb\r\n");
        assert_eq!(guide.for_file("src/a.rs", bytes), [(2, "Verify rounding")]);
        assert!(guide.for_file("src/b.rs", bytes).is_empty());
        assert!(guide.for_file("src/a.rs", Some("a\nb\n")).is_empty());
        assert!(guide.for_file("src/a.rs", None).is_empty());

        for (key, value) in [
            ("line", json!(0)),
            ("reason", json!("hidden\u{202e}text")),
            ("reason", json!("first\nsecond")),
            ("path", json!("../outside")),
            ("sha256", json!("invalid")),
        ] {
            manifest["notes"][0] = note.clone();
            manifest["notes"][0][key] = value;
            fs::write(&guide_path, manifest.to_string())?;
            assert!(Guide::load(&repo, &base).is_err(), "{key}");
        }
        fs::write(&guide_path, "{")?;
        assert!(Guide::load(&repo, &base).is_err());
        fs::write(&guide_path, vec![b' '; MAX_BYTES as usize + 1])?;
        assert!(Guide::load(&repo, &base).is_err());
        Ok(())
    }
}
