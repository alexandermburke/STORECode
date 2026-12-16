//! A VS Code style folder tree over repository-relative paths. Folders sort
//! before files, names sort case-insensitively and single-child folder chains
//! compact into one row ("src/lib"), as in VS Code's default explorer.
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Folder {
        /// Full path of the deepest folder in a compacted chain.
        path: String,
        /// What the row shows, such as "src/lib".
        label: String,
        open: bool,
        /// Changed files anywhere below this folder.
        changed: usize,
        /// Ignored by Git; contents load when opened.
        ignored: bool,
    },
    File {
        path: String,
        name: String,
        ignored: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub entry: Entry,
}

#[derive(Default)]
struct Node {
    /// Keyed by lowercase name for case-insensitive order; keeps the real name.
    folders: BTreeMap<(String, String), Node>,
    files: Vec<(String, String, bool)>,
    changed: usize,
    ignored: bool,
}

/// Visible rows. Folders start closed; `opened` lists the open ones by full
/// path. `ignored` adds
/// Git-ignored entries, with folders marked by a trailing slash; they start
/// closed and never compact, so loading their contents keeps their path.
pub fn rows<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    is_changed: impl Fn(&str) -> bool,
    opened: &HashSet<String>,
    ignored: &[String],
) -> Vec<Row> {
    let mut root = Node::default();
    for entry in ignored {
        let folder = entry.ends_with('/');
        let parts: Vec<&str> = entry.split('/').filter(|p| !p.is_empty()).collect();
        let Some((last, parents)) = parts.split_last() else {
            continue;
        };
        let mut node = &mut root;
        for part in parents {
            node = node
                .folders
                .entry((part.to_lowercase(), (*part).to_owned()))
                .or_default();
        }
        if folder {
            node.folders
                .entry((last.to_lowercase(), (*last).to_owned()))
                .or_default()
                .ignored = true;
        } else {
            node.files.push((last.to_lowercase(), entry.clone(), true));
        }
    }
    for path in paths {
        let changed = is_changed(path);
        let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let Some(name) = parts.pop() else {
            continue;
        };
        let mut node = &mut root;
        node.changed += usize::from(changed);
        for part in parts {
            node = node
                .folders
                .entry((part.to_lowercase(), part.to_owned()))
                .or_default();
            node.changed += usize::from(changed);
        }
        node.files
            .push((name.to_lowercase(), path.to_owned(), false));
    }
    let mut out = Vec::new();
    emit(&root, "", 0, opened, &mut out);
    out
}

fn emit(node: &Node, prefix: &str, depth: usize, opened: &HashSet<String>, out: &mut Vec<Row>) {
    for ((_, name), child) in &node.folders {
        let mut path = format!("{prefix}{name}");
        let mut label = name.clone();
        let mut folder = child;
        while !folder.ignored && folder.files.is_empty() && folder.folders.len() == 1 {
            let ((_, next), inner) = folder.folders.iter().next().expect("one folder");
            if inner.ignored {
                break;
            }
            path = format!("{path}/{next}");
            label = format!("{label}/{next}");
            folder = inner;
        }
        let open = opened.contains(&path);
        out.push(Row {
            depth,
            entry: Entry::Folder {
                path: path.clone(),
                label,
                open,
                changed: folder.changed,
                ignored: folder.ignored,
            },
        });
        if open {
            emit(folder, &format!("{path}/"), depth + 1, opened, out);
        }
    }
    let mut files: Vec<_> = node.files.iter().collect();
    files.sort();
    for (_, path, ignored) in files {
        out.push(Row {
            depth,
            entry: Entry::File {
                path: path.clone(),
                name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                ignored: *ignored,
            },
        });
    }
}

/// What kind of file a name is, for its icon. Matches by exact name first,
/// then by extension, case-insensitively.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Rust,
    JavaScript,
    TypeScript,
    React,
    Python,
    Json,
    Markdown,
    Env,
    Config,
    Style,
    Html,
    Image,
    Lock,
    Git,
    Shell,
    Sql,
    Text,
    Other,
}

pub fn file_kind(name: &str) -> FileKind {
    let lower = name.to_lowercase();
    if lower == ".env" || lower.starts_with(".env.") || lower.ends_with(".env") {
        return FileKind::Env;
    }
    if lower.starts_with(".git") {
        return FileKind::Git;
    }
    if lower.ends_with(".lock") || lower == "package-lock.json" || lower == "pnpm-lock.yaml" {
        return FileKind::Lock;
    }
    if matches!(
        lower.as_str(),
        "dockerfile" | "makefile" | ".editorconfig" | ".prettierrc" | ".npmrc"
    ) {
        return FileKind::Config;
    }
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return FileKind::Other;
    };
    match ext {
        "rs" => FileKind::Rust,
        "js" | "mjs" | "cjs" => FileKind::JavaScript,
        "ts" | "mts" | "cts" => FileKind::TypeScript,
        "tsx" | "jsx" => FileKind::React,
        "py" => FileKind::Python,
        "json" | "jsonc" => FileKind::Json,
        "md" | "mdx" => FileKind::Markdown,
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "xml" | "rc" => FileKind::Config,
        "css" | "scss" | "sass" | "less" => FileKind::Style,
        "html" | "htm" => FileKind::Html,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "ico" | "webp" | "bmp" => FileKind::Image,
        "ps1" | "psm1" | "sh" | "bash" | "zsh" | "bat" | "cmd" => FileKind::Shell,
        "sql" => FileKind::Sql,
        "txt" | "log" | "csv" => FileKind::Text,
        _ => FileKind::Other,
    }
}

