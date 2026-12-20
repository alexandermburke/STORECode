//! Keep the scrollbar pinned while the text moves.
use gpui_kit::base::{ScrollableMask, Scrollbar, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const MESSAGE_LINES: usize = 12;
pub(super) const LINE_HEIGHT: f32 = 24.;
/// How close to the end still counts as reading the newest message.
const END_SLACK: f32 = 24.;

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
    message: bool,
    lines: Option<usize>,
    follow: bool,
}

impl VerticalPane {
    pub(super) fn new(id: impl Into<ElementId>, content: Div) -> Self {
        Self {
            id: id.into(),
            content,
            message: false,
            lines: None,
            follow: false,
        }
    }

    /// Open at the newest content and stay there while it grows, unless
    /// the reader scrolled up.
    pub(super) fn follow_end(mut self) -> Self {
        self.follow = true;
        self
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
            follow: false,
        }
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
    use super::{at_end, message_lines, END_SLACK, MESSAGE_LINES};

    #[test]
    fn following_stops_once_the_reader_scrolls_up() {
        // Nothing to scroll yet, or a new pane.
        assert!(at_end(0., 0.));
        // At the end, or within a line of it.
        assert!(at_end(-400., 400.));
        assert!(at_end(-400. + END_SLACK, 400.));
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
