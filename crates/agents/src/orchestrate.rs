//! Show agent activity and what needs review. Check reports against Git, tab state
//! and relay messages. Leave missing details unknown.
use crate::relay::{AgentState, CheckOutcome, Message, Status, StepState};
use std::collections::{BTreeMap, HashMap};

/// Reviewer's relay ID.
pub const REVIEWER: &str = "reviewer";

/// Most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// A running agent has a question.
    NeedsYou,
    /// Blocked without a question.
    Blocked,
    /// Agent says it's done.
    ReadyForReview,
    /// Still running.
    Working,
    /// Process ended.
    Exited,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::NeedsYou,
        Group::Blocked,
        Group::ReadyForReview,
        Group::Working,
        Group::Exited,
    ];

    pub fn needs_attention(self) -> bool {
        matches!(self, Self::NeedsYou | Self::Blocked)
    }

    pub fn label(self) -> &'static str {
        match self {
            Group::NeedsYou => "Needs you",
            Group::Blocked => "Blocked",
            Group::ReadyForReview => "Ready for review",
            Group::Working => "Working",
            Group::Exited => "Exited",
        }
    }
}

/// One agent tab.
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
    /// Latest incoming or outgoing message preview.
    pub activity: Option<String>,
    /// Latest unread message preview for the reviewer.
    pub unread_preview: Option<String>,
    /// Messages the reviewer hasn't opened in Orchestrate.
    pub unread: usize,
    /// Latest status report, if any.
    pub status: Option<Status>,
}

impl Row {
    /// Never imply approval when the agent didn't propose a reply.
    pub fn suggested_reply(&self, messages: &[Message]) -> Option<String> {
        if !self.running {
            return None;
        }
        let question = self.group.needs_attention();
        let last = messages.iter().rev().find(|m| {
            (m.from == self.name && m.to == REVIEWER) || (m.from == REVIEWER && m.to == self.name)
        });
        if !question && last.is_none_or(|m| m.from == REVIEWER) {
            return None;
        }
        if let Some(reply) = self
            .status
            .as_ref()
            .and_then(|s| s.suggested_reply.as_ref())
        {
            return Some(reply.clone());
        }
        Some(
            match self.group {
                Group::NeedsYou => "Which option do you recommend and why?",
                Group::Blocked => "What do you need from me to unblock this?",
                _ => "Thanks for the update. What would you prioritize next and why?",
            }
            .into(),
        )
    }

    /// Opening a message doesn't clear the question or blocker.
    pub fn attention(&self) -> Option<&str> {
        let status = self.status.as_ref()?;
        match self.group {
            Group::NeedsYou => status.question.as_deref(),
            Group::Blocked => Some(&status.activity),
            _ => None,
        }
    }

    pub fn headline(&self) -> String {
        self.attention()
            .map(preview)
            .or_else(|| self.unread_preview.clone())
            .or_else(|| self.status.as_ref().map(|s| one_line(&s.activity, 160)))
            .or_else(|| self.activity.clone())
            .unwrap_or_else(|| "No activity yet".into())
    }

    /// Completed and total steps, if the agent shared a plan.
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

/// One Team send. Each recipient gets a separate inbox ID.
pub struct TeamRequest {
    pub prompt: String,
    pub sent: BTreeMap<String, u64>,
}

impl TeamRequest {
    /// Keep multipart replies in order. Older clients can omit reply_to.
    pub fn replies<'a>(&self, messages: &'a [Message]) -> Vec<&'a Message> {
        let mut superseded = std::collections::HashSet::new();
        let mut replies = Vec::new();
        for m in messages {
            if m.from == REVIEWER && self.sent.get(&m.to).is_some_and(|id| m.id > *id) {
                superseded.insert(m.to.as_str());
            }
            let Some(&id) = self.sent.get(&m.from) else {
                continue;
            };
            if m.to == REVIEWER
                && m.id > id
                && match m.reply_to {
                    Some(parent) => parent == id,
                    None => !superseded.contains(m.from.as_str()),
                }
            {
                replies.push(m);
            }
        }
        replies
    }
}

/// Results reported by finished agents.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FinalUpdate {
    /// Agent name and full update.
    pub notes: Vec<(String, String)>,
    /// Individual reports behind the lead's summary.
    pub reports: Vec<(String, String)>,
    /// Agent, failed check and reported reason.
    pub failing: Vec<(String, String, Option<String>)>,
}

