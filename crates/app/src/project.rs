//! Keep project state tied to files even when the sort order changes.
use gpui_kit::{px, ListAlignment, ListOffset, ListState, UniformListScrollHandle};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
use store_code_core::review::ReviewStatus;
use store_code_git::plan::{deferred, file_level, shortlist, topic_picks, Pick};
use store_code_git::topics::Topic;
use store_code_git::{changeset::Changeset, watch::ReviewWatch};
use store_code_git::{related::Related, surround};

use crate::{
    editor::Buffer,
    syntax::{FileSyntax, Spans},
};
use std::{cell::RefCell, collections::HashMap};
use store_code_git::diff::DiffLine;

pub struct SourcePreview {
    pub label: &'static str,
    pub start: usize,
    pub target: Option<usize>,
    pub scroll: UniformListScrollHandle,
    pub path: String,
    pub lines: Vec<String>,
    /// Per-line syntax colors.
    pub spans: Vec<Spans>,
    /// Edit this file in its project buffer.
    pub editing: bool,
    /// Render Markdown in read mode.
    pub reading: bool,
    /// Image preview. Empty until loaded.
    pub pictures: Option<Vec<crate::pictures::Picture>>,
    pub message: Option<String>,
}

/// Step key (generation, Since review flag, path, block).
pub type StepKey = (u64, bool, String, usize);

pub struct Project {
    #[cfg(any(windows, target_os = "macos"))]
    pub phone_id: u64,
    pub all_files: bool,
    pub source: Option<SourcePreview>,
    pub focused: bool,
    pub block: usize,
    pub expanded: bool,
    pub local_checks: bool,
    /// List review queue files by priority instead of by path.
    pub by_priority: bool,
    pub focus_topics: Option<BTreeSet<Topic>>,
    pub focus_scroll: ListState,
    /// Focus context lines on each side.
    pub context: u32,
    /// Visible rows for the selected step.
    pub view: surround::View,
    /// Related files keyed by step.
    pub related: Option<(StepKey, Vec<Related>)>,
    pub relating: bool,
    pub file_scroll: UniformListScrollHandle,
    pub path: PathBuf,
    pub revision: Option<String>,
    pub changes: Changeset,
    pub scanning: bool,
    /// Start of the last scan.
    pub scanned: std::time::Instant,
    pub watch: Option<ReviewWatch>,
    pub pending: Arc<AtomicBool>,
    pub mark_generation: u64,
    pub save_error: Option<String>,
    pub error: Option<String>,
    pub since: bool,
    pub selected: Option<String>,
    pub hunk: Option<usize>,
    pub scroll: UniformListScrollHandle,
    pub layout: ReviewLayout,
    pub dock: crate::dock::Dock,
    pub feedback: crate::feedback::Feedback,
    pub notes_open: bool,
    pub notes_edit: Option<crate::review_notes::NotesEdit>,
    /// Keep the closed project's slot for pending jobs.
    pub closed: bool,
    /// Visible folder rows.
    pub tree: Vec<store_code_core::tree::Row>,
    /// Folders toggled from their default state.
    pub opened: HashSet<String>,
    /// Open folders restored from the last session.
    pub restored: bool,
    /// Keep unsaved buffers by path until saved or discarded.
    pub buffers: HashMap<String, Buffer>,
    /// Check for changes on disk.
    pub reload: bool,
    pub syntax: HashMap<String, FileSyntax>,
    /// Visible files due for syntax highlighting.
    pub uncolored: RefCell<HashSet<String>>,
    pub coloring: bool,
    /// Dim ignored entries. A trailing slash marks a folder.
    pub ignored: Vec<String>,
    /// Ignored folders already loaded.
    pub loaded: HashSet<String>,
}

