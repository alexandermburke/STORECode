//! Show the goal, walkthrough and checks above the diff.
//! The goal stays read-only while a team runs.
use super::*;
use crate::controls::{glyph, icon_button};
use crate::view::button;
use gpui_kit::component::input::{Escape, InputEvent, Textarea, TextareaState};
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder;
use store_code_git::evidence::{self, Check};

pub struct NotesEdit {
    /// No goal editor while the team is active.
    goal: Option<Entity<TextareaState>>,
    walkthrough: Entity<TextareaState>,
    original: (String, String),
    saving: bool,
    error: Option<String>,
    /// Ctrl+Enter saves from either box.
    _submit: Vec<Subscription>,
}

/// True when the draft differs from the notes it started from.
fn changed(original: &(String, String), goal: Option<&str>, walkthrough: &str) -> bool {
    goal.is_some_and(|goal| goal != original.0) || walkthrough != original.1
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
    /// Review notes belong to a base commit. Fall back to the team goal after a commit.
    pub fn goal(&self) -> &str {
        let p = self.current();
        let saved = p.changes.evidence.goal.trim();
        if saved.is_empty() {
            p.dock.team_goal().unwrap_or_default()
        } else {
            saved
        }
    }

    fn edit_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects[self.active];
        if p.changes.base.is_empty() || p.notes_edit.is_some() || p.changes.evidence_error.is_some()
        {
            return;
        }
        let data = &p.changes.evidence;
        let goal = p.dock.team_goal().is_none().then(|| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("What should this change accomplish?")
                    .default_value(data.goal.clone())
            })
        });
        let walkthrough = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("What changed, why, and what still needs review?")
                .default_value(data.walkthrough.clone())
        });
        window.focus(&goal.as_ref().unwrap_or(&walkthrough).focus_handle(cx), cx);
        let submit = goal
            .iter()
            .chain([&walkthrough])
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: true,
                            ..
                        }
                    ) {
                        this.save_notes(window, cx);
                    }
                })
            })
            .collect();
        let p = &mut self.projects[self.active];
        let data = &p.changes.evidence;
        p.notes_edit = Some(NotesEdit {
            goal,
            walkthrough,
            original: (data.goal.clone(), data.walkthrough.clone()),
            saving: false,
            error: None,
            _submit: submit,
        });
        cx.notify();
    }

    /// Close the editor. Ask first if the text changed.
    fn cancel_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(edit) = &self.projects[index].notes_edit else {
            return;
        };
        if edit.saving {
            return;
        }
        let goal = edit.goal.as_ref().map(|g| g.read(cx).value().to_string());
        let walkthrough = edit.walkthrough.read(cx).value().to_string();
        if !changed(&edit.original, goal.as_deref(), &walkthrough) {
            self.projects[index].notes_edit = None;
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard changes to review notes?",
            None,
            &["Keep editing", "Discard"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let p = &mut this.projects[index];
                if p.notes_edit.as_ref().is_some_and(|e| !e.saving) {
                    p.notes_edit = None;
                    if this.active == index {
                        window.focus(&this.focus, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let current_goal = self.goal().to_owned();
        let p = &mut self.projects[index];
        let Some(edit) = &mut p.notes_edit else {
            return;
        };
        if edit.saving {
            return;
        }
        let data = &p.changes.evidence;
        if p.changes.evidence_error.is_some()
            || data.goal != edit.original.0
            || data.walkthrough != edit.original.1
        {
            edit.error = Some("Review notes changed elsewhere. Copy your draft, cancel and reopen to see the latest version.".into());
            cx.notify();
            return;
        }
        let root = p.path.clone();
        let base = p.changes.base.clone();
        let goal = edit
            .goal
            .as_ref()
            .map_or(current_goal, |goal| goal.read(cx).value().to_string());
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
                        project.notes_edit = None;
                        project.pending.store(true, Ordering::Release);
                    }
                    Err(error) => {
                        if let Some(edit) = &mut project.notes_edit {
                            edit.saving = false;
                            edit.error = Some(format!("Could not save review notes. {error:#}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn review_notes(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.current();
        let data = &p.changes.evidence;
        let goal = self.goal();
        let author = p
            .selected
            .as_ref()
            .filter(|_| p.source.is_none() && p.error.is_none())
            .and_then(|name| data.authors.get(name));
        // Hide the panel until there's a goal, walkthrough or check.
        let empty = goal.is_empty()
            && data.walkthrough.trim().is_empty()
            && data.checks.is_empty()
            && p.changes.evidence_error.is_none()
            && author.is_none()
            && !p.notes_open
            && p.notes_edit.is_none();
        if empty {
            return div().into_any_element();
        }
        let (status, color) = badge(
            &data.checks,
            p.error.is_some() || p.changes.evidence_error.is_some(),
        );
        let header = crate::motion::hover("notes-summary")
            .radius(px(0.))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .h(px(32.))
            .cursor_pointer()
            .child(glyph(if p.notes_open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Review notes"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .when(!p.notes_open, |d| {
                        d.child(goal.lines().next().unwrap_or_default().to_owned())
                    }),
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
                let no_goal = this.goal().is_empty();
                let p = &mut this.projects[this.active];
                p.notes_open = !p.notes_open;
                if p.notes_open && no_goal && p.notes_edit.is_none() {
                    this.edit_notes(window, cx);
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
        if !p.notes_open {
            return panel.into_any_element();
        }
        let mut details = div()
            .id(("notes-details", self.active))
            .when(p.notes_edit.is_some(), |d| {
                d.on_action(
                    cx.listener(|this, _: &Escape, window, cx| this.cancel_notes(window, cx)),
                )
            })
            .px_3()
            .pb_2()
            .max_h(px(232.))
            .overflow_y_scroll();
        if let Some(error) = &p.changes.evidence_error {
            details = details.child(
                div()
                    .text_color(rgb(theme::DANGER))
                    .child(format!("Review notes unavailable. {error}")),
            );
        }
        if let Some(edit) = &p.notes_edit {
            details = details
                .child(div().text_xs().py_1().child("Goal"))
                .child(match &edit.goal {
                    Some(input) => Textarea::new(input)
                        .h(px(62.))
                        .disabled(edit.saving)
                        .into_any_element(),
                    None => div()
                        .child(goal.to_owned())
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("Set by the running team. End or detach it to edit."),
                        )
                        .into_any_element(),
                })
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
                details =
                    details.child(
                        div()
                            .flex()
                            .gap_2()
                            .py_1()
                            .child(button("Save notes", true).on_click(
                                cx.listener(|this, _, window, cx| this.save_notes(window, cx)),
                            ))
                            .child(
                                icon_button("cancel-notes", IconName::Close, "Cancel changes")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_notes(window, cx)
                                    })),
                            )
                            .child(div().text_xs().text_color(rgb(theme::TEXT_MUTED)).child(
                                chrome::shortcut(
                                    "Ctrl+Enter to save · Esc to cancel",
                                    "⌘Enter to save · Esc to cancel",
                                ),
                            )),
                    );
            }
        } else if !p.changes.base.is_empty() && p.changes.evidence_error.is_none() {
            details = details
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(if goal.is_empty() {
                            "No goal yet.".to_owned()
                        } else {
                            goal.to_owned()
                        }))
                        .child(button("Edit notes", false).on_click(
                            cx.listener(|this, _, window, cx| this.edit_notes(window, cx)),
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
                ElementId::Name(format!("notes-details-{}", self.active).into()),
                details,
            )
            .fit(),
        );
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::changed;

    #[test]
    fn cancel_asks_only_after_a_real_change() {
        let original = ("Goal".to_owned(), "Walk".to_owned());
        assert!(!changed(&original, Some("Goal"), "Walk"));
        assert!(!changed(&original, None, "Walk"));
        assert!(changed(&original, Some("Goal 2"), "Walk"));
        assert!(changed(&original, None, "Walk 2"));
    }
}
