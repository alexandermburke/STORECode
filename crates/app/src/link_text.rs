//! Selectable text whose web links, files and folders open on click.
//! Dragging still selects. A right click offers Open, Copy and Show in folder.
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::*;
use std::{cell::RefCell, ops::Range, rc::Rc};
use store_code_agents::links::{self, Link, Target};

/// Selectable `text` with its links underlined and clickable.
pub fn linked(id: ElementId, text: SharedString) -> AnyElement {
    let found = links::links(&text);
    let style = HighlightStyle {
        color: Some(rgb(crate::theme::ACCENT).into()),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(rgb(crate::theme::ACCENT).into()),
            wavy: false,
        }),
        ..Default::default()
    };
    let selectable = gpui_kit::base::SelectableText::new(id.clone(), text.clone())
        .highlights(found.iter().map(|l| (l.range.clone(), style)));
    let wrapper = div().relative().min_w_0().child(selectable);
    if found.is_empty() {
        return wrapper.into_any_element();
    }
    wrapper
        .id(ElementId::Name(format!("links-{id}").into()))
        .child(
            canvas(
                move |bounds, window, _| link_boxes(&text, &found, bounds, window),
                |_, boxes, window, _| listen(boxes, window),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .context_menu(|menu, _, _| match RIGHT_CLICKED.take() {
            Some(target) => link_menu(menu, target),
            // Not on a link: an empty menu is never shown.
            None => menu,
        })
        .into_any_element()
}

thread_local! {
    /// The link under the last right press, for the menu that press opens.
    static RIGHT_CLICKED: RefCell<Option<Target>> = const { RefCell::new(None) };
}

fn link_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    target: Target,
) -> gpui_kit::component::menu::PopupMenu {
    let labels = menu_labels(&target);
    let opened = target.clone();
    let mut menu =
        menu.item(PopupMenuItem::new(labels.open).on_click(move |_, _, cx| open(&opened, cx)));
    let text = match &target {
        Target::Url(url) => url.clone(),
        Target::Path(path) => path.clone(),
    };
    menu =
        menu.item(PopupMenuItem::new(labels.copy).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
        }));
    if let Target::Path(path) = target {
        menu = menu
            .item(PopupMenuItem::new("Show in folder").on_click(move |_, _, cx| reveal(&path, cx)));
    }
    menu
}

struct MenuLabels {
    open: &'static str,
    copy: &'static str,
}

fn menu_labels(target: &Target) -> MenuLabels {
    match target {
        Target::Url(_) => MenuLabels {
            open: "Open link",
            copy: "Copy link",
        },
        Target::Path(path) if std::path::Path::new(path).is_dir() => MenuLabels {
            open: "Open folder",
            copy: "Copy path",
        },
        Target::Path(_) => MenuLabels {
            open: "Open file",
            copy: "Copy path",
        },
    }
}

/// Show a file selected in its folder. Elsewhere than Windows, open the folder.
fn reveal(path: &str, cx: &mut App) {
    let path = std::path::Path::new(path);
    #[cfg(windows)]
    if path.exists() {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        if std::process::Command::new("explorer")
            .arg(arg)
            .spawn()
            .is_ok()
        {
            return;
        }
    }
    if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
        cx.open_with_system(parent);
    }
}

/// Open a link the way the system would.
pub fn open(target: &Target, cx: &mut App) {
    match target {
        Target::Url(url) => cx.open_url(url),
        Target::Path(path) => {
            let path = std::path::Path::new(path);
            if path.exists() {
                cx.open_with_system(path);
            } else if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
                // The file is gone. Show where it was.
                cx.open_with_system(parent);
            }
        }
    }
}

struct LinkBox {
    hitbox: Hitbox,
    target: Rc<Target>,
}