impl Project {
    pub fn new(path: PathBuf) -> Self {
        Self {
            #[cfg(any(windows, target_os = "macos"))]
            // A reused slot must reject stale commands and commands for another computer.
            phone_id: getrandom::u64().expect("Project identity requires OS randomness"),
            all_files: false,
            source: None,
            focused: true,
            block: 0,
            expanded: false,
            local_checks: false,
            by_priority: false,
            focus_topics: None,
            focus_scroll: ListState::new(0, ListAlignment::Top, px(120.)),
            context: 0,
            view: Default::default(),
            related: None,
            relating: false,
            file_scroll: UniformListScrollHandle::new(),
            path,
            revision: None,
            changes: Changeset::default(),
            scanning: false,
            scanned: std::time::Instant::now(),
            watch: None,
            pending: Arc::default(),
            mark_generation: 0,
            save_error: None,
            error: None,
            since: true,
            selected: None,
            hunk: None,
            scroll: UniformListScrollHandle::new(),
            layout: ReviewLayout::default(),
            dock: Default::default(),
            feedback: Default::default(),
            notes_open: false,
            notes_edit: None,
            closed: false,
            tree: Vec::new(),
            opened: HashSet::new(),
            restored: false,
            buffers: HashMap::new(),
            reload: false,
            syntax: HashMap::new(),
            uncolored: RefCell::default(),
            coloring: false,
            ignored: Vec::new(),
            loaded: HashSet::new(),
        }
    }

    pub fn loading(&self) -> bool {
        self.changes.base.is_empty() && self.error.is_none()
    }

    pub fn unsaved(&self) -> usize {
        self.buffers.values().filter(|b| b.keep()).count()
    }

    /// Get line colors and request a refresh if they're stale or missing.
    pub fn code_spans(&self, path: &str, line: &DiffLine) -> Spans {
        let file = self.syntax.get(path);
        if file.is_none_or(|f| f.version != (self.mark_generation, self.since)) {
            self.uncolored.borrow_mut().insert(path.to_owned());
        }
        file.map(|f| f.spans(line)).unwrap_or_default()
    }

    pub fn publish(&mut self, changes: Changeset) {
        // Keep the editor open through review updates.
        let editing = self.source.take_if(|s| s.editing);
        self.publish_review(changes);
        if editing.is_some() {
            self.source = editing;
            self.reload = true;
        }
    }

    fn publish_review(&mut self, changes: Changeset) {
        self.mark_generation += 1;
        let previous = self.selected.clone();
        let current_block = self.active_block();
        let position = self.focus_scroll.logical_scroll_top();
        let focus_top = position.item_ix;
        let focus_anchor = self.selected_section().and_then(|section| {
            if !self.focused || !changes.has_change(&section.path) {
                return None;
            }
            let old = self.changes.diff(&section.path, self.since);
            let new = changes.diff(&section.path, self.since);
            let step = old.blocks.get(current_block)?;
            // Save the scroll offset relative to the step's own rows.
            let own = focus_top.clamp(
                self.view.step.start,
                self.view
                    .step
                    .end
                    .saturating_sub(1)
                    .max(self.view.step.start),
            );
            let line = step.rows.get(
                own - self.view.step.start
                    + if self.show_full_step() {
                        0
                    } else {
                        step.spotlight.start
                    },
            )?;
            let offset = focus_top as isize - own as isize;
            let index = step.header + line.before.or(line.after)?;
            let dest = store_code_git::line_anchor::match_line(&old.lines, &new.lines, index)?;
            new.blocks.iter().enumerate().find_map(|(i, step)| {
                let target = Some(dest.checked_sub(step.header)?);
                let range = if self.show_full_step() {
                    0..step.rows.len()
                } else {
                    step.spotlight.clone()
                };
                step.rows[range]
                    .iter()
                    .position(|r| r.before == target || r.after == target)
                    .map(|row| (i, row as isize + offset))
            })
        });
        let old = std::mem::take(&mut self.layout);
        let top = (-self.scroll.0.borrow().base_handle.offset().y
            / gpui_kit::px(crate::theme::ROW_HEIGHT)) as usize;
        self.path = changes.root.clone();
        if let Some(preview) = &self.source {
            if changes.has_change(&preview.path) {
                self.selected = Some(preview.path.clone());
                self.source = None;
            } else if changes.unchanged.binary_search(&preview.path).is_err() {
                self.source = None;
            }
        }
        self.changes = changes;
        self.rebuild_tree();
        self.layout = ReviewLayout::new(
            &self.changes,
            self.since,
            self.focus_topics.as_ref(),
            self.by_priority,
        );
        let restore = |row| {
            crate::anchor::restore_row(
                &old.positions(),
                &self.layout.positions(),
                row,
                self.layout.rows,
            )
        };
        let destination = restore(top);
        if destination != top {
            self.scroll
                .scroll_to_item_strict(destination, gpui_kit::ScrollStrategy::Top);
        }
        self.hunk = self
            .hunk
            .map(restore)
            .filter(|row| self.layout.headers.binary_search(row).is_ok());
        if !self
            .layout
            .sections
            .iter()
            .any(|s| Some(&s.path) == self.selected.as_ref())
        {
            self.selected =
                (self.layout.rows > 0).then(|| self.layout.locate(destination).0.path.clone());
        }
        let target_block = focus_anchor.map_or(current_block, |(block, _)| block);
        if self.focused
            && !self.picks().iter().any(|pick| {
                Some(&pick.path) == self.selected.as_ref()
                    && self.selected == previous
                    && pick.block == target_block
            })
        {
            self.open_first_pick();
        } else if self.focused {
            if self.selected == previous {
                if let Some((block, row)) = focus_anchor {
                    self.set_block(block);
                    self.focus_scroll.scroll_to(ListOffset {
                        item_ix: (self.view.step.start as isize + row).max(0) as usize,
                        ..position
                    });
                } else {
                    self.set_block(current_block);
                    if focus_top < self.focus_scroll.item_count() {
                        self.focus_scroll.scroll_to(position);
                    }
                }
            } else {
                self.set_block(0);
            }
        }
    }

