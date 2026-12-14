//! One change at a time. Both sides share a vertical scroll position.
use super::*;
use crate::{
    project::SourcePreview,
    view::{button, kind_color},
};
use gpui_kit::prelude::FluentBuilder;
use std::ops::Range;
use store_code_core::review::ReviewStatus;
use store_code_git::{changeset::FileDiff, diff::DiffLine};

fn code_cell(line: Option<&DiffLine>, before: bool, span: Option<Range<usize>>) -> Div {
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
        Some(DiffLine::Removed { old, text }) => (*old, text, Some(0xff8d88)),
        Some(DiffLine::Added { new, text }) => (*new, text, Some(0x65d6a1)),
        _ => return cell.bg(rgb(0x191a1c)),
    };
    let mut styled = StyledText::new(text.clone());
    if let Some(range) = span.filter(|s| !s.is_empty()) {
        styled = styled.with_highlights([(
            range,
            HighlightStyle {
                background_color: Some(rgb(if before { 0x763d45 } else { 0x205840 }).into()),
                color: Some(rgb(0xffffff).into()),
                ..Default::default()
            },
        )]);
    }
    cell.when_some(accent, |d, c| {
        d.border_color(rgb(c))
            .bg(rgb(if before { 0x302326 } else { 0x192b24 }))
    })
    .child(
        div()
            .w(px(60.))
            .flex_none()
            .text_right()
            .pr_3()
            .text_color(rgb(accent.unwrap_or(0x818793)))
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

fn pair_row(diff: &FileDiff, block: usize, i: usize) -> Div {
    let line = |i: usize| &diff.lines[diff.blocks[block].header + i];
    let pair = &diff.blocks[block].rows[i];
    let flagged = matches!(pair.after.map(line),Some(DiffLine::Added{new,..}) if diff.blocks[block].notes.iter().any(|(n,_)|*n==*new as usize+1));
    div()
        .flex()
        .w_full()
        .min_h(px(theme::ROW_HEIGHT))
        .when(flagged, |d| d.border_y_1().border_color(rgb(0x78b7ff)))
        .when(diff.kind != "Added", |d| {
            d.child(code_cell(
                pair.before.map(line),
                true,
                pair.before_span.clone(),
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
            ))
        })
}

impl Workspace {
    pub fn compare(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        let toggle = button(
            if p.expanded {
                "Back to priorities"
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
                .child(format!(
                    "No priority matches. {} other steps are available for review.",
                    p.layout.every.len()
                ))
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
            .py_3()
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(dir.to_owned()),
                    )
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
                        .text_color(rgb(0xf2c478))
                        .child("Changed again"),
                )
            })
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x7ddba8))
                    .child(format!("+{}", diff.added)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xff928c))
                    .child(format!("-{}", diff.removed)),
            )
            .when(
                diff.blocks.len() <= 1
                    && (p.expanded || step.is_none_or(|s| s.spotlight.len() == s.rows.len())),
                |d| d.child(self.mark_button(path, cx)),
            )
            .when(
                diff.blocks.len() > 1
                    || (!p.expanded && step.is_some_and(|s| s.spotlight.len() < s.rows.len())),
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
            .child(
                button("‹  Previous", false)
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(true, cx))),
            )
            .child(div().text_sm().child(format!(
                "{} {} of {}",
                if p.expanded { "Step" } else { "Priority" },
                p.pick_position().unwrap_or(0) + 1,
                total
            )))
            .child(
                button("Next  ›", false)
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(false, cx))),
            )
            .child(div().flex_1())
            .when(!p.expanded, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!(
                            "{} other steps",
                            p.layout.every.len().saturating_sub(total)
                        )),
                )
            })
            .child(toggle)
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Shift+F7   /   F7"),
            );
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
                .bg(rgb(0x1e2834));
            if step.notes.is_empty() || step.rank == 0 {
                why = why.child(format!("{}   /   {}", step.label, step.question));
            }
            for (line, note) in &step.notes {
                why = why.child(format!("Agent note   ·   Line {line}     {note}"));
            }
            panel = panel.child(why);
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
                .text_color(rgb(0xb0b7c2))
                .child(text)
        };
        let caption = div()
            .flex()
            .bg(rgb(theme::SIDEBAR))
            .flex_none()
            .when(diff.kind != "Added", |d| d.child(label(before)))
            .when(diff.kind != "Deleted", |d| {
                d.child(label("Current working copy".into()))
            });
        let comparison = list(
            p.focus_scroll.clone(),
            cx.processor(|this, i: usize, _, _| {
                let p = this.current();
                let Some(s) = p.selected_section() else {
                    return div().into_any_element();
                };
                let diff = p.changes.diff(&s.path, p.since);
                let start = if p.expanded {
                    0
                } else {
                    diff.blocks[p.block].spotlight.start
                };
                pair_row(diff, p.active_block(), i + start).into_any_element()
            }),
        )
        .size_full();
        panel
            .child(caption)
            .child(div().flex_1().min_h_0().overflow_hidden().child(comparison))
            .into_any_element()
    }

    pub fn source_view(&self, source: &SourcePreview, cx: &mut Context<Self>) -> AnyElement {
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .bg(rgb(theme::TAB_ACTIVE))
            .child(
                button("‹  Back to review", false).on_click(cx.listener(|this, _, _, cx| {
                    this.projects[this.active].source = None;
                    cx.notify();
                })),
            )
            .child(div().text_sm().truncate().child(source.path.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Unchanged"),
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
                            .child(format!("{:>5}   {}", i + 1, source.lines[i]))
                    })
                    .collect()
            }),
        )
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
