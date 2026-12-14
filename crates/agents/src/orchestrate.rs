//! Orchestrate mode: what each agent is doing and what needs the reviewer.
//! Built from facts the app holds (tab process state, relay messages, Git)
//! and from agent reports, which stay labeled as reported and are cross-checked.
//! Anything the agents have not reported stays unknown instead of guessed.
use crate::relay::{AgentState, CheckOutcome, Message, Status, StepState};
use std::collections::{BTreeMap, HashMap};

/// The human's relay identity.
pub const REVIEWER: &str = "reviewer";

/// Sorted by what the reviewer must do, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// An unread message to the reviewer, or a reported question or blocker.
    NeedsYou,
    /// Reported done.
    ReadyForReview,
    /// The process is running.
    Working,
    /// The process has exited.
    Exited,
}

impl Group {
    pub const ALL: [Group; 4] = [
        Group::NeedsYou,
        Group::ReadyForReview,
        Group::Working,
        Group::Exited,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::NeedsYou => "Needs you",
            Group::ReadyForReview => "Ready for review",
            Group::Working => "Working",
            Group::Exited => "Exited",
        }
    }
}

/// One agent tab as the app sees it.
pub struct Agent<'a> {
    pub name: &'a str,
    pub provider: &'a str,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub provider: String,
    pub lead: bool,
    pub running: bool,
    pub group: Group,
    /// One line from the newest message this agent sent or received.
    pub activity: Option<String>,
    /// Messages to the reviewer not yet opened in Orchestrate.
    pub unread: usize,
    pub sent: usize,
    pub received: usize,
    /// The agent's latest report, if any.
    pub status: Option<Status>,
}

impl Row {
    /// Finished plan steps and the total, when a plan was reported.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let plan = &self.status.as_ref()?.plan;
        (!plan.is_empty()).then(|| {
            let done = plan.iter().filter(|p| p.state == StepState::Done).count();
            (done, plan.len())
        })
    }

    pub fn failing_checks(&self) -> usize {
        self.status.as_ref().map_or(0, |s| {
            s.checks
                .iter()
                .filter(|c| c.outcome == CheckOutcome::Fail)
                .count()
        })
    }
}

/// Rule-based reasons to look closer at a report. `changed` says whether Git
/// shows the repository-relative path as changed in the working tree.
pub fn concerns(status: &Status, running: bool, changed: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let failing: Vec<_> = status
        .checks
        .iter()
        .filter(|c| c.outcome == CheckOutcome::Fail)
        .map(|c| c.name.as_str())
        .collect();
    if !failing.is_empty() {
        out.push(format!("Failing check reported: {}", failing.join(", ")));
    }
    if status.state == AgentState::Done {
        if !status
            .checks
            .iter()
            .any(|c| c.outcome == CheckOutcome::Pass)
        {
            out.push("Reported done without a passing check".into());
        }
        if status
            .checks
            .iter()
            .any(|c| c.outcome == CheckOutcome::Pending)
        {
            out.push("Reported done with checks still pending".into());
        }
        if status.plan.iter().any(|p| p.state != StepState::Done) {
            out.push("Reported done with unfinished plan steps".into());
        }
    }
    let unchanged: Vec<_> = status
        .files
        .iter()
        .filter(|f| !changed(f.trim_start_matches("./")))
        .map(String::as_str)
        .collect();
    if !unchanged.is_empty() {
        out.push(format!(
            "Reported files without changes in Git: {}",
            unchanged.join(", ")
        ));
    }
    if !running && matches!(status.state, AgentState::Working | AgentState::NeedsInput) {
        out.push("Process exited while reporting work in progress".into());
    }
    out
}

fn involves(message: &Message, name: &str) -> bool {
    message.from == name || message.to == name || (message.to == "all" && message.from != name)
}

/// First line, trimmed and bounded, for list rows.
pub fn one_line(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut short: String = line.chars().take(max.saturating_sub(3)).collect();
    short.push_str("...");
    short
}