    pub fn active_block(&self) -> usize {
        self.block
    }

    /// Topic matches can fall outside a decision's highlighted lines.
    pub fn show_full_step(&self) -> bool {
        self.expanded || self.focus_topics.is_some()
    }

    pub fn set_focus_topics(&mut self, topics: Option<BTreeSet<Topic>>) {
        if self.focus_topics == topics {
            return;
        }
        let was_full = self.show_full_step();
        self.focus_topics = topics;
        self.layout
            .update_picks(&self.changes, self.since, self.focus_topics.as_ref());
        // Refresh the phone's cached Focus list too.
        self.mark_generation += 1;
        self.expanded = false;
        if self.focused && self.source.is_none() {
            if self.pick_position().is_none() {
                self.open_first_pick();
            } else if was_full != self.show_full_step() {
                self.reset_focus();
            }
        }
    }

    pub fn picks(&self) -> &[Pick] {
        if self.expanded {
            &self.layout.every
        } else {
            self.layout.group(self.local_checks)
        }
    }

    pub fn pick_position(&self) -> Option<usize> {
        self.picks()
            .iter()
            .position(|s| Some(&s.path) == self.selected.as_ref() && s.block == self.block)
    }

    pub fn open_pick(&mut self, index: usize) {
        let Some(pick) = self.picks().get(index).cloned() else {
            return;
        };
        self.source = None;
        self.selected = Some(pick.path);
        self.set_block(pick.block);
        if let Some(i) = self.file_index() {
            self.file_scroll
                .scroll_to_item(i, gpui_kit::ScrollStrategy::Nearest);
        }
    }

    pub fn open_first_pick(&mut self) {
        if self.picks().is_empty() {
            self.selected = None;
            self.hunk = None;
            self.block = 0;
        } else {
            self.open_pick(0);
        }
    }

    pub fn step_next(&mut self, back: bool) {
        let count = self.picks().len();
        if count == 0 {
            return;
        }
        let next = match self.pick_position() {
            None => 0,
            Some(i) if back => (i + count - 1) % count,
            Some(i) => (i + 1) % count,
        };
        self.open_pick(next);
    }

    pub fn selected_section(&self) -> Option<&Section> {
        let path = self.selected.as_deref()?;
        self.layout.sections.iter().find(|s| s.path == path)
    }

    pub fn file_index(&self) -> Option<usize> {
        let path = self.selected.as_ref()?;
        if self.all_files {
            self.tree.iter().position(|row| {
                matches!(&row.entry, store_code_core::tree::Entry::File { path: p, .. } if p == path)
            })
        } else if self.focused {
            self.pick_position()
        } else {
            self.layout.sections.iter().position(|s| &s.path == path)
        }
    }

