//! Pick folders and preview files. Keep disk reads off the UI thread.
use super::*;
use crate::project::SourcePreview;
use gpui_kit::component::input::InputState;
use std::path::Path;
use store_code_git::Repo;

fn same_checkout(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.to_string_lossy()
                .replace('/', "\\")
                .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\")))
}

impl Workspace {
    pub fn jump(&mut self, context_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let p = &mut self.projects[index];
        let Some(path) = p.selected.clone() else {
            return;
        };
        let changes = p.changes.clone();
        let since = p.since;
        let block = p.block;
        let version = p.mark_generation;
        let expanded = p.show_full_step();
        let colors = self
            .settings
            .syntax
            .then(|| component::Theme::global(cx).highlight_theme.clone());
        let job = cx.background_spawn(async move {
            let file = changes.files().iter().find(|f| f.path == path)?;
            let diff = changes.diff(&path, since);
            let step = diff.blocks.get(block)?;
            let slice = if expanded {
                &step.rows[..]
            } else {
                &step.rows[step.spotlight.clone()]
            };
            let pair = slice.iter().find(|r| r.before != r.after)?;
            use store_code_git::diff::DiffLine;
            let current = pair.after.and_then(|i| match &diff.lines[step.header + i] {
                DiffLine::Added { new, .. } | DiffLine::Context { new, .. } => {
                    Some(*new as usize + 1)
                }
                _ => None,
            });
            let old = pair
                .before
                .and_then(|i| match &diff.lines[step.header + i] {
                    DiffLine::Removed { old, .. } | DiffLine::Context { old, .. } => {
                        Some(*old as usize + 1)
                    }
                    _ => None,
                });
            let (source, target, label) = if let Some(n) = current {
                (file.after.as_deref()?, n, "Working copy")
            } else {
                (
                    changes.before(&path, since)?,
                    old?,
                    if since
                        && changes.status(&path) == store_code_core::review::ReviewStatus::Changed
                    {
                        "Last reviewed"
                    } else {
                        "Base"
                    },
                )
            };
            if current.is_some() && !context_only {
                return Some((path, None, target));
            }
            let mut spans: Vec<_> = colors
                .map(|theme| crate::syntax::highlight(&path, source, &theme))
                .unwrap_or_default()
                .into_iter()
                .map(|line| line.spans)
                .collect();
            let (start, lines): (usize, Vec<String>) = if context_only {
                let rows = store_code_git::context::context_lines(
                    None,
                    Some(source),
                    None,
                    Some(target),
                    12,
                );
                let start = rows.first()?.new.as_ref()?.0;
                (
                    start,
                    rows.into_iter()
                        .filter_map(|r| r.new.map(|(_, s)| s))
                        .collect(),
                )
            } else {
                (1, source.lines().map(str::to_owned).collect())
            };
            spans.drain(..(start - 1).min(spans.len()));
            Some((path, Some((lines, spans, start, label)), target))
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some((path, preview, target)) = job.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let active = this.active == index;
                let p = &mut this.projects[index];
                if !active
                    || version != p.mark_generation
                    || p.selected.as_ref() != Some(&path)
                    || block != p.block
                {
                    return;
                }
                let Some((lines, spans, start, label)) = preview else {
                    this.show_source(path, Some(target), window, cx);
                    return;
                };
                let scroll = UniformListScrollHandle::new();
                scroll.scroll_to_item_strict(target - start, ScrollStrategy::Center);
                p.source = Some(SourcePreview {
                    label,
                    start,
                    target: Some(target),
                    scroll,
                    path,
                    lines,
                    spans,
                    editing: false,
                    reading: false,
                    pictures: None,
                    message: None,
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn new_project(&mut self, _: &NewProject, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening_project {
            return;
        }
        self.sidebar = true;
        self.folder_error = None;
        let input = self.new_project_name.get_or_insert_with(|| {
            cx.new(|cx| InputState::new(window, cx).placeholder("Project name"))
        });
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn choose_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.new_project_name else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.folder_error = Some("Enter a project name.".into());
            window.focus(&input.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        self.pick_projects(Some(name), window, cx);
    }

    pub fn add_project(&mut self, _: &AddProject, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_projects(None, window, cx);
    }

    fn pick_projects(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening_project {
            return;
        }
        self.opening_project = true;
        self.sidebar = true;
        self.folder_error = None;
        if name.is_none() {
            self.new_project_name = None;
        }
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: name.is_none(),
            prompt: Some(
                if name.is_some() {
                    "Create here"
                } else {
                    "Add project"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let mut errors = Vec::new();
            let folders = match picker.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => Vec::new(),
                _ => {
                    errors.push("Could not open the folder picker.".to_owned());
                    Vec::new()
                }
            };
            let mut paths = Vec::new();
            for folder in folders {
                let path = folder.clone();
                let project = name.clone();
                let result = cx
                    .background_spawn(async move {
                        match project {
                            Some(name) => Repo::create_project(&path, &name).map(Some),
                            None => Repo::project_folder(&path),
                        }
                    })
                    .await;
                let repo = match result {
                    Ok(Some(repo)) => Ok(repo),
                    Ok(None) => {
                        let detail = format!(
                            "{} is empty. STORE Code will set up Git here without making a commit.",
                            folder.display()
                        );
                        if cx
                            .prompt(
                                PromptLevel::Info,
                                "Start a local project?",
                                Some(&detail),
                                &[
                                    PromptButton::cancel("Cancel"),
                                    PromptButton::new("Start project"),
                                ],
                            )
                            .await
                            != Ok(1)
                        {
                            continue;
                        }
                        cx.background_spawn(async move { Repo::init_empty(&folder) })
                            .await
                    }
                    Err(error) => Err(error),
                };
                match repo {
                    Ok(repo) => paths.push(repo.root().to_owned()),
                    Err(error) => errors.push(format!("{error:#}")),
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.opening_project = false;
                this.folder_error = (!errors.is_empty()).then(|| errors.join("\n"));
                if !paths.is_empty() {
                    this.new_project_name = None;
                    this.removing = None;
                    this.marking_all = None;
                    let layout = this.layout();
                    for path in paths {
                        let (index, refresh) =
                            select_project(&mut this.projects, path, this.settings.context);
                        this.active = index;
                        if refresh {
                            let p = &mut this.projects[index];
                            p.focus_topics = this.settings.focus_topics.clone();
                            // Open new projects with the last view choices.
                            if p.mark_generation == 0 {
                                p.by_priority = layout.by_priority;
                                p.since = layout.since;
                                p.focused = layout.focused;
                            }
                            this.refresh(index, cx);
                        }
                    }
                    window.focus(&this.focus, cx);
                    this.current().dock.focus(window, cx);
                    this.save_session(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keep files and saved review marks. Confirm if terminals are running or edits are unsaved.
    pub fn close_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let open = self.projects.iter().filter(|p| !p.closed).count();
        let Some(project) = self.projects.get(index).filter(|p| !p.closed) else {
            return;
        };
        if open <= 1 {
            return;
        }
        let running = project.dock.running();
        if (running > 0 || project.unsaved() > 0) && self.removing != Some(index) {
            self.removing = Some(index);
            cx.notify();
            return;
        }
        self.removing = None;
        if project.changes.review_generation() > 0 {
            self.save_marks(index, cx);
        }
        let p = &mut self.projects[index];
        p.closed = true;
        p.source = None;
        p.buffers.clear();
        p.watch = None;
        // Dropping the dock stops the terminals and relay.
        p.dock = Default::default();
        if self.active == index {
            self.active = next_open(&self.projects, index).unwrap_or(0);
        }
        self.save_session(cx);
        cx.notify();
    }

    /// List Git-ignored entries in the background.
    pub fn load_ignored(&mut self, index: usize, cx: &mut Context<Self>) {
        let root = self.projects[index].path.clone();
        let mut opened: Vec<_> = self.projects[index].opened.iter().cloned().collect();
        // Load parents first so nested folders resolve.
        opened.sort_unstable();
        let job = cx.background_spawn(async move {
            let repo = Repo::discover(root)?;
            let mut entries = repo.ignored_entries()?;
            let mut loaded = std::collections::HashSet::new();
            for folder in opened {
                if entries.contains(&format!("{folder}/")) {
                    if let Ok(children) = repo.list_folder(&folder) {
                        entries.extend(children);
                        loaded.insert(folder);
                    }
                }
            }
            Ok::<_, anyhow::Error>((entries, loaded))
        });
        cx.spawn(async move |this, cx| {
            let Ok((entries, loaded)) = job.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let p = &mut this.projects[index];
                p.ignored = entries;
                p.loaded = loaded;
                p.rebuild_tree();
                cx.notify();
            });
        })
        .detach();
    }

    /// Toggle a folder. Load ignored children on first open.
    pub fn open_folder(
        &mut self,
        index: usize,
        path: String,
        ignored: bool,
        cx: &mut Context<Self>,
    ) {
        let p = &mut self.projects[index];
        p.toggle_folder(&path);
        self.save_session(cx);
        cx.notify();
        let p = &mut self.projects[index];
        if !ignored || p.loaded.contains(&path) {
            return;
        }
        p.loaded.insert(path.clone());
        let root = p.path.clone();
        let folder = path.clone();
        let job = cx.background_spawn(async move { Repo::discover(root)?.list_folder(&folder) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let p = &mut this.projects[index];
                match result {
                    Ok(children) => {
                        p.ignored.extend(children);
                        p.ignored.sort_unstable();
                        p.ignored.dedup();
                    }
                    Err(_) => {
                        p.loaded.remove(&path);
                    }
                }
                p.rebuild_tree();
                cx.notify();
            });
        })
        .detach();
    }
}

/// Reuse open tabs. A closed checkout gets a fresh dock.
fn select_project(projects: &mut Vec<Project>, path: PathBuf, context: u32) -> (usize, bool) {
    let index = projects
        .iter()
        .position(|p| same_checkout(&p.path, &path))
        .unwrap_or(projects.len());
    if let Some(open) = projects.get(index).filter(|p| !p.closed) {
        return (index, open.error.is_some() && !open.scanning);
    }
    let mut project = Project::new(path);
    project.context = context;
    project.revision = Some("HEAD".into());
    if index == projects.len() {
        projects.push(project);
    } else {
        projects[index] = project;
    }
    (index, true)
}

/// Pick the next open project or fall back to the previous one.
fn next_open(projects: &[Project], index: usize) -> Option<usize> {
    let open = |i: &usize| !projects[*i].closed;
    (index + 1..projects.len())
        .find(open)
        .or_else(|| (0..index).rev().find(open))
}

#[cfg(test)]
mod tests {
    use super::{next_open, same_checkout, select_project, Path, Project};

    #[test]
    fn new_projects_get_a_separate_dock_and_reopening_keeps_it() {
        let mut projects = vec![Project::new("existing".into())];
        projects[0].dock.orchestrate = true;
        assert_eq!(select_project(&mut projects, "new".into(), 12), (1, true));
        assert!(projects[0].dock.orchestrate);
        assert!(!projects[1].dock.orchestrate);
        assert_eq!(projects[1].context, 12);
        assert_eq!(projects[1].revision.as_deref(), Some("HEAD"));
        projects[1].dock.orchestrate = true;
        assert_eq!(select_project(&mut projects, "new".into(), 8), (1, false));
        assert!(projects[1].dock.orchestrate);
        projects[1].closed = true;
        assert_eq!(select_project(&mut projects, "new".into(), 8), (1, true));
        assert!(!projects[1].dock.orchestrate);
        assert_eq!(projects.len(), 2);
    }

    #[test]
    fn removing_a_project_selects_its_nearest_open_neighbor() {
        let mut projects: Vec<_> = ["a", "b", "c", "d"].map(|p| Project::new(p.into())).into();
        projects[2].closed = true;
        assert_eq!(next_open(&projects, 1), Some(3));
        projects[3].closed = true;
        assert_eq!(next_open(&projects, 1), Some(0));
        projects[0].closed = true;
        assert_eq!(next_open(&projects, 1), None);
    }

    #[test]
    fn distinct_checkouts_with_identical_names_are_separate() {
        assert!(same_checkout(Path::new("a/repo"), Path::new("a/repo")));
        assert!(!same_checkout(Path::new("a/repo"), Path::new("b/repo")));
        #[cfg(windows)]
        assert!(same_checkout(
            Path::new("C:/Work/Repo"),
            Path::new(r"c:\work\repo")
        ));
    }
}
