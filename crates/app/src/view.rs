use super::*;
use crate::controls::{glyph, icon_button, separator};
use gpui_kit::component::{tooltip::Tooltip, IconName};
use gpui_kit::prelude::FluentBuilder;
use store_code_core::review::ReviewStatus;
use store_code_git::diff::DiffLine;

pub(super) fn button(label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(label)
        .flex_none()
        .flex()
        .items_center()
        .h(px(28.))
        .px_2()
        .rounded_md()
        .text_sm()
        .whitespace_nowrap()
        .cursor_pointer()
        .when(active, |d| d.bg(rgb(theme::SELECTION)))
        .text_color(rgb(if active { 0xffffff } else { theme::TEXT }))
        .hover(|d| d.bg(rgb(theme::HOVER)))
        .child(label)
}

pub(super) fn kind_color(kind: &str) -> u32 {
    match kind {
        "Added" => 0x7ddba8,
        "Modified" => 0xf2c478,
        "Deleted" | "Unavailable" => 0xff928c,
        "Back to base" => 0x96bcff,
        _ => theme::TEXT_MUTED,
    }
}

impl Workspace {
    fn file_row(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.current();
        let count = p.changes.files().len();
        let clean = p.all_files && i >= count;
        let path = if clean {
            &p.changes.unchanged[i - count]
        } else if p.all_files {
            &p.changes.files()[i].path
        } else if p.focused {
            &p.picks()[i].path
        } else {
            &p.layout.sections[i].path
        };
        let kind = if clean {
            "Unchanged"
        } else {
            p.changes.diff(path, false).kind
        };
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let in_focus = p.focused && !p.all_files;
        let active = if in_focus {
            p.pick_position() == Some(i)
        } else {
            p.source.as_ref().map(|s| &s.path).or(p.selected.as_ref()) == Some(path)
        };
        let version = p.mark_generation;
        let suffix = if in_focus {
            let step = p.picks()[i].block;
            let diff = p.changes.diff(path, p.since);
            diff.blocks
                .get(step)
                .map(|block| {
                    if let Some((line, _)) = block.notes.first() {
                        format!("Line {line}")
                    } else {
                        format!("{} · Step {}", block.label, step + 1)
                    }
                })
                .unwrap_or_default()
        } else {
            dir.to_owned()
        };
        let path = path.to_owned();
        let mark = if clean {
            ""
        } else {
            match p.changes.status(&path) {
                ReviewStatus::Changed => "↻",
                ReviewStatus::Reviewed => "✓",
                ReviewStatus::Unavailable => "!",
                ReviewStatus::Pending => "•",
            }
        };
        let description = match mark {
            "✓" => "Reviewed",
            "↻" => "Changed since review",
            "!" => "Unavailable",
            "•" => "Pending",
            _ => "Unchanged",
        };
        let hint = format!("{path}   ·   {description}");
        let index = self.active;
        div()
            .id(("path", i))
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(31.))
            .when(active, |d| d.bg(rgb(theme::SELECTION)))
            .cursor_pointer()
            .hover(|d| d.bg(rgb(theme::HOVER)))
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .text_color(rgb(0x93baff))
                    .child(mark),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .overflow_hidden()
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(if clean {
                                theme::TEXT_MUTED
                            } else {
                                theme::TEXT
                            }))
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(suffix),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .flex_none()
                    .text_color(rgb(kind_color(kind)))
                    .child(kind),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.active != index {
                    return;
                }
                let p = &mut this.projects[index];
                if in_focus && version == p.mark_generation {
                    p.open_pick(i);
                    cx.notify();
                } else if p.changes.has_change(&path) {
                    p.open_change(&path);
                    cx.notify();
                } else if p.changes.unchanged.binary_search(&path).is_ok() {
                    this.show_source(path.clone(), cx);
                }
            }))
    }

    fn sidebar_view(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.current();
        let mut projects = div().id("projects").max_h(px(190.)).overflow_y_scroll();
        for (i, p) in self.projects.iter().enumerate() {
            let name = p
                .path
                .file_name()
                .unwrap_or(p.path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let badge = if p.loading() {
                "Loading".into()
            } else if p.error.is_some() {
                "Error".into()
            } else {
                format!("{} pending", p.changes.files().len() - p.layout.reviewed)
            };
            projects = projects.child(
                div()
                    .id(("project", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(34.))
                    .border_l_2()
                    .border_color(transparent_black())
                    .px_3()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(theme::HOVER)))
                    .when(i == self.active, |d| {
                        d.bg(rgb(theme::SELECTION)).border_color(rgb(theme::ACCENT))
                    })
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .when(!p.dock.summary().is_empty(), |d| {
                        let info = p.dock.summary();
                        d.child(
                            div()
                                .id(("sessions", i))
                                .flex_none()
                                .text_color(rgb(0x95caff))
                                .child(glyph(IconName::SquareTerminal))
                                .tooltip(move |w, cx| Tooltip::new(info.clone()).build(w, cx)),
                        )
                    })
                    .child(div().text_xs().text_color(rgb(0xabb9c8)).child(badge))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active = i;
                        window.focus(&this.focus, cx);
                        this.current().dock.focus(window, cx);
                        cx.notify();
                    })),
            );
        }
        let n = if current.all_files {
            current.changes.files().len() + current.changes.unchanged.len()
        } else if current.focused {
            current.picks().len()
        } else {
            current.layout.sections.len()
        };
        let mut tabs = div()
            .flex()
            .items_center()
            .gap_1()
            .p_2()
            .border_t_1()
            .border_color(rgb(theme::BORDER));
        for (all, label) in [(false, "Review queue"), (true, "All files")] {
            tabs = tabs.child(
                button(label, all == current.all_files).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let p = &mut this.projects[this.active];
                        p.all_files = all;
                        if !all {
                            p.source = None;
                        }
                        p.file_scroll = UniformListScrollHandle::new();
                        cx.notify();
                    },
                )),
            );
        }
        tabs = tabs.child(div().flex_1()).child(
            div()
                .px_2()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(n.to_string()),
        );
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .text_sm()
            .bg(rgb(theme::SIDEBAR))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .h(px(44.))
                    .child(div().text_xs().text_color(rgb(0xb5bbc4)).child("Projects"))
                    .child(
                        icon_button("add-project", IconName::FolderOpen, "Add project (Ctrl+O)")
                            .w_auto()
                            .px_2()
                            .gap_2()
                            .child("Add project")
                            .text_color(rgb(0x9ecaff))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.add_project(&AddProject, w, cx)),
                            ),
                    ),
            )
            .when_some(self.folder_error.as_ref(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_color(rgb(0xff958a))
                        .child(err.clone()),
                )
            })
            .child(projects)
            .child(tabs)
            .child(
                div().flex_1().min_h_0().overflow_hidden().child(
                    uniform_list(
                        ("paths", self.active),
                        n,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| this.file_row(i, cx)).collect()
                        }),
                    )
                    .track_scroll(&current.file_scroll)
                    .size_full(),
                ),
            )
    }

    fn toolbar(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.current();
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(44.))
            .flex_none()
            .px_3()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                icon_button(
                    "sidebar",
                    if self.sidebar {
                        IconName::PanelLeftClose
                    } else {
                        IconName::PanelLeftOpen
                    },
                    if self.sidebar {
                        "Hide projects (Ctrl+B)"
                    } else {
                        "Show projects (Ctrl+B)"
                    },
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_sidebar(&ToggleSidebar, window, cx)
                })),
            )
            .child(separator());
        for (since, label) in [(true, "Since review"), (false, "All changes")] {
            bar = bar.child(button(label, p.since == since).on_click(cx.listener(
                move |this, _, _, cx| {
                    let p = &mut this.projects[this.active];
                    p.since = since;
                    p.rebuild();
                    cx.notify();
                },
            )));
        }
        bar = bar.child(div().flex_1());
        let mut groups = div().flex().items_center().gap_1();
        let has_groups = p.focused
            && !p.expanded
            && p.layout.agent_count > 0
            && p.layout.agent_count < p.layout.picks.len()
            && p.source.is_none();
        if has_groups {
            let local_count = p.layout.picks.len() - p.layout.agent_count;
            for (local, label, count) in [
                (false, "Agent picks", p.layout.agent_count),
                (true, "Local checks", local_count),
            ] {
                if count == 0 {
                    continue;
                }
                groups = groups.child(
                    button(label, (p.local_checks && local_count > 0) == local)
                        .child(div().ml_1().text_xs().child(count.to_string()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let p = &mut this.projects[this.active];
                            p.local_checks = local;
                            p.all_files = false;
                            p.open_first_pick();
                            cx.notify();
                        })),
                );
            }
        }
        let mut secondary = None;
        if has_groups {
            if compact {
                secondary = Some(groups.px_3().pb_1());
            } else {
                bar = bar.child(groups).child(separator());
            }
        }
        for (focused, label) in [(true, "Focus"), (false, "Continuous")] {
            bar = bar.child(
                button(label, p.focused == focused && p.source.is_none()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let p = &mut this.projects[this.active];
                        p.source = None;
                        p.focused = focused;
                        if focused {
                            p.expanded = false;
                            p.open_first_pick();
                        }
                        if let Some(row) = p.hunk {
                            p.scroll
                                .scroll_to_item_strict(row.saturating_sub(1), ScrollStrategy::Top);
                        }
                        cx.notify();
                    },
                )),
            );
        }
        div().flex_none().child(bar).children(secondary)
    }

    pub(super) fn mark_button(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let index = self.active;
        let p = self.current();
        let status = p.changes.status(path);
        if status == ReviewStatus::Unavailable || p.error.is_some() {
            return div()
                .text_xs()
                .child("Cannot mark reviewed")
                .into_any_element();
        }
        let version = p.mark_generation;
        let path = path.to_owned();
        let reviewed = status == ReviewStatus::Reviewed;
        button(
            if reviewed {
                "✓  Reviewed"
            } else {
                "Mark file reviewed"
            },
            false,
        )
        .when(!p.focused, |d| d.h(px(22.)).text_xs())
        .bg(rgb(if reviewed { 0x244037 } else { 0x225e96 }))
        .text_color(rgb(0xffffff))
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.active != index {
                return;
            }
            let p = &mut this.projects[index];
            if p.mark_generation == version {
                p.mark(&path);
                this.save_marks(index, cx);
                cx.notify();
            }
        }))
        .into_any_element()
    }
    fn row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let project = self.current();
        let (section, offset) = project.layout.locate(row);
        let path = &section.path;
        let diff = project.changes.diff(path, project.since);
        let line = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(theme::ROW_HEIGHT))
            .px_3()
            .whitespace_nowrap()
            .text_sm();
        if offset == 0 {
            let status = project.changes.status(path);
            let mut header = line
                .bg(rgb(theme::TAB_ACTIVE))
                .gap_3()
                .border_t_1()
                .border_color(rgb(theme::BORDER))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(kind_color(diff.kind)))
                        .child(diff.kind),
                )
                .child(path.clone())
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x80c990))
                        .child(format!("+{}", diff.added)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xff958a))
                        .child(format!("-{}", diff.removed)),
                )
                .child(div().flex_1());
            if status == ReviewStatus::Changed {
                header = header.child(
                    div()
                        .text_xs()
                        .text_color(rgb(kind_color(diff.kind)))
                        .child("Changed again"),
                );
            }
            header = header.child(
                div()
                    .id(("header-action", row))
                    .child(self.mark_button(path, cx)),
            );
            return header.into_any_element();
        }
        if let Some(note) = &diff.note {
            return line
                .text_color(rgb(theme::TEXT_MUTED))
                .child(note.clone())
                .into_any_element();
        }
        let (background, text) = match &diff.lines[offset - 1] {
            DiffLine::Header(s) => (theme::DIFF_HEADER, format!("  {s}")),
            DiffLine::Context { old, new, text } => (
                theme::EDITOR,
                format!("{:>5} {:>5}    {text}", old + 1, new + 1),
            ),
            DiffLine::Added { new, text } => {
                (theme::DIFF_ADDED, format!("      {:>5}  + {text}", new + 1))
            }
            DiffLine::Removed { old, text } => (
                theme::DIFF_REMOVED,
                format!("{:>5}        - {text}", old + 1),
            ),
        };
        line.bg(rgb(background))
            .when(project.hunk == Some(row), |d| d.bg(rgb(0x184e70)))
            .font_family(theme::MONO_FONT)
            .child(text)
            .into_any_element()
    }

    fn review(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        if let Some(source) = &p.source {
            return self.source_view(source, cx);
        }
        let message = if p.loading() {
            Some("Reading changes...".to_owned())
        } else if p.error.is_some() && p.changes.files().is_empty() {
            Some("Waiting for the repository to become available.".to_owned())
        } else if p.changes.files().is_empty() {
            Some(
                "No changes from the starting commit. Saved edits will appear here automatically."
                    .into(),
            )
        } else if p.layout.rows == 0 {
            Some("All caught up. Use All changes to revisit reviewed files.".into())
        } else {
            None
        };
        if let Some(message) = message {
            return div()
                .flex_1()
                .p_4()
                .text_sm()
                .child(message)
                .into_any_element();
        }
        if p.focused {
            return self.compare(cx);
        }
        div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                uniform_list(
                    ("review", self.active),
                    p.layout.rows,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|row| this.row(row, cx)).collect()
                    }),
                )
                .track_scroll(&p.scroll)
                .with_width_from_item(Some(p.layout.widest))
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .size_full(),
            )
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.measure(window, cx);
        let p = self.current();
        let width = f32::from(window.viewport_size().width);
        let height = f32::from(window.viewport_size().height);
        let side_width = if self.sidebar {
            self.side_width
                .unwrap_or((width * 0.28).clamp(238., 315.))
                .clamp(SIDEBAR_MIN, (width * 0.6).max(SIDEBAR_MIN))
        } else {
            0.
        };
        let compact = width - side_width < 775.;
        let full = p.dock.open && p.dock.full;
        let footer = div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(25.))
            .flex_none()
            .bg(rgb(theme::SIDEBAR))
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .px_3()
            .text_xs()
            .text_color(rgb(theme::TEXT_MUTED))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(p.path.display().to_string()),
            )
            .when(!p.changes.base.is_empty(), |d| {
                d.child(format!("{}  ·  {:.8}", p.changes.branch, p.changes.base))
            })
            .when(!full && !p.loading() && p.error.is_none(), |d| {
                d.child(separator())
                    .child(format!(
                        "{} of {} reviewed",
                        p.layout.reviewed,
                        p.changes.files().len()
                    ))
                    .child(
                        div()
                            .text_color(rgb(0x7ddba8))
                            .child(format!("+{}", p.layout.added)),
                    )
                    .child(
                        div()
                            .text_color(rgb(0xff928c))
                            .child(format!("-{}", p.layout.removed)),
                    )
            })
            .child(
                div()
                    .text_color(rgb(if p.error.is_some() {
                        0xff958a
                    } else {
                        0x80c990
                    }))
                    .child(if p.error.is_some() {
                        "Retrying"
                    } else if p.loading() {
                        "Opening"
                    } else if p.watch.is_some() {
                        "● Live"
                    } else {
                        "Polling"
                    }),
            );
        div()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextChange, _, cx| this.navigate(false, cx)))
            .on_action(cx.listener(|this, _: &PreviousChange, _, cx| this.navigate(true, cx)))
            .on_action(cx.listener(Self::add_project))
            .on_action(cx.listener(Self::new_shell)).on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let Some(drag) = this.drag else { return };
                if event.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    cx.notify();
                    return;
                }
                let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                match drag {
                    Drag::Sidebar => this.side_width = Some(resize_sidebar(x, width)),
                    Drag::Dock => this.dock_height = resize_dock(y, height),
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .when(self.drag == Some(Drag::Sidebar), |d| d.cursor_col_resize())
            .when(self.drag == Some(Drag::Dock), |d| d.cursor_row_resize())
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme::SIDEBAR))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::UI_FONT)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar, |d| {
                        d.child(self.sidebar_view(side_width, cx))
                            .child(resize_handle(Drag::Sidebar, self.drag, cx))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .bg(rgb(theme::EDITOR))
                            // Codex frames the work area as a rounded card on the sidebar.
                            .when(self.sidebar, |d| {
                                d.rounded_tl(px(10.))
                                    .border_l_1()
                                    .border_t_1()
                                    .border_color(rgb(theme::BORDER))
                            })
                            .when(!full,|d|d.child(self.toolbar(compact,cx)).child(self.task_panel(cx)).child(self.feedback_view(cx))
                            .when_some(p.save_error.as_ref().or(p.changes.storage_error.as_ref()), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(0xf2c478))
                                .child(error.clone())))
                            .when_some(p.changes.guide_error.as_ref(), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(0xf2c478))
                                .child(format!("Agent suggestions unavailable. Showing local priorities. {error}"))))
                            .when_some(p.error.as_ref(), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(0xff958a))
                                .child(format!("Review unavailable or stale. Retrying automatically. {error}"))))
                            .child(self.review(cx)))
                            .child(self.terminal_view(compact,cx)),
                    ),
            )
            .child(footer)
    }
}

