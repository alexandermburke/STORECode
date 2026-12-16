//! A reading view for Markdown: proportional text in a column of comfortable
//! width. It follows the edit buffer, so unsaved text shows too.
use super::*;
use gpui_kit::component::text::{TextView, TextViewStyle};
use store_code_core::document::{link, Target};

/// Wide enough for tables, narrow enough to read without losing the line.
const COLUMN: f32 = 820.;

pub fn reader(path: &str, text: SharedString, cx: &mut Context<Workspace>) -> AnyElement {
    let workspace = cx.weak_entity();
    let from = path.to_owned();
    let style = TextViewStyle::default()
        .paragraph_gap(rems(1.))
        .table(StyleRefinement::default().bg(rgb(theme::EDITOR)))
        .table_head(
            StyleRefinement::default()
                .bg(rgb(theme::SURFACE))
                .text_color(rgb(theme::TEXT)),
        )
        .heading_font_size(|level, _| {
            px(match level {
                1 => 28.,
                2 => 21.,
                3 => 17.,
                _ => 15.,
            })
        });
    div()
        .id(SharedString::from(format!("reader-{path}")))
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .w_full()
                .max_w(px(COLUMN))
                .mx_auto()
                .px_8()
                .pt_6()
                .pb(px(96.))
                .text_size(px(15.))
                .line_height(px(25.))
                .child(
                    TextView::markdown(SharedString::from(format!("document-{path}")), text)
                        .style(style)
                        .selectable(true)
                        .on_link_click(move |url, _, window, cx| match link(&from, url) {
                            Some(Target::Web) => cx.open_url(url),
                            Some(Target::File(path)) => {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.show_source(path, None, window, cx);
                                });
                            }
                            None => {}
                        }),
                ),
        )
        .into_any_element()
}
