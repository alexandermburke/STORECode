//! Only the CLI waits for relay messages.
use crate::relay::{self, AgentState, Command, Status};
use anyhow::{bail, ensure, Context, Result};
use std::io::{self, Write};
use std::time::{Duration, Instant};

const HELP: &str = r#"Use store-code agent from a STORE Code terminal.

  list                                List available peers
  inbox [--after ID]                  Read messages with IDs greater than ID
  wait [--after ID] [--timeout SEC]   Wait up to 30 seconds by default (0-300)
  send TARGET TEXT...                 Send to one peer or broadcast to all
  reply TARGET ID TEXT...             Reply to a message by ID
  status STATE TEXT...                Report working, needs_input, blocked or done
  status --json JSON                  Report a full status with plan, files and checks
  help                                Show this help

Commands return JSON. On timeout, wait returns an empty message list.
Use the last message ID with --after to avoid reading it again.

macOS shell examples
  "$STORE_CODE_EXE" agent list
  "$STORE_CODE_EXE" agent send all 'Who owns the parser?'
  "$STORE_CODE_EXE" agent wait --after 4 --timeout 15
  "$STORE_CODE_EXE" agent status working 'Writing parser tests'

PowerShell examples
  & $env:STORE_CODE_EXE agent list
  & $env:STORE_CODE_EXE agent send all 'Who owns the parser?'
  & $env:STORE_CODE_EXE agent inbox
  & $env:STORE_CODE_EXE agent wait --after 4 --timeout 15
  & $env:STORE_CODE_EXE agent reply reviewer 5 'I will check it.'
  & $env:STORE_CODE_EXE agent status working 'Writing parser tests'
  & $env:STORE_CODE_EXE agent status --json '{"state":"done","activity":"Ready","checks":[{"name":"cargo test","outcome":"pass"}]}'

A status replaces your previous report. needs_input requires --json with a question.
"#;