/// Lay the text out like the selectable run above it and place a hitbox
/// over each line a link covers.
fn link_boxes(
    text: &SharedString,
    found: &[Link],
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> Vec<LinkBox> {
    let style = window.text_style();
    let rem = window.rem_size();
    let font_size = style.font_size.to_pixels(rem);
    let line_height = style.line_height_in_pixels(rem);
    let run = style.to_run(text.len());
    let Ok(lines) = window.text_system().shape_text(
        text.clone(),
        font_size,
        &[run],
        Some(bounds.size.width),
        None,
    ) else {
        return Vec::new();
    };
    // Each shaped line is one paragraph of the text.
    let mut paragraphs = Vec::new();
    let (mut start, mut top) = (0, px(0.));
    for line in &lines {
        paragraphs.push((start..start + line.len(), top, line));
        start += line.len() + 1;
        top += line.size(line_height).height;
    }
    let mut boxes = Vec::new();
    for link in found {
        let target = Rc::new(link.target.clone());
        for (range, top, line) in &paragraphs {
            let Some(local) = overlap(range, &link.range) else {
                continue;
            };
            let (Some(from), Some(to)) = (
                line.position_for_index(local.start, line_height),
                line.position_for_index(local.end, line_height),
            ) else {
                continue;
            };
            for rect in rows(from, to, bounds.size.width, line_height) {
                // Skip rows a line clamp hides.
                if rect.origin.y + *top >= bounds.size.height {
                    continue;
                }
                let rect = Bounds::new(
                    bounds.origin + point(rect.origin.x, rect.origin.y + *top),
                    rect.size,
                );
                boxes.push(LinkBox {
                    hitbox: window.insert_hitbox(rect, HitboxBehavior::Normal),
                    target: target.clone(),
                });
            }
        }
    }
    boxes
}

/// The part of `link` inside a paragraph, relative to the paragraph's start.
fn overlap(paragraph: &Range<usize>, link: &Range<usize>) -> Option<Range<usize>> {
    let start = link.start.max(paragraph.start);
    let end = link.end.min(paragraph.end);
    (start < end).then(|| start - paragraph.start..end - paragraph.start)
}

/// Rectangles covering text from `from` to `to`, which may wrap across rows.
fn rows(
    from: Point<Pixels>,
    to: Point<Pixels>,
    width: Pixels,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if from.y == to.y {
        return vec![Bounds::new(from, size(to.x - from.x, line_height))];
    }
    let mut rects = vec![Bounds::new(from, size(width - from.x, line_height))];
    let mut y = from.y + line_height;
    while y < to.y {
        rects.push(Bounds::new(point(px(0.), y), size(width, line_height)));
        y += line_height;
    }
    rects.push(Bounds::new(point(px(0.), to.y), size(to.x, line_height)));
    rects
}

fn listen(boxes: Vec<LinkBox>, window: &mut Window) {
    for link in &boxes {
        window.set_cursor_style(CursorStyle::PointingHand, &link.hitbox);
    }
    let boxes = Rc::new(boxes);
    {
        // Capture runs before the menu's own press handler builds the menu.
        let boxes = boxes.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Right {
                if let Some(link) = boxes.iter().find(|b| b.hitbox.is_hovered(window)) {
                    RIGHT_CLICKED.set(Some((*link.target).clone()));
                }
            }
        });
    }
    // The press starts a text selection and redraws the window, so this
    // frame's listeners never see it. Decide on the release alone: a drag
    // leaves text selected, a click does not.
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
            return;
        }
        let Some(link) = boxes.iter().find(|b| b.hitbox.is_hovered(window)) else {
            return;
        };
        if gpui_kit::base::TextSelection::has_selection(window, cx) {
            return;
        }
        cx.stop_propagation();
        open(&link.target, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::{menu_labels, overlap, rows};
    use gpui_kit::{point, px};
    use store_code_agents::links::Target;

    #[test]
    fn menu_names_what_the_link_opens() {
        let url = menu_labels(&Target::Url("https://example.com".into()));
        assert_eq!((url.open, url.copy), ("Open link", "Copy link"));
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        assert_eq!(menu_labels(&Target::Path(dir)).open, "Open folder");
        let file = menu_labels(&Target::Path("C:/no/such/file.rs".into()));
        assert_eq!((file.open, file.copy), ("Open file", "Copy path"));
    }

    #[test]
    fn links_split_across_paragraphs() {
        assert_eq!(overlap(&(10..20), &(5..15)), Some(0..5));
        assert_eq!(overlap(&(10..20), &(12..30)), Some(2..10));
        assert_eq!(overlap(&(10..20), &(20..25)), None);
    }

    #[test]
    fn wrapped_links_cover_each_row() {
        let one = rows(
            point(px(10.), px(0.)),
            point(px(50.), px(0.)),
            px(200.),
            px(24.),
        );
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].size.width, px(40.));
        let three = rows(
            point(px(150.), px(0.)),
            point(px(30.), px(48.)),
            px(200.),
            px(24.),
        );
        assert_eq!(three.len(), 3);
        assert_eq!(three[0].size.width, px(50.));
        assert_eq!(three[1].size.width, px(200.));
        assert_eq!(three[2].size.width, px(30.));
    }
}
