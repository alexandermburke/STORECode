//! STORE Code. Open one or more local reviews with optional --base <revision>.
mod anchor;
mod chrome;
mod compare;
mod controls;
mod dock;
mod editor;
mod feedback;
mod folders;
mod icons;
mod input_images;
mod lotus;
#[cfg(target_os = "macos")]
mod macos;
mod measure;
mod motion;
mod navigation;
#[cfg(any(windows, target_os = "macos"))]
mod phone;
mod pictures;
mod project;
mod reader;
mod review_notes;
mod settings;
mod sketch;
mod splash;
mod syntax;
mod terminal_panel;
mod theme;
mod usage_bar;
mod view;

use gpui_kit::*;
use project::Project;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

actions!(
    store_code,
    [
        Quit,
        AddProject,
        ToggleTerminal,
        NewShell,
        ToggleSidebar,
        NextChange,
        PreviousChange,
        TerminalTab,
        TerminalBackTab,
        SaveFile
    ]
);

use std::collections::BTreeMap;
use store_code_git::session::{project_key, Session, Settings};

/// Pause between background checks while something is going on.
const BUSY: Duration = Duration::from_millis(90);
/// Pause between background checks while nothing is.
const QUIET: Duration = Duration::from_millis(250);
/// Wait before another scan after a failure or without a file watcher.
const RETRY: Duration = Duration::from_millis(1350);
/// Full check for changes the file watcher could have missed.
const RECONCILE: Duration = Duration::from_secs(120);
/// Check again on returning to the window after this long.
const RETURN: Duration = Duration::from_secs(20);

/// Terminals, scans and the moving backdrop need quick checks. A quiet review
/// does not.
fn pace(busy: bool) -> Duration {
    if busy {
        BUSY
    } else {
        QUIET
    }
}

/// Whether a project needs another scan without hearing from its watcher.
fn scan_due(since: Duration, failing: bool) -> bool {
    since >= if failing { RETRY } else { RECONCILE }
}

struct Workspace {
    #[cfg(any(windows, target_os = "macos"))]
    phone: Option<phone::Host>,
    /// Decoded images on screen, freed once they leave it.
    pictures: Vec<std::sync::Arc<Image>>,
    probe: Option<measure::Probe>,
    measuring: bool,
    projects: Vec<Project>,
    active: usize,
    revision: String,
    folder_error: Option<String>,
    sidebar: bool,
    /// User-dragged sidebar width. `None` follows the window size.
    side_width: Option<f32>,
    dock_height: f32,
    drag: Option<view::Drag>,
    focus: FocusHandle,
    /// The opening splash is still on screen.
    intro: bool,
    /// Project whose running sessions the next remove click will end.
    removing: Option<usize>,
    /// Project waiting for a second click to mark every file reviewed.
    marking_all: Option<usize>,
    settings: Settings,
    settings_open: bool,
    context_slider: Entity<component::slider::SliderState>,
    lotus_tick: usize,
    stage: sketch::Stage,
    window_active: bool,
    usage: usage_bar::Usage,
    /// Last time a paired iPhone asked for updates.
    phone_seen: Option<std::time::Instant>,
    /// Open folders by project, including projects that are not open now.
    folders: BTreeMap<String, Vec<String>>,
}