/// Use the lead's summary if available. Otherwise show each finished agent's full
/// summary, latest message to the reviewer or final activity, in that order.
pub fn final_update(rows: &[Row], messages: &[Message]) -> Option<FinalUpdate> {
    let done: Vec<(&Row, &Status)> = rows
        .iter()
        .filter_map(|row| Some((row, row.status.as_ref()?)))
        .filter(|(_, status)| status.state == AgentState::Done)
        .collect();
    if done.is_empty() {
        return None;
    }
    let lead = done
        .iter()
        .find(|(row, status)| row.lead && status.summary.is_some());
    let mut notes = Vec::new();
    let mut reports = Vec::new();
    for (row, status) in &done {
        let text = status.summary.clone().unwrap_or_else(|| {
            messages
                .iter()
                .rev()
                .find(|m| m.from == row.name && m.to == REVIEWER)
                .map_or_else(|| status.activity.clone(), |m| m.body.clone())
        });
        let target = if lead.is_some() && !row.lead {
            &mut reports
        } else {
            &mut notes
        };
        target.push((row.name.clone(), text));
    }
    let failing = done
        .iter()
        .flat_map(|(row, status)| {
            status
                .checks
                .iter()
                .filter(|check| check.outcome == CheckOutcome::Fail)
                .map(|check| (row.name.clone(), check.name.clone(), check.detail.clone()))
        })
        .collect();
    Some(FinalUpdate {
        notes,
        reports,
        failing,
    })
}

/// Flag gaps in the report. `changed` checks repo-relative paths against Git's working tree.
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

/// Trim and shorten the first nonempty line.
pub fn one_line(text: &str, max: usize) -> String {
    let text = crate::shared_images::readable(text);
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

fn preview(text: &str) -> String {
    one_line(&text.split_whitespace().collect::<Vec<_>>().join(" "), 160)
}

/// Sort unread mail first within each group. It doesn't change agent status.
/// `seen` tracks the last message ID opened per agent.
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
            let group = match status.as_ref().map(|s| s.state) {
                Some(AgentState::Done) => Group::ReadyForReview,
                _ if !agent.running => Group::Exited,
                Some(AgentState::NeedsInput | AgentState::Blocked) => {
                    if status.as_ref().is_some_and(|s| s.question.is_some()) {
                        Group::NeedsYou
                    } else {
                        Group::Blocked
                    }
                }
                _ => Group::Working,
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
                unread_preview: unread.last().map(|m| preview(&m.body)),
                unread: unread.len(),
                status,
            }
        })
        .collect();
    rows.sort_by_key(|r| (r.group, r.unread == 0));
    rows
}

/// Flag missing or shared file claims once an agent reports files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ownership {
    /// Git changes nobody claimed.
    pub unclaimed: Vec<String>,
    /// Shared files and the agents claiming them.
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

/// Short activity times like `4m ago`.
pub fn ago(elapsed: std::time::Duration) -> String {
    let s = elapsed.as_secs();
    match s {
        0..=44 => "just now".into(),
        45..=3599 => format!("{}m ago", (s + 30) / 60),
        _ => format!("{}h ago", s / 3600),
    }
}

/// First message from the reviewer or lead.
pub fn assignment<'a>(
    name: &str,
    lead: Option<&str>,
    messages: &'a [Message],
) -> Option<&'a Message> {
    messages.iter().find(|m| {
        m.to == name && (m.from == REVIEWER || (lead == Some(m.from.as_str()) && m.from != name))
    })
}

/// One line of a chat thread with you.
#[derive(Debug)]
pub struct Turn<'a> {
    pub message: &'a Message,
    /// Everyone one of your messages went to. Empty for replies.
    pub to: Vec<&'a str>,
}

impl Turn<'_> {
    pub fn mine(&self) -> bool {
        self.message.from == REVIEWER
    }
}

