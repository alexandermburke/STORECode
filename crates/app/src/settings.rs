//! Save display settings with the open projects.
use super::*;
use crate::controls::icon_button;
use crate::view::button;
use gpui_kit::component::{
    checkbox::Checkbox,
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
    IconName,
};
use gpui_kit::prelude::FluentBuilder;
use std::collections::BTreeSet;
use store_code_git::surround;
use store_code_git::topics::Topic;

/// Toolbar popovers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popover {
    Settings,
    Topics,
}

impl Workspace {
    /// Close any open popover. Return true if one was open.
    pub fn close_popovers(&mut self) -> bool {
        let open = self.settings_open || self.topics_open;
        self.settings_open = false;
        self.topics_open = false;
        open
    }

    /// Toggle from its button. A press outside already closed it, so keep it closed.
    fn toggle_popover(&mut self, popover: Popover) {
        if self.popover_dismissed.take() == Some(popover) {
            return;
        }
        let open = match popover {
            Popover::Settings => self.settings_open,
            Popover::Topics => self.topics_open,
        };
        self.close_popovers();
        match popover {
            Popover::Settings => self.settings_open = !open,
            Popover::Topics => self.topics_open = !open,
        }
    }

    /// Close the popover on a press outside it.
    fn dismiss_on_click_out(&mut self, popover: Popover, cx: &mut Context<Self>) {
        if self.close_popovers() {
            self.popover_dismissed = Some(popover);
            cx.notify();
        }
    }