const SIDEBAR_MIN: f32 = 180.;
const DOCK_MIN: f32 = 120.;
/// Height of the status bar under the dock.
const FOOTER: f32 = 25.;

/// Which split the pointer is dragging.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Drag {
    Sidebar,
    Dock,
}

/// The sidebar starts at the window's left edge, so its width is the pointer x.
fn resize_sidebar(x: f32, window_width: f32) -> f32 {
    x.clamp(SIDEBAR_MIN, (window_width * 0.6).max(SIDEBAR_MIN))
}

/// The dock sits on the status bar, so its height runs from the pointer to the footer.
pub(super) fn resize_dock(y: f32, window_height: f32) -> f32 {
    let max = (window_height - FOOTER - 140.).max(DOCK_MIN);
    (window_height - FOOTER - y).clamp(DOCK_MIN, max)
}

/// A thin split bar. Drag to resize, double-click to restore the default size.
pub(super) fn resize_handle(
    drag: Drag,
    active: Option<Drag>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let lit = active == Some(drag);
    let bar = div()
        .id(match drag {
            Drag::Sidebar => "resize-sidebar",
            Drag::Dock => "resize-dock",
        })
        .flex_none()
        .when(lit, |d| d.bg(rgb(theme::ACCENT)))
        .hover(|d| d.bg(rgb(theme::ACCENT)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count >= 2 {
                    match drag {
                        Drag::Sidebar => this.side_width = None,
                        Drag::Dock => this.dock_height = DOCK_DEFAULT,
                    }
                    this.drag = None;
                } else {
                    this.drag = Some(drag);
                }
                cx.notify();
            }),
        )
        .tooltip(|w, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Drag to resize. Double-click to reset.")
                .build(w, cx)
        });
    match drag {
        Drag::Sidebar => bar.w(px(3.)).h_full().cursor_col_resize(),
        Drag::Dock => bar.h(px(3.)).w_full().cursor_row_resize(),
    }
}

pub(super) const DOCK_DEFAULT: f32 = 332.;

#[cfg(test)]
mod resize_tests {
    use super::{resize_dock, resize_sidebar, DOCK_MIN, FOOTER, SIDEBAR_MIN};

    #[test]
    fn splits_follow_the_pointer_within_limits() {
        assert_eq!(resize_sidebar(300., 1600.), 300.);
        assert_eq!(resize_sidebar(20., 1600.), SIDEBAR_MIN);
        assert_eq!(resize_sidebar(1500., 1000.), 600.);
        // 1000 high window: footer at 975, pointer at 575 leaves a 400 dock.
        assert_eq!(resize_dock(575., 1000.), 400.);
        assert_eq!(resize_dock(970., 1000.), DOCK_MIN);
        assert_eq!(resize_dock(0., 1000.), 1000. - FOOTER - 140.);
        assert_eq!(resize_dock(0., 200.), DOCK_MIN);
    }
}
