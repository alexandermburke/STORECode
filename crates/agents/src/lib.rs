//! Run Claude Code and Codex in terminal tabs.
//! Structured mode uses Claude's `stream-json` or Codex's `app-server`.

pub mod agent_cli;
pub mod claude_stream;
pub mod launch;
pub mod limits;
pub mod links;
pub mod mcp;
pub mod models;
pub mod notify;
pub mod orchestrate;
pub mod outlook;
pub mod relay;
pub mod scene;
pub mod shared_images;
pub mod team;
pub mod usage;
pub mod wrap_up;

use store_code_core::AgentKind;

/// Agent launch options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    /// Run the CLI in a tab.
    Interactive,
    /// Read JSON events from stdout.
    Structured,
}

/// Build the launch command. Only structured Claude runs use `prompt` here.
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
            // Codex takes prompts over stdio as JSON-RPC 2.0 requests.
            argv.extend(["codex", "app-server"].map(String::from));
        }
        (AgentKind::Other, _) => {}
    }
    // Windows needs cmd.exe to run npm's .cmd shims.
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
