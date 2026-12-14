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
                                this.active = index;
                            } else {
                                let mut project = Project::new(path);
                                project.revision = Some("HEAD".into());
                                this.active = this.projects.len();
                                this.projects.push(project);
                                this.refresh(this.active, cx);
                            }
                        }
                        Err(error) => this.folder_error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn show_source(&mut self, name: String, cx: &mut Context<Self>) {
        let index = self.active;
        let project = &mut self.projects[index];
        let root = project.path.clone();
        project.source = Some(SourcePreview {
            path: name.clone(),
            lines: Vec::new(),
            message: Some("Opening file...".into()),
        });
        let job = cx.background_spawn(async move {
            let text = Repo::discover(root)?.read_source(&name)?;
            let lines: Vec<_> = text.lines().map(str::to_owned).collect();
            Ok::<_, anyhow::Error>(lines)
        });
        let path = project.source.as_ref().unwrap().path.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(source) = this.projects[index]
                    .source
                    .as_mut()
                    .filter(|s| s.path == path)
                else {
                    return;
                };
                match result {
                    Ok(lines) => {
                        source.message = lines.is_empty().then(|| "Empty file".to_owned());
                        source.lines = lines;
                    }
                    Err(err) => source.message = Some(format!("Preview unavailable. {err:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{same_checkout, Path};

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
