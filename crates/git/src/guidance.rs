//! Optional, untrusted agent guidance for the exact text under review.
//! Manifest paths are only lookup keys. Never use them for filesystem reads.

use crate::Repo;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::io::{ErrorKind, Read};

const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guide {
    by_path: BTreeMap<String, Vec<Note>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    base: String,
    notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    path: String,
    sha256: String,
    line: usize,
    reason: String,
}

fn plain(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
    })
}

impl Guide {
    /// Read the per-worktree guide. Guidance for another base is inactive.
    pub fn load(repo: &Repo, base: &str) -> Result<Self> {
        let name = repo.git(&["rev-parse", "--git-path", "store-code-review.json"])?;
        let path = repo.root().join(name.trim_end_matches(['\r', '\n']));
        let metadata = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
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
        let manifest: Manifest =
            serde_json::from_slice(&bytes).context("Invalid review guide JSON")?;
        if manifest.base != base {
            return Ok(Self::default());
        }
        ensure!(
            manifest.notes.len() <= 256,
            "Review guide exceeds 256 notes"
        );
        let mut guide = Self::default();
        for note in manifest.notes {
            ensure!(
                note.path.len() <= 4096
                    && plain(&note.path)
                    && !note.path.contains(['\\', ':'])
                    && note
                        .path
                        .split('/')
                        .all(|part| !matches!(part, "" | "." | "..")),
                "Expected a relative Git path in review guide"
            );
            ensure!(
                note.sha256.len() == 64 && note.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                "Expected a SHA-256 digest in review guide"
            );
            ensure!(note.line > 0, "Review guide lines start at 1");
            ensure!(
                !note.reason.trim().is_empty()
                    && note.reason.chars().count() <= 280
                    && plain(&note.reason),
                "Expected a plain text reason up to 280 characters"
            );
            guide
                .by_path
                .entry(note.path.clone())
                .or_default()
                .push(note);
        }
        Ok(guide)
    }

    /// Match exact working bytes, including CRLF, before exposing any note.
    pub fn for_file<'a>(&'a self, path: &str, after: Option<&str>) -> Vec<(usize, &'a str)> {
        let (Some(notes), Some(text)) = (self.by_path.get(path), after) else {
            return Vec::new();
        };
        let mut hash = String::with_capacity(64);
        for byte in Sha256::digest(text.as_bytes()).iter() {
            write!(&mut hash, "{byte:02x}").expect("writing to a String");
        }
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
