//! Shared motion: hover and press fades, panel entrances and the opening splash.
//! Durations stay short so review never waits on an animation. Spatial motion
//! honors the Windows "Animation effects" setting through `App::reduce_motion`,
//! which gpui-base reads at startup.
use gpui_kit::base::motion::{transition, ReducedMotion, Transition};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

/// Hover and press feedback.
pub const HOVER: Duration = Duration::from_millis(120);
/// Panel switches, the sidebar slide and dock content.
pub const PANEL: Duration = Duration::from_millis(200);
/// The whole opening sequence: mark in, hold, then reveal the workspace.
pub const INTRO: Duration = Duration::from_millis(1100);

/// Cubic ease-out: fast start, gentle stop.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

/// Eased progress of a phase that runs from `start` to `end` of one timeline.
pub fn phase(t: f32, start: f32, end: f32) -> f32 {
    if end <= start {
        return if t >= end { 1. } else { 0. };
    }
    ease_out((t - start) / (end - start))
}

/// A slow breathing opacity for temporary "working" text.
pub fn pulse(t: f32) -> f32 {
    0.55 + 0.45 * (0.5 + 0.5 * (t.fract() * std::f32::consts::TAU).cos())
}

/// Overlay strength for a pointer state, scaled by the control's tint strength.
pub fn overlay_alpha(hovered: bool, pressed: bool, strength: f32) -> f32 {
    strength
        * match (hovered, pressed) {
            (_, true) => 1.6,
            (true, false) => 1.,
            _ => 0.,
        }
}

/// One frame of the opening splash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Splash {
    /// Opacity of the cover over the workspace.
    pub cover: f32,
    /// Opacity of the wordmark.
    pub mark: f32,
    /// Downward offset of the wordmark in pixels as it settles.
    pub rise: f32,
    /// Workspace reveal progress under the fading cover.
    pub reveal: f32,
}

pub fn splash(t: f32) -> Splash {
    let mark = phase(t, 0.05, 0.4);
    Splash {
        cover: 1. - phase(t, 0.62, 1.),
        mark,
        rise: (1. - mark) * 10.,
        reveal: phase(t, 0.55, 1.),
    }
}

#[derive(Default, Clone, Copy)]
struct PointerState {
    hovered: bool,
    pressed: bool,
}

/// An interactive div whose hover and press feedback fades in and out.
/// It accepts the usual builder calls, so it replaces `div().id(..)` directly.
/// The feedback is a tinted overlay, so a caller's own background still shows.
#[derive(IntoElement)]
pub struct Hover {
    id: ElementId,
    inner: Stateful<Div>,
    radius: Pixels,
    tint: Hsla,
    strength: f32,
}

pub fn hover(id: impl Into<ElementId>) -> Hover {
    let id = id.into();
    Hover {
        inner: div().id(id.clone()),
        id,
        radius: px(6.),
        tint: white(),
        strength: 0.06,
    }
}

impl Hover {
    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    /// Overlay color and its hover opacity. Pressing deepens it.
    pub fn tint(mut self, color: u32, strength: f32) -> Self {
        self.tint = rgb(color).into();
        self.strength = strength;
        self
    }
}

impl Styled for Hover {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl InteractiveElement for Hover {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl StatefulInteractiveElement for Hover {}

impl ParentElement for Hover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements)
    }
}

