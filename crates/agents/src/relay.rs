//! One in-memory mailbox per project on loopback. Terminal children inherit a bearer
//! token. The relay checks identity and never runs message text.

use anyhow::{anyhow, ensure, Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

const PORT: &str = "STORE_CODE_RELAY_PORT";
const TOKEN: &str = "STORE_CODE_RELAY_TOKEN";
const HISTORY: usize = 128;
const STATUSES: usize = 64;
const MAX_REQUEST: usize = 16 * 1024;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Command {
    List,
    Inbox {
        after: u64,
    },
    Send {
        to: String,
        body: String,
        reply_to: Option<u64>,
    },
    /// Replace the sender's report. The app still checks it.
    Report {
        status: Status,
    },
    /// Read the full team goal. Long goals don't fit in a prompt or message.
    Goal,
}

/// Self-reported agent status.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Working,
    /// Waiting for the reviewer. Include `question`.
    NeedsInput,
    /// Needs outside help to continue.
    Blocked,
    /// Ready for review.
    Done,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    Active,
    Done,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanItem {
    pub text: String,
    pub state: StepState,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Pass,
    Fail,
    Pending,
    /// Skipped on purpose. Explain why in `detail`.
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckReport {
    /// Check name or command, like `cargo test --workspace`.
    pub name: String,
    pub outcome: CheckOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub state: AgentState,
    /// Current step in one line.
    pub activity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// Editable suggestion only. The reviewer decides what to send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_reply: Option<String>,
    /// Full summary when done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<PlanItem>,
    /// Owned or changed files relative to the repo root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckReport>,
    /// Relay sequence number across all reports.
    #[serde(default)]
    pub revision: u64,
}

fn plain(text: &str, max: usize, multiline: bool) -> bool {
    text.len() <= max
        && text
            .chars()
            .all(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\r' | '\t')))
}

impl Status {
    /// Limit reports to plain text that fits the review UI.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.activity.trim().is_empty() && plain(&self.activity, 300, false),
            "Activity must be one line of 1 to 300 bytes"
        );
        if let Some(q) = &self.question {
            ensure!(
                !q.trim().is_empty() && plain(q, 2000, true),
                "Question must be 1 to 2000 bytes"
            );
        }
        if let Some(reply) = &self.suggested_reply {
            ensure!(
                !reply.trim().is_empty() && plain(reply, 320, false),
                "Suggested reply must be one line of 1 to 320 bytes"
            );
        }
        if let Some(text) = &self.summary {
            ensure!(
                !text.trim().is_empty() && plain(text, 4000, true),
                "Summary must be 1 to 4000 bytes of plain text"
            );
        }
        ensure!(
            self.state != AgentState::NeedsInput || self.question.is_some(),
            "needs_input requires a question"
        );
        ensure!(self.plan.len() <= 30, "Report up to 30 plan items");
        for item in &self.plan {
            ensure!(
                !item.text.trim().is_empty() && plain(&item.text, 200, false),
                "Plan items must be one line of 1 to 200 bytes"
            );
        }
        ensure!(self.files.len() <= 100, "Report up to 100 files");
        for file in &self.files {
            ensure!(
                !file.trim().is_empty() && plain(file, 260, false),
                "File paths must be 1 to 260 bytes"
            );
        }
        ensure!(self.checks.len() <= 20, "Report up to 20 checks");
        for check in &self.checks {
            ensure!(
                !check.name.trim().is_empty() && plain(&check.name, 120, false),
                "Check names must be one line of 1 to 120 bytes"
            );
            if let Some(detail) = &check.detail {
                ensure!(
                    plain(detail, 1000, true),
                    "Check detail must be up to 1000 bytes"
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    pub peers: Vec<String>,
    pub messages: Vec<Message>,
    /// Last unread message lost from this inbox after the requested cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missed_through: Option<u64>,
    /// All reports for the reviewer, current worker reports for the team lead.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub statuses: BTreeMap<String, Status>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub status_revision: u64,
    /// Last read message ID per connected peer. Only the reviewer sees it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub read: BTreeMap<String, u64>,
    /// Only set when an agent asks for the goal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    /// Relay receipt time in Unix milliseconds. IDs still determine order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at_ms: Option<i64>,
    pub from: String,
    pub to: String,
    pub body: String,
    pub reply_to: Option<u64>,
    /// Copies of one reviewer message share this ID but keep separate reply IDs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<u64>,
}

fn local_zone() -> &'static jiff::tz::TimeZone {
    static ZONE: std::sync::OnceLock<jiff::tz::TimeZone> = std::sync::OnceLock::new();
    ZONE.get_or_init(jiff::tz::TimeZone::system)
}

impl Message {
    pub fn time_label(&self) -> Option<String> {
        self.time_in(local_zone())
    }

    fn time_in(&self, zone: &jiff::tz::TimeZone) -> Option<String> {
        let timestamp = jiff::Timestamp::from_millisecond(self.sent_at_ms?).ok()?;
        Some(
            timestamp
                .to_zoned(zone.clone())
                .strftime("%b %-d · %-I:%M:%S %p")
                .to_string(),
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    token: String,
    command: Command,
}

type Response = Result<Snapshot, String>;

struct Peer {
    token: String,
    joined_after: u64,
    /// Last message ID read in this inbox.
    read: u64,
    missed_through: Option<u64>,
}

struct TeamScope {
    lead: String,
    workers: Vec<String>,
    since: u64,
}

#[derive(Default)]
struct State {
    team: Option<TeamScope>,
    peers: BTreeMap<String, Peer>,
    messages: VecDeque<Message>,
    last_id: u64,
    statuses: BTreeMap<String, Status>,
    status_revision: u64,
    goal: String,
}

impl State {
    fn begin_team(&mut self, lead: &str, workers: &[String]) {
        self.team = Some(TeamScope {
            lead: lead.to_owned(),
            workers: workers.to_vec(),
            since: self.status_revision,
        });
    }

    fn peers(&self) -> Vec<String> {
        self.peers.keys().cloned().collect()
    }

    fn handle(&mut self, request: Request) -> Result<Snapshot> {
        let (id, peer) = self
            .peers
            .iter()
            .find(|(_, peer)| peer.token == request.token)
            .context("Invalid or expired relay token")?;
        let visible = |m: &Message| m.id > peer.joined_after && (m.to == *id || m.to == "all");
        let mut statuses = BTreeMap::new();
        let mut read_upto = None;
        let mut missed_through = None;
        let mut evicted = None;
        let mut goal = None;
        let messages = match request.command {
            Command::List => {
                // The relay token determines the role. Ignore reports predating this team.
                if let Some(team) = self.team.as_ref().filter(|team| team.lead == *id) {
                    for worker in &team.workers {
                        if let Some(report) = self
                            .statuses
                            .get(worker)
                            .filter(|s| s.revision > team.since)
                        {
                            statuses.insert(worker.clone(), report.clone());
                        }
                    }
                }
                Vec::new()
            }
            Command::Goal => {
                goal = Some(self.goal.clone());
                Vec::new()
            }
            Command::Inbox { after } => {
                missed_through = peer.missed_through.filter(|&last| last > after);
                let found: Vec<_> = self
                    .messages
                    .iter()
                    .filter(|m| m.id > after && visible(m))
                    .cloned()
                    .collect();
                read_upto = Some(found.last().map_or(after, |m| m.id).max(after));
                found
            }
            Command::Send { to, body, reply_to } => {
                ensure!(
                    to == "all" || self.peers.contains_key(&to),
                    "Unknown recipient"
                );
                ensure!(
                    !body.trim().is_empty() && body.len() <= 4096,
                    "Expected 1 to 4096 bytes of message text"
                );
                ensure!(
                    body.chars()
                        .all(|c| matches!(c, '\n' | '\r' | '\t') || !c.is_control()),
                    "Unsupported message control characters"
                );
                if let Some(parent) = reply_to {
                    ensure!(
                        self.messages.iter().any(|m| m.id == parent && visible(m)),
                        "Reply target is missing or outside this inbox"
                    );
                }
                self.last_id += 1;
                let message = Message {
                    id: self.last_id,
                    batch: None,
                    sent_at_ms: Some(jiff::Timestamp::now().as_millisecond()),
                    from: id.clone(),
                    to,
                    body,
                    reply_to,
                };
                if self.messages.len() == HISTORY {
                    evicted = self.messages.pop_front();
                }
                self.messages.push_back(message.clone());
                vec![message]
            }
            Command::Report { mut status } => {
                status.validate()?;
                self.status_revision += 1;
                status.revision = self.status_revision;
                let id = id.clone();
                self.statuses.insert(id, status);
                // Cap stored reports, including closed sessions.
                while self.statuses.len() > STATUSES {
                    let oldest = self
                        .statuses
                        .iter()
                        .min_by_key(|(_, s)| s.revision)
                        .map(|(k, _)| k.clone());
                    self.statuses.remove(&oldest.unwrap_or_default());
                }
                Vec::new()
            }
        };
        if let Some(upto) = read_upto {
            let key = id.clone();
            if let Some(peer) = self.peers.get_mut(&key) {
                peer.read = peer.read.max(upto.min(self.last_id));
            }
        }
        if let Some(lost) = evicted {
            // Read marks start at registration, so a reused ID cannot inherit earlier gaps.
            for (recipient, peer) in &mut self.peers {
                if lost.id > peer.read && (lost.to == "all" || lost.to == *recipient) {
                    peer.missed_through = Some(lost.id);
                }
            }
        }
        Ok(Snapshot {
            peers: self.peers(),
            messages,
            missed_through,
            statuses,
            goal,
            ..Default::default()
        })
    }

    fn read_marks(&self) -> BTreeMap<String, u64> {
        self.peers
            .iter()
            .map(|(id, peer)| (id.clone(), peer.read))
            .collect()
    }

    fn reviewer_snapshot(&self) -> Snapshot {
        Snapshot {
            peers: self.peers(),
            messages: self.messages.iter().cloned().collect(),
            missed_through: None,
            statuses: self.statuses.clone(),
            status_revision: self.status_revision,
            read: self.read_marks(),
            goal: None,
        }
    }
}

pub struct Relay {
    reviewer: Option<String>,
    port: u16,
    state: Arc<Mutex<State>>,
    worker: thread::JoinHandle<()>,
}

impl Relay {
    pub fn start() -> Result<Self> {
        // Resolve the system zone off the UI thread.
        local_zone();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let state = Arc::new(Mutex::new(State::default()));
        let weak = Arc::downgrade(&state);
        let worker = thread::Builder::new()
            .name("project-relay".into())
            .spawn(move || serve(listener, weak))?;
        Ok(Self {
            reviewer: None,
            port,
            state,
            worker,
        })
    }

    pub fn register(&self, id: &str) -> Result<Vec<(String, String)>> {
        ensure!(
            !id.is_empty()
                && id.trim() == id
                && id.len() <= 64
                && id != "all"
                && !id.chars().any(char::is_control),
            "Invalid terminal ID"
        );
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|_| anyhow!("Cannot generate a terminal relay token"))?;
        let mut token = String::with_capacity(64);
        for byte in secret {
            use std::fmt::Write;
            write!(&mut token, "{byte:02x}")?;
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?;
        ensure!(state.peers.len() < 64, "Too many terminals in this project");
        ensure!(!state.peers.contains_key(id), "Terminal already registered");
        let peer = Peer {
            token: token.clone(),
            joined_after: state.last_id,
            read: state.last_id,
            missed_through: None,
        };
        state.peers.insert(id.to_owned(), peer);
        Ok(vec![
            (PORT.into(), self.port.to_string()),
            (TOKEN.into(), token),
        ])
    }

    pub fn unregister(&self, id: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.peers.remove(id);
            if let Some(team) = &mut state.team {
                if team.lead == id {
                    state.team = None;
                } else {
                    team.workers.retain(|worker| worker != id);
                }
            }
        }
    }

    pub(crate) fn begin_team(&self, lead: &str, workers: &[String]) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?
            .begin_team(lead, workers);
        Ok(())
    }

    pub fn end_team(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.team = None;
        }
    }

    pub fn for_workspace() -> Result<Self> {
        let mut relay = Self::start()?;
        relay.reviewer = relay
            .register("reviewer")?
            .into_iter()
            .find(|(k, _)| k == TOKEN)
            .map(|(_, v)| v);
        Ok(relay)
    }

    pub fn send_review(&self, to: String, body: String) -> Result<()> {
        let token = self.reviewer.clone().context("Missing reviewer")?;
        self.state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?
            .handle(Request {
                token,
                command: Command::Send {
                    to,
                    body,
                    reply_to: None,
                },
            })?;
        Ok(())
    }

    /// Check all recipients before sending any reviewer messages.
    pub fn send_review_each(&self, to: &[String], body: &str) -> Result<()> {
        self.send_review_batch(to, body).map(|_| ())
    }

    /// Each agent gets its own message ID for the same request.
    pub fn send_review_batch(&self, to: &[String], body: &str) -> Result<BTreeMap<String, u64>> {
        ensure!(!to.is_empty(), "No open agents to message.");
        let token = self.reviewer.clone().context("Missing reviewer")?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?;
        for name in to {
            ensure!(
                state.peers.contains_key(name),
                "Session {name} is no longer connected."
            );
        }
        let batch = (to.len() > 1).then_some(state.last_id + 1);
        let mut sent = BTreeMap::new();
        for name in to {
            state.handle(Request {
                token: token.clone(),
                command: Command::Send {
                    to: name.clone(),
                    body: body.to_owned(),
                    reply_to: None,
                },
            })?;
            if let Some(message) = state.messages.back_mut() {
                message.batch = batch;
            }
            sent.insert(name.clone(), state.last_id);
        }
        Ok(sent)
    }

    /// Ask connected agents to save and return each request ID. Skip disconnected agents.
    pub fn ask_to_save(&self, agents: &[String]) -> Result<BTreeMap<String, u64>> {
        let token = self.reviewer.as_ref().context("Missing reviewer")?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?;
        let mut asked = BTreeMap::new();
        for to in agents {
            if !state.peers.contains_key(to) {
                continue;
            }
            state.handle(Request {
                token: token.clone(),
                command: Command::Send {
                    to: to.clone(),
                    body: crate::wrap_up::REQUEST.to_owned(),
                    reply_to: None,
                },
            })?;
            asked.insert(to.clone(), state.last_id);
        }
        Ok(asked)
    }

    /// Keep the latest team goal for `read_goal`.
    pub fn set_goal(&self, goal: &str) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?
            .goal = goal.to_owned();
        Ok(())
    }

    /// Check the whole group first. Send assignments to inboxes only, never as keystrokes.
    pub fn coordinate(&self, goal: &str, lead: &str, workers: &[String]) -> Result<u64> {
        let plan = crate::team::TeamPlan::new(goal, lead, workers)?;
        let token = self.reviewer.as_ref().context("Missing reviewer")?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow!("Relay unavailable"))?;
        for (to, body) in &plan.prompts {
            ensure!(
                state.peers.contains_key(to),
                "Session {to} is no longer connected."
            );
            ensure!(
                body.len() <= 4096,
                "Shorten the team goal to fit the inbox."
            );
        }
        state.goal = goal.to_owned();
        for (to, body) in plan.prompts {
            state.handle(Request {
                token: token.clone(),
                command: Command::Send {
                    to,
                    body,
                    reply_to: None,
                },
            })?;
        }
        state.begin_team(lead, workers);
        // Keep prior sessions and role setup prompts out of team chat.
        Ok(state.last_id)
    }

    pub fn snapshot_if_changed(&self, previous: &Snapshot) -> Option<Snapshot> {
        let state = self.state.try_lock().ok()?;
        if state.last_id == previous.messages.last().map_or(0, |m| m.id)
            && state.status_revision == previous.status_revision
            && state.peers.keys().eq(previous.peers.iter())
            && state.read_marks() == previous.read
        {
            return None;
        }
        Some(state.reviewer_snapshot())
    }

    /// Reviewer only. Never include terminal tokens.
    pub fn try_snapshot(&self) -> Option<Snapshot> {
        let state = self.state.try_lock().ok()?;
        Some(state.reviewer_snapshot())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // Keep idle clients off the UI thread. The worker holds a weak reference
        // between requests and exits on its next wake.
        self.worker.thread().unpark();
    }
}

fn serve(listener: TcpListener, state: Weak<Mutex<State>>) {
    while state.strong_count() != 0 {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let response: Response = (|| -> Result<Snapshot> {
                    stream.set_nonblocking(false)?;
                    let request = read_frame(&mut stream, MAX_REQUEST)?;
                    let owner = state.upgrade().context("Relay closed")?;
                    let mut state = owner.lock().map_err(|_| anyhow!("Relay unavailable"))?;
                    state.handle(request)
                })()
                .map_err(|error| error.to_string());
                let _ = write_frame(&mut stream, &response, MAX_RESPONSE);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::park_timeout(Duration::from_millis(40))
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

/// Read one newline-terminated JSON value per connection. Cap bytes and total time.
/// More bytes don't extend the deadline.
fn read_frame<T: DeserializeOwned>(stream: &mut TcpStream, limit: usize) -> Result<T> {
    let deadline = Instant::now() + TIMEOUT;
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .context("Relay timed out")?;
        stream.set_read_timeout(Some(remaining))?;
        let count = stream.read(&mut buf)?;
        ensure!(count > 0, "Incomplete relay frame");
        let end = buf[..count].iter().position(|b| *b == b'\n');
        let size = end.unwrap_or(count);
        ensure!(bytes.len() + size <= limit, "Relay frame too large");
        bytes.extend_from_slice(&buf[..size]);
        if end.is_some() {
            return serde_json::from_slice(&bytes).context("Invalid relay frame");
        }
    }
}

fn write_frame(stream: &mut TcpStream, value: &impl Serialize, limit: usize) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= limit, "Relay frame too large");
    bytes.push(b'\n');
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(&bytes)?;
    Ok(())
}