/// Your messages to anyone `with` accepts and their messages to you, oldest first.
/// Skips setup messages up to `after`. One team send appears once with every
/// recipient. Keeps the last `limit` turns.
pub fn chat<'a>(
    messages: &'a [Message],
    with: impl Fn(&str) -> bool,
    after: u64,
    limit: usize,
) -> Vec<Turn<'a>> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut batches = std::collections::HashMap::new();
    for m in messages.iter().filter(|m| m.id > after) {
        if m.from == REVIEWER && with(&m.to) {
            if let Some(batch) = m.batch {
                if let Some(&i) = batches.get(&batch) {
                    let turn: &mut Turn = &mut turns[i];
                    turn.to.push(&m.to);
                    continue;
                }
                batches.insert(batch, turns.len());
            }
            turns.push(Turn {
                message: m,
                to: vec![&m.to],
            });
        } else if m.to == REVIEWER && with(&m.from) {
            turns.push(Turn {
                message: m,
                to: Vec::new(),
            });
        }
    }
    let skip = turns.len().saturating_sub(limit);
    turns.drain(..skip);
    turns
}

/// Your team goal as a message, timed like the setup message it went out with.
pub fn goal_message(goal: &str, lead: &str, after: u64, messages: &[Message]) -> Message {
    Message {
        id: after,
        sent_at_ms: messages
            .iter()
            .find(|m| m.id == after)
            .and_then(|m| m.sent_at_ms),
        from: REVIEWER.into(),
        to: lead.into(),
        body: goal.trim().into(),
        reply_to: None,
        batch: None,
    }
}

/// Open a team chat with your goal so it never starts mid-task.
/// Skips it when a message you sent already carries the goal.
pub fn with_goal<'a>(
    turns: Vec<Turn<'a>>,
    goal: &'a Message,
    members: &'a [String],
) -> Vec<Turn<'a>> {
    let shown = goal.body.is_empty()
        || turns
            .iter()
            .any(|t| t.mine() && t.message.body.contains(&goal.body));
    if shown {
        return turns;
    }
    let mut all = vec![Turn {
        message: goal,
        to: members.iter().map(String::as_str).collect(),
    }];
    all.extend(turns);
    all
}

/// Pin the latest direct message so the unread preview opens to the full text.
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
    if limit > 0 {
        if let Some(i) = out
            .iter()
            .position(|(m, _)| m.from == name && m.to == REVIEWER)
        {
            out[..=i].rotate_right(1);
        } else if let Some(message) = latest_to_reviewer(name, messages) {
            out.insert(0, (message, 1));
            out.truncate(limit);
        }
    }
    out
}

