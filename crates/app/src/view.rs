use super::*;
use crate::controls::{glyph, icon_button, separator};
use crate::motion::{self, hover, Hover};
use crate::splash;
use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::component::input::{Enter, Input};
use gpui_kit::component::{tooltip::Tooltip, IconName};
use gpui_kit::prelude::FluentBuilder;
use store_code_core::review::ReviewStatus;
use store_code_git::diff::DiffLine;
use store_code_git::plan::{file_level, Level};

pub(super) fn button(label: &'static str, active: bool) -> Hover {
    hover(label)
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
        .text_color(rgb(if active { 0xffffff } else { theme::TEXT_MUTED }))
        .child(label)
}

/// Group buttons that allow one selection at a time.
pub(super) fn segment() -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(8.))
        .bg(rgb(theme::SURFACE))
}

/// One choice in a [`segment`].
pub(super) fn segment_button(label: &'static str, active: bool) -> Hover {
    button(label, active).h(px(24.)).rounded(px(6.))
}

pub(super) fn kind_color(kind: &str) -> u32 {
    match kind {
        "Added" => theme::SUCCESS,
        "Modified" => theme::WARNING,
        "Deleted" | "Unavailable" => theme::DANGER,
        "Back to base" => theme::ACCENT,
        _ => theme::TEXT_MUTED,
    }
}

