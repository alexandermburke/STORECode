//! Queue input and resizes in order. Only the worker owns and drops the PTY.
use super::{
    input::{mouse, paste, wheel, MouseAction, MouseButton},
    GridSize, Listener, Screen, SpawnOptions, TerminalEvent, TerminalKey, TerminalSession,
};
use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Point, Side},
    selection::{Selection, SelectionType},
    term::{viewport_to_point, Term},
};
use anyhow::{ensure, Result};
use parking_lot::Mutex;
use std::sync::{
    mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    Arc,
};

pub struct InteractiveTerminal {
    sender: SyncSender<Request>,
    term: Arc<Mutex<Term<Listener>>>,
    status: Arc<Mutex<Status>>,
}

enum Request {
    Key(TerminalKey),
    Paste(String),
    CodexNotice(String, SyncSender<bool>),
    Resize(GridSize),
    Wheel {
        lines: i32,
        column: usize,
        row: usize,
        shift: bool,
    },
    Select(Select),
    Mouse {
        button: MouseButton,
        action: MouseAction,
        column: usize,
        row: usize,
    },
}

/// Select by viewport cell. The grid tracks the selection while scrolling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    /// Click once for characters, twice for words and three or more times for lines.
    Start {
        column: usize,
        row: usize,
        right_half: bool,
        clicks: usize,
    },
    Extend {
        column: usize,
        row: usize,
        right_half: bool,
    },
    Clear,
}

fn apply_selection<T: alacritty_terminal::event::EventListener>(
    term: &mut Term<T>,
    select: Select,
) {
    let point = |column: usize, row: usize| {
        let row = row.min(term.screen_lines().saturating_sub(1));
        let column = column.min(term.columns().saturating_sub(1));
        viewport_to_point(
            term.grid().display_offset(),
            Point::new(row, Column(column)),
        )
    };
    let side = |right: bool| if right { Side::Right } else { Side::Left };
    match select {
        Select::Start {
            column,
            row,
            right_half,
            clicks,
        } => {
            let ty = match clicks {
                0 | 1 => SelectionType::Simple,
                2 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            };
            term.selection = Some(Selection::new(ty, point(column, row), side(right_half)));
        }
        Select::Extend {
            column,
            row,
            right_half,
        } => {
            let at = point(column, row);
            if let Some(selection) = term.selection.as_mut() {
                selection.update(at, side(right_half));
            }
        }
        Select::Clear => term.selection = None,
    }
}

#[derive(Default)]
struct Status {
    dirty: bool,
    title: String,
    exited: bool,
    code: Option<u32>,
    error: Option<String>,
}

pub struct Frame {
    pub screen: Screen,
    pub title: String,
    pub exited: bool,
    /// Exit code once the process ends. It can arrive a frame after `exited`.
    pub code: Option<u32>,
    pub error: Option<String>,
}

impl InteractiveTerminal {
    /// Start on a background thread. Later calls don't block.
    pub fn spawn(opts: SpawnOptions<'_>) -> Result<Self> {
        Self::spawn_with_env(opts, &[])
    }

