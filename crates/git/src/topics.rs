//! Match review topics from changed code and paths. Keep risk ranking separate.
use crate::{decision::Decision, priority::Priority};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Ui,
    Architecture,
    Network,
    Math,
    Logic,
    Security,
    Data,
    Performance,
    Concurrency,
    Infrastructure,
    Tests,
}

impl Topic {
    pub const ALL: [Self; 11] = [
        Self::Ui,
        Self::Architecture,
        Self::Network,
        Self::Math,
        Self::Logic,
        Self::Security,
        Self::Data,
        Self::Performance,
        Self::Concurrency,
        Self::Infrastructure,
        Self::Tests,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ui => "UI & design",
            Self::Architecture => "Architecture",
            Self::Network => "Network & APIs",
            Self::Math => "Math & algorithms",
            Self::Logic => "Application logic",
            Self::Security => "Security & access",
            Self::Data => "Data & storage",
            Self::Performance => "Performance",
            Self::Concurrency => "Concurrency",
            Self::Infrastructure => "Build & infrastructure",
            Self::Tests => "Tests",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Ui => "Views, styling, layout and accessibility",
            Self::Architecture => "Interfaces, modules and service boundaries",
            Self::Network => "Requests, endpoints and protocols",
            Self::Math => "Calculations, rounding, sorting and search",
            Self::Logic => "Business rules, control flow and other code",
            Self::Security => "Authentication, permissions and credentials",
            Self::Data => "Schemas, migrations and persistence",
            Self::Performance => "Caching, batching and allocations",
            Self::Concurrency => "Async tasks, threads and synchronization",
            Self::Infrastructure => "Dependencies, configuration, CI and deployment",
            Self::Tests => "Tests, mocks and fixtures",
        }
    }

    pub(crate) fn question(self) -> &'static str {
        match self {
            Self::Ui => {
                "Can someone use this at a narrow width, with larger text or just a keyboard?"
            }
            Self::Architecture => {
                "Which callers depend on this boundary, and what else needs to change?"
            }
            Self::Network => "What happens on timeout, retry or an unexpected response?",
            Self::Math => "Do the units, rounding and boundary cases match the expected result?",
            Self::Logic => "Which inputs change the outcome, including empty or invalid values?",
            Self::Security => "Where are permissions checked, and what data could be exposed?",
            Self::Data => "What happens to existing data if this write fails or is repeated?",
            Self::Performance => "How does the cost change as the workload grows?",
            Self::Concurrency => "What happens if tasks finish out of order or get canceled?",
            Self::Infrastructure => "How will this roll out, and how would you roll it back?",
            Self::Tests => "Would this test catch the original failure?",
        }
    }
}

