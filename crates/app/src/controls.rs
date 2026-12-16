//! Small shared controls for the review and terminal toolbars.
use crate::motion::{hover, Hover};
use crate::theme;
use gpui_kit::{
    component::{tooltip::Tooltip, Icon},
    *,
};

pub fn glyph(name: impl Into<Icon>) -> Icon {
    name.into().size(px(16.))
}

pub fn icon_button(id: impl Into<ElementId>, name: impl Into<Icon>, label: &'static str) -> Hover {
    hover(id)
        .tint(0xffffff, 0.08)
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
