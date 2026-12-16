//! Orchestrate's running summary: what the agents are doing now, how far along
//! their plans are and roughly how long is left. Progress comes from reported
//! plan steps. The time left comes from how fast the app saw those steps
//! finish, so nothing is estimated until an agent has finished one.
use crate::orchestrate::{one_line, Row};
use crate::relay::{AgentState, Status, StepState};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A plan written after the work finishes its steps all at once. Anything
/// faster than this says nothing about the steps that are left.
const MIN_SAMPLE: Duration = Duration::from_secs(20);
/// Agents named in the summary before the rest are counted.
const NAMED: usize = 4;

/// How fast one agent finishes plan steps. Time spent waiting for the
/// reviewer does not count.
#[derive(Debug, Clone)]
pub struct Pace {
    /// Steps already done when the plan was first seen.
    base: usize,
    done: usize,
    total: usize,
    worked: Duration,
    /// `worked` when the newest step finished.
    at_step: Duration,
    seen: Instant,
    working: bool,
}

impl Pace {
    fn new(done: usize, total: usize, working: bool, now: Instant) -> Self {
        Self {
            base: done,
            done,
            total,
            worked: Duration::ZERO,
            at_step: Duration::ZERO,
            seen: now,
            working,
        }
    }

    fn worked(&self, now: Instant) -> Duration {
        if self.working {
            self.worked + now.saturating_duration_since(self.seen)
        } else {
            self.worked
        }
    }

    /// Time left, or `None` before there is a pace to go by.
    fn left(&self, now: Instant) -> Option<Duration> {
        let steps = u32::try_from(self.done - self.base).ok()?;
        if steps == 0 || self.at_step < MIN_SAMPLE {
            return None;
        }
        let each = self.at_step / steps;
        let into_step = self.worked(now).saturating_sub(self.at_step).min(each);
        let remaining = u32::try_from(self.total.saturating_sub(self.done)).ok()?;
        Some((each * remaining).saturating_sub(into_step))
    }
}

/// Record the latest reports. Safe to call with reports already recorded.
pub fn observe<'a>(
    paces: &mut HashMap<String, Pace>,
    reports: impl Iterator<Item = (&'a str, &'a Status, bool)>,
    now: Instant,
) {
    for (name, status, running) in reports {
        let total = status.plan.len();
        let done = steps_done(status);
        if total == 0 {
            paces.remove(name);
            continue;
        }
        let working = running && status.state == AgentState::Working;
        let pace = paces
            .entry(name.to_owned())
            .or_insert_with(|| Pace::new(done, total, working, now));
        // Fewer finished steps means a new plan, with a new pace.
        if done < pace.done {
            *pace = Pace::new(done, total, working, now);
            continue;
        }
        pace.worked = pace.worked(now);
        pace.seen = now;
        pace.working = working;
        pace.total = total;
        if done > pace.done {
            pace.done = done;
            pace.at_step = pace.worked;
        }
    }
}

fn steps_done(status: &Status) -> usize {
    status
        .plan
        .iter()
        .filter(|p| p.state == StepState::Done)
        .count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Working,
    Finished,
    Stopped,
}

/// One frame of the summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outlook {
    pub phase: Phase,
    /// "2 agents working, 1 done"
    pub headline: String,
    /// "About 12 min left", or why there is no estimate.
    pub eta: String,
    /// Finished and total plan steps across agents with a plan.
    pub steps: Option<(usize, usize)>,
    /// Who is doing what right now.
    pub now: Vec<(String, String)>,
    /// Agents beyond the ones in `now`.
    pub more: usize,
}

