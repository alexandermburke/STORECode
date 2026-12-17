//! Per-launch MCP configuration. Never rewrite provider profiles or put tokens in argv.
use crate::{relay::Relay, team::TeamPlan};
use anyhow::{ensure, Result};
use serde_json::json;
use std::path::Path;
use store_code_core::AgentAccess;

pub struct Prepared {
    pub name: String,
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Reserve all inboxes before launching the first process. Even a fast lead
/// can send its first assignment before the worker CLI finishes starting.
pub fn prepare(
    relay: &Relay,
    exe: &Path,
    base: &str,
    serial: usize,
    programs: &[Program],
    goal: Option<&str>,
    access: AgentAccess,
) -> Result<Vec<Prepared>> {
    ensure!(!programs.is_empty(), "Choose a terminal.");
    let names: Vec<_> = programs
        .iter()
        .enumerate()
        .map(|(i, p)| format!("{}-{}", p.name(), serial + i + 1))
        .collect();
    let prompts = if let Some(goal) = goal {
        ensure!(
            !programs.contains(&Program::Shell),
            "Only agent sessions can join a team."
        );
        Some(TeamPlan::new(goal, &names[0], &names[1..])?.prompts)
    } else {
        ensure!(programs.len() == 1, "A team needs a goal.");
        None
    };
    let mut prepared: Vec<Prepared> = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        let mut env = match relay.register(&name) {
            Ok(e) => e,
            Err(e) => {
                for tab in &prepared {
                    relay.unregister(&tab.name);
                }
                return Err(e);
            }
        };
        env.push(("STORE_CODE_AGENT_ID".into(), name.clone()));
        env.push(("STORE_CODE_EXE".into(), exe.to_string_lossy().into_owned()));
        env.push(("STORE_CODE_BASE".into(), base.to_owned()));
        if programs[i] == Program::Claude {
            // Classic renderer: output stays in normal terminal history and
            // Claude's fullscreen diff panel never takes over the tab.
            env.push(("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".into(), "1".into()));
        }
        let command =
            programs[i].interactive(exe, prompts.as_ref().map(|v| v[i].1.clone()), access);
        prepared.push(Prepared { name, command, env });
    }
    Ok(prepared)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Shell,
    Codex,
    Claude,
}
impl Program {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }

    pub fn command(self, exe: &Path) -> Vec<String> {
        let path = exe.to_string_lossy();
        match self {
            Self::Shell=>Vec::new(),
            Self::Codex=>{
                // JSON-escaped string paths are valid basic TOML strings too.
                vec!["codex".into(),"-c".into(),format!("mcp_servers.store_code.command={}",json!(path)),
                    "-c".into(),r#"mcp_servers.store_code.args=["agent","mcp"]"#.into(),
                    "-c".into(),r#"mcp_servers.store_code.env_vars=["STORE_CODE_RELAY_PORT","STORE_CODE_RELAY_TOKEN","STORE_CODE_AGENT_ID"]"#.into()]
            }
            Self::Claude=>vec!["claude".into(),"--mcp-config".into(),json!({"mcpServers":{"store_code":{"type":"stdio","command":path,"args":["agent","mcp"]}}}).to_string()],
        }
    }

    /// Flags for this launch only. `Ask` adds none, so the CLI's own
    /// configuration still decides.
    fn access(self, access: AgentAccess) -> &'static [&'static str] {
        match (self, access) {
            (Self::Shell, _) | (_, AgentAccess::Ask) => &[],
            (Self::Codex, AgentAccess::ApproveForMe) => &["--approve-for-me"],
            (Self::Codex, AgentAccess::Full) => &["--dangerously-bypass-approvals-and-sandbox"],
            (Self::Claude, AgentAccess::ApproveForMe) => &["--permission-mode", "auto"],
            (Self::Claude, AgentAccess::Full) => &["--permission-mode", "bypassPermissions"],
        }
    }

    /// Interactive launches only. The CLI renders its own provider metrics.
    /// Pass the opening assignment as one argument, never as terminal keystrokes.
    pub fn interactive(
        self,
        exe: &Path,
        assignment: Option<String>,
        access: AgentAccess,
    ) -> Vec<String> {
        let mut args = self.command(exe);
        args.extend(self.access(access).iter().map(|flag| flag.to_string()));
        match self {
            Program::Shell => {}
            Program::Codex => {
                args.extend(["-c".into(),r#"tui.status_line=["context-used","used-tokens","five-hour-limit","weekly-limit"]"#.into()]);
                if let Some(prompt) = assignment {
                    args.extend(["--".into(), prompt]);
                }
            }
            Program::Claude => {
                let status = json!({"statusLine":{"type":"command","command":r#""$STORE_CODE_EXE" agent status-claude"#}});
                args.extend(["--settings".into(), status.to_string()]);
                if let Some(prompt) = assignment {
                    args.insert(1, prompt);
                }
            }
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_tabs_use_the_classic_renderer() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let exe = Path::new("store-code.exe");
        let tabs = prepare(
            &relay,
            exe,
            "HEAD",
            0,
            &[Program::Claude],
            None,
            AgentAccess::Ask,
        )?;
        assert!(tabs[0]
            .env
            .contains(&("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".into(), "1".into())));
        for program in [Program::Codex, Program::Shell] {
            let tabs = prepare(&relay, exe, "HEAD", 10, &[program], None, AgentAccess::Ask)?;
            assert!(tabs[0]
                .env
                .iter()
                .all(|(k, _)| !k.starts_with("CLAUDE_CODE")));
        }
        Ok(())
    }

    #[test]
    fn access_reaches_every_agent_as_flags_before_the_prompt() -> Result<()> {
        let exe = Path::new("store-code.exe");
        let launch = |access| -> Result<Vec<Vec<String>>> {
            let relay = Relay::for_workspace()?;
            let team = [Program::Codex, Program::Claude, Program::Codex];
            let tabs = prepare(&relay, exe, "HEAD", 0, &team, Some("Check"), access)?;
            Ok(tabs.into_iter().map(|tab| tab.command).collect())
        };
        let plain = launch(AgentAccess::Ask)?;
        assert!(plain.iter().flatten().all(|arg| {
            !arg.starts_with("--permission")
                && !arg.starts_with("--approve")
                && !arg.starts_with("--dangerously")
        }));
        for (access, codex, claude) in [
            (AgentAccess::ApproveForMe, "--approve-for-me", "auto"),
            (
                AgentAccess::Full,
                "--dangerously-bypass-approvals-and-sandbox",
                "bypassPermissions",
            ),
        ] {
            let team = launch(access)?;
            for args in [&team[0], &team[2]] {
                let flag = args.iter().position(|arg| arg == codex).unwrap();
                assert!(flag < args.iter().position(|arg| arg == "--").unwrap());
            }
            assert!(team[1]
                .windows(2)
                .any(|pair| pair == ["--permission-mode", claude]));
            assert!(Program::Shell.interactive(exe, None, access).is_empty());
        }
        Ok(())
    }

    #[test]
    fn no_partial_roster_or_shell_assignment() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let path = Path::new("store-code.exe");
        relay.register("claude-2")?;
        assert!(prepare(
            &relay,
            path,
            "HEAD",
            0,
            &[Program::Codex, Program::Claude],
            Some("Check"),
            AgentAccess::Ask,
        )
        .is_err());
        assert!(prepare(
            &relay,
            path,
            "HEAD",
            0,
            &[Program::Codex, Program::Shell],
            Some("Check"),
            AgentAccess::Ask,
        )
        .is_err());
        assert_eq!(
            relay.try_snapshot().unwrap().peers,
            ["claude-2", "reviewer"]
        );
        let tabs = prepare(
            &relay,
            path,
            "HEAD",
            2,
            &[Program::Claude, Program::Codex],
            Some("Check"),
            AgentAccess::Ask,
        )?;
        assert_eq!(tabs[0].name, "claude-3");
        assert_eq!(tabs[1].name, "codex-4");
        assert!(tabs[0].command.iter().any(|s| s.contains("codex-4")));
        Ok(())
    }
    #[test]
    fn interactive_sessions_request_native_metrics_and_keep_prompts_intact() {
        let path = Path::new("C:/My Apps/store-code.exe");
        let goal = "Team assignment: report 'a' & $b | c";
        for program in [Program::Codex, Program::Claude] {
            let args = program.interactive(path, Some(goal.into()), AgentAccess::Ask);
            assert_eq!(args.iter().filter(|s| *s == goal).count(), 1);
            assert!(args
                .iter()
                .any(|arg| arg.contains("context-used") || arg.contains("status-claude")));
        }
        assert!(Program::Shell
            .interactive(path, Some(goal.into()), AgentAccess::Full)
            .is_empty());
    }
    #[test]
    fn providers_use_local_stdio_and_inherit_secrets() {
        let exe = Path::new(r"C:\My Tools\store-code.exe");
        let args = Program::Claude.command(exe);
        let config: serde_json::Value = serde_json::from_str(&args[2]).unwrap();
        assert_eq!(
            config["mcpServers"]["store_code"]["args"],
            json!(["agent", "mcp"])
        );
        assert_eq!(
            config["mcpServers"]["store_code"]["command"],
            exe.to_str().unwrap()
        );
        let args = Program::Codex.command(exe);
        assert!(args[2].contains(r#"C:\\My Tools\\store-code.exe"#));
        assert!(args[6].contains("STORE_CODE_RELAY_TOKEN"));
        assert!(Program::Shell.command(exe).is_empty());
    }
}