impl Workspace {
    fn file_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        if p.all_files {
            return self.tree_row(i, cx);
        }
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
                        let label = p
                            .focus_topics
                            .as_ref()
                            .filter(|_| !p.expanded)
                            .and_then(|selected| block.topics.iter().find(|t| selected.contains(t)))
                            .map_or(block.label, |topic| topic.label());
                        format!("{label} · Step {}", step + 1)
                    }
                })
                .unwrap_or_default()
        } else {
            dir.to_owned()
        };
        let path = path.to_owned();
        let document = store_code_core::document::untracked(&path);
        let status = (!clean && !document).then(|| p.changes.status(&path));
        let mark = status.map_or("", ReviewStatus::glyph);
        let description = match status {
            Some(status) => status.description(),
            None if document => "Document, not tracked for review",
            None => "Unchanged",
        };
        // Only prioritize pending changes.
        let pending = matches!(status, Some(ReviewStatus::Pending | ReviewStatus::Changed));
        let level = pending.then(|| {
            let steps = &p.changes.diff(&path, p.since).blocks;
            let step = in_focus.then(|| steps.get(p.picks()[i].block)).flatten();
            step.map_or_else(|| file_level(&path, steps), |step| step.level())
        });
        let mut hint = format!("{path}   ·   {kind}   ·   {description}");
        if let Some(level) = level {
            hint += &format!("\n{} priority. {}.", level.label(), level.reason());
        }
        let relation = p.relation(&path).map(str::to_owned);
        if let Some(reason) = &relation {
            hint += &format!("\nRelated to this change. {reason}.");
        }
        // Show the change type by color and name it in the tooltip.
        let letter = match kind {
            "Added" => "A",
            "Modified" => "M",
            "Deleted" => "D",
            "Back to base" => "R",
            _ => "",
        };
        let index = self.active;
        hover(("path", i))
            .radius(px(6.))
            .rounded(px(6.))
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(FILE_ROW))
            .border_l_2()
            .border_color(rgba(0))
            .when(relation.is_some(), |d| {
                d.border_color(rgb(theme::ACCENT)).bg(rgb(theme::SURFACE))
            })
            .when(active, |d| d.bg(rgb(theme::SELECTION)))
            .cursor_pointer()
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .text_color(rgb(theme::ACCENT))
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
            .children(level.map(|level| {
                let (color, back) = match level {
                    Level::High => (theme::DANGER, theme::DANGER_BG),
                    Level::Medium => (theme::WARNING, theme::WARNING_BG),
                    Level::Low => (theme::TEXT_MUTED, theme::SURFACE),
                };
                div()
                    .flex_none()
                    .px_1()
                    .rounded(px(4.))
                    .text_xs()
                    .bg(rgb(back))
                    .text_color(rgb(color))
                    .child(level.label())
            }))
            .child(
                div()
                    .text_xs()
                    .flex_none()
                    .text_color(rgb(kind_color(kind)))
                    .child(if letter.is_empty() { kind } else { letter }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.active != index {
                    return;
                }
                let p = &mut this.projects[index];
                if in_focus && version == p.mark_generation {
                    p.open_pick(i);
                    cx.notify();
                } else if crate::pictures::raster(&path) {
                    this.show_source(path.clone(), None, window, cx);
                } else if p.changes.has_change(&path) {
                    p.open_change(&path);
                    cx.notify();
                } else if p.changes.unchanged.binary_search(&path).is_ok() {
                    this.show_source(path.clone(), None, window, cx);
                }
            }))
            .into_any_element()
    }

    /// One folder or file in the tree.
    fn tree_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        use store_code_core::tree::Entry;
        let p = self.current();
        let Some(row) = p.tree.get(i) else {
            return div().into_any_element();
        };
        let index = self.active;
        let indent = px(4. + 14. * row.depth as f32);
        let base = hover(("tree", i))
            .radius(px(6.))
            .rounded(px(6.))
            .flex()
            .w_full()
            .items_center()
            .gap_1()
            .pl(indent)
            .pr_2()
            .h(px(TREE_ROW))
            .cursor_pointer();
        match &row.entry {
            Entry::Folder {
                path,
                label,
                open,
                changed,
                ignored,
            } => {
                let hint = match *changed {
                    0 => path.clone(),
                    1 => format!("{path}\n1 changed file"),
                    n => format!("{path}\n{n} changed files"),
                };
                let path = path.clone();
                let ignored = *ignored;
                base.tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .child(
                        div()
                            .flex_none()
                            .w(px(16.))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(glyph(if *open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })),
                    )
                    .child(
                        gpui_kit::component::Icon::new(crate::icons::folder_icon(*open))
                            .size(px(16.))
                            .flex_none()
                            .text_color(rgb(if ignored {
                                theme::TEXT_FAINT
                            } else {
                                theme::TEXT_MUTED
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ml_1()
                            .when(ignored, |d| d.text_color(rgb(theme::TEXT_FAINT)))
                            .child(label.clone()),
                    )
                    .when(*changed > 0, |d| {
                        d.child(div().size(px(6.)).rounded(px(3.)).bg(rgb(theme::WARNING)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.active == index {
                            this.open_folder(index, path.clone(), ignored, cx);
                        }
                    }))
                    .into_any_element()
            }
            Entry::File {
                path,
                name,
                ignored,
            } => {
                let ignored = *ignored;
                let (icon, icon_color) =
                    crate::icons::file_icon(store_code_core::tree::file_kind(name));
                let changed = p.changes.has_change(path);
                let kind = if changed {
                    p.changes.diff(path, false).kind
                } else {
                    "Unchanged"
                };
                let letter = match kind {
                    "Added" => "A",
                    "Modified" => "M",
                    "Deleted" => "D",
                    "Back to base" => "R",
                    "Unavailable" => "!",
                    _ => "",
                };
                let active =
                    p.source.as_ref().map(|s| &s.path).or(p.selected.as_ref()) == Some(path);
                // Match the review queue marks for files tracked for review.
                let status = (changed && !store_code_core::document::untracked(path))
                    .then(|| p.changes.status(path));
                let mut hint = format!("{path}   ·   {kind}");
                if let Some(status) = status {
                    hint += &format!("   ·   {}", status.description());
                }
                let relation = p.relation(path);
                if let Some(reason) = relation {
                    hint += &format!("\nRelated to this change. {reason}.");
                }
                let path = path.clone();
                base.border_l_2()
                    .border_color(rgba(0))
                    .when(relation.is_some(), |d| {
                        d.border_color(rgb(theme::ACCENT)).bg(rgb(theme::SURFACE))
                    })
                    .when(active, |d| d.bg(rgb(theme::SELECTION)))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    // Align files under the folder name.
                    .child(div().flex_none().w(px(16.)))
                    .child(
                        gpui_kit::component::Icon::new(icon)
                            .size(px(16.))
                            .flex_none()
                            .text_color(rgb(icon_color))
                            .when(ignored, |i| i.text_color(rgb(theme::TEXT_FAINT))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ml_1()
                            .text_color(rgb(if changed {
                                kind_color(kind)
                            } else if ignored {
                                theme::TEXT_FAINT
                            } else {
                                theme::TEXT
                            }))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .text_color(rgb(theme::ACCENT))
                            .child(status.map_or("", ReviewStatus::glyph)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(kind_color(kind)))
                            .child(letter),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.active != index {
                            return;
                        }
                        let p = &mut this.projects[index];
                        // Open docs in read mode. Keep their diffs in All changes.
                        let read = store_code_core::document::untracked(&path)
                            && !matches!(kind, "Deleted" | "Unavailable")
                            || crate::pictures::raster(&path);
                        if p.changes.has_change(&path) && !read {
                            p.open_change(&path);
                            cx.notify();
                        } else {
                            this.show_source(path.clone(), None, window, cx);
                        }
                    }))
                    .into_any_element()
            }
        }
    }

    fn sidebar_view(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.current();
        // Keep long lists from pushing the project divider up.
        let mut projects = div()
            .id("projects")
            .flex_none()
            .max_h(px(190.))
            .overflow_y_scroll();
        let open = self.projects.iter().filter(|p| !p.closed).count();
        let mut position = 0;
        for (i, p) in self.projects.iter().enumerate() {
            if p.closed {
                continue;
            }
            position += 1;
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
            } else if p.layout.markable == 0 {
                "Up to date".into()
            } else {
                format!("{} pending", p.layout.markable)
            };
            let mut hint = p.path.display().to_string();
            if !p.changes.branch.is_empty() {
                hint += &format!("\nBranch {}", p.changes.branch);
            }
            if position <= 9 {
                hint += &format!("\n{}{position}", chrome::shortcut("Ctrl+", "⌘"));
            }
            projects = projects.child(
                hover(("project", i))
                    .group("project-row")
                    .radius(px(6.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(32.))
                    .mx_2()
                    .px_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(i == self.active, |d| d.bg(rgb(theme::SELECTION)))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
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
                                .text_color(rgb(theme::ACCENT))
                                .child(glyph(IconName::SquareTerminal))
                                .tooltip(move |w, cx| Tooltip::new(info.clone()).build(w, cx)),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(badge),
                    )
                    .when(open > 1, |d| {
                        d.child(
                            icon_button(
                                ("remove-project", i),
                                IconName::Close,
                                "Remove from list (files stay on disk)",
                            )
                            .size(px(22.))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .when(self.removing != Some(i), |b| {
                                b.invisible().group_hover("project-row", |s| s.visible())
                            })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_project(i, cx);
                                },
                            )),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_project(i, window, cx);
                    })),
            );
            if self.removing == Some(i) {
                let running = p.dock.running();
                projects = projects.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .mx_2()
                        .mt_1()
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .text_xs()
                        .bg(rgb(theme::DANGER_BG))
                        .child(div().flex_1().child(if p.unsaved() > 0 {
                            "Remove, discard unsaved edits and end sessions?".to_owned()
                        } else {
                            format!(
                                "Remove and end {running} running session{}?",
                                if running == 1 { "" } else { "s" }
                            )
                        }))
                        .child(
                            button("Remove", false)
                                .h(px(22.))
                                .text_color(rgb(theme::DANGER))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.close_project(i, cx)),
                                ),
                        )
                        .child(button("Keep", false).h(px(22.)).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.removing = None;
                                cx.notify();
                            },
                        ))),
                );
            }
        }
        let shown = current.changes.files().len() + current.changes.unchanged.len();
        let n = if current.all_files {
            current.tree.len()
        } else if current.focused {
            current.picks().len()
        } else {
            current.layout.sections.len()
        };
        let mut views = segment();
        for (all, label) in [(false, "Review queue"), (true, "Folder")] {
            views = views.child(segment_button(label, all == current.all_files).on_click(
                cx.listener(move |this, _, _, cx| {
                    let p = &mut this.projects[this.active];
                    p.all_files = all;
                    if !all {
                        p.source = None;
                    }
                    p.file_scroll = UniformListScrollHandle::new();
                    if all {
                        let index = this.active;
                        this.load_ignored(index, cx);
                    }
                    cx.notify();
                }),
            ));
        }
        let by_priority = current.by_priority;
        // Focus picks are already in priority order.
        let picking = current.focused && !current.expanded;
        let sort = (!current.all_files && !picking).then(|| {
            icon_button(
                "sort-priority",
                crate::icons::extra(gpui_kit::assets::IconName::ArrowDownWideNarrow),
                if by_priority {
                    "Sorted by priority. Click to sort by path."
                } else {
                    "Sorted by path. Click to sort by priority."
                },
            )
            .text_color(rgb(if by_priority {
                theme::ACCENT
            } else {
                theme::TEXT_MUTED
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                let p = &mut this.projects[this.active];
                p.by_priority = !p.by_priority;
                p.rebuild();
                this.save_session(cx);
                cx.notify();
            }))
        });
        let tabs = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .mx_2()
            .mt_2()
            .mb_1()
            .child(views)
            .child(div().flex_1())
            .children(sort)
            .child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(if current.all_files { shown } else { n }.to_string()),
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
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .h(px(44.))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Projects"),
                    )
                    .child(
                        icon_button(
                            "new-project",
                            IconName::Plus,
                            "Create a new local Git project",
                        )
                        .when(width >= 216., |b| {
                            b.w_auto().px_2().gap_1().child("New project")
                        })
                        .text_sm()
                        .on_click(
                            cx.listener(|this, _, w, cx| this.new_project(&NewProject, w, cx)),
                        ),
                    )
                    .child(
                        icon_button(
                            "add-project",
                            IconName::FolderOpen,
                            chrome::shortcut("Add project (Ctrl+O)", "Add project (⌘O)"),
                        )
                        .when(width >= 300., |b| {
                            b.w_auto().px_2().gap_1().child("Add project")
                        })
                        .text_sm()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.add_project(&AddProject, w, cx)),
                        ),
                    ),
            )
            .when_some(self.new_project_name.as_ref(), |d, input| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .px_3()
                        .pb_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("Create a folder with local Git."),
                        )
                        .child(
                            div()
                                .capture_action(cx.listener(|this, _: &Enter, w, cx| {
                                    cx.stop_propagation();
                                    this.choose_location(w, cx);
                                }))
                                .child(Input::new(input)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    button("Choose location", true)
                                        .bg(rgb(theme::PRIMARY))
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.choose_location(w, cx)
                                        })),
                                )
                                .child(
                                    icon_button(
                                        "cancel-project",
                                        IconName::Close,
                                        "Cancel new project",
                                    )
                                    .on_click(cx.listener(
                                        |this, _, w, cx| {
                                            this.new_project_name = None;
                                            this.folder_error = None;
                                            w.focus(&this.focus, cx);
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                )
            })
            .when_some(self.folder_error.as_ref(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_color(rgb(theme::DANGER))
                        .child(err.clone()),
                )
            })
            .child(projects)
            // Share the divider so it stays put across modes.
            .child(
                div()
                    .flex_none()
                    .h(px(1.))
                    .mx_2()
                    .mt_2()
                    .bg(rgb(theme::BORDER)),
            )
            .when(current.dock.orchestrate, |d| {
                d.child(self.orchestrate_sidebar(cx))
            })
            .when(!current.dock.orchestrate, |d| {
                d.child(tabs)
                    .child(
                        // Shrink in short windows so the button below stays visible.
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .h(px(list_height(n, current.all_files)))
                            .child(motion::enter(
                                ElementId::Name(
                                    format!("paths-{}-{}", self.active, current.all_files).into(),
                                ),
                                uniform_list(
                                    ("paths", self.active),
                                    n,
                                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                        range.map(|i| this.file_row(i, cx)).collect()
                                    }),
                                )
                                .track_scroll(&current.file_scroll)
                                .px_2()
                                .size_full(),
                            ))
                            .child(
                                Scrollbar::vertical(&current.file_scroll)
                                    .mode(ScrollbarMode::Always),
                            ),
                    )
                    .children(self.queue_empty())
                    .children(self.mark_all_row(cx))
            })
    }

    /// Explain an empty review queue.
    fn queue_empty(&self) -> Option<AnyElement> {
        let p = self.current();
        let rows = if p.focused {
            p.picks().len()
        } else {
            p.layout.sections.len()
        };
        if p.all_files || rows > 0 || p.loading() || p.error.is_some() {
            return None;
        }
        let message = if p.changes.files().is_empty() {
            "No changes yet."
        } else if p.layout.sections.is_empty() && p.since {
            "All caught up. Choose All changes to revisit."
        } else if p.focused && p.focus_topics.as_ref().is_some_and(|t| t.is_empty()) {
            "Check a Focus topic or choose Automatic."
        } else if p.focused && p.focus_topics.is_some() {
            "No steps match your Focus topics."
        } else if p.focused {
            "No decisions to check. Choose Show all steps or Continuous."
        } else {
            "No changes to show."
        };
        Some(
            div()
                .flex_none()
                .mx_3()
                .my_2()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(message)
                .into_any_element(),
        )
    }

    /// Confirm before marking all pending files, including unread ones.
    fn mark_all_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = self.active;
        let p = self.current();
        let count = p.layout.markable;
        if count == 0 || p.error.is_some() {
            return None;
        }
        let row = div().flex_none().flex().mx_2().my_2();
        if self.marking_all != Some(index) {
            return Some(
                row.child(
                    hover("mark-all")
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .h(px(32.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(theme::SELECTION))
                        .bg(rgb(theme::SURFACE))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .child(glyph(IconName::CircleCheck))
                        .child("Mark all files reviewed")
                        .tooltip(|w, cx| {
                            Tooltip::new("Start fresh. Only later edits will need review")
                                .build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.active == index {
                                this.marking_all = Some(index);
                                cx.notify();
                            }
                        })),
                )
                .into_any_element(),
            );
        }
        let version = p.mark_generation;
        Some(
            row.flex_col()
                .gap_2()
                .p_2()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(theme::SELECTION))
                .text_xs()
                .bg(rgb(theme::SURFACE))
                .child(div().child(if p.focused && p.focus_topics.is_some() {
                    format!("Mark all {count} files, including changes outside Focus?")
                } else {
                    format!(
                        "Mark {count} file{} reviewed?",
                        if count == 1 { "" } else { "s" }
                    )
                }))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("Mark all", false)
                                .flex_1()
                                .justify_center()
                                .h(px(26.))
                                .bg(rgb(theme::PRIMARY))
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    // Only mark the versions in this confirmation.
                                    if this.active != index
                                        || this.projects[index].mark_generation != version
                                    {
                                        return;
                                    }
                                    this.marking_all = None;
                                    this.projects[index].mark_all();
                                    this.save_marks(index, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            button("Cancel", false)
                                .flex_1()
                                .justify_center()
                                .h(px(26.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.marking_all = None;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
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
                        chrome::shortcut("Hide projects (Ctrl+B)", "Hide projects (⌘B)")
                    } else {
                        chrome::shortcut("Show projects (Ctrl+B)", "Show projects (⌘B)")
                    },
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_sidebar(&ToggleSidebar, window, cx)
                })),
            )
            .child(separator());
        let mut range = segment();
        for (since, label, about) in [
            (
                true,
                "Since review",
                "Show what changed since you last marked each file reviewed",
            ),
            (
                false,
                "All changes",
                "Show every change from the base, including reviewed files",
            ),
        ] {
            range = range.child(
                segment_button(label, p.since == since)
                    .tooltip(move |w, cx| Tooltip::new(about).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let p = &mut this.projects[this.active];
                        if p.since != since {
                            p.since = since;
                            p.rebuild();
                            this.save_session(cx);
                        }
                        cx.notify();
                    })),
            );
        }
        // Hide review filters in Orchestrate.
        let orchestrate = p.dock.orchestrate;
        if !orchestrate {
            bar = bar.child(range);
        }
        bar = bar.child(div().flex_1());
        let mut groups = segment();
        let has_groups = !orchestrate
            && p.focused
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
                    segment_button(label, (p.local_checks && local_count > 0) == local)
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
        let mut modes = segment();
        for (focused, label) in [(true, "Focus"), (false, "Continuous")] {
            modes = modes.child(
                segment_button(
                    label,
                    !orchestrate && p.focused == focused && p.source.is_none(),
                )
                .tooltip(move |w, cx| {
                    Tooltip::new(if focused {
                        chrome::shortcut(
                            "Review the riskiest steps one at a time (Alt+M)",
                            "Review the riskiest steps one at a time (⌃⌘M)",
                        )
                    } else {
                        chrome::shortcut(
                            "Review every change as one long diff (Alt+M)",
                            "Review every change as one long diff (⌃⌘M)",
                        )
                    })
                    .build(w, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_focused(focused, cx))),
            );
        }
        let waiting = self.needs_you();
        modes = modes.child(
            segment_button("Orchestrate", orchestrate)
                .gap_1()
                .when(waiting > 0, |b| {
                    b.child(
                        div()
                            .px_1()
                            .rounded(px(8.))
                            .text_xs()
                            .bg(rgb(theme::WARNING_BG))
                            .text_color(rgb(theme::WARNING))
                            .child(waiting.to_string()),
                    )
                })
                .tooltip(|w, cx| {
                    Tooltip::new("See what each agent is doing and what needs you").build(w, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| this.set_orchestrate(true, cx))),
        );
        bar = bar
            .children(self.unsaved_button(cx))
            .when(!orchestrate && p.focused && p.source.is_none(), |bar| {
                bar.child(self.focus_topics_button(compact, cx))
            })
            .child(modes)
            .child(self.settings_button(cx));
        div().flex_none().child(bar).children(secondary)
    }

    pub(super) fn mark_button(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let index = self.active;
        let p = self.current();
        let status = p.changes.status(path);
        if store_code_core::document::untracked(path) {
            return div().into_any_element();
        }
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
        .bg(rgb(if reviewed {
            theme::SUCCESS_BG
        } else {
            theme::PRIMARY
        }))
        .text_color(rgb(0xffffff))
        .tooltip(move |w, cx| {
            Tooltip::new(if reviewed {
                chrome::shortcut(
                    "Click to mark not reviewed (Ctrl+Enter)",
                    "Click to mark not reviewed (⌘Enter)",
                )
            } else {
                chrome::shortcut(
                    "Mark reviewed and go to the next file (Ctrl+Enter)",
                    "Mark reviewed and go to the next file (⌘Enter)",
                )
            })
            .build(w, cx)
        })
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
                        .text_color(rgb(theme::SUCCESS))
                        .child(format!("+{}", diff.added)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::DANGER))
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
            header = header.children(self.preview_button(path, cx));
            if !matches!(diff.kind, "Deleted" | "Unavailable") {
                header = header.children(self.read_button(path, cx));
                let path = path.clone();
                header = header.child(
                    icon_button(("edit-file", row), crate::icons::pencil(), "Edit file")
                        .size(px(22.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_source(path.clone(), Some(1), window, cx);
                        })),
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
        let diff_line = &diff.lines[offset - 1];
        let background = match diff_line {
            DiffLine::Header(_) => theme::DIFF_HEADER,
            DiffLine::Context { .. } => theme::EDITOR,
            DiffLine::Added { .. } => theme::DIFF_ADDED,
            DiffLine::Removed { .. } => theme::DIFF_REMOVED,
        };
        let (numbers, marker, code) = continuous_cells(diff_line);
        // Leave one space after the marker.
        let spans: Vec<_> = self
            .code_spans(path, diff_line)
            .into_iter()
            .map(|(range, style)| (range.start + 1..range.end + 1, style))
            .collect();
        let marker_color = match diff_line {
            DiffLine::Added { .. } => theme::SUCCESS,
            DiffLine::Removed { .. } => theme::DANGER,
            _ => theme::TEXT_FAINT,
        };
        line.bg(rgb(background))
            .when(project.hunk == Some(row), |d| {
                d.bg(rgb(theme::DIFF_CURRENT))
            })
            .font_family(theme::MONO_FONT)
            // Dim the line numbers and markers.
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme::TEXT_FAINT))
                    .child(numbers),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(marker_color))
                    .child(marker),
            )
            .when(matches!(diff_line, DiffLine::Header(_)), |d| {
                d.text_color(rgb(theme::TEXT_MUTED))
            })
            .child(StyledText::new(code).with_highlights(spans))
            .into_any_element()
    }

    fn review(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        if let Some(source) = &p.source {
            return self.source_view(source, cx);
        }
        let message = if p.loading() {
            Some("Reading changes...".to_owned())
        } else if p.error.as_deref().is_some_and(outside_git) && p.changes.files().is_empty() {
            Some(format!(
                "Choose New project to start or Add project ({}) to open a folder.",
                chrome::shortcut("Ctrl+O", "⌘O")
            ))
        } else if p.error.is_some() && p.changes.files().is_empty() {
            Some("Waiting for the repository to become available.".to_owned())
        } else if p.changes.files().is_empty() {
            Some("No changes yet. Saved edits will appear here automatically.".into())
        } else if p.layout.rows == 0 {
            Some(match p.layout.unreadable {
                0 => "All caught up. Use All changes to revisit reviewed files.".to_owned(),
                1 => {
                    "All caught up. 1 file has no text to review. See it in All changes.".to_owned()
                }
                n => format!(
                    "All caught up. {n} files have no text to review. See them in All changes."
                ),
            })
        } else {
            None
        };
        if let Some(message) = message {
            return div()
                .flex_1()
                .p_4()
                .text_sm()
                .child(if p.loading() {
                    motion::working("reading-changes", message, cx)
                } else {
                    message.into_any_element()
                })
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
        if self.current().reload {
            self.reload_source(false, window, cx);
        }
        self.track_pictures(window, cx);
        self.ghost_suggestion(window, cx);
        // Highlight requested rows right after this draw.
        let this = cx.entity();
        cx.defer(move |cx| {
            this.update(cx, |this, cx| {
                this.color_code(this.active, cx);
                this.relate(this.active, cx);
            });
        });
        let p = self.current();
        let width = f32::from(window.viewport_size().width);
        let height = f32::from(window.viewport_size().height);
        let full_side = self
            .side_width
            .unwrap_or((width * 0.28).clamp(238., 315.))
            .clamp(SIDEBAR_MIN, (width * 0.6).max(SIDEBAR_MIN));
        // Animate toggles. Follow the pointer during drags.
        let open = gpui_kit::base::motion::transition(
            "sidebar-open",
            if self.sidebar { 1f32 } else { 0. },
            gpui_kit::base::motion::Transition::new(motion::PANEL),
            window,
            cx,
        );
        let side_width = full_side * open;
        let intro = self.intro && !cx.reduce_motion();
        let orchestrating = p.dock.orchestrate;
        let review_key = ElementId::Name(
            format!(
                "review-{}-{}-{}-{}",
                self.active,
                p.focused,
                p.since,
                p.source.as_ref().map_or("", |s| s.path.as_str())
            )
            .into(),
        );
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
                        p.layout.reviewed + p.layout.markable
                    ))
                    .when(p.layout.unreadable > 0, |d| {
                        d.child(format!("{} not shown", p.layout.unreadable))
                    })
                    .child(
                        div()
                            .text_color(rgb(theme::SUCCESS))
                            .child(format!("+{}", p.layout.added)),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme::DANGER))
                            .child(format!("-{}", p.layout.removed)),
                    )
            })
            .child(self.usage_bar())
            .child(separator())
            .child(
                div()
                    .text_color(rgb(if p.error.is_some() {
                        theme::DANGER
                    } else {
                        theme::SUCCESS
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
        #[cfg(any(windows, target_os = "macos"))]
        let phone_overlay = self.phone_overlay(cx);
        #[cfg(not(any(windows, target_os = "macos")))]
        let phone_overlay = None::<AnyElement>;
        // Lets any selectable text in the window be highlighted and copied.
        let root = div().child(gpui_kit::base::TextSelectionLayer);
        #[cfg(any(windows, target_os = "macos"))]
        let root = root
            .on_action(cx.listener(Self::pair_phone))
            .on_action(cx.listener(Self::resume_phone))
            .on_action(cx.listener(Self::stop_phone));
        #[cfg(any(windows, target_os = "macos"))]
        let footer = footer.when_some(self.phone.as_ref(), |d, phone| {
            let status = if phone.paired.load(Ordering::Acquire) {
                "iPhone paired"
            } else {
                "Pairing iPhone"
            };
            d.child(
                button("Stop iPhone", false)
                    .text_color(rgb(theme::WARNING))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.stop_phone(&phone::StopPhone, window, cx);
                    })),
            )
            .child(status)
        });
        root
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextChange, _, cx| this.navigate(false, cx)))
            .on_action(cx.listener(|this, _: &PreviousChange, _, cx| this.navigate(true, cx)))
            .on_action(cx.listener(Self::add_project))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(Self::new_shell)).on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::save_file))
            .on_action(cx.listener(Self::mark_reviewed))
            .on_action(cx.listener(Self::toggle_focus_mode))
            .on_action(cx.listener(Self::close_source))
            .on_action(cx.listener(|this, _: &crate::FocusMessage, w, cx| this.focus_message(w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject1, w, cx| this.activate_nth(0, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject2, w, cx| this.activate_nth(1, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject3, w, cx| this.activate_nth(2, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject4, w, cx| this.activate_nth(3, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject5, w, cx| this.activate_nth(4, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject6, w, cx| this.activate_nth(5, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject7, w, cx| this.activate_nth(6, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject8, w, cx| this.activate_nth(7, w, cx)))
            .on_action(cx.listener(|this, _: &ActivateProject9, w, cx| this.activate_nth(8, w, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.close_popovers() {
                    cx.notify();
                }
            }))
            // Runs before the popovers see the press. See `popover_dismissed`.
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.popover_dismissed = None;
            }))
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
                        this.save_session(cx);
                        cx.notify();
                    }
                }),
            )
            .when(self.drag == Some(Drag::Sidebar), |d| d.cursor_col_resize())
            .when(self.drag == Some(Drag::Dock), |d| d.cursor_row_resize())
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme::SIDEBAR))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::UI_FONT)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(open > 0.001, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .overflow_hidden()
                                .w(px(side_width))
                                .opacity(open)
                                .child(self.sidebar_view(full_side, cx)),
                        )
                    })
                    .when(self.sidebar, |d| d.child(resize_handle(Drag::Sidebar, self.drag, cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .bg(rgb(theme::EDITOR))
                            // Round the workspace corners against the sidebar.
                            .when(self.sidebar, |d| {
                                d.rounded_tl(px(10.))
                                    .border_l_1()
                                    .border_t_1()
                                    .border_color(rgb(theme::BORDER))
                            })
                            .when(!full,|d|d.child(self.toolbar(compact,cx)).when(!orchestrating, |d| d.child(self.review_notes(cx)).child(self.feedback_view(cx)))
                            .when_some(p.save_error.as_ref().or(p.changes.storage_error.as_ref()), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(theme::WARNING))
                                .child(error.clone())))
                            .when_some(p.changes.guide_error.as_ref(), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(theme::WARNING))
                                .child(format!("Agent suggestions unavailable. Showing local priorities. {error}"))))
                            .when_some(p.error.as_ref().filter(|e| !outside_git(e) || !p.changes.files().is_empty()), |d,error|d.child(div().px_3().py_1().text_sm().text_color(rgb(theme::DANGER))
                                .child(format!("Review unavailable or stale. Retrying automatically. {error}"))))
                            .child(if orchestrating { self.orchestrate_view(width - side_width, cx) } else { motion::enter(review_key, self.review(cx)).into_any_element() }))
                            .child(self.terminal_view(compact,cx)),
                    )
                    .children(self.settings_panel(cx))
                    .with_animation("intro-reveal", Animation::new(motion::INTRO), move |d, t| {
                        if !intro {
                            return d;
                        }
                        let s = splash::frame(t);
                        d.opacity(0.2 + 0.8 * s.reveal).top(px((1. - s.reveal) * 8.))
                    }),
            )
            .child(footer)
            .children(phone_overlay)
            .when(intro, |d| d.child(splash::overlay(cx)))
    }
}

