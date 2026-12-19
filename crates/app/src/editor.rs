//! Keep unsaved edits per project. Ask before overwriting newer files.
use super::*;
use crate::controls::icon_button;
use crate::icons::extra;
use crate::project::SourcePreview;
use crate::view::{button, segment, segment_button};
use gpui_kit::assets::IconName as Asset;
use gpui_kit::component::input::{Editor, EditorState, InputEvent, Position, Redo, Undo};
use gpui_kit::component::{IconName, RopeExt};
use gpui_kit::prelude::FluentBuilder;
use std::path::Path;
use store_code_core::{document::document, tree::language};
use store_code_git::source_text::{SaveOutcome, SourceText};
use store_code_git::Repo;

/// Wait for a typing pause before saving.
const AUTO_SAVE: Duration = Duration::from_millis(1000);

thread_local! {
    /// Documents switched to Edit, by project root. Reopening them keeps Edit.
    static EDITING_DOCS: std::cell::RefCell<std::collections::HashSet<(PathBuf, String)>> =
        Default::default();
}

fn prefers_edit(root: &Path, path: &str) -> bool {
    EDITING_DOCS.with(|docs| {
        docs.borrow()
            .contains(&(root.to_path_buf(), path.to_owned()))
    })
}

fn remember_mode(root: &Path, path: &str, reading: bool) {
    EDITING_DOCS.with(|docs| {
        let mut docs = docs.borrow_mut();
        let key = (root.to_path_buf(), path.to_owned());
        if reading {
            docs.remove(&key);
        } else {
            docs.insert(key);
        }
    });
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Quit prompt for unsaved files, live sessions and unsent comments. `None` when nothing is lost.
fn quit_warning(unsaved: usize, sessions: usize, comments: usize) -> Option<String> {
    let mut parts = Vec::new();
    if unsaved > 0 {
        parts.push(format!(
            "discard {}",
            plural(unsaved, "unsaved file", "unsaved files")
        ));
    }
    if sessions > 0 {
        parts.push(format!(
            "end {}",
            plural(sessions, "running session", "running sessions")
        ));
    }
    if comments > 0 {
        parts.push(format!(
            "lose {}",
            plural(comments, "unsent comment", "unsent comments")
        ));
    }
    let last = parts.pop()?;
    let list = if parts.is_empty() {
        last
    } else {
        format!("{} and {last}", parts.join(", "))
    };
    let mut chars = list.chars();
    let first = chars.next()?.to_uppercase();
    Some(format!("{first}{}?", chars.as_str()))
}

/// What triggered the save.
#[derive(Clone, Copy, PartialEq)]
enum Save {
    Manual,
    Auto,
    /// Overwrite a newer file only with approval.
    Overwrite,
}

pub struct Buffer {
    state: Entity<EditorState>,
    disk: SourceText,
    /// Ignore reads that started before the last write.
    writes: u64,
    dirty: bool,
    saving: bool,
    /// Last save, cleared on edit.
    saved: Option<Save>,
    /// Skip stale auto saves.
    edits: u64,
    conflict: bool,
    error: Option<String>,
    _changes: Subscription,
}

impl Buffer {
    /// Keep unsaved edits and pending saves.
    pub fn keep(&self) -> bool {
        self.dirty || self.saving
    }
}

fn grammar(path: &str, syntax: bool) -> &'static str {
    language(path).filter(|_| syntax).unwrap_or("text")
}

fn go_to(
    state: &Entity<EditorState>,
    line: Option<usize>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    state.update(cx, |state, cx| match line {
        Some(line) => {
            let line = line.saturating_sub(1) as u32;
            state.set_cursor_position(Position { line, character: 0 }, window, cx);
        }
        None => state.focus(window, cx),
    });
}

impl Workspace {
    /// Count unsaved files across open projects.
    pub fn unsaved(&self) -> usize {
        let open = self.projects.iter().filter(|p| !p.closed);
        open.map(Project::unsaved).sum()
    }

