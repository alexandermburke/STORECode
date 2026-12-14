//! Manual only. Consumes live provider sessions and may incur charges.
//! cargo run -p store_code_agents --example live_handoff -- EXE FIXTURE
use anyhow::{bail, ensure, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use store_code_agents::{launch::Program, relay::Relay};

const CODEX: &str = "codex-1";
const CLAUDE: &str = "claude-2";

fn verify_fixture(root: &Path) -> Result<()> {
    ensure!(
        root.is_absolute() && root.symlink_metadata()?.is_dir(),
        "Expected an absolute fixture directory"
    );
    for item in fs::read_dir(root)? {
        let item = item?;
        let kind = item.file_type()?;
        match item.file_name().to_str() {
            Some(".git") if kind.is_dir() => {}
            Some("discount.js" | "unchanged.js") if kind.is_file() => {}
            _ => bail!("Refusing to use a directory with unexpected fixture entries"),
        }
    }
    let source = root.join("discount.js");
    ensure!(
        root.join(".git").is_dir()
            && root.join("unchanged.js").is_file()
            && source.metadata()?.len() <= 20,
        "Expected the synthetic two-file Git fixture"
    );
    ensure!(
        matches!(
            fs::read_to_string(source)?.as_str(),
            "const limit = 500;" | "const limit = 500;\n" | "const limit = 500;\r\n"
        ),
        "Unexpected discount.js test input"
    );
    Ok(())
}

fn invoke(mut cmd: Command, root: &Path, name: &str) -> Result<()> {
    verify_fixture(root)?;
    // Neither provider output nor relay credentials belong in test logs.
    let mut child = cmd
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Could not launch {name}"))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{name} failed ({status})");
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{name} timed out");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [exe, root] = args.as_slice() else {
        bail!("Provide absolute paths to store-code.exe and the synthetic repository");
    };
    ensure!(
        exe.is_absolute() && exe.is_file(),
        "Expected an absolute STORE Code executable path"
    );
    let relay = Relay::for_workspace()?;
    let mut codex = Command::new(Program::Codex.name());
    codex.envs(relay.register(CODEX)?).env("STORE_CODE_AGENT_ID", CODEX)
        .args(Program::Codex.command(exe).into_iter().skip(1))
        .args(["exec", "--json", "--sandbox", "read-only", "--ephemeral"])
        .arg("Call only the store_code MCP tool send_message once with to='claude-2', body='check-500' and no reply_to. Do nothing else. Do not access files or use any other tools.");
    let mut claude = Command::new(Program::Claude.name());
    // Put the prompt before either variadic flag to keep it out of their values.
    claude.envs(relay.register(CLAUDE)?).env("STORE_CODE_AGENT_ID", CLAUDE)
        .arg("--print")
        .arg("Call only mcp__store_code__read_inbox with after=0. If message 1 is from codex-1 with body check-500, call mcp__store_code__send_message once with to='codex-1', body='checked-500', reply_to=1. Otherwise stop. Do not access files or use any other tools.")
        .args(Program::Claude.command(exe).into_iter().skip(1))
        .args(["--strict-mcp-config", "--no-session-persistence", "--allowedTools",
            "mcp__store_code__read_inbox", "mcp__store_code__send_message"]);

    invoke(codex, root, CODEX)?;
    let sent = relay
        .try_snapshot()
        .context("Could not check the first delivery")?
        .messages;
    ensure!(
        matches!(sent.as_slice(), [m] if m.id == 1 && m.from == CODEX && m.to == CLAUDE
        && m.body == "check-500" && m.reply_to.is_none()),
        "Missing or unexpected Codex delivery"
    );
    invoke(claude, root, CLAUDE)?;
    let received = relay
        .try_snapshot()
        .context("Could not check the response")?
        .messages;
    ensure!(
        matches!(received.as_slice(), [first, m] if *first == sent[0] && m.id == 2 && m.from == CLAUDE
        && m.to == CODEX && m.body == "checked-500" && m.reply_to == Some(1)),
        "Missing or unexpected Claude reply"
    );
    println!("Verified the Codex message and matching Claude reply.");
    Ok(())
}
