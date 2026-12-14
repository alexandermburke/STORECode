//! STORE Code - Phase 0 shell.
//!
//! VS Code-style layout: activity bar, sidebar (changed files), editor area
//! (unified diff of the selected file vs HEAD), bottom terminal panel, status bar.
//!
//! Usage: `store-code [repo-path]` (defaults to the current directory).

mod theme;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use store_code_git::diff::{unified, DiffLine};
use store_code_git::Repo;
use store_code_terminal::{GridSize, SpawnOptions, TerminalEvent, TerminalSession};

actions!(store_code, [Quit, Refresh]);

struct Workspace {
    repo: Option<Repo>,
    repo_error: Option<String>,
    branch: String,
    files: Vec<String>,
    selected: Option<usize>,
    diff: Vec<DiffLine>,
    terminal: Option<TerminalSession>,
    terminal_error: Option<String>,
    focus: FocusHandle,
}

impl Workspace {
    fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let (repo, repo_error) = match Repo::discover(&path) {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let cwd = repo
            .as_ref()
            .map(|r| r.root().to_path_buf())
            .unwrap_or(path);

        // Terminal: the reader thread flips `dirty`; a UI timer repaints.
        let dirty = Arc::new(AtomicBool::new(true));
        let flag = dirty.clone();
        let (terminal, terminal_error) = match TerminalSession::spawn(
            SpawnOptions {
                command: Vec::new(),
                cwd: &cwd,
                size: GridSize {
                    cols: 140,
                    rows: 14,
                },
            },
            move |ev| {
                if matches!(ev, TerminalEvent::Wakeup | TerminalEvent::Exited) {
                    flag.store(true, Ordering::Relaxed);
                }
            },
        ) {
            Ok(t) => (Some(t), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            if dirty.swap(false, Ordering::Relaxed) && this.update(cx, |_, cx| cx.notify()).is_err()
            {
                break;
            }
        })
        .detach();

        let mut ws = Self {
            repo,
            repo_error,
            branch: String::new(),
            files: Vec::new(),
            selected: None,
            diff: Vec::new(),
            terminal,
            terminal_error,
            focus: cx.focus_handle(),
        };
        ws.refresh();
        ws
    }

    fn refresh(&mut self) {
        let Some(repo) = &self.repo else { return };
        self.branch = repo.current_branch().unwrap_or_default();
        self.files = repo.changed_files("HEAD").unwrap_or_default();
        if let Some(i) = self.selected {
            if i < self.files.len() {
                self.select(i);
                return;
            }
        }
        self.selected = None;
        self.diff.clear();
    }

    fn select(&mut self, ix: usize) {
        let Some(repo) = &self.repo else { return };
        let Some(path) = self.files.get(ix) else {
            return;
        };
        let before = repo
            .show_file("HEAD", path)
            .ok()
            .flatten()
            .unwrap_or_default();
        let after = std::fs::read_to_string(repo.root().join(path)).unwrap_or_default();
        self.diff = unified(&before, &after, 3);
        self.selected = Some(ix);
    }

