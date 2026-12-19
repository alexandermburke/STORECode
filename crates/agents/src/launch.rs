//! Set up MCP per launch. Leave profiles alone and keep tokens out of argv.
use crate::{relay::Relay, team::TeamPlan};
use anyhow::{ensure, Result};
use serde_json::json;
use std::path::Path;
use store_code_core::{AgentAccess, AgentSettings};

pub struct Prepared {
    pub name: String,
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Fail early with a clear message when an agent CLI is missing.
fn require_installed(programs: &[Program], installed: impl Fn(&str) -> bool) -> Result<()> {
    for program in programs {
        let Some(label) = program.cli_label() else {
            continue;
        };
        ensure!(
            installed(program.name()),
            "{label} CLI not found on PATH. Install it and try again."
        );
    }
    Ok(())
}

fn on_path(name: &str) -> bool {
    store_code_terminal::program::tool(name).is_some()
}

/// Check that each agent CLI is on PATH before preparing sessions. Reads the disk.
pub fn check_installed(programs: &[Program]) -> Result<()> {
    require_installed(programs, on_path)
}

/// Start an exited tab again under its old name. Agents get a new relay token and no assignment.
pub fn restart(
    relay: &Relay,
    exe: &Path,
    base: &str,
    name: &str,
    program: Program,
    settings: &AgentSettings,
) -> Result<Prepared> {
    require_installed(&[program], on_path)?;
    restart_checked(relay, exe, base, name, program, settings)
}

fn restart_checked(
    relay: &Relay,
    exe: &Path,
    base: &str,
    name: &str,
    program: Program,
    settings: &AgentSettings,
) -> Result<Prepared> {
    relay.unregister(name);
    let env = session_env(relay.register(name)?, name, exe, base, program);
    let command = program.interactive(exe, None, settings);
    Ok(Prepared {
        name: name.to_owned(),
        command,
        env,
    })
}

fn session_env(
    mut env: Vec<(String, String)>,
    name: &str,
    exe: &Path,
    base: &str,
    program: Program,
) -> Vec<(String, String)> {
    env.push(("STORE_CODE_AGENT_ID".into(), name.to_owned()));
    env.push(("STORE_CODE_EXE".into(), exe.to_string_lossy().into_owned()));
    env.push(("STORE_CODE_BASE".into(), base.to_owned()));
    if program == Program::Claude {
        // Keep Claude's output in history and its fullscreen diff out of the tab.
        env.push(("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".into(), "1".into()));
    }
    env
}

/// Set up all inboxes first. The lead can assign work before workers start.
/// Call [`check_installed`] first for a clear missing-CLI message.
pub fn prepare(
    relay: &Relay,
    exe: &Path,
    base: &str,
    serial: usize,
    programs: &[Program],
    goal: Option<&str>,
    settings: &AgentSettings,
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
        let plan = TeamPlan::new(goal, &names[0], &names[1..])?;
        relay.set_goal(goal)?;
        Some(plan.prompts)
    } else {
        ensure!(programs.len() == 1, "A team needs a goal.");
        None
    };
    let mut prepared: Vec<Prepared> = Vec::new();
    for (i, name) in names.iter().cloned().enumerate() {
        let env = match relay.register(&name) {
            Ok(e) => session_env(e, &name, exe, base, programs[i]),
            Err(e) => {
                for tab in &prepared {
                    relay.unregister(&tab.name);
                }
                return Err(e);
            }
        };
        let command =
            programs[i].interactive(exe, prompts.as_ref().map(|v| v[i].1.clone()), settings);
        prepared.push(Prepared { name, command, env });
    }
    if prompts.is_some() {
        relay.begin_team(&names[0], &names[1..])?;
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

    /// Product name for CLI errors. `None` for the shell.
    fn cli_label(self) -> Option<&'static str> {
        match self {
            Self::Shell => None,
            Self::Codex => Some("Codex"),
            Self::Claude => Some("Claude"),
        }
    }

