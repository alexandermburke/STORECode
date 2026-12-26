//! One terminal per tab. The PTY worker handles input and resizes in order.
use crate::theme;
use gpui_kit::*;
use std::{cell::Cell, ops::Range, path::PathBuf, rc::Rc, time::Duration};
use store_code_terminal::{
    Frame, GridSize, InteractiveTerminal, MouseAction, MouseButton as TermButton, Screen, Select,
    SpawnOptions, TerminalKey,
};

pub struct TerminalPanel {
    pub focus: FocusHandle,
    workspace_focus: FocusHandle,
    session: Option<InteractiveTerminal>,
    images: Vec<tempfile::TempPath>,
    frame: Option<Rc<Frame>>,
    error: Option<String>,
    size: GridSize,
    cell_width: Pixels,
    /// Last grid position for pointer mapping.
    grid_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Carry partial scroll lines between touchpad events.
    wheel_rest: f32,
    /// Drag start cell and whether the pointer moved.
    drag: Option<((usize, usize), bool)>,
    /// Last keystroke or paste.
    last_input: Option<std::time::Instant>,
    /// Left-click cell sent to the program.
    forwarded: Option<(usize, usize)>,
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
            images: Vec::new(),
            frame: None,
            error: None,
            size,
            cell_width: px(8.),
            grid_bounds: Rc::default(),
            wheel_rest: 0.,
            drag: None,
            last_input: None,
            forwarded: None,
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

    /// Exit code once the process has ended and been reaped.
    pub fn exit_code(&self) -> Option<u32> {
        self.frame.as_ref().and_then(|f| f.code)
    }

