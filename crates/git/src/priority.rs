//! Reading order for one Focus block. These are review prompts, not findings.
#[derive(Clone, Debug)]
pub struct Priority {
    /// Sort ascending. Equal ranks keep their original order.
    pub rank: u8,
    pub label: &'static str,
    pub reason: &'static str,
    pub deferred: bool,
}

fn prompt(rank: u8, label: &'static str, reason: &'static str) -> Priority {
    Priority {
        rank,
        label,
        reason,
        deferred: rank == 4,
    }
}

pub fn markdown(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "md" | "markdown" | "mdx" | "mdown" | "mkd"
        )
    })
}

/// Classify only the path and changed lines. Context and block size carry no weight.
pub fn classify(path: &str, changed: &[&str]) -> Priority {
    if markdown(path) {
        return prompt(4, "Docs", "Do the examples match the current behavior?");
    }
    let path = path.replace('\\', "/");
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", &path));
    let dir = parent.to_ascii_lowercase();
    let in_dir = |names: &[&str]| dir.split('/').any(|part| names.contains(&part));
    let name = file.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);

    // Explicit sensitive filenames take precedence even in generated directories.
    if name == ".env" || name.starts_with(".env.") || matches!(ext, "pem" | "key" | "p12" | "pfx") {
        return key_prompt();
    }
    if in_dir(&["migration", "migrations"])
        || name
            .split(['.', '_', '-'])
            .any(|w| matches!(w, "migration" | "migrations"))
    {
        return prompt(
            0,
            "Migration",
            "What happens to existing rows, and how can the change be reversed?",
        );
    }
    if let Some(priority) = sensitive(file) {
        return priority;
    }
    if matches!(ext, "rst" | "adoc")
        || in_dir(&["docs", "doc"])
        || matches!(name.as_str(), "readme" | "changelog" | "license")
    {
        return prompt(4, "Docs", "Do the examples match the current behavior?");
    }
    if ext == "lock"
        || matches!(
            name.as_str(),
            "package-lock.json" | "npm-shrinkwrap.json" | "pnpm-lock.yaml" | "bun.lockb" | "go.sum"
        )
    {
        return prompt(
            4,
            "Lockfile",
            "Which dependency versions changed, and were they expected?",
        );
    }
    if in_dir(&[
        "generated",
        "__generated__",
        "dist",
        "target",
        "node_modules",
    ]) || name
        .split('.')
        .any(|part| matches!(part, "generated" | "gen"))
        || name.contains(".min.")
        || name.ends_with(".g.cs")
        || name.ends_with(".pb.go")
        || matches!(ext, "map" | "snap")
    {
        return prompt(
            4,
            "Generated",
            "Which source or generator produced this output?",
        );
    }

    if let Some(priority) = sensitive(parent) {
        return priority;
    }
    // A fixture can contain every risk keyword. Test paths still get sensitive
    // filename checks above, but their example inputs should not drive the queue.
    if in_dir(&["test", "tests", "__tests__", "spec", "specs"])
        || name
            .split(['.', '_', '-'])
            .any(|part| matches!(part, "test" | "tests" | "spec"))
    {
        return prompt(2, "Tests", "Which regression would make this test fail?");
    }
    for line in changed {
        let line = line.trim_start();
        if line.starts_with("//")
            || line.starts_with("-- ")
            || line.starts_with("# ")
            || line.starts_with("/*")
        {
            continue;
        }
        let priority = match ext {
            "rs" | "c" | "cpp" | "h" | "cs" | "java" | "js" | "jsx" | "ts" | "tsx" | "go"
            | "py" | "swift" | "kt"
                if !name.contains(".config.") && !name.starts_with("config.") =>
            {
                source_priority(line, ext)
            }
            _ => sensitive(line),
        };
        if let Some(priority) = priority {
            return priority;
        }
    }
    if in_dir(&["config", "integrations", "integration", ".github"])
        || matches!(
            ext,
            "json" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "xml"
        )
        || name.starts_with("config.")
        || name.contains(".config.")
        || matches!(name.as_str(), "dockerfile" | "makefile" | "build.rs")
    {
        return prompt(
            3,
            "Integration",
            "Which environment or caller uses this setting or interface?",
        );
    }
    prompt(
        1,
        "Logic",
        "Which inputs or edge cases should you check here?",
    )
}

