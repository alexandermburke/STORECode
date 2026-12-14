//! A compact task summary above the diff. Drafts stay with their project.
use super::*;
use crate::controls::{glyph, icon_button};
use crate::view::button;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder;
use store_code_git::evidence::{self, Check};

pub struct TaskEdit {
    goal: Entity<InputState>,
    walkthrough: Entity<TextareaState>,
    original: (String, String),
    saving: bool,
    error: Option<String>,
}

fn badge(checks: &[Check], unavailable: bool) -> (String, u32) {
    if unavailable {
        return ("Checks unavailable".into(), theme::WARNING);
    }
    if checks.is_empty() {
        return ("No checks".into(), theme::TEXT_MUTED);
    }
    let stale = checks.iter().filter(|c| c.stale).count();
    let failed = checks.iter().filter(|c| !c.stale && !c.success).count();
    let passed = checks.len() - stale - failed;
    let mut text = format!("{passed} passed");
    let mut color = theme::SUCCESS;
    if failed > 0 {
        text.push_str(&format!("   {failed} failed"));
        color = theme::DANGER;
    }
    if stale > 0 {
        text.push_str(&format!("   {stale} stale"));
        if failed == 0 {
            color = theme::WARNING;
        }
    }
    (text, color)
}

impl Workspace {
    fn edit_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects[self.active];
        if p.changes.base.is_empty() || p.task_edit.is_some() || p.changes.evidence_error.is_some()
        {
            return;
        }
        let data = &p.changes.evidence;
        let goal = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What should this change accomplish?")
                .default_value(data.goal.clone())
        });
        let walkthrough = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("What changed, why, and what still needs review?")
                .default_value(data.walkthrough.clone())
        });
        window.focus(&goal.focus_handle(cx), cx);
        p.task_edit = Some(TaskEdit {
            goal,
            walkthrough,
            original: (data.goal.clone(), data.walkthrough.clone()),
            saving: false,
            error: None,
        });
        cx.notify();
    }

    fn save_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let p = &mut self.projects[index];
        let Some(edit) = &mut p.task_edit else { return };
        if edit.saving {
            return;
        }
        let data = &p.changes.evidence;
        if p.changes.evidence_error.is_some()
            || data.goal != edit.original.0
            || data.walkthrough != edit.original.1
        {
            edit.error = Some("Task details changed elsewhere. Copy your draft, cancel and reopen to see the latest version.".into());
            cx.notify();
            return;
        }
        let root = p.path.clone();
        let base = p.changes.base.clone();
        let goal = edit.goal.read(cx).value().to_string();
        let walkthrough = edit.walkthrough.read(cx).value().to_string();
        edit.saving = true;
        edit.error = None;
        window.focus(&self.focus, cx);
        cx.notify();
        let job =
            cx.background_spawn(
                async move { evidence::save_text(&root, &base, &goal, &walkthrough) },
            );
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let project = &mut this.projects[index];
                match result {
                    Ok(()) => {
                        project.task_edit = None;
                        project.pending.store(true, Ordering::Release);
                    }
                    Err(error) => {
                        if let Some(edit) = &mut project.task_edit {
                            edit.saving = false;
                            edit.error = Some(format!("Could not save task. {error:#}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn task_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        let data = &p.changes.evidence;
        let author = p
            .selected
            .as_ref()
            .filter(|_| p.source.is_none() && p.error.is_none())
            .and_then(|name| data.authors.get(name));
        // Nothing to show until a goal, walkthrough or check exists. Starting a
        // team or an agent's `review goal` command fills it in.
        let empty = data.goal.trim().is_empty()
            && data.walkthrough.trim().is_empty()
            && data.checks.is_empty()
            && p.changes.evidence_error.is_none()
            && author.is_none()
            && !p.task_open
            && p.task_edit.is_none();
        if empty {
            return div().into_any_element();
        }
        let (status, color) = badge(
            &data.checks,
            p.error.is_some() || p.changes.evidence_error.is_some(),
        );
        let header = crate::motion::hover("task-summary")
            .radius(px(0.))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .h(px(32.))
            .cursor_pointer()
            .child(glyph(if p.task_open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(
                div().flex_1().min_w_0().truncate().child(
                    if p.task_open {
                        "Task details"
                    } else {
                        data.goal
                            .lines()
                            .find(|s| !s.trim().is_empty())
                            .unwrap_or("Review goal")
                    }
                    .to_owned(),
                ),
            )
            .when_some(author, |d, text| {
                d.child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(text.clone()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .bg(rgb(theme::TAB_ACTIVE))
                    .text_color(rgb(color))
                    .child(status),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                let p = &mut this.projects[this.active];
                p.task_open = !p.task_open;
                if p.task_open && p.changes.evidence.goal.is_empty() && p.task_edit.is_none() {
                    this.edit_task(window, cx);
                } else {
                    window.focus(&this.focus, cx);
                }
                cx.notify();
            }));
        let mut panel = div()
            .flex_none()
            .text_sm()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::EDITOR))
            .child(header);
        if !p.task_open {
            return panel.into_any_element();
        }
        let mut details = div()
            .id(("task-details", self.active))
            .px_3()
            .pb_2()
            .max_h(px(232.))
            .overflow_y_scroll();
        if let Some(error) = &p.changes.evidence_error {
            details = details.child(
                div()
                    .text_color(rgb(theme::DANGER))
                    .child(format!("Task details unavailable. {error}")),
            );
        }
        if let Some(edit) = &p.task_edit {
            details = details
                .child(div().text_xs().py_1().child("Goal"))
                .child(Input::new(&edit.goal).disabled(edit.saving))
                .child(div().text_xs().py_1().child("Walkthrough"))
                .child(
                    Textarea::new(&edit.walkthrough)
                        .h(px(62.))
                        .disabled(edit.saving),
                )
                .when_some(edit.error.as_ref(), |d, error| {
                    d.child(div().text_color(rgb(theme::DANGER)).child(error.clone()))
                });
            if edit.saving {
                details = details.child("Saving...");
            } else {
                details = details.child(
                    div()
                        .flex()
                        .gap_2()
                        .py_1()
                        .child(button("Save task", true).on_click(
                            cx.listener(|this, _, window, cx| this.save_task(window, cx)),
                        ))
                        .child(
                            icon_button("cancel-task", IconName::Close, "Cancel task changes")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.projects[this.active].task_edit = None;
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
        } else if !p.changes.base.is_empty() && p.changes.evidence_error.is_none() {
            details = details
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(data.goal.clone()))
                        .child(button("Edit task", false).on_click(
                            cx.listener(|this, _, window, cx| this.edit_task(window, cx)),
                        )),
                )
                .child(
                    div()
                        .py_1()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Walkthrough · Reported notes"),
                )
                .child(if data.walkthrough.is_empty() {
                    "No walkthrough yet.".to_owned()
                } else {
                    data.walkthrough.clone()
                });
        }
        if p.changes.evidence_error.is_none() && !data.checks.is_empty() {
            details = details.child(
                div()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Checks · Most recent first"),
            );
            for check in &data.checks {
                let (result, color) = match (check.stale || p.error.is_some(), check.success) {
                    (true, true) => ("Stale - passed", theme::WARNING),
                    (true, false) => ("Stale - failed", theme::WARNING),
                    (false, true) => ("Passed", theme::SUCCESS),
                    (false, false) => ("Failed", theme::DANGER),
                };
                details = details
                    .child(
                        div()
                            .py_1()
                            .text_color(rgb(color))
                            .child(format!("{result}    {}", check.name)),
                    )
                    .child(
                        div()
                            .bg(rgb(theme::PANEL))
                            .p_2()
                            .font_family(theme::MONO_FONT)
                            .text_xs()
                            .child(check.output.clone()),
                    );
            }
        }
        panel = panel.child(
            crate::motion::enter(
                ElementId::Name(format!("task-details-{}", self.active).into()),
                details,
            )
            .fit(),
        );
        panel.into_any_element()
    }
}