/// Split code from string literals and drop a trailing comment.
fn split_literals(line: &str) -> (String, Vec<&str>) {
    let bytes = line.as_bytes();
    let (mut code, mut literals, mut start, mut i) = (String::new(), Vec::new(), 0, 0);
    while i < bytes.len() {
        let c = bytes[i];
        let prev = i.checked_sub(1).map(|p| bytes[p]);
        // Compare bytes: i can sit inside a multi-byte character.
        if bytes[i..].starts_with(b"//")
            || (c == b'#' && prev.is_none_or(|p| p == b' ') && bytes.get(i + 1) == Some(&b' '))
        {
            break;
        }
        // Skip Rust lifetimes like &'a and <'a>.
        let quote = matches!(c, b'"' | b'`')
            || (c == b'\''
                && prev.is_none_or(|p| {
                    !p.is_ascii_alphanumeric() && !matches!(p, b'&' | b'<' | b'_')
                }));
        if quote {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != c {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            if j < bytes.len() {
                code.push_str(&line[start..=i]);
                literals.push(&line[i + 1..j]);
                start = j;
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    code.push_str(&line[start..i]);
    (code.split_whitespace().collect(), literals)
}

/// Text a person reads, not a key, path, query or markup.
fn prose(text: &str, ui: bool) -> bool {
    let mut plain = String::new();
    let mut rest = text;
    // Keep format placeholders like {} and {count}.
    while let Some(open) = rest.find('{') {
        plain.push_str(&rest[..open]);
        match rest[open..].find('}') {
            Some(close)
                if rest[open + 1..open + close]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '?' | '.')) =>
            {
                rest = &rest[open + close + 1..];
            }
            _ => return false,
        }
    }
    plain.push_str(rest);
    let lower = plain.trim_start().to_ascii_lowercase();
    plain.chars().any(char::is_alphabetic)
        && (ui || plain.trim().contains(' '))
        && !plain.contains(['{', '}', '/', '\\', '=', '<', '>', '$', '%', ';', '|', '@'])
        && ![
            "select ", "insert ", "update ", "delete ", "create ", "alter ", "drop ", "with ",
        ]
        .iter()
        .any(|k| lower.starts_with(k))
}

/// A paired edit that only changes comments, spacing or user-facing text.
pub(crate) fn cosmetic(before: &str, after: &str) -> bool {
    let (code_a, text_a) = split_literals(before);
    let (code_b, text_b) = split_literals(after);
    if code_a != code_b || text_a.len() != text_b.len() {
        return false;
    }
    let lower = code_b.to_ascii_lowercase();
    let ui = [
        "button",
        "label",
        "child(",
        "text(",
        "title",
        "tooltip",
        "placeholder",
        "heading",
        "caption",
        "hint",
        "toast",
        "message",
    ]
    .iter()
    .any(|k| lower.contains(k));
    text_a
        .iter()
        .zip(&text_b)
        .all(|(a, b)| a == b || (prose(a, ui) && prose(b, ui)))
}

#[derive(Default)]
pub(crate) struct Matches {
    hits: [bool; Topic::ALL.len()],
    has_code: bool,
}

impl Matches {
    fn add(&mut self, topic: Topic) {
        self.hits[topic as usize] = true;
    }

    /// Skip sample strings and comments before matching identifiers.
    pub fn record(&mut self, line: &str, decision: Option<Decision>) {
        use Topic::*;
        let line = line.trim();
        if line.is_empty()
            || ["//", "/*", "* ", "*/", "-- ", "# ", "<!--"]
                .iter()
                .any(|s| line.starts_with(s))
        {
            return;
        }
        self.has_code = true;
        let code = line.split(['"', '\'', '`']).next().unwrap_or_default();
        let code = code.split("//").next().unwrap_or_default();
        let code = code.split("-- ").next().unwrap_or_default();
        let code = code.split('#').next().unwrap_or_default().trim_end();
        // Keep the existing decision rules authoritative for contracts and policies.
        match decision.map(|d| d.label) {
            Some("Access policy") => self.add(Security),
            Some("Data model") => self.add(Data),
            Some("Infrastructure") => self.add(Infrastructure),
            Some("Service contract") => self.add(Architecture),
            Some("Consistency") => self.add(Concurrency),
            _ => {}
        }
        let lower = code.to_ascii_lowercase();
        if lower.starts_with('<') || lower.contains("return <") {
            self.add(Ui);
        }
        if [
            " + ", " - ", " * ", " / ", " % ", "**", "+=", "-=", "*=", "/=",
        ]
        .iter()
        .any(|op| lower.contains(op))
            || lower.as_bytes().windows(3).any(|w| {
                matches!(w[1], b'*' | b'+' | b'/' | b'%')
                    && (w[0].is_ascii_alphanumeric() || matches!(w[0], b')' | b']'))
                    && (w[2].is_ascii_alphanumeric() || w[2] == b'(')
            })
        {
            self.add(Math);
        }
        for word in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            match word {
                "button"
                | "label"
                | "stylesheet"
                | "classname"
                | "div"
                | "vstack"
                | "hstack"
                | "zstack"
                | "swiftui"
                | "gpui"
                | "padding"
                | "font_size"
                | "text_color"
                | "backgroundcolor3"
                | "textlabel"
                | "textbutton"
                | "screengui"
                | "udim2"
                | "onclick"
                | "aria"
                | "accessibilitylabel"
                | "accessibility_label"
                | "jsx"
                | "font"
                | "foregroundstyle"
                | "spacer" => self.add(Ui),
                "interface" | "trait" | "protocol" | "module" | "implements" | "extends"
                | "mod" | "inject" | "singleton" | "middleware" => self.add(Architecture),
                "http" | "https" | "httpclient" | "fetch" | "axios" | "requests" | "websocket"
                | "urlsession" | "reqwest" | "router" | "route" | "grpc" | "socket"
                | "tcplistener" | "tcpstream" | "udpsocket" | "httpservice" | "remoteevent"
                | "fireserver" | "fireclient" | "invokeserver" | "getmapping" | "postmapping" => {
                    self.add(Network)
                }
                "math" | "sqrt" | "round" | "floor" | "ceil" | "lerp" | "clamp" | "sin" | "cos"
                | "pow" | "powi" | "powf" | "sort" | "sorted" | "sort_by" | "sort_by_key"
                | "sort_unstable" | "binary_search" | "binarysearch" | "quicksort" | "bfs"
                | "dfs" | "dot" | "cross" | "normalize" | "vector3" | "cframe" => self.add(Math),
                "if" | "else" | "match" | "switch" | "case" | "while" | "unless" | "guard"
                | "throw" | "catch" | "except" | "validate" => self.add(Logic),
                "auth" | "jwt" | "password" | "permissions" | "authorize" | "bcrypt"
                | "encrypt" | "decrypt" | "oauth" | "rbac" | "requireauth" => self.add(Security),
                "sql" | "sqlx" | "prisma" | "sqlite" | "db" | "database" | "transaction"
                | "sequelize" | "datastoreservice" | "localstorage" | "userdefaults"
                | "indexeddb" | "getdatastore" | "mongoose" | "entitymanager" => self.add(Data),
                "cache" | "lru" | "memoize" | "usememo" | "batch" | "with_capacity" | "reserve"
                | "debounce" | "throttle" | "lazy" | "pool" | "simd" | "prefetch" => {
                    self.add(Performance)
                }
                "async" | "await" | "mutex" | "thread" | "spawn" | "synchronized" | "atomic"
                | "rwlock" | "tokio" | "dispatchqueue" | "promise" | "executor" | "concurrent"
                | "semaphore" | "channel" | "goroutine" | "asyncio" => self.add(Concurrency),
                _ => {}
            }
        }
    }

    pub fn finish(mut self, path: &str, tests_only: bool, priority: &Priority) -> Vec<Topic> {
        use Topic::*;
        let path = path.replace('\\', "/").to_ascii_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        let parts = || path.split(['/', '.', '-', '_']);
        if priority.deferred
            || crate::priority::not_code(name)
            || name.contains(".min.")
            || path.split('/').any(|word| {
                matches!(
                    word,
                    "vendor" | "dist" | "node_modules" | "target" | "docs" | "__generated__"
                )
            })
            || parts().any(|part| part == "generated")
        {
            return Vec::new();
        }
        if tests_only
            || priority.label == "Tests"
            || parts().any(|word| {
                matches!(
                    word,
                    "test" | "tests" | "spec" | "fixtures" | "fixture" | "mocks" | "mock"
                )
            })
            || name.ends_with("test.java")
            || name.ends_with("tests.swift")
        {
            return vec![Tests];
        }
        if !self.has_code {
            return Vec::new();
        }
        match priority.label {
            "Credentials" | "Access" => self.add(Security),
            "Migration" => self.add(Data),
            "Money" | "Deletion" => self.add(Logic),
            "Integration" => self.add(Infrastructure),
            _ => {}
        }
        match ext {
            "css" | "scss" | "less" | "html" | "svg" | "vue" | "svelte" | "xaml" | "storyboard" => {
                self.add(Ui)
            }
            "sql" | "prisma" => self.add(Data),
            "proto" | "graphql" | "gql" => self.add(Network),
            "tf" | "gradle" => self.add(Infrastructure),
            _ => {}
        }
        for part in parts() {
            match part {
                "ui" | "components" | "theme" | "views" | "styles" | "screens" | "layout" => {
                    self.add(Ui)
                }
                "api" | "network" | "routes" | "endpoints" | "grpc" => self.add(Network),
                "interfaces" | "contracts" | "adapters" | "architecture" => self.add(Architecture),
                "math" | "algorithms" | "geometry" => self.add(Math),
                "security" | "crypto" => self.add(Security),
                "migrations" | "persistence" | "database" | "storage" => self.add(Data),
                "performance" | "bench" | "benches" | "cache" => self.add(Performance),
                "concurrency" | "threading" => self.add(Concurrency),
                "deploy" | "infra" | "dockerfile" | "ci" | "k8s" => self.add(Infrastructure),
                _ => {}
            }
        }
        if !self.hits.contains(&true) {
            self.add(Logic);
        }
        Topic::ALL
            .into_iter()
            .filter(|topic| self.hits[*topic as usize])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{cosmetic, split_literals};

    #[test]
    fn split_literals_handles_multi_byte_text() {
        let (code, literals) = split_literals("let a = 1; // note — with a dash");
        assert_eq!(code, "leta=1;");
        assert!(literals.is_empty());
        let (_, literals) = split_literals("x(\"a — b\") — y");
        assert_eq!(literals, ["a — b"]);
    }

    #[test]
    fn copy_comment_and_spacing_edits_are_cosmetic() {
        for (a, b) in [
            (
                r#".child("Show all steps")"#,
                r#".child("Show every step")"#,
            ),
            (r#"button("Save", false)"#, r#"button("Submit", false)"#),
            ("let x = 1; // old note", "let x  =  1; // new note"),
            (
                r#"format!("Step {} of {}", i, n)"#,
                r#"format!("Match {} of {}", i, n)"#,
            ),
            ("msg = 'Try again later'", "msg = 'Please try again'"),
            (
                "throw new Error(`Could not save the file`)",
                "throw new Error(`Saving failed`)",
            ),
        ] {
            assert!(cosmetic(a, b), "{a} -> {b}");
        }
    }

    #[test]
    fn code_keys_queries_and_paths_are_not_cosmetic() {
        for (a, b) in [
            ("let total = a + b;", "let total = a - b;"),
            (r#"get("user_id")"#, r#"get("account_id")"#),
            (r#"fetch("/api/v1/orders")"#, r#"fetch("/api/v2/orders")"#),
            (
                r#"query("SELECT id FROM users")"#,
                r#"query("SELECT id FROM admins")"#,
            ),
            (r#"role == "admin""#, r#"role == "owner""#),
            (r#"label("Save")"#, r#"label("Save", true)"#),
            (r#"button("{name}")"#, r#"button("{name} {")"#),
            (
                "fn f<'a>(x: &'a str) -> u8 { 1 }",
                "fn f<'a>(x: &'a str) -> u8 { 2 }",
            ),
        ] {
            assert!(!cosmetic(a, b), "{a} -> {b}");
        }
    }
}
