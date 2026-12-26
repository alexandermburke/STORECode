//! Keep the scrollbar pinned while the text moves.
use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const MESSAGE_LINES: usize = 12;
pub(super) const LINE_HEIGHT: f32 = 24.;
/// How close to the end still counts as reading the newest message. Subpixel
/// only, so a small scroll up by the reader is never undone on the next frame.
const END_SLACK: f32 = 1.;

/// True when the view shows the end, or has nothing to scroll.
fn at_end(offset: f32, max: f32) -> bool {
    max + offset <= END_SLACK
}

/// Cap a message in a small panel. Show all of it when the view has room.
pub(super) fn message_lines(full: bool) -> Option<usize> {
    (!full).then_some(MESSAGE_LINES)
}

#[derive(IntoElement)]
pub(super) struct VerticalPane {
    id: ElementId,
    content: Div,
    follow: bool,
}

impl VerticalPane {
    pub(super) fn new(id: impl Into<ElementId>, content: Div) -> Self {
        Self {
            id: id.into(),
            content,
            follow: false,
        }
    }

    /// Open at the newest content and stay there while it grows, unless
    /// the reader scrolled up.
    pub(super) fn follow_end(mut self) -> Self {
        self.follow = true;
        self
    }

    /// Keep scrolling on the conversation, including over a long message.
    pub(super) fn message(
        place: &str,
        id: u64,
        text: String,
        lines: Option<usize>,
    ) -> impl IntoElement {
        MessageBody {
            id: ElementId::Name(format!("message-{place}-{id}").into()),
            content: div()
                .min_w_0()
                .text_size(px(15.))
                .line_height(px(LINE_HEIGHT))
                .child(crate::link_text::linked(
                    ElementId::Name(format!("text-{place}-{id}").into()),
                    text.into(),
                )),
            lines,
        }
    }
}

#[derive(IntoElement)]
struct MessageBody {
    id: ElementId,
    content: Div,
    lines: Option<usize>,
}

#[derive(Default, Clone, Copy)]
struct Preview {
    overflow: bool,
    expanded: bool,
}

impl RenderOnce for MessageBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(lines) = self.lines else {
            return self.content.into_any_element();
        };
        let limit = px(LINE_HEIGHT * lines as f32);
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| Preview::default());
        let preview = *state.read(cx);
        let measured = state.clone();
        // Measure the full wrapped text, even when the preview clips it.
        let clip = div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(!preview.expanded, |d| d.max_h(limit))
            .child(self.content.flex_none())
            .on_children_prepainted(move |bounds, window, _| {
                let overflow = bounds.first().is_some_and(|b| b.size.height > limit);
                if overflow != preview.overflow {
                    let measured = measured.clone();
                    window.on_next_frame(move |_, cx| {
                        measured.update(cx, |state, cx| {
                            state.overflow = overflow;
                            cx.notify();
                        });
                    });
                }
            });
        div()
            .id(self.id)
            .min_w_0()
            .child(clip)
            .when(preview.overflow, |d| {
                let label = if preview.expanded {
                    "Show less"
                } else {
                    "Show more"
                };
                d.child(
                    div().flex().child(
                        crate::view::button(label, false)
                            .text_xs()
                            .text_color(rgb(crate::theme::ACCENT))
                            .on_click(move |_, _, cx| {
                                state.update(cx, |s, cx| {
                                    s.expanded = !s.expanded;
                                    cx.notify();
                                });
                            }),
                    ),
                )
            })
            .into_any_element()
    }
}

impl RenderOnce for VerticalPane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window
            .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        if self.follow
            && at_end(
                f32::from(handle.offset().y),
                f32::from(handle.max_offset().y),
            )
        {
            handle.scroll_to_bottom();
        }
        let content = self
            .content
            .id("content")
            .overflow_y_scroll()
            .track_scroll(&handle)
            .min_w_0()
            .min_h_0()
            .flex_1();
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(content)
            .child(Scrollbar::vertical(&handle).mode(ScrollbarMode::Always))
    }
}

#[cfg(test)]
mod tests {
    use super::{at_end, message_lines, END_SLACK, MESSAGE_LINES};

    #[test]
    fn following_stops_once_the_reader_scrolls_up() {
        // Nothing to scroll yet, or a new pane.
        assert!(at_end(0., 0.));
        // At the end, allowing for subpixel rounding.
        assert!(at_end(-400., 400.));
        assert!(at_end(-400. + END_SLACK, 400.));
        // A small trackpad scroll up leaves the end, so it is not undone.
        assert!(!at_end(-397., 400.));
        // Scrolled up to read older messages.
        assert!(!at_end(-200., 400.));
        assert!(!at_end(0., 400.));
    }

    #[test]
    fn messages_are_capped_only_in_a_small_panel() {
        assert_eq!(message_lines(false), Some(MESSAGE_LINES));
        assert_eq!(message_lines(true), None);
    }
}
