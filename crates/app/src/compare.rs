//! Keep both sides of the change in sync as you scroll.
use super::*;
use crate::controls::{icon_button, separator};
use gpui_kit::component::{tooltip::Tooltip, IconName};

const COMMENT_WIDTH: f32 = 28.;
use crate::{
    project::SourcePreview,
    syntax::Spans,
    view::{button, kind_color},
};
use gpui_kit::prelude::FluentBuilder;
use std::ops::Range;
use store_code_core::review::ReviewStatus;
use store_code_git::{changeset::FileDiff, diff::DiffLine, surround::View};

fn code_cell(
    line: Option<&DiffLine>,
    before: bool,
    span: Option<Range<usize>>,
    syntax: Spans,
) -> Div {
    let cell = div()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h(px(theme::ROW_HEIGHT))
        .items_start()
        .whitespace_normal()
        .border_l_2()
        .border_color(rgb(theme::EDITOR))
        .font_family(theme::MONO_FONT)
        .text_sm();
    let (number, text, accent) = match line {
        Some(DiffLine::Context { old, new, text }) => {
            (if before { *old } else { *new }, text, None)
        }
        Some(DiffLine::Removed { old, text }) => (*old, text, Some(theme::DANGER)),
        Some(DiffLine::Added { new, text }) => (*new, text, Some(theme::SUCCESS)),
        _ => return cell.bg(rgb(theme::PANEL)),
    };
    let plain = syntax.is_empty();
    let word = span.filter(|s| !s.is_empty()).map(|range| {
        (
            range,
            HighlightStyle {
                background_color: Some(
                    rgb(if before {
                        theme::DIFF_REMOVED_WORD
                    } else {
                        theme::DIFF_ADDED_WORD
                    })
                    .into(),
                ),
                // Keep syntax colors visible under the highlight.
                color: plain.then(|| rgb(0xffffff).into()),
                ..Default::default()
            },
        )
    });
    let styled = StyledText::new(text.clone()).with_highlights(combine_highlights(syntax, word));
    cell.when_some(accent, |d, c| {
        d.border_color(rgb(c)).bg(rgb(if before {
            theme::DIFF_REMOVED
        } else {
            theme::DIFF_ADDED
        }))
    })
    .child(
        div()
            .w(px(60.))
            .flex_none()
            .text_right()
            .pr_3()
            .text_color(rgb(accent.unwrap_or(theme::TEXT_FAINT)))
            .child((number + 1).to_string()),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .pr_2()
            .overflow_hidden()
            .child(styled),
    )
}

fn pair_row(
    diff: &FileDiff,
    block: usize,
    view: &View,
    i: usize,
    syntax: impl Fn(&DiffLine) -> Spans,
) -> Div {
    let colors = |line: Option<&DiffLine>| line.map(&syntax).unwrap_or_default();
    let line = |i: usize| &view.lines[i];
    let pair = &view.rows[i];
    let flagged = matches!(pair.after.map(line),Some(DiffLine::Added{new,..}) if diff.blocks[block].notes.iter().any(|(n,_)|*n==*new as usize+1));
    div()
        .flex()
        .w_full()
        .min_h(px(theme::ROW_HEIGHT))
        .when(flagged, |d| d.border_y_1().border_color(rgb(theme::ACCENT)))
        .when(diff.kind != "Added", |d| {
            d.child(code_cell(
                pair.before.map(line),
                true,
                pair.before_span.clone(),
                colors(pair.before.map(line)),
            ))
        })
        .when(!matches!(diff.kind, "Added" | "Deleted"), |d| {
            d.child(div().w(px(1.)).bg(rgb(theme::BORDER)))
        })
        .when(diff.kind != "Deleted", |d| {
            d.child(code_cell(
                pair.after.map(line),
                false,
                pair.after_span.clone(),
                colors(pair.after.map(line)),
            ))
        })
}