    pub fn spawn_with_env(opts: SpawnOptions<'_>, env: &[(String, String)]) -> Result<Self> {
        let status = Arc::new(Mutex::new(Status {
            dirty: true,
            ..Default::default()
        }));
        let events = status.clone();
        let mut session = TerminalSession::spawn_with_env(opts, env, move |event| {
            let mut state = events.lock();
            match event {
                TerminalEvent::Title(title) => {
                    state.title = title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(100)
                        .collect()
                }
                TerminalEvent::Exited => state.exited = true,
                _ => {}
            }
            state.dirty = true;
        })?;
        let term = session.term.clone();
        let (sender, receiver) = sync_channel(128);
        let worker = status.clone();
        std::thread::Builder::new()
            .name("pty-input".into())
            .spawn(move || {
                let mut code = None;
                while !worker.lock().exited {
                    // ConPTY holds stdout open until the master closes. Poll on idle,
                    // then drop the session so the reader drains output before Exited.
                    let request = match receiver.recv_timeout(std::time::Duration::from_millis(150))
                    {
                        Ok(request) => request,
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => match session.child.try_wait() {
                            Ok(Some(status)) => {
                                code = Some(status.exit_code());
                                break;
                            }
                            Ok(None) => continue,
                            Err(err) => {
                                let mut state = worker.lock();
                                state.error =
                                    Some(format!("Could not check terminal status. {err}"));
                                state.dirty = true;
                                break;
                            }
                        },
                    };
                    let result = match request {
                        Request::Key(key) => {
                            // Typing clears the selection and returns to live output.
                            let mut term = session.term.lock();
                            term.scroll_display(Scroll::Bottom);
                            term.selection = None;
                            drop(term);
                            let bytes = key.encode(session.with_term(|term| *term.mode()));
                            if bytes.is_empty() {
                                continue;
                            }
                            session.write(&bytes)
                        }
                        Request::Paste(text) => {
                            session.term.lock().scroll_display(Scroll::Bottom);
                            paste(&text, session.with_term(|term| *term.mode()))
                                .and_then(|bytes| session.write(&bytes))
                        }
                        Request::CodexNotice(line, reply) => {
                            // The UI frame can be stale by the time the worker gets here.
                            // Send Enter in the same write so it cannot land after a user's edit.
                            let mode = session.with_term(|term| {
                                let mode = *term.mode();
                                (mode.contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE)
                                    && Screen::capture(term).empty_codex_prompt())
                                .then_some(mode)
                            });
                            let Some(mode) = mode else {
                                let _ = reply.send(false);
                                continue;
                            };
                            let result = paste(&line, mode).and_then(|mut bytes| {
                                bytes.push(b'\r');
                                session.write(&bytes)
                            });
                            let _ = reply.send(result.is_ok());
                            result
                        }
                        Request::Resize(size) => session.resize(size),
                        Request::Mouse {
                            button,
                            action,
                            column,
                            row,
                        } => {
                            let mode = session.with_term(|term| *term.mode());
                            match mouse(mode, button, action, column, row) {
                                Some(bytes) => session.write(&bytes),
                                None => Ok(()),
                            }
                        }
                        Request::Select(select) => {
                            apply_selection(&mut *session.term.lock(), select);
                            Ok(())
                        }
                        Request::Wheel {
                            lines,
                            column,
                            row,
                            shift,
                        } => {
                            let mode = session.with_term(|term| *term.mode());
                            match wheel(mode, lines, column, row, shift) {
                                Some(bytes) if bytes.is_empty() => Ok(()),
                                Some(bytes) => session.write(&bytes),
                                None => {
                                    session.term.lock().scroll_display(Scroll::Delta(lines));
                                    Ok(())
                                }
                            }
                        }
                    };
                    let mut state = worker.lock();
                    state.error = result.err().map(|e| e.to_string());
                    state.dirty = true;
                }
                // Output can end before the process is reaped. Wait briefly for its code.
                if code.is_none() && worker.lock().exited {
                    code = wait_for_code(&mut session);
                }
                if code.is_some() {
                    let mut state = worker.lock();
                    state.code = code;
                    state.dirty = true;
                }
            })?;
        Ok(Self {
            sender,
            term,
            status,
        })
    }

    fn send(&self, request: Request) -> Result<()> {
        self.sender.try_send(request).map_err(|err| match err {
            TrySendError::Full(_) => anyhow::anyhow!("Terminal busy. Input was not sent."),
            TrySendError::Disconnected(_) => anyhow::anyhow!("Terminal closed."),
        })
    }

    pub fn key(&self, key: TerminalKey) -> Result<()> {
        self.send(Request::Key(key))
    }

    pub fn paste(&self, text: String) -> Result<()> {
        ensure!(text.len() <= 1024 * 1024, "Paste up to 1 MiB at a time.");
        self.send(Request::Paste(text))
    }

    /// A true receipt confirms a PTY write, not an inbox read.
    pub fn codex_notice(&self, line: String) -> Result<Receiver<bool>> {
        ensure!(
            line.starts_with("[STORE Code] ") && !line.chars().any(char::is_control),
            "Invalid inbox notice"
        );
        let (tx, rx) = sync_channel(1);
        self.send(Request::CodexNotice(line, tx))?;
        Ok(rx)
    }

    /// Positive lines scroll back. Fullscreen apps get wheel events or arrow keys.
    pub fn scroll(&self, lines: i32, column: usize, row: usize, shift: bool) -> Result<()> {
        if lines == 0 {
            return Ok(());
        }
        self.send(Request::Wheel {
            lines,
            column,
            row,
            shift,
        })
    }

    /// Only send clicks to apps that requested them.
    pub fn mouse(
        &self,
        button: MouseButton,
        action: MouseAction,
        column: usize,
        row: usize,
    ) -> Result<()> {
        self.send(Request::Mouse {
            button,
            action,
            column,
            row,
        })
    }

    pub fn select(&self, select: Select) -> Result<()> {
        self.send(Request::Select(select))
    }

    pub fn resize(&self, size: GridSize) -> Result<()> {
        ensure!(size.cols >= 2 && size.rows > 0, "Invalid terminal size.");
        self.send(Request::Resize(size))
    }

    /// Reuse the last frame while idle or while the parser holds the lock.
    pub fn try_frame(&self) -> Option<Frame> {
        let mut status = self.status.try_lock()?;
        if !status.dirty {
            return None;
        }
        let term = self.term.try_lock()?;
        status.dirty = false;
        let title = status.title.clone();
        let exited = status.exited;
        let code = status.code;
        let error = status.error.take();
        drop(status);
        Some(Frame {
            screen: Screen::capture(&term),
            title,
            exited,
            code,
            error,
        })
    }
}