// Scan a single changed source line. Keep executable identifiers, including
// those after a string. Unfinished literals are ambiguous across diff lines.
fn source_priority(line: &str, ext: &str) -> Option<Priority> {
    let mut code = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let quote = bytes[i];
        if bytes[i..].starts_with(b"//") || (ext == "py" && quote == b'#') {
            code.push_str(&line[start..i]);
            return sensitive(&code);
        }
        if !matches!(quote, b'"' | b'\'' | b'`') || (quote == b'\'' && ext == "rs") {
            i += 1;
            continue;
        }
        code.push_str(&line[start..i]);
        i += 1;
        let from = i;
        while i < bytes.len() && bytes[i] != quote {
            i += if bytes[i] == b'\\' { 2 } else { 1 };
        }
        if i >= bytes.len() {
            return sensitive(line);
        }
        let literal = &line[from..i];
        if operational_literal(&code, literal) {
            code.push(' ');
            code.push_str(literal);
        }
        code.push(' ');
        i += 1;
        start = i;
    }
    code.push_str(&line[start..]);
    sensitive(&code)
}

fn operational_literal(prefix: &str, value: &str) -> bool {
    // Preserve embedded queries, shell commands, credentials read via keys,
    // comparisons against roles and values interpolated into messages.
    let prefix = prefix.trim_end();
    let upper = value.trim_start().to_ascii_uppercase();
    [
        "DELETE FROM ",
        "DROP TABLE ",
        "TRUNCATE TABLE ",
        "DROP DATABASE ",
        "DROP SCHEMA ",
        "SELECT ",
        "INSERT INTO ",
        "UPDATE ",
        "RM -RF ",
        "RM -FR ",
        "REMOVE-ITEM ",
    ]
    .iter()
    .any(|keyword| {
        upper
            .strip_prefix(keyword)
            .is_some_and(|tail| !tail.trim().is_empty())
    }) || value.contains('{')
        || upper.starts_with("BEARER ")
        || upper.contains("PASSWORD=")
        || upper.contains("API_KEY=")
        || value.contains("-----BEGIN ")
        || prefix.ends_with("==")
        || prefix.ends_with("!=")
        || prefix
            .strip_suffix('[')
            .is_some_and(|before| before.ends_with(char::is_alphanumeric))
        || [
            "env::var(",
            "getenv(",
            "env(",
            ".get(",
            ".header(",
            "Command::new(",
            ".arg(",
        ]
        .iter()
        .any(|context| prefix.ends_with(context))
}

fn key_prompt() -> Priority {
    prompt(
        0,
        "Credentials",
        "Where is the credential stored, and could it appear in logs?",
    )
}