    pub fn command(self, exe: &Path) -> Vec<String> {
        let path = exe.to_string_lossy();
        match self {
            Self::Shell=>Vec::new(),
            Self::Codex=>{
                // TOML accepts JSON-escaped paths.
                vec!["codex".into(),"-c".into(),format!("mcp_servers.store_code.command={}",json!(path)),
                    "-c".into(),r#"mcp_servers.store_code.args=["agent","mcp"]"#.into(),
                    "-c".into(),r#"mcp_servers.store_code.env_vars=["STORE_CODE_RELAY_PORT","STORE_CODE_RELAY_TOKEN","STORE_CODE_AGENT_ID","STORE_CODE_BASE","STORE_CODE_PROJECT_ROOT"]"#.into()]
            }
            Self::Claude=>vec!["claude".into(),"--mcp-config".into(),json!({"mcpServers":{"store_code":{"type":"stdio","command":path,"args":["agent","mcp"]}}}).to_string()],
        }
    }

    /// Apply flags to this launch only. `Ask` keeps the CLI defaults.
    fn access(self, access: AgentAccess) -> &'static [&'static str] {
        match (self, access) {
            (Self::Shell, _) | (_, AgentAccess::Ask) => &[],
            (Self::Codex, AgentAccess::ApproveForMe) => &["--approve-for-me"],
            (Self::Codex, AgentAccess::Full) => &["--dangerously-bypass-approvals-and-sandbox"],
            (Self::Claude, AgentAccess::ApproveForMe) => &["--permission-mode", "auto"],
            (Self::Claude, AgentAccess::Full) => &["--permission-mode", "bypassPermissions"],
        }
    }