    pub fn set_block(&mut self, block: usize) {
        self.block = self.selected_section().map_or(0, |s| {
            block.min(
                self.changes
                    .diff(&s.path, self.since)
                    .blocks
                    .len()
                    .saturating_sub(1),
            )
        });
        self.hunk = self.selected_section().map(|section| {
            section.start
                + 1
                + self
                    .changes
                    .diff(&section.path, self.since)
                    .blocks
                    .get(self.block)
                    .map_or(0, |s| s.header)
        });
        self.reset_focus();
    }

    /// Lay out the step and scroll to it.
    pub fn reset_focus(&mut self) {
        /// Context rows above the step on open.
        const LEAD: usize = 6;
        let view = self.selected_section().and_then(|s| {
            let diff = self.changes.diff(&s.path, self.since);
            let step = diff.blocks.get(self.block)?;
            let shown = if self.show_full_step() {
                0..step.rows.len()
            } else {
                step.spotlight.clone()
            };
            let before = self.changes.before(&s.path, self.since);
            let radius = self.context as usize;
            Some(surround::surround(diff, self.block, shown, before, radius))
        });
        self.view = view.unwrap_or_default();
        self.focus_scroll.reset(self.view.rows.len());
        self.focus_scroll.scroll_to(ListOffset {
            item_ix: self.view.step.start.saturating_sub(LEAD),
            offset_in_item: px(0.),
        });
    }

    pub fn set_context(&mut self, lines: u32) {
        if self.context != lines {
            self.context = lines;
            self.reset_focus();
        }
    }

    /// Current step if visible in Focus.
    pub fn step_key(&self) -> Option<StepKey> {
        let shown = self.focused && !self.dock.orchestrate && self.error.is_none();
        let path = self.selected.clone().filter(|_| shown)?;
        Some((self.mark_generation, self.since, path, self.block))
    }

    /// Files related to the visible step.
    pub fn related_files(&self) -> &[Related] {
        match &self.related {
            Some((key, files)) if self.step_key().as_ref() == Some(key) => files,
            _ => &[],
        }
    }

    pub fn relation(&self, path: &str) -> Option<&str> {
        let file = self.related_files().iter().find(|f| f.path == path)?;
        Some(&file.reason)
    }

    pub fn open_change(&mut self, path: &str) {
        self.source = None;
        if !self.changes.listed(path, self.since) {
            self.since = false;
            self.layout = ReviewLayout::new(
                &self.changes,
                false,
                self.focus_topics.as_ref(),
                self.by_priority,
            );
        }
        self.selected = Some(path.to_string());
        if self.focused {
            if let Some(pick) = self.layout.every.iter().find(|p| p.path == path) {
                self.expanded = true;
                self.set_block(pick.block);
                return;
            }
            // An explicitly opened file can have only imports or other skipped edits.
            self.focused = false;
            self.expanded = false;
        }
        self.set_block(0);
        if let Some(section) = self.selected_section() {
            self.scroll
                .scroll_to_item_strict(section.start, gpui_kit::ScrollStrategy::Top);
        }
    }

    pub fn mark(&mut self, path: &str) {
        if self.error.is_some() || self.changes.status(path) == ReviewStatus::Unavailable {
            return;
        }
        let anchor = self.focus_anchor();
        let next = self
            .layout
            .sections
            .iter()
            .skip_while(|s| s.path != path)
            .nth(1)
            .map(|s| s.path.clone());
        self.mark_generation += 1;
        self.changes.toggle(path);
        if !self.changes.has_change(path) {
            self.pending
                .store(true, std::sync::atomic::Ordering::Release);
        }
        self.selected = if self.since {
            next
        } else {
            Some(path.to_owned())
        };
        self.rebuild_from(anchor);
    }

