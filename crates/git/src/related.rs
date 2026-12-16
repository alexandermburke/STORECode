//! Find the files a change connects to, by name. This reads definitions from
//! plain text. It is a reading aid, not a language server.
use crate::{diff::DiffLine, plan::Step, Repo};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use store_code_core::document::untracked;

const MAX_NAMES: usize = 40;
const MAX_FILES: usize = 8;
/// A name defined in more places than this says little about one of them.
const MAX_HOMES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Related {
    pub path: String,
    /// One-based line of the first connection.
    pub line: usize,
    /// Such as "Defines rate_for" or "Uses total".
    pub reason: String,
}

const DEFINERS: &[&str] = &[
    "fn",
    "struct",
    "enum",
    "trait",
    "type",
    "class",
    "interface",
    "record",
    "def",
    "function",
    "func",
    "union",
    "object",
    "protocol",
];
const MODIFIERS: &[&str] = &[
    "pub",
    "export",
    "default",
    "async",
    "public",
    "private",
    "protected",
    "static",
    "final",
    "abstract",
    "unsafe",
    "extern",
    "const",
    "internal",
    "sealed",
    "partial",
    "override",
    "readonly",
    "declare",
    "virtual",
    "inline",
    "synchronized",
    "data",
    "open",
    "suspend",
];
/// First words that make `word name(` a statement instead of a definition.
const STATEMENTS: &[&str] = &[
    "return", "new", "throw", "else", "await", "yield", "case", "go", "defer", "delete", "in",
    "if", "while", "for", "switch", "match", "let", "var", "not", "and", "or", "assert", "import",
    "from", "use", "do", "with", "elif", "unless",
];
/// Names nearly every project defines.
const COMMON: &[&str] = &[
    "main",
    "from",
    "into",
    "next",
    "drop",
    "clone",
    "default",
    "deref",
    "hash",
    "toString",
    "equals",
    "hashCode",
    "constructor",
    "__init__",
    "self",
    "this",
    "super",
    "test",
    "tests",
    "setUp",
    "init",
    "close",
    "open",
    "read",
    "write",
    "get",
    "set",
    "run",
    "new",
    "fmt",
];

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn leading_name(text: &str) -> Option<&str> {
    let name = &text[..text.find(|c| !word(c)).unwrap_or(text.len())];
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        .then_some(name)
}

/// The name a line defines, for common languages.
fn definition(line: &str) -> Option<&str> {
    let line = line.trim();
    if ["//", "#", "*", "/*", "--", "\"", "'"]
        .iter()
        .any(|c| line.starts_with(c))
    {
        return None;
    }
    let mut rest = line;
    let mut constant = false;
    loop {
        let token = rest.split_whitespace().next()?;
        let after = rest[token.len()..].trim_start();
        if DEFINERS.contains(&token) {
            // A Go method names its receiver first.
            let after = match after.strip_prefix('(') {
                Some(receiver) if token == "func" => receiver.split_once(')')?.1.trim_start(),
                _ => after,
            };
            return leading_name(after);
        }
        if MODIFIERS.contains(&token) || token.starts_with("pub(") {
            constant |= matches!(token, "const" | "static");
            rest = after;
            continue;
        }
        break;
    }
    if constant {
        if let Some(name) = leading_name(rest) {
            let after = rest[name.len()..].trim_start();
            if after.starts_with(':') || (after.starts_with('=') && !after.starts_with("==")) {
                return Some(name);
            }
        }
    }
    // `Type name(` as in Java, C# and C.
    let (head, _) = rest.split_once('(')?;
    let (kind, name) = head.trim_end().rsplit_once(char::is_whitespace)?;
    let first = kind.split_whitespace().next()?;
    let typed = kind
        .chars()
        .all(|c| word(c) || c.is_whitespace() || "<>[],.?&*:".contains(c));
    // A lone operator means an expression, such as `n * rate(n)`.
    let typed = typed && kind.split_whitespace().all(|t| t.contains(word));
    let name = name.trim_start_matches(['*', '&']);
    (typed && !line.ends_with(';') && !STATEMENTS.contains(&first))
        .then(|| leading_name(name).filter(|n| *n == name))
        .flatten()
}

fn names(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c| !word(c)).filter(|s| {
        s.len() >= 4
            && !s.starts_with(|c: char| c.is_ascii_digit())
            && !COMMON.contains(s)
            && !DEFINERS.contains(s)
            && !MODIFIERS.contains(s)
            && !STATEMENTS.contains(s)
    })
}