    /// Let the interactive CLI show usage. Pass the assignment as one argument.
    /// Never type it into the terminal.
    pub fn interactive(
        self,
        exe: &Path,
        assignment: Option<String>,
        settings: &AgentSettings,
    ) -> Vec<String> {
        let mut args = self.command(exe);
        args.extend(
            self.access(settings.access)
                .iter()
                .map(|flag| flag.to_string()),
        );
        match self {
            Program::Shell => {}
            Program::Codex => {
                let selected = &settings.codex;
                if !selected.model.is_empty() {
                    args.extend(["--model".into(), selected.model.clone()]);
                }
                for (key, value) in [
                    ("model_reasoning_effort", &selected.effort),
                    ("service_tier", &selected.speed),
                ] {
                    if !value.is_empty() {
                        args.extend(["-c".into(), format!("{key}={}", json!(value))]);
                    }
                }
                args.extend(["-c".into(),r#"tui.status_line=["context-used","used-tokens","five-hour-limit","weekly-limit"]"#.into()]);
                if let Some(prompt) = assignment {
                    args.extend(["--".into(), prompt]);
                }
            }
            Program::Claude => {
                let selected = &settings.claude;
                for (flag, value) in [("--model", &selected.model), ("--effort", &selected.effort)]
                {
                    if !value.is_empty() {
                        args.extend([flag.into(), value.clone()]);
                    }
                }
                let mut status = json!({"statusLine":{"type":"command","command":r#""$STORE_CODE_EXE" agent status-claude"#}});
                if !selected.speed.is_empty() {
                    status["fastMode"] = json!(selected.speed == "fast");
                }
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
    fn each_team_member_and_restart_uses_its_provider_settings() -> Result<()> {
        use store_code_core::ModelSettings;
        let relay = Relay::for_workspace()?;
        let exe = Path::new("store-code");
        let settings = AgentSettings {
            codex: ModelSettings {
                model: "example".into(),
                effort: "xhigh".into(),
                speed: "fast".into(),
            },
            claude: ModelSettings {
                model: "opus".into(),
                effort: "high".into(),
                speed: "default".into(),
            },
            access: AgentAccess::ApproveForMe,
        };
        let tabs = prepare(
            &relay,
            exe,
            "HEAD",
            0,
            &[Program::Codex, Program::Claude, Program::Codex],
            Some("Review files"),
            &settings,
        )?;
        for i in [0, 2] {
            let args = &tabs[i].command;
            assert!(args.windows(2).any(|pair| pair == ["--model", "example"]));
            assert!(args
                .iter()
                .any(|arg| arg == r#"model_reasoning_effort="xhigh""#));
            assert!(args.iter().any(|arg| arg == r#"service_tier="fast""#));
            assert!(args.iter().any(|arg| arg == "--approve-for-me"));
            assert_eq!(args[args.len() - 2], "--");
        }
        let claude = &tabs[1].command;
        assert!(claude.windows(2).any(|pair| pair == ["--model", "opus"]));
        assert!(claude.windows(2).any(|pair| pair == ["--effort", "high"]));
        let config = |args: &[String]| {
            let flags = args
                .windows(2)
                .find(|pair| pair[0] == "--settings")
                .unwrap();
            serde_json::from_str::<serde_json::Value>(&flags[1]).unwrap()
        };
        assert_eq!(config(claude)["fastMode"], false);
        assert!(config(claude)["statusLine"]["command"].is_string());
        let mut changed = settings.clone();
        changed.claude.speed = "fast".into();
        let again = restart_checked(&relay, exe, "HEAD", "claude-2", Program::Claude, &changed)?;
        assert_eq!(config(&again.command)["fastMode"], true);
        let plain = AgentSettings::default();
        assert!(config(&Program::Claude.interactive(exe, None, &plain))
            .get("fastMode")
            .is_none());
        for program in [Program::Claude, Program::Codex] {
            let args = program.interactive(exe, None, &plain);
            assert!(!args
                .iter()
                .any(|a| matches!(a.as_str(), "--model" | "--effort")
                    || a.contains("service_tier")
                    || a.contains("model_reasoning_effort")));
        }
        assert!(Program::Shell.interactive(exe, None, &settings).is_empty());
        Ok(())
    }

    #[test]
    fn missing_clis_fail_with_an_install_hint() {
        let none = |_: &str| false;
        assert!(require_installed(&[Program::Shell], none).is_ok());
        let error = require_installed(&[Program::Shell, Program::Claude], none).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Claude CLI not found on PATH. Install it and try again."
        );
        let only_claude = |name: &str| name == "claude";
        let error = require_installed(&[Program::Claude, Program::Codex], only_claude);
        assert!(error
            .unwrap_err()
            .to_string()
            .starts_with("Codex CLI not found"));
        assert!(require_installed(&[Program::Claude], only_claude).is_ok());
    }

    #[test]
    fn restart_keeps_the_name_and_gets_a_fresh_token() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let exe = Path::new("store-code.exe");
        let first = prepare(
            &relay,
            exe,
            "HEAD",
            0,
            &[Program::Claude],
            None,
            &AgentSettings::default(),
        )?;
        let token = |env: &[(String, String)]| {
            env.iter()
                .find(|(k, _)| k == "STORE_CODE_RELAY_TOKEN")
                .map(|(_, v)| v.clone())
        };
        // The app unregisters a tab when it exits.
        relay.unregister(&first[0].name);
        let again = restart_checked(
            &relay,
            exe,
            "HEAD",
            &first[0].name,
            Program::Claude,
            &AgentSettings::default(),
        )?;
        assert_eq!(again.name, "claude-1");
        assert!(token(&again.env).is_some());
        assert_ne!(token(&again.env), token(&first[0].env));
        assert!(again
            .env
            .contains(&("STORE_CODE_AGENT_ID".into(), "claude-1".into())));
        assert_eq!(
            again.command,
            Program::Claude.interactive(exe, None, &AgentSettings::default())
        );
        // A leftover registration doesn't block the restart.
        assert!(restart_checked(
            &relay,
            exe,
            "HEAD",
            "claude-1",
            Program::Claude,
            &AgentSettings::default()
        )
        .is_ok());
        let shell = restart_checked(
            &relay,
            exe,
            "HEAD",
            "shell-2",
            Program::Shell,
            &AgentSettings::default(),
        )?;
        assert!(shell.command.is_empty());
        Ok(())
    }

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
            &AgentSettings::default(),
        )?;
        assert!(tabs[0]
            .env
            .contains(&("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".into(), "1".into())));
        for program in [Program::Codex, Program::Shell] {
            let tabs = prepare(
                &relay,
                exe,
                "HEAD",
                10,
                &[program],
                None,
                &AgentSettings::default(),
            )?;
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
            let tabs = prepare(
                &relay,
                exe,
                "HEAD",
                0,
                &team,
                Some("Check"),
                &AgentSettings {
                    access,
                    ..Default::default()
                },
            )?;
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
            assert!(Program::Shell
                .interactive(
                    exe,
                    None,
                    &AgentSettings {
                        access,
                        ..Default::default()
                    }
                )
                .is_empty());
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
            &AgentSettings::default(),
        )
        .is_err());
        assert!(prepare(
            &relay,
            path,
            "HEAD",
            0,
            &[Program::Codex, Program::Shell],
            Some("Check"),
            &AgentSettings::default(),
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
            &AgentSettings::default(),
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
            let args = program.interactive(path, Some(goal.into()), &AgentSettings::default());
            assert_eq!(args.iter().filter(|s| *s == goal).count(), 1);
            assert!(args
                .iter()
                .any(|arg| arg.contains("context-used") || arg.contains("status-claude")));
        }
        assert!(Program::Shell
            .interactive(
                path,
                Some(goal.into()),
                &AgentSettings {
                    access: AgentAccess::Full,
                    ..Default::default()
                }
            )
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