    /// Mark the selected file and move to the next file. Return true if marked.
    pub fn mark_selected(&mut self) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        let status = self.changes.status(&path);
        if self.source.is_some()
            || self.error.is_some()
            || store_code_core::document::untracked(&path)
            || status == ReviewStatus::Unavailable
            || !self.layout.sections.iter().any(|s| s.path == path)
        {
            return false;
        }
        self.mark(&path);
        // All changes keeps reviewed files listed. Move past this one.
        if status != ReviewStatus::Reviewed && self.selected.as_deref() == Some(path.as_str()) {
            if self.focused {
                let later = self.pick_position().and_then(|i| {
                    self.picks()[i + 1..]
                        .iter()
                        .position(|pick| pick.path != path)
                        .map(|j| i + 1 + j)
                });
                if let Some(next) = later {
                    self.open_pick(next);
                }
            } else if let Some(next) = self
                .layout
                .sections
                .iter()
                .skip_while(|s| s.path != path)
                .nth(1)
                .map(|s| (s.path.clone(), s.start))
            {
                self.selected = Some(next.0);
                self.set_block(0);
                self.scroll
                    .scroll_to_item_strict(next.1, gpui_kit::ScrollStrategy::Top);
            }
        }
        true
    }

    /// Current Focus pick and its position, kept across rebuilds.
    fn focus_anchor(&self) -> (Option<Pick>, Option<usize>) {
        let position = self.pick_position();
        let pick = position.and_then(|_| {
            Some(Pick {
                path: self.selected.clone()?,
                block: self.block,
            })
        });
        (pick, position)
    }

    /// Reopen the same pick. If it is gone, open the one now at its position.
    fn restore_pick(&mut self, (pick, position): (Option<Pick>, Option<usize>)) {
        let picks = self.picks();
        let same = pick.and_then(|pick| picks.iter().position(|p| *p == pick));
        let count = picks.len();
        match same.or(position.filter(|_| count > 0).map(|i| i.min(count - 1))) {
            Some(index) => self.open_pick(index),
            None => self.open_first_pick(),
        }
    }

    /// Enter Focus near the current file instead of starting over.
    pub fn keep_focus(&mut self) {
        if let Some(index) = self.pick_position().or_else(|| {
            let path = self.selected.as_ref()?;
            self.picks().iter().position(|p| &p.path == path)
        }) {
            self.open_pick(index);
        } else {
            self.open_first_pick();
        }
    }

    /// Show Mark reviewed on the last Focus step of a file with several steps.
    pub fn on_last_step(&self) -> bool {
        let Some(index) = self.pick_position() else {
            return false;
        };
        let picks = self.picks();
        let path = &picks[index].path;
        !picks[index + 1..].iter().any(|p| &p.path == path)
    }

    /// Mark pending files at the versions on screen.
    pub fn mark_all(&mut self) {
        if self.error.is_some() {
            return;
        }
        let before = self.changes.files().len();
        if self.changes.mark_all() == 0 {
            return;
        }
        self.mark_generation += 1;
        if self.changes.files().len() != before {
            self.pending
                .store(true, std::sync::atomic::Ordering::Release);
        }
        self.rebuild();
        self.rebuild_tree();
    }

    /// Build the tree from changed and unchanged files.
    pub fn rebuild_tree(&mut self) {
        let changes = &self.changes;
        let paths = changes
            .files()
            .iter()
            .map(|f| f.path.as_str())
            .chain(changes.unchanged.iter().map(String::as_str));
        self.tree = store_code_core::tree::rows(
            paths,
            |path| changes.has_change(path),
            &self.opened,
            &self.ignored,
        );
    }

    /// Toggle the folder.
    pub fn toggle_folder(&mut self, path: &str) {
        if !self.opened.remove(path) {
            self.opened.insert(path.to_owned());
        }
        self.rebuild_tree();
    }

    /// Rebuild the layout. Focus keeps the current step when it still exists.
    pub fn rebuild(&mut self) {
        let anchor = self.focus_anchor();
        self.rebuild_from(anchor);
    }

    fn rebuild_from(&mut self, anchor: (Option<Pick>, Option<usize>)) {
        self.source = None;
        self.hunk = None;
        self.layout = ReviewLayout::new(
            &self.changes,
            self.since,
            self.focus_topics.as_ref(),
            self.by_priority,
        );
        let target = self
            .selected
            .as_deref()
            .and_then(|path| self.layout.sections.iter().find(|s| s.path == path))
            .or_else(|| self.layout.sections.first());
        self.selected = target.map(|s| s.path.clone());
        if let Some(section) = target {
            self.scroll
                .scroll_to_item_strict(section.start, gpui_kit::ScrollStrategy::Top);
        }
        if self.focused {
            self.restore_pick(anchor);
        }
    }
}