impl RenderOnce for Hover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::NamedChild(self.id.clone().into(), "pointer".into());
        let state = window.use_keyed_state(key, cx, |_, _| PointerState::default());
        let now = *state.read(cx);
        // A fade is not spatial motion, so it keeps its timing under reduced motion.
        let alpha = transition(
            (self.id.clone(), "hover-alpha"),
            overlay_alpha(now.hovered, now.pressed, self.strength),
            Transition::new(HOVER).reduced_motion(ReducedMotion::Continue),
            window,
            cx,
        );
        let (on_hover, on_down, on_up) = (state.clone(), state.clone(), state);
        let tint = self.tint;
        let radius = self.radius;
        self.inner
            .relative()
            .on_hover(move |hovered, _, cx| {
                let hovered = *hovered;
                on_hover.update(cx, |s, cx| {
                    if s.hovered != hovered {
                        s.hovered = hovered;
                        s.pressed &= hovered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                on_down.update(cx, |s, cx| {
                    s.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                on_up.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .when(alpha > 0.001, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .bg(tint.opacity(alpha)),
                )
            })
    }
}

/// Fades and lifts content in whenever `key` changes, such as a panel switch.
#[derive(IntoElement)]
pub struct Enter {
    key: ElementId,
    child: AnyElement,
    grow: bool,
    lift: f32,
}

/// A flexible panel that fills the remaining space of a column.
pub fn enter(key: impl Into<ElementId>, child: impl IntoElement) -> Enter {
    Enter {
        key: key.into(),
        child: child.into_any_element(),
        grow: true,
        lift: 6.,
    }
}

impl Enter {
    /// Size to the content instead of filling the column.
    pub fn fit(mut self) -> Self {
        self.grow = false;
        self
    }
}

impl RenderOnce for Enter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let lift = self.lift;
        let wrapper = div()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .when(self.grow, |d| d.flex_1().min_h_0())
            .when(!self.grow, |d| d.flex_none())
            .child(self.child);
        if cx.reduce_motion() {
            return wrapper.into_any_element();
        }
        wrapper
            .with_animation(
                self.key,
                Animation::new(PANEL).with_easing(ease_out),
                move |d, t| d.opacity(t).top(px((1. - t) * lift)),
            )
            .into_any_element()
    }
}

/// Text that breathes while work is in progress. Still under reduced motion.
pub fn working(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let label = div().child(text.into());
    if cx.reduce_motion() {
        return label.into_any_element();
    }
    label
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1400)).repeat(),
            |d, t| d.opacity(pulse(t)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{ease_out, overlay_alpha, phase, pulse, splash, HOVER, INTRO, PANEL};
    use std::time::Duration;

    #[test]
    fn easing_starts_and_ends_exactly() {
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
        assert_eq!(ease_out(-1.), 0.);
        assert_eq!(ease_out(2.), 1.);
        assert!(ease_out(0.5) > 0.5, "ease-out front-loads progress");
    }

    #[test]
    fn phases_wait_for_their_window() {
        assert_eq!(phase(0.2, 0.5, 1.), 0.);
        assert_eq!(phase(1., 0.5, 1.), 1.);
        assert!(phase(0.75, 0.5, 1.) > 0.5);
        assert_eq!(phase(0.4, 0.5, 0.5), 0.);
        assert_eq!(phase(0.5, 0.5, 0.5), 1.);
    }

    #[test]
    fn splash_covers_then_reveals_the_workspace() {
        let start = splash(0.);
        assert_eq!((start.cover, start.mark, start.reveal), (1., 0., 0.));
        assert_eq!(start.rise, 10.);
        let hold = splash(0.5);
        assert_eq!(hold.cover, 1.);
        assert_eq!(hold.mark, 1.);
        let end = splash(1.);
        assert_eq!((end.cover, end.reveal, end.rise), (0., 1., 0.));
    }

    #[test]
    fn pressing_is_stronger_than_hovering() {
        assert_eq!(overlay_alpha(false, false, 0.06), 0.);
        let hover = overlay_alpha(true, false, 0.06);
        let press = overlay_alpha(true, true, 0.06);
        assert!(hover > 0. && press > hover);
    }

    #[test]
    fn pulse_stays_readable() {
        for i in 0..=20 {
            let v = pulse(i as f32 / 20.);
            assert!((0.55..=1.0001).contains(&v), "{v}");
        }
        assert!((pulse(0.) - 1.).abs() < 1e-5);
    }

    #[test]
    fn durations_stay_short() {
        assert!(HOVER < PANEL && PANEL < INTRO);
        assert!(INTRO <= Duration::from_millis(1200));
    }
}