impl Workspace {
    pub fn compare(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        let toggle = button(
            if p.expanded && p.focus_topics.is_some() {
                "Back to topics"
            } else if p.expanded {
                "Back to decisions"
            } else {
                "Show all steps"
            },
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            let p = &mut this.projects[this.active];
            p.expanded = !p.expanded;
            if p.expanded && p.selected.is_some() {
                p.reset_focus();
            } else {
                p.open_first_pick();
            }
            cx.notify();
        }));
        let Some(section) = p.selected_section() else {
            return div()
                .flex_1()
                .p_4()
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .child(match &p.focus_topics {
                    Some(topics) if topics.is_empty() => "No Focus topics selected.",
                    Some(_) => "No changes match your Focus topics.",
                    None => "No architecture or infrastructure decisions in Focus.",
                })
                .child("Choose Topics to change the filter or use Continuous for the full diff.")
                .child(toggle)
                .into_any_element();
        };
        let path = &section.path;
        let status = p.changes.status(path);
        let diff = p.changes.diff(path, p.since);
        let block = p.active_block();
        let total = p.picks().len();
        let step = diff.blocks.get(block);
        let name = path.rsplit('/').next().unwrap_or(path);
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .when(!dir.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(dir.to_owned()),
                        )
                    })
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(name.to_owned()),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(kind_color(diff.kind)))
                    .child(diff.kind),
            )
            .when(status == ReviewStatus::Changed, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::WARNING))
                        .child("Changed again"),
                )
            })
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
            .when(
                (diff.blocks.len() <= 1
                    && (p.show_full_step()
                        || step.is_none_or(|s| s.spotlight.len() == s.rows.len())))
                    || (diff.blocks.len() > 1 && p.on_last_step()),
                |d| d.child(self.mark_button(path, cx)),
            )
            .when(
                diff.blocks.len() > 1
                    || (!p.show_full_step()
                        && step.is_some_and(|s| s.spotlight.len() < s.rows.len())),
                |d| {
                    d.child(button("Review whole file", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            let p = &mut this.projects[this.active];
                            p.focused = false;
                            if let Some(section) = p.selected_section() {
                                p.scroll
                                    .scroll_to_item_strict(section.start, ScrollStrategy::Top);
                            }
                            cx.notify();
                        },
                    )))
                },
            );
        let mut panel = div().flex_1().flex().flex_col().min_h_0().child(title);
        let controls = div()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .border_y_1()
            .border_color(rgb(theme::BORDER))
            .when(total > 1, |d| {
                d.child(
                    icon_button(
                        "previous-change",
                        IconName::ChevronLeft,
                        "Previous change (Shift+F7)",
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(true, cx))),
                )
                .child(div().text_sm().child(format!(
                    "{} {} of {}",
                    if p.expanded {
                        "Step"
                    } else if p.focus_topics.is_some() {
                        "Match"
                    } else {
                        "Priority"
                    },
                    p.pick_position()
                        .map_or_else(|| "-".to_owned(), |i| (i + 1).to_string()),
                    total
                )))
                .child(
                    icon_button("next-change", IconName::ChevronRight, "Next change (F7)")
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(false, cx))),
                )
            })
            .child(div().flex_1())
            .children(
                p.selected
                    .as_ref()
                    .filter(|_| step.is_some())
                    .and_then(|path| {
                        self.read_button(path, cx)
                            .or_else(|| self.preview_button(path, cx))
                    }),
            )
            .when(step.is_some(), |d| {
                d.child(
                    icon_button("context", IconName::BookOpen, "Open file at this change")
                        .on_click(cx.listener(|this, _, w, cx| this.jump(true, w, cx))),
                )
                .child(
                    icon_button("source", crate::icons::pencil(), "Edit file at this line")
                        .on_click(cx.listener(|this, _, w, cx| this.jump(false, w, cx))),
                )
            })
            .child(separator())
            .child(toggle.when(!p.expanded, |b| {
                b.child(
                    div()
                        .ml_1()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(p.layout.every.len().to_string()),
                )
            }));
        panel = panel.child(controls);
        if let Some(step) = step {
            let mut why = div()
                .id(("focus-notes", block))
                .max_h(px(120.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px_4()
                .py_2()
                .gap_1()
                .text_sm()
                .bg(rgb(theme::SURFACE));
            let topics = p.focus_topics.as_ref().filter(|_| !p.expanded);
            let (label, question) = step.focus_prompt(topics);
            if step.notes.is_empty() || step.rank == 0 {
                why = why.child(format!("{label}   /   {question}"));
            }
            if let Some(selected) = topics {
                let labels = step
                    .topics
                    .iter()
                    .filter(|t| selected.contains(t))
                    .map(|topic| topic.label())
                    .filter(|t| *t != label || !step.notes.is_empty())
                    .collect::<Vec<_>>();
                if !labels.is_empty() {
                    why = why.child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::ACCENT))
                            .child(labels.join(" · ")),
                    );
                }
            }
            for (line, note) in &step.notes {
                why = why.child(format!("Agent note   ·   Line {line}     {note}"));
            }
            panel = panel.child(why);
            panel = panel.children(self.related_bar(cx));
        }
        if let Some(note) = &diff.note {
            return panel
                .child(div().p_4().child(note.clone()))
                .into_any_element();
        }
        let before = if status == ReviewStatus::Changed && p.since {
            "Last reviewed".to_owned()
        } else {
            format!("Base  {:.8}", p.changes.base)
        };
        let label = |text: String| {
            div()
                .flex_1()
                .px_4()
                .py_2()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(text)
        };
        let caption = div()
            .flex()
            .bg(rgb(theme::EDITOR))
            .flex_none()
            .when(diff.kind != "Added", |d| d.child(label(before)))
            .when(!matches!(diff.kind, "Added" | "Deleted"), |d| {
                d.child(div().w(px(1.)).flex_none())
            })
            .when(diff.kind != "Deleted", |d| {
                d.child(label("Current working copy".into()))
                    .child(div().w(px(COMMENT_WIDTH)).flex_none())
            });
        let comparison = list(
            p.focus_scroll.clone(),
            cx.processor(|this, i: usize, _, cx| {
                let p = this.current();
                let Some(s) = p.selected_section() else {
                    return div().into_any_element();
                };
                let diff = p.changes.diff(&s.path, p.since);
                let view = &p.view;
                if i >= view.rows.len() || p.block >= diff.blocks.len() {
                    return div().into_any_element();
                }
                let row = pair_row(diff, p.block, view, i, |line| {
                    this.code_spans(&s.path, line)
                });
                let line = view.rows[i].after.and_then(|j| match &view.lines[j] {
                    DiffLine::Added { new, .. } | DiffLine::Context { new, .. } => {
                        Some(*new as usize + 1)
                    }
                    _ => None,
                });
                // Mark the step when surrounding code is visible.
                let surrounded = view.step.len() < view.rows.len();
                let own = view.step.contains(&i);
                let path = s.path.clone();
                let generation = p.mark_generation;
                div()
                    .flex()
                    .w_full()
                    .when(surrounded, |d| {
                        d.child(
                            div()
                                .w(px(3.))
                                .flex_none()
                                .when(own, |d| d.bg(rgb(theme::ACCENT))),
                        )
                    })
                    .child(div().flex_1().min_w_0().child(row))
                    .when(diff.kind != "Deleted", |d| {
                        d.child(
                            div()
                                .w(px(COMMENT_WIDTH))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .when_some(line, |d, n| {
                                    d.child(
                                        icon_button(
                                            ("comment", i),
                                            IconName::Plus,
                                            "Add a line comment",
                                        )
                                        .size(px(22.))
                                        .text_color(rgb(theme::ACCENT))
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                if this.current().mark_generation == generation
                                                    && this.current().selected.as_ref()
                                                        == Some(&path)
                                                {
                                                    this.comment(path.clone(), n, window, cx);
                                                }
                                            }),
                                        ),
                                    )
                                }),
                        )
                    })
                    .into_any_element()
            }),
        )
        .size_full();
        panel
            .child(caption)
            .child(div().flex_1().min_h_0().overflow_hidden().child(comparison))
            .into_any_element()
    }

    /// Link to related files.
    fn related_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.current();
        let files = p.related_files();
        if files.is_empty() {
            let stale = p
                .related
                .as_ref()
                .is_none_or(|(key, _)| p.step_key().as_ref() != Some(key));
            return (p.relating && stale).then(|| {
                div()
                    .flex_none()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .bg(rgb(theme::SURFACE))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Finding related files...")
                    .into_any_element()
            });
        }
        let mut bar = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap_1()
            .px_4()
            .py_1()
            .text_xs()
            .bg(rgb(theme::SURFACE))
            .child(
                div()
                    .mr_1()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Related"),
            );
        for (i, file) in files.iter().enumerate() {
            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
            let changed = self.current().changes.has_change(&file.path);
            let hint = format!(
                "{}, line {}\n{}{}",
                file.path,
                file.line,
                file.reason,
                if changed { ". Also changed." } else { "" }
            );
            let (path, line) = (file.path.clone(), file.line);
            bar = bar.child(
                crate::motion::hover(("related", i))
                    .radius(px(6.))
                    .rounded(px(6.))
                    .flex()
                    .gap_1()
                    .px_2()
                    .py(px(2.))
                    .max_w(px(360.))
                    .cursor_pointer()
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(if changed {
                                theme::WARNING
                            } else {
                                theme::ACCENT
                            }))
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(file.reason.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_source(path.clone(), Some(line), window, cx);
                    })),
            );
        }
        Some(bar.into_any_element())
    }

    /// Preview the image.
    pub fn preview_button(&self, path: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        crate::pictures::format(path)?;
        let path = path.to_owned();
        Some(
            button("Preview", false)
                .tooltip(|w, cx| Tooltip::new("Show the image").build(w, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_source(path.clone(), None, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// Preview the changed Markdown.
    pub fn read_button(&self, path: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        store_code_core::document::document(path)?;
        let path = path.to_owned();
        Some(
            button("Read", false)
                .tooltip(|w, cx| Tooltip::new("Read as a formatted page").build(w, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_source(path.clone(), None, window, cx);
                }))
                .into_any_element(),
        )
    }

    pub fn code_spans(&self, path: &str, line: &DiffLine) -> Spans {
        if !self.settings.syntax {
            return Vec::new();
        }
        self.current().code_spans(path, line)
    }

    pub fn source_view(&self, source: &SourcePreview, cx: &mut Context<Self>) -> AnyElement {
        if let Some(pictures) = &source.pictures {
            return self.pictures_view(&source.path, pictures, source.message.as_deref(), cx);
        }
        if source.editing {
            if let Some(editor) = self.editor_view(&source.path, cx) {
                return editor;
            }
        }
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .bg(rgb(theme::TAB_ACTIVE))
            .child(
                icon_button(
                    "back-review",
                    IconName::ArrowLeft,
                    chrome::shortcut("Back to review (Alt+Left)", "Back to review (⌘[)"),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.projects[this.active].source = None;
                    cx.notify();
                })),
            )
            .child(div().text_sm().truncate().child(source.path.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(source.label),
            );
        let lines = uniform_list(
            ("source", self.active),
            source.lines.len(),
            cx.processor(|this, range: Range<usize>, _, _| {
                let Some(source) = &this.current().source else {
                    return Vec::new();
                };
                range
                    .map(|i| {
                        div()
                            .px_4()
                            .h(px(theme::ROW_HEIGHT))
                            .whitespace_nowrap()
                            .font_family(theme::MONO_FONT)
                            .text_sm()
                            .when(source.target == Some(i + source.start), |d| {
                                d.bg(rgb(theme::SELECTION))
                            })
                            .child({
                                let prefix = format!("{:>5}   ", i + source.start);
                                let shift = prefix.len();
                                let spans = source.spans.get(i).cloned().unwrap_or_default();
                                StyledText::new(prefix + &source.lines[i]).with_highlights(
                                    spans.into_iter().map(move |(range, style)| {
                                        (range.start + shift..range.end + shift, style)
                                    }),
                                )
                            })
                    })
                    .collect()
            }),
        )
        .track_scroll(&source.scroll)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(
            source
                .lines
                .iter()
                .enumerate()
                .max_by_key(|(_, l)| l.len())
                .map(|(i, _)| i),
        )
        .size_full();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(title)
            .when_some(source.message.as_ref(), |d, msg| {
                d.child(div().p_4().child(msg.clone()))
            })
            .child(div().flex_1().min_h_0().overflow_hidden().child(lines))
            .into_any_element()
    }
}