    fn on_refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        self.refresh();
        cx.notify();
    }

    fn render_activity_bar(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .pt_3()
            .w(px(48.))
            .h_full()
            .bg(rgb(theme::ACTIVITY_BAR))
            .text_color(rgb(theme::TEXT_MUTED))
            .child(div().text_color(rgb(theme::TEXT)).child("R"))
            .child("M")
            .child("E")
            .child("H")
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("changed-files")
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .flex_1();
        for (ix, file) in self.files.iter().enumerate() {
            let selected = self.selected == Some(ix);
            list = list.child(
                div()
                    .id(("file", ix))
                    .px_3()
                    .py(px(2.))
                    .when(selected, |d| d.bg(rgb(theme::SELECTION)))
                    .hover(|s| s.bg(rgb(theme::HOVER)))
                    .cursor_pointer()
                    .child(file.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select(ix);
                        cx.notify();
                    })),
            );
        }
        if self.files.is_empty() {
            list = list.child(
                div().px_3().text_color(rgb(theme::TEXT_MUTED)).child(
                    self.repo_error
                        .clone()
                        .unwrap_or_else(|| "No changes vs HEAD".into()),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .w(px(280.))
            .h_full()
            .bg(rgb(theme::SIDEBAR))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("CHANGES"),
            )
            .child(list)
    }

    fn render_diff(&self) -> impl IntoElement {
        let mut body = div()
            .id("diff")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .font_family(theme::MONO_FONT)
            .text_sm();
        if self.diff.is_empty() {
            body = body.child(
                div()
                    .p_4()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Select a changed file to review its diff."),
            );
        }
        for line in &self.diff {
            let (bg, gutter, text): (Option<u32>, String, String) = match line {
                DiffLine::Header(h) => (Some(theme::DIFF_HEADER), String::new(), h.clone()),
                DiffLine::Context { new, text, .. } => {
                    (None, format!("{:>5}  ", new + 1), format!("  {text}"))
                }
                DiffLine::Removed { old, text } => (
                    Some(theme::DIFF_REMOVED),
                    format!("{:>5}  ", old + 1),
                    format!("- {text}"),
                ),
                DiffLine::Added { new, text } => (
                    Some(theme::DIFF_ADDED),
                    format!("{:>5}  ", new + 1),
                    format!("+ {text}"),
                ),
            };
            body = body.child(
                div()
                    .flex()
                    .px_2()
                    .when_some(bg, |d, c| d.bg(rgb(c)))
                    .child(div().text_color(rgb(theme::TEXT_MUTED)).child(gutter))
                    .child(div().whitespace_nowrap().child(text)),
            );
        }
        let title = self
            .selected
            .and_then(|i| self.files.get(i))
            .cloned()
            .unwrap_or_else(|| "Review".into());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(rgb(theme::EDITOR))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .bg(rgb(theme::TAB_ACTIVE))
                    .border_b_1()
                    .border_color(rgb(theme::BORDER))
                    .child(title),
            )
            .child(body)
    }

    fn render_terminal(&self) -> impl IntoElement {
        let lines: Vec<String> = match &self.terminal {
            Some(t) => t.screen_text(),
            None => vec![self.terminal_error.clone().unwrap_or_default()],
        };
        div()
            .flex()
            .flex_col()
            .h(px(260.))
            .bg(rgb(theme::PANEL))
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("TERMINAL  (read-only in Phase 0; input is the next roadmap item)"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px_3()
                    .font_family(theme::MONO_FONT)
                    .text_sm()
                    .children(
                        lines
                            .into_iter()
                            .map(|l| div().whitespace_nowrap().child(l)),
                    ),
            )
    }

    fn render_status_bar(&self) -> impl IntoElement {
        let repo = self
            .repo
            .as_ref()
            .map(|r| r.root().display().to_string())
            .unwrap_or_else(|| "no repo".into());
        div()
            .flex()
            .justify_between()
            .px_3()
            .h(px(22.))
            .items_center()
            .text_xs()
            .bg(rgb(theme::STATUS_BAR))
            .text_color(rgb(0xffffff))
            .child(format!("{}  |  {}", self.branch, repo))
            .child(format!("{} changed files  |  F5 refresh", self.files.len()))
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_refresh))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme::EDITOR))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::UI_FONT)
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_activity_bar())
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(self.render_diff())
                            .child(self.render_terminal()),
                    ),
            )
            .child(self.render_status_bar())
    }
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new("f5", Refresh, None),
                KeyBinding::new("ctrl-q", Quit, None),
            ]);
            cx.on_action(|_: &Quit, cx| cx.quit());

            let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("STORE Code".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let view = cx.new(|cx| Workspace::new(path, cx));
                    let focus = view.read(cx).focus.clone();
                    window.focus(&focus, cx);
                    view
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
