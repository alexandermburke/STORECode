//! Orchestrate uses tab state and relay updates for the team and agent views.
use super::*;
use gpui_kit::component::input::{IndentInline, TextareaState};
use store_code_agents::orchestrate::{self as plan, Agent, Group, Row, REVIEWER};
use store_code_agents::outlook::{self, Phase};
use store_code_agents::relay::{CheckOutcome, StepState};

const MUTED: u32 = theme::TEXT_MUTED;

/// Wrap the answer and keep the original text available to copy.
/// `lines` caps its height. `None` shows the whole message.
pub(super) fn message_text(place: &str, message: &Message, lines: Option<usize>) -> Div {
    let text = message.body.clone();
    let shown = store_code_agents::shared_images::readable(&text);
    let media = media_row(place, message);
    div()
        .flex()
        .items_start()
        .min_w_0()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(VerticalPane::message(place, message.id, shown, lines))
                .children(media),
        )
        .when(message.from != REVIEWER, |d| {
            d.child(CopyControl {
                id: ElementId::Name(format!("copy-{place}-{}", message.id).into()),
                text,
            })
        })
}

/// How long the check shows after a copy.
const COPIED: std::time::Duration = std::time::Duration::from_millis(1500);

/// Small copy control. Shows a check for a moment after copying.
#[derive(IntoElement)]
struct CopyControl {
    id: ElementId,
    /// Original message text, copied in full.
    text: String,
}

/// Copies so far and when the last one happened.
#[derive(Default, Clone, Copy)]
struct Copied {
    count: u32,
    at: Option<std::time::Instant>,
}

impl Copied {
    fn showing(&self, now: std::time::Instant) -> bool {
        self.at
            .is_some_and(|at| now.saturating_duration_since(at) < COPIED)
    }
}

impl RenderOnce for CopyControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::NamedChild(self.id.clone().into(), "copied".into());
        let state = window.use_keyed_state(key, cx, |_, _| Copied::default());
        let now = *state.read(cx);
        let copied = now.showing(std::time::Instant::now());
        let icon = div().flex().items_center().justify_center().child(
            crate::controls::glyph(if copied {
                IconName::Check
            } else {
                IconName::Copy
            })
            .size(px(14.)),
        );
        let icon = if copied && !cx.reduce_motion() {
            icon.with_animation(
                ElementId::NamedChild(
                    self.id.clone().into(),
                    format!("check-{}", now.count).into(),
                ),
                Animation::new(crate::motion::PANEL).with_easing(crate::motion::ease_out),
                |d, t| d.opacity(t),
            )
            .into_any_element()
        } else {
            icon.into_any_element()
        };
        let label = if copied {
            "Copied"
        } else {
            "Copy full message"
        };
        let text = self.text;
        crate::motion::hover(self.id)
            .tint(0xffffff, 0.08)
            .aria_label(label)
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .text_color(rgb(if copied { theme::SUCCESS } else { MUTED }))
            .cursor_pointer()
            .child(icon)
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                let count = state.update(cx, |s, cx| {
                    s.count = s.count.wrapping_add(1);
                    s.at = Some(std::time::Instant::now());
                    cx.notify();
                    s.count
                });
                // Redraw once the check expires. A newer copy keeps its own timer.
                let state = state.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED).await;
                    state.update(cx, |s, cx| {
                        if s.count == count {
                            cx.notify();
                        }
                    });
                })
                .detach();
            })
    }
}

/// Screenshots and recordings an agent named, shown under its message.
/// Click one to open it in the default app.
fn media_row(place: &str, message: &Message) -> Option<Div> {
    use store_code_agents::shared_images as shared;
    if message.from == REVIEWER {
        return None;
    }
    let images = shared::image_paths(&message.body);
    let videos = shared::video_paths(&message.body);
    if images.is_empty() && videos.is_empty() {
        return None;
    }
    let mut row = div().flex().flex_wrap().gap_2().pt_1();
    let open = |path: &str| {
        let path = std::path::PathBuf::from(path);
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| cx.open_with_system(&path)
    };
    for (i, path) in images.iter().enumerate() {
        let name = shared::file_name(path).to_owned();
        row = row.child(
            div()
                .id(ElementId::Name(
                    format!("image-{place}-{}-{i}", message.id).into(),
                ))
                .cursor_pointer()
                .rounded(px(8.))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::EDITOR))
                .tooltip({
                    let tip = format!("Open {name}");
                    move |w, cx| Tooltip::new(tip.clone()).build(w, cx)
                })
                .on_click(open(path))
                .child(
                    img(std::path::PathBuf::from(path))
                        .max_w(px(360.))
                        .max_h(px(240.))
                        .min_w(px(96.))
                        .min_h(px(64.))
                        .with_fallback(move || {
                            div()
                                .p_3()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(format!("{name} is gone from this computer"))
                                .into_any_element()
                        }),
                ),
        );
    }
    for (i, path) in videos.iter().enumerate() {
        let name = shared::label(&message.body, path)
            .unwrap_or_else(|| shared::file_name(path))
            .to_owned();
        row = row.child(
            crate::motion::hover(ElementId::Name(
                format!("video-{place}-{}-{i}", message.id).into(),
            ))
            .cursor_pointer()
            .w(px(240.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::EDITOR))
            .tooltip({
                let tip = path.clone();
                move |w, cx| Tooltip::new(tip.clone()).build(w, cx)
            })
            .on_click(open(path))
            .child(
                div()
                    .h(px(120.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(theme::SURFACE))
                    .child(
                        div()
                            .size(px(44.))
                            .rounded(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(theme::ACCENT))
                            .child(
                                gpui_kit::component::Icon::new(IconName::Play)
                                    .text_color(rgb(theme::TEXT)),
                            ),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().text_sm().truncate().child(name))
                    .child(muted("Video · opens in your player")),
            ),
        );
    }
    Some(row)
}

/// Who one of your messages went to. `team` is the team size, or 0 in a one-agent chat.
fn sent_to(to: &[&str], team: usize) -> String {
    match to {
        _ if team == 0 => "You".into(),
        _ if team > 1 && to.len() == team => "You → Team".into(),
        names => format!("You → {}", names.join(", ")),
    }
}

