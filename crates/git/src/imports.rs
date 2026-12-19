//! Inspect both complete versions because a diff can start halfway through a
//! multiline import. The original diff still drives the full review.
#[derive(Default)]
pub(crate) struct Imports(Vec<bool>);

impl Imports {
    pub fn contains(&self, line: u32) -> bool {
        self.0.get(line as usize).copied().unwrap_or(false)
    }

    pub fn scan(path: &str, text: &str) -> Self {
        let Some((_, ext)) = path.rsplit_once('.') else {
            return Self::default();
        };
        let ext = ext.to_ascii_lowercase();
        let mut depth = 0usize;
        let mut flags = Vec::new();
        for raw in text.lines() {
            let line = raw.trim_start_matches('\u{feff}').trim();
            let comment = if matches!(ext.as_str(), "py" | "pyi") {
                "#"
            } else {
                "//"
            };
            let code = line.split_once(comment).map_or(line, |(s, _)| s.trim_end());
            // Preserve behavior changes that share a line with an import.
            if code
                .split_once(';')
                .is_some_and(|(_, tail)| !tail.trim().is_empty())
            {
                depth = 0;
                flags.push(false);
                continue;
            }
            if depth == 0 && !declaration(&ext, code) {
                flags.push(false);
                continue;
            }
            flags.push(true);
            if code.ends_with(';') {
                depth = 0;
                continue;
            }
            let (open, close) = if matches!(ext.as_str(), "py" | "pyi" | "go") {
                ('(', ')')
            } else {
                ('{', '}')
            };
            depth += code.matches(open).count();
            depth = depth.saturating_sub(code.matches(close).count());
        }
        Self(flags)
    }
}

fn declaration(ext: &str, code: &str) -> bool {
    let starts = |word: &str| {
        code.strip_prefix(word).is_some_and(|rest| {
            rest.starts_with(char::is_whitespace) || rest.starts_with(['{', '*', '\'', '"'])
        })
    };
    match ext {
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "vue" | "svelte" => {
            // import(...) loads a module at runtime and can change behavior.
            if starts("import") {
                return !code["import".len()..].trim_start().starts_with('(');
            }
            if !(starts("const") || starts("let") || starts("var")) {
                return false;
            }
            code.split_once('=').is_some_and(|(_, rhs)| {
                let rhs = rhs.trim().trim_end_matches(';').trim_end();
                rhs.starts_with("require(") && rhs.ends_with(')') && rhs.matches(')').count() == 1
            })
        }
        "rs" => {
            starts("use")
                || starts("pub use")
                || (code.starts_with("pub(") && code.contains(") use "))
        }
        "py" | "pyi" => {
            starts("import") || (starts("from") && code.split_whitespace().any(|w| w == "import"))
        }
        "go" => starts("import") || code.starts_with("import("),
        "swift" => starts("import") || (code.starts_with('@') && code.contains(" import ")),
        "java" | "kt" | "kts" | "scala" | "dart" => starts("import"),
        "cs" => {
            (starts("using") || starts("global using"))
                && code.ends_with(';')
                && !code.contains('(')
                && !code.starts_with("using var ")
        }
        "c" | "cpp" | "cc" | "cxx" | "h" | "hpp" | "hh" | "hxx" | "m" | "mm" => {
            code.starts_with("#include") || code.starts_with("#import") || starts("@import")
        }
        _ => false,
    }
}
