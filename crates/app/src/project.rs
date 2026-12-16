//! Per-project view state. File identities survive changes to sort order.
use gpui_kit::{px, ListAlignment, ListOffset, ListState, UniformListScrollHandle};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
use store_code_core::review::ReviewStatus;
use store_code_git::plan::{shortlist, Pick};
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
    /// Syntax colors for each line.
    pub spans: Vec<Spans>,
    /// Show the project's edit buffer for this path.
    pub editing: bool,
    /// Show Markdown as a formatted page instead of the editor.
    pub reading: bool,
    /// Show the file as an image. Empty while it loads.
    pub pictures: Option<Vec<crate::pictures::Picture>>,
    pub message: Option<String>,
}

/// One step of one version of the review: generation, since review, path, block.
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
    pub focus_scroll: ListState,
    /// Extra lines shown on each side of the change in Focus.
    pub context: u32,
    /// The rows Focus draws for the selected step.
    pub view: surround::View,
    /// Files connected to the step they were found for.
    pub related: Option<(StepKey, Vec<Related>)>,
    pub relating: bool,
    pub file_scroll: UniformListScrollHandle,
    pub path: PathBuf,
    pub revision: Option<String>,
    pub changes: Changeset,
    pub scanning: bool,
    /// When the last scan started.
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
    /// Removed from the sidebar. The slot stays so pending jobs keep their index.
    pub closed: bool,
    /// Visible rows of the Folder view.
    pub tree: Vec<store_code_core::tree::Row>,
    /// Folders the user opened or closed, flipping their default.
    pub opened: HashSet<String>,
    /// Open folders were restored from the last session.
    pub restored: bool,
    /// Open editors by path. Unsaved ones stay until saved or discarded.
    pub buffers: HashMap<String, Buffer>,
    /// The open file may have changed on disk.
    pub reload: bool,
    pub syntax: HashMap<String, FileSyntax>,
    /// Paths on screen that need fresh syntax colors.
    pub uncolored: RefCell<HashSet<String>>,
    pub coloring: bool,
    /// Git-ignored entries shown greyed out, folders with a trailing slash.
    pub ignored: Vec<String>,
    /// Ignored folders whose children are already listed.
    pub loaded: HashSet<String>,
}

impl Project {
    pub fn new(path: PathBuf) -> Self {
        Self {
            #[cfg(any(windows, target_os = "macos"))]
            // A command from another computer or a previous process must
            // never match a project just because it occupies the same slot.
            phone_id: getrandom::u64().expect("Project identity requires OS randomness"),
            all_files: false,
            source: None,
            focused: true,
            block: 0,
            expanded: false,
            local_checks: false,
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

    /// Syntax colors for one diff line. Ask for fresh ones when they are
    /// missing or stale.
    pub fn code_spans(&self, path: &str, line: &DiffLine) -> Spans {
        let file = self.syntax.get(path);
        if file.is_none_or(|f| f.version != (self.mark_generation, self.since)) {
            self.uncolored.borrow_mut().insert(path.to_owned());
        }
        file.map(|f| f.spans(line)).unwrap_or_default()
    }

    pub fn publish(&mut self, changes: Changeset) {
        // An open editor stays in view while the review updates behind it.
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
            // Follow the step's own rows. Remember how far the view sits from them.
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
                    + if self.expanded {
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
                let range = if self.expanded {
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
        self.layout = ReviewLayout::new(&self.changes, self.since);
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
            && !self.expanded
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

    /// Lay out the selected step and bring it into view.
    pub fn reset_focus(&mut self) {
        /// Surrounding rows kept above the step when it opens.
        const LEAD: usize = 6;
        let view = self.selected_section().and_then(|s| {
            let diff = self.changes.diff(&s.path, self.since);
            let step = diff.blocks.get(self.block)?;
            let shown = if self.expanded {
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

    /// The step Focus shows, while it is on screen.
    pub fn step_key(&self) -> Option<StepKey> {
        let shown = self.focused && !self.dock.orchestrate && self.error.is_none();
        let path = self.selected.clone().filter(|_| shown)?;
        Some((self.mark_generation, self.since, path, self.block))
    }

    /// Files connected to the step on screen.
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
            self.layout = ReviewLayout::new(&self.changes, false);
        }
        self.selected = Some(path.to_string());
        if self.focused {
            self.expanded = true;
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
        self.rebuild();
    }

    /// Mark every file that still needs review at its displayed version.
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

    /// Lay out the Folder view from changed and unchanged files.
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

    /// Open or close a folder in the Folder view.
    pub fn toggle_folder(&mut self, path: &str) {
        if !self.opened.remove(path) {
            self.opened.insert(path.to_owned());
        }
        self.rebuild_tree();
    }

    pub fn rebuild(&mut self) {
        self.source = None;
        self.hunk = None;
        self.layout = ReviewLayout::new(&self.changes, self.since);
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
            self.open_first_pick();
        }
    }
}

pub struct Section {
    pub path: String,
    pub start: usize,
}

#[derive(Default)]
pub struct ReviewLayout {
    pub agent_count: usize,
    pub picks: Vec<Pick>,
    pub every: Vec<Pick>,
    pub headers: Vec<usize>,
    pub sections: Vec<Section>,
    pub rows: usize,
    pub reviewed: usize,
    /// Files a reviewer can still mark. Excludes unavailable files.
    pub markable: usize,
    /// Binary and other files without a text comparison.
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
    fn new(changes: &Changeset, since: bool) -> Self {
        let mut layout = Self {
            picks: shortlist(changes, since),
            ..Default::default()
        };
        layout.agent_count = layout.picks.partition_point(|p| {
            changes
                .diff(&p.path, since)
                .blocks
                .get(p.block)
                .is_some_and(|step| !step.notes.is_empty())
        });
        let mut width = 0;
        for file in changes.files() {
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
            layout
                .every
                .extend((0..diff.blocks.len().max(1)).map(|block| Pick {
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
