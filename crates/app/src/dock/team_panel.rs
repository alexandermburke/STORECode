//! One team per project. Other terminals run independently.
use super::*;
use gpui_kit::component::input::{Enter, IndentInline, Textarea, TextareaState};
use std::time::{Duration, Instant};
use store_code_agents::orchestrate::{self as plan, TeamRequest};
use store_code_agents::wrap_up::{WrapUp, RESUME};

/// Wait this long before allowing a forced close.
const SAVE_WAIT: Duration = Duration::from_secs(5);

/// End team is waiting on saves.
pub(super) struct Ending {
    #[cfg(any(windows, target_os = "macos"))]
    id: u64,
    wrap: WrapUp,
    since: Instant,
    /// Save request in progress.
    asking: bool,
    /// Don't let a stuck agent hold the team open.
    overdue: bool,
}

#[derive(Default)]
pub(super) struct Team {
    pub visible: bool,
    pub running: Option<TeamRun>,
    /// Goal before launch, message after.
    pub goal: Option<Entity<TextareaState>>,
    /// Follow the shared goal until someone edits the draft.
    seeded: String,
    lead_claude: bool,
    codex: usize,
    claude: usize,
    pub(super) ending: Option<Ending>,
    pub(super) recipient: Option<String>,
    /// Reset to everyone after sending a suggested prompt.
    borrowed: bool,
    pub(super) sending: bool,
    notice: Option<String>,
    /// Current placeholder.
    pub(super) ghost: Option<String>,
    existing_lead: Option<String>,
}

pub(super) struct TeamRun {
    pub request: Option<TeamRequest>,
    pub after: u64,
    #[cfg(any(windows, target_os = "macos"))]
    pub id: u64,
    pub owned: bool,
    pub goal: String,
    pub members: Vec<String>,
}

/// Height of one roster line. Labels center in it so they share a baseline.
const ROW_HEIGHT: f32 = 28.;

/// A roster cell that keeps its text centered on the first line.
fn row_cell() -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .min_h(px(ROW_HEIGHT))
}

const HINT: &str = "Describe the goal, constraints and what to verify. Shift+Enter adds a line";
/// Reuse the goal box for team messages.
pub(super) const MESSAGE: &str = "Message the team. Click a name to message one agent";

impl Team {
    fn show_usage_warning(&self, acknowledged: bool) -> bool {
        !acknowledged && self.running.is_none()
    }

    /// Redraw when save confirmations change.
    pub(super) fn follow_ending(&mut self, messages: &[Message]) -> bool {
        let Some(ending) = &mut self.ending else {
            return false;
        };
        ending.wrap.observe(messages);
        let overdue = ending.overdue || ending.since.elapsed() >= SAVE_WAIT;
        std::mem::replace(&mut ending.overdue, overdue) != overdue
    }

    fn programs(&self) -> Vec<Program> {
        let mut group = vec![if self.lead_claude {
            Program::Claude
        } else {
            Program::Codex
        }];
        group.extend(std::iter::repeat_n(Program::Codex, self.codex));
        group.extend(std::iter::repeat_n(Program::Claude, self.claude));
        group
    }
    fn adjust(&mut self, claude: bool, add: bool) {
        let total = self.codex + self.claude;
        let n = if claude {
            &mut self.claude
        } else {
            &mut self.codex
        };
        if add && total < 4 {
            *n += 1;
        } else if !add {
            *n = n.saturating_sub(1);
        }
    }
    pub(super) fn editor(
        window: &mut Window,
        cx: &mut Context<Workspace>,
        initial: String,
        hint: &'static str,
    ) -> Entity<TextareaState> {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 7)
                .placeholder(hint)
                .default_value(initial)
        })
    }
}

impl Workspace {
    fn open_agents(&self) -> Vec<String> {
        self.current()
            .dock
            .tabs
            .iter()
            .filter(|t| !t.exited && t.program != Program::Shell)
            .map(|t| t.name.clone())
            .collect()
    }

    pub(super) fn toggle_team(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal().to_owned();
        let d = &mut self.projects[self.active].dock;
        let show = !d.team.visible || !d.open;
        d.team.visible = show;
        d.open = show || !d.tabs.is_empty();
        d.feed = false;
        d.confirm = false;
        if show {
            if d.team.goal.is_none() {
                d.team.claude = 1;
            }
            let untouched = match &d.team.goal {
                Some(input) => *input.read(cx).value() == *d.team.seeded,
                None => true,
            };
            if d.team.running.is_none() && untouched {
                d.team.goal = Some(Team::editor(window, cx, goal.clone(), HINT));
                d.team.ghost = None;
                d.team.seeded = goal;
            }
            window.focus(&self.focus, cx);
        } else {
            d.focus(window, cx);
        }
        cx.notify();
    }

