//! One project-owned terminal. The PTY worker serializes input and resize requests.
use crate::theme;
use gpui_kit::*;
use std::{cell::Cell, ops::Range, path::PathBuf, rc::Rc, time::Duration};
use store_code_terminal::{
    Frame, GridSize, InteractiveTerminal, Screen, SpawnOptions, TerminalKey,
};

pub struct TerminalPanel {
    pub focus: FocusHandle,
    workspace_focus: FocusHandle,
    session: Option<InteractiveTerminal>,
    frame: Option<Rc<Frame>>,
    error: Option<String>,
    size: GridSize,
    cell_width: Pixels,
    /// Where the grid was last painted, for mapping the pointer to cells.
    grid_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Partial wheel lines carried between precise touchpad events.
    wheel_rest: f32,
}

impl TerminalPanel {
    pub fn new(
        path: PathBuf,
        command: Vec<String>,
        env: Vec<(String, String)>,
        workspace_focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let size = GridSize {
            cols: 100,
            rows: 10,
        };
        let job = cx.background_spawn(async move {
            InteractiveTerminal::spawn_with_env(
                SpawnOptions {
                    command,
                    cwd: &path,
                    size,
                },
                &env,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let started = result.is_ok();
            if this
                .update(cx, |panel, cx| {
                    match result {
                        Ok(session) => panel.session = Some(session),
                        Err(error) => {
                            panel.error = Some(format!("Could not start terminal. {error:#}"))
                        }
                    }
                    cx.notify();
                })
                .is_err()
                || !started
            {
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                if !matches!(
                    this.update(cx, |panel, cx| {
                        if let Some(frame) = panel
                            .session
                            .as_ref()
                            .and_then(InteractiveTerminal::try_frame)
                        {
                            if frame.error.is_some() {
                                panel.error = frame.error.clone();
                            }
                            panel.frame = Some(Rc::new(frame));
                            cx.notify();
                        }
                        !panel.exited()
                    }),
                    Ok(true)
                ) {
                    break;
                }
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            workspace_focus,
            session: None,
            frame: None,
            error: None,
            size,
            cell_width: px(8.),
            grid_bounds: Rc::default(),
            wheel_rest: 0.,
        }
    }

    pub fn title(&self) -> &str {
        self.frame
            .as_ref()
            .map(|f| f.title.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or("Terminal")
    }

    pub fn exited(&self) -> bool {
        self.frame.as_ref().is_some_and(|f| f.exited)
            || (self.session.is_none() && self.error.is_some())
    }

    pub fn paste(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            self.error = session.paste(text).err().map(|e| e.to_string());
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = k.modifiers;
        // Consuming a printable key here prevents Windows from translating it
        // into WM_CHAR. Leave text (including AltGr) to the platform handler.
        if m.platform || uses_text_input(event) {
            return;
        }
        cx.stop_propagation();
        if m.control && m.shift && !m.alt && k.key == "c" {
            if let Some(frame) = &self.frame {
                cx.write_to_clipboard(ClipboardItem::new_string(frame.screen.text()));
            }
            return;
        }
        if self.exited() {
            return;
        }
        if m.control && !m.alt && k.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste(text, cx);
            }
            return;
        }
        self.send_key(
            TerminalKey {
                key: k.key.clone(),
                text: k.key_char.clone(),
                control: m.control,
                alt: m.alt,
                shift: m.shift,
            },
            cx,
        );
    }

    fn scroll_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.exited() {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        cx.stop_propagation();
        let delta = f32::from(event.delta.pixel_delta(px(LINE_HEIGHT)).y) / LINE_HEIGHT;
        self.wheel_rest += delta;
        let lines = self.wheel_rest.trunc();
        self.wheel_rest -= lines;
        let (column, row) = cell_at(
            event.position,
            self.grid_bounds.get(),
            self.cell_width,
            self.size,
        );
        let old_error = self.error.take();
        self.error = session
            .scroll(lines as i32, column, row, event.modifiers.shift)
            .err()
            .map(|e| e.to_string());
        if self.error != old_error {
            cx.notify();
        }
    }

    fn send_key(&mut self, key: TerminalKey, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            let old_error = self.error.take();
            self.error = session.key(key).err().map(|e| e.to_string());
            if self.error != old_error {
                cx.notify();
            }
        }
    }
}

fn uses_text_input(event: &KeyDownEvent) -> bool {
    let k = &event.keystroke;
    event.prefer_character_input
        || (!k.modifiers.control
            && !k.modifiers.alt
            && (k.key == "space"
                || k.key.chars().count() == 1
                || k.key_char
                    .as_deref()
                    .is_some_and(|s| s.chars().any(|c| !c.is_control()))))
}

// The foreground program owns its editable buffer, cursor and suggestions.
// GPUI supplies committed characters only. Never echo or accept a suggestion here.
impl EntityInputHandler for TerminalPanel {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        // Preedit belongs to the IME until it commits.
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !text.is_empty() && !self.exited() && !text.chars().any(char::is_control) {
            self.send_key(
                TerminalKey {
                    text: Some(text.to_owned()),
                    ..Default::default()
                },
                cx,
            );
        }
    }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            TerminalPanel::paste(self, text, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (col, row) = self.frame.as_ref()?.screen.cursor?;
        Some(Bounds::new(
            bounds.origin + point(self.cell_width * col, px(LINE_HEIGHT) * row),
            size(self.cell_width, px(LINE_HEIGHT)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.exited()
    }
}

const FONT_SIZE: f32 = 14.;
const LINE_HEIGHT: f32 = 20.;

/// The zero-based cell under the pointer, clamped to the grid.
fn cell_at(
    position: Point<Pixels>,
    bounds: Bounds<Pixels>,
    cell: Pixels,
    size: GridSize,
) -> (usize, usize) {
    let x = f32::from(position.x - bounds.left()) / f32::from(cell).max(1.);
    let y = f32::from(position.y - bounds.top()) / LINE_HEIGHT;
    (
        (x.max(0.) as usize).min(size.cols.saturating_sub(1) as usize),
        (y.max(0.) as usize).min(size.rows.saturating_sub(1) as usize),
    )
}

fn dimensions(width: f32, height: f32, cell: f32) -> GridSize {
    GridSize {
        cols: (width / cell).floor().clamp(2., 1000.) as u16,
        rows: (height / LINE_HEIGHT).floor().clamp(1., 500.) as u16,
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame.clone();
        let weak = cx.weak_entity();
        let size = self.size;
        let ready = self.session.is_some() && !self.exited();
        let face = font(theme::MONO_FONT);
        let ts = window.text_system();
        let cell = ts
            .ch_advance(ts.resolve_font(&face), px(FONT_SIZE))
            .unwrap_or(px(8.))
            .max(px(1.));
        self.cell_width = cell;
        let view = cx.entity();
        let focus = self.focus.clone();
        let grid_bounds = self.grid_bounds.clone();
        let grid = canvas(
            move |bounds, window, cx| {
                if !ready || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                    return;
                }
                let next = dimensions(
                    bounds.size.width.into(),
                    bounds.size.height.into(),
                    cell.into(),
                );
                if size != next {
                    window.defer(cx, move |_, cx| {
                        let _ = weak.update(cx, |panel, cx| {
                            if let Some(session) = &panel.session {
                                match session.resize(next) {
                                    Ok(()) => panel.size = next,
                                    Err(e) => {
                                        panel.error = Some(e.to_string());
                                        cx.notify();
                                    }
                                }
                            }
                        });
                    });
                }
            },
            move |bounds, (), window, cx| {
                grid_bounds.set(bounds);
                window.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                if let Some(f) = frame {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        paint_screen(
                            &f.screen,
                            bounds,
                            cell,
                            !f.exited && focus.is_focused(window),
                            window,
                            cx,
                        );
                    });
                }
            },
        )
        .size_full();
        let message = self.error.as_deref().or_else(|| {
            if self.exited() {
                Some("Process exited.")
            } else if self.session.is_none() {
                Some("Starting terminal...")
            } else {
                None
            }
        });
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(theme::PANEL))
            .key_context("Terminal")
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|panel, _, window, cx| {
                    window.focus(&panel.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down_out(cx.listener(|panel, _, window, cx| {
                if panel.focus.is_focused(window) {
                    window.focus(&panel.workspace_focus, cx);
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_scroll(cx.listener(Self::scroll_wheel));
        if let Some(message) = message {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(0xf2c478))
                    .child(message.to_owned()),
            );
        }
        body.child(div().flex_1().min_h_0().overflow_hidden().child(grid))
    }
}

fn paint_screen(
    screen: &Screen,
    bounds: Bounds<Pixels>,
    cell: Pixels,
    cursor: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let height = px(LINE_HEIGHT);
    // The program's default background follows the app theme.
    window.paint_quad(fill(bounds, rgb(theme::PANEL)));
    for (i, row) in screen.rows.iter().enumerate() {
        let y = bounds.top() + height * i;
        for run in row {
            let origin = point(bounds.left() + cell * run.column, y);
            if run.background != screen.background {
                window.paint_quad(fill(
                    Bounds::new(origin, size(cell * run.width, height)),
                    rgb(run.background),
                ));
            }
            if !run.underline && run.text.bytes().all(|byte| byte == b' ') {
                continue;
            }
            let mut face = font(theme::MONO_FONT);
            if run.bold {
                face.weight = FontWeight::BOLD;
            }
            if run.italic {
                face.style = FontStyle::Italic;
            }
            let style = TextRun {
                len: run.text.len(),
                font: face,
                color: rgb(run.foreground).into(),
                underline: run.underline.then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            };
            let line = window.text_system().shape_line(
                run.text.clone().into(),
                px(FONT_SIZE),
                &[style],
                Some(cell),
            );
            let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
        }
    }
    if let Some((col, row)) = screen.cursor.filter(|_| cursor) {
        let origin = point(bounds.left() + cell * col, bounds.top() + height * row);
        window.paint_quad(fill(
            Bounds::new(origin, size(px(2.), height)),
            rgb(0xeeeeee),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        cell_at, dimensions, point, px, size, uses_text_input, Bounds, GridSize, KeyDownEvent,
        Keystroke,
    };

    #[test]
    fn wheel_position_maps_to_a_cell_inside_the_grid() {
        let grid = GridSize { cols: 10, rows: 4 };
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(80.), px(80.)));
        assert_eq!(
            cell_at(point(px(117.), px(91.)), bounds, px(8.), grid),
            (2, 2)
        );
        assert_eq!(cell_at(point(px(0.), px(0.)), bounds, px(8.), grid), (0, 0));
        assert_eq!(
            cell_at(point(px(900.), px(900.)), bounds, px(8.), grid),
            (9, 3)
        );
    }

    #[test]
    fn committed_text_and_terminal_keys_take_separate_paths() {
        let event = |key: &str, text: Option<&str>, prefer| KeyDownEvent {
            keystroke: Keystroke {
                key: key.into(),
                key_char: text.map(str::to_owned),
                modifiers: Default::default(),
            },
            is_held: false,
            prefer_character_input: prefer,
        };
        for key in ["a", "1", "/", "space"] {
            assert!(uses_text_input(&event(key, None, false)));
        }
        assert!(uses_text_input(&event("a", Some("A"), false)));
        let mut altgr = event("q", Some("@"), true);
        altgr.keystroke.modifiers.control = true;
        altgr.keystroke.modifiers.alt = true;
        assert!(uses_text_input(&altgr));
        let mut ctrl_c = event("c", None, false);
        ctrl_c.keystroke.modifiers.control = true;
        assert!(!uses_text_input(&ctrl_c));
        for key in ["enter", "tab", "backspace", "left", "escape", "f7"] {
            assert!(!uses_text_input(&event(key, None, false)));
        }
    }

    #[test]
    fn size_uses_whole_cells_and_respects_minimum_grid() {
        assert_eq!(dimensions(639., 199., 8.), GridSize { cols: 79, rows: 9 });
        assert_eq!(dimensions(4., 10., 8.), GridSize { cols: 2, rows: 1 });
    }
}