// Split camelCase and acronym boundaries before matching whole words. For
// example, checkAuth and APIKey should match, while author and monkey should not.
fn sensitive(text: &str) -> Option<Priority> {
    let mut words = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut prev = ' ';
    while let Some(c) = chars.next() {
        if c.is_ascii_uppercase()
            && (prev.is_ascii_lowercase()
                || (prev.is_ascii_uppercase()
                    && chars.peek().is_some_and(char::is_ascii_lowercase)))
        {
            words.push(' ');
        }
        words.push(c.to_ascii_lowercase());
        prev = c;
    }
    let mut prior = "";
    for word in words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        match (prior, word) {
            (_, "secret" | "secrets" | "password" | "credentials" | "credential")
            | ("api" | "private" | "signing", "key")
            | ("access" | "refresh" | "bearer", "token") => return Some(key_prompt()),
            (
                _,
                "auth" | "authentication" | "authenticate" | "authorization" | "authorize"
                | "oauth" | "jwt" | "login" | "permission" | "permissions" | "rbac" | "acl"
                | "chmod" | "admin" | "roles" | "privileges",
            )
            | ("sign", "in") => {
                return Some(prompt(
                    0,
                    "Access",
                    "Who can perform this action, and where is access denied?",
                ))
            }
            (
                _,
                "money" | "payment" | "payments" | "refund" | "refunds" | "billing" | "invoice"
                | "invoices" | "currency" | "price" | "pricing" | "cents" | "quickbooks" | "amount"
                | "payout" | "ledger" | "debit" | "credit",
            )
            | ("quick", "books") => {
                return Some(prompt(
                    0,
                    "Money",
                    "Are the units, signs and rounding correct for this amount?",
                ))
            }
            (_, "delete" | "unlink" | "purge" | "rmdir")
            | ("drop" | "truncate", "table" | "database" | "schema")
            | ("remove", "file" | "dir" | "directory" | "item")
            | ("rm", "rf" | "fr") => {
                return Some(prompt(
                    0,
                    "Deletion",
                    "Which files or records could be removed, and can they be restored?",
                ))
            }
            _ => prior = word,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn example_inputs_are_not_live_operations() {
        assert_eq!(
            classify("tests/review.rs", &["fs::remove_file(temp)"]).rank,
            2
        );
        assert_eq!(
            classify("src/rules.rs", &[r#""payments" | "admin""#]).rank,
            1
        );
        assert_eq!(
            classify("src/storage.rs", &["fs::remove_file(path)"]).rank,
            0
        );
    }

    #[test]
    fn ignores_messages_keyword_lists_and_comments_in_source() {
        for (path, line) in [
            (
                "priority.rs",
                r#"(_, "password" | "secret" | "credential") => Some(prompt()),"#,
            ),
            ("priority.rs", r#"["permissions", "admin", "delete"]"#),
            (
                "src/banner.rs",
                r#"println!("Delete invoice from the dashboard");"#,
            ),
            ("src/banner.rs", r#"format!("Password \"admin\" failed");"#),
            (
                "src/banner.tsx",
                "const label = 'Invoice payment and refund';",
            ),
            (
                "src/banner.ts",
                "const label = 1; // replace admin role label",
            ),
            ("src/banner.py", "message = 'Admin password' # delete label"),
        ] {
            assert_eq!(classify(path, &[line]).rank, 1, "{line}");
        }
    }

    #[test]
    fn keeps_embedded_operations_and_settings_visible() {
        for (path, line) in [
            ("src/api.ts", "if (role === 'admin') {"),
            ("src/db.rs", r#"let stmt = "DELETE FROM users";"#),
            ("src/db.ts", "db.execute('drop table records');"),
            ("src/run.rs", r#"run("rm -rf data");"#),
            ("src/run.rs", r#"log("started"); fs::remove_file(path)?;"#),
            ("src/run.rs", r#"println!("Token: {access_token}");"#),
            ("src/api.rs", r#"let value = env::var("SERVICE_API_KEY");"#),
            ("src/api.ts", "const value = headers.get('Authorization')"),
            ("src/api.py", "value = os.environ['API_KEY']"),
            ("config.json", r#""credentials": "new""#),
            (
                "tool.config.ts",
                "export default { 'permissions': ['read'] };",
            ),
        ] {
            assert_eq!(classify(path, &[line]).rank, 0, "{line}");
        }
    }

    #[test]
    fn sensitive_edits_outrank_long_blocks_and_use_whole_identifiers() {
        let ordinary = classify("src/lib.rs", &["return value;"; 100]);
        for (line, label) in [
            ("checkPermission(user)", "Access"),
            ("if isAdmin(user)", "Access"),
            ("validateJWT(input)", "Access"),
            ("let paymentCents = total;", "Money"),
            ("let totalAmount = sum(rows);", "Money"),
            ("readAPIKey()", "Credentials"),
            ("let refresh_token = input;", "Credentials"),
            ("fs::remove_dir_all(path)?", "Deletion"),
            ("DROP TABLE records", "Deletion"),
        ] {
            let p = classify("src/lib.rs", &[line]);
            assert!(p.rank < ordinary.rank && !p.deferred, "{line}");
            assert_eq!(p.label, label);
            assert!(p.reason.ends_with('?'));
        }
        for line in [
            "author = monkey",
            "drop(guard)",
            "frameRate()",
            "deletedCount += 1",
            "// auth and money",
        ] {
            assert_eq!(classify("src/latest.rs", &[line]).rank, ordinary.rank);
        }
    }

    #[test]
    fn defer_noise_unless_the_path_itself_needs_attention() {
        for path in [
            "README.md",
            "payments.md",
            "migrations/permissions.MARKDOWN",
            "auth.MDX",
            "docs/setup.txt",
            "Cargo.lock",
            "pnpm-lock.yaml",
            "dist/index.js",
            "api.generated.ts",
        ] {
            assert!(classify(path, &["delete payment"]).deferred, "{path}");
        }
        for path in [
            r"db\migrations\001.sql",
            "schema/001_migration.sql",
            "src/userAuth/check.ts",
            "generated/.env.local",
            "dist/private.key",
            "auth.generated.ts",
            "src/permissions/mod.rs",
        ] {
            let p = classify(path, &[]);
            assert_eq!(p.rank, 0, "{path}");
            assert!(!p.deferred);
        }
    }

    #[test]
    fn orders_logic_tests_and_integration_independently_of_length() {
        let rank = |path| classify(path, &[]).rank;
        assert!(rank("src/author.rs") < rank("tests/author.rs"));
        assert!(rank("src/author.test.ts") < rank("Cargo.toml"));
        assert_eq!(rank("src/config.ts"), rank("Cargo.toml"));
        assert!(rank("integrations/service.ts") < rank("package-lock.json"));
        assert_eq!(
            classify(".github/workflows/ci.yml", &["permissions: read-all"]).rank,
            0
        );
    }
}