/// A chat thread: your messages on the right, replies on the left, oldest first.
/// `reply` lists agents you can answer from here.
pub(super) fn chat_thread(
    place: &str,
    turns: &[plan::Turn],
    lead: Option<&str>,
    team: usize,
    lines: Option<usize>,
    reply: &dyn Fn(&str) -> bool,
    cx: &mut Context<Workspace>,
) -> Div {
    let mut thread = div().flex().flex_col().gap_4().min_w_0();
    for turn in turns {
        let m = turn.message;
        let mine = turn.mine();
        let who = if mine {
            sent_to(&turn.to, team)
        } else if lead == Some(m.from.as_str()) {
            format!("{} · Lead", m.from)
        } else {
            m.from.clone()
        };
        let name = m.from.clone();
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if mine { MUTED } else { theme::TEXT }))
                    .child(who),
            )
            .when_some(m.time_label(), |d, time| d.child(muted(time)))
            .when(!mine && reply(&m.from), |d| {
                d.child(
                    crate::motion::hover(ElementId::Name(
                        format!("answer-{place}-{}", m.id).into(),
                    ))
                    .cursor_pointer()
                    .px_2()
                    .rounded_md()
                    .text_color(rgb(theme::ACCENT))
                    .child("Reply")
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.select_agent(Some(name.clone()), w, cx);
                    })),
                )
            });
        let bubble = div()
            .max_w(relative(0.86))
            .min_w_0()
            .px_3()
            .py_2()
            .rounded(px(12.))
            .bg(rgb(if mine {
                theme::SELECTION
            } else {
                theme::SURFACE
            }))
            .child(message_text(place, m, lines));
        thread = thread.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .map(|d| if mine { d.items_end() } else { d.items_start() })
                .child(header)
                .child(bubble),
        );
    }
    thread
}

fn reply_completion<'a>(hint: Option<&'a str>, draft: &str, sending: bool) -> Option<&'a str> {
    hint.filter(|_| draft.is_empty() && !sending)
}

fn group_color(group: Group) -> u32 {
    match group {
        Group::NeedsYou | Group::Blocked => theme::WARNING,
        Group::ReadyForReview => theme::ACCENT,
        Group::Working => theme::SUCCESS,
        Group::Exited => theme::TEXT_FAINT,
    }
}

pub(super) fn dot(group: Group) -> Div {
    div()
        .flex_none()
        .size(px(8.))
        .rounded(px(4.))
        .bg(rgb(group_color(group)))
}

/// Text the reviewer can highlight and copy. Links in it open on click.
pub(super) fn selectable(id: String, text: impl Into<SharedString>) -> AnyElement {
    crate::link_text::linked(ElementId::Name(id.into()), text.into())
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_xs().text_color(rgb(MUTED)).child(text.into())
}

/// Section title with an optional note.
fn section(title: &'static str, note: Option<String>, body: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .when_some(note, |d, note| d.child(muted(note))),
        )
        .child(body)
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::EDITOR))
        .overflow_hidden()
}

fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

fn provider(row: &Row) -> &'static str {
    if row.provider == "codex" {
        "Codex"
    } else {
        "Claude"
    }
}

/// Show only the most urgent badge.
fn badge(row: &Row) -> Option<(String, u32)> {
    if row.unread > 0 {
        Some((format!("{} unread", row.unread), theme::ACCENT))
    } else if row.failing_checks() > 0 {
        Some((format!("{} failing", row.failing_checks()), theme::DANGER))
    } else {
        row.progress()
            .map(|(done, total)| (format!("{done}/{total} steps"), MUTED))
    }
}

/// Cap the file list so one agent can't fill the page.
fn path_list(items: &[String], max: usize) -> Div {
    let mut list = div().flex().flex_col().gap_1().min_w_0();
    for item in items.iter().take(max) {
        list = list.child(
            div()
                .text_xs()
                .font_family(theme::MONO_FONT)
                .truncate()
                .child(item.clone()),
        );
    }
    if items.len() > max {
        list = list.child(muted(format!("and {} more", items.len() - max)));
    }
    list
}