/// The function or type whose body holds a line, by indentation.
fn enclosing(text: &str, line: usize) -> Option<&str> {
    let indent = |s: &str| s.len() - s.trim_start().len();
    let lines: Vec<&str> = text.lines().take(line + 1).collect();
    let mut depth = indent(lines.get(line)?);
    for line in lines[..line].iter().rev() {
        if depth == 0 {
            break;
        }
        // Closing brackets and labels sit at an outer depth without owning the line.
        if line.trim().is_empty() || indent(line) >= depth || line.trim().starts_with([')', '}']) {
            continue;
        }
        if let Some(name) = definition(line) {
            return Some(name);
        }
        depth = indent(line);
    }
    None
}

/// What one step touches: names it declares or sits in, and names it mentions.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Touched {
    declared: BTreeSet<String>,
    mentioned: BTreeSet<String>,
}

pub fn touched(
    lines: &[DiffLine],
    step: &Step,
    before: Option<&str>,
    after: Option<&str>,
) -> Touched {
    let mut touched = Touched::default();
    let mut outer = false;
    for row in step.rows.iter().filter(|r| r.before != r.after) {
        for index in [row.after, row.before].into_iter().flatten() {
            let (text, source, number) = match &lines[step.header + index] {
                DiffLine::Added { text, new } => (text, after, *new as usize),
                DiffLine::Removed { text, old } => (text, before, *old as usize),
                _ => continue,
            };
            let own = definition(text);
            if !outer && own.is_none() && !text.trim().is_empty() {
                outer = true;
                let name = source.and_then(|s| enclosing(s, number));
                touched.declared.extend(name.map(str::to_owned));
            }
            touched.declared.extend(own.map(str::to_owned));
            touched.mentioned.extend(names(text).map(str::to_owned));
        }
    }
    touched
        .declared
        .retain(|n| n.len() >= 3 && !COMMON.contains(&n.as_str()));
    touched.mentioned.retain(|n| !touched.declared.contains(n));
    touched
}

struct Hit<'a> {
    path: &'a str,
    line: usize,
    text: &'a str,
}

fn parse(output: &str) -> impl Iterator<Item = Hit<'_>> {
    output.lines().filter_map(|row| {
        let (path, rest) = row.split_once('\0')?;
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        Some(Hit {
            path,
            line: rest[..digits].parse().ok()?,
            text: rest[digits..].get(1..)?,
        })
    })
}

/// Search tracked and new files. Git reports no match as a failure.
fn grep(repo: &Repo, args: &[&str]) -> String {
    let mut all = vec!["grep", "-I", "-n", "-z", "-w", "--untracked"];
    all.extend(args);
    repo.git(&all).unwrap_or_default()
}

