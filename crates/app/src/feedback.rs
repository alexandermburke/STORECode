//! Project-owned line comments. A click records the exact working text that
//! the reviewer saw. A later edit invalidates the draft instead of moving it.
use super::*;
use crate::controls::icon_button;
use crate::view::button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder;
use store_code_core::review::ReviewFile;

#[derive(Default)]
pub struct Feedback {
    editing: Option<(Anchor, Entity<InputState>)>,
    drafts: Vec<(Anchor, String)>,
    sending: bool,
    error: Option<String>,
}

struct Anchor {
    root: PathBuf,
    base: String,
    path: String,
    line: usize,
    version: String,
}

fn version<'a>(files: &'a [ReviewFile], path: &str) -> Option<&'a str> {
    files
        .iter()
        .find(|f| f.path == path && f.issue.is_none())?
        .after
        .as_deref()
}

impl Anchor {
    fn stale(&self, p: &Project) -> bool {
        self.root != p.changes.root
            || self.base != p.changes.base
            || version(p.changes.files(), &self.path) != Some(self.version.as_str())
    }
}

impl Feedback {
    pub fn sent(&mut self, result: Result<(), String>) {
        self.sending = false;
        if result.is_ok() {
            self.drafts.clear();
        }
        self.error = result.err();
    }

    fn batch(&self) -> String {
        let Some((first, _)) = self.drafts.first() else {
            return String::new();
        };
        let mut body = format!("Review feedback against {} (working copy)", first.base);
        for (anchor, text) in &self.drafts {
            body.push_str(&format!("\n{}:{} - {}", anchor.path, anchor.line, text));
        }
        body
    }
}

