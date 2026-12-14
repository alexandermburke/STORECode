//! STORE Code. Open one or more local reviews with optional --base <revision>.
mod anchor;
mod compare;
mod folders;
mod navigation;
mod project;
mod theme;
mod view;

use gpui_kit::*;
use project::Project;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;
use store_code_terminal::{GridSize, SpawnOptions, TerminalSession};

actions!(
    store_code,
    [
        Quit,
        AddProject,
        ToggleTerminal,
        ToggleSidebar,
        NextChange,
        PreviousChange
    ]
);

struct Workspace {
    projects: Vec<Project>,
    active: usize,
    revision: String,
    folder_error: Option<String>,
    sidebar: bool,
    focus: FocusHandle,
}

impl Workspace {
    fn new(paths: Vec<PathBuf>, revision: String, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            projects: paths.into_iter().map(Project::new).collect(),
            active: 0,
            revision,
            folder_error: None,
            sidebar: true,
            focus: cx.focus_handle(),
        };
        for index in 0..workspace.projects.len() {
            workspace.refresh(index, cx);
        }
        // Coalesce bursts, but never wait for a continuously writing agent to stop.
        cx.spawn(async move |this, cx| {
            let mut tick = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(90))
                    .await;
                tick = (tick + 1) % 240;
                if this
                    .update(cx, |this, cx| {
                        for index in 0..this.projects.len() {
                            let p = &this.projects[index];
                            let retry = (p.watch.is_none() || p.error.is_some()) && tick % 15 == 0;
                            if !p.scanning
                                && (p.pending.swap(false, Ordering::AcqRel) || retry || tick == 0)
                            {
                                this.refresh(index, cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        workspace
    }

    fn current(&self) -> &Project {
        &self.projects[self.active]
    }

    fn refresh(&mut self, index: usize, cx: &mut Context<Self>) {
        let project = &mut self.projects[index];
        project.scanning = true;
        let generation = project.mark_generation;
        let mut changes = project.changes.clone();
        let watch = project.watch.is_none().then(|| project.pending.clone());
        let path = project.path.clone();
        let revision = project
            .revision
            .clone()
            .unwrap_or_else(|| self.revision.clone());
        let job = cx.background_spawn(async move {
            let watcher =
                watch.and_then(|flag| store_code_git::watch::ReviewWatch::start(&path, flag).ok());
            let result = changes.refresh(&path, &revision);
            (watcher, changes, result)
        });
        cx.spawn(async move |this, cx| {
            let (watcher, changes, result) = job.await;
            let _ = this.update(cx, |this, cx| {
                let project = &mut this.projects[index];
                project.scanning = false;
                let watch_started = watcher.is_some();
                if watch_started {
                    project.watch = watcher;
                }
                if project.mark_generation != generation {
                    // A human reviewed the displayed version during this scan.
                    project.pending.store(true, Ordering::Release);
                    return;
                }
                match result {
                    Ok(changed) => {
                        let recovered = project.error.take().is_some();
                        if changed {
                            project.publish(changes);
                        } else if !recovered && !watch_started {
                            return;
                        }
                    }
                    Err(e) => project.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_terminal(&mut self, _: &ToggleTerminal, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let project = &mut self.projects[index];
        project.terminal_open = !project.terminal_open;
        cx.notify();
        if !project.terminal_open || project.terminal.is_some() || project.starting {
            return;
        }
        project.starting = true;
        project.terminal_error = None;
        let path = project.path.clone();
        let flag = project.dirty.clone();
        let job = cx.background_spawn(async move {
            TerminalSession::spawn(
                SpawnOptions {
                    command: Vec::new(),
                    cwd: &path,
                    size: GridSize {
                        cols: 120,
                        rows: 10,
                    },
                },
                move |_| flag.store(true, Ordering::Release),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let running = result.is_ok();
            if this
                .update(cx, |this, cx| {
                    let project = &mut this.projects[index];
                    project.starting = false;
                    match result {
                        Ok(session) => project.terminal = Some(session),
                        Err(error) => project.terminal_error = Some(format!("{error:#}")),
                    }
                    cx.notify();
                })
                .is_err()
                || !running
            {
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if this.active != index {
                            return;
                        }
                        let project = &mut this.projects[index];
                        if project.terminal_open && project.dirty.swap(false, Ordering::AcqRel) {
                            if let Some(lines) = project
                                .terminal
                                .as_ref()
                                .and_then(TerminalSession::try_screen_text)
                            {
                                project.screen = lines;
                                cx.notify();
                            } else {
                                project.dirty.store(true, Ordering::Release);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        cx.notify();
    }

    fn navigate(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let p = &mut self.projects[self.active];
        if p.loading() {
            return;
        }
        if p.focused {
            p.step_next(backwards);
            cx.notify();
            return;
        }
        let current = p.hunk.unwrap_or_else(|| {
            let offset = p.scroll.0.borrow().base_handle.offset();
            (-offset.y / px(theme::ROW_HEIGHT)) as usize
        });
        if let Some(row) = navigation::next_header(&p.layout.headers, current, backwards) {
            p.source = None;
            p.hunk = Some(row);
            p.selected = Some(p.layout.locate(row).0.path.clone());
            if let Some(i) = p.file_index() {
                p.file_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            }
            p.scroll
                .scroll_to_item_strict(row.saturating_sub(1), ScrollStrategy::Top);
            cx.notify();
        }
    }
}

fn options(args: impl IntoIterator<Item = String>) -> anyhow::Result<(Vec<PathBuf>, String)> {
    let mut input = args.into_iter();
    let mut paths = Vec::new();
    let mut base = "HEAD".to_string();
    while let Some(arg) = input.next() {
        match arg.as_str() {
            "--base" => {
                base = input
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("Expected a revision after --base"))?
            }
            "--" => {
                paths.extend(input.map(PathBuf::from));
                break;
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.is_empty() {
        paths.push(std::env::current_dir()?);
    }
    Ok((paths, base))
}

fn main() -> anyhow::Result<()> {
    let (paths, revision) = options(std::env::args().skip(1))?;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-o", AddProject, None),
                KeyBinding::new("f7", NextChange, None),
                KeyBinding::new("shift-f7", PreviousChange, None),
                KeyBinding::new("ctrl-j", ToggleTerminal, None),
                KeyBinding::new("ctrl-b", ToggleSidebar, None),
                KeyBinding::new("ctrl-q", Quit, None),
            ]);
            cx.on_action(|_: &Quit, cx| cx.quit());

            let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Maximized(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("STORE Code".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let view = cx.new(|cx| Workspace::new(paths, revision, cx));
                    let focus = view.read(cx).focus.clone();
                    window.focus(&focus, cx);
                    view
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{options, PathBuf};

    #[test]
    fn open_multiple_projects_against_a_revision() {
        let (paths, base) =
            options(["--base", "HEAD~1", "one", "two"].map(str::to_string)).unwrap();
        assert_eq!(paths, vec![PathBuf::from("one"), PathBuf::from("two")]);
        assert_eq!(base, "HEAD~1");
        assert!(options(["--base".into()]).is_err());
        assert_eq!(options([]).unwrap().1, "HEAD");
    }
}
