//! Open local reviews with an optional `--base <revision>`.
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
mod link_text;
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
        NewProject,
        AddProject,
        ToggleTerminal,
        NewShell,
        ToggleSidebar,
        NextChange,
        PreviousChange,
        TerminalTab,
        TerminalBackTab,
        SaveFile,
        MarkReviewed,
        ToggleFocusMode,
        CloseSource,
        FocusMessage,
        ActivateProject1,
        ActivateProject2,
        ActivateProject3,
        ActivateProject4,
        ActivateProject5,
        ActivateProject6,
        ActivateProject7,
        ActivateProject8,
        ActivateProject9
    ]
);

use std::collections::BTreeMap;
use store_code_git::session::{project_key, Layout, Session, Settings};

/// Poll interval during activity.
const BUSY: Duration = Duration::from_millis(90);
/// Idle interval.
const QUIET: Duration = Duration::from_millis(250);
/// Retry delay after a failed scan or missing watcher.
const RETRY: Duration = Duration::from_millis(1350);
/// Full scan for missed changes.
const RECONCILE: Duration = Duration::from_secs(120);
/// Rescan after this long away.
const RETURN: Duration = Duration::from_secs(20);

/// Poll faster during terminal activity, scans and animation.
fn pace(busy: bool) -> Duration {
    if busy {
        BUSY
    } else {
        QUIET
    }
}

/// Rescan even if the watcher stays quiet.
fn scan_due(since: Duration, failing: bool) -> bool {
    since >= if failing { RETRY } else { RECONCILE }
}

