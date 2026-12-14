//! Exercise the shipped CLI and stdio transport with local terminal registrations.
//! Keep credentials scoped to child processes so tests can run in parallel.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use store_code_agents::relay::{Relay, Snapshot};

type Terminal = BTreeMap<String, String>;

fn register(relay: &Relay, id: &str) -> Result<Terminal> {
    let mut env: Terminal = relay.register(id)?.into_iter().collect();
    env.insert("STORE_CODE_AGENT_ID".into(), id.into());
    Ok(env)
}

fn agent(env: &Terminal) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_store-code"));
    cmd.arg("agent").envs(env);
    cmd
}

fn cli(env: &Terminal, args: &[&str]) -> Result<Snapshot> {
    let output = agent(env).args(args).output()?;
    ensure!(
        output.status.success(),
        "Agent CLI failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn cli_routes_messages_replies_and_one_reviewer_batch() -> Result<()> {
    let relay = Relay::for_workspace()?;
    let editor = register(&relay, "editor")?;
    let tests = register(&relay, "tests")?;
    assert_eq!(
        cli(&editor, &["list"])?.peers,
        ["editor", "reviewer", "tests"]
    );
    let sent = cli(&editor, &["send", "tests", "Check", "line 10"])?;
    assert_eq!(sent.messages.len(), 1);
    let message = &sent.messages[0];
    assert_eq!(message.from, "editor");
    assert_eq!(message.to, "tests");
    assert_eq!(message.body, "Check line 10");
    assert_eq!(cli(&tests, &["inbox"])?.messages, sent.messages);
    assert!(cli(&editor, &["inbox"])?.messages.is_empty());

    let cursor = message.id.to_string();
    let reply = cli(&tests, &["reply", "editor", &cursor, "Done"])?;
    assert_eq!(reply.messages[0].reply_to, Some(message.id));
    assert_eq!(
        cli(&editor, &["wait", "--after", &cursor, "--timeout", "0"])?.messages,
        reply.messages
    );
    let batch = "lib.rs:12 Explain the fallback.\napp.rs:35 Show the error.";
    relay.send_review("tests".into(), batch.into())?;
    let inbox = cli(&tests, &["inbox", "--after", &cursor])?;
    assert_eq!(inbox.messages.len(), 1);
    assert_eq!(inbox.messages[0].from, "reviewer");
    assert_eq!(inbox.messages[0].body, batch);
    assert_eq!(cli(&editor, &["inbox"])?.messages, reply.messages);
    Ok(())
}

#[test]
fn identity_comes_from_project_registration_and_expires_on_close() -> Result<()> {
    let project = Relay::for_workspace()?;
    let other = Relay::for_workspace()?;
    let mut worker = register(&project, "worker")?;
    let target = register(&project, "target")?;
    let mut foreign = register(&other, "worker")?;
    worker.insert("STORE_CODE_AGENT_ID".into(), "reviewer".into());
    cli(&worker, &["send", "target", "hello"])?;
    assert_eq!(cli(&target, &["inbox"])?.messages[0].from, "worker");

    let port = "STORE_CODE_RELAY_PORT";
    foreign.insert(port.into(), worker[port].clone());
    let rejected = agent(&foreign)
        .args(["send", "target", "wrong project"])
        .output()?;
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert_eq!(cli(&target, &["inbox"])?.messages.len(), 1);

    project.unregister("target");
    let reopened = register(&project, "target")?;
    assert!(!agent(&target).arg("inbox").output()?.status.success());
    assert!(cli(&reopened, &["inbox"])?.messages.is_empty());
    Ok(())
}

#[test]
fn stdio_mcp_tools_share_the_cli_inbox() -> Result<()> {
    let project = Relay::for_workspace()?;
    let editor = register(&project, "editor")?;
    let tests = register(&project, "tests")?;
    let sent = cli(&editor, &["send", "tests", "Verify the change"])?;
    let id = sent.messages[0].id;
    let mut child = agent(&tests)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    {
        let mut input = child.stdin.take().context("Missing MCP stdin")?;
        for frame in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_peers","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_inbox","arguments":{"after":0}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"send_message","arguments":{
                "to":"editor","body":"Tests passed","reply_to":id}}}),
        ] {
            writeln!(input, "{frame}")?;
        }
    }
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "MCP failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(!stdout.contains(&tests["STORE_CODE_RELAY_TOKEN"]));
    let frames = stdout
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<Vec<Value>>>()?;
    assert_eq!(frames.len(), 4);
    assert_eq!(frames[0]["result"]["protocolVersion"], "2025-06-18");
    let payload = |index: usize| -> Result<Value> {
        let frame = &frames[index];
        assert_eq!(frame["id"], index + 1);
        assert_eq!(frame["result"]["isError"], false);
        let text = frame["result"]["content"][0]["text"]
            .as_str()
            .context("Missing tool result")?;
        Ok(serde_json::from_str(text)?)
    };
    let listed = payload(1)?;
    assert_eq!(listed["agent_id"], "tests");
    assert_eq!(listed["peers"], json!(["editor", "reviewer", "tests"]));
    assert_eq!(payload(2)?["messages"], json!(sent.messages));
    let received = cli(&editor, &["inbox"])?;
    assert_eq!(received.messages.len(), 1);
    assert_eq!(received.messages[0].reply_to, Some(id));
    assert_eq!(received.messages[0].body, "Tests passed");
    assert_eq!(received.messages[0].from, "tests");
    assert_eq!(payload(3)?["messages"], json!(received.messages));
    Ok(())
}