/// `None` without agents.
pub fn outlook(rows: &[Row], paces: &HashMap<String, Pace>, now: Instant) -> Option<Outlook> {
    if rows.is_empty() {
        return None;
    }
    let state = |r: &Row| r.status.as_ref().map(|s| s.state);
    let (mut asking, mut working, mut finished) = (Vec::new(), Vec::new(), Vec::new());
    for row in rows {
        match state(row) {
            Some(AgentState::Done) => finished.push(row),
            Some(AgentState::NeedsInput | AgentState::Blocked) if row.running => asking.push(row),
            _ if row.running => working.push(row),
            _ => {}
        }
    }
    let (phase, mut headline) = if !asking.is_empty() {
        let names: Vec<_> = asking.iter().map(|r| r.name.as_str()).collect();
        (
            Phase::Waiting,
            format!(
                "{} {} an answer",
                names.join(" and "),
                if names.len() == 1 { "needs" } else { "need" }
            ),
        )
    } else if !working.is_empty() {
        (Phase::Working, format!("{} working", agents(working.len())))
    } else if !finished.is_empty() {
        let who = agents(finished.len());
        (Phase::Finished, format!("{who} done, ready for review"))
    } else {
        (Phase::Stopped, "No agents running".to_owned())
    };
    if phase == Phase::Waiting && !working.is_empty() {
        headline.push_str(&format!(", {} working", working.len()));
    }
    if matches!(phase, Phase::Waiting | Phase::Working) && !finished.is_empty() {
        headline.push_str(&format!(", {} done", finished.len()));
    }

    let eta = match phase {
        Phase::Finished => "Finished".to_owned(),
        Phase::Stopped => "Not running".to_owned(),
        Phase::Waiting if working.is_empty() => "Paused until you answer".to_owned(),
        _ => time_left(&working, !asking.is_empty(), paces, now),
    };

    // Exited agents that never finished no longer count toward the plan.
    let (mut done, mut total) = (0, 0);
    for (d, t) in rows
        .iter()
        .filter(|r| r.running || state(r) == Some(AgentState::Done))
        .filter_map(Row::progress)
    {
        done += d;
        total += t;
    }
    let active: Vec<_> = asking.iter().chain(&working).collect();
    Some(Outlook {
        phase,
        headline,
        eta,
        steps: (total > 0).then_some((done, total)),
        more: active.len().saturating_sub(NAMED),
        now: active
            .into_iter()
            .take(NAMED)
            .map(|r| (r.name.clone(), doing(r)))
            .collect(),
    })
}

fn agents(count: usize) -> String {
    match count {
        1 => "1 agent".into(),
        n => format!("{n} agents"),
    }
}

/// Its question, else the plan step it is on, else what it last said.
fn doing(row: &Row) -> String {
    let Some(status) = &row.status else {
        return row.headline();
    };
    if status.state != AgentState::Working {
        return row.headline();
    }
    let step = status.plan.iter().find(|p| p.state == StepState::Active);
    one_line(step.map_or(status.activity.as_str(), |p| &p.text), 160)
}

/// Agents work side by side, so the slowest one sets the time left.
fn time_left(
    working: &[&Row],
    someone_waits: bool,
    paces: &HashMap<String, Pace>,
    now: Instant,
) -> String {
    let planned = working.iter().filter(|r| r.progress().is_some()).count();
    let known: Vec<_> = working
        .iter()
        .filter_map(|r| paces.get(&r.name)?.left(now))
        .collect();
    let Some(longest) = known.iter().max() else {
        return if planned == 0 {
            "No estimate without a plan".into()
        } else {
            "Estimate after the next finished step".into()
        };
    };
    if known.len() < working.len() || someone_waits {
        format!("At least {} left", minutes(*longest))
    } else if longest.is_zero() {
        "Should finish soon".into()
    } else {
        format!("About {} left", minutes(*longest))
    }
}

