//! Orchestrate mode: the agent list in the sidebar and an overview or agent
//! detail in the main area. Status comes from tab state and relay messages only.
use super::*;
use store_code_agents::orchestrate::{self as plan, Agent, Group, Row, REVIEWER};
use store_code_agents::relay::{CheckOutcome, StepState};

const MUTED: u32 = theme::TEXT_MUTED;

fn chip(group: Group) -> Div {
    let (fg, bg) = match group {
        Group::NeedsYou => (theme::WARNING, theme::WARNING_BG),
        Group::ReadyForReview => (theme::ACCENT, theme::ACCENT_BG),
        Group::Working => (theme::SUCCESS, theme::SUCCESS_BG),
        Group::Exited => (MUTED, theme::SURFACE),
    };
    div()
        .flex_none()
        .flex()
        .gap_1()
        .px_2()
        .rounded(px(10.))
        .text_xs()
        .text_color(rgb(fg))
        .bg(rgb(bg))
        .child(group.label())
}

fn section(title: &'static str) -> Div {
    div()
        .pt_4()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .child(title)
}

impl Workspace {
    fn agent_rows(&self) -> Vec<Row> {
        let d = &self.current().dock;
        let agents: Vec<_> = d
            .tabs
            .iter()
            .filter(|t| t.program != Program::Shell)
            .map(|t| Agent {
                name: &t.name,
                provider: t.program.name(),
                running: !t.exited,
            })
            .collect();
        plan::rows(
            &agents,
            self.team_lead(),
            &d.snapshot.messages,
            &d.agent_seen,
            &d.snapshot.statuses,
        )
    }

    fn team_lead(&self) -> Option<&str> {
        let team = self.current().dock.team.running.as_ref()?;
        team.members.first().map(String::as_str)
    }

    /// Agents with unread messages for the reviewer, for the toolbar badge.
    pub fn needs_you(&self) -> usize {
        self.agent_rows()
            .iter()
            .filter(|r| r.group == Group::NeedsYou)
            .count()
    }

    pub fn set_orchestrate(&mut self, on: bool, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        d.orchestrate = on;
        d.stop_confirm = false;
        cx.notify();
    }

    fn select_agent(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        d.stop_confirm = false;
        if let Some(name) = &name {
            if let Some(id) = plan::latest_to_reviewer(name, &d.snapshot.messages) {
                d.agent_seen.insert(name.clone(), id);
            }
        }
        d.agent = name;
        cx.notify();
    }

    fn open_agent_terminal(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        let Some(i) = d.tabs.iter().position(|t| t.name == name) else {
            return;
        };
        d.active = i;
        d.open = true;
        d.feed = false;
        d.team.visible = false;
        d.confirm = false;
        d.focus(window, cx);
        cx.notify();
    }

    fn message_agent(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        if d.team.visible && d.open {
            d.team.visible = false;
        }
        self.toggle_team(window, cx);
        self.projects[self.active].dock.team.recipient = Some(name.to_owned());
        cx.notify();
    }

    /// Ends the agent's process after a confirming second click. Files stay.
    fn stop_agent(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        if !d.stop_confirm {
            d.stop_confirm = true;
            cx.notify();
            return;
        }
        d.stop_confirm = false;
        let Some(i) = d.tabs.iter().position(|t| t.name == name) else {
            return;
        };
        d.active = i;
        d.confirm = true;
        self.close_tab(window, cx);
    }

