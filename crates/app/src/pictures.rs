//! Show image files, with the starting version beside a changed one.
use super::*;
use crate::controls::icon_button;
use crate::view::button;
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder;
use std::sync::Arc;
use store_code_git::Repo;

pub struct Picture {
    label: &'static str,
    bytes: usize,
    image: Arc<Image>,
    /// Width and height, once decoded.
    size: Option<(i32, i32)>,
}

/// Images the app can draw. SVG is also text, so it keeps its editor.
pub fn format(path: &str) -> Option<ImageFormat> {
    let (_, extension) = path.rsplit_once('.')?;
    Some(match extension.to_lowercase().as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        _ => return None,
    })
}

/// Images without text, which have no other way to be seen.
pub fn raster(path: &str) -> bool {
    format(path).is_some_and(|format| format != ImageFormat::Svg)
}

fn file_size(bytes: usize) -> String {
    match bytes as f32 / 1024. {
        kib if kib < 1. => format!("{bytes} bytes"),
        kib if kib < 1024. => format!("{kib:.1} KiB"),
        kib => format!("{:.1} MiB", kib / 1024.),
    }
}

impl Workspace {
    /// Read the image in view. Also runs after a change on disk.
    pub fn load_pictures(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(format) = format(&path) else {
            return;
        };
        let index = self.active;
        let project = &self.projects[index];
        let (root, base) = (project.path.clone(), project.changes.base.clone());
        let name = path.clone();
        let job = cx.background_spawn(async move {
            let found = Repo::discover(root)?.picture_versions(&base, &name)?;
            let label = if found.before.is_some() { "Now" } else { "" };
            let before = found.before.map(|bytes| ("Before", bytes));
            let now = found.now.map(|bytes| (label, bytes));
            let pictures = before.into_iter().chain(now).map(|(label, bytes)| Picture {
                label,
                bytes: bytes.len(),
                image: Arc::new(Image::from_bytes(format, bytes)),
                size: None,
            });
            Ok::<_, anyhow::Error>(pictures.collect::<Vec<_>>())
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let source = this.projects[index].source.as_mut();
                let Some(source) = source.filter(|s| s.pictures.is_some() && s.path == path) else {
                    return;
                };
                match result {
                    Ok(pictures) => {
                        source.message = None;
                        source.pictures = Some(pictures);
                    }
                    Err(error) => {
                        source.message = Some(format!("Preview unavailable. {error:#}"));
                        source.pictures = Some(Vec::new());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Note image sizes, and free decoded images that left the screen.
    pub fn track_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut shown = Vec::new();
        let source = self.projects[self.active].source.as_mut();
        for picture in source
            .and_then(|s| s.pictures.as_mut())
            .into_iter()
            .flatten()
        {
            if let Some(decoded) = picture.image.clone().use_render_image(window, cx) {
                let size = decoded.size(0);
                picture.size = Some((size.width.0, size.height.0));
            }
            shown.push(picture.image.clone());
        }
        let old = std::mem::replace(&mut self.pictures, shown);
        for image in old {
            if self.pictures.iter().any(|kept| kept.id() == image.id()) {
                continue;
            }
            if let Some(decoded) = image.clone().get_render_image(window, cx) {
                cx.drop_image(decoded, Some(window));
            }
            image.remove_asset(cx);
        }
    }

    pub fn pictures_view(
        &self,
        path: &str,
        pictures: &[Picture],
        message: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let edit = path.to_owned();
        let deleted = pictures.len() == 1 && pictures[0].label == "Before";
        let title = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .bg(rgb(theme::TAB_ACTIVE))
            .child(
                icon_button("back-review", IconName::ArrowLeft, "Back to review").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.projects[this.active].source = None;
                        cx.notify();
                    }),
                ),
            )
            .child(div().text_sm().truncate().child(path.to_owned()))
            .when(deleted, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::DANGER))
                        .child("Deleted"),
                )
            })
            .child(div().flex_1())
            .when(!raster(path) && !deleted, |d| {
                d.child(
                    button("Edit", false).on_click(cx.listener(move |this, _, window, cx| {
                        this.show_source(edit.clone(), Some(1), window, cx);
                    })),
                )
            });
        let panes = pictures.iter().map(|picture| {
            let mut caption = vec![file_size(picture.bytes)];
            if let Some((width, height)) = picture.size {
                caption.insert(0, format!("{width} x {height}"));
            }
            if !picture.label.is_empty() {
                caption.insert(0, picture.label.to_owned());
            }
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .rounded(px(8.))
                        // A middle gray keeps both dark and light art visible.
                        .bg(rgb(0x4a4a4a))
                        // A fixed box, or the image's own shape sets its height.
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .p_4()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(picture.image.clone())
                                        .id(("picture", picture.image.id()))
                                        .size_full()
                                        .max_h_full()
                                        .object_fit(ObjectFit::ScaleDown)
                                        .with_fallback(|| {
                                            div()
                                            .text_sm()
                                            .child("This image cannot be shown. It may be damaged.")
                                            .into_any_element()
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(caption.join("  ·  ")),
                )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(title)
            .children(message.map(|text| div().p_4().text_sm().child(text.to_owned())))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_4()
                    .p_4()
                    .children(panes),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{file_size, format, raster};

    #[test]
    fn images_are_known_by_extension() {
        for path in ["a/logo.PNG", "b.jpeg", "c.webp", "d.gif", "e.ico", "f.tiff"] {
            assert!(format(path).is_some() && raster(path), "{path}");
        }
        assert!(format("icon.svg").is_some() && !raster("icon.svg"));
        for path in ["png", "main.rs", "a.png/notes.txt"] {
            assert!(format(path).is_none(), "{path}");
        }
    }

    #[test]
    fn file_sizes_are_short() {
        assert_eq!(file_size(12), "12 bytes");
        assert_eq!(file_size(1536), "1.5 KiB");
        assert_eq!(file_size(3 * 1024 * 1024), "3.0 MiB");
    }
}
