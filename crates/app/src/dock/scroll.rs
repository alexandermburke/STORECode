//! Keep the scrollbar pinned while the text moves.
use gpui_kit::base::{ScrollableMask, Scrollbar, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const MESSAGE_LINES: usize = 12;
pub(super) const LINE_HEIGHT: f32 = 24.;

#[derive(IntoElement)]
pub(super) struct VerticalPane {
    id: ElementId,
    content: Div,
    message: bool,
}

impl VerticalPane {
    pub(super) fn new(id: impl Into<ElementId>, content: Div) -> Self {
        Self {
            id: id.into(),
            content,
            message: false,
        }
    }

    pub(super) fn message(place: &str, id: u64, text: String) -> Self {
        Self {
            id: ElementId::Name(format!("message-{place}-{id}").into()),
            content: div()
                .pr_4()
                .text_size(px(15.))
                .line_height(px(LINE_HEIGHT))
                .child(text),
            message: true,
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
            .when(self.message, |d| {
                d.max_h(px(LINE_HEIGHT * MESSAGE_LINES as f32))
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