    /// Open the working copy at the requested line. Markdown defaults to read mode.
    pub fn show_source(
        &mut self,
        name: String,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self.active;
        let project = &mut self.projects[index];
        project.buffers.retain(|_, buffer| buffer.keep());
        let mut preview = SourcePreview {
            start: 1,
            target: None,
            label: "Working copy",
            scroll: UniformListScrollHandle::new(),
            path: name.clone(),
            lines: Vec::new(),
            spans: Vec::new(),
            editing: true,
            reading: line.is_none()
                && document(&name).is_some()
                && !prefers_edit(&project.path, &name),
            pictures: None,
            message: None,
        };
        let unsaved = project.buffers.get(&name).is_some_and(|b| b.dirty);
        let picture = crate::pictures::format(&name).is_some() && line.is_none() && !unsaved;
        if picture || crate::pictures::raster(&name) {
            preview.pictures = Some(Vec::new());
            project.source = Some(preview);
            self.load_pictures(name, cx);
            cx.notify();
            return;
        }
        if let Some(buffer) = project.buffers.get(&name) {
            let state = buffer.state.clone();
            preview.reading &= !buffer.dirty;
            let reading = preview.reading;
            project.source = Some(preview);
            project.reload = true;
            if !reading {
                go_to(&state, line, window, cx);
            }
            cx.notify();
            return;
        }
        preview.message = Some("Opening file...".into());
        project.source = Some(preview);
        let root = project.path.clone();
        let path = name.clone();
        let job = cx.background_spawn(async move {
            Repo::discover(root)?
                .read_source(&name)
                .map(SourceText::parse)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let wanted = this.projects[index]
                    .source
                    .as_ref()
                    .is_some_and(|s| s.editing && s.path == path);
                if !wanted || this.projects[index].buffers.contains_key(&path) {
                    return;
                }
                match result {
                    Ok(disk) => {
                        let buffer = this.buffer(index, &path, disk, window, cx);
                        let state = buffer.state.clone();
                        let project = &mut this.projects[index];
                        project.buffers.insert(path, buffer);
                        let mut reading = false;
                        if let Some(source) = &mut project.source {
                            source.message = None;
                            reading = source.reading;
                        }
                        if this.active == index && !reading {
                            go_to(&state, line, window, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(source) = &mut this.projects[index].source {
                            source.message = Some(format!("Preview unavailable. {error:#}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn buffer(
        &self,
        index: usize,
        path: &str,
        disk: SourceText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Buffer {
        let language = grammar(path, self.settings.syntax);
        let wrap = self.settings.wrap;
        let text = disk.text.clone();
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .soft_wrap(wrap)
                .default_value(text)
        });
        let path = path.to_owned();
        let changes = cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if let Some(buffer) = this.projects[index].buffers.get_mut(&path) {
                let dirty = buffer.disk.encode(&state.read(cx).value()) != buffer.disk.raw;
                buffer.edits += 1;
                if buffer.dirty != dirty {
                    buffer.dirty = dirty;
                    buffer.saved = None;
                    cx.notify();
                }
                if dirty {
                    this.auto_save(index, path.clone(), cx);
                }
            }
        });
        Buffer {
            state,
            disk,
            writes: 0,
            dirty: false,
            saving: false,
            saved: None,
            edits: 0,
            conflict: false,
            error: None,
            _changes: changes,
        }
    }

    pub fn save_file(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        self.save_source(Save::Manual, cx);
    }

    /// Save the current file.
    fn save_source(&mut self, how: Save, cx: &mut Context<Self>) {
        let index = self.active;
        let source = self.projects[index].source.as_ref();
        if let Some(path) = source.filter(|s| s.editing).map(|s| s.path.clone()) {
            self.write_buffer(index, path, how, cx);
        }
    }

    /// Return focus to the editor after a toolbar click.
    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.current();
        let source = project.source.as_ref().filter(|s| s.editing && !s.reading);
        if let Some(buffer) = source.and_then(|s| project.buffers.get(&s.path)) {
            buffer.state.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    /// Auto save after typing stops. Ask about conflicts first.
    fn auto_save(&self, index: usize, path: String, cx: &mut Context<Self>) {
        let Some(buffer) = self.projects[index].buffers.get(&path) else {
            return;
        };
        if !self.settings.auto_save {
            return;
        }
        let edits = buffer.edits;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTO_SAVE).await;
            let _ = this.update(cx, |this, cx| {
                let buffer = this.projects[index].buffers.get(&path);
                let idle = buffer.is_some_and(|b| b.edits == edits && !b.conflict);
                if idle && this.settings.auto_save {
                    this.write_buffer(index, path, Save::Auto, cx);
                }
            });
        })
        .detach();
    }

    /// Use the editor's undo and redo.
    fn replay(&mut self, path: &str, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.current().buffers.get(path) else {
            return;
        };
        buffer.state.update(cx, |state, cx| state.focus(window, cx));
        let action: Box<dyn Action> = if undo { Box::new(Undo) } else { Box::new(Redo) };
        window.dispatch_action(action, cx);
    }

    /// Toggle Markdown read and edit modes.
    fn set_reading(&mut self, reading: bool, window: &mut Window, cx: &mut Context<Self>) {
        let project = &mut self.projects[self.active];
        let Some(source) = project.source.as_mut().filter(|s| s.editing) else {
            return;
        };
        source.reading = reading;
        remember_mode(&project.path, &source.path, reading);
        if reading {
            window.focus(&self.focus, cx);
        } else if let Some(buffer) = project.buffers.get(&source.path) {
            go_to(&buffer.state.clone(), None, window, cx);
        }
        cx.notify();
    }

    fn write_buffer(&mut self, index: usize, path: String, how: Save, cx: &mut Context<Self>) {
        let overwrite = how == Save::Overwrite;
        let project = &mut self.projects[index];
        let Some(buffer) = project.buffers.get_mut(&path) else {
            return;
        };
        if buffer.saving || !(buffer.dirty || overwrite) {
            return;
        }
        buffer.saving = true;
        buffer.writes += 1;
        buffer.error = None;
        let raw = buffer.disk.encode(&buffer.state.read(cx).value());
        let expected = (!overwrite).then(|| buffer.disk.raw.clone());
        let root = project.path.clone();
        let name = path.clone();
        let job = cx.background_spawn(async move {
            let repo = Repo::discover(root)?;
            let outcome = repo.write_source(&name, expected.as_deref(), &raw)?;
            Ok::<_, anyhow::Error>((outcome, raw))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let project = &mut this.projects[index];
                let Some(buffer) = project.buffers.get_mut(&path) else {
                    return;
                };
                buffer.saving = false;
                let mut again = false;
                match result {
                    Ok((SaveOutcome::Saved, raw)) => {
                        buffer.disk = SourceText::parse(raw);
                        buffer.conflict = false;
                        // Check for edits made during the save.
                        let text = buffer.state.read(cx).value();
                        buffer.dirty = buffer.disk.encode(&text) != buffer.disk.raw;
                        buffer.saved = (!buffer.dirty).then_some(how);
                        again = buffer.dirty;
                        project.pending.store(true, Ordering::Release);
                    }
                    Ok((SaveOutcome::Conflict, _)) => buffer.conflict = true,
                    Err(error) => buffer.error = Some(format!("Not saved. {error:#}")),
                }
                if again {
                    this.auto_save(index, path, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reload external changes. Flag conflicts and keep unsaved edits unless `discard` is set.
    pub fn reload_source(&mut self, discard: bool, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let project = &mut self.projects[index];
        project.reload = false;
        let Some(source) = project.source.as_ref().filter(|s| s.editing) else {
            return;
        };
        let path = source.path.clone();
        if source.pictures.is_some() {
            self.load_pictures(path, cx);
            return;
        }
        let Some(buffer) = project.buffers.get(&path).filter(|b| !b.saving) else {
            return;
        };
        let writes = buffer.writes;
        let root = project.path.clone();
        let name = path.clone();
        let job = cx.background_spawn(async move { Repo::discover(root)?.read_source(&name) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(buffer) = this.projects[index].buffers.get_mut(&path) else {
                    return;
                };
                if buffer.writes != writes {
                    return;
                }
                let raw = match result {
                    Ok(raw) => raw,
                    Err(error) => {
                        buffer.error = Some(format!("Cannot read the file on disk. {error:#}"));
                        cx.notify();
                        return;
                    }
                };
                buffer.error = None;
                cx.notify();
                if raw == buffer.disk.raw && !discard {
                    return;
                }
                if buffer.dirty && !discard {
                    buffer.conflict = true;
                    return;
                }
                // Keep discarded edits in undo history.
                let undoable = discard && buffer.dirty;
                buffer.disk = SourceText::parse(raw);
                buffer.dirty = false;
                buffer.saved = None;
                buffer.conflict = false;
                let text = buffer.disk.text.clone();
                buffer.state.update(cx, |state, cx| {
                    let cursor = state.cursor_position();
                    let scroll = state.scroll_offset();
                    if undoable {
                        state.replace_all(text, window, cx);
                    } else {
                        state.set_value(text, window, cx);
                    }
                    let offset = state.text().position_to_offset(&cursor);
                    state.set_selected_range(offset..offset, cx);
                    state.set_scroll_offset(scroll, cx);
                });
            });
        })
        .detach();
    }

    /// Update display settings in open editors.
    pub fn restyle_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for project in &self.projects {
            for (path, buffer) in &project.buffers {
                let language = grammar(path, self.settings.syntax);
                let wrap = self.settings.wrap;
                buffer.state.update(cx, |state, cx| {
                    state.set_highlighter(language, cx);
                    state.set_soft_wrap(wrap, window, cx);
                });
            }
        }
    }

    /// Ask before losing edits, sessions or comments. Return true if it's safe to quit.
    pub fn confirm_quit(&self, window: &mut Window, cx: &mut App) -> bool {
        let open: Vec<_> = self.projects.iter().filter(|p| !p.closed).collect();
        let sessions = open.iter().map(|p| p.dock.running()).sum();
        let comments = open.iter().map(|p| p.feedback.unsent()).sum();
        let Some(message) = quit_warning(self.unsaved(), sessions, comments) else {
            return true;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            None,
            &["Keep working", "Quit"],
            cx,
        );
        cx.spawn(async move |cx| {
            if answer.await == Ok(1) {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        false
    }

    /// Load the disk version over unsaved edits. Ask first. Undo brings the edits back.
    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let project = self.current();
        let source = project.source.as_ref().filter(|s| s.editing);
        let Some(path) = source.map(|s| s.path.clone()) else {
            return;
        };
        let dirty = project.buffers.get(&path).is_some_and(|b| b.dirty);
        if !dirty {
            self.reload_source(true, window, cx);
            self.focus_editor(window, cx);
            return;
        }
        let undo = chrome::shortcut("Ctrl+Z", "⌘Z");
        let detail = format!("You can undo this with {undo}.");
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard unsaved edits?",
            Some(&detail),
            &["Keep editing", "Discard"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let current = this.projects[index].source.as_ref();
                let same = this.active == index && current.is_some_and(|s| s.path == path);
                if same {
                    this.reload_source(true, window, cx);
                    this.focus_editor(window, cx);
                }
            });
        })
        .detach();
    }

    /// Reopen an unsaved file.
    pub fn unsaved_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.current();
        let shown = p.source.as_ref().filter(|s| s.editing).map(|s| &s.path);
        let path = p
            .buffers
            .iter()
            .filter(|(path, buffer)| buffer.dirty && Some(*path) != shown)
            .map(|(path, _)| path)
            .min()?
            .clone();
        Some(
            button("Unsaved edits", false)
                .text_color(rgb(theme::WARNING))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.projects[this.active].dock.orchestrate = false;
                    this.show_source(path.clone(), None, window, cx);
                }))
                .into_any_element(),
        )
    }

    pub fn editor_view(&self, path: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let buffer = self.current().buffers.get(path)?;
        let locked = !buffer.disk.editable();
        let kind = document(path);
        let source = self.current().source.as_ref();
        let reading = kind.is_some() && source.is_some_and(|s| s.reading);
        let body = if reading {
            crate::reader::reader(path, buffer.state.read(cx).value(), cx)
        } else {
            Editor::new(&buffer.state)
                .readonly(locked)
                .bordered(false)
                .appearance(false)
                .font_family(theme::MONO_FONT)
                .text_sm()
                .size_full()
                .into_any_element()
        };
        let status = if locked {
            "Read only. This file mixes line endings"
        } else if buffer.saving {
            "Saving..."
        } else if buffer.dirty {
            "Unsaved"
        } else {
            match buffer.saved {
                Some(Save::Auto) => "Auto saved",
                Some(_) => "Saved",
                None => "Working copy",
            }
        };
        let cloud = if buffer.saving {
            Some((Asset::CloudUpload, theme::TEXT_MUTED))
        } else {
            let auto = buffer.saved == Some(Save::Auto) && !buffer.dirty;
            auto.then_some((Asset::CloudCheck, theme::SUCCESS))
        };
        let savable = buffer.dirty && !buffer.saving && !buffer.conflict;
        let undo_label = chrome::shortcut("Undo (Ctrl+Z)", "Undo (⌘Z)");
        let redo_label = chrome::shortcut("Redo (Ctrl+Y)", "Redo (⇧⌘Z)");
        let save_label = chrome::shortcut("Save (Ctrl+S)", "Save (⌘S)");
        let (undo, redo) = (path.to_owned(), path.to_owned());
        let title =
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .bg(rgb(theme::TAB_ACTIVE))
                .child(
                    icon_button("back-review", IconName::ArrowLeft, "Back to review").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.projects[this.active].source = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(div().text_sm().truncate().child(path.to_owned()))
                .when_some(kind, |d, kind| {
                    d.child(
                        div()
                            .flex_none()
                            .px_2()
                            .rounded(px(6.))
                            .bg(rgb(theme::SELECTION))
                            .text_xs()
                            .child(kind),
                    )
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(if buffer.dirty {
                            theme::WARNING
                        } else {
                            theme::TEXT_MUTED
                        }))
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(
                            cloud.map(|(name, color)| {
                                extra(name).size(px(14.)).text_color(rgb(color))
                            }),
                        )
                        .child(status),
                )
                .child(div().flex_1())
                .when(!buffer.dirty, |d| d.children(self.preview_button(path, cx)))
                .when(kind.is_some(), |d| {
                    d.child(
                        segment()
                            .child(segment_button("Read", reading).on_click(cx.listener(
                                |this, _, window, cx| this.set_reading(true, window, cx),
                            )))
                            .child(segment_button("Edit", !reading).on_click(cx.listener(
                                |this, _, window, cx| this.set_reading(false, window, cx),
                            ))),
                    )
                })
                .when(!locked && !reading, |d| {
                    d.child(
                        icon_button("undo", extra(Asset::Undo2), undo_label).on_click(cx.listener(
                            move |this, _, window, cx| this.replay(&undo, true, window, cx),
                        )),
                    )
                    .child(
                        icon_button("redo", extra(Asset::Redo2), redo_label).on_click(cx.listener(
                            move |this, _, window, cx| this.replay(&redo, false, window, cx),
                        )),
                    )
                })
                .when(buffer.dirty && !buffer.conflict, |d| {
                    d.child(button("Discard edits", false).on_click(
                        cx.listener(|this, _, window, cx| this.confirm_discard(window, cx)),
                    ))
                })
                .when(!locked && (!reading || buffer.dirty), |d| {
                    d.child(
                        button(save_label, false)
                            .map(|b| {
                                if savable {
                                    b.bg(rgb(theme::PRIMARY)).text_color(rgb(0xffffff))
                                } else {
                                    b.text_color(rgb(theme::TEXT_FAINT))
                                }
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_source(Save::Manual, cx);
                                this.focus_editor(window, cx);
                            })),
                    )
                });
        let notice = |text: String| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(rgb(theme::WARNING_BG))
                .child(div().flex_1().child(text))
        };
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(title)
                .when(buffer.conflict, |d| {
                    d.child(
                        notice("This file changed on disk while you were editing.".into())
                            .child(button("Use disk version", false).on_click(
                                cx.listener(|this, _, window, cx| this.confirm_discard(window, cx)),
                            ))
                            .child(button("Overwrite with mine", false).on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.save_source(Save::Overwrite, cx);
                                    this.focus_editor(window, cx);
                                },
                            ))),
                    )
                })
                .when_some(buffer.error.clone(), |d, error| d.child(notice(error)))
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::quit_warning;

    #[test]
    fn quit_warning_lists_only_what_would_be_lost() {
        assert_eq!(quit_warning(0, 0, 0), None);
        assert_eq!(
            quit_warning(1, 0, 0).as_deref(),
            Some("Discard 1 unsaved file?")
        );
        assert_eq!(
            quit_warning(0, 3, 2).as_deref(),
            Some("End 3 running sessions and lose 2 unsent comments?")
        );
        assert_eq!(
            quit_warning(2, 1, 1).as_deref(),
            Some("Discard 2 unsaved files, end 1 running session and lose 1 unsent comment?")
        );
    }

    #[test]
    fn edit_mode_is_remembered_per_project() {
        use super::{prefers_edit, remember_mode};
        use std::path::Path;
        let (a, b) = (Path::new("a"), Path::new("b"));
        assert!(!prefers_edit(a, "README.md"));
        remember_mode(a, "README.md", false);
        assert!(prefers_edit(a, "README.md"));
        assert!(!prefers_edit(b, "README.md"));
        remember_mode(a, "README.md", true);
        assert!(!prefers_edit(a, "README.md"));
    }
}