impl Workspace {
    fn new(
        paths: Vec<PathBuf>,
        active: usize,
        revision: String,
        last: Session,
        cx: &mut Context<Self>,
    ) -> Self {
        let active = active.min(paths.len().saturating_sub(1));
        let context = last.settings.context;
        let context_slider = Self::context_slider(context, cx);
        let mut workspace = Self {
            #[cfg(any(windows, target_os = "macos"))]
            phone: None,
            probe: None,
            measuring: false,
            projects: paths
                .into_iter()
                .map(|path| Project {
                    context,
                    ..Project::new(path)
                })
                .collect(),
            active,
            revision,
            folder_error: None,
            sidebar: true,
            side_width: None,
            dock_height: view::DOCK_DEFAULT,
            drag: None,
            focus: cx.focus_handle(),
            intro: true,
            removing: None,
            marking_all: None,
            settings: last.settings,
            settings_open: false,
            context_slider,
            pictures: Vec::new(),
            lotus_tick: 0,
            stage: Default::default(),
            window_active: true,
            usage: Default::default(),
            phone_seen: None,
            folders: last.folders,
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(motion::INTRO + Duration::from_millis(60))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.intro = false;
                cx.notify();
            });
        })
        .detach();
        usage_bar::follow(cx);
        for index in 0..workspace.projects.len() {
            workspace.refresh(index, cx);
        }
        // Finish outstanding saves on a worker within GPUI's shutdown grace period.
        cx.on_app_quit(|this, cx| {
            let reviews: Vec<_> = this
                .projects
                .iter()
                .filter(|p| !p.closed && p.changes.review_generation() > 0)
                .map(|p| p.changes.clone())
                .collect();
            let session = this.session();
            cx.background_spawn(async move {
                write_session(&session);
                for changes in reviews {
                    if let Err(error) = changes.save_review() {
                        eprintln!("Could not save review marks: {error:#}");
                    }
                }
            })
        })
        .detach();
        // Coalesce bursts, but never wait for a continuously writing agent to stop.
        cx.spawn(async move |this, cx| {
            let mut pause = BUSY;
            loop {
                cx.background_executor().timer(pause).await;
                let next = this.update(cx, |this, cx| {
                    // Draw the lotus only while someone can see it move.
                    if this.window_active
                        && this.settings.lotus
                        && this.current().dock.orchestrate
                        && !cx.reduce_motion()
                    {
                        this.lotus_tick = this.lotus_tick.wrapping_add(1);
                        let shots = this.shots();
                        this.stage.advance(&shots);
                        cx.notify();
                    }
                    for index in 0..this.projects.len() {
                        if this.projects[index].closed {
                            continue;
                        }
                        if this.projects[index].dock.update(cx) {
                            cx.notify();
                        }
                        this.color_code(index, cx);
                        this.relate(index, cx);
                        let p = &this.projects[index];
                        let failing = p.watch.is_none() || p.error.is_some();
                        let due = scan_due(p.scanned.elapsed(), failing);
                        if !p.scanning && (p.pending.swap(false, Ordering::AcqRel) || due) {
                            this.refresh(index, cx);
                        }
                    }
                    pace(this.busy(cx))
                });
                match next {
                    Ok(next) => pause = next,
                    Err(_) => break,
                }
            }
        })
        .detach();
        workspace
    }

    /// The backdrop is moving or an open project has work going on.
    fn busy(&self, cx: &App) -> bool {
        let moving = self.window_active
            && self.settings.lotus
            && self.current().dock.orchestrate
            && !cx.reduce_motion();
        moving
            || self.projects.iter().any(|p| {
                !p.closed && (p.scanning || p.coloring || p.relating || p.dock.has_sessions())
            })
    }

    /// Open projects in sidebar order and the position of the one in view.
    fn session(&self) -> Session {
        let open: Vec<_> = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.closed)
            .collect();
        let mut folders = self.folders.clone();
        // A project that never loaded keeps the folders saved for it.
        for (_, p) in open.iter().filter(|(_, p)| p.restored) {
            let mut opened: Vec<_> = p.opened.iter().cloned().collect();
            opened.sort_unstable();
            folders.insert(project_key(&p.path), opened);
        }
        Session {
            folders,
            settings: self.settings.clone(),
            active: open
                .iter()
                .position(|(i, _)| *i == self.active)
                .unwrap_or(0),
            projects: open.into_iter().map(|(_, p)| p.path.clone()).collect(),
        }
    }

    /// Remember the open projects for the next launch. Runs off the UI thread.
    fn save_session(&mut self, cx: &mut Context<Self>) {
        let session = self.session();
        self.folders = session.folders.clone();
        cx.background_spawn(async move { write_session(&session) })
            .detach();
    }

    /// Parse visible files on a worker, one batch per project at a time.
    fn color_code(&mut self, index: usize, cx: &mut Context<Self>) {
        let project = &mut self.projects[index];
        if project.coloring || project.uncolored.borrow().is_empty() {
            return;
        }
        project.coloring = true;
        let paths = std::mem::take(&mut *project.uncolored.borrow_mut());
        let changes = project.changes.clone();
        let since = project.since;
        let version = (project.mark_generation, since);
        let theme = component::Theme::global(cx).highlight_theme.clone();
        let job = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|path| {
                    let color = |text: Option<&str>| {
                        text.map(|text| syntax::highlight(&path, text, &theme))
                            .unwrap_or_default()
                    };
                    let file = changes.files().iter().find(|f| f.path == path);
                    let colors = syntax::FileSyntax {
                        version,
                        before: color(changes.before(&path, since)),
                        after: color(file.and_then(|f| f.after.as_deref())),
                    };
                    (path, colors)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let files = job.await;
            let _ = this.update(cx, |this, cx| {
                let project = &mut this.projects[index];
                project.coloring = false;
                project.syntax.extend(files);
                if project.syntax.len() > syntax::CACHED_FILES {
                    project.syntax.retain(|_, file| file.version == version);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Look up files connected to the step on screen, one lookup at a time.
    fn relate(&mut self, index: usize, cx: &mut Context<Self>) {
        use store_code_git::{related, Repo};
        let project = &mut self.projects[index];
        let Some(key) = project.step_key().filter(|_| index == self.active) else {
            return;
        };
        if project.relating || project.related.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        project.relating = true;
        let changes = project.changes.clone();
        let job = cx.background_spawn(async move {
            let (_, since, path, block) = &key;
            let find = || {
                let diff = changes.diff(path, *since);
                let step = diff.blocks.get(*block)?;
                let file = changes.files().iter().find(|f| f.path == *path)?;
                let before = changes.before(path, *since);
                let touched = related::touched(&diff.lines, step, before, file.after.as_deref());
                let repo = Repo::discover(&changes.root).ok()?;
                related::related(&repo, path, &touched, |p| changes.has_change(p)).ok()
            };
            let files = find().unwrap_or_default();
            (key, files)
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            let _ = this.update(cx, |this, cx| {
                let project = &mut this.projects[index];
                project.relating = false;
                project.related = Some(found);
                cx.notify();
            });
        })
        .detach();
    }

    fn current(&self) -> &Project {
        &self.projects[self.active]
    }

    fn refresh(&mut self, index: usize, cx: &mut Context<Self>) {
        let project = &mut self.projects[index];
        project.scanning = true;
        project.scanned = std::time::Instant::now();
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
            let result = changes.refresh_persistent(&path, &revision, "local");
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
                            if !project.restored {
                                project.restored = true;
                                let key = project_key(&project.path);
                                if let Some(opened) = this.folders.get(&key) {
                                    project.opened.extend(opened.iter().cloned());
                                    project.rebuild_tree();
                                }
                            }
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

    fn save_marks(&self, index: usize, cx: &mut Context<Self>) {
        let changes = self.projects[index].changes.clone();
        let generation = changes.review_generation();
        let job = cx.background_spawn(async move { changes.save_review() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let project = &mut this.projects[index];
                if project.changes.review_generation() == generation {
                    project.save_error = result
                        .err()
                        .map(|e| format!("Review marks not saved. {e:#}"));
                    cx.notify();
                }
            });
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
    Ok((paths, base))
}

fn write_session(session: &Session) {
    let result = store_code_git::session::default_path()
        .and_then(|path| store_code_git::session::save(&path, session));
    if let Err(error) = result {
        eprintln!("Could not save open projects: {error:#}");
    }
}

/// Projects named on the command line win. Otherwise reopen the last session,
/// then fall back to the current folder.
fn startup_projects(paths: Vec<PathBuf>) -> anyhow::Result<(Vec<PathBuf>, usize, Session)> {
    let last = store_code_git::session::default_path()
        .and_then(|path| store_code_git::session::load(&path))
        .unwrap_or_else(|error| {
            eprintln!("Could not restore open projects: {error:#}");
            None
        })
        .unwrap_or_default()
        .existing();
    if !paths.is_empty() {
        return Ok((paths, 0, last));
    }
    if last.projects.is_empty() {
        let cwd = std::env::current_dir()?;
        // Finder starts bundles at /. Ask for projects before creating a
        // workspace so the filesystem root never becomes a saved project.
        #[cfg(target_os = "macos")]
        if cwd == std::path::Path::new("/") {
            return Ok((Vec::new(), 0, last));
        }
        return Ok((vec![cwd], 0, last));
    }
    Ok((last.projects.clone(), last.active, last))
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let has_subcommand = args.len() > 1;
    match args.peek().map(String::as_str) {
        Some("agent") if has_subcommand => {
            args.next();
            if args.peek().is_some_and(|s| s == "mcp") {
                return store_code_agents::mcp::run();
            }
            if args.peek().is_some_and(|s| s == "status-claude") {
                use std::io::Read;
                let mut status = Vec::new();
                std::io::stdin()
                    .take(store_code_agents::usage::LIMIT + 1)
                    .read_to_end(&mut status)?;
                println!(
                    "{}",
                    store_code_agents::usage::claude_status(status.as_slice())?
                );
                // Only tabs the app started. The status line works without it.
                if std::env::var_os("STORE_CODE_AGENT_ID").is_some() {
                    let _ = usage_bar::claude_path().and_then(|path| {
                        use store_code_agents::limits;
                        limits::record_claude(&status, &path, limits::now())
                    });
                }
                return Ok(());
            }
            return store_code_agents::agent_cli::run(args);
        }
        Some("review") if has_subcommand => {
            args.next();
            return store_code_git::evidence::run(args);
        }
        _ => {}
    }
    let probe = if args.peek().is_some_and(|s| s == "--bench-ui") {
        args.next();
        Some(measure::Probe::new())
    } else {
        None
    };
    let (paths, revision) = options(args)?;
    let (paths, active, last) = startup_projects(paths)?;
    #[cfg(windows)]
    chrome::drop_own_console();
    let launch = move |paths: Vec<PathBuf>, cx: &mut App| {
        gpui_kit::init(cx);
        component::Theme::change(component::ThemeMode::Dark, None, cx);
        // The code editor sits on the same surface as the diffs.
        component::Theme::update(cx, |kit| {
            let mut code = (*kit.highlight_theme).clone();
            code.style.editor_background = Some(rgb(theme::EDITOR).into());
            code.style.editor_gutter_background = Some(rgb(theme::EDITOR).into());
            code.style.editor_active_line = Some(rgb(theme::SURFACE).into());
            kit.highlight_theme = std::sync::Arc::new(code);
        });
        cx.bind_keys([
            KeyBinding::new("f7", NextChange, Some("!Terminal")),
            KeyBinding::new("shift-f7", PreviousChange, Some("!Terminal")),
            KeyBinding::new("ctrl-`", ToggleTerminal, None),
            KeyBinding::new("ctrl-shift-`", NewShell, None),
            // The UI kit binds Tab to focus traversal at the root. In a
            // terminal, Tab and Shift+Tab belong to the program.
            KeyBinding::new("tab", TerminalTab, Some("Terminal")),
            KeyBinding::new("shift-tab", TerminalBackTab, Some("Terminal")),
        ]);

        #[cfg(target_os = "macos")]
        macos::init(cx);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([
            KeyBinding::new("ctrl-o", AddProject, Some("!Terminal")),
            KeyBinding::new("ctrl-j", ToggleTerminal, None),
            KeyBinding::new("ctrl-b", ToggleSidebar, Some("!Terminal")),
            KeyBinding::new("ctrl-s", SaveFile, Some("!Terminal")),
            KeyBinding::new("ctrl-q", Quit, Some("!Terminal")),
        ]);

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
                chrome::match_title_bar(window);
                let view = cx.new(|cx| {
                    let mut ws = Workspace::new(paths, active, revision, last, cx);
                    ws.probe = probe;
                    cx.observe_window_activation(window, |this: &mut Workspace, window, _| {
                        this.window_active = window.is_window_active();
                        if this.window_active {
                            // Catch anything the file watcher missed while away.
                            for p in &this.projects {
                                if p.scanned.elapsed() >= RETURN {
                                    p.pending.store(true, Ordering::Release);
                                }
                            }
                        }
                    })
                    .detach();
                    ws
                });
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
                let workspace = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.confirm_quit(window, cx))
                        .unwrap_or(true)
                });
                let workspace = view.downgrade();
                let handle = window.window_handle();
                cx.on_action(move |_: &Quit, cx| {
                    let workspace = workspace.clone();
                    // Wait for the window to finish dispatching the key.
                    cx.defer(move |cx| {
                        let quit = handle.update(cx, |_, window, cx| {
                            workspace
                                .update(cx, |this, cx| this.confirm_quit(window, cx))
                                .unwrap_or(true)
                        });
                        if quit.unwrap_or(true) {
                            cx.quit();
                        }
                    });
                });
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    };
    gpui_kit::application()
        .with_assets(icons::AppAssets)
        .run(move |cx| {
            #[cfg(target_os = "macos")]
            if paths.is_empty() {
                macos::choose_projects(cx, launch);
                return;
            }
            launch(paths, cx);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{options, pace, scan_due, PathBuf, BUSY, QUIET, RECONCILE, RETRY};

    #[test]
    fn a_quiet_review_checks_less_often_and_failures_retry_sooner() {
        assert_eq!(pace(true), BUSY);
        assert_eq!(pace(false), QUIET);
        assert!(BUSY < QUIET);
        assert!(!scan_due(RETRY, false));
        assert!(scan_due(RETRY, true));
        assert!(!scan_due(RETRY / 2, true));
        assert!(scan_due(RECONCILE, false));
    }

    #[test]
    fn open_multiple_projects_against_a_revision() {
        let (paths, base) =
            options(["--base", "HEAD~1", "one", "two"].map(str::to_string)).unwrap();
        assert_eq!(paths, vec![PathBuf::from("one"), PathBuf::from("two")]);
        assert_eq!(base, "HEAD~1");
        assert!(options(["--base".into()]).is_err());
        assert_eq!(options([]).unwrap(), (Vec::new(), "HEAD".into()));
    }
}
