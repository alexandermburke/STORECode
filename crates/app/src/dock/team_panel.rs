//! A project owns one coordinated group alongside its independent terminals.
use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};

#[derive(Default)]
pub(super) struct Team {
    pub visible: bool,
    pub running: Option<TeamRun>,
    /// The goal draft, or the next message once a team runs.
    pub goal: Option<Entity<TextareaState>>,
    /// The shared goal the draft started from. An untouched draft follows it.
    seeded: String,
    lead_claude: bool,
    codex: usize,
    claude: usize,
    pub stopping: bool,
    pub(super) recipient: Option<String>,
    sending: bool,
    notice: Option<String>,
    existing_lead: Option<String>,
}

pub(super) struct TeamRun {
    pub owned: bool,
    pub goal: String,
    pub members: Vec<String>,
}

impl Team {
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
    ) -> Entity<TextareaState> {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Describe the goal, constraints and what to verify")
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
        d.team.stopping = false;
        if show {
            if d.team.goal.is_none() {
                d.team.claude = 1;
            }
            let untouched = match &d.team.goal {
                Some(input) => *input.read(cx).value() == *d.team.seeded,
                None => true,
            };
            if d.team.running.is_none() && untouched {
                d.team.goal = Some(Team::editor(window, cx, goal.clone()));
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
        if d.starting || d.team.running.is_some() || p.loading() || p.error.is_some() {
            return;
        }
        let Some(input) = &d.team.goal else {
            return;
        };
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        // Review notes and Team share one goal, so starting a team updates it.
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
                    // Reload either way, so the shown goal matches the saved one.
                    p.pending.store(true, std::sync::atomic::Ordering::Release);
                });
            })
            .detach();
            self.projects[index].changes.evidence.goal = text.clone();
        }
        let d = &self.current().dock;
        if let Some(lead) = &d.team.existing_lead {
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
                relay
                    .coordinate(&text, &members[0], &members[1..])
                    .map_err(|e| e.to_string())?;
                Ok(TeamRun {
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
                            d.team.running = Some(group);
                            d.team.goal = Some(Team::editor(window, cx, String::new()));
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
        self.launch_group(programs, Some(text), window, cx);
    }

    fn stop_team(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal().to_owned();
        let d = &mut self.projects[self.active].dock;
        if d.team.sending {
            return;
        }
        if !d.team.stopping && d.team.running.as_ref().is_some_and(|group| group.owned) {
            d.team.stopping = true;
            cx.notify();
            return;
        }
        let Some(group) = d.team.running.take() else {
            return;
        };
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
        d.team.stopping = false;
        d.team.recipient = None;
        d.team.notice = None;
        d.team.goal = Some(Team::editor(window, cx, goal.clone()));
        d.team.seeded = goal;
        d.error = None;
        cx.notify();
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
        if d.team.sending {
            return;
        }
        let body = input.read(cx).value().trim().to_owned();
        if body.is_empty() {
            return;
        }
        // No chosen recipient means every open agent tab, never shells.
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
                    .send_review_each(&targets, &body)
                    .map(|()| targets.len())
                    .map_err(|e| e.to_string()),
                _ => Err("Relay unavailable".into()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let team = &mut this.projects[index].dock.team;
                team.sending = false;
                team.notice = Some(match result {
                    Ok(count) => {
                        team.goal = Some(Team::editor(w, cx, String::new()));
                        if count == 1 {
                            "Delivered. The agent is notified in its terminal.".into()
                        } else {
                            format!(
                                "Delivered to {count} agents. Each is notified in its terminal."
                            )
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
        let mut body = div()
            .id(("team-panel", self.active))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_4()
            .py_2()
            .text_sm();
        if let Some(group) = &t.running {
            let recipient = t.recipient.clone();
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
            if t.stopping {
                title = title.child(
                    icon_button("keep-team", IconName::Close, "Keep team running").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.projects[this.active].dock.team.stopping = false;
                            cx.notify();
                        }),
                    ),
                );
            }
            body = body.child(
                title.child(
                    button(
                        if !group.owned {
                            "Detach team"
                        } else if t.stopping {
                            "End team sessions?"
                        } else {
                            "End team"
                        },
                        false,
                    )
                    .text_color(rgb(theme::DANGER))
                    .on_click(cx.listener(|this, _, w, cx| this.stop_team(w, cx))),
                ),
            );
            for (i, name) in group.members.iter().enumerate() {
                let tab = d.tabs.iter().position(|t| t.name == *name);
                let alive = tab.is_some_and(|index| !d.tabs[index].exited);
                let latest = d
                    .snapshot
                    .messages
                    .iter()
                    .rev()
                    .find(|msg| msg.from == *name || msg.to == *name);
                let text = latest
                    .map(|msg| {
                        // The row has a fixed height, so only one line fits.
                        let body = store_code_agents::orchestrate::one_line(&msg.body, 240);
                        format!("{} → {}   {body}", msg.from, msg.to)
                    })
                    .unwrap_or_else(|| "No messages yet".to_owned());
                let id = name.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(32.))
                        .gap_2()
                        .child(
                            div()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .text_xs()
                                .w(px(52.))
                                .child(if i == 0 { "Lead" } else { "Worker" }),
                        )
                        .child(
                            div()
                                .id(("recipient", i))
                                .w(px(92.))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .when(recipient.as_ref() == Some(name), |b| {
                                    b.bg(rgb(theme::SELECTION))
                                })
                                .child(name.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.projects[this.active].dock.team.recipient =
                                        Some(id.clone());
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(if alive {
                                    theme::SUCCESS
                                } else {
                                    theme::TEXT_MUTED
                                }))
                                .child(if alive { "Open" } else { "Closed" }),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(text))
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
            if let Some(input) = &t.goal {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .pt_2()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Textarea::new(input).h(px(54.)).disabled(t.sending)),
                        )
                        .child(
                            button("All agents", recipient.is_none())
                                .child(format!(" ({open_agents})"))
                                .tooltip(|w, cx| {
                                    Tooltip::new("Send to every open Codex and Claude tab. Shells are skipped.")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.projects[this.active].dock.team.recipient = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            button("Send", false)
                                .child(match &recipient {
                                    Some(one) => format!(" to {one}"),
                                    None => " to all".to_owned(),
                                })
                                .on_click(cx.listener(|this, _, w, cx| this.send_direction(w, cx))),
                        ),
                );
            }
            if let Some(note) = &t.notice {
                body = body.child(div().text_xs().py_1().child(note.clone()));
            }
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
            if let Some(input) = &t.goal {
                body = body.child(Textarea::new(input).h(px(74.)).disabled(d.starting));
            }
            let valid_count = if let Some(lead) = &t.existing_lead {
                (2..=5).contains(&available.len()) && available.contains(lead)
            } else {
                t.codex + t.claude > 0
            };
            let ready = !d.starting && !p.loading() && p.error.is_none() && valid_count;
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
        body.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Program, Team};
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
