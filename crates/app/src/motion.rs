//! Shared UI timing. GPUI reads Windows animation settings at startup.
//! Use `App::reduce_motion` for movement.
use gpui_kit::base::motion::{transition, ReducedMotion, Transition};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

/// Hover and press fades.
pub const HOVER: Duration = Duration::from_millis(120);
/// Panel, sidebar and dock transitions.
pub const PANEL: Duration = Duration::from_millis(200);
/// Full splash duration, including the reveal.
pub const INTRO: Duration = Duration::from_millis(2400);

/// Cubic ease-out.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

/// Ease from `start` to `end`.
pub fn phase(t: f32, start: f32, end: f32) -> f32 {
    if end <= start {
        return if t >= end { 1. } else { 0. };
    }
    ease_out((t - start) / (end - start))
}

/// Pulse the working label.
pub fn pulse(t: f32) -> f32 {
    0.55 + 0.45 * (0.5 + 0.5 * (t.fract() * std::f32::consts::TAU).cos())
}

/// Scale the tint for hover and press.
pub fn overlay_alpha(hovered: bool, pressed: bool, strength: f32) -> f32 {
    strength
        * match (hovered, pressed) {
            (_, true) => 1.6,
            (true, false) => 1.,
            _ => 0.,
        }
}

#[derive(Default, Clone, Copy)]
struct PointerState {
    hovered: bool,
    pressed: bool,
}

/// Use in place of `div().id(..)`. Hover and press fades preserve the background.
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

    /// Set the hover tint and opacity. Pressing increases opacity.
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
        // Reduced motion still allows fades.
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

/// Fade and lift the content when `key` changes.
#[derive(IntoElement)]
pub struct Enter {
    key: ElementId,
    child: AnyElement,
    grow: bool,
    lift: f32,
}

/// Fill the rest of the column.
pub fn enter(key: impl Into<ElementId>, child: impl IntoElement) -> Enter {
    Enter {
        key: key.into(),
        child: child.into_any_element(),
        grow: true,
        lift: 6.,
    }
}

impl Enter {
    /// Fit the panel to its content.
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

/// Pulse the working text unless reduced motion is on.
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
    use super::{ease_out, overlay_alpha, phase, pulse, HOVER, INTRO, PANEL};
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
        assert!(INTRO <= Duration::from_millis(2500));
    }
}
