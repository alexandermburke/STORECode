//! Terminal sessions for STORE Code.
//!
//! - PTY: `portable-pty` (ConPTY on Windows).
//! - Terminal state and escape-code parsing: `alacritty_terminal` (same as Zed).
//!
//! The UI uses [`InteractiveTerminal`] for queued input, resize and frame snapshots.
//! [`TerminalSession`] owns the PTY and exposes blocking operations for worker threads.

mod input;
mod interactive;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
pub mod program;
mod screen;

pub use input::{MouseAction, MouseButton, TerminalKey};
pub use interactive::{Frame, InteractiveTerminal, Select};
pub use screen::{Run, Screen};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{self, Term};
use alacritty_terminal::vte::ansi;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

/// Terminal grid size in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

/// Forwards terminal events (title changes, bell, PTY write-backs) to the app.
#[derive(Clone)]
pub struct Listener {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    on_event: Arc<dyn Fn(TerminalEvent) + Send + Sync>,
}

/// Events the UI cares about.
#[derive(Debug, Clone)]
pub enum TerminalEvent {
    /// New output arrived; the UI should repaint.
    Wakeup,
    Title(String),
    Bell,
    Exited,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                let _ = self.writer.lock().write_all(text.as_bytes());
            }
            Event::Title(t) => (self.on_event)(TerminalEvent::Title(t)),
            Event::ResetTitle => (self.on_event)(TerminalEvent::Title(String::new())),
            Event::Bell => (self.on_event)(TerminalEvent::Bell),
            _ => {}
        }
    }
}

/// A running shell or CLI (e.g. `claude`, `codex`, `npm run dev`) in a PTY.
pub struct TerminalSession {
    term: Arc<Mutex<Term<Listener>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    size: GridSize,
}

/// What to run in a new terminal.
pub struct SpawnOptions<'a> {
    /// Program and args. Empty means the default shell.
    pub command: Vec<String>,
    pub cwd: &'a Path,
    pub size: GridSize,
}

/// The default interactive shell for this OS.
pub fn default_shell() -> Vec<String> {
    if cfg!(windows) {
        // Prefer PowerShell 7, fall back to Windows PowerShell.
        if which("pwsh.exe") {
            vec!["pwsh.exe".into(), "-NoLogo".into()]
        } else {
            vec!["powershell.exe".into(), "-NoLogo".into()]
        }
    } else if cfg!(target_os = "macos") {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| Path::new(s).is_absolute() && Path::new(s).is_file())
            .unwrap_or_else(|| "/bin/zsh".into());
        vec![shell, "-l".into()]
    } else {
        vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())]
    }
}

fn which(exe: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|p| p.join(exe).is_file()))
        .unwrap_or(false)
}

impl TerminalSession {
    /// Spawn a process in a new PTY. `on_event` is called from a background
    /// thread whenever the screen changes or the process exits.
    pub fn spawn(
        opts: SpawnOptions<'_>,
        on_event: impl Fn(TerminalEvent) + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::spawn_with_env(opts, &[], on_event)
    }

    /// Apply overrides only to the child process.
    pub fn spawn_with_env(
        opts: SpawnOptions<'_>,
        env: &[(String, String)],
        on_event: impl Fn(TerminalEvent) + Send + Sync + 'static,
    ) -> Result<Self> {
        let on_event: Arc<dyn Fn(TerminalEvent) + Send + Sync> = Arc::new(on_event);
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows: opts.size.rows,
                cols: opts.size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("open pty")?;

        let argv = if opts.command.is_empty() {
            default_shell()
        } else {
            opts.command
        };
        let mut cmd = CommandBuilder::new(&argv[0]);
        cmd.args(&argv[1..]);
        cmd.cwd(opts.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        #[cfg(target_os = "macos")]
        {
            let path = macos::child_path(
                cmd.get_env("PATH").unwrap_or_default(),
                std::env::home_dir().as_deref(),
            )?;
            cmd.env("PATH", path);
            if cmd.get_env("LANG").is_none() && cmd.get_env("LC_ALL").is_none() {
                cmd.env("LANG", "en_US.UTF-8");
            }
        }
        for (key, value) in env {
            cmd.env(key, value);
        }
        #[cfg(windows)]
        if let Some(exe) = cmd
            .get_env("PATH")
            .and_then(|path| program::find(&argv[0], path))
        {
            cmd.get_argv_mut()[0] = exe.into_os_string();
        }

        let child = pair.slave.spawn_command(cmd).context("spawn command")?;
        drop(pair.slave);

        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().context("pty writer")?));
        let mut reader = pair.master.try_clone_reader().context("pty reader")?;