/// Rows grouped by urgency, preserving launch order inside each group.
/// `seen` holds, per agent, the newest message id the reviewer has opened.
pub fn rows(
    agents: &[Agent<'_>],
    lead: Option<&str>,
    messages: &[Message],
    seen: &HashMap<String, u64>,
    statuses: &BTreeMap<String, Status>,
) -> Vec<Row> {
    let mut rows: Vec<Row> = agents
        .iter()
        .map(|agent| {
            let read = seen.get(agent.name).copied().unwrap_or(0);
            let unread = messages
                .iter()
                .filter(|m| m.from == agent.name && m.to == REVIEWER && m.id > read)
                .count();
            let status = statuses.get(agent.name).cloned();
            let state = status.as_ref().map(|s| s.state);
            let asking = agent.running
                && matches!(state, Some(AgentState::NeedsInput | AgentState::Blocked));
            let group = if unread > 0 || asking {
                Group::NeedsYou
            } else if state == Some(AgentState::Done) {
                Group::ReadyForReview
            } else if agent.running {
                Group::Working
            } else {
                Group::Exited
            };
            let activity = messages
                .iter()
                .rev()
                .find(|m| involves(m, agent.name))
                .map(|m| {
                    let direction = if m.from == agent.name {
                        format!("To {}", m.to)
                    } else {
                        format!("From {}", m.from)
                    };
                    format!("{direction}: {}", one_line(&m.body, 80))
                });
            // A report describes the agent's own work, so it wins over messages.
            let activity = status
                .as_ref()
                .map(|s| format!("Reported: {}", one_line(&s.activity, 80)))
                .or(activity);
            Row {
                name: agent.name.to_owned(),
                provider: agent.provider.to_owned(),
                lead: lead == Some(agent.name),
                running: agent.running,
                group,
                activity,
                unread,
                sent: messages.iter().filter(|m| m.from == agent.name).count(),
                received: messages
                    .iter()
                    .filter(|m| m.from != agent.name && involves(m, agent.name))
                    .count(),
                status,
            }
        })
        .collect();
    rows.sort_by_key(|r| r.group);
    rows
}

/// The agent's assignment: the first message it received from the reviewer
/// or the team lead.
pub fn assignment<'a>(
    name: &str,
    lead: Option<&str>,
    messages: &'a [Message],
) -> Option<&'a Message> {
    messages.iter().find(|m| {
        m.to == name && (m.from == REVIEWER || (lead == Some(m.from.as_str()) && m.from != name))
    })
}

/// Messages to or from the agent, newest first. Identical consecutive
/// messages collapse into one entry with a count.
pub fn activity<'a>(
    name: &str,
    messages: &'a [Message],
    limit: usize,
) -> Vec<(&'a Message, usize)> {
    let mut out: Vec<(&Message, usize)> = Vec::new();
    for m in messages.iter().rev().filter(|m| involves(m, name)) {
        if let Some((last, count)) = out.last_mut() {
            if last.from == m.from && last.to == m.to && last.body == m.body {
                *count += 1;
                continue;
            }
        }
        if out.len() == limit {
            break;
        }
        out.push((m, 1));
    }
    out
}