/// Fixed-width gutter (old line, new line, marker) followed by code.
fn continuous_cells(line: &DiffLine) -> (String, &'static str, String) {
    match line {
        DiffLine::Header(s) => (String::new(), "", format!("  {s}")),
        DiffLine::Context { old, new, text } => (
            format!("{:>5} {:>5}  ", old + 1, new + 1),
            " ",
            format!(" {text}"),
        ),
        DiffLine::Added { new, text } => {
            (format!("      {:>5}  ", new + 1), "+", format!(" {text}"))
        }
        DiffLine::Removed { old, text } => {
            (format!("{:>5}        ", old + 1), "-", format!(" {text}"))
        }
    }
}

const SIDEBAR_MIN: f32 = 180.;
const FILE_ROW: f32 = 30.;
const TREE_ROW: f32 = 26.;
/// The review queue scrolls past this many rows.
const QUEUE_ROWS: usize = 15;

/// Fit short lists. Cap the review queue, but let folders use the free space.
fn list_height(rows: usize, folders: bool) -> f32 {
    if folders {
        rows as f32 * TREE_ROW
    } else {
        rows.min(QUEUE_ROWS) as f32 * FILE_ROW
    }
}
const DOCK_MIN: f32 = 120.;
/// Status bar height below the dock.
const FOOTER: f32 = 25.;