/// The syntax grammar for a file name, or `None` for plain text.
pub fn language(name: &str) -> Option<&'static str> {
    let name = name.rsplit('/').next().unwrap_or(name).to_lowercase();
    match name.as_str() {
        "cargo.lock" | "poetry.lock" | "uv.lock" => return Some("toml"),
        ".bashrc" | ".profile" | ".zshrc" => return Some("bash"),
        _ => {}
    }
    Some(match name.rsplit_once('.')?.1 {
        "rs" => "rust",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" | "jsx" => "tsx",
        "py" | "pyi" => "python",
        "json" | "jsonc" | "mcmeta" | "geojson" => "json",
        "md" | "mdx" => "markdown",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "css" | "scss" => "css",
        "html" | "htm" | "xml" | "svg" => "html",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                let pad = "  ".repeat(r.depth);
                match &r.entry {
                    Entry::Folder {
                        label,
                        open,
                        changed,
                        ignored,
                        ..
                    } => format!(
                        "{pad}{}{label} ({changed}){}",
                        if *open { "v " } else { "> " },
                        if *ignored { " ignored" } else { "" }
                    ),
                    Entry::File { name, ignored, .. } => {
                        format!("{pad}{name}{}", if *ignored { " ignored" } else { "" })
                    }
                }
            })
            .collect()
    }

    #[test]
    fn ignored_entries_start_closed_never_compact_and_show_loaded_children() {
        let paths = ["app/src/main.ts"];
        let mut ignored = vec!["app/node_modules/".to_owned(), "debug.log".to_owned()];
        let none = |_: &str| false;
        let mut opened = HashSet::new();
        assert_eq!(
            show(&rows(paths, none, &opened, &ignored)),
            ["> app (0)", "debug.log ignored",]
        );
        opened.insert("app".to_owned());
        opened.insert("app/node_modules".to_owned());
        // Opened but not loaded yet: the folder shows open with no children.
        assert_eq!(
            show(&rows(paths, none, &opened, &ignored)),
            [
                "v app (0)",
                "  v node_modules (0) ignored",
                "  > src (0)",
                "debug.log ignored",
            ]
        );
        // A single loaded child folder must not compact the ignored folder.
        ignored.push("app/node_modules/react/".to_owned());
        assert_eq!(
            show(&rows(paths, none, &opened, &ignored)),
            [
                "v app (0)",
                "  v node_modules (0) ignored",
                "    > react (0) ignored",
                "  > src (0)",
                "debug.log ignored",
            ]
        );
    }

    #[test]
    fn file_kinds_follow_names_then_extensions() {
        use FileKind::*;
        for (name, kind) in [
            ("main.rs", Rust),
            ("index.MJS", JavaScript),
            ("workflow.ts", TypeScript),
            ("Page.tsx", React),
            ("package.json", Json),
            ("package-lock.json", Lock),
            ("Cargo.lock", Lock),
            ("README.md", Markdown),
            (".env", Env),
            (".env.local", Env),
            ("prod.env", Env),
            ("Cargo.toml", Config),
            ("Dockerfile", Config),
            (".gitignore", Git),
            ("globals.css", Style),
            ("logo.svg", Image),
            ("Measure-Review.ps1", Shell),
            ("schema.sql", Sql),
            ("notes.txt", Text),
            ("LICENSE", Other),
        ] {
            assert_eq!(file_kind(name), kind, "{name}");
        }
    }

    #[test]
    fn languages_follow_names_then_extensions() {
        for (name, expected) in [
            ("src/Main.JAVA", Some("java")),
            ("a/page.jsx", Some("tsx")),
            ("Cargo.lock", Some("toml")),
            ("pack.mcmeta", Some("json")),
            ("run.ps1", None),
            ("LICENSE", None),
        ] {
            assert_eq!(language(name), expected, "{name}");
        }
    }

    #[test]
    fn folders_first_sorted_compacted_and_closed_until_opened() {
        let paths = [
            "README.md",
            "storeinsight/src/lib/workflow.ts",
            "storeinsight/src/lib/a.ts",
            "storeinsight/package.json",
            "docs/Guide.md",
            "docs/api/b.md",
            "Cargo.toml",
            "build.rs",
        ];
        let changed = |p: &str| p == "storeinsight/src/lib/workflow.ts";
        let mut opened = HashSet::new();
        assert_eq!(
            show(&rows(paths, changed, &opened, &[])),
            [
                "> docs (0)",
                "> storeinsight (1)",
                "build.rs",
                "Cargo.toml",
                "README.md",
            ]
        );
        opened.insert("docs".to_owned());
        opened.insert("storeinsight".to_owned());
        assert_eq!(
            show(&rows(paths, changed, &opened, &[])),
            [
                "v docs (0)",
                "  > api (0)",
                "  Guide.md",
                "v storeinsight (1)",
                "  > src/lib (1)",
                "  package.json",
                "build.rs",
                "Cargo.toml",
                "README.md",
            ]
        );
        opened.insert("storeinsight/src/lib".to_owned());
        let file = rows(paths, changed, &opened, &[])
            .into_iter()
            .find(|r| matches!(&r.entry, Entry::File { name, .. } if name == "workflow.ts"))
            .unwrap();
        assert_eq!(
            file.entry,
            Entry::File {
                path: "storeinsight/src/lib/workflow.ts".into(),
                name: "workflow.ts".into(),
                ignored: false
            }
        );
    }
}