    pub fn paste(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            self.last_input = Some(std::time::Instant::now());
            self.error = session.paste(text).err().map(|e| e.to_string());
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = k.modifiers;
        // Let Windows generate WM_CHAR for printable keys, including AltGr.
        if m.platform || uses_text_input(event) {
            return;
        }
        cx.stop_propagation();
        // On macOS, Command handles the clipboard. Send Control to the PTY,
        // including Ctrl+C with selected text and Ctrl+V for quoted insert.
        if !cfg!(target_os = "macos") && m.control && !m.alt {
            match k.key.as_str() {
                "c" if self.copy_selection(cx) => return,
                "c" if m.shift => return self.copy_screen(cx),
                "v" => return self.paste_clipboard(cx),
                _ => {}
            }
        }
        if self.exited() {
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

    fn quiet(&self) -> bool {
        !self.exited()
            && self
                .last_input
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(4))
    }

    pub fn notify_codex(&self, line: String) -> Option<std::sync::mpsc::Receiver<bool>> {
        if !self.quiet() || !self.frame.as_ref()?.screen.empty_codex_prompt() {
            return None;
        }
        self.session.as_ref()?.codex_notice(line).ok()
    }

    /// Submit one line only at an empty Claude prompt. Leave drafts and dialogs alone.
    /// Return true once the paste succeeds.
    pub fn notify_claude(&mut self, line: String, cx: &mut Context<Self>) -> bool {
        if !self.quiet()
            || line.chars().any(char::is_control)
            || !self.frame.as_ref().is_some_and(|f| f.screen.empty_prompt())
        {
            return false;
        }
        let Some(session) = &self.session else {
            return false;
        };
        if session.paste(line).is_err() {
            return false;
        }
        // Submit only if nobody typed or pasted during the delay.
        let before = self.last_input;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |panel, _| {
                if panel.last_input != before || panel.exited() {
                    return;
                }
                if let Some(session) = &panel.session {
                    let _ = session.key(TerminalKey {
                        key: "enter".into(),
                        ..Default::default()
                    });
                }
            });
        })
        .detach();
        true
    }

    /// Read the suggested prompt from an empty input box.
    pub fn suggestion(&self) -> Option<String> {
        let frame = self.frame.as_ref().filter(|f| !f.exited)?;
        frame.screen.suggestion()
    }

    fn selection(&self) -> Option<&str> {
        self.frame.as_ref()?.screen.selection.as_deref()
    }

    fn copy_screen(&self, cx: &mut Context<Self>) {
        if let Some(frame) = &self.frame {
            cx.write_to_clipboard(ClipboardItem::new_string(frame.screen.text()));
        }
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if !self.exited() {
            if let Some(item) = cx.read_from_clipboard() {
                self.paste_item(item, cx);
            }
        }
    }

    pub(super) fn insert_images(
        &mut self,
        images: Vec<crate::input_images::Attachment>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!self.exited() && self.session.is_some(), "Terminal closed");
        anyhow::ensure!(
            self.images.len() + images.len() <= 64,
            "Open another terminal to attach more images"
        );
        let paths = crate::input_images::with_images("", &images);
        self.paste(format!(" {paths} "), cx);
        if let Some(error) = &self.error {
            anyhow::bail!("{error}");
        }
        self.images.extend(images.into_iter().map(|item| item.file));
        Ok(())
    }

    fn paste_item(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        let text = item.text();
        if let Some(source) = crate::input_images::Source::clipboard(item) {
            let job = cx.background_spawn(async move { source.prepare() });
            cx.spawn(async move |this, cx| {
                let result = job.await;
                let _ = this.update(cx, |panel, cx| {
                    if let Err(error) = result.and_then(|items| panel.insert_images(items, cx)) {
                        panel.error = Some(format!("Could not paste image. {error:#}"));
                        cx.notify();
                    }
                });
            })
            .detach();
        } else if let Some(text) = text {
            self.paste(text, cx);
        }
    }

    /// Copy and clear the selection. Return false if empty.
    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selection().map(str::to_owned) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.select(Select::Clear);
        true
    }

    fn select(&self, select: Select) {
        // Selection is best effort. Keep the last frame after exit.
        if let Some(session) = &self.session {
            let _ = session.select(select);
        }
    }

    fn pointer_cell(&self, position: Point<Pixels>) -> (usize, usize, bool) {
        let bounds = self.grid_bounds.get();
        let (column, row) = cell_at(position, bounds, self.cell_width, self.size);
        let x = f32::from(position.x - bounds.left()) / f32::from(self.cell_width).max(1.);
        (column, row, x - column as f32 >= 0.5)
    }

    /// Forward clicks when the program requests them. Shift always selects text.
    fn wants_mouse(&self, shift: bool) -> bool {
        !shift && !self.exited() && self.frame.as_ref().is_some_and(|f| f.screen.mouse)
    }

    fn forward(&self, button: TermButton, action: MouseAction, column: usize, row: usize) {
        if let Some(session) = &self.session {
            let _ = session.mouse(button, action, column, row);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        let (column, row, right_half) = self.pointer_cell(event.position);
        if self.wants_mouse(event.modifiers.shift) {
            self.select(Select::Clear);
            self.forward(TermButton::Left, MouseAction::Press, column, row);
            self.forwarded = Some((column, row));
            return;
        }
        if event.modifiers.shift && self.selection().is_some() {
            self.select(Select::Extend {
                column,
                row,
                right_half,
            });
            self.drag = Some(((column, row), true));
            return;
        }
        self.select(Select::Start {
            column,
            row,
            right_half,
            clicks: event.click_count,
        });
        self.drag = Some(((column, row), event.click_count > 1));
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some(last) = self.forwarded {
            if event.pressed_button != Some(MouseButton::Left) {
                self.forwarded = None;
                return;
            }
            let (column, row, _) = self.pointer_cell(event.position);
            if (column, row) != last {
                self.forward(TermButton::Left, MouseAction::Drag, column, row);
                self.forwarded = Some((column, row));
            }
            return;
        }
        let Some((last, _)) = self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let (column, row, right_half) = self.pointer_cell(event.position);
        if (column, row) != last {
            self.drag = Some(((column, row), true));
        }
        self.select(Select::Extend {
            column,
            row,
            right_half,
        });
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if self.forwarded.take().is_some() {
            let (column, row, _) = self.pointer_cell(event.position);
            self.forward(TermButton::Left, MouseAction::Release, column, row);
            return;
        }
        // A click without dragging clears the selection.
        if let Some((_, false)) = self.drag.take() {
            self.select(Select::Clear);
        }
    }

    /// Right-click copies selected text or pastes if nothing's selected.
    fn right_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        if self.wants_mouse(event.modifiers.shift) && self.selection().is_none() {
            let (column, row, _) = self.pointer_cell(event.position);
            self.forward(TermButton::Right, MouseAction::Press, column, row);
            self.forward(TermButton::Right, MouseAction::Release, column, row);
            return;
        }
        if !self.copy_selection(cx) {
            self.paste_clipboard(cx);
        }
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

    /// Tab accepts suggestions. Shift+Tab switches Claude Code modes.
    fn send_tab(&mut self, shift: bool, cx: &mut Context<Self>) {
        if !self.exited() {
            self.send_key(
                TerminalKey {
                    key: "tab".into(),
                    shift,
                    ..Default::default()
                },
                cx,
            );
        }
    }

    fn send_key(&mut self, key: TerminalKey, cx: &mut Context<Self>) {
        self.last_input = Some(std::time::Instant::now());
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

// The CLI owns the buffer, cursor and suggestions. GPUI only forwards committed text.
// Never echo text or accept suggestions here.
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
        // Leave uncommitted text to the IME.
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
        self.paste_item(item, cx);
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
/// Match Windows Terminal's selection color.
const SELECTED: u32 = theme::TERMINAL_SELECTION;
const LINE_HEIGHT: f32 = 20.;

/// Clamp the pointer to a zero-based grid cell.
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
        let message = self.error.clone().or_else(|| {
            if self.exited() {
                Some(format!(
                    "{}.",
                    store_code_terminal::exit_label(self.exit_code())
                ))
            } else if self.session.is_none() {
                Some("Starting terminal...".into())
            } else {
                None
            }
        });
        let body = div();
        #[cfg(target_os = "macos")]
        let body = body
            .on_action(cx.listener(|panel, _: &component::input::Copy, _, cx| {
                panel.copy_selection(cx);
            }))
            .on_action(
                cx.listener(|panel, _: &component::input::Paste, _, cx| panel.paste_clipboard(cx)),
            )
            .on_action(
                cx.listener(|panel, _: &crate::macos::CopyScreen, _, cx| panel.copy_screen(cx)),
            );
        let mut body = body
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(theme::PANEL))
            .key_context("Terminal")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_click))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_down_out(cx.listener(|panel, _, window, cx| {
                if panel.focus.is_focused(window) {
                    window.focus(&panel.workspace_focus, cx);
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_action(
                cx.listener(|panel, _: &crate::TerminalTab, _, cx| panel.send_tab(false, cx)),
            )
            .on_action(
                cx.listener(|panel, _: &crate::TerminalBackTab, _, cx| panel.send_tab(true, cx)),
            )
            .on_scroll(cx.listener(Self::scroll_wheel));
        if let Some(message) = message {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::WARNING))
                    .child(message),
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
    // Use the theme for the default background.
    window.paint_quad(fill(bounds, rgb(theme::PANEL)));
    for (i, row) in screen.rows.iter().enumerate() {
        let y = bounds.top() + height * i;
        for run in row {
            let origin = point(bounds.left() + cell * run.column, y);
            if run.selected {
                window.paint_quad(fill(
                    Bounds::new(origin, size(cell * run.width, height)),
                    rgb(SELECTED),
                ));
            } else if run.background != screen.background {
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
            rgb(theme::TEXT),
        ));
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl TerminalPanel {
    pub(super) fn phone_screen(&self) -> String {
        self.error
            .clone()
            .or_else(|| self.frame.as_ref().map(|frame| frame.screen.text()))
            .unwrap_or_default()
    }

    pub(super) fn phone_input(
        &mut self,
        text: Option<String>,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let Some(session) = &self.session else {
            anyhow::bail!("Terminal unavailable")
        };
        anyhow::ensure!(!self.exited(), "Process exited");
        let key = match key.as_deref() {
            None => None,
            Some("interrupt") => Some(TerminalKey {
                key: "c".into(),
                control: true,
                ..Default::default()
            }),
            Some(
                key @ ("enter" | "escape" | "tab" | "backspace" | "up" | "down" | "left" | "right"),
            ) => Some(TerminalKey {
                key: key.to_string(),
                ..Default::default()
            }),
            _ => anyhow::bail!("Unsupported terminal key"),
        };
        if let Some(text) = text {
            session.paste(text)?;
        }
        if let Some(key) = key {
            session.key(key)?;
        }
        self.last_input = Some(std::time::Instant::now());
        cx.notify();
        Ok(())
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
