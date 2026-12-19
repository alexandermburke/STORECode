//! Test local stdio without launching providers.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use store_code_agents::{launch::Program, relay::Relay, team::TeamPlan};
use store_code_core::AgentSettings;

const EXE: &str = env!("CARGO_BIN_EXE_store-code");
type Env = BTreeMap<String, String>;

fn invoke(command: &str, env: &Env, input: &[Value]) -> Result<String> {
    let mut child = Command::new(EXE)
        .args(["agent", command])
        // Keep test data out of saved account limits.
        .env_remove("STORE_CODE_AGENT_ID")
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    {
        let mut stdin = child.stdin.take().context("Missing CLI stdin")?;
        for frame in input {
            writeln!(stdin, "{frame}")?;
        }
    }
    let output = child.wait_with_output()?;
    ensure!(output.status.success(), "Agent command failed: {command}");
    let stdout = String::from_utf8(output.stdout)?;
    if let Some(token) = env.get("STORE_CODE_RELAY_TOKEN") {
        assert!(!stdout.contains(token));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(token));
    }
    Ok(stdout)
}

fn calls(env: &Env, tools: &[(&str, Value)]) -> Result<Vec<Value>> {
    Ok(payloads(env, tools)?
        .into_iter()
        .map(|p| p["messages"].clone())
        .collect())
}

fn payloads(env: &Env, tools: &[(&str, Value)]) -> Result<Vec<Value>> {
    let mut frames = vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    ];
    for (i, (name, arguments)) in tools.iter().enumerate() {
        frames.push(json!({"jsonrpc":"2.0","id":i+2,"method":"tools/call","params":{"name":name,"arguments":arguments}}));
    }
    let text = invoke("mcp", env, &frames)?;
    let replies = text
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<Vec<Value>>>()?;
    assert_eq!(replies.len(), tools.len() + 1);
    let mut results = Vec::new();
    for (i, reply) in replies.iter().enumerate().skip(1) {
        assert_eq!(reply["id"], i + 1);
        assert_eq!(reply["result"]["isError"], false);
        let payload: Value = serde_json::from_str(
            reply["result"]["content"][0]["text"]
                .as_str()
                .context("Missing MCP result")?,
        )?;
        assert_eq!(payload["agent_id"], env["STORE_CODE_AGENT_ID"]);
        results.push(payload);
    }
    Ok(results)
}

#[test]
fn launched_lead_sees_worker_updates_and_answers_the_reviewers_question() -> Result<()> {
    let relay = Relay::for_workspace()?;
    let tabs = store_code_agents::launch::prepare(
        &relay,
        Path::new(EXE),
        "HEAD",
        0,
        &[Program::Codex, Program::Claude],
        Some("Review pricing"),
        &AgentSettings::default(),
    )?;
    let lead = tabs[0].env.iter().cloned().collect();
    let worker = tabs[1].env.iter().cloned().collect();
    let ids = relay.send_review_batch(&[tabs[0].name.clone()], "What is happening?")?;
    let report = json!({"state":"working","activity":"Checking totals"});
    let data = payloads(
        &worker,
        &[
            ("report_status", report),
            ("list_peers", json!({})),
            ("read_inbox", json!({})),
        ],
    )?;
    assert!(data[1].get("team_reports").is_none());
    assert_eq!(data[2]["messages"], json!([]));
    let update = payloads(
        &lead,
        &[("list_peers", json!({})), ("read_inbox", json!({}))],
    )?;
    assert_eq!(
        update[0]["team_reports"]["claude-2"]["activity"],
        "Checking totals"
    );
    assert_eq!(update[1]["messages"][0]["id"], ids["codex-1"]);
    calls(
        &lead,
        &[(
            "send_message",
            json!({"to":"reviewer","body":"Claude is checking totals.","reply_to":ids["codex-1"]}),
        )],
    )?;
    let snapshot = relay.try_snapshot().unwrap();
    assert_eq!(
        snapshot.messages.last().unwrap().reply_to,
        Some(ids["codex-1"])
    );
    Ok(())
}

#[test]
fn leader_assigns_private_work_and_receives_linked_replies() -> Result<()> {
    let plan = TeamPlan::new("Review", "codex-1", &["claude-2".into(), "codex-3".into()])?;
    let relay = Relay::for_workspace()?;
    let mut members = Vec::new();
    for (id, _) in &plan.prompts {
        let mut env: Env = relay.register(id)?.into_iter().collect();
        env.insert("STORE_CODE_AGENT_ID".into(), id.clone());
        members.push(env);
    }
    let assignments = calls(
        &members[0],
        &[
            (
                "send_message",
                json!({"to":"claude-2","body":"Review logic"}),
            ),
            (
                "send_message",
                json!({"to":"codex-3","body":"Review tests"}),
            ),
        ],
    )?;
    let wait = |after: u64| {
        (
            "wait_for_message",
            json!({"after":after,"timeout_seconds":0}),
        )
    };
    let mut expected = Vec::new();
    for (i, worker) in members[1..].iter().enumerate() {
        let task = &assignments[i][0];
        let id = task["id"].as_u64().context("Missing assignment ID")?;
        assert_eq!(task["from"], "codex-1");
        assert_eq!(task["to"], worker["STORE_CODE_AGENT_ID"]);
        let result = calls(
            worker,
            &[
                wait(0),
                wait(id),
                (
                    "send_message",
                    json!({"to":"codex-1","body":"Done","reply_to":id}),
                ),
            ],
        )?;
        assert_eq!(result[0], json!([task]));
        assert_eq!(result[1], json!([]));
        let reply = &result[2][0];
        assert_eq!(reply["from"], worker["STORE_CODE_AGENT_ID"]);
        assert_eq!(reply["to"], "codex-1");
        assert_eq!(reply["reply_to"], id);
        expected.push(reply.clone());
    }
    assert_eq!(calls(&members[0], &[wait(0)])?[0], json!(expected));
    Ok(())
}