/// Divider being dragged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Drag {
    Sidebar,
    Dock,
}

/// Measure sidebar width from the left edge.
fn resize_sidebar(x: f32, window_width: f32) -> f32 {
    x.clamp(SIDEBAR_MIN, (window_width * 0.6).max(SIDEBAR_MIN))
}

/// Measure dock height from the pointer to the footer.
pub(super) fn resize_dock(y: f32, window_height: f32) -> f32 {
    let max = (window_height - FOOTER - 140.).max(DOCK_MIN);
    (window_height - FOOTER - y).clamp(DOCK_MIN, max)
}

/// Drag to resize. Double-click to reset.
pub(super) fn resize_handle(
    drag: Drag,
    active: Option<Drag>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let lit = active == Some(drag);
    let bar = hover(match drag {
        Drag::Sidebar => "resize-sidebar",
        Drag::Dock => "resize-dock",
    })
    .radius(px(0.))
    .tint(theme::ACCENT, 1.)
    .flex_none()
    .when(lit, |d| d.bg(rgb(theme::ACCENT)))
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
                this.save_session(cx);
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

/// Keep a saved terminal height usable. Dragging limits it to the window.
pub(super) fn restored_dock(height: f32) -> f32 {
    height.clamp(DOCK_MIN, 4000.)
}

/// Check if the folder is outside a Git repo.
fn outside_git(error: &str) -> bool {
    error.contains("not a git repository")
}

#[cfg(test)]
mod resize_tests {
    #[test]
    fn only_a_missing_repository_gets_the_welcome_text() {
        assert!(super::outside_git(
            "git rev-parse --show-toplevel failed: fatal: not a git repository (or any of the parent directories): .git"
        ));
        assert!(!super::outside_git(
            "git failed: fatal: bad revision 'nope'"
        ));
    }

    use super::{
        continuous_cells, list_height, resize_dock, resize_sidebar, restored_dock, DiffLine,
        DOCK_MIN, FOOTER, SIDEBAR_MIN,
    };

    #[test]
    fn a_saved_terminal_height_stays_usable() {
        assert_eq!(restored_dock(410.), 410.);
        assert_eq!(restored_dock(0.), DOCK_MIN);
        assert_eq!(restored_dock(1e9), 4000.);
    }

    #[test]
    fn continuous_rows_keep_numbers_markers_and_code_aligned() {
        let cells = |line| {
            let (numbers, marker, code) = continuous_cells(&line);
            format!("{numbers}{marker}{code}")
        };
        let context = cells(DiffLine::Context {
            old: 103,
            new: 104,
            text: "x".into(),
        });
        let added = cells(DiffLine::Added {
            new: 104,
            text: "x".into(),
        });
        let removed = cells(DiffLine::Removed {
            old: 103,
            text: "x".into(),
        });
        // Keep the original row spacing.
        assert_eq!(context, "  104   105    x");
        assert_eq!(added, "        105  + x");
        assert_eq!(removed, "  104        - x");
        assert_eq!(context.find('x'), added.find('x'));
        assert_eq!(added.find('x'), removed.find('x'));
        assert_eq!(continuous_cells(&DiffLine::Header("@@".into())).0, "");
    }

    #[test]
    fn only_the_review_queue_stops_growing() {
        assert_eq!(list_height(0, false), 0.);
        assert_eq!(list_height(7, false), 210.);
        assert_eq!(list_height(15, false), 450.);
        assert_eq!(list_height(400, false), 450.);
        assert_eq!(list_height(400, true), 10_400.);
    }

    #[test]
    fn splits_follow_the_pointer_within_limits() {
        assert_eq!(resize_sidebar(300., 1600.), 300.);
        assert_eq!(resize_sidebar(20., 1600.), SIDEBAR_MIN);
        assert_eq!(resize_sidebar(1500., 1000.), 600.);
        // The footer starts at 975. Dragging to 575 leaves 400px.
        assert_eq!(resize_dock(575., 1000.), 400.);
        assert_eq!(resize_dock(970., 1000.), DOCK_MIN);
        assert_eq!(resize_dock(0., 1000.), 1000. - FOOTER - 140.);
        assert_eq!(resize_dock(0., 200.), DOCK_MIN);
    }
}