/// Short status for an ended process. Windows NTSTATUS codes read better in hex.
pub fn exit_label(code: Option<u32>) -> String {
    match code {
        None => "Exited".into(),
        Some(code) if code >= 0x1000_0000 => format!("Exited (code 0x{code:08X})"),
        Some(code) => format!("Exited (code {code})"),
    }
}

fn wait_for_code(session: &mut TerminalSession) -> Option<u32> {
    for _ in 0..40 {
        match session.child.try_wait() {
            Ok(Some(status)) => return Some(status.exit_code()),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for(term: &InteractiveTerminal, done: impl Fn(&Frame) -> bool) -> Frame {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut last = String::new();
        loop {
            if let Some(frame) = term.try_frame() {
                assert_eq!(frame.error, None);
                if done(&frame) {
                    return frame;
                }
                last = frame.screen.text();
            }
            assert!(Instant::now() < deadline, "Last frame: {last:?}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    #[cfg(unix)]
    fn inbox_notice_rechecks_the_prompt_before_submitting() -> Result<()> {
        // Simulate the terminal UI locally, without running a provider.
        let script = r#"
            stty -echo
            printf '\033[?2004h\033[7;1H› \033[2mAsk Codex\033[0m\033[7;3H'
            IFS= read -r line
            test "$line" = "$(printf '\033[200~[STORE Code] notice\033[201~')" || exit 1
            printf '\033[7;1H› draft\033[K'
            IFS= read -r line
            test "$line" = done
        "#;
        let cwd = std::env::current_dir()?;
        let term = InteractiveTerminal::spawn(SpawnOptions {
            command: vec!["sh".into(), "-c".into(), script.into()],
            cwd: &cwd,
            size: GridSize { cols: 80, rows: 10 },
        })?;
        wait_for(&term, |f| f.screen.empty_codex_prompt());
        let send = || term.codex_notice("[STORE Code] notice".into());
        assert!(send()?.recv_timeout(Duration::from_secs(2))?);
        wait_for(&term, |f| f.screen.text().contains("› draft"));
        assert!(!send()?.recv_timeout(Duration::from_secs(2))?);
        for key in ["d", "o", "n", "e", "enter"] {
            term.key(TerminalKey {
                key: key.into(),
                text: Some(key.into()),
                ..Default::default()
            })?;
        }
        assert_eq!(wait_for(&term, |f| f.code.is_some()).code, Some(0));
        Ok(())
    }

    #[test]
    fn exit_labels_name_the_code() {
        assert_eq!(exit_label(None), "Exited");
        assert_eq!(exit_label(Some(0)), "Exited (code 0)");
        assert_eq!(exit_label(Some(130)), "Exited (code 130)");
        assert_eq!(exit_label(Some(0xC000_013A)), "Exited (code 0xC000013A)");
    }

    #[test]
    fn exit_code_reaches_the_frame() -> Result<()> {
        let command = if cfg!(windows) {
            vec!["cmd.exe".into(), "/D".into(), "/C".into(), "exit 7".into()]
        } else {
            vec!["sh".into(), "-c".into(), "exit 7".into()]
        };
        let cwd = std::env::current_dir()?;
        let term = InteractiveTerminal::spawn(SpawnOptions {
            cwd: &cwd,
            command,
            size: GridSize { cols: 40, rows: 6 },
        })?;
        let frame = wait_for(&term, |f| f.exited && f.code.is_some());
        assert_eq!(frame.code, Some(7));
        Ok(())
    }

    #[test]
    fn mouse_selection_copies_characters_words_and_lines() {
        use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};
        let mut term = Term::new(
            Default::default(),
            &GridSize { cols: 20, rows: 3 },
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"hello world\r\nsecond line");
        let start = |column, clicks| Select::Start {
            column,
            row: 0,
            right_half: false,
            clicks,
        };
        apply_selection(&mut term, start(0, 1));
        apply_selection(
            &mut term,
            Select::Extend {
                column: 4,
                row: 0,
                right_half: true,
            },
        );
        let screen = Screen::capture(&term);
        assert_eq!(screen.selection.as_deref(), Some("hello"));
        assert!(screen.rows[0][0].selected && screen.rows[0][0].text == "hello");
        assert!(!screen.rows[0][1].selected);
        apply_selection(&mut term, start(8, 2));
        assert_eq!(Screen::capture(&term).selection.as_deref(), Some("world"));
        apply_selection(&mut term, start(3, 3));
        apply_selection(
            &mut term,
            Select::Extend {
                column: 0,
                row: 1,
                right_half: false,
            },
        );
        assert_eq!(
            Screen::capture(&term).selection.as_deref(),
            Some("hello world\nsecond line")
        );
        apply_selection(&mut term, Select::Clear);
        assert_eq!(Screen::capture(&term).selection, None);
    }

    #[test]
    fn wheel_scrolls_history_and_typing_returns_to_the_live_screen() -> Result<()> {
        let command = if cfg!(windows) {
            vec![
                "cmd.exe".into(),
                "/D".into(),
                "/Q".into(),
                "/K".into(),
                "for /L %i in (1,1,40) do @echo line-%i".into(),
            ]
        } else {
            vec![
                "sh".into(),
                "-c".into(),
                "for i in $(seq 1 40); do echo line-$i; done; exec sh".into(),
            ]
        };
        let cwd = std::env::current_dir()?;
        let term = InteractiveTerminal::spawn(SpawnOptions {
            cwd: &cwd,
            command,
            size: GridSize { cols: 40, rows: 6 },
        })?;
        wait_for(&term, |f| f.screen.text().contains("line-40"));
        // Wait for ConPTY's final repaint before scrolling.
        std::thread::sleep(Duration::from_millis(300));
        term.scroll(20, 0, 0, false)?;
        let back = wait_for(&term, |f| f.screen.display_offset > 0);
        assert!(
            !back.screen.text().contains("line-40"),
            "{}",
            back.screen.text()
        );
        term.key(TerminalKey {
            text: Some("x".into()),
            ..Default::default()
        })?;
        wait_for(&term, |f| f.screen.display_offset == 0);
        Ok(())
    }

    #[test]
    fn resizes_then_sends_real_input_and_reads_the_result() -> Result<()> {
        let command = if cfg!(windows) {
            vec!["cmd.exe".into(), "/D".into(), "/Q".into()]
        } else {
            vec!["sh".into()]
        };
        let cwd = std::env::current_dir()?;
        let term = InteractiveTerminal::spawn_with_env(
            SpawnOptions {
                cwd: &cwd,
                command,
                size: GridSize { cols: 80, rows: 12 },
            },
            &[("STORE_CODE_PTY_TEST".into(), "result".into())],
        )?;
        assert!(term.resize(GridSize { cols: 0, rows: 0 }).is_err());
        term.resize(GridSize { cols: 72, rows: 9 })?;
        let echo = if cfg!(windows) {
            "echo %STORE_CODE_PTY_TEST%-"
        } else {
            "echo $STORE_CODE_PTY_TEST-"
        };
        term.paste(echo.into())?;
        term.key(TerminalKey {
            text: Some("42".into()),
            ..Default::default()
        })?;
        term.key(TerminalKey {
            key: "enter".into(),
            ..Default::default()
        })?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut last = String::new();
        loop {
            if let Some(frame) = term.try_frame() {
                assert_eq!(frame.error, None);
                last = frame.screen.text();
                if frame.screen.rows.len() == 9 && last.lines().any(|s| s.trim() == "result-42") {
                    assert_eq!(
                        frame.screen.rows[0].iter().map(|r| r.width).sum::<usize>(),
                        72
                    );
                    return Ok(());
                }
            }
            assert!(Instant::now() < deadline, "Last frame: {last:?}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}