    /// Sidebar list grouped by what needs the reviewer.
    pub fn orchestrate_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let rows = self.agent_rows();
        let mut list = div()
            .id(("agents", self.active))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .pb_2();
        list = list.child(
            crate::motion::hover("team-overview")
                .radius(px(6.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .h(px(32.))
                .mx_2()
                .px_2()
                .mt_2()
                .cursor_pointer()
                .when(d.agent.is_none(), |r| r.bg(rgb(theme::SELECTION)))
                .child(div().flex_1().child("Team overview"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!("{} agents", rows.len())),
                )
                .on_click(cx.listener(|this, _, _, cx| this.select_agent(None, cx))),
        );
        if rows.is_empty() {
            list =
                list.child(
                    div().px_4().py_2().text_xs().text_color(rgb(MUTED)).child(
                        "No agents yet. Start Codex, Claude or a Team from the panel below.",
                    ),
                );
        }
        for group in Group::ALL {
            let members: Vec<_> = rows.iter().filter(|r| r.group == group).collect();
            if members.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .px_4()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("{}  {}", group.label(), members.len())),
            );
            for row in members {
                let name = row.name.clone();
                let selected = d.agent.as_deref() == Some(row.name.as_str());
                let activity = row
                    .activity
                    .clone()
                    .unwrap_or_else(|| "No messages yet".into());
                list = list.child(
                    crate::motion::hover(ElementId::Name(format!("agent-{name}").into()))
                        .radius(px(6.))
                        .rounded(px(6.))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .mx_2()
                        .px_2()
                        .py_1p5()
                        .cursor_pointer()
                        .when(selected, |r| r.bg(rgb(theme::SELECTION)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(7.)).rounded(px(4.)).bg(rgb(
                                    match row.group {
                                        Group::NeedsYou => theme::WARNING,
                                        Group::ReadyForReview => theme::ACCENT,
                                        Group::Working => theme::SUCCESS,
                                        Group::Exited => theme::TEXT_FAINT,
                                    },
                                )))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(row.name.clone()),
                                )
                                .when(row.lead, |r| {
                                    r.child(div().text_xs().text_color(rgb(MUTED)).child("Lead"))
                                })
                                .when_some(row.progress(), |r, (done, total)| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child(format!("{done}/{total}")),
                                    )
                                })
                                .when(row.failing_checks() > 0, |r| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::DANGER))
                                            .child(format!("{} failing", row.failing_checks())),
                                    )
                                })
                                .when(row.unread > 0, |r| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::WARNING))
                                            .child(format!("{} new", row.unread)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .pl(px(15.))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .truncate()
                                .child(activity),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_agent(Some(name.clone()), cx)
                        })),
                );
            }
        }
        list.into_any_element()
    }

    /// Main area: the selected agent, or the team overview.
    pub fn orchestrate_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let rows = self.agent_rows();
        let body = match d
            .agent
            .as_ref()
            .and_then(|name| rows.iter().find(|r| &r.name == name))
        {
            Some(row) => self.agent_detail(row, cx),
            None => self.team_overview(&rows, cx),
        };
        div()
            .id(("orchestrate", self.active))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_5()
            .py_4()
            .text_sm()
            .child(body)
            .into_any_element()
    }

    fn team_overview(&self, rows: &[Row], cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let mut view = div().flex().flex_col().max_w(px(900.));
        view = view.child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Team overview"),
        );
        let goal = d.team.running.as_ref().map(|t| t.goal.clone());
        view = view.child(section("GOAL")).child(match goal {
            Some(goal) => div().child(goal),
            None => div().text_color(rgb(MUTED)).child(
                "No team running. Open Team in the panel below to give one goal to a lead and workers.",
            ),
        });
        let mut counts = div().flex().gap_2().pt_2();
        for group in Group::ALL {
            let n = rows.iter().filter(|r| r.group == group).count();
            counts = counts.child(chip(group).child(format!(" {n}")));
        }
        view = view.child(section("STATUS")).child(counts);
        let mut grid = div().flex().flex_wrap().gap_2().pt_1();
        for row in rows {
            let name = row.name.clone();
            grid =
                grid.child(
                    crate::motion::hover(ElementId::Name(format!("card-{name}").into()))
                        .tint(0xffffff, 0.04)
                        .w(px(280.))
                        .p_3()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(row.name.clone()),
                                )
                                .child(chip(row.group)),
                        )
                        .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                            "{} · {}{} · {} sent · {} received",
                            row.provider,
                            if row.lead { "Lead" } else { "Worker" },
                            row.progress()
                                .map_or(String::new(), |(d, t)| format!(" · {d} of {t} steps")),
                            row.sent,
                            row.received
                        )))
                        .child(
                            div().text_xs().truncate().child(
                                row.activity
                                    .clone()
                                    .unwrap_or_else(|| "No messages yet".into()),
                            ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_agent(Some(name.clone()), cx)
                        })),
                );
        }
        if !rows.is_empty() {
            view = view.child(section("AGENTS")).child(grid);
        }
        let recent: Vec<_> = d.snapshot.messages.iter().rev().take(8).collect();
        if !recent.is_empty() {
            let mut feed = div().flex().flex_col();
            for m in recent {
                feed = feed.child(message_row(m, 1));
            }
            view = view.child(section("RECENT MESSAGES")).child(feed);
        }
        view.into_any_element()
    }

    fn agent_detail(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let messages = &d.snapshot.messages;
        let name = row.name.clone();
        let mut actions = div().flex().items_center().gap_2().pt_3();
        let open = name.clone();
        actions = actions.child(
            button("Open terminal", false)
                .border_1()
                .border_color(rgb(theme::BORDER))
                .on_click(
                    cx.listener(move |this, _, w, cx| this.open_agent_terminal(&open, w, cx)),
                ),
        );
        if row.running {
            let to = name.clone();
            actions = actions.child(
                button("Message", false)
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .on_click(cx.listener(move |this, _, w, cx| this.message_agent(&to, w, cx))),
            );
            let stop = name.clone();
            actions = actions.child(
                button(
                    if d.stop_confirm {
                        "End session? Files stay"
                    } else {
                        "Stop"
                    },
                    false,
                )
                .border_1()
                .border_color(rgb(theme::BORDER))
                .text_color(rgb(theme::DANGER))
                .on_click(cx.listener(move |this, _, w, cx| this.stop_agent(&stop, w, cx))),
            );
        }
        let mut view = div()
            .flex()
            .flex_col()
            .max_w(px(900.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.name.clone()),
                    )
                    .child(chip(row.group)),
            )
            .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                "{} · {} · {}",
                row.provider,
                if row.lead { "Team lead" } else { "Worker" },
                if row.running {
                    "Process running"
                } else {
                    "Process exited"
                }
            )))
            .child(actions);
        view = view.child(section("ASSIGNMENT")).child(
            match plan::assignment(&row.name, self.team_lead(), messages) {
                Some(m) => div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(rgb(theme::PANEL))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(format!("From {}", m.from)),
                    )
                    .child(m.body.clone()),
                None => div()
                    .text_color(rgb(MUTED))
                    .child("No assignment message. It may have been typed into the terminal."),
            },
        );
        let feed = plan::activity(&row.name, messages, 30);
        let mut activity = div().flex().flex_col();
        if feed.is_empty() {
            activity = activity.child(
                div()
                    .text_color(rgb(MUTED))
                    .child("No relay messages yet. Open the terminal to see raw output."),
            );
        }
        for (m, count) in feed {
            activity = activity.child(message_row(m, count));
        }
        view = view.child(section("ACTIVITY")).child(activity);
        view = self.reported(row, view);
        view.into_any_element()
    }
}