impl Workspace {
    pub fn comment(
        &mut self,
        path: String,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = &mut self.projects[self.active];
        if p.feedback.sending {
            return;
        }
        if let Some((_, input)) = &p.feedback.editing {
            window.focus(&input.focus_handle(cx), cx);
            p.feedback.error = Some("Add or cancel the current comment first.".into());
            cx.notify();
            return;
        }
        let Some(text) = version(p.changes.files(), &path) else {
            return;
        };
        if line == 0 || text.lines().nth(line - 1).is_none() {
            return;
        }
        let anchor = Anchor {
            root: p.changes.root.clone(),
            base: p.changes.base.clone(),
            path,
            line,
            version: text.to_owned(),
        };
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("What should the agent change?"));
        window.focus(&input.focus_handle(cx), cx);
        p.feedback.editing = Some((anchor, input));
        p.feedback.error = None;
        cx.notify();
    }

    fn finish_comment(&mut self, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &mut self.projects[self.active].feedback;
        let Some((anchor, input)) = draft.editing.take() else {
            return;
        };
        draft.error = None;
        if add {
            let text = input.read(cx).value().trim().to_owned();
            if text.is_empty() || text.len() > 4096 {
                draft.error = Some("Enter a comment of 1 to 4096 bytes.".into());
                draft.editing = Some((anchor, input));
                cx.notify();
                return;
            }
            draft.drafts.push((anchor, text));
            if draft.batch().len() > 4096 {
                let (anchor, _) = draft.drafts.pop().unwrap();
                draft.editing = Some((anchor, input));
                draft.error =
                    Some("Batch exceeds 4096 bytes. Shorten the comment or remove a draft.".into());
                cx.notify();
                return;
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn submit_feedback(&mut self, project: usize, to: String, cx: &mut Context<Self>) {
        if self.active != project {
            return;
        }
        let p = self.current();
        let f = &p.feedback;
        if f.sending || f.editing.is_some() || f.drafts.is_empty() {
            return;
        }
        let body = f.batch();
        let failure = if p.scanning || p.error.is_some() || p.pending.load(Ordering::Acquire) {
            Some("Wait for a successful refresh and try again.")
        } else if f.drafts.iter().any(|(a, _)| a.stale(p)) {
            Some("File changed. Remove and recheck stale comments.")
        } else if body.len() > 4096 {
            Some("Batch exceeds 4096 bytes.")
        } else if !self.recipients().contains(&to) {
            Some("That terminal is no longer running.")
        } else {
            None
        };
        let draft = &mut self.projects[project].feedback;
        draft.error = failure.map(str::to_owned);
        if failure.is_none() {
            draft.sending = true;
            self.send_batch(to, body, cx);
        }
        cx.notify();
    }

    pub fn feedback_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let project = self.active;
        let p = self.current();
        let f = &p.feedback;
        if f.editing.is_none() && f.drafts.is_empty() {
            return div().into_any_element();
        }
        let mut panel = div()
            .id(("feedback", project))
            .flex_none()
            .bg(rgb(theme::SURFACE))
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .text_sm()
            .px_3()
            .py_2();
        let mut drafts = div()
            .id(("draft-list", project))
            .max_h(px(96.))
            .overflow_y_scroll();
        let mut stale = false;
        for (index, (anchor, text)) in f.drafts.iter().enumerate() {
            let outdated = anchor.stale(p);
            stale |= outdated;
            drafts = drafts.child(
                div()
                    .id(("draft", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(outdated, |d| {
                                d.text_color(rgb(theme::DANGER)).child("Stale - ")
                            })
                            .child(format!("{}:{} - {}", anchor.path, anchor.line, text)),
                    )
                    .when(!f.sending, |d| {
                        d.child(
                            icon_button(("remove-draft", index), IconName::Close, "Remove draft")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let f = &mut this.projects[project].feedback;
                                    if !f.sending && index < f.drafts.len() {
                                        f.drafts.remove(index);
                                        f.error = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            );
        }
        if !f.drafts.is_empty() {
            panel = panel.child(drafts);
        }
        if let Some((anchor, input)) = &f.editing {
            panel =
                panel
                    .child(format!("Comment on {}:{}", anchor.path, anchor.line))
                    .child(Input::new(input))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("Add comment", true).on_click(cx.listener(
                                |this, _, window, cx| this.finish_comment(true, window, cx),
                            )))
                            .child(
                                icon_button("cancel-comment", IconName::Close, "Cancel comment")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.finish_comment(false, window, cx)
                                    })),
                            ),
                    );
        } else if f.sending {
            panel = panel.child("Sending review...");
        } else if stale {
            panel = panel.child("Remove and recheck stale comments before sending.");
        } else {
            let peers = self.recipients();
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pt_1()
                .when(!peers.is_empty(), |d| d.child("Send batch to"));
            if peers.is_empty() {
                row = row.child("Start a project terminal to send feedback.");
            }
            for (index, to) in peers.into_iter().enumerate() {
                row = row.child(
                    crate::motion::hover(("send-review", index))
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .bg(rgb(theme::SELECTION))
                        .child(to.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.submit_feedback(project, to.clone(), cx)
                        })),
                );
            }
            panel = panel.child(
                row.child(div().flex_1()).child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{} / 4096 bytes", f.batch().len())),
                ),
            );
        }
        panel
            .when_some(f.error.as_ref(), |d, error| {
                d.child(div().text_color(rgb(theme::DANGER)).child(error.clone()))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Anchor, Feedback};

    #[test]
    fn comments_preserve_coordinates_and_survive_failed_delivery() {
        let mut f = Feedback::default();
        for line in [2, 7] {
            let a = Anchor {
                root: "project".into(),
                base: "abc".into(),
                path: "a.rs".into(),
                line,
                version: "v1".into(),
            };
            f.drafts.push((a, "Check rounding".into()));
        }
        let preview = f.batch();
        assert!(preview.contains("a.rs:2 - Check rounding\na.rs:7 - Check rounding"));
        f.sending = true;
        f.sent(Err("No recipient".into()));
        assert_eq!(f.batch(), preview);
        assert!(!f.sending);
        f.sent(Ok(()));
        assert!(f.drafts.is_empty());
        assert!(f.error.is_none());
    }
}