struct Workspace {
    #[cfg(any(windows, target_os = "macos"))]
    phone: Option<phone::Host>,
    /// Keep decoded images only while visible.
    pictures: Vec<std::sync::Arc<Image>>,
    probe: Option<measure::Probe>,
    measuring: bool,
    projects: Vec<Project>,
    active: usize,
    revision: String,
    folder_error: Option<String>,
    new_project_name: Option<Entity<component::input::InputState>>,
    opening_project: bool,
    sidebar: bool,
    /// Custom sidebar width. `None` follows the window.
    side_width: Option<f32>,
    dock_height: f32,
    drag: Option<view::Drag>,
    focus: FocusHandle,
    /// Splash still visible.
    intro: bool,
    /// Project to close on the next remove click.
    removing: Option<usize>,
    /// Project awaiting confirmation to mark all files reviewed.
    marking_all: Option<usize>,
    models: store_code_agents::models::Catalog,
    settings: Settings,
    settings_open: bool,
    topics_open: bool,
    /// Popover closed by the current press outside it, so its own button doesn't reopen it.
    popover_dismissed: Option<settings::Popover>,
    context_slider: Entity<component::slider::SliderState>,
    lotus_tick: usize,
    stage: sketch::Stage,
    window_active: bool,
    usage: usage_bar::Usage,
    /// Last iPhone poll.
    phone_seen: Option<std::time::Instant>,
    /// Remember expanded folders even in closed projects.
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
        let layout = last.layout.clone();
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
                    focus_topics: last.settings.focus_topics.clone(),
                    by_priority: layout.by_priority,
                    since: layout.since,
                    focused: layout.focused,
                    ..Project::new(path)
                })
                .collect(),
            active,
            revision,
            folder_error: None,
            new_project_name: None,
            opening_project: false,
            sidebar: layout.sidebar,
            side_width: layout.side_width.map(|w| w as f32),
            dock_height: layout
                .dock_height
                .map_or(view::DOCK_DEFAULT, |h| view::restored_dock(h as f32)),
            drag: None,
            focus: cx.focus_handle(),
            intro: true,
            removing: None,
            marking_all: None,
            models: Default::default(),
            settings: last.settings,
            settings_open: false,
            topics_open: false,
            popover_dismissed: None,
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
        // Finish pending saves off the UI thread before GPUI shuts down.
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
        // Batch writes without waiting for the agent to stop.
        cx.spawn(async move |this, cx| {
            let mut pause = BUSY;
            loop {
                cx.background_executor().timer(pause).await;
                let next = this.update(cx, |this, cx| {
                    // Animate only while visible.
                    if this.animate_lotus(cx) {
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

    fn animate_lotus(&self, cx: &App) -> bool {
        self.window_active
            && self.settings.lotus
            && self.current().dock.showing_overview()
            && !cx.reduce_motion()
    }

    /// Check for animation or active projects.
    fn busy(&self, cx: &App) -> bool {
        self.animate_lotus(cx)
            || self.projects.iter().any(|p| {
                !p.closed && (p.scanning || p.coloring || p.relating || p.dock.has_sessions())
            })
    }

    /// Sidebar order and selected project index.
    fn session(&self) -> Session {
        let open: Vec<_> = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.closed)
            .collect();
        let mut folders = self.folders.clone();
        // Keep saved folders if the project didn't load.
        for (_, p) in open.iter().filter(|(_, p)| p.restored) {
            let mut opened: Vec<_> = p.opened.iter().cloned().collect();
            opened.sort_unstable();
            folders.insert(project_key(&p.path), opened);
        }
        Session {
            folders,
            settings: self.settings.clone(),
            layout: self.layout(),
            active: open
                .iter()
                .position(|(i, _)| *i == self.active)
                .unwrap_or(0),
            projects: open.into_iter().map(|(_, p)| p.path.clone()).collect(),
        }
    }

    /// View choices from the active project and the window layout.
    fn layout(&self) -> Layout {
        let p = self.current();
        Layout {
            by_priority: p.by_priority,
            since: p.since,
            focused: p.focused,
            sidebar: self.sidebar,
            side_width: self.side_width.map(|w| w.round() as u32),
            dock_height: Some(self.dock_height.round() as u32),
        }
    }

    /// Save open projects in the background for next time.
    fn save_session(&mut self, cx: &mut Context<Self>) {
        let session = self.session();
        self.folders = session.folders.clone();
        cx.background_spawn(async move { write_session(&session) })
            .detach();
    }

    /// Parse visible files in the background, one batch per project.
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

    /// Run one related file lookup at a time.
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
                    // The reviewer marked this version during the scan.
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
        self.save_session(cx);
        cx.notify();
    }

    /// Switch to the project at this sidebar position.
    fn activate_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.projects.get(index).is_none_or(|p| p.closed) {
            return;
        }
        self.active = index;
        self.removing = None;
        self.marking_all = None;
        window.focus(&self.focus, cx);
        self.current().dock.focus(window, cx);
        self.save_session(cx);
        cx.notify();
    }

    /// Ctrl+1 to Ctrl+9 count open projects in sidebar order.
    fn activate_nth(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, _)) = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.closed)
            .nth(n)
        {
            self.activate_project(index, window, cx);
        }
    }

    /// Mark the selected file reviewed and move on, like the Mark file reviewed button.
    fn mark_reviewed(&mut self, _: &MarkReviewed, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let p = &mut self.projects[index];
        if p.dock.orchestrate || p.loading() {
            return;
        }
        if p.mark_selected() {
            self.marking_all = None;
            self.save_marks(index, cx);
            cx.notify();
        }
    }

    /// Switch between Focus and Continuous.
    fn toggle_focus_mode(&mut self, _: &ToggleFocusMode, _: &mut Window, cx: &mut Context<Self>) {
        let focused = !self.current().focused || self.current().source.is_some();
        self.set_focused(focused, cx);
    }

    /// Show Focus or Continuous and leave Orchestrate and file previews.
    pub fn set_focused(&mut self, focused: bool, cx: &mut Context<Self>) {
        let p = &mut self.projects[self.active];
        p.dock.orchestrate = false;
        p.source = None;
        let switched = p.focused != focused;
        p.focused = focused;
        if focused && switched {
            p.expanded = false;
            p.keep_focus();
        }
        if let Some(row) = p.hunk {
            p.scroll
                .scroll_to_item_strict(row.saturating_sub(1), ScrollStrategy::Top);
        }
        self.save_session(cx);
        cx.notify();
    }

    /// Leave a file preview and return to the review.
    fn close_source(&mut self, _: &CloseSource, window: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects[self.active];
        if p.source.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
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

/// Prefer CLI paths, then the last session, then the current folder.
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
        // Finder starts at /. Ask for a project first so we don't save the root.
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
                // Only record usage for tabs we launched.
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
        // Match the diff background.
        component::Theme::update(cx, |kit| {
            let mut code = (*kit.highlight_theme).clone();
            code.style.editor_background = Some(rgb(theme::EDITOR).into());
            code.style.editor_gutter_background = Some(rgb(theme::EDITOR).into());
            code.style.editor_active_line = Some(rgb(theme::SURFACE).into());
            kit.highlight_theme = std::sync::Arc::new(code);
            // Menus, dropdowns and kit buttons use the app palette.
            let colors = &mut kit.colors;
            colors.popover = rgb(theme::SURFACE).into();
            colors.popover_foreground = rgb(theme::TEXT).into();
            colors.foreground = rgb(theme::TEXT).into();
            colors.muted_foreground = rgb(theme::TEXT_MUTED).into();
            colors.accent = rgb(theme::SELECTION).into();
            colors.accent_foreground = rgb(theme::TEXT).into();
            colors.border = rgb(theme::BORDER).into();
        });
        cx.bind_keys([
            KeyBinding::new("f7", NextChange, Some("!Terminal")),
            KeyBinding::new("shift-f7", PreviousChange, Some("!Terminal")),
            KeyBinding::new("ctrl-`", ToggleTerminal, None),
            KeyBinding::new("ctrl-shift-`", NewShell, None),
            // Pass Tab and Shift+Tab to the terminal before GPUI moves focus.
            KeyBinding::new("tab", TerminalTab, Some("Terminal")),
            KeyBinding::new("shift-tab", TerminalBackTab, Some("Terminal")),
            // Start typing in the open message box, like a chat app.
            KeyBinding::new("/", FocusMessage, Some("!Terminal && !Input")),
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
            KeyBinding::new("ctrl-enter", MarkReviewed, Some("!Terminal && !Input")),
            KeyBinding::new("alt-m", ToggleFocusMode, Some("!Terminal && !Input")),
            KeyBinding::new("alt-left", CloseSource, Some("!Terminal && !Input")),
            KeyBinding::new("ctrl-1", ActivateProject1, Some("!Terminal")),
            KeyBinding::new("ctrl-2", ActivateProject2, Some("!Terminal")),
            KeyBinding::new("ctrl-3", ActivateProject3, Some("!Terminal")),
            KeyBinding::new("ctrl-4", ActivateProject4, Some("!Terminal")),
            KeyBinding::new("ctrl-5", ActivateProject5, Some("!Terminal")),
            KeyBinding::new("ctrl-6", ActivateProject6, Some("!Terminal")),
            KeyBinding::new("ctrl-7", ActivateProject7, Some("!Terminal")),
            KeyBinding::new("ctrl-8", ActivateProject8, Some("!Terminal")),
            KeyBinding::new("ctrl-9", ActivateProject9, Some("!Terminal")),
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
                            // Pick up missed changes on return.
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
                    // Let the window finish handling the key first.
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
