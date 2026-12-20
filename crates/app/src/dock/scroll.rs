//! Keep the scrollbar pinned while the text moves.
use gpui_kit::base::{ScrollableMask, Scrollbar, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const MESSAGE_LINES: usize = 12;
pub(super) const LINE_HEIGHT: f32 = 24.;

/// Cap a message in a small panel. Show all of it when the view has room.
pub(super) fn message_lines(full: bool) -> Option<usize> {
    (!full).then_some(MESSAGE_LINES)
}

#[derive(IntoElement)]
pub(super) struct VerticalPane {
    id: ElementId,
    content: Div,
    message: bool,
    lines: Option<usize>,
}

impl VerticalPane {
    pub(super) fn new(id: impl Into<ElementId>, content: Div) -> Self {
        Self {
            id: id.into(),
            content,
            message: false,
            lines: None,
        }
    }

    /// Wrap a message. `lines` caps its height with its own scrollbar.
    pub(super) fn message(place: &str, id: u64, text: String, lines: Option<usize>) -> Self {
        Self {
            id: ElementId::Name(format!("message-{place}-{id}").into()),
            content: div()
                .pr_4()
                .text_size(px(15.))
                .line_height(px(LINE_HEIGHT))
                .child(gpui_kit::base::SelectableText::new(
                    ElementId::Name(format!("text-{place}-{id}").into()),
                    text,
                )),
            message: true,
            lines,
        }
    }
}

impl RenderOnce for VerticalPane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window
            .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let content = self
            .content
            .id("content")
            .overflow_y_scroll()
            .track_scroll(&handle)
            .min_w_0()
            .min_h_0()
            .when_some(self.lines.filter(|_| self.message), |d, lines| {
                d.max_h(px(LINE_HEIGHT * lines as f32))
            })
            .when(!self.message, |d| d.flex_1());
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(content)
            // Give the wheel back to the page at either end of a message.
            .when(self.message, |d| {
                d.child(ScrollableMask::new(Axis::Vertical, &handle))
            })
            .child(Scrollbar::vertical(&handle).mode(ScrollbarMode::Always))
    }
}

#[cfg(test)]
mod tests {
    use super::{message_lines, MESSAGE_LINES};

    #[test]
    fn messages_are_capped_only_in_a_small_panel() {
        assert_eq!(message_lines(false), Some(MESSAGE_LINES));
        assert_eq!(message_lines(true), None);
    }
}