/// Newest message id the reviewer can mark read for this agent.
pub fn latest_to_reviewer(name: &str, messages: &[Message]) -> Option<u64> {
    messages
        .iter()
        .rev()
        .find(|m| m.from == name && m.to == REVIEWER)
        .map(|m| m.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: u64, from: &str, to: &str, body: &str) -> Message {
        Message {
            id,
            from: from.into(),
            to: to.into(),
            body: body.into(),
            reply_to: None,
        }
    }

    #[test]
    fn groups_by_what_the_reviewer_must_do() {
        let agents = [
            Agent {
                name: "codex-1",
                provider: "codex",
                running: true,
            },
            Agent {
                name: "claude-2",
                provider: "claude",
                running: false,
            },
            Agent {
                name: "claude-3",
                provider: "claude",
                running: true,
            },
        ];
        let messages = vec![
            msg(1, REVIEWER, "codex-1", "Lead the team.\nDetails"),
            msg(2, "codex-1", "claude-3", "Take the parser"),
            msg(3, "claude-3", REVIEWER, "Can I change the public API?"),
            msg(4, "codex-1", "all", "Status check"),
        ];
        let mut seen = HashMap::new();
        let rows = rows(&agents, Some("codex-1"), &messages, &seen, &BTreeMap::new());
        let order: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.group)).collect();
        assert_eq!(
            order,
            [
                ("claude-3", Group::NeedsYou),
                ("codex-1", Group::Working),
                ("claude-2", Group::Exited)
            ]
        );
        assert!(rows[1].lead && !rows[0].lead);
        assert_eq!(rows[0].unread, 1);
        assert_eq!(
            rows[0].activity.as_deref(),
            Some("From codex-1: Status check")
        );
        assert_eq!(rows[1].activity.as_deref(), Some("To all: Status check"));
        assert_eq!((rows[1].sent, rows[1].received), (2, 1));
        assert_eq!(rows[2].received, 1);

        seen.insert(
            "claude-3".into(),
            latest_to_reviewer("claude-3", &messages).unwrap(),
        );
        let rows = super::rows(&agents, Some("codex-1"), &messages, &seen, &BTreeMap::new());
        assert_eq!(rows[0].group, Group::Working);
        assert_eq!(rows[0].unread, 0);
    }

    fn status(state: AgentState) -> Status {
        Status {
            state,
            activity: "Parser tests".into(),
            question: None,
            plan: Vec::new(),
            files: Vec::new(),
            checks: Vec::new(),
            revision: 1,
        }
    }

    #[test]
    fn reports_move_agents_between_groups_and_show_progress() {
        use crate::relay::{CheckReport, PlanItem};
        let agents = [
            Agent {
                name: "a",
                provider: "codex",
                running: true,
            },
            Agent {
                name: "b",
                provider: "claude",
                running: true,
            },
            Agent {
                name: "c",
                provider: "claude",
                running: false,
            },
            Agent {
                name: "d",
                provider: "claude",
                running: false,
            },
        ];
        let mut reports = BTreeMap::new();
        let mut done = status(AgentState::Done);
        done.plan = vec![
            PlanItem {
                text: "one".into(),
                state: StepState::Done,
            },
            PlanItem {
                text: "two".into(),
                state: StepState::Done,
            },
        ];
        done.checks.push(CheckReport {
            name: "cargo test".into(),
            outcome: CheckOutcome::Fail,
            detail: None,
        });
        reports.insert("a".to_string(), done);
        reports.insert("b".to_string(), status(AgentState::Blocked));
        // An exited agent cannot answer, so its old question is not "Needs you".
        reports.insert("c".to_string(), status(AgentState::NeedsInput));
        let rows = rows(&agents, None, &[], &HashMap::new(), &reports);
        let order: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.group)).collect();
        assert_eq!(
            order,
            [
                ("b", Group::NeedsYou),
                ("a", Group::ReadyForReview),
                ("c", Group::Exited),
                ("d", Group::Exited)
            ]
        );
        assert_eq!(rows[1].progress(), Some((2, 2)));
        assert_eq!(rows[1].failing_checks(), 1);
        assert_eq!(rows[1].activity.as_deref(), Some("Reported: Parser tests"));
        assert_eq!(rows[3].progress(), None);
    }

    #[test]
    fn concerns_cross_check_reports_against_git_and_checks() {
        use crate::relay::{CheckReport, PlanItem};
        let mut report = status(AgentState::Done);
        report.files = vec!["src/a.rs".into(), "./src/b.rs".into()];
        report.plan.push(PlanItem {
            text: "x".into(),
            state: StepState::Active,
        });
        let found = concerns(&report, true, |f| f == "src/b.rs");
        assert_eq!(
            found,
            [
                "Reported done without a passing check",
                "Reported done with unfinished plan steps",
                "Reported files without changes in Git: src/a.rs"
            ]
        );
        report.plan.clear();
        report.files.clear();
        report.checks.push(CheckReport {
            name: "cargo test".into(),
            outcome: CheckOutcome::Pass,
            detail: None,
        });
        assert!(concerns(&report, true, |_| true).is_empty());
        let working = status(AgentState::Working);
        assert_eq!(
            concerns(&working, false, |_| true),
            ["Process exited while reporting work in progress"]
        );
    }

    #[test]
    fn assignment_and_activity_are_scoped_to_one_agent() {
        let messages = vec![
            msg(1, "claude-3", "codex-1", "hello"),
            msg(2, "codex-1", "claude-3", "Own src/parser.rs"),
            msg(3, "claude-3", REVIEWER, "working"),
            msg(4, "claude-3", REVIEWER, "working"),
            msg(5, "codex-9", "codex-1", "unrelated"),
        ];
        assert_eq!(
            assignment("claude-3", Some("codex-1"), &messages).map(|m| m.id),
            Some(2)
        );
        assert_eq!(assignment("claude-3", None, &messages), None);
        let feed = activity("claude-3", &messages, 2);
        assert_eq!(
            feed.iter().map(|(m, n)| (m.id, *n)).collect::<Vec<_>>(),
            [(4, 2), (2, 1)]
        );
        assert_eq!(one_line("  \n  first line  \nsecond", 80), "first line");
        assert_eq!(one_line("abcdefgh", 6), "abc...");
    }
}
