//! Focus needs evidence in an edit. File risk, size and review status are
//! independent signals and remain available in the complete review queue.
#[derive(Clone, Copy)]
pub(crate) struct Decision {
    pub label: &'static str,
    pub question: &'static str,
}

const DATA: Decision = Decision {
    label: "Data model",
    question: "How will existing data and older clients survive this schema change?",
};
const TRUST: Decision = Decision {
    label: "Access policy",
    question: "Which callers gain access, and where is the boundary enforced?",
};
const API: Decision = Decision {
    label: "Service contract",
    question: "Which callers depend on this contract, and can both versions coexist?",
};
const CONSISTENCY: Decision = Decision {
    label: "Consistency",
    question: "What happens if this operation fails halfway through or runs twice?",
};
const INFRA: Decision = Decision {
    label: "Infrastructure",
    question: "How will this change affect isolation, rollout and recovery?",
};

pub(crate) struct Source {
    extension: String,
    container: bool,
    deployment: bool,
    migration: bool,
}

impl Source {
    pub fn new(path: &str) -> Option<Self> {
        let path = path.replace('\\', "/").to_ascii_lowercase();
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        if dir.split('/').any(|p| {
            matches!(
                p,
                "tests"
                    | "test"
                    | "__tests__"
                    | "spec"
                    | "specs"
                    | "fixtures"
                    | "mocks"
                    | "docs"
                    | "generated"
                    | "__generated__"
                    | "dist"
                    | "vendor"
                    | "node_modules"
                    | "target"
            )
        }) || name.split(['.', '_', '-']).any(|part| {
            matches!(
                part,
                "test" | "tests" | "spec" | "stories" | "generated" | "min" | "gen" | "snap"
            )
        }) || matches!(
            extension,
            "css" | "scss" | "less" | "html" | "svg" | "lock" | "txt"
        ) || crate::priority::markdown(name)
        {
            return None;
        }
        Some(Self {
            extension: extension.to_owned(),
            migration: dir
                .split('/')
                .any(|p| matches!(p, "migration" | "migrations")),
            container: name == "dockerfile" || name.starts_with("dockerfile."),
            deployment: matches!(extension, "yaml" | "yml")
                && (name.contains("compose.")
                    || dir.starts_with(".github/workflows")
                    || dir
                        .split('/')
                        .any(|p| matches!(p, "k8s" | "kubernetes" | "deploy" | "infra" | "helm"))),
        })
    }

