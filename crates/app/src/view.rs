use super::*;
use gpui_kit::prelude::FluentBuilder;
use store_code_core::review::ReviewStatus;
use store_code_git::diff::DiffLine;

pub(super) fn button(label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(label)
        .flex()
        .items_center()
        .h(px(28.))
        .px_2()
        .rounded_md()
        .text_sm()
        .whitespace_nowrap()
        .cursor_pointer()
        .bg(rgb(if active {
            theme::SELECTION
        } else {
            theme::SIDEBAR
        }))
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
                    let tag = if block.notes.is_empty() {
                        block.label
                    } else {
                        "Agent"
                    };
                    format!("{}  ·  {}", tag, step + 1)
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
        let index = self.active;
        div()
            .id(("path", i))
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

    fn sidebar_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .px_3()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(theme::HOVER)))
                    .when(i == self.active, |d| {
                        d.bg(rgb(theme::SELECTION))
                            .border_l_2()
                            .border_color(rgb(0x80baff))
                    })
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(div().text_xs().text_color(rgb(0xabb9c8)).child(badge))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active = i;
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
            .w(px(315.))
            .flex_none()
            .flex()
            .flex_col()
            .text_sm()
            .bg(rgb(theme::SIDEBAR))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .h(px(49.))
                    .child(div().text_xs().text_color(rgb(0xb5bbc4)).child("PROJECTS"))
                    .child(
                        button("+  Add project", false)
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
            .child(
                div()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("•  Pending      ↻  Changed again      ✓  Reviewed"),
            )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.current();
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(49.))
            .flex_none()
            .px_3()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .mr_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Review"),
            );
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
        if !p.loading() && p.error.is_none() {
            bar = bar
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!(
                            "{} of {} reviewed",
                            p.layout.reviewed,
                            p.changes.files().len()
                        )),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x80c990))
                        .child(format!("+{}", p.layout.added)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xff958a))
                        .child(format!("-{}", p.layout.removed)),
                );
        }
        bar = bar.child(div().flex_1());
        if p.focused && !p.expanded && p.layout.agent_count > 0 && p.source.is_none() {
            let local_count = p.layout.picks.len() - p.layout.agent_count;
            for (local, label, count) in [
                (false, "Agent picks", p.layout.agent_count),
                (true, "Local checks", local_count),
            ] {
                if count == 0 {
                    continue;
                }
                bar = bar.child(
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
        bar.child(
            div()
                .text_xs()
                .px_2()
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
        )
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
        .bg(rgb(if reviewed { 0x244037 } else { 0x225e96 }))
        .text_color(rgb(0xffffff))
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.active != index {
                return;
            }
            let p = &mut this.projects[index];
            if p.mark_generation == version {
                p.mark(&path);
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

    fn terminal_view(&self) -> impl IntoElement {
        let p = self.current();
        let mut body = div()
            .h(px(230.))
            .flex_none()
            .overflow_hidden()
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::PANEL))
            .px_3()
            .text_sm()
            .child(div().py_1().text_xs().child("TERMINAL   /   Read-only"));
        if let Some(error) = &p.terminal_error {
            body = body.child(error.clone());
        }
        body.child(
            div().font_family(theme::MONO_FONT).children(
                p.screen
                    .iter()
                    .map(|line| div().h(px(19.)).whitespace_nowrap().child(line.clone())),
            ),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.current();
        let footer = div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(24.))
            .flex_none()
            .bg(rgb(theme::STATUS_BAR))
            .px_3()
            .text_xs()
            .text_color(rgb(0xffffff))
            .child(
                div()
                    .id("sidebar")
                    .cursor_pointer()
                    .child("Projects  Ctrl+B")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_sidebar(&ToggleSidebar, window, cx)
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .child(p.path.display().to_string()),
            )
            .when(!p.changes.base.is_empty(), |d| {
                d.child(format!(
                    "{}    Base {:.8}",
                    p.changes.branch, p.changes.base
                ))
            })
            .child(
                div()
                    .id("terminal")
                    .cursor_pointer()
                    .child("Terminal  Ctrl+J")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_terminal(&ToggleTerminal, window, cx)
                    })),
            );
        div()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextChange, _, cx| this.navigate(false, cx)))
            .on_action(cx.listener(|this, _: &PreviousChange, _, cx| this.navigate(true, cx)))
            .on_action(cx.listener(Self::add_project))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::toggle_sidebar))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme::EDITOR))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::UI_FONT)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar, |d| d.child(self.sidebar_view(cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(self.toolbar(cx))
                            .when_some(p.changes.guide_error.as_ref(), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(0xf2c478))
                                .child(format!("Agent suggestions unavailable. Showing local priorities. {error}"))))
                            .when_some(p.error.as_ref(), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(0xff958a))
                                .child(format!("Review unavailable or stale. Retrying automatically. {error}"))))
                            .child(self.review(cx))
                            .when(p.terminal_open, |d| d.child(self.terminal_view())),
                    ),
            )
            .child(footer)
    }
}
