//! Send each image back to the project and editor that opened the picker.
use super::*;
use crate::input_images::{Attachment, Source};
use anyhow::Context as _;

#[derive(Clone, Copy)]
pub(super) enum Target {
    Terminal,
    Team,
    Reply,
}

#[derive(Default)]
pub(super) struct Draft {
    pub pending: Vec<Attachment>,
    pub loading: Option<EntityId>,
    sent: Vec<tempfile::TempPath>,
}

impl Draft {
    pub fn sent(&mut self) {
        self.sent
            .extend(self.pending.drain(..).map(|image| image.file));
    }

    pub fn text(&self, text: &str) -> String {
        crate::input_images::with_images(text.trim(), &self.pending)
    }
}

/// Keep only raster images from a drop. Other files stay where they are.
fn dropped_images(paths: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    paths
        .iter()
        .filter(|p| crate::pictures::raster(&p.to_string_lossy()))
        .cloned()
        .collect()
}

impl Dock {
    fn editor_id(&self, target: Target) -> Option<EntityId> {
        match target {
            Target::Team if self.team.visible => self.team.goal.as_ref().map(Entity::entity_id),
            Target::Team => None,
            Target::Reply if self.agent.is_some() && self.orchestrate => {
                self.reply.as_ref().map(Entity::entity_id)
            }
            Target::Reply => None,
            Target::Terminal if self.open && !self.feed && !self.team.visible => {
                self.tabs.get(self.active).map(|t| t.panel.entity_id())
            }
            Target::Terminal => None,
        }
    }

