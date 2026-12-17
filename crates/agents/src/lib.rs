//! Agent integrations for STORE Code.
//!
//! Three layers, from simplest to deepest:
//! 1. **Terminal**: run the real CLI (`claude`, `codex`) in a PTY tab. Always works.
//! 2. **Structured**: Claude Code `--output-format stream-json`, Codex `app-server`
//!    (JSON-RPC over stdio). Gives events for the status line and review panel.
//! 3. **ACP** (Agent Client Protocol): one protocol for many agents.
//!
//! Phase 1 ships layer 1. This crate already has the launch commands and a
//! tolerant parser for Claude's stream-json events so layer 2 can grow here.

pub mod agent_cli;
pub mod claude_stream;
pub mod launch;
pub mod limits;
pub mod mcp;
pub mod notify;
pub mod orchestrate;
pub mod outlook;
pub mod relay;
pub mod scene;
pub mod team;
pub mod usage;
pub mod wrap_up;

use store_code_core::AgentKind;

/// How to start an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    /// Interactive CLI in a terminal tab.
    Interactive,
    /// Headless with structured JSON events on stdout.
    Structured,
}

/// Build the argv to launch an agent. `prompt` is used for structured mode.
pub fn launch_command(agent: AgentKind, mode: LaunchMode, prompt: Option<&str>) -> Vec<String> {
    let mut argv: Vec<String> = Vec::new();
    match (agent, mode) {
        (AgentKind::ClaudeCode, LaunchMode::Interactive) => argv.push("claude".into()),
        (AgentKind::ClaudeCode, LaunchMode::Structured) => {
            argv.extend(
                [
                    "claude",
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                ]
                .map(String::from),
            );
            if let Some(p) = prompt {
                argv.push(p.into());
            }
        }
        (AgentKind::Codex, LaunchMode::Interactive) => argv.push("codex".into()),
        (AgentKind::Codex, LaunchMode::Structured) => {
            // JSON-RPC 2.0 over stdio. Prompts are sent as requests, not argv.
            argv.extend(["codex", "app-server"].map(String::from));
        }
        (AgentKind::Other, _) => {}
    }
    // On Windows the npm-installed CLIs are .cmd shims; run them via cmd so
    // the PTY can find them.
    if cfg!(windows) && !argv.is_empty() {
        let mut wrapped = vec!["cmd.exe".to_string(), "/c".to_string()];
        wrapped.extend(argv);
        return wrapped;
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_structured_has_stream_json() {
        let argv = launch_command(AgentKind::ClaudeCode, LaunchMode::Structured, Some("hi"));
        assert!(argv.iter().any(|a| a == "stream-json"));
        assert_eq!(argv.last().map(String::as_str), Some("hi"));
    }
}