impl Workspace {
    pub(super) fn agent_rows(&self) -> Vec<Row> {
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

    /// Scenes for the current view.
    pub fn shots(&self) -> Vec<store_code_agents::scene::Shot> {
        let selected = self.current().dock.agent.as_deref();
        store_code_agents::scene::shots(&self.agent_rows(), selected)
    }

    fn team_lead(&self) -> Option<&str> {
        let team = self.current().dock.team.running.as_ref()?;
        team.members.first().map(String::as_str)
    }

    /// Count open questions and blockers.
    pub fn needs_you(&self) -> usize {
        self.agent_rows()
            .iter()
            .filter(|r| r.group.needs_attention())
            .count()
    }

    pub fn set_orchestrate(&mut self, on: bool, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        d.orchestrate = on;
        d.stop_confirm = false;
        cx.notify();
    }

    fn select_agent(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let d = &mut self.projects[self.active].dock;
        d.stop_confirm = false;
        d.reply_notice = None;
        if let Some(name) = &name {
            if let Some(message) = plan::latest_to_reviewer(name, &d.snapshot.messages) {
                d.agent_seen.insert(name.clone(), message.id);
            }
            if d.agent.as_ref() != Some(name) {
                if d.reply_sending {
                    d.reply_images.sent();
                } else {
                    d.reply_images.pending.clear();
                }
                d.reply_ghost = None;
                d.reply = Some(cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 8)
                        .placeholder("Write a reply")
                }));
            }
            // Keep the Team panel open beside a member's details. Leave full
            // screen so the details stay visible.
            let member = d
                .team
                .running
                .as_ref()
                .is_some_and(|run| run.members.contains(name));
            if member && d.open && d.team.visible {
                d.full = false;
            }
            if let Some(input) = &d.reply {
                window.focus(&input.focus_handle(cx), cx);
            }
        }
        if d.agent != name {
            d.detail = Default::default();
        }
        d.agent = name;
        cx.notify();
    }

    pub(super) fn refresh_reply_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = &self.current().dock;
        let Some(name) = dock.agent.as_deref().filter(|_| dock.orchestrate) else {
            return;
        };
        let Some(input) = dock.reply.clone() else {
            return;
        };
        let hint = self
            .agent_rows()
            .iter()
            .find(|r| r.name == name)
            .and_then(|row| row.suggested_reply(&dock.snapshot.messages));
        if hint == dock.reply_ghost {
            return;
        }
        self.projects[self.active].dock.reply_ghost = hint.clone();
        input.update(cx, |state, cx| {
            state.set_placeholder(hint.unwrap_or_else(|| "Write a reply".into()), window, cx);
        });
    }

    fn complete_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let d = &self.current().dock;
        let Some(input) = &d.reply else { return };
        if let Some(text) = reply_completion(
            d.reply_ghost.as_deref(),
            &input.read(cx).value(),
            d.reply_sending,
        ) {
            cx.stop_propagation();
            Self::fill_suggestion(input, text.to_owned(), window, cx);
        }
    }

    /// Send the reply to this agent.
    fn send_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let d = &mut self.projects[index].dock;
        let (Some(name), Some(input)) = (d.agent.clone(), d.reply.clone()) else {
            return;
        };
        let body = d.reply_images.text(&input.read(cx).value());
        if body.is_empty() || d.reply_sending || d.reply_images.loading.is_some() {
            return;
        }
        d.reply_sending = true;
        d.reply_notice = None;
        let relay = d.relay.clone();
        let to = name.clone();
        let job = cx.background_spawn(async move {
            match relay.get() {
                Some(Ok(relay)) => relay
                    .send_review_each(std::slice::from_ref(&to), &body)
                    .map_err(|e| e.to_string()),
                _ => Err("Relay unavailable".to_owned()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let d = &mut this.projects[index].dock;
                d.reply_sending = false;
                if d.reply.as_ref() != Some(&input) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(()) => {
                        d.reply_images.sent();
                        d.reply_notice = Some(format!("Sent to {name}’s inbox."));
                        d.reply_ghost = None;
                        d.reply = Some(cx.new(|cx| {
                            TextareaState::new(window, cx)
                                .auto_grow(2, 8)
                                .placeholder("Write a reply")
                        }));
                    }
                    Err(e) => d.reply_notice = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Put the cursor in the message box on screen: the Team panel first,
    /// then the reply box of the agent open in Orchestrate.
    pub fn focus_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let d = &self.projects[self.active].dock;
        let team = d.team.goal.clone().filter(|_| d.open && d.team.visible);
        let reply = d.reply.clone().filter(|_| {
            d.orchestrate
                && d.agent
                    .as_ref()
                    .is_some_and(|name| d.tabs.iter().any(|tab| &tab.name == name && !tab.exited))
        });
        if let Some(input) = message_box(team, reply) {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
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

    /// Click twice to stop the agent. Keep its files.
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

    /// Group agents by urgency.
    pub fn orchestrate_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let rows = self.agent_rows();
        let mut list = div().pb_2();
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
                .on_click(cx.listener(|this, _, w, cx| this.select_agent(None, w, cx))),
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
                                .child(dot(row.group))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(row.name.clone()),
                                )
                                .when_some(badge(row), |r, (text, color)| {
                                    r.child(div().text_xs().text_color(rgb(color)).child(text))
                                }),
                        )
                        .child(
                            div()
                                .pl(px(16.))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .truncate()
                                .child(row.headline()),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.select_agent(Some(name.clone()), w, cx)
                        })),
                );
            }
        }
        VerticalPane::new(("agents", self.active), list).into_any_element()
    }

    /// Show the team or one agent. Width excludes the sidebar.
    pub fn orchestrate_view(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let rows = self.agent_rows();
        let selected = d
            .agent
            .as_ref()
            .and_then(|name| rows.iter().find(|r| &r.name == name));
        // Agent details pin their composer, so they scroll inside. No lotus behind them.
        if let Some(row) = selected {
            return div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.agent_detail(row, width, cx))
                .into_any_element();
        }
        let body = self.team_overview(&rows, cx);
        let key = format!(
            "orchestrate-{}-{}",
            self.active,
            d.agent.as_deref().unwrap_or_default()
        );
        let (tick, stage) = if cx.reduce_motion() {
            let still = crate::sketch::Stage::still(&self.shots());
            (crate::lotus::STILL, still)
        } else {
            (self.lotus_tick, self.stage.clone())
        };
        use crate::lotus::{Place, ART_WIDTH, TEXT_WIDTH};
        let place = if rows.is_empty() {
            Place::Alone
        } else if width >= TEXT_WIDTH + ART_WIDTH {
            Place::Beside
        } else {
            Place::Behind
        };
        let lotus = self.settings.lotus;
        let text = if lotus {
            crate::lotus::text_width(place, width)
        } else {
            width
        };
        // Leave the page padding out of the text width.
        let page = div()
            .px_6()
            .py_5()
            .text_sm()
            .child(body.max_w(px((text - 48.).max(0.))));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(lotus, |d| {
                d.child(crate::lotus::backdrop(tick, &stage, place, text))
            })
            .child(VerticalPane::new(ElementId::Name(key.into()), page))
            .into_any_element()
    }

    /// Show urgent agents first, then flag issues.
    fn team_overview(&self, rows: &[Row], cx: &mut Context<Self>) -> Div {
        let d = &self.current().dock;
        let mut view = div().flex().flex_col().gap_6().child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(title("Team overview")),
        );
        if rows.is_empty() {
            return view.child(
                card()
                    .p_4()
                    .gap_1()
                    .child(div().font_weight(FontWeight::MEDIUM).child("No agents yet"))
                    .child(div().text_color(rgb(MUTED)).child(
                        "Start Codex or Claude from the panel below, or open Team to give one goal to a lead and workers.",
                    )),
            );
        }
        view = view.children(self.outlook_card(rows));
        view = view.children(self.team_replies(cx));
        view = view.children(self.final_update(rows, cx));
        let mut agents = card();
        for (i, row) in rows.iter().enumerate() {
            agents = agents.child(self.agent_line(row, i > 0, cx));
        }
        view = view.child(section("Agents", None, agents));

        let changes = &self.current().changes;
        let paths: Vec<String> = changes.files().iter().map(|f| f.path.clone()).collect();
        let owned = plan::ownership(&d.snapshot.statuses, &paths);
        if !owned.shared.is_empty() {
            let items: Vec<String> = owned
                .shared
                .iter()
                .map(|(file, who)| format!("{file}  ({})", who.join(", ")))
                .collect();
            view = view.child(section(
                "Overlapping files",
                Some("Claimed by more than one agent".into()),
                path_list(&items, 8),
            ));
        }
        if !owned.unclaimed.is_empty() {
            view = view.child(section(
                "Unclaimed changes",
                Some("Changed, but no agent lists them".into()),
                path_list(&owned.unclaimed, 5),
            ));
        }
        let recent = latest(&d.snapshot.messages, 5);
        if !recent.is_empty() {
            let members = d.team.running.as_ref().map(|run| run.members.as_slice());
            let mut feed = div().flex().flex_col().gap_1().min_w_0();
            for (m, to) in recent {
                let route = if to.len() > 1 {
                    muted(format!("you → {}", recipients(&to, members)))
                } else {
                    route(m, 1)
                };
                feed = feed.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(route.flex_none().w(px(170.)).truncate())
                        .when_some(m.time_label(), |row, time| {
                            row.child(muted(time).flex_none())
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(plan::one_line(&m.body, 200)),
                        ),
                );
            }
            view = view.child(section("Latest messages", None, feed));
        }
        view
    }

    /// The recent team conversation, as a chat thread. The Team panel shows
    /// the same thread, so only show it here while that panel is closed.
    fn team_replies(&self, cx: &mut Context<Self>) -> Option<Div> {
        let d = &self.current().dock;
        if d.open && d.team.visible {
            return None;
        }
        let run = d.team.running.as_ref()?;
        let lead = run.members.first().map_or("", String::as_str);
        let goal = plan::goal_message(&run.goal, lead, run.after, &d.snapshot.messages);
        let turns = plan::with_goal(
            plan::chat(
                &d.snapshot.messages,
                |name| run.members.iter().any(|m| m == name),
                run.after,
                12,
            ),
            &goal,
            &run.members,
        );
        if turns.is_empty() {
            return None;
        }
        let live = |name: &str| d.tabs.iter().any(|tab| tab.name == name && !tab.exited);
        let thread = chat_thread(
            "overview",
            &turns,
            run.members.first().map(String::as_str),
            run.members.len(),
            None,
            &live,
            cx,
        );
        Some(section(
            "Team conversation",
            Some("Your messages and replies to you".into()),
            card().p_4().bg(rgb(theme::EDITOR)).child(thread),
        ))
    }

    /// Show the full update once the team finishes.
    fn final_update(&self, rows: &[Row], cx: &mut Context<Self>) -> Option<Div> {
        let d = &self.current().dock;
        let look = outlook::outlook(rows, &d.paces, std::time::Instant::now())?;
        if look.phase != Phase::Finished {
            return None;
        }
        let update = plan::final_update(rows, &d.snapshot.messages)?;
        let mut body = card().p_4().gap_4().bg(rgb(theme::SURFACE));
        for (name, text) in update.notes {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(muted(name.clone()))
                    .child(selectable(format!("note-{name}"), text)),
            );
        }
        if !update.reports.is_empty() {
            body = body.child(
                div().flex().child(
                    button(
                        if d.show_reports {
                            "Hide individual reports"
                        } else {
                            "Show individual reports"
                        },
                        false,
                    )
                    .text_color(rgb(theme::ACCENT))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let d = &mut this.projects[this.active].dock;
                        d.show_reports = !d.show_reports;
                        cx.notify();
                    })),
                ),
            );
            if d.show_reports {
                for (name, text) in update.reports {
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(muted(name.clone()))
                            .child(selectable(format!("report-{name}"), text)),
                    );
                }
            }
        }
        if !update.failing.is_empty() {
            let mut list = div().flex().flex_col().gap_2().child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::DANGER))
                    .child("Failing checks"),
            );
            for (name, check, detail) in update.failing {
                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().font_family(theme::MONO_FONT).child(check))
                        .child(muted(match detail {
                            Some(detail) => format!("{name}: {detail}"),
                            None => format!("{name} gave no reason"),
                        })),
                );
            }
            body = body.child(list);
        }
        Some(section(
            "Final update",
            Some("Reported by the agents".into()),
            body,
        ))
    }

    /// Use the team goal, then the first assignment, then Review notes.
    fn working_toward(&self, rows: &[Row]) -> Option<String> {
        let d = &self.current().dock;
        let goal = self.goal();
        if d.team.running.is_none() {
            let assigned = rows
                .iter()
                .filter(|r| r.running)
                .find_map(|r| plan::assignment(&r.name, None, &d.snapshot.messages));
            if let Some(m) = assigned {
                return Some(m.body.clone());
            }
        }
        (!goal.is_empty()).then(|| goal.to_owned())
    }

    fn last_update(&self, rows: &[Row]) -> Option<String> {
        let dock = &self.current().dock;
        rows.iter()
            .filter_map(|r| dock.last_active.get(&r.name))
            .max()
            .map(|at| format!("Last update {}", plan::ago(at.elapsed())))
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn phone_outlook(&self) -> Option<serde_json::Value> {
        use serde_json::json;
        let rows = self.agent_rows();
        let look = outlook::outlook(&rows, &self.current().dock.paces, std::time::Instant::now())?;
        let now: Vec<_> = look
            .now
            .iter()
            .map(|(name, task)| json!({"name":name,"task":task}))
            .collect();
        let phase = match look.phase {
            Phase::Working => "working",
            Phase::Waiting => "waiting",
            Phase::Finished => "finished",
            Phase::Stopped => "stopped",
        };
        let update = (look.phase == Phase::Finished)
            .then(|| plan::final_update(&rows, &self.current().dock.snapshot.messages))
            .flatten()
            .map(|update| {
                let notes: Vec<_> = update
                    .notes
                    .iter()
                    .map(|(name, text)| json!({"name":name,"text":text}))
                    .collect();
                let failing: Vec<_> = update
                    .failing
                    .iter()
                    .map(|(name, check, detail)| json!({"name":name,"check":check,"detail":detail}))
                    .collect();
                json!({"notes":notes,"failing":failing})
            });
        Some(json!({
            "result":update, "headline":look.headline, "eta":look.eta, "phase":phase,
            "progress":look.steps.map(|(done,total)| json!({"done":done, "total":total})),
            "goal":self.working_toward(&rows), "updated":self.last_update(&rows),
            "now":now, "more":look.more,
        }))
    }

    /// Team goal, current work and time left.
    fn outlook_card(&self, rows: &[Row]) -> Option<Div> {
        let d = &self.current().dock;
        let look = outlook::outlook(rows, &d.paces, std::time::Instant::now())?;
        let color = match look.phase {
            Phase::Waiting => theme::WARNING,
            Phase::Working => theme::SUCCESS,
            Phase::Finished => theme::ACCENT,
            Phase::Stopped => theme::TEXT_FAINT,
        };
        let updated = self.last_update(rows);
        let fact = |label: &'static str, body: Div| {
            div()
                .flex()
                .gap_3()
                .child(muted(label).flex_none().w(px(112.)).pt(px(2.)))
                .child(body.flex_1().min_w_0())
        };
        let mut view = card().p_4().gap_3().bg(rgb(theme::SURFACE)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .size(px(8.))
                                .rounded(px(4.))
                                .bg(rgb(color)),
                        )
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(look.headline)),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child(look.eta)),
        );
        if let Some((done, total)) = look.steps {
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(rgb(theme::SELECTION))
                            .child(
                                div()
                                    .h_full()
                                    .rounded(px(2.))
                                    .bg(rgb(color))
                                    .w(relative(done as f32 / total as f32)),
                            ),
                    )
                    .child(muted(format!("{done} of {total} steps")).flex_none()),
            );
        }
        if let Some(goal) = self.working_toward(rows) {
            view = view.child(fact(
                "Working toward",
                div().child(selectable("goal".into(), goal)),
            ));
        }
        if !look.now.is_empty() {
            let mut list = div().flex().flex_col().gap_1();
            for (name, text) in look.now {
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().flex_none().text_color(rgb(MUTED)).child(name.clone()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .line_clamp(3)
                                .child(selectable(format!("now-{name}"), text)),
                        ),
                );
            }
            if look.more > 0 {
                list = list.child(muted(format!("and {} more", look.more)));
            }
            view = view.child(fact("Right now", list));
        }
        Some(view.children(updated.map(muted)))
    }

    /// Agent, current update and progress.
    fn agent_line(&self, row: &Row, divided: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let name = row.name.clone();
        let active = self.current().dock.last_active.get(&row.name);
        let role = format!("{}{}", provider(row), if row.lead { " · Lead" } else { "" });
        crate::motion::hover(ElementId::Name(format!("line-{name}").into()))
            .tint(0xffffff, 0.04)
            .radius(px(0.))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .cursor_pointer()
            .when(divided, |d| d.border_t_1().border_color(rgb(theme::BORDER)))
            .child(dot(row.group))
            .child(
                div()
                    .flex_none()
                    .w(px(120.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.name.clone()),
                    )
                    .child(muted(role)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_clamp(4)
                    .when(row.group.needs_attention(), |d| {
                        d.text_color(rgb(theme::WARNING))
                    })
                    .child(row.headline()),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(120.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .text_xs()
                    .child(
                        div()
                            .text_color(rgb(group_color(row.group)))
                            .child(row.group.label()),
                    )
                    .child(match (badge(row), active) {
                        (Some((text, color)), _) => div().text_color(rgb(color)).child(text),
                        (None, Some(at)) => muted(plan::ago(at.elapsed())),
                        (None, None) => div(),
                    }),
            )
            .on_click(
                cx.listener(move |this, _, w, cx| this.select_agent(Some(name.clone()), w, cx)),
            )
    }

    /// Header and question stay in place. The composer stays pinned under the
    /// conversation. Wide views show progress beside it; narrow views switch.
    fn agent_detail(&self, row: &Row, width: f32, cx: &mut Context<Self>) -> Div {
        let d = &self.current().dock;
        let wide = width - 48. >= WIDE_DETAIL;
        let mut top = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .pb_3()
            .child(self.agent_header(row, cx));
        if let Some(reason) = row.attention() {
            top = top.child(
                card()
                    .p_4()
                    .gap_1()
                    .border_color(rgb(theme::WARNING_BORDER))
                    .bg(rgb(theme::WARNING_BG))
                    .child(div().text_xs().text_color(rgb(theme::WARNING)).child(
                        if row.group == Group::Blocked {
                            "Blocked · No question reported"
                        } else {
                            "Question for you"
                        },
                    ))
                    .child(
                        div()
                            .id(ElementId::Name(
                                format!("question-{}-{}", self.active, row.name).into(),
                            ))
                            .max_h(px(96.))
                            .overflow_y_scroll()
                            .child(selectable(
                                format!("reason-{}", row.name),
                                reason.to_owned(),
                            )),
                    ),
            );
        }
        if !wide {
            let mut switch = crate::view::segment();
            for (label, progress) in [("Conversation", false), ("Progress", true)] {
                switch = switch.child(
                    crate::view::segment_button(label, d.detail.progress == progress).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.projects[this.active].dock.detail.progress = progress;
                            cx.notify();
                        }),
                    ),
                );
            }
            top = top.child(div().flex().child(switch));
        }
        let pane = |kind: &str| {
            ElementId::Name(format!("detail-{kind}-{}-{}", self.active, row.name).into())
        };
        let mut body = div().flex().flex_1().min_h_0().min_w_0().gap_6();
        let mut main = div().flex().flex_col().flex_1().min_w_0().min_h_0();
        main = if !wide && d.detail.progress {
            main.child(VerticalPane::new(pane("progress"), self.progress(row, cx)))
        } else {
            main.child(VerticalPane::new(pane("chat"), self.conversation(row, cx)).follow_end())
        };
        body = body.child(main.children(self.composer(row, cx)));
        if wide {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(PROGRESS_WIDTH))
                    .min_h_0()
                    .child(VerticalPane::new(pane("progress"), self.progress(row, cx))),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px_6()
            .py_5()
            .text_sm()
            .child(top)
            .child(body)
    }

    /// One line of facts and actions, then what the agent is doing.
    fn agent_header(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let d = &self.current().dock;
        let open = row.name.clone();
        let stop = row.name.clone();
        let mut facts = vec![row.group.label().to_owned(), provider(row).to_owned()];
        if row.lead {
            facts.push("Lead".into());
        }
        if let Some(at) = d.last_active.get(&row.name) {
            facts.push(format!("Active {}", plan::ago(at.elapsed())));
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        icon_button("back-overview", IconName::ArrowLeft, "Back to all agents")
                            .text_color(rgb(MUTED))
                            .on_click(cx.listener(|this, _, w, cx| this.select_agent(None, w, cx))),
                    )
                    .child(dot(row.group))
                    .child(title(row.name.clone()).flex_none())
                    .child(muted(facts.join(" · ")).flex_1().min_w_0().truncate())
                    .child(
                        button("Open terminal", false)
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_agent_terminal(&open, w, cx)
                            })),
                    )
                    .when(row.running, |bar| {
                        bar.child(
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
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.stop_agent(&stop, w, cx)),
                            ),
                        )
                    }),
            )
            .when_some(row.status.as_ref(), |d, status| {
                d.when(row.group != Group::Blocked, |d| {
                    d.child(
                        div()
                            .pl(px(36.))
                            .line_clamp(2)
                            .child(status.activity.clone()),
                    )
                })
            })
    }

    fn reply_box(&self, input: &Entity<TextareaState>, cx: &mut Context<Self>) -> Div {
        let fields = self.reply_fields(input, cx);
        let zone = div().id("reply-drop").rounded_md().child(fields);
        div().child(self.drop_images(Target::Reply, zone, cx))
    }

    fn reply_fields(&self, input: &Entity<TextareaState>, cx: &mut Context<Self>) -> Div {
        let d = &self.current().dock;
        // Reading the draft here redraws the view as you type.
        let sendable = !d.reply_sending
            && d.reply_images.loading.is_none()
            && (!d.reply_images.pending.is_empty() || !input.read(cx).value().trim().is_empty());
        let notice = d.reply_notice.clone().or_else(|| {
            d.reply_ghost
                .as_ref()
                .map(|_| "Tab to fill the suggested reply. Edit before sending.".to_owned())
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .capture_action(cx.listener(|this, _: &IndentInline, w, cx| this.complete_reply(w, cx)))
            .when(
                !d.reply_images.pending.is_empty() || d.reply_images.loading.is_some(),
                |d| d.child(self.previews(Target::Reply, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .capture_action(cx.listener(
                        |this, _: &gpui_kit::component::input::Paste, _, cx| {
                            this.paste_image(Target::Reply, cx)
                        },
                    ))
                    .child(self.image_button(Target::Reply, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            // Enter sends, like the team composer. Shift+Enter adds a line.
                            .capture_action(cx.listener(
                                |this, key: &gpui_kit::component::input::Enter, w, cx| {
                                    if !key.shift {
                                        cx.stop_propagation();
                                        this.send_reply(w, cx);
                                    }
                                },
                            ))
                            .child(
                                gpui_kit::component::input::Textarea::new(input)
                                    .disabled(d.reply_sending),
                            ),
                    )
                    .child(
                        super::send_button("reply-send", "Send reply".to_owned(), sendable)
                            .when(sendable, |b| {
                                b.on_click(cx.listener(|this, _, w, cx| this.send_reply(w, cx)))
                            }),
                    ),
            )
            .when_some(notice, |d, notice| d.child(muted(notice)))
    }

    /// The assignment, then you and this agent like a chat app. Older turns wait
    /// behind Show earlier.
    fn conversation(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        const SHOWN: usize = 40;
        let d = &self.current().dock;
        // Skip the team setup prompt for team members.
        let after = d
            .team
            .running
            .as_ref()
            .filter(|run| run.members.contains(&row.name))
            .map_or(0, |run| run.after);
        let turns = plan::chat(&d.snapshot.messages, |n| n == row.name, after, SHOWN);
        let mut body = div().flex().flex_col().gap_4().pr_4().min_w_0();
        let assignment = plan::assignment(&row.name, self.team_lead(), &d.snapshot.messages)
            .filter(|m| !turns.iter().any(|t| t.message.id == m.id));
        if let Some(m) = assignment {
            let from = if m.from == REVIEWER {
                "From you".to_owned()
            } else {
                format!("From {}", m.from)
            };
            let open = d.detail.assignment;
            let shown = store_code_agents::shared_images::readable(&m.body);
            let first = shown
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or_default()
                .to_owned();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pb_3()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        disclosure(
                            "assignment",
                            open,
                            cx.listener(|this, _, _, cx| {
                                let detail = &mut this.projects[this.active].dock.detail;
                                detail.assignment = !detail.assignment;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT))
                                .child("Assignment"),
                        )
                        .child(muted(from))
                        .when_some(m.time_label(), |d, time| d.child(muted(time))),
                    )
                    .map(|d| {
                        if open {
                            d.child(message_text("assignment", m, Some(PREVIEW_LINES)))
                        } else {
                            d.child(
                                div()
                                    .pl(px(22.))
                                    .text_color(rgb(MUTED))
                                    .truncate()
                                    .child(first),
                            )
                        }
                    }),
            );
        }
        let start = first_shown(turns.len(), d.detail.earlier);
        if start > 0 {
            body = body.child(
                div().flex().justify_center().child(
                    crate::motion::hover("show-earlier")
                        .cursor_pointer()
                        .px_2()
                        .rounded_md()
                        .text_xs()
                        .text_color(rgb(theme::ACCENT))
                        .child(format!("Show {start} earlier"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.projects[this.active].dock.detail.earlier = true;
                            cx.notify();
                        })),
                ),
            );
        }
        if turns.is_empty() {
            body.child(muted(if row.running {
                "No messages yet. Send one below."
            } else {
                "No messages with you."
            }))
        } else {
            body.child(chat_thread(
                "detail",
                &turns[start..],
                None,
                0,
                Some(PREVIEW_LINES),
                &|_| false,
                cx,
            ))
        }
    }

    /// Reply box pinned under the conversation while the agent runs.
    fn composer(&self, row: &Row, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let d = &self.current().dock;
        let input = d.reply.as_ref().filter(|_| row.running)?;
        Some(
            div()
                .id(("agent-composer", self.active))
                .max_h(relative(0.6))
                .overflow_y_scroll()
                .flex_none()
                .pt_3()
                .border_t_1()
                .border_color(rgb(theme::BORDER))
                .child(self.reply_box(input, cx)),
        )
    }

    /// Final update, warnings, plan, checks, files and agent traffic.
    fn progress(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let mut view = div().flex().flex_col().gap_5().pr_4().min_w_0();
        if let Some(summary) = row.status.as_ref().and_then(|s| s.summary.as_ref()) {
            view = view.child(section(
                "Final update",
                Some("Reported by the agent".into()),
                card()
                    .p_4()
                    .bg(rgb(theme::SURFACE))
                    .child(selectable(format!("summary-{}", row.name), summary.clone())),
            ));
        }
        let concerns = self.agent_concerns(row);
        if !concerns.is_empty() {
            let mut list = div().flex().flex_col().gap_1();
            for concern in concerns {
                list = list.child(div().text_color(rgb(theme::WARNING)).child(concern));
            }
            view = view.child(section("Worth checking", None, list));
        }
        view.child(self.report(row, cx))
            .child(self.agent_traffic(row, cx))
    }

    /// Messages between this agent and other agents, collapsed to a count.
    fn agent_traffic(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        const SHOWN: usize = 12;
        let d = &self.current().dock;
        let mut feed = plan::activity(&row.name, &d.snapshot.messages, SHOWN * 3);
        feed.retain(|(m, _)| m.from != REVIEWER && m.to != REVIEWER);
        if feed.is_empty() {
            return section(
                "With other agents",
                None,
                muted("No messages with other agents."),
            );
        }
        let more = feed.len() > SHOWN;
        feed.truncate(SHOWN);
        let open = d.detail.traffic;
        let count = if more {
            format!("{SHOWN}+")
        } else {
            feed.len().to_string()
        };
        let mut body = div().flex().flex_col().gap_3().min_w_0().child(
            disclosure(
                "traffic",
                open,
                cx.listener(|this, _, _, cx| {
                    let detail = &mut this.projects[this.active].dock.detail;
                    detail.traffic = !detail.traffic;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("With other agents"),
            )
            .child(muted(count)),
        );
        if !open {
            return body;
        }
        for (m, count) in feed {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(route(m, count))
                            .when_some(m.time_label(), |row, time| row.child(muted(time))),
                    )
                    .child(message_text("history", m, Some(PREVIEW_LINES))),
            );
        }
        if more {
            body = body.child(muted(
                "Older messages are under Project messages in the panel below.",
            ));
        }
        body
    }

    /// Flag issues in the agent's report.
    fn agent_concerns(&self, row: &Row) -> Vec<String> {
        let Some(status) = &row.status else {
            return Vec::new();
        };
        let changes = &self.current().changes;
        let mut concerns = plan::concerns(status, row.running, |path| self.in_git(path));
        let paths: Vec<String> = changes.files().iter().map(|f| f.path.clone()).collect();
        for (file, owners) in plan::ownership(&self.current().dock.snapshot.statuses, &paths).shared
        {
            if owners.contains(&row.name) {
                let others: Vec<_> = owners.into_iter().filter(|o| *o != row.name).collect();
                concerns.push(format!("Also claimed by {}: {file}", others.join(", ")));
            }
        }
        concerns
    }

    fn in_git(&self, path: &str) -> bool {
        let path = path.trim_start_matches("./").replace('\\', "/");
        let changes = &self.current().changes;
        changes.files().iter().any(|f| f.path == path)
    }

    /// Reported plan, checks and files. Failures come first, passes fold away.
    fn report(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let d = &self.current().dock;
        let mut view = div().flex().flex_col().gap_5().min_w_0();
        let Some(status) = &row.status else {
            return view.child(section(
                "Plan and checks",
                None,
                muted("This agent has not reported a plan or checks yet."),
            ));
        };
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
                        .child(
                            div()
                                .flex_none()
                                .w(px(14.))
                                .text_color(rgb(color))
                                .child(mark),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(item.state == StepState::Done, |d| d.text_color(rgb(MUTED)))
                                .child(item.text.clone()),
                        ),
                );
            }
            view = view.child(section(
                "Plan",
                Some(format!("{done} of {total} done")),
                list,
            ));
        }
        let mut sorted: Vec<_> = status.checks.iter().collect();
        sorted.sort_by_key(|check| check_rank(check.outcome));
        let passed = sorted
            .iter()
            .filter(|check| check.outcome == CheckOutcome::Pass)
            .count();
        let show_passed = d.detail.passed;
        let mut checks = div().flex().flex_col().gap_1();
        if status.checks.is_empty() {
            checks = checks.child(muted("None reported."));
        }
        let shown = sorted
            .into_iter()
            .filter(|check| show_passed || check.outcome != CheckOutcome::Pass);
        for check in shown {
            let (label, color) = match check.outcome {
                CheckOutcome::Pass => ("Pass", theme::SUCCESS),
                CheckOutcome::Fail => ("Fail", theme::DANGER),
                CheckOutcome::Pending => ("Pending", theme::WARNING),
                CheckOutcome::Skipped => ("Skipped", MUTED),
            };
            checks = checks.child(
                div()
                    .flex()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex_none()
                            .w(px(52.))
                            .text_color(rgb(color))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .child(check.name.clone()),
                            )
                            .when_some(check.detail.clone(), |d, detail| d.child(muted(detail))),
                    ),
            );
        }
        if passed > 0 {
            checks = checks.child(
                disclosure(
                    "passed-checks",
                    show_passed,
                    cx.listener(|this, _, _, cx| {
                        let detail = &mut this.projects[this.active].dock.detail;
                        detail.passed = !detail.passed;
                        cx.notify();
                    }),
                )
                .text_xs()
                .text_color(rgb(theme::SUCCESS))
                .child(format!("{passed} passed")),
            );
        }
        view = view.child(section(
            "Checks",
            Some("Reported by the agent".into()),
            checks,
        ));
        if !status.files.is_empty() {
            let changed = status.files.iter().filter(|f| self.in_git(f)).count();
            view = view.child(section(
                "Files",
                Some(format!(
                    "{changed} of {} changed in Git",
                    status.files.len()
                )),
                path_list(&status.files, 10),
            ));
        }
        view
    }
}