    // Only examine executable declarations and operations on changed rows.
    // A UI string, a filename like AdminPanel or a generic branch is insufficient.
    pub fn decision(&self, text: &str) -> Option<Decision> {
        let text = text.trim();
        if text.is_empty()
            || ["/", "*", "# ", "--", "<", "'", "\"", "`"]
                .iter()
                .any(|p| text.starts_with(p))
        {
            return None;
        }
        let lower = text.to_ascii_lowercase();
        let starts = |patterns: &[&str]| patterns.iter().any(|prefix| lower.starts_with(prefix));
        let ext = self.extension.as_str();
        if ext == "sql" || self.migration {
            if starts(&[
                "create policy ",
                "alter policy ",
                "drop policy ",
                "grant ",
                "revoke ",
            ]) || lower.contains(" row level security")
            {
                return Some(TRUST);
            }
            if starts(&[
                "alter table ",
                "create table ",
                "drop table ",
                "create unique index ",
                "drop index ",
                "add constraint ",
                "foreign key ",
                "add column ",
                "drop column ",
                "create type ",
                "alter type ",
                "schema::",
                "op.",
                "migrationbuilder.",
            ]) {
                return Some(DATA);
            }
        }
        if ext == "prisma"
            && (starts(&["model ", "enum "])
                || lower.contains("@relation(")
                || lower.contains("@unique"))
        {
            return Some(DATA);
        }
        if (ext == "proto" && starts(&["message ", "service ", "rpc "]))
            || (matches!(ext, "graphql" | "gql")
                && starts(&["type ", "input ", "interface ", "extend type "]))
        {
            return Some(API);
        }
        if (ext == "tf"
            && starts(&[
                "resource ",
                "module ",
                "provider ",
                "backend ",
                "ingress ",
                "egress ",
            ]))
            || (matches!(ext, "yaml" | "yml")
                && starts(&[
                    "kind: deployment",
                    "kind: statefulset",
                    "kind: networkpolicy",
                    "kind: ingress",
                    "kind: clusterrole",
                ]))
            || (self.container && starts(&["from ", "entrypoint ", "user ", "expose "]))
            || (self.deployment
                && starts(&[
                    "permissions:",
                    "runs-on:",
                    "environment:",
                    "replicas:",
                    "ports:",
                    "networks:",
                    "privileged:",
                    "serviceaccountname:",
                ]))
        {
            return Some(INFRA);
        }
        if !matches!(
            ext,
            "ts" | "js"
                | "tsx"
                | "jsx"
                | "mjs"
                | "mts"
                | "rs"
                | "go"
                | "py"
                | "java"
                | "cs"
                | "kt"
                | "swift"
                | "rb"
                | "php"
                | "cpp"
                | "h"
        ) {
            return None;
        }
        let code = lower
            .split(['"', '\'', '`'])
            .next()
            .unwrap_or("")
            .split("//")
            .next()
            .unwrap_or("");
        let calls = |names: &[&str]| {
            code.match_indices('(').any(|(index, _)| {
                let name = code[..index]
                    .trim_end()
                    .rsplit(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .next()
                    .unwrap_or("");
                names.contains(&name)
            })
        };
        if calls(&[
            "requireauth",
            "require_auth",
            "requirepermission",
            "require_permission",
            "require_role",
            "requirerole",
            "authorize",
            "verifytoken",
            "verify_token",
            "verifyjwt",
            "verify_jwt",
            "enforcepolicy",
            "enforce_policy",
            "allowanonymous",
            "useauthorization",
            "addauthentication",
        ]) || starts(&[
            "[authorize",
            "@preauthorize(",
            "@rolesallowed(",
            "#[authorize",
            "allow read:",
            "allow write:",
        ]) {
            return Some(TRUST);
        }
        if (ext != "swift" && calls(&["transaction"]))
            || calls(&[
                "begintransaction",
                "begin_transaction",
                "transactional",
                "setisolationlevel",
                "select_for_update",
                "acquirelock",
                "acquire_lock",
                "compare_exchange",
                "idempotencykey",
                "withtransaction",
                "with_transaction",
            ])
            || starts(&[
                "@transactional",
                "with transaction.atomic(",
                "transaction.atomic(",
            ])
        {
            return Some(CONSISTENCY);
        }
        if calls(&[
            "createtable",
            "create_table",
            "droptable",
            "drop_table",
            "altertable",
            "alter_table",
            "addcolumn",
            "add_column",
            "dropcolumn",
            "drop_column",
            "pgtable",
            "sqlitetable",
            "mysqltable",
        ]) {
            return Some(DATA);
        }
        if starts(&[
            "pub trait ",
            "pub unsafe trait ",
            "public protocol ",
            "@grpcmethod(",
            "@requestmapping(",
            "@postmapping(",
            "@getmapping(",
            "[httpget(",
            "[httppost(",
            "export async function get(",
            "export async function post(",
            "export async function put(",
            "export async function patch(",
            "export async function delete(",
        ]) || (starts(&[
            "router.", "app.", "server.", "@app.", "@router.", ".route(", "http.",
        ]) && calls(&[
            "route",
            "post",
            "get",
            "patch",
            "delete",
            "put",
            "handlefunc",
        ])) || (starts(&[
            "export interface ",
            "public interface ",
            "interface ",
            "protocol ",
            "type ",
        ]) && code.split_whitespace().any(|word| {
            let name = word.trim_end_matches(['{', ':']);
            [
                "repository",
                "service",
                "gateway",
                "transport",
                "protocol",
                "store",
                "client",
                "adapter",
            ]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        })) {
            return Some(API);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::Source;
    #[test]
    fn decisions_require_a_concrete_boundary() {
        for (path, line, expected) in [
            (
                "infra/db.tf",
                "resource \"aws_db_instance\" \"primary\" {",
                "Infrastructure",
            ),
            (
                ".github/workflows/deploy.yml",
                "permissions: write-all",
                "Infrastructure",
            ),
            ("deploy/app.yaml", "replicas: 5", "Infrastructure"),
            (
                "src/billing.ts",
                "await db.transaction(commit);",
                "Consistency",
            ),
            (
                "src/api.ts",
                "router.post('/api/save', save);",
                "Service contract",
            ),
            (
                "src/lib.rs",
                "pub trait ConnectionPool {",
                "Service contract",
            ),
            ("src/auth.py", "require_permission(user)", "Access policy"),
            (
                "db/0002.sql",
                "ALTER TABLE users ADD COLUMN id uuid",
                "Data model",
            ),
        ] {
            assert_eq!(
                Source::new(path)
                    .and_then(|s| s.decision(line))
                    .map(|d| d.label),
                Some(expected),
                "{path}"
            );
        }
        for (path, line) in [
            ("admin.tsx", "interface SettingsProps {"),
            ("infra/worker.py", "from app import settings"),
            ("View.swift", ".transaction { $0.animation = nil }"),
            ("invoice.tsx", "return <button>Delete invoice</button>"),
            ("login.tsx", "if (isAdmin) return <Panel />"),
            ("Login.swift", "Text(\"authorize(user)\")"),
            ("storage.ts", "let transaction = render(payment);"),
            ("tests/server.ts", "router.post('/api/save', save);"),
            ("src/client.ts", "// requireAuth(user)"),
            ("src/api.ts", "const label = 'new service';"),
            ("infra/main.tf", "# change resource labels"),
        ] {
            assert!(
                Source::new(path).and_then(|s| s.decision(line)).is_none(),
                "{line}"
            );
        }
    }
}
