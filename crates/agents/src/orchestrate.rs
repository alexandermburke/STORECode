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
    /// What the agent waits on: its question, or its newest unread message.
    pub waiting: Option<String>,
    /// Messages to the reviewer not yet opened in Orchestrate.
    pub unread: usize,
    /// The agent's latest report, if any.
    pub status: Option<Status>,
}

impl Row {
    /// The one line that matters most now: what the agent waits on, else what
    /// it says it is doing, else its newest message.
    pub fn headline(&self) -> String {
        self.waiting
            .clone()
            .or_else(|| self.status.as_ref().map(|s| one_line(&s.activity, 160)))
            .or_else(|| self.activity.clone())
            .unwrap_or_else(|| "No activity yet".into())
    }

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

/// "3 agents · 1 needs you · 2 working", leaving out empty groups.
pub fn summary(rows: &[Row]) -> String {
    let mut parts = vec![match rows.len() {
        1 => "1 agent".to_owned(),
        n => format!("{n} agents"),
    }];
    for group in Group::ALL {
        let count = rows.iter().filter(|r| r.group == group).count();
        if count > 0 {
            parts.push(match (group, count) {
                (Group::NeedsYou, 2..) => format!("{count} need you"),
                _ => format!("{count} {}", group.label().to_lowercase()),
            });
        }
    }
    parts.join(" · ")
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
            let unread: Vec<_> = messages
                .iter()
                .filter(|m| m.from == agent.name && m.to == REVIEWER && m.id > read)
                .collect();
            let status = statuses.get(agent.name).cloned();
            let state = status.as_ref().map(|s| s.state);
            let asking = agent.running
                && matches!(state, Some(AgentState::NeedsInput | AgentState::Blocked));
            let waiting = status
                .as_ref()
                .filter(|_| asking)
                .and_then(|s| s.question.as_deref())
                .or(unread.last().map(|m| m.body.as_str()))
                .map(|text| one_line(&text.split_whitespace().collect::<Vec<_>>().join(" "), 160));
            let group = if !unread.is_empty() || asking {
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
                    let who = |id: &str| if id == REVIEWER { "you" } else { id }.to_owned();
                    let direction = if m.from == agent.name {
                        format!("To {}", who(&m.to))
                    } else {
                        format!("From {}", who(&m.from))
                    };
                    format!("{direction}: {}", one_line(&m.body, 80))
                });
            Row {
                name: agent.name.to_owned(),
                provider: agent.provider.to_owned(),
                lead: lead == Some(agent.name),
                running: agent.running,
                group,
                activity,
                waiting,
                unread: unread.len(),
                status,
            }
        })
        .collect();
    rows.sort_by_key(|r| r.group);
    rows
}

/// Files no agent claims and files more than one agent claims, from reported
/// ownership. Empty until at least one agent reports files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ownership {
    /// Changed in Git, but no agent listed it.
    pub unclaimed: Vec<String>,
    /// Listed by two or more agents, with who listed it.
    pub shared: Vec<(String, Vec<String>)>,
}

pub fn ownership(statuses: &BTreeMap<String, Status>, changed: &[String]) -> Ownership {
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (agent, status) in statuses {
        for file in &status.files {
            let file = file.trim_start_matches("./").replace('\\', "/");
            let list = owners.entry(file).or_default();
            if !list.contains(agent) {
                list.push(agent.clone());
            }
        }
    }
    if owners.is_empty() {
        return Ownership::default();
    }
    Ownership {
        unclaimed: changed
            .iter()
            .filter(|f| !owners.contains_key(f.as_str()))
            .cloned()
            .collect(),
        shared: owners.into_iter().filter(|(_, a)| a.len() > 1).collect(),
    }
}

/// "just now", "4m ago", "2h ago" for activity times.
pub fn ago(elapsed: std::time::Duration) -> String {
    let s = elapsed.as_secs();
    match s {
        0..=44 => "just now".into(),
        45..=3599 => format!("{}m ago", (s + 30) / 60),
        _ => format!("{}h ago", s / 3600),
    }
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
        // An unread message to the reviewer outranks newer traffic.
        assert_eq!(rows[0].headline(), "Can I change the public API?");
        assert_eq!(rows[1].headline(), "To all: Status check");
        assert_eq!(
            summary(&rows),
            "3 agents · 1 needs you · 1 working · 1 exited"
        );

        seen.insert(
            "claude-3".into(),
            latest_to_reviewer("claude-3", &messages).unwrap(),
        );
        let rows = super::rows(&agents, Some("codex-1"), &messages, &seen, &BTreeMap::new());
        assert_eq!(rows[0].group, Group::Working);
        assert_eq!(rows[0].unread, 0);
        assert_eq!(rows[1].headline(), "From codex-1: Status check");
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
        let mut blocked = status(AgentState::Blocked);
        blocked.question = Some("Which port?\nDetails".into());
        reports.insert("b".to_string(), blocked);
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
        assert_eq!(rows[0].headline(), "Which port? Details");
        assert_eq!(rows[1].headline(), "Parser tests");
        assert_eq!(rows[3].headline(), "No activity yet");
        assert_eq!(rows[3].progress(), None);
    }

    #[test]
    fn ownership_finds_unclaimed_and_shared_files() {
        let mut statuses = BTreeMap::new();
        assert_eq!(ownership(&statuses, &["a.rs".into()]), Ownership::default());
        let mut a = status(AgentState::Working);
        a.files = vec!["src/a.rs".into(), "./src/shared.rs".into()];
        let mut b = status(AgentState::Working);
        b.files = vec!["src\\shared.rs".into(), "src/b.rs".into()];
        statuses.insert("a".to_string(), a);
        statuses.insert("b".to_string(), b);
        let found = ownership(
            &statuses,
            &[
                "src/a.rs".into(),
                "src/shared.rs".into(),
                "README.md".into(),
            ],
        );
        assert_eq!(found.unclaimed, ["README.md"]);
        assert_eq!(
            found.shared,
            [(
                "src/shared.rs".to_string(),
                vec!["a".to_string(), "b".to_string()]
            )]
        );
        assert_eq!(ago(std::time::Duration::from_secs(10)), "just now");
        assert_eq!(ago(std::time::Duration::from_secs(250)), "4m ago");
        assert_eq!(ago(std::time::Duration::from_secs(7300)), "2h ago");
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