/// Coarse on purpose: the estimate is not accurate to the minute.
fn minutes(left: Duration) -> String {
    let m = left.as_secs().div_ceil(60).max(1);
    let m = if m > 20 { m.div_ceil(5) * 5 } else { m };
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrate::{rows, Agent};
    use crate::relay::PlanItem;
    use std::collections::BTreeMap;

    fn report(state: AgentState, done: usize, total: usize) -> Status {
        Status {
            state,
            activity: "Working on it".into(),
            question: matches!(state, AgentState::NeedsInput).then(|| "Which port?".into()),
            plan: (0..total)
                .map(|i| PlanItem {
                    text: format!("Step {}", i + 1),
                    state: match i {
                        i if i < done => StepState::Done,
                        i if i == done => StepState::Active,
                        _ => StepState::Pending,
                    },
                })
                .collect(),
            files: Vec::new(),
            checks: Vec::new(),
            revision: 1,
        }
    }

    struct Team {
        start: Instant,
        paces: HashMap<String, Pace>,
        reports: BTreeMap<String, Status>,
        names: Vec<&'static str>,
    }

    impl Team {
        fn new(names: &[&'static str]) -> Self {
            Self {
                start: Instant::now(),
                paces: HashMap::new(),
                reports: BTreeMap::new(),
                names: names.to_vec(),
            }
        }

        fn at(&self, secs: u64) -> Instant {
            self.start + Duration::from_secs(secs)
        }

        fn report(&mut self, secs: u64, name: &str, status: Status) {
            let now = self.at(secs);
            self.reports.insert(name.into(), status);
            let all = self.reports.iter().map(|(n, s)| (n.as_str(), s, true));
            observe(&mut self.paces, all, now);
        }

        fn look(&self, secs: u64, running: bool) -> Outlook {
            let agents: Vec<_> = self
                .names
                .iter()
                .map(|name| Agent {
                    name,
                    provider: "codex",
                    running,
                })
                .collect();
            let rows = rows(&agents, None, &[], &HashMap::new(), &self.reports);
            outlook(&rows, &self.paces, self.at(secs)).unwrap()
        }
    }

    #[test]
    fn estimates_follow_the_pace_of_finished_steps() {
        let mut team = Team::new(&["a"]);
        team.report(0, "a", report(AgentState::Working, 0, 5));
        let look = team.look(60, true);
        assert_eq!(look.eta, "Estimate after the next finished step");
        assert_eq!(look.headline, "1 agent working");
        assert_eq!(look.now, [("a".to_string(), "Step 1".to_string())]);

        // Two steps in four minutes leaves three steps, so six minutes.
        team.report(120, "a", report(AgentState::Working, 1, 5));
        team.report(240, "a", report(AgentState::Working, 2, 5));
        assert_eq!(team.look(240, true).eta, "About 6 min left");
        assert_eq!(team.look(240, true).steps, Some((2, 5)));
        assert_eq!(team.look(300, true).eta, "About 5 min left");
        // A slow step stops the countdown instead of eating later steps.
        assert_eq!(team.look(3000, true).eta, "About 4 min left");
        // Repeating a report changes nothing.
        team.report(300, "a", report(AgentState::Working, 2, 5));
        assert_eq!(team.look(300, true).eta, "About 5 min left");
        team.report(360, "a", report(AgentState::Working, 4, 5));
        assert_eq!(team.look(900, true).eta, "Should finish soon");
    }

    #[test]
    fn waiting_for_an_answer_pauses_the_estimate() {
        let mut team = Team::new(&["a"]);
        team.report(0, "a", report(AgentState::Working, 0, 3));
        team.report(120, "a", report(AgentState::Working, 1, 3));
        team.report(120, "a", report(AgentState::NeedsInput, 1, 3));
        let look = team.look(5000, true);
        assert_eq!(look.phase, Phase::Waiting);
        assert_eq!(look.headline, "a needs an answer");
        assert_eq!(look.eta, "Paused until you answer");
        assert_eq!(look.now[0].1, "Which port?");
        team.report(5000, "a", report(AgentState::Working, 1, 3));
        assert_eq!(team.look(5000, true).eta, "About 4 min left");
    }

    #[test]
    fn the_slowest_agent_sets_the_time_and_gaps_are_admitted() {
        let mut team = Team::new(&["a", "b", "c"]);
        for name in ["a", "b"] {
            team.report(0, name, report(AgentState::Working, 0, 2));
        }
        team.report(60, "a", report(AgentState::Working, 1, 2));
        team.report(600, "b", report(AgentState::Working, 1, 2));
        let look = team.look(600, true);
        assert_eq!(look.headline, "3 agents working");
        assert_eq!(look.eta, "At least 10 min left", "c has no plan");
        team.report(600, "c", report(AgentState::Done, 2, 2));
        let look = team.look(600, true);
        assert_eq!(look.headline, "2 agents working, 1 done");
        assert_eq!(look.eta, "About 10 min left");
        assert_eq!(look.steps, Some((4, 6)));
        team.report(600, "a", report(AgentState::NeedsInput, 1, 2));
        let look = team.look(600, true);
        assert_eq!(look.headline, "a needs an answer, 1 working, 1 done");
        assert_eq!(look.eta, "At least 10 min left");
    }

    #[test]
    fn no_estimate_without_evidence() {
        let mut team = Team::new(&["a"]);
        assert_eq!(team.look(0, true).eta, "No estimate without a plan");
        team.report(0, "a", report(AgentState::Working, 0, 4));
        // A burst of finished steps is bookkeeping, not a pace.
        team.report(2, "a", report(AgentState::Working, 3, 4));
        assert_eq!(
            team.look(2, true).eta,
            "Estimate after the next finished step"
        );
        // A new plan starts over.
        team.report(100, "a", report(AgentState::Working, 0, 4));
        assert_eq!(team.paces["a"].left(team.at(400)), None);
        assert_eq!(team.look(400, false).headline, "No agents running");
        assert_eq!(team.look(400, false).steps, None);
        team.report(500, "a", report(AgentState::Done, 4, 4));
        let look = team.look(500, false);
        assert_eq!(
            (look.headline.as_str(), look.eta.as_str()),
            ("1 agent done, ready for review", "Finished")
        );
        assert!(look.now.is_empty());
        assert_eq!(outlook(&[], &team.paces, team.start), None);
    }

    #[test]
    fn long_estimates_are_rounded() {
        let text = |m: u64| minutes(Duration::from_secs(m * 60));
        assert_eq!(
            [text(0), text(20), text(22), text(60), text(83)],
            ["1 min", "20 min", "25 min", "1 h", "1 h 25 min"]
        );
    }
}