/// Send one request from a terminal or its child process.
pub fn request(cmd: Command) -> Result<Snapshot> {
    let port = std::env::var(PORT)
        .context("Run this command inside a STORE Code terminal")?
        .parse()?;
    let token = std::env::var(TOKEN).context("Missing terminal relay token")?;
    exchange(port, token, cmd)
}

fn exchange(port: u16, token: String, command: Command) -> Result<Snapshot> {
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT)?;
    write_frame(&mut stream, &Request { token, command }, MAX_REQUEST)?;
    let response: Response = read_frame(&mut stream, MAX_RESPONSE)?;
    response.map_err(anyhow::Error::msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(relay: &Relay, name: &str) -> Result<impl Fn(Command) -> Result<Snapshot>> {
        let env: BTreeMap<_, _> = relay.register(name)?.into_iter().collect();
        let port = env[PORT].parse()?;
        let token = env[TOKEN].clone();
        Ok(move |command| exchange(port, token.clone(), command))
    }

    #[test]
    fn agents_read_the_whole_goal_over_loopback() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let lead = client(&relay, "claude-1")?;
        assert_eq!(lead(Command::Goal)?.goal.as_deref(), Some(""));
        let goal = "Update the report. ".repeat(4000);
        relay.set_goal(&goal)?;
        let reply = lead(Command::Goal)?;
        assert_eq!(reply.goal.as_deref(), Some(goal.as_str()));
        assert!(reply.messages.is_empty());
        // Other requests don't carry the goal.
        assert_eq!(lead(Command::List)?.goal, None);
        Ok(())
    }

    fn send(to: &str, body: &str, reply_to: Option<u64>) -> Command {
        Command::Send {
            to: to.into(),
            body: body.into(),
            reply_to,
        }
    }

    #[test]
    fn only_the_current_lead_can_read_its_workers_current_reports() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let lead = client(&relay, "lead")?;
        let worker = client(&relay, "worker")?;
        let other = client(&relay, "other")?;
        let update = || Command::Report {
            status: report(AgentState::Working, "Checking totals"),
        };
        worker(update())?;
        let after = relay.coordinate("Review", "lead", &["worker".into()])?;
        assert_eq!(after, 2);
        assert!(lead(Command::List)?.statuses.is_empty());
        worker(update())?;
        other(update())?;
        let reports = lead(Command::List)?;
        assert_eq!(reports.statuses.len(), 1);
        assert_eq!(reports.statuses["worker"].activity, "Checking totals");
        assert!(reports.read.is_empty() && reports.messages.is_empty());
        assert!(worker(Command::List)?.statuses.is_empty());
        assert!(other(Command::List)?.statuses.is_empty());
        relay.end_team();
        assert!(lead(Command::List)?.statuses.is_empty());
        relay.coordinate("Review", "lead", &["worker".into()])?;
        worker(update())?;
        relay.unregister("lead");
        let replacement = client(&relay, "lead")?;
        assert!(replacement(Command::List)?.statuses.is_empty());
        Ok(())
    }

    #[test]
    fn existing_team_gets_one_role_each_or_no_assignments() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let lead = client(&relay, "codex-1")?;
        let worker = client(&relay, "claude-2")?;
        let shell = client(&relay, "shell-3")?;
        assert!(relay
            .coordinate("Review", "codex-1", &["claude-2".into(), "missing".into()])
            .is_err());
        assert!(relay.try_snapshot().unwrap().messages.is_empty());
        relay.coordinate("Review", "codex-1", &["claude-2".into()])?;
        let inbox = Command::Inbox { after: 0 };
        let assignments = lead(inbox.clone())?;
        let tasks = worker(inbox.clone())?;
        assert_eq!(assignments.messages.len(), 1);
        assert_eq!(tasks.messages.len(), 1);
        assert!(assignments.messages[0].body.contains("lead codex-1"));
        assert!(assignments.messages[0].body.contains("Work in parallel"));
        assert!(tasks.messages[0].body.contains("worker claude-2"));
        assert!(tasks.messages[0]
            .body
            .contains("read-only task immediately"));
        assert!(shell(inbox)?.messages.is_empty());
        Ok(())
    }

    #[test]
    fn authenticated_roundtrip_routes_direct_broadcast_and_reply() -> Result<()> {
        let relay = Relay::start()?;
        let a = client(&relay, "a")?;
        let b = client(&relay, "b")?;
        let c = client(&relay, "c")?;
        assert_eq!(a(Command::List)?.peers, ["a", "b", "c"]);
        let direct = a(send("b", "review line 3\nrésumé", None))?.messages;
        assert!(direct[0].sent_at_ms.is_some());
        assert_eq!(direct[0].from, "a");
        assert_eq!(direct[0].id, 1);
        assert_eq!(b(Command::Inbox { after: 0 })?.messages, direct);
        assert!(c(Command::Inbox { after: 0 })?.messages.is_empty());
        assert!(c(send("a", "private", Some(1))).is_err());
        let reply = b(send("a", "done", Some(1)))?.messages;
        assert!(reply[0].sent_at_ms.is_some());
        assert_eq!(reply[0].reply_to, Some(1));
        assert_eq!(a(Command::Inbox { after: 0 })?.messages, reply);
        let broadcast = c(send("all", "status", None))?.messages;
        assert_eq!(b(Command::Inbox { after: 1 })?.messages, broadcast);
        assert_eq!(a(Command::Inbox { after: 2 })?.messages, broadcast);
        assert!(a(Command::List)?.messages.is_empty());
        assert_eq!(relay.try_snapshot().unwrap().messages.len(), 3);
        Ok(())
    }

    #[test]
    fn tokens_are_scoped_revocable_and_never_reuse_private_history() -> Result<()> {
        let relay = Relay::start()?;
        let other = Relay::start()?;
        let a = client(&relay, "a")?;
        let old = client(&relay, "b")?;
        assert!(relay.register("all").is_err());
        assert!(relay.register("a").is_err());
        let foreign = other.register("a")?.into_iter().collect::<BTreeMap<_, _>>();
        assert!(exchange(relay.port, foreign[TOKEN].clone(), Command::List).is_err());
        a(send("b", "private", None))?;
        relay.unregister("b");
        assert!(a(send("b", "after", None)).is_err());
        let new = client(&relay, "b")?;
        assert!(old(Command::List).is_err());
        assert!(new(Command::Inbox { after: 0 })?.messages.is_empty());
        assert!(a(send("all", "\x1b[31m", None)).is_err());
        assert!(a(send("all", &"x".repeat(4097), None)).is_err());
        assert!(a(send("all", &"x".repeat(MAX_REQUEST), None)).is_err());
        Ok(())
    }

    #[test]
    fn eviction_reports_only_unread_messages_for_this_registration() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let worker = client(&relay, "worker")?;
        let observer = client(&relay, "observer")?;
        let reader = client(&relay, "reader")?;
        relay.register("other")?;
        let submit = |to: &str| {
            relay.state.lock().unwrap().handle(Request {
                token: relay.reviewer.clone().unwrap(),
                command: send(to, "message", None),
            })
        };
        let flood = || -> Result<()> {
            for _ in 0..=HISTORY {
                submit("other")?;
            }
            Ok(())
        };
        let lost = submit("worker")?.messages[0].id;
        flood()?;
        let inbox = worker(Command::Inbox { after: 0 })?;
        assert_eq!(inbox.missed_through, Some(lost));
        assert!(inbox.messages.is_empty());
        assert_eq!(worker(Command::Inbox { after: lost })?.missed_through, None);
        assert_eq!(observer(Command::Inbox { after: 0 })?.missed_through, None);
        let broadcast = submit("all")?.messages[0].id;
        assert_eq!(reader(Command::Inbox { after: 0 })?.messages.len(), 1);
        let late = client(&relay, "late")?;
        flood()?;
        submit("worker")?;
        let inbox = worker(Command::Inbox { after: lost })?;
        assert_eq!(inbox.missed_through, Some(broadcast));
        assert_eq!(inbox.messages.len(), 1);
        assert_eq!(reader(Command::Inbox { after: 0 })?.missed_through, None);
        assert_eq!(late(Command::Inbox { after: 0 })?.missed_through, None);
        Ok(())
    }

    #[test]
    fn history_is_bounded_and_ui_does_not_wait() -> Result<()> {
        let relay = Relay::start()?;
        let env = relay.register("a")?.into_iter().collect::<BTreeMap<_, _>>();
        {
            let mut state = relay.state.lock().unwrap();
            assert!(relay.try_snapshot().is_none());
            for _ in 0..=HISTORY {
                state.handle(Request {
                    token: env[TOKEN].clone(),
                    command: send("all", "ok", None),
                })?;
            }
        }
        let snapshot = relay.try_snapshot().unwrap();
        assert_eq!(snapshot.messages.len(), HISTORY);
        assert_eq!(snapshot.messages[0].id, 2);
        Ok(())
    }

    fn report(state: AgentState, activity: &str) -> Status {
        Status {
            state,
            activity: activity.into(),
            question: None,
            suggested_reply: None,
            summary: None,
            plan: Vec::new(),
            files: Vec::new(),
            checks: Vec::new(),
            revision: 0,
        }
    }

    #[test]
    fn message_times_use_the_selected_zone_and_allow_older_messages() -> Result<()> {
        let mut msg: Message =
            serde_json::from_str(r#"{"id":1,"from":"a","to":"b","body":"ok","reply_to":null}"#)?;
        assert_eq!(msg.time_label(), None);
        msg.sent_at_ms = Some(0);
        assert_eq!(
            msg.time_in(&jiff::tz::TimeZone::UTC).as_deref(),
            Some("Jan 1 · 12:00:00 AM")
        );
        let pacific = jiff::tz::TimeZone::fixed(jiff::tz::offset(-8));
        assert_eq!(
            msg.time_in(&pacific).as_deref(),
            Some("Dec 31 · 4:00:00 PM")
        );
        assert_eq!(
            serde_json::from_str::<Message>(&serde_json::to_string(&msg)?)?,
            msg
        );
        Ok(())
    }

    #[test]
    fn suggested_replies_are_optional_and_one_line() {
        let mut status = report(AgentState::NeedsInput, "Choose a layout");
        status.question = Some("Which layout?".into());
        assert!(status.validate().is_ok());
        status.suggested_reply = Some("Compare both layouts first.".into());
        assert!(status.validate().is_ok());
        for invalid in [" ".into(), "one\ntwo".into(), "a".repeat(321)] {
            status.suggested_reply = Some(invalid);
            assert!(status.validate().is_err());
        }
    }

    #[test]
    fn reports_are_private_outside_teams() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let a = client(&relay, "a")?;
        let b = client(&relay, "b")?;
        let before = relay.try_snapshot().unwrap();
        let mut status = report(AgentState::Working, "Writing the parser");
        status.plan.push(PlanItem {
            text: "Parse headers".into(),
            state: StepState::Active,
        });
        status.checks.push(CheckReport {
            name: "cargo test".into(),
            outcome: CheckOutcome::Pass,
            detail: None,
        });
        status.revision = 99;
        let reply = a(Command::Report {
            status: status.clone(),
        })?;
        assert!(reply.statuses.is_empty() && reply.messages.is_empty());
        let after = relay
            .snapshot_if_changed(&before)
            .expect("report is a change");
        assert_eq!(after.statuses["a"].plan, status.plan);
        assert_eq!(after.statuses["a"].revision, 1);
        assert!(relay.snapshot_if_changed(&after).is_none());
        b(Command::Report {
            status: report(AgentState::Done, "Finished"),
        })?;
        a(Command::Report {
            status: report(AgentState::Blocked, "Waiting on b"),
        })?;
        let latest = relay.try_snapshot().unwrap();
        assert_eq!(latest.statuses["a"].state, AgentState::Blocked);
        assert!(latest.statuses["a"].plan.is_empty());
        assert_eq!(latest.statuses["b"].revision, 2);
        assert_eq!(latest.status_revision, 3);
        // Independent sessions cannot read each other's reports.
        assert!(b(Command::List)?.statuses.is_empty());
        for bad in [
            report(AgentState::NeedsInput, "Need a decision"),
            report(AgentState::Working, "  "),
            report(AgentState::Working, "two\nlines"),
            report(AgentState::Working, "\x1b[31mred"),
        ] {
            assert!(a(Command::Report { status: bad }).is_err());
        }
        assert_eq!(relay.try_snapshot().unwrap().status_revision, 3);
        Ok(())
    }

    #[test]
    fn read_marks_follow_inbox_reads_and_reviewer_sends_each() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let a = client(&relay, "a")?;
        let b = client(&relay, "b")?;
        let _shell = client(&relay, "shell-3")?;
        assert!(relay
            .send_review_each(&["a".into(), "gone".into()], "hi")
            .is_err());
        assert!(relay.try_snapshot().unwrap().messages.is_empty());
        let ids = relay.send_review_batch(&["a".into(), "b".into()], "Plan the parser")?;
        assert_eq!((ids["a"], ids["b"]), (1, 2));
        let before = relay.try_snapshot().unwrap();
        assert_eq!(before.messages.len(), 2);
        assert!(before.messages.iter().all(|m| m.batch == Some(1)));
        assert_eq!((before.read["a"], before.read["b"]), (0, 0));
        assert!(before.messages.iter().all(|m| m.to != "shell-3"));
        let inbox = a(Command::Inbox { after: 0 })?;
        assert_eq!(inbox.messages.len(), 1);
        let after = relay
            .snapshot_if_changed(&before)
            .expect("a read is a change");
        assert_eq!(after.read["a"], inbox.messages[0].id);
        assert_eq!(after.read["b"], 0);
        // A future ID can't mark later messages read.
        b(Command::Inbox { after: 999 })?;
        assert_eq!(relay.try_snapshot().unwrap().read["b"], 2);
        assert!(a(Command::List)?.read.is_empty());
        Ok(())
    }

    #[test]
    fn agents_are_asked_to_save_and_confirm_by_reply() -> Result<()> {
        let relay = Relay::for_workspace()?;
        let a = client(&relay, "a")?;
        let _b = client(&relay, "b")?;
        let names = ["a", "b", "gone"].map(String::from);
        let asked = relay.ask_to_save(&names)?;
        assert_eq!(asked.keys().collect::<Vec<_>>(), ["a", "b"]);
        let inbox = a(Command::Inbox { after: 0 })?.messages;
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].id, asked["a"]);
        assert!(inbox[0].body.contains("SAVED"));
        let mut wrap = crate::wrap_up::WrapUp::new(asked);
        a(send("reviewer", "SAVED. Nothing left.", Some(inbox[0].id)))?;
        wrap.observe(&relay.try_snapshot().context("Busy")?.messages);
        assert_eq!(wrap.waiting(&["a", "b"]), ["b"]);
        Ok(())
    }

    #[test]
    fn listener_shuts_down_when_relay_drops() -> Result<()> {
        let relay = Relay::start()?;
        let address = (Ipv4Addr::LOCALHOST, relay.port);
        drop(relay);
        let deadline = Instant::now() + TIMEOUT;
        while TcpListener::bind(address).is_err() {
            ensure!(Instant::now() < deadline, "Listener did not shut down");
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
