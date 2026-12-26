//! Tabs and focus. InteractiveTerminal handles PTY I/O off the UI thread.
mod images;
mod orchestrate;
mod scroll;
mod team_panel;
use super::*;
use crate::controls::{icon_button, separator};
use crate::{terminal_panel::TerminalPanel, view::button};
use gpui_kit::component::{tooltip::Tooltip, IconName};
use gpui_kit::prelude::FluentBuilder;
use images::{Draft, Target};
use scroll::VerticalPane;
use std::sync::{Arc, OnceLock};
use store_code_agents::{
    launch::Program,
    orchestrate::Group,
    relay::{Message, Relay, Snapshot},
};
use store_code_core::AgentAccess;
use team_panel::{Team, TeamRun};

/// Keep the action in the same place as a draft grows to multiple lines.
fn send_button(id: &'static str, label: String, enabled: bool) -> crate::motion::Hover {
    crate::motion::hover(id)
        .aria_label(label.clone())
        .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded_full()
        .radius(px(14.))
        .bg(rgb(if enabled {
            theme::PRIMARY
        } else {
            theme::SELECTION
        }))
        .text_color(rgb(if enabled { 0xffffff } else { theme::TEXT_MUTED }))
        .when(enabled, |b| b.cursor_pointer())
        .child(crate::controls::glyph(IconName::ArrowUp))
}

#[derive(Clone, Copy)]
enum LaunchInput {
    Direct,
    TeamDraft,
}

struct Tab {
    program: Program,
    name: String,
    panel: Entity<TerminalPanel>,
    exited: bool,
    /// Last message ID we notified this agent about.
    notified: u64,
    /// Pending Codex write, tracked separately from the relay's read mark.
    notice_write: Option<(u64, std::sync::mpsc::Receiver<bool>)>,
    /// Give the agent time to read its inbox before we interrupt.
    unread_since: Option<std::time::Instant>,
}

/// Delay before sending an inbox notice.
const NOTICE_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
/// Refresh rate for estimates and activity times.
const CLOCK: std::time::Duration = std::time::Duration::from_secs(10);

/// Disclosure choices for the selected agent, reset when the selection changes.
#[derive(Default)]
struct AgentDetail {
    progress: bool,
    earlier: bool,
    assignment: bool,
    traffic: bool,
    passed: bool,
}

#[derive(Default)]
pub struct Dock {
    pub open: bool,
    pub full: bool,
    tabs: Vec<Tab>,
    tab_scroll: ScrollHandle,
    active: usize,
    feed: bool,
    team: Team,
    team_images: Draft,
    reply_images: Draft,
    /// Suggested prompts by agent, in tab order.
    suggestions: Vec<(String, String)>,
    serial: usize,
    starting: bool,
    confirm: bool,
    error: Option<String>,
    relay: Arc<OnceLock<Result<Relay, String>>>,
    snapshot: Snapshot,
    seen: u64,
    /// Show Orchestrate in place of the review.
    pub orchestrate: bool,
    /// Selected agent. `None` opens the team overview.
    agent: Option<String>,
    detail: AgentDetail,
    /// Last message opened from each agent.
    agent_seen: std::collections::HashMap<String, u64>,
    stop_confirm: bool,
    /// Last message, status update or inbox read per agent.
    last_active: std::collections::HashMap<String, std::time::Instant>,
    /// Use each agent's pace to estimate time left.
    paces: std::collections::HashMap<String, store_code_agents::outlook::Pace>,
    /// Last refresh of the time labels.
    clock: Option<std::time::Instant>,
    /// Reply box for the selected agent.
    reply: Option<Entity<gpui_kit::component::input::TextareaState>>,
    reply_ghost: Option<String>,
    show_reports: bool,
    reply_sending: bool,
    reply_notice: Option<String>,
}

impl Dock {
    pub fn showing_overview(&self) -> bool {
        self.orchestrate && self.agent.is_none() && !(self.open && self.full)
    }

    /// Any terminals or agents still open?
    pub fn has_sessions(&self) -> bool {
        self.starting || self.tabs.iter().any(|t| !t.exited)
    }