    fn start_team(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.current();
        let d = &p.dock;
        if !self.settings.team_usage_acknowledged
            || d.starting
            || d.team_images.loading.is_some()
            || d.team.running.is_some()
            || p.loading()
            || p.error.is_some()
        {
            return;
        }
        let Some(input) = &d.team.goal else {
            return;
        };
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        // Keep the team goal in sync with Review notes.
        if p.changes.evidence.goal != text {
            let index = self.active;
            let root = p.path.clone();
            let base = p.changes.base.clone();
            let goal = text.clone();
            let job = cx.background_spawn(async move {
                store_code_git::evidence::save_goal(&root, &base, &goal)
            });
            cx.spawn(async move |this, cx| {
                let result = job.await;
                let _ = this.update(cx, |this, cx| {
                    let p = &mut this.projects[index];
                    if let Err(error) = result {
                        p.dock.error = Some(format!(
                            "Could not save the goal to review notes. {error:#}"
                        ));
                        cx.notify();
                    }
                    // Reload the saved goal even if the write fails.
                    p.pending.store(true, std::sync::atomic::Ordering::Release);
                });
            })
            .detach();
            self.projects[index].changes.evidence.goal = text.clone();
        }
        let d = &self.current().dock;
        if let Some(lead) = &d.team.existing_lead {
            let assignment = d.team_images.text(&text);
            let index = self.active;
            let mut members = self.open_agents();
            let Some(position) = members.iter().position(|id| id == lead) else {
                return;
            };
            members.swap(0, position);
            let relay = d.relay.clone();
            let d = &mut self.projects[index].dock;
            d.starting = true;
            d.error = None;
            window.focus(&self.focus, cx);
            let job = cx.background_spawn(async move {
                let Some(Ok(relay)) = relay.get() else {
                    return Err("Relay unavailable".to_owned());
                };
                let after = relay
                    .coordinate(&assignment, &members[0], &members[1..])
                    .map_err(|e| e.to_string())?;
                Ok(TeamRun {
                    after,
                    request: None,
                    #[cfg(any(windows, target_os = "macos"))]
                    id: getrandom::u64().expect("Team identity requires OS randomness"),
                    owned: false,
                    goal: text,
                    members,
                })
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = job.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let d = &mut this.projects[index].dock;
                    d.starting = false;
                    match result {
                        Ok(group) => {
                            d.team_images.sent();
                            d.team.running = Some(group);
                            d.team.goal = Some(Team::editor(window, cx, String::new(), MESSAGE));
                            d.team.ghost = None;
                            d.team.notice = Some(
                                "Sent to inboxes. Ask idle agents to read their assignment.".into(),
                            );
                        }
                        Err(e) => d.error = Some(e),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let programs = d.team.programs();
        window.focus(&self.focus, cx);
        self.launch_group(programs, Some(text), LaunchInput::TeamDraft, window, cx);
    }

    /// Team members with live terminals.
    fn live_members(&self) -> Vec<&str> {
        let d = &self.current().dock;
        let members = d.team.running.as_ref().map(|group| &group.members);
        d.tabs
            .iter()
            .filter(|t| !t.exited && members.is_some_and(|m| m.contains(&t.name)))
            .map(|t| t.name.as_str())
            .collect()
    }

    /// Ask everyone to save. Close terminals on confirmation.
    fn ask_to_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let live: Vec<String> = self.live_members().into_iter().map(String::from).collect();
        let d = &mut self.projects[index].dock;
        let owned = d.team.running.as_ref().is_some_and(|group| group.owned);
        if d.team.sending || d.team.ending.is_some() {
            return;
        }
        if !owned {
            // Detaching keeps terminals open. Skip the save request.
            self.stop_team(false, window, cx);
            return;
        }
        d.team.notice = None;
        d.team.ending = Some(Ending {
            #[cfg(any(windows, target_os = "macos"))]
            id: getrandom::u64().expect("Save request identity requires OS randomness"),
            wrap: WrapUp::default(),
            since: Instant::now(),
            asking: true,
            overdue: false,
        });
        let relay = d.relay.clone();
        let job = cx.background_spawn(async move {
            match relay.get() {
                Some(Ok(relay)) => relay.ask_to_save(&live).map_err(|e| e.to_string()),
                _ => Err("Relay unavailable".to_owned()),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let d = &mut this.projects[index].dock;
                let Some(ending) = &mut d.team.ending else {
                    return;
                };
                ending.asking = false;
                match result {
                    Ok(asked) => ending.wrap = WrapUp::new(asked),
                    Err(error) => {
                        ending.overdue = true;
                        d.error = Some(format!("Could not ask agents to save. {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Cancel shutdown and let the team resume.
    fn keep_team(&mut self, cx: &mut Context<Self>) {
        let live: Vec<String> = self.live_members().into_iter().map(String::from).collect();
        let index = self.active;
        let d = &mut self.projects[index].dock;
        if d.team.ending.as_ref().is_none_or(|ending| ending.asking) {
            return;
        }
        let Some(ending) = d.team.ending.take() else {
            return;
        };
        let mut told = ending.wrap.asked();
        told.retain(|name| live.contains(name));
        cx.notify();
        if told.is_empty() {
            return;
        }
        let relay = d.relay.clone();
        let job = cx.background_spawn(async move {
            match relay.get() {
                Some(Ok(relay)) => relay
                    .send_review_each(&told, RESUME)
                    .map_err(|e| e.to_string()),
                _ => Err("Relay unavailable".to_owned()),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.projects[index].dock.team.notice = Some(match result {
                    Ok(()) => "Team kept. Agents were told to continue.".into(),
                    Err(error) => format!("Team kept, but agents were not told. {error}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Close team terminals. `force` skips missing replies.
    fn stop_team(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal().to_owned();
        let live = self.live_members();
        let team = &self.current().dock.team;
        let owned = team.running.as_ref().is_some_and(|group| group.owned);
        let ready = team.ending.as_ref().is_some_and(|ending| {
            !ending.asking && (force || ending.wrap.waiting(&live).is_empty())
        });
        if team.sending || (owned && !ready) {
            return;
        }
        let d = &mut self.projects[self.active].dock;
        let Some(group) = d.team.running.take() else {
            return;
        };
        if let Some(Ok(relay)) = d.relay.get() {
            relay.end_team();
        }
        let current = d.tabs.get(d.active).map(|t| t.name.clone());
        d.tabs.retain(|tab| {
            if !group.owned || !group.members.contains(&tab.name) {
                return true;
            }
            if let Some(Ok(relay)) = d.relay.get() {
                relay.unregister(&tab.name);
            }
            false
        });
        d.active = d
            .tabs
            .iter()
            .position(|tab| Some(&tab.name) == current.as_ref())
            .unwrap_or(0);
        d.team_images.pending.clear();
        d.team.ending = None;
        d.team.recipient = None;
        d.team.notice = None;
        d.team.goal = Some(Team::editor(window, cx, goal.clone(), HINT));
        d.team.ghost = None;
        d.team.seeded = goal;
        d.error = None;
        cx.notify();
    }

    /// Tab prefers the selected agent, then the lead, then the first suggestion.
    fn offered(&self) -> Option<&(String, String)> {
        let d = &self.current().dock;
        let run = d.team.running.as_ref()?;
        let from = |name: &String| d.suggestions.iter().find(|(agent, _)| agent == name);
        match &d.team.recipient {
            Some(name) => from(name),
            None => run
                .members
                .first()
                .and_then(from)
                .or_else(|| d.suggestions.first()),
        }
    }

    /// Preview suggestions only in an empty box.
    pub fn ghost_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_reply_hint(window, cx);
        let offered = self.offered().map(|(_, text)| text.clone());
        let team = &mut self.projects[self.active].dock.team;
        let Some(input) = team
            .goal
            .clone()
            .filter(|_| team.visible && team.ghost != offered)
        else {
            return;
        };
        team.ghost = offered.clone();
        let hint = if team.running.is_some() {
            MESSAGE
        } else {
            HINT
        };
        input.update(cx, |state, cx| {
            state.set_placeholder(offered.unwrap_or_else(|| hint.into()), window, cx);
        });
    }

    /// Address the prompt to the agent that suggested it.
    fn use_suggestion(
        &mut self,
        (agent, text): (String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let team = &mut self.projects[self.active].dock.team;
        let Some(input) = team.goal.clone().filter(|_| !team.sending) else {
            return;
        };
        team.borrowed |= team.recipient.is_none();
        team.recipient = Some(agent);
        Self::fill_suggestion(&input, text, window, cx);
        cx.notify();
    }

    pub(super) fn fill_suggestion(
        input: &Entity<TextareaState>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = text.encode_utf16().count() as u32;
        input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.set_cursor_position(
                gpui_kit::component::input::Position::new(0, end),
                window,
                cx,
            );
            state.focus(window, cx);
        });
    }

    fn send_direction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let d = &mut self.projects[index].dock;
        if d.team.running.is_none() {
            return;
        }
        let Some(input) = &d.team.goal else {
            return;
        };
        if d.team.sending || d.team_images.loading.is_some() {
            return;
        }
        let body = d.team_images.text(&input.read(cx).value());
        if body.is_empty() {
            return;
        }
        // Default to all agents. Skip shells.
        let targets = match d.team.recipient.clone() {
            Some(one) => vec![one],
            None => d
                .tabs
                .iter()
                .filter(|t| !t.exited && t.program != Program::Shell)
                .map(|t| t.name.clone())
                .collect(),
        };
        let relay = d.relay.clone();
        d.team.sending = true;
        d.team.notice = None;
        window.focus(&self.focus, cx);
        cx.notify();
        let job = cx.background_spawn(async move {
            match relay.get() {
                Some(Ok(relay)) => relay
                    .send_review_batch(&targets, &body)
                    .map(|sent| TeamRequest { prompt: body, sent })
                    .map_err(|e| e.to_string()),
                _ => Err("Relay unavailable".into()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let dock = &mut this.projects[index].dock;
                if result.is_ok() {
                    dock.team_images.sent();
                }
                let team = &mut dock.team;
                team.sending = false;
                team.notice = Some(match result {
                    Ok(request) => {
                        let count = request.sent.len();
                        if let Some(group) = &mut team.running {
                            group.request = Some(request);
                        }
                        team.goal = Some(Team::editor(w, cx, String::new(), MESSAGE));
                        team.ghost = None;
                        if std::mem::take(&mut team.borrowed) {
                            team.recipient = None;
                        }
                        if count == 1 {
                            "Sent to the agent’s inbox.".into()
                        } else {
                            format!("Sent to {count} agent inboxes.")
                        }
                    }
                    Err(e) => e,
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn team_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        let d = &p.dock;
        let t = &d.team;
        let request_id = t
            .running
            .as_ref()
            .and_then(|run| run.request.as_ref())
            .and_then(|request| request.sent.values().min())
            .copied()
            .unwrap_or_default();
        let panel_id = ElementId::Name(format!("team-panel-{}-{request_id}", self.active).into());
        let mut body = div().px_4().py_2().text_sm();
        if t.show_usage_warning(self.settings.team_usage_acknowledged) {
            let warning = body
                .child(
                    div()
                        .max_w(px(560.))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_2()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(theme::WARNING_BORDER))
                        .bg(rgb(theme::WARNING_BG))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::WARNING))
                                .child(crate::controls::glyph(IconName::TriangleAlert))
                                .child("Team mode uses tokens faster"),
                        )
                        .child("Each agent uses tokens to work and coordinate with the team. You may reach your usage limits sooner.")
                        .child(
                            button("Got it", true)
                                .bg(rgb(theme::PRIMARY))
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.team_usage_acknowledged = true;
                                    this.save_session(cx);
                                    cx.notify();
                                })),
                        ),
                );
            return VerticalPane::new(panel_id, warning).into_any_element();
        }
        if let Some(group) = &t.running {
            let recipient = t.recipient.clone();
            let one_agent = recipient.is_some();
            let open_agents = d
                .tabs
                .iter()
                .filter(|t| !t.exited && t.program != Program::Shell)
                .count();
            let mut title = div()
                .flex()
                .items_center()
                .gap_2()
                .pb_2()
                .child(div().flex_1().min_w_0().child(self.goal().to_owned()));
            let waiting = t
                .ending
                .as_ref()
                .map(|ending| ending.wrap.waiting(&self.live_members()));
            match (&t.ending, &waiting) {
                (Some(ending), Some(waiting)) => {
                    let ready = !ending.asking && waiting.is_empty();
                    title = title
                        .child(
                            button("Keep team", false)
                                .on_click(cx.listener(|this, _, _, cx| this.keep_team(cx))),
                        )
                        .when(ending.overdue && !ready, |d| {
                            d.child(
                                button("End without saving", false)
                                    .text_color(rgb(theme::DANGER))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(
                                            "Close now. Agents that have not confirmed may lose work.",
                                        )
                                        .build(w, cx)
                                    })
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.stop_team(true, w, cx)),
                                    ),
                            )
                        })
                        .child(
                            button("Are you sure? End team", false)
                                .map(|b| {
                                    if ready {
                                        b.bg(rgb(theme::DANGER_BG)).text_color(rgb(theme::DANGER))
                                    } else {
                                        b.bg(rgb(theme::SURFACE))
                                            .text_color(rgb(theme::TEXT_FAINT))
                                            .cursor_not_allowed()
                                    }
                                })
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if ready {
                                        "Close the team's terminals"
                                    } else {
                                        "Available when every agent has saved"
                                    })
                                    .build(w, cx)
                                })
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.stop_team(false, w, cx)),
                                ),
                        );
                    let text = if ready {
                        "All agents are ready. Ending the team closes their terminals.".to_owned()
                    } else if ending.asking {
                        "Asking agents to save...".to_owned()
                    } else {
                        format!("Waiting for {} to save.", waiting.join(", "))
                    };
                    body = body.child(title).child(
                        div()
                            .pb_2()
                            .text_xs()
                            .text_color(rgb(if ready {
                                theme::SUCCESS
                            } else {
                                theme::WARNING
                            }))
                            .child(text),
                    );
                }
                _ => {
                    let label = if group.owned {
                        "End team"
                    } else {
                        "Detach team"
                    };
                    body = body.child(
                        title.child(
                            button(label, false)
                                .text_color(rgb(theme::DANGER))
                                .on_click(cx.listener(|this, _, w, cx| this.ask_to_end(w, cx))),
                        ),
                    );
                }
            }
            let replies = group
                .request
                .as_ref()
                .map(|r| r.replies(&d.snapshot.messages))
                .unwrap_or_default();
            for (i, name) in group.members.iter().enumerate() {
                let tab = d.tabs.iter().position(|t| t.name == *name);
                let alive = tab.is_some_and(|index| !d.tabs[index].exited);
                let waiting = group
                    .request
                    .as_ref()
                    .is_some_and(|r| r.sent.contains_key(name))
                    && t.ending.is_none();
                let direct = if waiting {
                    replies
                        .iter()
                        .copied()
                        .filter(|m| m.from == *name)
                        .collect::<Vec<_>>()
                } else {
                    plan::latest_to_reviewer(name, &d.snapshot.messages)
                        .into_iter()
                        .collect()
                };
                let status = d.snapshot.statuses.get(name);
                let fallback = if direct.is_empty() && !waiting && status.is_none() {
                    plan::activity(name, &d.snapshot.messages, 1)
                        .first()
                        .map(|(m, _)| *m)
                } else {
                    None
                };
                let id = name.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_start()
                        .py_1()
                        .min_h(px(32.))
                        .gap_2()
                        .child(
                            row_cell()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .text_xs()
                                .w(px(52.))
                                .child(if i == 0 { "Lead" } else { "Worker" }),
                        )
                        .child(
                            row_cell()
                                .id(("recipient", i))
                                .w(px(92.))
                                .px_2()
                                .rounded_md()
                                .cursor_pointer()
                                .when(recipient.as_ref() == Some(name), |b| {
                                    b.bg(rgb(theme::SELECTION))
                                })
                                .child(name.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let team = &mut this.projects[this.active].dock.team;
                                    // Click again to message everyone.
                                    let chosen = team.recipient.as_ref() == Some(&id);
                                    team.recipient = (!chosen).then(|| id.clone());
                                    team.borrowed = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            row_cell()
                                .text_xs()
                                .text_color(rgb(match &t.ending {
                                    _ if !alive => theme::TEXT_MUTED,
                                    Some(ending) if !ending.wrap.saved(name) => theme::WARNING,
                                    _ => theme::SUCCESS,
                                }))
                                .w(px(44.))
                                .flex_none()
                                .child(match &t.ending {
                                    _ if !alive => "Closed",
                                    Some(ending) if ending.wrap.saved(name) => "Saved",
                                    Some(_) => "Saving",
                                    None => "Open",
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(direct.is_empty() && fallback.is_none(), |d| {
                                    d.child(row_cell().text_color(rgb(theme::TEXT_MUTED)).child(
                                        if waiting && alive {
                                            "Waiting for a reply".to_owned()
                                        } else {
                                            status.map_or_else(
                                                || "No messages yet".into(),
                                                |s| s.activity.clone(),
                                            )
                                        },
                                    ))
                                })
                                .children(direct.into_iter().chain(fallback).map(|m| {
                                    div()
                                        .pb_1()
                                        .child(
                                            row_cell()
                                                .flex_wrap()
                                                .gap_2()
                                                .text_xs()
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .when(fallback.is_some(), |bar| {
                                                    bar.child(format!("{} → {}", m.from, m.to))
                                                })
                                                .children(m.time_label()),
                                        )
                                        .child(super::orchestrate::message_text(
                                            &format!("team-{i}"),
                                            m,
                                            super::scroll::message_lines(d.full),
                                            cx,
                                        ))
                                })),
                        )
                        .when_some(tab, |b, index| {
                            b.child(
                                icon_button(
                                    ("open-agent", i),
                                    IconName::SquareTerminal,
                                    "Open session",
                                )
                                .on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        let d = &mut this.projects[this.active].dock;
                                        d.team.visible = false;
                                        d.active = index;
                                        d.focus(w, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                );
            }
            let messages = VerticalPane::new(panel_id, body);
            let composer =
                self.drop_images(Target::Team, div().id(("team-composer", self.active)), cx);
            let mut body = composer
                .overflow_y_scroll()
                .max_h(relative(0.65))
                .flex_none()
                .px_4()
                .pb_2()
                .text_sm()
                .border_t_1()
                .border_color(rgb(theme::BORDER));
            if let Some(input) = &t.goal {
                if !d.team_images.pending.is_empty() || d.team_images.loading.is_some() {
                    body = body.child(self.previews(Target::Team, cx));
                }
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .pt_2()
                        .gap_2()
                        .child(self.image_button(Target::Team,cx))
                        .child(
                            div()
                                .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Paste, _, cx| {
                                    this.paste_image(Target::Team, cx)
                                }))
                                .flex_1()
                                .min_w_0()
                                .capture_action(cx.listener(|this, key: &Enter, w, cx| {
                                    // Shift+Enter adds a line.
                                    if !key.shift {
                                        cx.stop_propagation();
                                        this.send_direction(w, cx);
                                    }
                                }))
                                .capture_action(cx.listener(|this, _: &IndentInline, w, cx| {
                                    let team = &this.current().dock.team;
                                    let empty = team
                                        .goal
                                        .as_ref()
                                        .is_some_and(|i| i.read(cx).value().is_empty());
                                    let offered = this.offered().filter(|_| empty).cloned();
                                    if let Some(offered) = offered {
                                        cx.stop_propagation();
                                        this.use_suggestion(offered, w, cx);
                                    }
                                }))
                                .child(Textarea::new(input).disabled(t.sending)),
                        )
                        .when(one_agent, |d| {
                            d.child(button("To all", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    let team = &mut this.projects[this.active].dock.team;
                                    team.recipient = None;
                                    team.borrowed = false;
                                    cx.notify();
                                },
                            )))
                        })
                        .child(
                            button("Send", true)
                                .bg(rgb(theme::PRIMARY))
                                .text_color(rgb(0xffffff))
                                .child(match &recipient {
                                    Some(one) => format!(" to {one}"),
                                    None => format!(" to all ({open_agents})"),
                                })
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if one_agent {
                                        "Goes only to this agent"
                                    } else {
                                        "Goes to every open Codex and Claude tab. Click a name to message one agent."
                                    })
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, w, cx| this.send_direction(w, cx))),
                        ),
                );
            }
            let offered = self.offered();
            for (i, one) in d.suggestions.iter().enumerate() {
                let (agent, text) = one.clone();
                let tab = offered == Some(one);
                body = body.child(
                    crate::motion::hover(("suggestion", i))
                        .radius(px(6.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .cursor_pointer()
                        .child(
                            div()
                                .w(px(28.))
                                .flex_none()
                                .text_color(rgb(theme::ACCENT))
                                .child(if tab { "Tab" } else { "" }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{agent} suggests")),
                        )
                        .child(div().min_w_0().truncate().child(text.clone()))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.use_suggestion((agent.clone(), text.clone()), w, cx);
                        })),
                );
            }
            if let Some(note) = &t.notice {
                body = body.child(div().text_xs().py_1().child(note.clone()));
            }
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(messages)
                .child(body)
                .into_any_element();
        } else {
            let available = self.open_agents();
            let use_existing = t.existing_lead.is_some();
            if available.len() >= 2 || use_existing {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(button("New sessions", !use_existing).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.projects[this.active].dock.team.existing_lead = None;
                                cx.notify();
                            },
                        )))
                        .child(
                            button("Open agents", use_existing)
                                .child(format!(" ({})", available.len()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.projects[this.active].dock.team.existing_lead =
                                        this.open_agents().into_iter().next();
                                    cx.notify();
                                })),
                        ),
                );
            }
            let mut choices = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .py_2()
                .child("Lead");
            if use_existing {
                for (i, id) in available.iter().enumerate() {
                    let id = id.clone();
                    choices = choices.child(
                        crate::motion::hover(("choose-lead", i))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .when(t.existing_lead.as_ref() == Some(&id), |d| {
                                d.bg(rgb(theme::SELECTION))
                            })
                            .child(id.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.projects[this.active].dock.team.existing_lead =
                                    Some(id.clone());
                                cx.notify();
                            })),
                    );
                }
            } else {
                let mut lead = crate::view::segment();
                for (label, claude) in [("Codex", false), ("Claude", true)] {
                    lead = lead.child(
                        crate::view::segment_button(label, t.lead_claude == claude).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.projects[this.active].dock.team.lead_claude = claude;
                                cx.notify();
                            }),
                        ),
                    );
                }
                choices = choices.child(lead);
                choices = choices.child(separator()).child("Workers");
                for (name, claude, count) in [("Codex", false, t.codex), ("Claude", true, t.claude)]
                {
                    let control = |add: bool| {
                        let id = match (claude, add) {
                            (false, false) => "remove-codex",
                            (true, false) => "remove-claude",
                            (false, true) => "add-codex",
                            (true, true) => "add-claude",
                        };
                        icon_button(
                            id,
                            if add { IconName::Plus } else { IconName::Minus },
                            match (claude, add) {
                                (false, false) => "Remove Codex worker",
                                (false, true) => "Add Codex worker",
                                (true, false) => "Remove Claude worker",
                                (true, true) => "Add Claude worker",
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.projects[this.active].dock.team.adjust(claude, add);
                            cx.notify();
                        }))
                    };
                    choices = choices.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .bg(rgb(theme::SURFACE))
                            .child(control(false))
                            .child(format!("{count} {name}"))
                            .child(control(true)),
                    );
                }
            }
            body = body
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Goal"))
                .child(choices);
            let valid_count = if let Some(lead) = &t.existing_lead {
                (2..=5).contains(&available.len()) && available.contains(lead)
            } else {
                t.codex + t.claude > 0
            };
            let ready = !d.starting
                && d.team_images.loading.is_none()
                && !p.loading()
                && p.error.is_none()
                && valid_count;
            if let Some(input) = &t.goal {
                if !d.team_images.pending.is_empty() || d.team_images.loading.is_some() {
                    body = body.child(self.previews(Target::Team, cx));
                }
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.image_button(Target::Team, cx))
                        .capture_action(cx.listener(
                            |this, _: &gpui_kit::component::input::Paste, _, cx| {
                                this.paste_image(Target::Team, cx)
                            },
                        ))
                        .capture_action(cx.listener(move |this, key: &Enter, w, cx| {
                            if !key.shift {
                                cx.stop_propagation();
                                if ready {
                                    this.start_team(w, cx);
                                }
                            }
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Textarea::new(input).disabled(d.starting)),
                        ),
                );
            }
            body=body.child(div().flex().items_center().gap_3().py_2()
                .child(div().flex_1().text_xs().text_color(rgb(theme::TEXT_MUTED)).child(
                    if use_existing && !valid_count {"Choose a lead from two to five open agent sessions."}
                    else if use_existing {"All listed agents receive the goal. Other agents work for the selected lead. Idle agents must check their inbox."}
                    else if t.codex+t.claude==0 {"Choose 1 to 4 workers."}
                    else if p.error.is_some() {"Open a working Git project to start a team."}
                    else {"All selected agents receive this goal and share the checkout. It also appears in Review notes. The lead assigns work and reviews replies. Provider usage applies."}))
                .when(ready,|b|b.child(button(if use_existing {"Send assignments"} else {"Start team"},true).bg(rgb(theme::PRIMARY))
                    .on_click(cx.listener(|this,_,w,cx|this.start_team(w,cx))))));
        }
        VerticalPane::new(panel_id, body).into_any_element()
    }
}