/// Latest message this agent sent to the reviewer.
pub fn latest_to_reviewer<'a>(name: &str, messages: &'a [Message]) -> Option<&'a Message> {
    messages
        .iter()
        .rev()
        .find(|m| m.from == name && m.to == REVIEWER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_shows_both_sides_in_order_and_merges_team_sends() {
        let mut team = msg(4, REVIEWER, "lead", "Status?");
        team.batch = Some(4);
        let mut copy = msg(5, REVIEWER, "worker", "Status?");
        copy.batch = Some(4);
        let messages = [
            msg(1, REVIEWER, "lead", "Role prompt"),
            msg(2, "lead", "worker", "Private assignment"),
            msg(3, "other", REVIEWER, "Separate tab"),
            team,
            copy,
            msg(6, "worker", REVIEWER, "Tests pass."),
            msg(7, "lead", REVIEWER, "Almost done."),
        ];
        let members = ["lead", "worker"];
        let turns = chat(&messages, |n| members.contains(&n), 1, 10);
        let ids: Vec<_> = turns.iter().map(|t| t.message.id).collect();
        assert_eq!(ids, [4, 6, 7]);
        assert!(turns[0].mine());
        assert_eq!(turns[0].to, ["lead", "worker"]);
        assert!(!turns[1].mine() && turns[1].to.is_empty());

        let solo = chat(&messages, |n| n == "worker", 0, 10);
        assert_eq!(
            solo.iter().map(|t| t.message.id).collect::<Vec<_>>(),
            [5, 6]
        );
        assert_eq!(solo[0].to, ["worker"]);

        let last = chat(&messages, |n| members.contains(&n), 0, 2);
        assert_eq!(
            last.iter().map(|t| t.message.id).collect::<Vec<_>>(),
            [6, 7]
        );
    }

    #[test]
    fn team_chats_open_with_the_goal_once() {
        let members = vec!["lead".to_owned(), "worker".to_owned()];
        let messages = [
            msg(3, REVIEWER, "lead", "Role prompt"),
            msg(4, "lead", REVIEWER, "On it."),
        ];
        let goal = goal_message("  Ship the menu  ", "lead", 3, &messages);
        assert_eq!(goal.body, "Ship the menu");
        let turns = with_goal(chat(&messages, |_| true, 3, 10), &goal, &members);
        assert_eq!(turns.len(), 2);
        assert!(turns[0].mine() && turns[0].message.body == "Ship the menu");
        assert_eq!(turns[0].to, ["lead", "worker"]);

        let carried = [msg(1, REVIEWER, "lead", "Role: lead. Goal: Ship the menu")];
        let turns = with_goal(chat(&carried, |_| true, 0, 10), &goal, &members);
        assert_eq!(turns.len(), 1, "The goal is already in the thread");
    }

    fn msg(id: u64, from: &str, to: &str, body: &str) -> Message {
        Message {
            id,
            sent_at_ms: None,
            batch: None,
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
                ("claude-3", Group::Working),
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
        // Keep unread mail ahead of newer team chat.
        assert_eq!(rows[0].headline(), "Can I change the public API?");
        assert_eq!(rows[1].headline(), "To all: Status check");

        seen.insert(
            "claude-3".into(),
            latest_to_reviewer("claude-3", &messages).unwrap().id,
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
            suggested_reply: None,
            summary: None,
            plan: Vec::new(),
            files: Vec::new(),
            checks: Vec::new(),
            revision: 1,
        }
    }

    #[test]
    fn opening_a_save_acknowledgment_only_clears_the_unread_badge() {
        use crate::scene::{shots, Scene};
        let agents = [Agent {
            name: "a",
            provider: "codex",
            running: true,
        }];
        let messages = [
            msg(1, "a", REVIEWER, "SAVED\nAudit complete."),
            msg(2, "b", "a", "Thanks"),
            msg(3, "a", "b", "Finished"),
        ];
        let reports = BTreeMap::from([("a".into(), status(AgentState::Done))]);
        for read in [0, 1] {
            let seen = HashMap::from([("a".into(), read)]);
            let rows = rows(&agents, None, &messages, &seen, &reports);
            assert_eq!(rows[0].unread, usize::from(read == 0));
            assert_eq!(rows[0].group, Group::ReadyForReview);
            assert_eq!(rows[0].attention(), None);
            assert_eq!(shots(&rows, None)[0].scene, Scene::Done);
            assert_eq!(shots(&rows, Some("a"))[0].scene, Scene::Done);
        }
        assert_eq!(
            activity("a", &messages, 2)[0].0.body,
            "SAVED\nAudit complete."
        );
        let feed = activity("a", &messages, 3);
        assert_eq!(
            feed.iter().map(|(m, _)| m.id).collect::<Vec<_>>(),
            [1, 3, 2]
        );
    }

    #[test]
    fn only_live_questions_show_a_question_mark_and_opening_keeps_the_full_text() {
        use crate::scene::{shots, Scene};
        let agents = [Agent {
            name: "a",
            provider: "codex",
            running: true,
        }];
        let messages = [msg(1, "a", REVIEWER, "Progress update")];
        let question = format!("{}\nWhich target should I use?", "Context. ".repeat(25));
        let mut report = status(AgentState::NeedsInput);
        report.question = Some(question.clone());
        let show = |report: &Status, read| {
            let seen = HashMap::from([("a".into(), read)]);
            let reports = BTreeMap::from([("a".into(), report.clone())]);
            rows(&agents, None, &messages, &seen, &reports)
        };
        for read in [0, 1] {
            let rows = show(&report, read);
            assert_eq!(rows[0].attention(), Some(question.as_str()));
            assert_eq!(shots(&rows, Some("a"))[0].scene, Scene::Ask);
        }
        report.state = AgentState::Working;
        assert_eq!(show(&report, 1)[0].attention(), None);
        report.state = AgentState::Blocked;
        report.question = None;
        let rows = show(&report, 0);
        assert_eq!(rows[0].group, Group::Blocked);
        assert_eq!(rows[0].headline(), report.activity);
        assert_eq!(rows[0].attention(), Some(report.activity.as_str()));
        assert_eq!(shots(&rows, None)[0].scene, Scene::Blocked);
    }

    #[test]
    fn followup_keeps_full_replies_separate_from_other_traffic() {
        let request = TeamRequest {
            prompt: "Plan and sources?".into(),
            sent: BTreeMap::from([("lead".into(), 2), ("worker".into(), 3)]),
        };
        let long = format!(
            "{}\n1. Review\n2. Test\nhttps://example.com",
            "Finding ".repeat(200)
        );
        let mut messages = [
            msg(1, "worker", REVIEWER, "Old"),
            msg(2, REVIEWER, "lead", &request.prompt),
            msg(3, REVIEWER, "worker", &request.prompt),
            msg(4, "worker", REVIEWER, &long),
            msg(5, "worker", "lead", "Reported"),
            msg(6, "lead", REVIEWER, "Lead answer"),
            msg(7, "other", REVIEWER, "Unrelated"),
            msg(8, "lead", REVIEWER, "Old thread"),
            msg(9, REVIEWER, "worker", "Another question"),
            msg(10, "worker", REVIEWER, "Different answer"),
            msg(11, "worker", REVIEWER, "Second part"),
        ];
        messages[4 - 1].reply_to = Some(3);
        messages[8 - 1].reply_to = Some(1);
        messages[11 - 1].reply_to = Some(3);
        let replies = request.replies(&messages);
        assert_eq!(replies.iter().map(|m| m.id).collect::<Vec<_>>(), [4, 6, 11]);
        assert_eq!(replies[0].body, long);
    }

    #[test]
    fn suggestions_follow_the_selected_agent_and_pending_request() {
        let agents = [Agent {
            name: "a",
            provider: "codex",
            running: true,
        }];
        let mut s = status(AgentState::NeedsInput);
        s.question = Some("Which layout?".into());
        s.suggested_reply = Some("Compare both layouts first.".into());
        let reports = BTreeMap::from([("a".into(), s)]);
        let mut row = rows(&agents, None, &[], &HashMap::new(), &reports).remove(0);
        assert_eq!(
            row.suggested_reply(&[]).as_deref(),
            Some("Compare both layouts first.")
        );
        row.status = None;
        assert!(row.suggested_reply(&[]).unwrap().contains("recommend"));
        row.group = Group::Working;
        let messages = [
            msg(1, "b", REVIEWER, "Other"),
            msg(2, "a", REVIEWER, "Ready"),
            msg(3, REVIEWER, "a", "Thanks"),
        ];
        assert!(row.suggested_reply(&messages[..1]).is_none());
        assert!(row.suggested_reply(&messages[..2]).is_some());
        assert!(row.suggested_reply(&messages).is_none());
        row.running = false;
        assert!(row.suggested_reply(&messages[..2]).is_none());
    }

    #[test]
    fn the_final_update_prefers_the_lead_and_never_shortens() {
        use crate::relay::CheckReport;
        let agent = |name| Agent {
            name,
            provider: "codex",
            running: true,
        };
        let agents = [agent("lead"), agent("worker")];
        let long = "Audit complete. ".repeat(18);
        let mut lead = status(AgentState::Done);
        lead.activity = long.clone();
        lead.checks = vec![CheckReport {
            name: "gradlew build".into(),
            outcome: CheckOutcome::Fail,
            detail: Some("Missing symbol".into()),
        }];
        let mut worker = status(AgentState::Done);
        worker.summary = Some("Flight checked".into());
        let update = |lead: &Status, worker: &Status, messages: &[Message]| {
            let statuses = BTreeMap::from([
                ("lead".to_owned(), lead.clone()),
                ("worker".to_owned(), worker.clone()),
            ]);
            let rows = rows(&agents, Some("lead"), messages, &HashMap::new(), &statuses);
            final_update(&rows, messages)
        };
        // Without a lead summary, show both updates in full.
        let both = update(&lead, &worker, &[]).unwrap();
        assert!(both.notes.contains(&("lead".into(), long)));
        assert!(both
            .notes
            .contains(&("worker".into(), "Flight checked".into())));
        assert_eq!(
            both.failing,
            [(
                "lead".into(),
                "gradlew build".into(),
                Some("Missing symbol".into())
            )]
        );
        let sent = [msg(1, "lead", REVIEWER, "Full findings")];
        let messaged = update(&lead, &worker, &sent).unwrap();
        assert!(messaged
            .notes
            .contains(&("lead".into(), "Full findings".into())));
        lead.summary = Some("Not ready to ship".into());
        let team = update(&lead, &worker, &sent).unwrap();
        assert_eq!(team.notes, [("lead".into(), "Not ready to ship".into())]);
        assert_eq!(team.reports, [("worker".into(), "Flight checked".into())]);
        assert_eq!(team.failing.len(), 1);
        let busy = status(AgentState::Working);
        assert_eq!(update(&busy, &busy, &[]), None);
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
        // Ignore old questions after the agent exits.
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
