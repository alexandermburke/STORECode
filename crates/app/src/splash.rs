//! The opening splash. The lotus blooms from the center petal outward, the
//! wordmark settles under it, then the cover fades to reveal the workspace.
//! Projects load behind it, and a click skips it. Reduced motion never shows it.
use crate::motion::{phase, INTRO};
use crate::{theme, Workspace};
use gpui_kit::*;
use std::sync::{Arc, OnceLock};

/// Size of the lotus in pixels.
const LOTUS: f32 = 112.;
/// Full width of the line under the wordmark.
const RULE: f32 = 200.;

/// The petals of `assets/store-code.svg` from the center outward: fill, path
/// and whether the petal is mirrored to the other side.
pub const PETALS: [(&str, &str, bool); 4] = [
    (
        "#ff9b56",
        "M64 7 C59 20 46 33 46 51 C46 69 61 79 64 93 C67 79 82 69 82 51 C82 33 69 20 64 7Z",
        false,
    ),
    (
        "#f45c66",
        "M16 32 C23 38 36 36 43 50 C41 70 57 78 60 94 C39 66 25 71 22 57 C20 47 23 44 16 32Z",
        true,
    ),
    (
        "#c44178",
        "M3 67 C26 55 46 85 55 93 Q60 98 62 103 C54 96 47 100 34 96 C10 89 15 73 3 67Z",
        true,
    ),
    (
        "#891675",
        "M4 89 C23 88 27 104 46 101 Q56 99 62.5 109 C51 121 34 120 22 113 C12 107 11 96 4 89Z",
        true,
    ),
];

/// One frame of the splash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Opacity of the cover over the workspace.
    pub cover: f32,
    /// How far each petal layer has opened, center first.
    pub petals: [f32; PETALS.len()],
    /// Wordmark entrance.
    pub title: f32,
    /// How far the line under the wordmark has drawn.
    pub rule: f32,
    /// Tagline and version entrance.
    pub detail: f32,
    /// Workspace reveal progress under the fading cover.
    pub reveal: f32,
}

pub fn frame(t: f32) -> Frame {
    Frame {
        cover: 1. - phase(t, 0.82, 1.),
        petals: std::array::from_fn(|i| {
            let start = 0.03 + 0.06 * i as f32;
            phase(t, start, start + 0.3)
        }),
        title: phase(t, 0.26, 0.52),
        rule: phase(t, 0.34, 0.62),
        detail: phase(t, 0.42, 0.66),
        reveal: phase(t, 0.8, 1.),
    }
}

fn petal_svg((fill, path, mirrored): (&str, &str, bool)) -> String {
    let shape = format!(r#"<path fill="{fill}" d="{path}"/>"#);
    let mirror = if mirrored {
        format!(r#"<g transform="translate(128 0) scale(-1 1)">{shape}</g>"#)
    } else {
        String::new()
    };
    // GPUI draws SVG images at twice this size, which keeps edges smooth.
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="112" height="112" viewBox="0 0 128 128">{shape}{mirror}</svg>"#
    )
}

fn petals() -> &'static [Arc<Image>; PETALS.len()] {
    static IMAGES: OnceLock<[Arc<Image>; PETALS.len()]> = OnceLock::new();
    IMAGES.get_or_init(|| {
        PETALS.map(|petal| {
            Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                petal_svg(petal).into_bytes(),
            ))
        })
    })
}

fn animation() -> Animation {
    Animation::new(INTRO)
}

fn lotus() -> impl IntoElement {
    div()
        .relative()
        .flex_none()
        .size(px(LOTUS))
        .children(petals().iter().enumerate().map(|(i, image)| {
            img(image.clone()).absolute().with_animation(
                ("splash-petal", i),
                animation(),
                move |d, t| {
                    // Petals open from the base of the flower.
                    let open = frame(t).petals[i];
                    let size = LOTUS * (0.8 + 0.2 * open);
                    d.opacity(open)
                        .size(px(size))
                        .left(px((LOTUS - size) / 2.))
                        .top(px(LOTUS - size))
                },
            )
        }))
}

/// The cover over the whole window.
pub fn overlay(cx: &mut Context<Workspace>) -> impl IntoElement {
    let title = div()
        .relative()
        .mt(px(28.))
        .flex()
        .gap(px(9.))
        .text_size(px(34.))
        .line_height(px(42.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child("STORE"))
        .child(
            div()
                .font_weight(FontWeight::LIGHT)
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Code"),
        )
        .with_animation("splash-title", animation(), |d, t| {
            let title = frame(t).title;
            d.opacity(title).top(px((1. - title) * 10.))
        });
    let rule = div()
        .mt(px(18.))
        .h(px(1.))
        .bg(rgb(theme::SELECTION))
        .with_animation("splash-rule", animation(), |d, t| {
            d.w(px(RULE * frame(t).rule))
        });
    let tagline = div()
        .mt(px(16.))
        .text_sm()
        .text_color(rgb(theme::TEXT_MUTED))
        .child("Review what your agents changed")
        .with_animation("splash-tagline", animation(), |d, t| {
            d.opacity(frame(t).detail)
        });
    let version = div()
        .absolute()
        .bottom(px(28.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .text_xs()
        .text_color(rgb(theme::TEXT_FAINT))
        .child(concat!("Version ", env!("CARGO_PKG_VERSION")))
        .with_animation("splash-version", animation(), |d, t| {
            d.opacity(frame(t).detail)
        });
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgb(theme::SIDEBAR))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.intro = false;
                cx.notify();
            }),
        )
        .child(lotus())
        .child(title)
        .child(rule)
        .child(tagline)
        .child(version)
        .with_animation("splash-cover", animation(), |d, t| {
            d.opacity(frame(t).cover)
        })
}

#[cfg(test)]
mod tests {
    use super::{frame, PETALS};

    #[test]
    fn splash_covers_then_reveals_the_workspace() {
        let start = frame(0.);
        assert_eq!((start.cover, start.title, start.reveal), (1., 0., 0.));
        assert_eq!(start.petals, [0.; 4]);
        let hold = frame(0.7);
        assert_eq!((hold.cover, hold.reveal), (1., 0.));
        assert_eq!((hold.title, hold.rule, hold.detail), (1., 1., 1.));
        assert_eq!(hold.petals, [1.; 4]);
        let end = frame(1.);
        assert_eq!((end.cover, end.reveal), (0., 1.));
    }

    #[test]
    fn petals_open_from_the_center_outward() {
        let petals = frame(0.2).petals;
        assert!(petals.windows(2).all(|p| p[0] > p[1]), "{petals:?}");
    }

    #[test]
    fn petals_match_the_app_icon() {
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let icon = words(include_str!("../assets/store-code.svg"));
        for (fill, path, _) in PETALS {
            assert!(icon.contains(&format!(r#"fill="{fill}" d="{path}""#)));
        }
        assert_eq!(icon.matches("<path").count(), PETALS.len());
    }
}
