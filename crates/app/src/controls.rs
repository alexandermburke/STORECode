//! Small shared controls for the review and terminal toolbars.
use crate::theme;
use gpui_kit::{
    component::{tooltip::Tooltip, Icon, IconName},
    *,
};

pub fn glyph(name: IconName) -> Icon {
    Icon::new(name).size(px(16.))
}

pub fn icon_button(id: impl Into<ElementId>, name: IconName, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_color(rgb(theme::TEXT))
        .cursor_pointer()
        .hover(|d| d.bg(rgb(theme::SELECTION)).text_color(rgb(0xffffff)))
        .child(glyph(name))
}

pub fn separator() -> Div {
    div()
        .flex_none()
        .h(px(16.))
        .w(px(1.))
        .mx_1()
        .bg(rgb(theme::BORDER))
}