// Give each save request its own ID so an old confirmation can't close a new team or retry.
#[cfg(any(windows, target_os = "macos"))]
mod phone {
    use super::{Context, Team, Window, Workspace};
    #[cfg(test)]
    use super::{Ending, Instant, TeamRun, WrapUp};
    use crate::phone::{Audience, TeamIntent};
    use anyhow::{ensure, Context as _};
    use serde::Serialize;
    use store_code_agents::orchestrate::TeamRequest;

    #[derive(Serialize, PartialEq, Debug)]
    #[serde(rename_all = "camelCase")]
    enum Phase {
        Running,
        Attached,
        Busy,
        Asking,
        Waiting,
        Overdue,
        Ready,
    }

    #[derive(Serialize)]
    pub(crate) struct Controls<'a> {
        id: u64,
        phase: Phase,
        waiting: Vec<&'a str>,
        chat: Chat<'a>,
    }

    // The save request ID changes when the team starts wrapping up. The chat
    // stays tied to the original run, even if the reviewer cancels shutdown.
    #[derive(Serialize)]
    struct Chat<'a> {
        id: u64,
        lead: &'a str,
        members: &'a [String],
        live: Vec<&'a str>,
        after: u64,
    }

    impl Team {
        fn controls<'a>(&'a self, live: &[&'a str]) -> Option<Controls<'a>> {
            let run = self.running.as_ref()?;
            let mut controls = Controls {
                id: run.id,
                phase: if run.owned {
                    Phase::Running
                } else {
                    Phase::Attached
                },
                waiting: Vec::new(),
                chat: Chat {
                    id: run.id,
                    lead: run.members.first()?,
                    members: &run.members,
                    live: live.to_vec(),
                    after: run.after,
                },
            };
            if self.sending {
                controls.phase = Phase::Busy;
            } else if let Some(end) = &self.ending {
                controls.id = end.id;
                controls.waiting = end.wrap.waiting(live);
                controls.phase = if end.asking {
                    Phase::Asking
                } else if controls.waiting.is_empty() {
                    Phase::Ready
                } else if end.overdue {
                    Phase::Overdue
                } else {
                    Phase::Waiting
                };
            }
            Some(controls)
        }
    }

    impl Controls<'_> {
        fn recipients(&self, id: u64, audience: Audience) -> anyhow::Result<Vec<String>> {
            ensure!(id == self.chat.id, "This team has been replaced.");
            ensure!(
                matches!(self.phase, Phase::Running | Phase::Attached),
                "Wait until the team is ready to receive messages."
            );
            let targets: Vec<_> = self
                .chat
                .members
                .iter()
                .filter(|name| audience == Audience::Team || name.as_str() == self.chat.lead)
                .filter(|name| self.chat.live.contains(&name.as_str()))
                .cloned()
                .collect();
            ensure!(
                !targets.is_empty(),
                "The selected agents are no longer running."
            );
            Ok(targets)
        }

        fn permits(&self, id: u64, intent: TeamIntent) -> bool {
            use Phase::*;
            id == self.id
                && match intent {
                    TeamIntent::Ask => self.phase == Running,
                    TeamIntent::Keep => matches!(self.phase, Waiting | Overdue | Ready),
                    TeamIntent::Confirm => self.phase == Ready,
                    TeamIntent::Force => self.phase == Overdue,
                    TeamIntent::Detach => self.phase == Attached,
                }
        }
    }

    impl Workspace {
        pub(crate) fn phone_team_message(
            &mut self,
            id: u64,
            audience: Audience,
            body: String,
        ) -> anyhow::Result<()> {
            let targets = self
                .phone_team_state()
                .context("The team has ended.")?
                .recipients(id, audience)?;
            let dock = &mut self.projects[self.active].dock;
            let run = dock.team.running.as_mut().context("The team has ended.")?;
            let relay = dock
                .relay
                .get()
                .and_then(|v| v.as_ref().ok())
                .context("Team relay unavailable")?;
            let sent = relay.send_review_batch(&targets, &body)?;
            run.request = Some(TeamRequest { prompt: body, sent });
            Ok(())
        }

        pub(crate) fn phone_team_state(&self) -> Option<Controls<'_>> {
            self.current().dock.team.controls(&self.live_members())
        }

        pub(crate) fn phone_team(
            &mut self,
            id: u64,
            intent: TeamIntent,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> anyhow::Result<()> {
            let state = self.phone_team_state().context("The team has ended.")?;
            ensure!(
                state.permits(id, intent),
                "The team status changed. Check it again."
            );
            match intent {
                TeamIntent::Ask | TeamIntent::Detach => self.ask_to_end(window, cx),
                TeamIntent::Keep => self.keep_team(cx),
                TeamIntent::Confirm => self.stop_team(false, window, cx),
                TeamIntent::Force => self.stop_team(true, window, cx),
            }
            Ok(())
        }
    }

    #[test]
    fn team_chat_respects_the_run_and_never_promotes_a_worker() {
        let mut team = Team {
            running: Some(TeamRun {
                after: 12,
                request: None,
                id: 42,
                owned: false,
                goal: "Test".into(),
                members: vec!["lead".into(), "worker".into(), "exited".into()],
            }),
            ..Default::default()
        };
        let active = team.controls(&["other", "worker", "lead"]).unwrap();
        assert_eq!(active.recipients(42, Audience::Lead).unwrap(), ["lead"]);
        assert_eq!(
            active.recipients(42, Audience::Team).unwrap(),
            ["lead", "worker"]
        );
        assert!(active.recipients(41, Audience::Team).is_err());
        let offline = team.controls(&["worker"]).unwrap();
        assert!(offline.recipients(42, Audience::Lead).is_err());
        assert_eq!(offline.recipients(42, Audience::Team).unwrap(), ["worker"]);
        team.sending = true;
        assert!(team
            .controls(&["lead"])
            .unwrap()
            .recipients(42, Audience::Lead)
            .is_err());
    }

    #[test]
    fn end_requires_current_save_request_and_matching_phase() {
        use TeamIntent::*;
        let mut team = Team {
            running: Some(TeamRun {
                after: 0,
                request: None,
                id: 1,
                owned: true,
                goal: String::new(),
                members: vec!["agent".to_owned()],
            }),
            ..Default::default()
        };
        let live = ["agent"];
        let idle = team.controls(&live).unwrap();
        assert!(idle.permits(1, Ask));
        assert!(!idle.permits(1, Confirm) && !idle.permits(1, Force));
        team.ending = Some(Ending {
            id: 2,
            wrap: WrapUp::default(),
            since: Instant::now(),
            asking: true,
            overdue: false,
        });
        assert!(!team.controls(&live).unwrap().permits(2, Keep));
        team.ending.as_mut().unwrap().asking = false;
        let waiting = team.controls(&live).unwrap();
        assert!(waiting.permits(2, Keep));
        assert!(!waiting.permits(2, Confirm) && !waiting.permits(2, Force));
        team.ending.as_mut().unwrap().overdue = true;
        assert!(team.controls(&live).unwrap().permits(2, Force));
        let ready = team.controls(&[]).unwrap();
        assert!(ready.permits(2, Confirm));
        assert!(team
            .controls(&live)
            .unwrap()
            .recipients(1, Audience::Lead)
            .is_err());
        assert!(!ready.permits(1, Confirm) && !ready.permits(2, Force));
        team.ending = None;
        team.running.as_mut().unwrap().owned = false;
        let attached = team.controls(&live).unwrap();
        assert!(attached.permits(1, Detach));
        assert!(!attached.permits(1, Ask) && !attached.permits(2, Confirm));
        team.running = None;
        assert!(team.controls(&live).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::{Program, Team, TeamRun};

    #[test]
    fn usage_warning_only_precedes_setup_and_is_shared_across_projects() {
        let mut team = Team::default();
        let mut settings = store_code_git::session::Settings::default();
        assert!(team.show_usage_warning(settings.team_usage_acknowledged));
        team.running = Some(TeamRun {
            after: 0,
            request: None,
            #[cfg(any(windows, target_os = "macos"))]
            id: 1,
            owned: true,
            goal: "Review".into(),
            members: vec!["lead".into(), "worker".into()],
        });
        assert!(!team.show_usage_warning(settings.team_usage_acknowledged));
        team.running = None;
        settings.team_usage_acknowledged = true;
        assert!(!team.show_usage_warning(settings.team_usage_acknowledged));
        assert!(!Team::default().show_usage_warning(settings.team_usage_acknowledged));
    }

    #[test]
    fn roster_is_bounded_and_lead_is_always_first() {
        let mut t = Team {
            lead_claude: true,
            ..Default::default()
        };
        for _ in 0..6 {
            t.adjust(false, true);
        }
        t.adjust(true, true);
        assert_eq!(
            t.programs(),
            [
                Program::Claude,
                Program::Codex,
                Program::Codex,
                Program::Codex,
                Program::Codex
            ]
        );
        for _ in 0..7 {
            t.adjust(false, false);
        }
        assert_eq!(t.programs(), [Program::Claude]);
    }
}