        let listener = Listener {
            writer: writer.clone(),
            on_event: on_event.clone(),
        };
        let term = Arc::new(Mutex::new(Term::new(
            term::Config::default(),
            &opts.size,
            listener,
        )));

        let term_for_reader = term.clone();
        std::thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut parser: ansi::Processor = ansi::Processor::new();
                let mut buf = [0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let mut t = term_for_reader.lock();
                            parser.advance(&mut *t, &buf[..n]);
                            drop(t);
                            on_event(TerminalEvent::Wakeup);
                        }
                    }
                }
                on_event(TerminalEvent::Exited);
            })?;

        Ok(Self {
            term,
            writer,
            master: pair.master,
            child,
            size: opts.size,
        })
    }

    /// Send bytes (keystrokes, pasted text) to the process.
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut w = self.writer.lock();
        w.write_all(bytes)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&mut self, size: GridSize) -> Result<()> {
        if size == self.size {
            return Ok(());
        }
        self.master.resize(PtySize {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        self.term.lock().resize(size);
        self.size = size;
        Ok(())
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Read the terminal state (for rendering) under the lock.
    pub fn with_term<R>(&self, f: impl FnOnce(&Term<Listener>) -> R) -> R {
        f(&self.term.lock())
    }

    /// Plain text of the visible screen, one string per row. Handy for tests
    /// and for "copy terminal output to agent" features.
    pub fn screen_text(&self) -> Vec<String> {
        self.with_term(render_screen_text)
    }

    /// Read the visible screen without waiting. If the grid is busy, keep
    /// the previous frame and retry on the next repaint.
    pub fn try_screen_text(&self) -> Option<Vec<String>> {
        let term = self.term.try_lock()?;
        Some(render_screen_text(&term))
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Kill the process.
    ///
    /// TODO(windows): put each session in a Job Object so `npm run dev` and its
    /// child processes die with the tab. `Child::kill` only ends the top process.
    pub fn kill(&mut self) -> Result<()> {
        self.child.kill()?;
        Ok(())
    }
}

fn render_screen_text(term: &Term<Listener>) -> Vec<String> {
    let grid = term.grid();
    (0..grid.screen_lines())
        .map(|row| {
            let line = &grid[Line(row as i32)];
            let s: String = (0..grid.columns()).map(|c| line[Column(c)].c).collect();
            s.trim_end().to_string()
        })
        .collect()
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn spawn_echo() -> Result<TerminalSession> {
        let cwd = std::env::current_dir()?;
        let command = if cfg!(windows) {
            vec!["cmd.exe".into(), "/c".into(), "echo hello-from-pty".into()]
        } else {
            vec!["sh".into(), "-c".into(), "echo hello-from-pty".into()]
        };
        TerminalSession::spawn(
            SpawnOptions {
                command,
                cwd: &cwd,
                size: GridSize { cols: 80, rows: 24 },
            },
            |_| {},
        )
    }

    #[test]
    fn try_screen_text_skips_busy_grid() -> Result<()> {
        let session = spawn_echo()?;
        let term = session.term.clone();
        let (ready, locked) = std::sync::mpsc::channel();
        let (release, done) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _guard = term.lock();
            ready.send(()).unwrap();
            // Bound the wait so a blocking read fails the test without hanging it.
            done.recv_timeout(Duration::from_secs(5))
        });

        locked.recv()?;
        assert_eq!(session.try_screen_text(), None);
        release.send(())?;
        holder.join().unwrap()?;
        Ok(())
    }

    #[test]
    fn runs_command_and_reads_screen() -> Result<()> {
        let session = spawn_echo()?;
        let start = Instant::now();
        loop {
            if session
                .try_screen_text()
                .into_iter()
                .flatten()
                .any(|l| l.contains("hello-from-pty"))
            {
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(10) {
                panic!("no output, screen was: {:#?}", session.screen_text());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