impl Workspace {
    /// The agent's own report, cross-checked against Git and check rules.
    fn reported(&self, row: &Row, mut view: Div) -> Div {
        let Some(status) = &row.status else {
            return view.child(section("PLAN AND CHECKS")).child(
                div().text_color(rgb(MUTED)).child(
                    "Not reported. Agents report plans and checks with the report_status tool.",
                ),
            );
        };
        let changes = &self.current().changes;
        let changed = |path: &str| {
            let path = path.replace('\\', "/");
            changes.files().iter().any(|f| f.path == path)
        };
        let concerns = plan::concerns(status, row.running, changed);
        view = view.child(div().pt_4().text_xs().text_color(rgb(MUTED)).child(format!(
            "Reported by {} · update #{}",
            row.name, status.revision
        )));
        view = view.child(div().child(status.activity.clone()));
        if let Some(question) = &status.question {
            view = view.child(section("QUESTION FOR YOU")).child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme::WARNING_BORDER))
                    .bg(rgb(theme::WARNING_BG))
                    .child(question.clone()),
            );
        }
        if !concerns.is_empty() {
            let mut list = div().flex().flex_col().gap_1();
            for concern in concerns {
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .text_color(rgb(theme::WARNING))
                        .child("!")
                        .child(concern),
                );
            }
            view = view.child(section("CHECK THESE")).child(list);
        }
        if !status.plan.is_empty() {
            let (done, total) = row.progress().unwrap_or_default();
            let mut list = div().flex().flex_col().gap_1();
            for item in &status.plan {
                let (mark, color) = match item.state {
                    StepState::Done => ("✓", theme::SUCCESS),
                    StepState::Active => ("▸", theme::ACCENT),
                    StepState::Pending => ("○", MUTED),
                };
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().w(px(14.)).text_color(rgb(color)).child(mark))
                        .child(
                            div()
                                .when(item.state == StepState::Done, |d| d.text_color(rgb(MUTED)))
                                .child(item.text.clone()),
                        ),
                );
            }
            view = view
                .child(section("PLAN"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .pb_1()
                        .child(format!("{done} of {total} done")),
                )
                .child(list);
        }
        let mut checks = div().flex().flex_col().gap_1();
        if status.checks.is_empty() {
            checks = checks.child(div().text_color(rgb(MUTED)).child("No checks reported."));
        }
        for check in &status.checks {
            let (label, color) = match check.outcome {
                CheckOutcome::Pass => ("Pass", theme::SUCCESS),
                CheckOutcome::Fail => ("Fail", theme::DANGER),
                CheckOutcome::Pending => ("Pending", theme::WARNING),
                CheckOutcome::Skipped => ("Skipped", MUTED),
            };
            checks = checks.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().w(px(56.)).text_color(rgb(color)).child(label))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_xs()
                                    .child(check.name.clone()),
                            ),
                    )
                    .when_some(check.detail.clone(), |d, detail| {
                        d.child(
                            div()
                                .pl(px(64.))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(detail),
                        )
                    }),
            );
        }
        view = view.child(section("CHECKS (REPORTED)")).child(checks);
        if !status.files.is_empty() {
            let mut files = div().flex().flex_col().gap_0p5();
            for path in &status.files {
                let in_git = changed(path.trim_start_matches("./"));
                files = files.child(
                    div()
                        .flex()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .w(px(96.))
                                .text_color(rgb(if in_git { theme::SUCCESS } else { MUTED }))
                                .child(if in_git { "Changed" } else { "No changes" }),
                        )
                        .child(div().font_family(theme::MONO_FONT).child(path.clone())),
                );
            }
            view = view.child(section("FILES")).child(files);
        }
        view
    }
}

fn message_row(m: &store_code_agents::relay::Message, count: usize) -> Div {
    let to_you = m.to == REVIEWER;
    let label = |s: &str| {
        if s == REVIEWER {
            "you".to_owned()
        } else {
            s.to_owned()
        }
    };
    div()
        .py_2()
        .border_b_1()
        .border_color(rgb(theme::BORDER))
        .child(
            div()
                .flex()
                .gap_2()
                .text_xs()
                .text_color(rgb(if to_you { theme::WARNING } else { MUTED }))
                .child(format!("#{}  {} → {}", m.id, label(&m.from), label(&m.to)))
                .when(count > 1, |d| d.child(format!("×{count}"))),
        )
        .child(div().child(plan::one_line(&m.body, 400)))
}
