//! Folder prompts and on-demand source previews. Disk access stays on workers.
use super::*;
use crate::project::SourcePreview;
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
        let expanded = p.expanded;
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

    pub fn add_project(&mut self, _: &AddProject, _: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add project".into()),
        });
        self.folder_error = None;
        cx.spawn(async move |this, cx| {
            let folders = match picker.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.folder_error = Some("Could not open the folder picker.".into());
                        cx.notify();
                    });
                    return;
                }
            };
            let projects = cx
                .background_executor()
                .spawn(async move {
                    folders
                        .into_iter()
                        .map(|folder| {
                            let repo = Repo::discover(&folder).map_err(|_| {
                                format!("{} is outside a Git checkout.", folder.display())
                            })?;
                            repo.resolve_base("HEAD").map_err(|_| {
                                format!("{} needs a first commit.", folder.display())
                            })?;
                            Ok::<_, String>(repo.root().to_owned())
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sidebar = true;
                for project in projects {
                    match project {
                        Ok(path) => {
                            if let Some(index) = this
                                .projects
                                .iter()
                                .position(|p| same_checkout(&p.path, &path))
                            {
                                if this.projects[index].closed {
                                    // Reopen in the old slot with fresh state.
                                    let mut project = Project::new(path);
                                    project.context = this.settings.context;
                                    project.revision = Some("HEAD".into());
                                    this.projects[index] = project;
                                    this.refresh(index, cx);
                                }
                                this.active = index;
                            } else {
                                let mut project = Project::new(path);
                                project.context = this.settings.context;
                                project.revision = Some("HEAD".into());
                                this.active = this.projects.len();
                                this.projects.push(project);
                                this.refresh(this.active, cx);
                            }
                        }
                        Err(error) => this.folder_error = Some(error),
                    }
                }
                this.save_session(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Remove a project from the sidebar. Files and saved review marks stay.
    /// Ends the project's terminals, so running sessions need a second click.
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
        // Dropping the dock ends its terminals and the project relay.
        p.dock = Default::default();
        if self.active == index {
            self.active = next_open(&self.projects, index).unwrap_or(0);
        }
        self.save_session(cx);
        cx.notify();
    }

    /// List Git-ignored entries for the Folder view, off the UI thread.
    pub fn load_ignored(&mut self, index: usize, cx: &mut Context<Self>) {
        let root = self.projects[index].path.clone();
        let mut opened: Vec<_> = self.projects[index].opened.iter().cloned().collect();
        // Parents before children, so nested ignored folders resolve in order.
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

    /// Open or close a Folder view folder. Opening an ignored folder lists
    /// its children from disk the first time.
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

/// The nearest open project after `index`, else the nearest before it.
fn next_open(projects: &[Project], index: usize) -> Option<usize> {
    let open = |i: &usize| !projects[*i].closed;
    (index + 1..projects.len())
        .find(open)
        .or_else(|| (0..index).rev().find(open))
}

#[cfg(test)]
mod tests {
    use super::{next_open, same_checkout, Path, Project};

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