    fn draft(&mut self, target: Target) -> Option<&mut Draft> {
        match target {
            Target::Team if !self.team.sending && !self.starting => Some(&mut self.team_images),
            Target::Reply if !self.reply_sending => Some(&mut self.reply_images),
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn image_button(&self, target: Target, cx: &mut Context<Self>) -> impl IntoElement {
        let id = match target {
            Target::Terminal => "term-image",
            Target::Team => "team-image",
            Target::Reply => "reply-image",
        };
        icon_button(
            id,
            gpui_kit::assets::IconName::Paperclip,
            "Attach images or paste a screenshot",
        )
        .on_click(cx.listener(move |this, _, _, cx| this.attach_images(target, None, cx)))
    }

    /// Accept image files dragged from Explorer and highlight the panel while dragging.
    pub(super) fn drop_images<E: InteractiveElement + 'static>(
        &self,
        target: Target,
        zone: E,
        cx: &mut Context<Self>,
    ) -> E {
        zone.drag_over::<ExternalPaths>(|style, _, _, _| {
            style.bg(rgba((theme::ACCENT << 8) | 0x1f))
        })
        .on_drop(cx.listener(move |this, dropped: &ExternalPaths, _, cx| {
            let images = dropped_images(dropped.paths());
            if !images.is_empty() {
                this.attach_images(target, Some(Source::Files(images)), cx);
            }
        }))
    }

    pub(super) fn previews(&self, target: Target, cx: &mut Context<Self>) -> Div {
        let dock = &self.current().dock;
        let (draft, id) = match target {
            Target::Team => (&dock.team_images, "team-preview"),
            Target::Reply => (&dock.reply_images, "reply-preview"),
            Target::Terminal => return div(),
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .when(draft.loading.is_some(), |d| d.child("Preparing images…"));
        for (i, image) in draft.pending.iter().enumerate() {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .rounded_md()
                    .bg(rgb(theme::SURFACE))
                    .child(
                        img(image.preview.clone())
                            .size(px(40.))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(
                        icon_button((id, i), IconName::Close, "Remove attachment").on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(draft) = this.projects[this.active].dock.draft(target) {
                                    if i < draft.pending.len() {
                                        draft.pending.remove(i);
                                        cx.notify();
                                    }
                                }
                            }),
                        ),
                    ),
            );
        }
        row
    }

    pub(super) fn paste_image(&mut self, target: Target, cx: &mut Context<Self>) {
        if let Some(source) = cx.read_from_clipboard().and_then(Source::clipboard) {
            cx.stop_propagation();
            self.attach_images(target, Some(source), cx);
        } else {
            cx.propagate();
        }
    }

    fn attach_images(&mut self, target: Target, source: Option<Source>, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(editor) = self.current().dock.editor_id(target) else {
            return;
        };
        if let Some(draft) = self.projects[index].dock.draft(target) {
            if draft.loading.is_some() {
                return;
            }
            draft.loading = Some(editor);
            cx.notify();
        } else if !matches!(target, Target::Terminal) {
            return;
        }
        let picker = source.is_none().then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("Attach images".into()),
            })
        });
        cx.spawn(async move |this, cx| {
            let source = match (source, picker) {
                (Some(src), _) => Ok(src),
                (_, Some(picker)) => match picker.await {
                    Ok(Ok(Some(paths))) => Ok(Source::Files(paths)),
                    Ok(Ok(None)) => Ok(Source::Files(Vec::new())),
                    _ => Err(anyhow::anyhow!("Could not open the image picker")),
                },
                _ => return,
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    match source? {
                        Source::Files(paths) if paths.is_empty() => Ok(Vec::new()),
                        src => src.prepare(),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let dock = &mut this.projects[index].dock;
                // A shell can start mid-pick. Clear the original loading flag either way.
                let draft = match target {
                    Target::Team => Some(&mut dock.team_images),
                    Target::Reply => Some(&mut dock.reply_images),
                    Target::Terminal => None,
                };
                if let Some(draft) = draft {
                    if draft.loading != Some(editor) {
                        return;
                    }
                    draft.loading = None;
                    cx.notify();
                }
                if this.active != index || dock.editor_id(target) != Some(editor) {
                    return;
                }
                let apply = || -> anyhow::Result<()> {
                    let images = result?;
                    if images.is_empty() {
                        return Ok(());
                    }
                    if let Target::Terminal = target {
                        let panel = &dock.tabs[dock.active].panel;
                        return panel.update(cx, |p, cx| p.insert_images(images, cx));
                    }
                    let draft = dock
                        .draft(target)
                        .context("Wait for the current message to finish")?;
                    anyhow::ensure!(
                        draft.pending.len() + images.len() <= 3,
                        "Attach up to three images"
                    );
                    anyhow::ensure!(
                        draft.sent.len() + images.len() <= 64,
                        "Reopen the project to clear stored images"
                    );
                    draft.pending.extend(images);
                    Ok(())
                };
                if let Err(err) = apply() {
                    let message = format!("Could not attach image. {err:#}");
                    match target {
                        Target::Reply => dock.reply_notice = Some(message),
                        _ => dock.error = Some(message),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{dropped_images, Draft, Source};
    use std::path::PathBuf;

    #[test]
    fn drops_keep_only_raster_images() {
        let dropped = ["shot.PNG", "notes.txt", "photo.jpg", "logo.svg"].map(PathBuf::from);
        assert_eq!(
            dropped_images(&dropped),
            [PathBuf::from("shot.PNG"), PathBuf::from("photo.jpg")]
        );
    }

    #[test]
    fn preparing_a_message_keeps_the_draft_until_delivery() -> anyhow::Result<()> {
        let bytes = include_bytes!("../../assets/store-code.png").to_vec();
        let mut draft = Draft {
            pending: Source::Clipboard(bytes).prepare()?,
            ..Draft::default()
        };
        let path = draft.pending[0].file.to_path_buf();
        assert_eq!(
            draft.text(" inspect "),
            format!("inspect \"{}\"", path.display())
        );
        assert_eq!(draft.pending.len(), 1);
        draft.sent();
        assert!(path.exists() && draft.pending.is_empty());
        assert!(draft.text("  ").is_empty());
        drop(draft);
        assert!(!path.exists());
        Ok(())
    }
}