pub struct Section {
    pub path: String,
    pub start: usize,
}

#[derive(Default)]
pub struct ReviewLayout {
    pub topic_counts: BTreeMap<Topic, usize>,
    pub agent_count: usize,
    pub picks: Vec<Pick>,
    pub every: Vec<Pick>,
    pub headers: Vec<usize>,
    pub sections: Vec<Section>,
    pub rows: usize,
    pub reviewed: usize,
    /// Pending files available to mark.
    pub markable: usize,
    /// Files without a text diff, including binaries.
    pub unreadable: usize,
    pub widest: usize,
    pub added: usize,
    pub removed: usize,
}

impl ReviewLayout {
    fn group(&self, local: bool) -> &[Pick] {
        let (notes, checks) = self.picks.split_at(self.agent_count);
        if notes.is_empty() || (local && !checks.is_empty()) {
            checks
        } else {
            notes
        }
    }

    fn positions(&self) -> Vec<(&str, usize)> {
        self.sections
            .iter()
            .map(|s| (s.path.as_str(), s.start))
            .collect()
    }
    fn update_picks(&mut self, changes: &Changeset, since: bool, topics: Option<&BTreeSet<Topic>>) {
        self.picks = match topics {
            Some(selected) => topic_picks(changes, since, selected),
            None => shortlist(changes, since),
        };
        self.agent_count = self.picks.partition_point(|p| {
            changes
                .diff(&p.path, since)
                .blocks
                .get(p.block)
                .is_some_and(|step| !step.notes.is_empty())
        });
    }

    fn new(
        changes: &Changeset,
        since: bool,
        topics: Option<&BTreeSet<Topic>>,
        by_priority: bool,
    ) -> Self {
        let mut layout = Self::default();
        layout.update_picks(changes, since, topics);
        let mut width = 0;
        let mut files: Vec<_> = changes.files().iter().collect();
        if by_priority {
            // Pending work first, highest priority first. Ties keep path order.
            files.sort_by_cached_key(|file| {
                let done = changes.status(&file.path) == ReviewStatus::Reviewed;
                let blocks = &changes.diff(&file.path, since).blocks;
                (done, file_level(&file.path, blocks))
            });
        }
        for file in files {
            let status = changes.status(&file.path);
            let tracked = !store_code_core::document::untracked(&file.path);
            if tracked && matches!(status, ReviewStatus::Pending | ReviewStatus::Changed) {
                layout.markable += 1;
            }
            if status == ReviewStatus::Reviewed {
                layout.reviewed += 1;
            }
            if status == ReviewStatus::Unavailable {
                layout.unreadable += 1;
            }
            if !changes.listed(&file.path, since) {
                continue;
            }
            let diff = changes.diff(&file.path, since);
            for topic in diff.blocks.iter().flat_map(|block| &block.topics) {
                *layout.topic_counts.entry(*topic).or_default() += 1;
            }
            // Show all steps still skips docs, comments and copy edits.
            let blocks: Vec<usize> = if diff.blocks.is_empty() {
                (!deferred(&file.path)).then_some(0).into_iter().collect()
            } else {
                (0..diff.blocks.len())
                    .filter(|&b| diff.blocks[b].worth_focus())
                    .collect()
            };
            layout.every.extend(blocks.into_iter().map(|block| Pick {
                path: file.path.clone(),
                block,
            }));
            let start = layout.rows;
            if diff.hunk_rows.is_empty() {
                layout.headers.push(start + 1);
            } else {
                layout
                    .headers
                    .extend(diff.hunk_rows.iter().map(|r| start + 1 + r));
            }
            layout.sections.push(Section {
                path: file.path.clone(),
                start,
            });
            if diff.widest.1 > width {
                layout.widest = start + 1 + diff.widest.0;
                width = diff.widest.1;
            }
            layout.rows += 1 + diff.lines.len().max(1);
            layout.added += diff.added;
            layout.removed += diff.removed;
        }
        layout
    }