    pub fn update(&mut self, cx: &mut App) -> bool {
        let Some(Ok(relay)) = self.relay.get() else {
            return false;
        };
        let mut notify = false;
        let mut reported = false;
        for tab in &mut self.tabs {
            if !tab.exited && tab.panel.read(cx).exited() {
                tab.exited = true;
                relay.unregister(&tab.name);
                notify = true;
                reported = true;
            }
        }
        if let Some(next) = relay.snapshot_if_changed(&self.snapshot) {
            let now = std::time::Instant::now();
            let last = self.snapshot.messages.last().map_or(0, |m| m.id);
            for m in next.messages.iter().filter(|m| m.id > last) {
                self.last_active.insert(m.from.clone(), now);
            }
            for (agent, status) in &next.statuses {
                if status.revision > self.snapshot.status_revision {
                    self.last_active.insert(agent.clone(), now);
                }
            }
            for (agent, read) in &next.read {
                if self.snapshot.read.get(agent).is_some_and(|old| old != read) {
                    self.last_active.insert(agent.clone(), now);
                }
            }
            self.snapshot = next;
            notify = true;
            reported = true;
        }
        let now = std::time::Instant::now();
        if reported {
            let running = |name: &str| self.tabs.iter().any(|t| t.name == name && !t.exited);
            let reports = self.snapshot.statuses.iter();
            store_code_agents::outlook::observe(
                &mut self.paces,
                reports.map(|(name, status)| (name.as_str(), status, running(name))),
                now,
            );
        }
        // Refresh elapsed time and estimates between reports.
        if self.orchestrate && self.clock.is_none_or(|at| now - at >= CLOCK) {
            self.clock = Some(now);
            notify = true;
        }
        notify |= self.team.follow_ending(&self.snapshot.messages);
        self.notify_agents(cx);
        if self.team.visible && self.team.running.is_some() {
            let next: Vec<_> = self
                .tabs
                .iter()
                .filter(|t| !t.exited && t.program != Program::Shell)
                .filter_map(|t| Some((t.name.clone(), t.panel.read(cx).suggestion()?)))
                .collect();
            if next != self.suggestions {
                self.suggestions = next;
                notify = true;
            }
        }
        notify
    }

    /// Notify agents only. Send IDs and names and leave the text in the inbox.
    fn notify_agents(&mut self, cx: &mut App) {
        use store_code_agents::notify;
        let now = std::time::Instant::now();
        for tab in &mut self.tabs {
            if tab.exited || tab.program == Program::Shell {
                continue;
            }
            if let Some((id, receipt)) = &tab.notice_write {
                match receipt.try_recv() {
                    Ok(true) => tab.notified = *id,
                    Err(std::sync::mpsc::TryRecvError::Empty) => continue,
                    _ => {} // The prompt changed or the write failed. Retry after the grace period.
                }
                tab.notice_write = None;
                tab.unread_since = None;
            }
            // No read mark means the relay isn't connected.
            let Some(&read) = self.snapshot.read.get(&tab.name) else {
                tab.unread_since = None;
                continue;
            };
            let pending = notify::unread(&tab.name, &self.snapshot.messages, read, tab.notified);
            let (Some(last), Some(text)) = (pending.last(), notify::notice(&pending, read)) else {
                tab.unread_since = None;
                continue;
            };
            let since = *tab.unread_since.get_or_insert(now);
            if now.duration_since(since) < NOTICE_GRACE {
                continue;
            }
            let last = last.id;
            if tab.program == Program::Codex {
                tab.notice_write = tab.panel.read(cx).notify_codex(text).map(|rx| (last, rx));
            } else if tab
                .panel
                .update(cx, |panel, cx| panel.notify_claude(text, cx))
            {
                tab.notified = last;
                tab.unread_since = None;
            }
        }
    }

    fn unread(&self) -> usize {
        self.snapshot
            .messages
            .iter()
            .filter(|m| m.id > self.seen)
            .count()
    }

    /// Original team goal.
    pub fn team_goal(&self) -> Option<&str> {
        self.team.running.as_ref().map(|team| team.goal.as_str())
    }

    /// Live sessions for this project.
    pub fn running(&self) -> usize {
        self.tabs.iter().filter(|t| !t.exited).count()
    }

    pub fn summary(&self) -> String {
        let count = self.tabs.iter().filter(|t| !t.exited).count();
        match (count, self.unread()) {
            (0, 0) => String::new(),
            (n, 0) => format!("{n} running"),
            (n, m) => format!("{n} running · {m} new"),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|_| !self.feed && !self.team.visible && self.open)
        {
            self.tab_scroll.scroll_to_item(self.active);
            window.focus(&tab.panel.read(cx).focus.clone(), cx);
        }
    }
}