/// Agent details split into two columns from this text width.
const WIDE_DETAIL: f32 = 880.;
/// Progress column width beside the conversation.
const PROGRESS_WIDTH: f32 = 340.;
/// Turns shown before Show earlier.
const RECENT_TURNS: usize = 10;
/// Long messages preview this many lines until expanded.
const PREVIEW_LINES: usize = 6;

/// Index of the first turn shown. Older turns wait behind Show earlier.
fn first_shown(len: usize, earlier: bool) -> usize {
    if earlier {
        0
    } else {
        len.saturating_sub(RECENT_TURNS)
    }
}

/// Failures first, passes last.
fn check_rank(outcome: CheckOutcome) -> u8 {
    match outcome {
        CheckOutcome::Fail => 0,
        CheckOutcome::Pending => 1,
        CheckOutcome::Skipped => 2,
        CheckOutcome::Pass => 3,
    }
}

/// A clickable row with a chevron that opens or closes a section.
fn disclosure(
    id: &'static str,
    open: bool,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> crate::motion::Hover {
    crate::motion::hover(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .child(
            crate::controls::glyph(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(14.))
            .text_color(rgb(MUTED)),
        )
        .on_click(toggle)
}

/// Highlight messages sent directly to you.
fn route(m: &store_code_agents::relay::Message, count: usize) -> Div {
    let label = |s: &str| if s == REVIEWER { "you" } else { s }.to_owned();
    let mut text = format!("{} → {}", label(&m.from), label(&m.to));
    if count > 1 {
        text.push_str(&format!(" ×{count}"));
    }
    muted(text).when(m.to == REVIEWER, |d| d.text_color(rgb(theme::ACCENT)))
}

/// Newest first. Copies of one message you sent to several agents share a row
/// that lists every recipient.
fn latest(
    messages: &[store_code_agents::relay::Message],
    limit: usize,
) -> Vec<(&store_code_agents::relay::Message, Vec<&str>)> {
    let mut rows: Vec<(&store_code_agents::relay::Message, Vec<&str>)> = Vec::new();
    for m in messages.iter().rev() {
        let copy = m.batch.filter(|_| m.from == REVIEWER).and_then(|batch| {
            rows.iter()
                .position(|(first, _)| first.from == REVIEWER && first.batch == Some(batch))
        });
        match copy {
            Some(row) => rows[row].1.insert(0, &m.to),
            None if rows.len() < limit => rows.push((m, vec![m.to.as_str()])),
            None => break,
        }
    }
    rows
}

/// "team" only when the copies reached exactly the running team.
fn recipients(to: &[&str], members: Option<&[String]>) -> String {
    let whole_team = members.is_some_and(|members| {
        members.len() == to.len() && members.iter().all(|m| to.contains(&m.as_str()))
    });
    if whole_team {
        "team".to_owned()
    } else {
        to.join(", ")
    }
}

/// The Team panel wins when it is open, since it sits under the cursor.
fn message_box<T>(team: Option<T>, reply: Option<T>) -> Option<T> {
    team.or(reply)
}

#[cfg(test)]
mod tests {
    use super::{
        check_rank, first_shown, latest, message_box, recipients, reply_completion, Copied, COPIED,
        RECENT_TURNS, REVIEWER,
    };
    use store_code_agents::relay::{CheckOutcome, Message};

    #[test]
    fn latest_shows_one_row_per_message_sent_to_the_team() {
        let message = |id, from: &str, to: &str, batch| Message {
            id,
            sent_at_ms: None,
            from: from.into(),
            to: to.into(),
            body: "hi".into(),
            reply_to: None,
            batch,
        };
        let messages = [
            message(1, "a", "b", None),
            message(2, REVIEWER, "a", Some(2)),
            message(3, REVIEWER, "b", Some(2)),
            message(4, REVIEWER, "a", None),
            message(5, REVIEWER, "b", None),
            message(6, "a", REVIEWER, Some(2)),
        ];
        let rows: Vec<_> = latest(&messages, 5)
            .into_iter()
            .map(|(m, to)| (m.id, to))
            .collect();
        // Direct sends with the same text stay separate. Agent mail never merges.
        assert_eq!(
            rows,
            [
                (6, vec![REVIEWER]),
                (5, vec!["b"]),
                (4, vec!["a"]),
                (3, vec!["a", "b"]),
                (1, vec!["b"]),
            ]
        );
        assert_eq!(latest(&messages, 2).len(), 2);
        let team = ["a".to_owned(), "b".to_owned()];
        assert_eq!(recipients(&["a", "b"], Some(&team)), "team");
        assert_eq!(recipients(&["a", "b"], Some(&team[..1])), "a, b");
        assert_eq!(recipients(&["a", "b"], None), "a, b");
    }

    #[test]
    fn detail_shows_recent_turns_until_asked_for_earlier() {
        assert_eq!(first_shown(0, false), 0);
        assert_eq!(first_shown(RECENT_TURNS, false), 0);
        assert_eq!(first_shown(RECENT_TURNS + 7, false), 7);
        assert_eq!(first_shown(RECENT_TURNS + 7, true), 0);
    }

    #[test]
    fn failing_checks_come_first_and_passes_last() {
        let mut outcomes = [
            CheckOutcome::Pass,
            CheckOutcome::Skipped,
            CheckOutcome::Fail,
            CheckOutcome::Pending,
        ];
        outcomes.sort_by_key(|o| check_rank(*o));
        assert_eq!(
            outcomes,
            [
                CheckOutcome::Fail,
                CheckOutcome::Pending,
                CheckOutcome::Skipped,
                CheckOutcome::Pass
            ]
        );
    }
    use std::time::{Duration, Instant};

    #[test]
    fn copy_check_shows_briefly_after_each_copy() {
        let start = Instant::now();
        assert!(!Copied::default().showing(start));
        let copied = Copied {
            count: 1,
            at: Some(start),
        };
        assert!(copied.showing(start));
        assert!(copied.showing(start + COPIED - Duration::from_millis(1)));
        assert!(!copied.showing(start + COPIED));
        // A clock read before the copy still shows the check.
        assert!(copied.showing(start.checked_sub(Duration::from_millis(5)).unwrap_or(start)));
    }

    #[test]
    fn slash_prefers_the_open_team_box() {
        assert_eq!(message_box(Some("team"), Some("reply")), Some("team"));
        assert_eq!(message_box(None, Some("reply")), Some("reply"));
        assert_eq!(message_box::<&str>(None, None), None);
    }

    #[test]
    fn tab_only_fills_an_empty_idle_reply() {
        let hint = Some("Compare the two options first.");
        assert_eq!(reply_completion(hint, "", false), hint);
        assert_eq!(reply_completion(hint, "draft", false), None);
        assert_eq!(reply_completion(hint, " ", false), None);
        assert_eq!(reply_completion(hint, "", true), None);
        assert_eq!(reply_completion(None, "", false), None);
    }
}