    pub fn locate(&self, row: usize) -> (&Section, usize) {
        let i = self
            .sections
            .partition_point(|section| section.start <= row);
        let section = &self.sections[i - 1];
        (section, row - section.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_files_skips_import_steps_and_keeps_import_only_diffs_accessible(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = store_code_git::Repo::init_empty(dir.path())?;
        std::fs::write(
            dir.path().join("app.tsx"),
            "import { Pause } from 'lucide-react';\n",
        )?;
        let mut changes = Changeset::default();
        changes.refresh(dir.path(), "HEAD")?;
        let mut project = Project::new(repo.root().to_owned());
        project.publish(changes);
        project.set_focus_topics(Some(BTreeSet::from(Topic::ALL)));
        assert!(project.layout.every.is_empty());
        assert!(project.layout.topic_counts.is_empty());
        project.open_change("app.tsx");
        assert!(!project.focused);
        assert_eq!(project.selected.as_deref(), Some("app.tsx"));
        Ok(())
    }

    #[test]
    fn topic_changes_keep_review_marks_and_the_full_diff() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = store_code_git::Repo::init_empty(dir.path())?;
        std::fs::write(dir.path().join("app.css"), ".title { color: blue; }")?;
        std::fs::write(dir.path().join("sum.rs"), "let total = first + second;")?;
        std::fs::write(dir.path().join("notes.md"), "# Notes\nlet total = 1;")?;
        let mut changes = Changeset::default();
        changes.refresh(dir.path(), "HEAD")?;
        let mut project = Project::new(repo.root().to_owned());
        project.publish(changes);
        let full = project.layout.every.clone();
        // Markdown never enters Focus, even under Show all steps.
        assert!(full.iter().all(|pick| pick.path != "notes.md"));
        assert_eq!(full.len(), 2);
        assert_eq!(project.layout.topic_counts.get(&Topic::Ui), Some(&1));
        assert!(project.picks().is_empty());
        project.set_focus_topics(Some(BTreeSet::from([Topic::Ui])));
        assert_eq!(project.selected.as_deref(), Some("app.css"));
        assert_eq!(project.picks().len(), 1);
        assert_eq!(project.layout.markable, 2);
        project.mark("app.css");
        assert!(project.picks().is_empty());
        project.set_focus_topics(Some(BTreeSet::from([Topic::Ui, Topic::Math])));
        assert_eq!(project.selected.as_deref(), Some("sum.rs"));
        assert_eq!(project.changes.status("app.css"), ReviewStatus::Reviewed);
        project.since = false;
        project.rebuild();
        assert_eq!(project.picks().len(), 2);
        project.set_focus_topics(None);
        assert!(project.picks().is_empty());
        assert_eq!(project.layout.every, full);
        assert_eq!(project.layout.reviewed, 1);
        Ok(())
    }

    #[test]
    fn priority_sort_puts_sensitive_files_first_and_keeps_path_order_otherwise(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = store_code_git::Repo::init_empty(dir.path())?;
        std::fs::write(dir.path().join("a_sum.rs"), "let total = first + second;")?;
        std::fs::write(dir.path().join("b_test.rs"), "assert_eq!(1, 1);")?;
        std::fs::create_dir(dir.path().join("migrations"))?;
        std::fs::write(
            dir.path().join("migrations/1.sql"),
            "ALTER TABLE t ADD c INT;",
        )?;
        let mut changes = Changeset::default();
        changes.refresh(dir.path(), "HEAD")?;
        let mut project = Project::new(repo.root().to_owned());
        project.publish(changes);
        let paths = |p: &Project| {
            p.layout
                .sections
                .iter()
                .map(|s| s.path.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            paths(&project),
            ["a_sum.rs", "b_test.rs", "migrations/1.sql"]
        );
        project.by_priority = true;
        project.rebuild();
        assert_eq!(
            paths(&project),
            ["migrations/1.sql", "a_sum.rs", "b_test.rs"]
        );
        // Rows still line up with the sorted sections.
        assert_eq!(project.layout.sections[0].start, 0);
        assert!(project.layout.sections[1].start > 0);
        Ok(())
    }

    #[test]
    fn focus_keeps_its_place_when_marking_sorting_and_switching_ranges() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = store_code_git::Repo::init_empty(dir.path())?;
        for name in ["a.css", "b.css", "c.css", "d.css"] {
            std::fs::write(dir.path().join(name), ".title { color: blue; }")?;
        }
        let mut changes = Changeset::default();
        changes.refresh(dir.path(), "HEAD")?;
        let mut project = Project::new(repo.root().to_owned());
        project.publish(changes);
        project.set_focus_topics(Some(BTreeSet::from([Topic::Ui])));
        let order: Vec<String> = project.picks().iter().map(|p| p.path.clone()).collect();
        assert_eq!(order.len(), 4);
        let selected = |p: &Project| p.selected.clone().unwrap_or_default();
        project.open_pick(1);
        project.by_priority = true;
        project.rebuild();
        assert_eq!(selected(&project), order[1]);
        project.since = false;
        project.rebuild();
        assert_eq!(selected(&project), order[1]);
        project.since = true;
        project.rebuild();
        assert_eq!(project.pick_position(), Some(1));
        // Marking drops the step in Since review. Open the one now in its place.
        project.mark(&order[1]);
        assert_eq!(project.pick_position(), Some(1));
        assert_eq!(selected(&project), order[2]);
        // Marking the last step opens the new last step.
        project.open_pick(2);
        assert_eq!(selected(&project), order[3]);
        project.mark(&order[3]);
        assert_eq!(project.pick_position(), Some(1));
        assert_eq!(selected(&project), order[2]);
        // All changes keeps reviewed files. The shortcut still moves on.
        project.since = false;
        project.rebuild();
        project.open_pick(0);
        assert!(project.mark_selected());
        assert_eq!(project.changes.status(&order[0]), ReviewStatus::Reviewed);
        assert_eq!(selected(&project), order[1]);
        // Continuous moves to the next file too.
        project.focused = false;
        project.selected = Some(order[2].clone());
        assert!(project.mark_selected());
        assert_eq!(project.changes.status(&order[2]), ReviewStatus::Reviewed);
        assert_eq!(selected(&project), order[3]);
        // Previews and documents are left alone.
        project.selected = Some("notes.md".into());
        assert!(!project.mark_selected());
        Ok(())
    }

    #[test]
    fn mark_reviewed_shows_on_the_last_step_of_each_file() {
        let mut project = Project::new("repo".into());
        let pick = |path: &str, block| Pick {
            path: path.into(),
            block,
        };
        project.layout.picks = vec![pick("a.rs", 0), pick("b.rs", 0), pick("a.rs", 2)];
        project.selected = Some("a.rs".into());
        project.block = 0;
        assert!(!project.on_last_step());
        project.block = 2;
        assert!(project.on_last_step());
        project.selected = Some("b.rs".into());
        project.block = 0;
        assert!(project.on_last_step());
        project.selected = Some("c.rs".into());
        assert!(!project.on_last_step());
    }

    #[test]
    fn agent_choices_and_independent_checks_are_separate_and_fall_back() {
        let mut layout = ReviewLayout {
            agent_count: 1,
            picks: vec![
                Pick {
                    path: "src.rs".into(),
                    block: 0,
                },
                Pick {
                    path: "billing.rs".into(),
                    block: 1,
                },
            ],
            ..Default::default()
        };
        assert_eq!(layout.group(false), &layout.picks[0..1]);
        assert_eq!(layout.group(true), &layout.picks[1..]);
        layout.agent_count = 0;
        assert_eq!(layout.group(false), layout.picks);
        layout.agent_count = 2;
        assert_eq!(layout.group(true), layout.picks);
    }

    #[test]
    fn virtual_rows_map_to_the_correct_file_and_header() {
        let layout = ReviewLayout {
            sections: vec![
                Section {
                    path: "a".into(),
                    start: 0,
                },
                Section {
                    path: "b".into(),
                    start: 4,
                },
            ],
            rows: 6,
            ..Default::default()
        };
        assert_eq!(layout.locate(3).0.path, "a");
        assert_eq!(layout.locate(4).0.path, "b");
        assert_eq!(layout.locate(4).1, 0);
        assert_eq!(layout.locate(5).1, 1);
    }
}