impl Workspace {
    pub fn recipients(&self) -> Vec<String> {
        self.current()
            .dock
            .tabs
            .iter()
            .filter(|t| !t.exited)
            .map(|t| t.name.clone())
            .collect()
    }
    pub fn send_batch(&mut self, recipient: String, body: String, cx: &mut Context<Self>) {
        let index = self.active;
        let relay = self.current().dock.relay.clone();
        let job = cx.background_spawn(async move {
            match relay.get() {
                Some(Ok(relay)) => relay
                    .send_review(recipient, body)
                    .map_err(|e| e.to_string()),
                _ => Err("Start a project terminal first.".into()),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.projects[index].feedback.sent(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn launch(&mut self, program: Program, window: &mut Window, cx: &mut Context<Self>) {
        self.projects[self.active].dock.team.visible = false;
        self.launch_group(vec![program], None, LaunchInput::Direct, window, cx);
    }

    fn launch_group(
        &mut self,
        programs: Vec<Program>,
        goal: Option<String>,
        input: LaunchInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self.active;
        let agents = self.settings.agents.clone();
        let p = &mut self.projects[index];
        let dock = &mut p.dock;
        if dock.starting {
            return;
        }
        dock.starting = true;
        dock.open = true;
        dock.feed = false;
        dock.confirm = false;
        dock.error = None;
        let serial = dock.serial;
        let relay = dock.relay.clone();
        let base = p.changes.base.clone();
        let assignment = match input {
            LaunchInput::TeamDraft => goal.as_deref().map(|text| dock.team_images.text(text)),
            LaunchInput::Direct => goal.clone(),
        };
        let launchers = programs.clone();
        let job = cx.background_spawn(async move {
            store_code_agents::launch::check_installed(&launchers).map_err(|e| e.to_string())?;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let server = relay.get_or_init(|| Relay::for_workspace().map_err(|e| e.to_string()));
            let server = server.as_ref().map_err(Clone::clone)?;
            store_code_agents::launch::prepare(
                server,
                &exe,
                &base,
                serial,
                &launchers,
                assignment.as_deref(),
                &agents,
            )
            .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let p = &mut this.projects[index];
                let dock = &mut p.dock;
                dock.starting = false;
                match result {
                    Err(message) => dock.error = Some(message),
                    Ok(sessions) => {
                        let first = dock.tabs.len();
                        dock.serial += sessions.len();
                        if let Some(goal) = goal {
                            match input {
                                LaunchInput::TeamDraft => dock.team_images.sent(),
                                LaunchInput::Direct => dock.team_images.pending.clear(),
                            }
                            dock.team.goal =
                                Some(Team::editor(window, cx, String::new(), team_panel::MESSAGE));
                            dock.team.ghost = None;
                            dock.team.running = Some(TeamRun {
                                request: None,
                                // These agents have fresh terminal IDs.
                                after: 0,
                                #[cfg(any(windows, target_os = "macos"))]
                                id: getrandom::u64().expect("Team identity requires OS randomness"),
                                owned: true,
                                goal,
                                members: sessions.iter().map(|s| s.name.clone()).collect(),
                            });
                        }
                        for (session, program) in sessions.into_iter().zip(&programs) {
                            let panel = cx.new(|cx| {
                                TerminalPanel::new(
                                    p.path.clone(),
                                    session.command,
                                    session.env,
                                    this.focus.clone(),
                                    cx,
                                )
                            });
                            dock.tabs.push(Tab {
                                program: *program,
                                name: session.name,
                                panel,
                                exited: false,
                                notified: 0,
                                notice_write: None,
                                unread_since: None,
                            });
                        }
                        dock.active = first;
                        if index == this.active {
                            dock.focus(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn new_shell(&mut self, _: &NewShell, window: &mut Window, cx: &mut Context<Self>) {
        self.launch(Program::Shell, window, cx);
    }
    pub fn toggle_terminal(
        &mut self,
        _: &ToggleTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dock = &mut self.projects[self.active].dock;
        if !dock.open && dock.tabs.is_empty() && !dock.team.visible && !dock.feed {
            self.launch(Program::Shell, window, cx);
        } else {
            dock.open = !dock.open;
            if !dock.open {
                dock.full = false;
            }
            dock.confirm = false;
            if dock.open {
                dock.focus(window, cx);
            } else {
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    /// Start an exited tab again in the same slot under the same name.
    fn restart_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let agents = self.settings.agents.clone();
        let p = &mut self.projects[index];
        let dock = &mut p.dock;
        let Some(tab) = dock.tabs.get(dock.active).filter(|t| t.exited) else {
            return;
        };
        if dock.starting {
            return;
        }
        dock.starting = true;
        dock.confirm = false;
        dock.error = None;
        let (name, program) = (tab.name.clone(), tab.program);
        let relay = dock.relay.clone();
        let base = p.changes.base.clone();
        let job = cx.background_spawn(async move {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let server = relay.get_or_init(|| Relay::for_workspace().map_err(|e| e.to_string()));
            let server = server.as_ref().map_err(Clone::clone)?;
            store_code_agents::launch::restart(server, &exe, &base, &name, program, &agents)
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let p = &mut this.projects[index];
                let dock = &mut p.dock;
                dock.starting = false;
                match result {
                    Err(message) => dock.error = Some(message),
                    Ok(session) => {
                        let slot = dock
                            .tabs
                            .iter()
                            .position(|t| t.name == session.name && t.exited);
                        let Some(slot) = slot else {
                            // The tab was closed while starting.
                            if let Some(Ok(relay)) = dock.relay.get() {
                                relay.unregister(&session.name);
                            }
                            cx.notify();
                            return;
                        };
                        let panel = cx.new(|cx| {
                            TerminalPanel::new(
                                p.path.clone(),
                                session.command,
                                session.env,
                                this.focus.clone(),
                                cx,
                            )
                        });
                        let tab = &mut dock.tabs[slot];
                        tab.panel = panel;
                        tab.exited = false;
                        tab.notified = 0;
                        tab.notice_write = None;
                        tab.unread_since = None;
                        if index == this.active && dock.active == slot {
                            dock.focus(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Select a tab, then close it. Live sessions still ask first.
    fn close_tab_at(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let dock = &mut self.projects[self.active].dock;
        if i >= dock.tabs.len() {
            return;
        }
        if dock.active != i || dock.feed || dock.team.visible {
            dock.confirm = false;
        }
        dock.active = i;
        // An exited tab closes without asking, so the Team panel can stay.
        if !dock.tabs[i].exited {
            dock.feed = false;
            dock.team.visible = false;
        }
        self.close_tab(window, cx);
    }

    fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = &mut self.projects[self.active].dock;
        let Some(tab) = dock.tabs.get(dock.active) else {
            return;
        };
        if !tab.exited && !dock.confirm {
            dock.confirm = true;
            cx.notify();
            return;
        }
        if let Some(Ok(relay)) = dock.relay.get() {
            relay.unregister(&tab.name);
        }
        dock.tabs.remove(dock.active);
        dock.active = dock.active.min(dock.tabs.len().saturating_sub(1));
        dock.confirm = false;
        if dock.tabs.is_empty() {
            dock.full = false;
            dock.feed = false;
            // Team setup still works with no sessions open.
            dock.open = dock.team.visible;
            window.focus(&self.focus, cx);
        } else {
            dock.focus(window, cx);
        }
        cx.notify();
    }

    fn models_button(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{
            button::{Button, ButtonVariants},
            menu::{DropdownMenu, PopupMenuItem},
        };
        use store_code_agents::models::Field;
        let workspace = cx.weak_entity();
        Button::new("agent-models")
            .ghost()
            .icon(crate::icons::extra(
                gpui_kit::assets::IconName::SlidersHorizontal,
            ))
            .when(!compact, |b| b.label("Models"))
            .tooltip("Model, effort and speed for new sessions and teams")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, window, cx| {
                let Some(entity) = workspace.upgrade() else {
                    return menu;
                };
                let state = entity.read(cx);
                let menus = state.models.menus(&state.settings.agents);
                menu = menu.min_w(px(238.));
                for row in menus {
                    let provider = row.provider;
                    let field = row.field;
                    if field == Field::Model {
                        menu = menu.label(format!("{provider:?} · New sessions"));
                    }
                    let label = row
                        .choices
                        .iter()
                        .find(|choice| choice.id == row.selected)
                        .map_or(row.selected.as_str(), |choice| choice.label.as_str());
                    if row.choices.len() == 1 && row.selected.is_empty() {
                        let detail = if field == Field::Model {
                            "Waiting for CLI"
                        } else {
                            "Unavailable"
                        };
                        menu = menu.item(
                            PopupMenuItem::new(format!("{field:?}   {detail}")).disabled(true),
                        );
                        continue;
                    }
                    let title = format!("{field:?}   {label}");
                    let workspace = workspace.clone();
                    menu = menu.submenu(title, window, cx, move |mut sub, _, _| {
                        sub = sub.min_w(px(154.)).max_h(px(320.)).scrollable(true);
                        for choice in &row.choices {
                            let workspace = workspace.clone();
                            let id = choice.id.clone();
                            sub = sub.item(
                                PopupMenuItem::new(choice.label.clone())
                                    .checked(id == row.selected)
                                    .on_click(move |_, _, cx| {
                                        let _ = workspace.update(cx, |this, cx| {
                                            match this.models.select(
                                                &mut this.settings.agents,
                                                provider,
                                                field,
                                                &id,
                                            ) {
                                                Ok(()) => this.save_session(cx),
                                                Err(error) => {
                                                    this.projects[this.active].dock.error =
                                                        Some(error.to_string())
                                                }
                                            }
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        sub
                    });
                    if field == Field::Speed {
                        menu = menu.separator();
                    }
                }
                menu.label("Higher speeds may cost more")
            })
    }

    /// Permissions for new agent tabs. Keep Full access highlighted.
    fn access_button(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{
            button::{Button, ButtonVariants},
            menu::{DropdownMenu, PopupMenuItem},
        };
        let current = self.settings.agents.access;
        let full = current == AgentAccess::Full;
        let workspace = cx.weak_entity();
        Button::new("agent-access")
            .ghost()
            .icon(if full {
                IconName::TriangleAlert
            } else {
                IconName::CircleCheck
            })
            .when(full, |b| b.text_color(rgb(theme::WARNING)))
            .when(!compact, |b| b.label(current.label()))
            .tooltip(format!("Agent permissions: {}", current.label()))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                menu = menu.label("New Codex and Claude sessions");
                for access in AgentAccess::ALL {
                    let workspace = workspace.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .flex_col()
                                .py_0p5()
                                .text_sm()
                                .child(access.label())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(access.detail()),
                                )
                        })
                        .accessibility_label(format!("{}. {}", access.label(), access.detail()))
                        .checked(access == current)
                        .on_click(move |_, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.settings.agents.access = access;
                                this.save_session(cx);
                                cx.notify();
                            });
                        }),
                    );
                }
                menu
            })
    }

    pub fn terminal_view(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.current().dock;
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(38.))
            .flex_none()
            .bg(rgb(theme::PANEL))
            .border_t_1()
            .border_color(rgb(theme::BORDER));
        // Keep one launcher next to the open tabs.
        use gpui_kit::component::{
            button::{Button, ButtonVariants},
            menu::{DropdownMenu, PopupMenuItem},
        };
        let workspace = cx.weak_entity();
        bar = bar.child(
            Button::new("new-terminal")
                .ghost()
                .icon(IconName::Plus)
                .when(!compact, |b| b.label("New"))
                .tooltip(chrome::shortcut(
                    "New session · Ctrl+Shift+` for shell",
                    "New session · ⌘T for shell",
                ))
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                    for (label, program) in [
                        ("Shell", Program::Shell),
                        ("Codex", Program::Codex),
                        ("Claude", Program::Claude),
                    ] {
                        let workspace = workspace.clone();
                        menu =
                            menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                let _ = workspace
                                    .update(cx, |this, cx| this.launch(program, window, cx));
                            }));
                    }
                    menu
                }),
        );
        bar = bar.child(
            icon_button("team", IconName::Bot, "Team control")
                .when(!compact, |b| {
                    b.w_auto().px_2().gap_1().text_sm().child("Team")
                })
                .when(d.open && d.team.visible, |b| b.bg(rgb(theme::SELECTION)))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_team(window, cx))),
        );
        if d.open && !d.tabs.is_empty() {
            let attention: std::collections::HashSet<String> = self
                .agent_rows()
                .into_iter()
                .filter(|row| row.running && row.group.needs_attention())
                .map(|row| row.name)
                .collect();
            let mut tabs = div()
                .id(("term-tabs", self.active))
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .overflow_x_scroll()
                .track_scroll(&d.tab_scroll)
                .gap_1();
            for (i, tab) in d.tabs.iter().enumerate() {
                let active = d.active == i && !d.feed && !d.team.visible;
                let title = tab.panel.read(cx).title().to_owned();
                let name = if tab.exited {
                    let code = tab.panel.read(cx).exit_code();
                    let status = store_code_terminal::exit_label(code).to_lowercase();
                    format!("{} · {status}", tab.name)
                } else {
                    tab.name.clone()
                };
                let needs_you = !tab.exited && attention.contains(&tab.name);
                let tab_label = div()
                    .id(("terminal-tab", i))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .px_2()
                    .cursor_pointer()
                    .gap_1()
                    .text_sm()
                    .whitespace_nowrap()
                    .when(needs_you, |d| d.child(orchestrate::dot(Group::NeedsYou)))
                    .child(name)
                    .tooltip(move |w, cx| {
                        let text = if needs_you {
                            format!("{title} · Needs you")
                        } else {
                            title.clone()
                        };
                        Tooltip::new(text).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let dock = &mut this.projects[this.active].dock;
                        dock.active = i;
                        dock.feed = false;
                        dock.team.visible = false;
                        dock.confirm = false;
                        dock.focus(window, cx);
                        cx.notify();
                    }));
                tabs = tabs.child(
                    crate::motion::hover(("tab-shell", i))
                        .flex_none()
                        .flex()
                        .items_center()
                        .rounded_md()
                        .group("terminal-tab")
                        .when(active, |b| b.bg(rgb(theme::SELECTION)))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.close_tab_at(i, w, cx);
                            }),
                        )
                        .child(tab_label)
                        .when(!(active && d.confirm), |b| {
                            b.child(
                                icon_button(("close-session", i), IconName::Close, "Close session")
                                    .size(px(24.))
                                    .when(!active, |b| {
                                        b.invisible().group_hover("terminal-tab", |s| s.visible())
                                    })
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        cx.stop_propagation();
                                        this.close_tab_at(i, w, cx);
                                    })),
                            )
                        }),
                );
            }
            bar = bar.child(separator()).child(tabs);
        } else {
            bar = bar.child(div().flex_1());
        }
        if d.confirm && d.open && !d.feed && !d.team.visible {
            bar = bar
                .child(
                    button("End session?", false)
                        .text_color(rgb(theme::DANGER))
                        .on_click(cx.listener(|this, _, w, cx| this.close_tab(w, cx))),
                )
                .child(
                    icon_button("cancel-close", IconName::Close, "Keep session").on_click(
                        cx.listener(|this, _, w, cx| {
                            let dock = &mut this.projects[this.active].dock;
                            dock.confirm = false;
                            dock.focus(w, cx);
                            cx.notify();
                        }),
                    ),
                );
        }
        if d.open
            && !d.confirm
            && !d.feed
            && !d.team.visible
            && d.tabs.get(d.active).is_some_and(|tab| !tab.exited)
        {
            bar = bar.child(self.image_button(Target::Terminal, cx));
        }
        if d.open
            && !d.feed
            && !d.team.visible
            && !d.starting
            && d.tabs.get(d.active).is_some_and(|tab| tab.exited)
        {
            bar = bar.child(
                button("Restart", false)
                    .on_click(cx.listener(|this, _, w, cx| this.restart_tab(w, cx))),
            );
        }
        let unread = d.unread();
        bar = bar.child(
            icon_button("messages", IconName::Inbox, "Project messages")
                .when(d.feed && d.open, |b| b.bg(rgb(theme::SELECTION)))
                .when(unread > 0, |b| {
                    b.w_auto()
                        .px_2()
                        .gap_1()
                        .text_xs()
                        .text_color(rgb(theme::ACCENT))
                        .child(unread.to_string())
                })
                .on_click(cx.listener(|this, _, w, cx| {
                    let d = &mut this.projects[this.active].dock;
                    d.team.visible = false;
                    d.feed = !d.feed || !d.open;
                    d.open = d.feed || !d.tabs.is_empty();
                    d.confirm = false;
                    if d.feed {
                        d.seen = d.snapshot.messages.last().map_or(0, |m| m.id);
                        w.focus(&this.focus, cx);
                    } else {
                        d.focus(w, cx);
                    }
                    cx.notify();
                })),
        );
        if d.open {
            bar = bar.child(
                icon_button(
                    "expand-dock",
                    if d.full {
                        IconName::Minimize
                    } else {
                        IconName::Maximize
                    },
                    if d.full {
                        "Restore panel"
                    } else {
                        "Maximize panel"
                    },
                )
                .on_click(cx.listener(|this, _, w, cx| {
                    let d = &mut this.projects[this.active].dock;
                    d.full = !d.full;
                    d.focus(w, cx);
                    cx.notify();
                })),
            );
        }
        bar = bar.child(
            icon_button(
                "toggle-dock",
                if d.open {
                    IconName::ChevronDown
                } else {
                    IconName::PanelBottomOpen
                },
                if d.open {
                    chrome::shortcut("Hide panel (Ctrl+J)", "Hide panel (⌘J)")
                } else {
                    chrome::shortcut("Show terminal (Ctrl+J)", "Show terminal (⌘J)")
                },
            )
            .on_click(cx.listener(|this, _, w, cx| this.toggle_terminal(&ToggleTerminal, w, cx))),
        );
        if !d.open {
            return bar.into_any_element();
        }
        let mut dock = div()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(theme::PANEL))
            .when(!d.full, |dock| {
                dock.child(crate::view::resize_handle(
                    crate::view::Drag::Dock,
                    self.drag,
                    cx,
                ))
            })
            .child(bar)
            .when(d.full, |d| d.flex_1())
            .when(!d.full, |d| {
                d.h(px(self.dock_height)).max_h(relative(0.85)).flex_none()
            });
        if let Some(error) = &d.error {
            dock = dock.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .text_sm()
                    .bg(rgb(theme::WARNING_BG))
                    .child(div().flex_1().min_w_0().child(error.clone()))
                    .child(
                        icon_button("dismiss-dock-error", IconName::Close, "Dismiss").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.projects[this.active].dock.error = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        if d.starting {
            dock = dock.child("Starting session...");
        }
        if d.team.visible {
            return dock
                .child(crate::motion::enter(
                    ElementId::Name(format!("dock-team-{}", self.active).into()),
                    self.team_view(compact, cx),
                ))
                .into_any_element();
        }
        if d.feed {
            let mut log = div().pl_3().pr_4().text_sm();
            if d.snapshot.messages.is_empty() {
                log = log.child(
                    div()
                        .py_3()
                        .child("No messages yet. Ask an agent to list peers and send a message."),
                );
            }
            for message in d.snapshot.messages.iter().rev() {
                let reply = message
                    .reply_to
                    .map_or(String::new(), |id| format!(" · reply to #{id}"));
                log = log.child(
                    div()
                        .py_2()
                        .border_b_1()
                        .border_color(rgb(theme::BORDER))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::ACCENT))
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(format!(
                                    "#{}   {}  →  {}{}",
                                    message.id, message.from, message.to, reply
                                ))
                                .when_some(message.time_label(), |row, time| {
                                    row.child(div().text_color(rgb(theme::TEXT_MUTED)).child(time))
                                }),
                        )
                        .child(orchestrate::message_text(
                            "inbox",
                            message,
                            scroll::message_lines(d.full),
                        )),
                );
            }
            dock = dock.child(crate::motion::enter(
                ElementId::Name(format!("dock-feed-{}", self.active).into()),
                VerticalPane::new(("messages", self.active), log),
            ));
        } else if let Some(tab) = d.tabs.get(d.active) {
            dock = dock.child(crate::motion::enter(
                ElementId::Name(format!("dock-tab-{}-{}", self.active, d.active).into()),
                self.drop_images(
                    Target::Terminal,
                    div().id(("dock-terminal", self.active)),
                    cx,
                )
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .px_2()
                .overflow_hidden()
                .child(tab.panel.clone()),
            ));
        }
        dock.into_any_element()
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Workspace {
    pub(super) fn phone_snapshot(&self, cx: &App) -> serde_json::Value {
        use serde_json::json;
        let dock = &self.current().dock;
        let tabs: Vec<_> = dock.tabs.iter().map(|tab| {
            let panel = tab.panel.read(cx);
            json!({"name":tab.name,"program":tab.program.name(),"title":panel.title(),"exited":panel.exited(),
                "screen":panel.phone_screen()})
        }).collect();
        let messages = &dock.snapshot.messages;
        // Tell the phone how many images each agent message names.
        let messages: Vec<_> = messages[messages.len().saturating_sub(80)..]
            .iter()
            .map(|m| {
                let mut value = serde_json::to_value(m).unwrap_or_default();
                let images = Dock::message_images(m).len();
                if images > 0 {
                    value["images"] = images.into();
                }
                let videos = Dock::message_videos(m);
                if !videos.is_empty() {
                    let names: Vec<_> = videos
                        .iter()
                        .map(|path| {
                            use store_code_agents::shared_images as shared;
                            json!({
                                "name": shared::label(&m.body, path)
                                    .unwrap_or_else(|| shared::file_name(path)),
                                "ext": path.rsplit_once('.').map_or("", |(_, ext)| ext)
                                    .to_ascii_lowercase(),
                            })
                        })
                        .collect();
                    value["videos"] = names.into();
                }
                let shown = store_code_agents::shared_images::readable(&m.body);
                if shown != m.body {
                    value["display"] = shown.into();
                }
                value
            })
            .collect();
        json!({"imageInput":true,"tabs":tabs,"goal":dock.team_goal(),"statuses":dock.snapshot.statuses,
            "outlook":self.phone_outlook(),"team":self.phone_team_state(),
            "messages":messages,"error":dock.error,"starting":dock.starting})
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Dock {
    /// Image paths an agent named. Your own messages share nothing.
    fn message_images(message: &Message) -> Vec<String> {
        if message.from == store_code_agents::orchestrate::REVIEWER {
            return Vec::new();
        }
        store_code_agents::shared_images::image_paths(&message.body)
    }

    /// Video paths an agent named. Your own messages share nothing.
    fn message_videos(message: &Message) -> Vec<String> {
        if message.from == store_code_agents::orchestrate::REVIEWER {
            return Vec::new();
        }
        store_code_agents::shared_images::video_paths(&message.body)
    }

    /// The video behind the phone's request, found again from the message.
    pub(super) fn shared_video(&self, id: u64, index: usize) -> Option<String> {
        let message = self.snapshot.messages.iter().find(|m| m.id == id)?;
        Self::message_videos(message).into_iter().nth(index)
    }

    /// The path behind the phone's request, found again from the message itself.
    pub(super) fn shared_image(&self, id: u64, index: usize) -> Option<String> {
        let message = self.snapshot.messages.iter().find(|m| m.id == id)?;
        Self::message_images(message).into_iter().nth(index)
    }

    pub(super) fn phone_message(&self, name: String, body: String) -> anyhow::Result<()> {
        let Some(Ok(relay)) = self.relay.get() else {
            anyhow::bail!("Start an agent first")
        };
        anyhow::ensure!(
            self.tabs
                .iter()
                .any(|t| t.name == name && !t.exited && t.program != Program::Shell),
            "Agent unavailable"
        );
        relay.send_review_each(&[name], &body)
    }

    pub(super) fn phone_input(
        &self,
        name: &str,
        text: Option<String>,
        key: Option<String>,
        cx: &mut App,
    ) -> anyhow::Result<()> {
        let Some(tab) = self.tabs.iter().find(|t| t.name == name && !t.exited) else {
            anyhow::bail!("Terminal closed")
        };
        tab.panel
            .update(cx, |panel, cx| panel.phone_input(text, key, cx))
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Workspace {
    pub(super) fn phone_launch(
        &mut self,
        programs: Vec<String>,
        goal: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        use anyhow::ensure;
        let dock = &self.current().dock;
        ensure!(!dock.starting, "A terminal is already starting");
        ensure!(
            (1..=5).contains(&programs.len()) && dock.tabs.len() + programs.len() <= 24,
            "Close unused tabs first"
        );
        let programs = programs
            .iter()
            .map(|name| match name.as_str() {
                "shell" => Ok(Program::Shell),
                "codex" => Ok(Program::Codex),
                "claude" => Ok(Program::Claude),
                _ => anyhow::bail!("Unknown program"),
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if let Some(goal) = &goal {
            ensure!(
                dock.team.running.is_none()
                    && dock.team_images.loading.is_none()
                    && !goal.trim().is_empty()
                    && programs.len() > 1
                    && !programs.contains(&Program::Shell),
                "Start a new agent team with a goal and at least one worker"
            );
        } else {
            ensure!(programs.len() == 1, "A team needs a goal");
        }
        self.launch_group(programs, goal, LaunchInput::Direct, window, cx);
        Ok(())
    }

    pub(super) fn phone_close(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let dock = &mut self.projects[self.active].dock;
        let Some(index) = dock.tabs.iter().position(|tab| tab.name == name) else {
            anyhow::bail!("Terminal closed")
        };
        dock.active = index;
        dock.confirm = true; // The phone already confirmed Close.
        self.close_tab(window, cx);
        Ok(())
    }
}