    pub fn settings_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        icon_button("settings", IconName::Settings, "Settings")
            .when(self.settings_open, |d| d.bg(rgb(theme::SELECTION)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_popover(Popover::Settings);
                cx.notify();
            }))
    }

    pub fn focus_topics_button(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.settings.focus_topics.as_ref();
        icon_button(
            "focus-topics",
            crate::icons::extra(gpui_kit::assets::IconName::ListFilter),
            "Choose Focus topics",
        )
        .when(self.topics_open || selected.is_some(), |b| {
            b.bg(rgb(theme::SELECTION))
        })
        .when(!compact, |b| {
            b.w_auto().gap_1().px_2().text_sm().child("Topics")
        })
        .when_some(selected, |b, topics| {
            b.w_auto().px_2().gap_1().child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::ACCENT))
                    .child(topics.len().to_string()),
            )
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.toggle_popover(Popover::Topics);
            cx.notify();
        }))
    }

    fn set_topics(&mut self, topics: Option<BTreeSet<Topic>>, cx: &mut Context<Self>) {
        self.marking_all = None;
        self.settings.focus_topics = topics;
        for p in &mut self.projects {
            if !p.closed {
                p.set_focus_topics(self.settings.focus_topics.clone());
            }
        }
        self.save_session(cx);
        cx.notify();
    }

    fn topic_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.settings.focus_topics.as_ref();
        let layout = &self.current().layout;
        let mut list = div()
            .id("topic-options")
            .overflow_y_scroll()
            .min_h_0()
            .pr_2();
        for (index, topic) in Topic::ALL.into_iter().enumerate() {
            let checked = selected.is_some_and(|set| set.contains(&topic));
            let count = layout.topic_counts.get(&topic).copied().unwrap_or_default();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .py_1()
                    .child(
                        Checkbox::new(("focus-topic", index))
                            .label(topic.label())
                            .checked(checked)
                            .tooltip(topic.description())
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                let mut set =
                                    this.settings.focus_topics.clone().unwrap_or_default();
                                if *on {
                                    set.insert(topic);
                                } else {
                                    set.remove(&topic);
                                }
                                this.set_topics(Some(set), cx);
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(steps(count)),
                    ),
            );
        }
        let count = layout.picks.len();
        let summary = if selected.is_some_and(BTreeSet::is_empty) {
            "Check a topic or choose Automatic".to_owned()
        } else {
            format!("{} in Focus", steps(count))
        };
        div().id("focus-topics-menu").absolute().top(px(48.)).right(px(12.)).w(px(342.)).max_h(relative(0.83))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dismiss_on_click_out(Popover::Topics, cx))).flex().flex_col().gap_2().p_4().rounded(px(10.))
            .border_1().border_color(rgb(theme::BORDER)).bg(rgb(theme::SURFACE)).shadow_lg().text_sm()
            .child(div().flex_none().flex().items_center().justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Focus topics"))
                .child(icon_button("close-topics", IconName::Close, "Close Focus topics")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.topics_open = false;
                        cx.notify();
                    }))))
            .child(div().flex_none().text_xs().text_color(rgb(theme::TEXT_MUTED))
                .child("Automatic picks up to three decisions. Check topics to see all matches across the selected categories."))
            .child(div().flex_none().flex().items_center().gap_1()
                .child(button("Automatic", selected.is_none()).on_click(cx.listener(|this, _, _, cx| this.set_topics(None, cx))))
                .child(button("Select all", false).on_click(cx.listener(|this, _, _, cx| this.set_topics(Some(Topic::ALL.into_iter().collect()), cx))))
                .child(button("Clear", false).on_click(cx.listener(|this, _, _, cx| this.set_topics(Some(BTreeSet::new()), cx)))))
            .child(list)
            .child(div().flex_none().pt_2().border_t_1().border_color(rgb(theme::BORDER))
                .child(summary)
                .child(div().text_xs().text_color(rgb(theme::TEXT_MUTED))
                    .child("Topics can overlap. Applies to all projects. Continuous still shows the full diff.")))
            .into_any_element()
    }

    /// Snap to a context size and save on release.
    pub fn context_slider(lines: u32, cx: &mut Context<Self>) -> Entity<SliderState> {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max((surround::STOPS.len() - 1) as f32)
                .step(1.)
                .default_value(surround::stop(lines) as f32)
        });
        cx.subscribe(&slider, |this, _, event: &SliderEvent, cx| match event {
            SliderEvent::Change(value) => {
                let index = (value.start().round() as usize).min(surround::STOPS.len() - 1);
                this.settings.context = surround::STOPS[index];
                for project in &mut this.projects {
                    project.set_context(this.settings.context);
                }
                cx.notify();
            }
            SliderEvent::Release(_) => this.save_session(cx),
        })
        .detach();
        slider
    }

    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restyle_editors(window, cx);
        self.save_session(cx);
        cx.notify();
    }

    pub fn settings_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.topics_open {
            return Some(self.topic_picker(cx));
        }
        if !self.settings_open {
            return None;
        }
        let row = |label: &'static str, detail: &'static str, control: Switch| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div().flex_1().child(label).child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(detail),
                    ),
                )
                .child(control)
        };
        let syntax = Switch::new("syntax-colors")
            .checked(self.settings.syntax)
            .on_click(cx.listener(|this, on: &bool, window, cx| {
                this.settings.syntax = *on;
                this.apply_settings(window, cx);
            }));
        let wrap = Switch::new("wrap-lines")
            .checked(self.settings.wrap)
            .on_click(cx.listener(|this, on: &bool, window, cx| {
                this.settings.wrap = *on;
                this.apply_settings(window, cx);
            }));
        let auto_save = Switch::new("auto-save")
            .checked(self.settings.auto_save)
            .on_click(cx.listener(|this, on: &bool, window, cx| {
                this.settings.auto_save = *on;
                this.apply_settings(window, cx);
            }));
        let lotus = Switch::new("lotus")
            .checked(self.settings.lotus)
            .on_click(cx.listener(|this, on: &bool, window, cx| {
                this.settings.lotus = *on;
                this.apply_settings(window, cx);
            }));
        #[cfg(any(windows, target_os = "macos"))]
        let phone = Some(self.phone_settings(cx));
        #[cfg(not(any(windows, target_os = "macos")))]
        let phone = None::<AnyElement>;
        Some(
            div()
                .absolute()
                .top(px(48.))
                .right(px(12.))
                .w(px(320.))
                .id("workspace-settings")
                .max_h(relative(0.83))
                .overflow_y_scroll()
                .occlude()
                .on_mouse_down_out(
                    cx.listener(|this, _, _, cx| this.dismiss_on_click_out(Popover::Settings, cx)),
                )
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::SURFACE))
                .shadow_lg()
                .text_sm()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Settings")
                        .child(
                            icon_button("close-settings", IconName::Close, "Close settings")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(row(
                    "Syntax colors",
                    "Color code by language in diffs and files",
                    syntax,
                ))
                .child(row(
                    "Wrap long lines",
                    "Applies to files open for editing",
                    wrap,
                ))
                .child(row(
                    "Auto save",
                    "Save edits one second after you stop typing",
                    auto_save,
                ))
                .child(row(
                    "Lotus backdrop",
                    "Text art that shows what agents are doing",
                    lotus,
                ))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Focus topics")
                        .child(
                            button("Choose topics", false)
                                .text_color(rgb(theme::ACCENT))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_open = false;
                                    this.topics_open = true;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child("Code around each change")
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!(
                                    "Focus shows: {}",
                                    surround::stop_label(self.settings.context).to_lowercase()
                                )),
                        )
                        .child(
                            div().px_2().pt_3().pb_1().child(
                                Slider::new(&self.context_slider)
                                    .accessibility_label("Code around each change"),
                            ),
                        ),
                )
                .children(phone)
                .into_any_element(),
        )
    }
}

/// Count Focus steps in words.
fn steps(count: usize) -> String {
    format!("{count} step{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    #[test]
    fn step_counts_read_as_words() {
        assert_eq!(super::steps(0), "0 steps");
        assert_eq!(super::steps(1), "1 step");
        assert_eq!(super::steps(12), "12 steps");
    }
}