enum Action {
    Help,
    Request(Command),
    Wait { after: u64, timeout: Duration },
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Action> {
    let mut args = args.into_iter();
    let Some(verb) = args.next() else {
        return Ok(Action::Help);
    };
    match verb.as_str() {
        "help" | "--help" | "-h" | "list" => {
            ensure!(args.next().is_none(), "{verb} takes no arguments");
            if verb == "list" {
                Ok(Action::Request(Command::List))
            } else {
                Ok(Action::Help)
            }
        }
        "inbox" | "wait" => {
            let mut after = None;
            let mut timeout = None;
            while let Some(flag) = args.next() {
                let value = match flag.as_str() {
                    "--after" => &mut after,
                    "--timeout" if verb == "wait" => &mut timeout,
                    _ => bail!("Unknown option for {verb}: {flag}"),
                };
                ensure!(value.is_none(), "Duplicate {flag}");
                *value = Some(
                    args.next()
                        .with_context(|| format!("Missing value for {flag}"))?
                        .parse::<u64>()
                        .with_context(|| format!("{flag} requires a nonnegative integer"))?,
                );
            }
            let after = after.unwrap_or(0);
            if verb == "inbox" {
                return Ok(Action::Request(Command::Inbox { after }));
            }
            let seconds = timeout.unwrap_or(30);
            ensure!(seconds <= 300, "--timeout must be 0 to 300 seconds");
            Ok(Action::Wait {
                after,
                timeout: Duration::from_secs(seconds),
            })
        }
        "send" | "reply" => {
            let to = args.next().context("Missing target peer or all")?;
            ensure!(!to.trim().is_empty(), "Target cannot be blank");
            let reply_to = if verb == "reply" {
                let id = args
                    .next()
                    .context("Missing message ID")?
                    .parse::<u64>()
                    .context("Reply requires a positive message ID")?;
                ensure!(id > 0, "Reply requires a positive message ID");
                Some(id)
            } else {
                None
            };
            let body = args.collect::<Vec<_>>().join(" ");
            ensure!(!body.trim().is_empty(), "Message cannot be blank");
            Ok(Action::Request(Command::Send { to, body, reply_to }))
        }
        "status" => {
            let first = args.next().context("Missing state or --json")?;
            let status = if first == "--json" {
                let json = args.next().context("Missing JSON after --json")?;
                ensure!(args.next().is_none(), "Quote the JSON as one argument");
                serde_json::from_str::<Status>(&json).context("Invalid status JSON")?
            } else {
                let state: AgentState = serde_json::from_value(serde_json::Value::String(first))
                    .context("State must be working, needs_input, blocked or done")?;
                Status {
                    state,
                    activity: args.collect::<Vec<_>>().join(" "),
                    question: None,
                    suggested_reply: None,
                    summary: None,
                    plan: Vec::new(),
                    files: Vec::new(),
                    checks: Vec::new(),
                    revision: 0,
                }
            };
            status.validate()?;
            Ok(Action::Request(Command::Report { status }))
        }
        _ => bail!("Unknown agent command {verb}. Run store-code agent help."),
    }
}

/// Pass everything after `store-code agent`.
pub fn run(args: impl IntoIterator<Item = String>) -> Result<()> {
    let snapshot = match parse(args)? {
        Action::Help => return Ok(io::stdout().write_all(HELP.as_bytes())?),
        Action::Request(command) => relay::request(command)?,
        Action::Wait { after, timeout } => {
            let started = Instant::now();
            loop {
                let snapshot = relay::request(Command::Inbox { after })?;
                let remaining = timeout.saturating_sub(started.elapsed());
                if !snapshot.messages.is_empty() || remaining.is_zero() {
                    break snapshot;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(500)));
                if started.elapsed() >= timeout {
                    break snapshot;
                }
            }
        }
    };
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &snapshot)?;
    writeln!(stdout)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(args: &[&str]) -> Action {
        parse(args.iter().map(|s| s.to_string())).unwrap()
    }

    #[test]
    fn help_and_list_need_no_arguments() {
        for args in [&[][..], &["help"], &["-h"], &["--help"]] {
            assert!(matches!(action(args), Action::Help));
        }
        assert!(matches!(action(&["list"]), Action::Request(Command::List)));
    }

    #[test]
    fn inbox_and_wait_have_distinct_defaults_and_limits() {
        assert!(matches!(
            action(&["inbox"]),
            Action::Request(Command::Inbox { after: 0 })
        ));
        assert!(matches!(
            action(&["inbox", "--after", "7"]),
            Action::Request(Command::Inbox { after: 7 })
        ));
        assert!(
            matches!(action(&["wait"]), Action::Wait { after: 0, timeout } if timeout == Duration::from_secs(30))
        );
        for seconds in [0, 300] {
            let args = ["wait", "--timeout", &seconds.to_string(), "--after", "9"];
            assert!(
                matches!(action(&args), Action::Wait { after: 9, timeout } if timeout == Duration::from_secs(seconds))
            );
        }
    }

    #[test]
    fn sends_and_replies_keep_message_text_literal() {
        assert!(matches!(action(&["send", "all", "check", "--after", "5"]),
            Action::Request(Command::Send { to, body, reply_to: None })
                if to == "all" && body == "check --after 5"));
        assert!(matches!(action(&["reply", "reviewer", "42", "ok  now"]),
            Action::Request(Command::Send { to, body, reply_to: Some(42) })
                if to == "reviewer" && body == "ok  now"));
    }

    #[test]
    fn status_accepts_a_short_form_or_full_json() {
        assert!(matches!(action(&["status", "working", "Writing", "tests"]),
            Action::Request(Command::Report { status })
                if status.state == AgentState::Working && status.activity == "Writing tests"));
        let json = r#"{"state":"needs_input","activity":"API","question":"Rename it?"}"#;
        assert!(matches!(action(&["status", "--json", json]),
            Action::Request(Command::Report { status })
                if status.question.as_deref() == Some("Rename it?")));
    }

    #[test]
    fn rejects_invalid_requests_before_contacting_relay() {
        for args in [
            &["unknown"][..],
            &["list", "extra"],
            &["inbox", "--timeout", "1"],
            &["inbox", "--after"],
            &["wait", "--timeout", "301"],
            &["wait", "--after", "-1"],
            &["wait", "--after", "1", "--after", "2"],
            &["wait", "--timeout", "1", "--timeout", "2"],
            &["wait", "10"],
            &["send", "   ", "message"],
            &["send", "all"],
            &["reply", "peer", "0", "message"],
            &["reply", "peer", "bogus", "message"],
            &["reply", "peer", "3", "  "],
            &["status"],
            &["status", "sleeping", "x"],
            &["status", "working"],
            &["status", "needs_input", "Which API?"],
            &["status", "--json", "{\"state\":\"done\"}"],
        ] {
            assert!(
                parse(args.iter().map(|s| s.to_string())).is_err(),
                "{args:?}"
            );
        }
    }
}