#[test]
fn native_launch_keeps_each_assignment_literal_and_enables_usage() -> Result<()> {
    let goal = "Review \"tax\" & $5 | totals\nCheck only assigned files.";
    let plan = TeamPlan::new(goal, "codex-1", &["claude-2".into(), "codex-3".into()])?;
    for ((id, prompt), provider) in
        plan.prompts
            .iter()
            .zip([Program::Codex, Program::Claude, Program::Codex])
    {
        let args = provider.interactive(
            Path::new(EXE),
            Some(prompt.clone()),
            &AgentSettings::default(),
        );
        assert_eq!(args[0], provider.name());
        assert!(prompt.contains(id) && prompt.ends_with(goal));
        assert_eq!(args.iter().filter(|arg| *arg == prompt).count(), 1);
        assert_eq!(args.iter().filter(|arg| arg.contains(goal)).count(), 1);
        if provider == Program::Claude {
            assert_eq!(&args[1], prompt);
            let settings = args
                .windows(2)
                .find(|pair| pair[0] == "--settings")
                .context("Missing settings")?;
            let config: Value = serde_json::from_str(&settings[1])?;
            let command = config["statusLine"]["command"]
                .as_str()
                .context("Missing status command")?;
            assert!(command.contains("agent status-claude"));
        } else {
            assert_eq!(args.last(), Some(prompt));
            assert!(args.iter().any(|arg| arg.contains("context-used")
                && arg.contains("five-hour-limit")
                && arg.contains("weekly-limit")));
        }
    }
    Ok(())
}

#[test]
fn claude_status_prints_only_usage() -> Result<()> {
    let status = json!({"prompt":"private",
        "context_window":{"used_percentage":38},
        "rate_limits":{"five_hour":{"used_percentage":17.5},"seven_day":{"used_percentage":22}}});
    let line = invoke("status-claude", &Env::new(), &[status])?;
    assert_eq!(
        line.trim(),
        "Context 38% used | 5h 17.5% used | 7d 22% used"
    );
    Ok(())
}

#[test]
fn agent_notes_are_bound_to_the_changed_line_and_file_version() -> Result<()> {
    use store_code_git::{changeset::Changeset, Repo};
    let dir = tempfile::tempdir()?;
    let repo = Repo::init_empty(dir.path())?;
    let path = "rules.ts";
    let source = dir.path().join(path);
    std::fs::write(
        &source,
        "import { auth } from 'lib';\nif (ready) return load();\n",
    )?;
    let base = repo.resolve_base("HEAD")?;
    let relay = Relay::for_workspace()?;
    let mut env: Env = relay.register("codex-1")?.into_iter().collect();
    env.insert(
        "STORE_CODE_PROJECT_ROOT".into(),
        repo.root().to_string_lossy().into_owned(),
    );
    env.insert("STORE_CODE_BASE".into(), base.clone());
    env.insert("STORE_CODE_AGENT_ID".into(), "codex-1".into());
    let note = |line: usize, reason: &str| -> Result<bool> {
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"review_note","arguments":{"path":path,"line":line,"reason":reason}}}),
        ];
        let output = invoke("mcp", &env, &input)?;
        let reply: Value = serde_json::from_str(output.lines().last().unwrap())?;
        Ok(reply["result"]["isError"] == false)
    };
    let mut review = Changeset::default();
    review.refresh(repo.root(), "HEAD")?;
    assert!(review.diff(path, true).blocks[0].agent_note().is_none());
    assert!(!note(1, "Only an import")?);
    assert!(!note(2, "Bad\ntext")?);
    assert!(note(2, "Load once ready.")?);
    assert!(note(2, "Wait for initialization before loading.")?);
    assert!(review.refresh(repo.root(), "HEAD")?);
    let step = &review.diff(path, true).blocks[0];
    assert_eq!(step.notes.len(), 1);
    assert_eq!(
        step.agent_note().as_deref(),
        Some("Agent note · Line 2 — Wait for initialization before loading.")
    );
    std::fs::write(
        &source,
        "import { auth } from 'lib';\nif (cached) return load();\n",
    )?;
    assert!(review.refresh(repo.root(), "HEAD")?);
    assert!(review.diff(path, true).blocks[0].agent_note().is_none());
    relay.unregister("codex-1");
    assert!(!note(2, "Expired session")?);
    Ok(())
}