/// Files that define what this step uses, or use what it changes. Files for
/// which `changed` is true come first.
pub fn related(
    repo: &Repo,
    path: &str,
    touched: &Touched,
    changed: impl Fn(&str) -> bool,
) -> Result<Vec<Related>> {
    let wanted: Vec<&str> = touched
        .declared
        .iter()
        .chain(&touched.mentioned)
        .map(String::as_str)
        .take(MAX_NAMES)
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = format!("[^[:space:]]+[[:space:]]+[*&]*({})", wanted.join("|"));
    let output = grep(repo, &["-E", "-e", &pattern]);
    let mut homes: BTreeMap<&str, Vec<Hit>> = BTreeMap::new();
    for hit in parse(&output).filter(|h| !untracked(h.path)) {
        if let Some(name) = definition(hit.text).filter(|n| wanted.contains(n)) {
            homes.entry(name).or_default().push(hit);
        }
    }

    // Path to its first line, then the names it defines and uses.
    let mut files: BTreeMap<String, (usize, BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for (name, hits) in &homes {
        // A definition in this file is already on screen.
        if touched.declared.contains(*name)
            || hits.len() > MAX_HOMES
            || hits.iter().any(|h| h.path == path)
        {
            continue;
        }
        for hit in hits {
            let file = files
                .entry(hit.path.to_owned())
                .or_insert_with(|| (hit.line, Default::default(), Default::default()));
            file.1.insert((*name).to_owned());
        }
    }
    // Another definition of the same name makes its uses ambiguous.
    let unique: Vec<&str> = touched
        .declared
        .iter()
        .map(String::as_str)
        .filter(|n| {
            homes
                .get(n)
                .is_none_or(|h| h.iter().all(|h| h.path == path))
        })
        .collect();
    if !unique.is_empty() {
        let mut args = vec!["-F"];
        args.extend(unique.iter().flat_map(|name| ["-e", name]));
        let output = grep(repo, &args);
        for hit in parse(&output).filter(|h| h.path != path && !untracked(h.path)) {
            for name in hit.text.split(|c| !word(c)).filter(|n| unique.contains(n)) {
                let file = files
                    .entry(hit.path.to_owned())
                    .or_insert_with(|| (hit.line, Default::default(), Default::default()));
                file.2.insert(name.to_owned());
            }
        }
    }
    let mut files: Vec<_> = files.into_iter().collect();
    files.sort_by_key(|(path, (_, defines, uses))| {
        (
            !changed(path),
            std::cmp::Reverse(defines.len() + uses.len()),
        )
    });
    let list = |verb: &str, names: BTreeSet<String>| {
        let more = names.len().saturating_sub(2);
        let shown: Vec<_> = names.into_iter().take(2).collect();
        (!shown.is_empty()).then(|| {
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            format!("{verb} {}{more}", shown.join(", "))
        })
    };
    Ok(files
        .into_iter()
        .take(MAX_FILES)
        .map(|(path, (line, defines, uses))| Related {
            path,
            line,
            reason: [list("Defines", defines), list("Uses", uses)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(". "),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_the_name_a_line_defines() {
        for (line, name) in [
            ("pub(crate) async fn total(x: u8) -> u8 {", Some("total")),
            (
                "    public static void release(Player p) {",
                Some("release"),
            ),
            ("func (s *Server) Handle(w http.Writer) {", Some("Handle")),
            ("def price(self):", Some("price")),
            ("export default class Cart {", Some("Cart")),
            ("pub const LIMIT: usize = 3;", Some("LIMIT")),
            ("export const rate = () => {", Some("rate")),
            ("    List<Item> items(int n) {", Some("items")),
            ("return total(x)", None),
            ("total(x);", None),
            ("let y = total(x);", None),
            ("// fn old(", None),
            ("player.stopRiding();", None),
            ("n * rate(n)", None),
            ("", None),
        ] {
            assert_eq!(definition(line), name, "{line}");
        }
    }

    #[test]
    fn a_body_belongs_to_the_nearest_definition() {
        let text = "class A {\n  void go() {\n    if (x) {\n    }\n    step();\n  }\n}\n";
        assert_eq!(enclosing(text, 4), Some("go"));
        assert_eq!(enclosing(text, 1), Some("A"));
        assert_eq!(enclosing(text, 0), None);
        assert_eq!(enclosing(text, 99), None);
    }

    #[test]
    fn links_definitions_and_uses_across_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let git = |args: &[&str]| crate::run_git(dir.path(), args);
        git(&["init"])?;
        let write = |name: &str, text: &str| fs::write(dir.path().join(name), text);
        let before = "fn total_price(n: u32) -> u32 {\n    n * 2\n}\n";
        let after = "fn total_price(n: u32) -> u32 {\n    n * rate_for(n)\n}\n";
        write("price.rs", after)?;
        write("rates.rs", "\npub fn rate_for(n: u32) -> u32 {\n    n\n}\n")?;
        write("cart.rs", "fn cart() {\n    total_price(3);\n}\n")?;
        write("other.rs", "fn other() {\n    total_prices(3);\n}\n")?;
        write("notes.md", "total_price is the total\n")?;
        git(&["add", "rates.rs", "cart.rs"])?;
        let repo = Repo::discover(dir.path())?;
        let lines = crate::diff::unified(before, after, 3);
        let steps = crate::plan::build_steps("price.rs", &lines, &[0], &[], (None, None));
        let found = touched(&lines, &steps[0], Some(before), Some(after));
        let files = related(&repo, "price.rs", &found, |p| p == "rates.rs")?;
        let item = |path: &str, line, reason: &str| Related {
            path: path.into(),
            line,
            reason: reason.into(),
        };
        assert_eq!(
            files,
            [
                item("rates.rs", 2, "Defines rate_for"),
                item("cart.rs", 2, "Uses total_price"),
            ]
        );
        assert!(related(&repo, "price.rs", &Touched::default(), |_| false)?.is_empty());
        Ok(())
    }
}
