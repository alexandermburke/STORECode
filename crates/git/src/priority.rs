//! Rank Focus prompts for review. A match still needs verification.
#[derive(Clone, Debug)]
pub struct Priority {
    /// Lowest rank first. Keep ties in order.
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

/// Files nobody codes in: docs, notes, logs, tables, documents and media.
/// Focus reviews code, configuration, build files and schemas only.
pub fn not_code(path: &str) -> bool {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
    if markdown(name) {
        return true;
    }
    // Credentials always need a look.
    if name.starts_with(".env") {
        return false;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        // Extensionless scripts and build files.
        return !(matches!(
            name,
            "dockerfile"
                | "containerfile"
                | "makefile"
                | "gnumakefile"
                | "justfile"
                | "procfile"
                | "jenkinsfile"
                | "gemfile"
                | "rakefile"
                | "podfile"
                | "brewfile"
                | "vagrantfile"
                | "caddyfile"
                | "codeowners"
        ) || dir
            .split('/')
            .any(|d| matches!(d, "bin" | "scripts" | ".husky" | "hooks")));
    };
    // Dotfiles like .gitignore and .npmrc configure tools.
    if stem.is_empty() {
        return false;
    }
    if matches!(
        name,
        "cmakelists.txt" | "requirements.txt" | "constraints.txt"
    ) {
        return false;
    }
    !matches!(
        ext,
        "rs" | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "hxx"
            | "m"
            | "mm"
            | "cs"
            | "fs"
            | "fsx"
            | "vb"
            | "java"
            | "kt"
            | "kts"
            | "scala"
            | "groovy"
            | "gradle"
            | "go"
            | "swift"
            | "dart"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "vue"
            | "svelte"
            | "astro"
            | "py"
            | "pyi"
            | "pyx"
            | "rb"
            | "php"
            | "pl"
            | "pm"
            | "lua"
            | "luau"
            | "r"
            | "jl"
            | "ex"
            | "exs"
            | "erl"
            | "hrl"
            | "clj"
            | "cljs"
            | "elm"
            | "hs"
            | "ml"
            | "mli"
            | "zig"
            | "nim"
            | "sol"
            | "v"
            | "sv"
            | "vhd"
            | "asm"
            | "s"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "psm1"
            | "psd1"
            | "bat"
            | "cmd"
            | "sql"
            | "prisma"
            | "graphql"
            | "gql"
            | "proto"
            | "thrift"
            | "avsc"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "styl"
            | "xaml"
            | "storyboard"
            | "xib"
            | "json"
            | "jsonc"
            | "json5"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "xml"
            | "plist"
            | "tf"
            | "tfvars"
            | "hcl"
            | "nix"
            | "cmake"
            | "mk"
            | "gn"
            | "bzl"
            | "bazel"
            | "star"
            | "dockerfile"
            | "pem"
            | "key"
            | "p12"
            | "pfx"
            | "csproj"
            | "fsproj"
            | "vcxproj"
            | "sln"
            | "props"
            | "targets"
            | "pbxproj"
            | "xcconfig"
            | "entitlements"
            | "manifest"
            | "wgsl"
            | "glsl"
            | "hlsl"
            | "metal"
            | "shader"
            | "cu"
            | "lock"
            | "snap"
            | "map"
            | "svg"
            | "ejs"
            | "hbs"
            | "erb"
            | "jinja"
            | "j2"
            | "liquid"
            | "twig"
    )
}

/// Rank by path and changed lines only.
pub fn classify(path: &str, changed: &[&str]) -> Priority {
    if not_code(path) {
        return prompt(4, "Docs", "Do the examples match the current behavior?");
    }
    let path = path.replace('\\', "/");
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", &path));
    let dir = parent.to_ascii_lowercase();
    let in_dir = |names: &[&str]| dir.split('/').any(|part| names.contains(&part));
    let name = file.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);

    // Check sensitive filenames even in generated folders.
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
    // Test fixtures can match every keyword. Check their filenames and skip sample inputs.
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

// Keep identifiers even after strings. A partial literal may span diff lines.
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
    // Keep queries, commands, credential keys, role checks and interpolated values.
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

// Split camelCase and acronyms so `checkAuth` and `APIKey` match. Skip `author` and `monkey`.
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
    use super::{classify, not_code};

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
    fn code_config_and_build_files_stay_reviewable() {
        for path in [
            "src/app/page.tsx",
            "crates/git/src/lib.rs",
            "Dockerfile",
            "scripts/deploy",
            ".gitignore",
            ".env.production",
            "requirements.txt",
            "CMakeLists.txt",
            ".github/workflows/ci.yml",
            "package.json",
            "infra/main.tf",
        ] {
            assert!(!not_code(path), "{path}");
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
            "src/context/agent-update-log.txt",
            "billing/invoices.csv",
            "server.log",
            "LICENSE",
            "notes/refunds.rst",
            "public/OWNERTEMPLATE.pptx",
            "data/rates.xlsx",
            "assets/logo.png",
            "notes",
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
