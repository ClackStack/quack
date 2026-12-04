//! Full-screen local PR review overlay over the session's net diff (`/diff`).
//!
//! Supports switching between the last editing turn and the whole session, navigating
//! files and hunks, rejecting individual hunks (`x`) or whole files (`X`), pinning
//! PR-style inline line comments (`c`), and submitting all comments as one structured
//! follow-up turn (`S`).

use std::cell::Cell;
use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use quack_protocol::{
    DiffHunk, DiffLineKind, DiffScope, FileChangeStatus, NetDiffReport, NetFileDiff, NetFileKind,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::input::Input;
use crate::theme::{Glyphs, Theme};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewComment {
    pub id: u64,
    pub path: String,
    pub line_label: String,
    pub snippet: String,
    pub body: String,
}

#[derive(Debug)]
struct CommentDraft {
    path: String,
    line_label: String,
    snippet: String,
    editing_id: Option<u64>,
    input: Input,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiffAction {
    None,
    Close,
    RequestScope(DiffScope),
    RejectHunk {
        scope: DiffScope,
        path: String,
        hunk_id: String,
        expected_disk_hash: Option<u64>,
    },
    RevertFile {
        scope: DiffScope,
        path: String,
        expected_disk_hash: Option<u64>,
    },
    SubmitReview {
        prompt: String,
    },
    OpenTour {
        scope: DiffScope,
    },
}

/// One selectable visual row inside the right diff pane.
#[derive(Debug, Clone)]
enum DiffRow {
    Notice(String),
    HunkHeader { hunk_idx: usize, header: String },
    CodeLine { hunk_idx: usize, line_idx: usize },
    Comment { comment_id: u64, hunk_idx: usize },
}

#[derive(Debug)]
pub(crate) struct DiffReview {
    pub scope: DiffScope,
    pub report: Option<NetDiffReport>,
    pub focus_files: bool,
    pub file_index: usize,
    pub row_cursor: usize,
    file_scroll: Cell<usize>,
    scroll: Cell<usize>,
    visible_rows: Cell<usize>,
    pub reviewed: HashSet<String>,
    pub comments: Vec<ReviewComment>,
    next_comment_id: u64,
    composing: Option<CommentDraft>,
    confirm_revert_file: bool,
    pub status: Option<String>,
}

impl DiffReview {
    pub fn open(
        scope: DiffScope,
        focus_files: bool,
        comments: Vec<ReviewComment>,
        reviewed: HashSet<String>,
    ) -> Self {
        let next_comment_id = comments.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        Self {
            scope,
            report: None,
            focus_files,
            file_index: 0,
            row_cursor: 0,
            file_scroll: Cell::new(0),
            scroll: Cell::new(0),
            visible_rows: Cell::new(20),
            reviewed,
            comments,
            next_comment_id,
            composing: None,
            confirm_revert_file: false,
            status: None,
        }
    }

    pub fn set_report(
        &mut self,
        report: NetDiffReport,
        jump_path: Option<&str>,
        jump_line: Option<usize>,
    ) {
        self.scope = report.scope;
        let prev_path = jump_path
            .map(str::to_owned)
            .or_else(|| self.current_file().map(|f| f.path.clone()));
        self.report = Some(report);
        self.confirm_revert_file = false;
        if let Some(files) = self.files() {
            if let Some(target) = prev_path
                && let Some(idx) = files.iter().position(|f| f.path == target)
            {
                self.file_index = idx;
            } else {
                self.file_index = self.file_index.min(files.len().saturating_sub(1));
            }
        } else {
            self.file_index = 0;
        }
        if let Some(line) = jump_line {
            self.jump_to_line(line);
        } else {
            self.clamp_cursor();
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(draft) = &mut self.composing {
            draft.input.insert_str(text);
        }
    }

    fn files(&self) -> Option<&[NetFileDiff]> {
        self.report.as_ref().map(|r| r.files.as_slice())
    }

    pub fn current_file(&self) -> Option<&NetFileDiff> {
        self.files()?.get(self.file_index)
    }

    fn build_rows(&self, file: &NetFileDiff) -> Vec<DiffRow> {
        let mut rows = Vec::new();
        if file.externally_modified {
            rows.push(DiffRow::Notice(
                "! File changed on disk after the agent's last edit (showing net diff vs pre-image)."
                    .into(),
            ));
        }
        match file.kind {
            NetFileKind::Binary => {
                rows.push(DiffRow::Notice(
                    "Binary or non-UTF-8 file · per-hunk revert is unavailable (press X to revert entire file)."
                        .into(),
                ));
                return rows;
            }
            NetFileKind::Oversized => {
                rows.push(DiffRow::Notice(
                    "File exceeds 10 MiB text diff limit · press X to revert entire file.".into(),
                ));
                return rows;
            }
            NetFileKind::Empty => {
                let msg = match file.status {
                    FileChangeStatus::Created => "Empty file created · press X to remove it.",
                    FileChangeStatus::Deleted => "Empty file deleted · press X to restore it.",
                    FileChangeStatus::Modified => {
                        "Line-ending or BOM-only change · press X to revert."
                    }
                };
                rows.push(DiffRow::Notice(msg.into()));
                return rows;
            }
            NetFileKind::Text if file.hunks.is_empty() => {
                rows.push(DiffRow::Notice(
                    "Line-ending or BOM-only change (no text hunks) · press X to revert entire file."
                        .into(),
                ));
                return rows;
            }
            NetFileKind::Text => {}
        }

        for (hi, hunk) in file.hunks.iter().enumerate() {
            let hunk_label = hunk_line_label(hunk);
            rows.push(DiffRow::HunkHeader {
                hunk_idx: hi,
                header: hunk.header.clone(),
            });
            for c in self
                .comments
                .iter()
                .filter(|c| c.path == file.path && c.line_label == hunk_label)
            {
                rows.push(DiffRow::Comment {
                    comment_id: c.id,
                    hunk_idx: hi,
                });
            }
            for (li, line) in hunk.lines.iter().enumerate() {
                rows.push(DiffRow::CodeLine {
                    hunk_idx: hi,
                    line_idx: li,
                });
                let label = code_line_label(line);
                for c in self
                    .comments
                    .iter()
                    .filter(|c| c.path == file.path && c.line_label == label)
                {
                    rows.push(DiffRow::Comment {
                        comment_id: c.id,
                        hunk_idx: hi,
                    });
                }
            }
        }
        rows
    }

    fn clamp_cursor(&mut self) {
        let len = self
            .current_file()
            .map(|f| self.build_rows(f).len())
            .unwrap_or(0);
        if len == 0 {
            self.row_cursor = 0;
            self.scroll.set(0);
        } else {
            self.row_cursor = self.row_cursor.min(len - 1);
            self.ensure_cursor_visible();
        }
    }

    fn jump_to_line(&mut self, target_line: usize) {
        let Some(file) = self.current_file() else {
            self.row_cursor = 0;
            return;
        };
        let rows = self.build_rows(file);
        if let Some(pos) = rows.iter().position(|r| match r {
            DiffRow::CodeLine { hunk_idx, line_idx } => file
                .hunks
                .get(*hunk_idx)
                .and_then(|h| h.lines.get(*line_idx))
                .is_some_and(|l| {
                    l.new_line == Some(target_line) || l.old_line == Some(target_line)
                }),
            _ => false,
        }) {
            self.row_cursor = pos;
        } else if let Some(pos) = rows.iter().position(|r| match r {
            DiffRow::HunkHeader { hunk_idx, .. } => file.hunks.get(*hunk_idx).is_some_and(|h| {
                let end = h.new_start + h.new_count.max(1);
                target_line >= h.new_start.saturating_sub(3) && target_line <= end + 3
            }),
            _ => false,
        }) {
            self.row_cursor = pos;
        } else {
            self.row_cursor = 0;
        }
        self.ensure_cursor_visible();
    }

    fn ensure_cursor_visible(&self) {
        let vis = self.visible_rows.get().max(1);
        let mut s = self.scroll.get();
        if self.row_cursor < s {
            s = self.row_cursor;
        } else if self.row_cursor >= s + vis {
            s = self.row_cursor + 1 - vis;
        }
        self.scroll.set(s);
    }

    fn current_hunk_index(&self) -> Option<usize> {
        let file = self.current_file()?;
        let rows = self.build_rows(file);
        match rows.get(self.row_cursor)? {
            DiffRow::HunkHeader { hunk_idx, .. }
            | DiffRow::CodeLine { hunk_idx, .. }
            | DiffRow::Comment { hunk_idx, .. } => Some(*hunk_idx),
            DiffRow::Notice(_) => file.hunks.first().map(|_| 0),
        }
    }

    fn current_anchor(&self) -> Option<(String, String, String)> {
        let file = self.current_file()?;
        let rows = self.build_rows(file);
        match rows.get(self.row_cursor)? {
            DiffRow::HunkHeader { hunk_idx, .. } => {
                let hunk = file.hunks.get(*hunk_idx)?;
                Some((
                    file.path.clone(),
                    hunk_line_label(hunk),
                    hunk.header.clone(),
                ))
            }
            DiffRow::CodeLine { hunk_idx, line_idx } => {
                let line = file.hunks.get(*hunk_idx)?.lines.get(*line_idx)?;
                Some((
                    file.path.clone(),
                    code_line_label(line),
                    line.text.trim().to_owned(),
                ))
            }
            DiffRow::Comment { comment_id, .. } => {
                let c = self.comments.iter().find(|c| c.id == *comment_id)?;
                Some((c.path.clone(), c.line_label.clone(), c.snippet.clone()))
            }
            DiffRow::Notice(_) => Some((file.path.clone(), "file".into(), String::new())),
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> DiffAction {
        if self.composing.is_some() {
            return self.on_compose_key(key);
        }

        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Cancel pending file-revert confirmation on any other key.
        if key.code != KeyCode::Char('X') {
            self.confirm_revert_file = false;
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => DiffAction::Close,
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus_files = !self.focus_files;
                DiffAction::None
            }
            KeyCode::Char('s') if ctrl => self.submit_review(),
            KeyCode::Char('S') => self.submit_review(),
            KeyCode::Char('s') => {
                let next = self.scope.toggle();
                self.scope = next;
                self.report = None;
                self.status = Some(format!("Loading {} diff…", next.label()));
                DiffAction::RequestScope(next)
            }
            KeyCode::Char('t') => DiffAction::OpenTour { scope: self.scope },
            KeyCode::Char('v') => {
                if let Some(path) = self.current_file().map(|f| f.path.clone())
                    && !self.reviewed.remove(&path)
                {
                    self.reviewed.insert(path);
                }
                DiffAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_cursor(1);
                DiffAction::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_cursor(-1);
                DiffAction::None
            }
            KeyCode::PageDown => {
                let step =
                    isize::try_from(self.visible_rows.get().saturating_sub(2).max(1)).unwrap_or(10);
                self.move_cursor(step);
                DiffAction::None
            }
            KeyCode::PageUp => {
                let step =
                    isize::try_from(self.visible_rows.get().saturating_sub(2).max(1)).unwrap_or(10);
                self.move_cursor(-step);
                DiffAction::None
            }
            KeyCode::Enter if self.focus_files => {
                self.focus_files = false;
                DiffAction::None
            }
            KeyCode::Char('n') | KeyCode::Char(']') => {
                self.jump_hunk(true);
                DiffAction::None
            }
            KeyCode::Char('p') | KeyCode::Char('[') => {
                self.jump_hunk(false);
                DiffAction::None
            }
            KeyCode::Char('x') => self.reject_current_hunk(),
            KeyCode::Char('X') => self.revert_current_file(),
            KeyCode::Char('c') => {
                if let Some((path, line_label, snippet)) = self.current_anchor() {
                    self.focus_files = false;
                    self.composing = Some(CommentDraft {
                        path,
                        line_label,
                        snippet,
                        editing_id: None,
                        input: Input::default(),
                    });
                }
                DiffAction::None
            }
            KeyCode::Char('e') => {
                if let Some(cid) = self.selected_comment_id()
                    && let Some(c) = self.comments.iter().find(|c| c.id == cid).cloned()
                {
                    let mut input = Input::default();
                    input.set(&c.body);
                    self.composing = Some(CommentDraft {
                        path: c.path,
                        line_label: c.line_label,
                        snippet: c.snippet,
                        editing_id: Some(c.id),
                        input,
                    });
                }
                DiffAction::None
            }
            KeyCode::Char('d') => {
                if let Some(cid) = self.selected_comment_id() {
                    self.comments.retain(|c| c.id != cid);
                    self.status = Some("Deleted inline comment.".into());
                    self.clamp_cursor();
                }
                DiffAction::None
            }
            _ => DiffAction::None,
        }
    }

    fn on_compose_key(&mut self, key: KeyEvent) -> DiffAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let Some(draft) = &mut self.composing else {
            return DiffAction::None;
        };
        match key.code {
            KeyCode::Esc => {
                self.composing = None;
            }
            KeyCode::Enter
                if key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
            {
                draft.input.insert('\n');
            }
            KeyCode::Char('j') if ctrl => draft.input.insert('\n'),
            KeyCode::Enter => {
                let body = draft.input.text().trim().to_owned();
                if body.is_empty() {
                    self.composing = None;
                    return DiffAction::None;
                }
                let finished = self.composing.take().expect("composing");
                if let Some(edit_id) = finished.editing_id {
                    if let Some(existing) = self.comments.iter_mut().find(|c| c.id == edit_id) {
                        existing.body = body;
                    }
                    self.status = Some(format!(
                        "Updated comment ({} total · press S to send review)",
                        self.comments.len()
                    ));
                } else {
                    let id = self.next_comment_id;
                    self.next_comment_id += 1;
                    self.comments.push(ReviewComment {
                        id,
                        path: finished.path,
                        line_label: finished.line_label,
                        snippet: finished.snippet,
                        body,
                    });
                    self.status = Some(format!(
                        "Added comment ({} total · press S to send review)",
                        self.comments.len()
                    ));
                }
                self.clamp_cursor();
            }
            KeyCode::Backspace => draft.input.backspace(),
            KeyCode::Delete => draft.input.delete(),
            KeyCode::Left => draft.input.left(),
            KeyCode::Right => draft.input.right(),
            KeyCode::Home => draft.input.home(),
            KeyCode::End => draft.input.end(),
            KeyCode::Char('a') if ctrl => draft.input.home(),
            KeyCode::Char('e') if ctrl => draft.input.end(),
            KeyCode::Char('u') if ctrl => draft.input.clear(),
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                draft.input.insert(c);
            }
            _ => {}
        }
        DiffAction::None
    }

    fn move_cursor(&mut self, delta: isize) {
        if self.focus_files {
            let count = self.files().map_or(0, <[NetFileDiff]>::len);
            if count == 0 {
                return;
            }
            let next = self.file_index.saturating_add_signed(delta).min(count - 1);
            if next != self.file_index {
                self.file_index = next;
                self.row_cursor = 0;
                self.scroll.set(0);
            }
            return;
        }
        let len = self
            .current_file()
            .map(|f| self.build_rows(f).len())
            .unwrap_or(0);
        if len == 0 {
            return;
        }
        self.row_cursor = self.row_cursor.saturating_add_signed(delta).min(len - 1);
        self.ensure_cursor_visible();
    }

    fn jump_hunk(&mut self, forward: bool) {
        let Some(file) = self.current_file() else {
            return;
        };
        let rows = self.build_rows(file);
        let headers: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter_map(|(idx, r)| matches!(r, DiffRow::HunkHeader { .. }).then_some(idx))
            .collect();
        if headers.is_empty() {
            return;
        }
        let target = if forward {
            headers
                .iter()
                .copied()
                .find(|&idx| idx > self.row_cursor)
                .unwrap_or(headers[0])
        } else {
            headers
                .iter()
                .rev()
                .copied()
                .find(|&idx| idx < self.row_cursor)
                .unwrap_or(*headers.last().expect("non-empty"))
        };
        self.focus_files = false;
        self.row_cursor = target;
        self.ensure_cursor_visible();
    }

    fn selected_comment_id(&self) -> Option<u64> {
        let file = self.current_file()?;
        let rows = self.build_rows(file);
        match rows.get(self.row_cursor)? {
            DiffRow::Comment { comment_id, .. } => Some(*comment_id),
            DiffRow::CodeLine { hunk_idx, line_idx } => {
                let line = file.hunks.get(*hunk_idx)?.lines.get(*line_idx)?;
                let label = code_line_label(line);
                self.comments
                    .iter()
                    .find(|c| c.path == file.path && c.line_label == label)
                    .map(|c| c.id)
            }
            DiffRow::HunkHeader { hunk_idx, .. } => {
                let hunk = file.hunks.get(*hunk_idx)?;
                let label = hunk_line_label(hunk);
                self.comments
                    .iter()
                    .find(|c| c.path == file.path && c.line_label == label)
                    .map(|c| c.id)
            }
            DiffRow::Notice(_) => None,
        }
    }

    fn reject_current_hunk(&mut self) -> DiffAction {
        let Some(file) = self.current_file() else {
            return DiffAction::None;
        };
        if file.hunks.is_empty() {
            self.status = Some("No text hunks to reject · press X to revert entire file.".into());
            return DiffAction::None;
        }
        let Some(hunk_idx) = self.current_hunk_index() else {
            return DiffAction::None;
        };
        let Some(hunk) = file.hunks.get(hunk_idx) else {
            return DiffAction::None;
        };
        let path = file.path.clone();
        let hunk_id = hunk.id.clone();
        let header = hunk.header.clone();
        let expected_disk_hash = file.disk_hash;
        self.status = Some(format!("Rejecting hunk {header} in {path}…"));
        DiffAction::RejectHunk {
            scope: self.scope,
            path,
            hunk_id,
            expected_disk_hash,
        }
    }

    fn revert_current_file(&mut self) -> DiffAction {
        let Some(file) = self.current_file() else {
            return DiffAction::None;
        };
        let path = file.path.clone();
        let expected_disk_hash = file.disk_hash;
        if !self.confirm_revert_file {
            self.confirm_revert_file = true;
            self.status = Some(format!(
                "Press X again to revert ALL changes in {path} (any other key cancels)."
            ));
            return DiffAction::None;
        }
        self.confirm_revert_file = false;
        self.status = Some(format!("Reverting {path}…"));
        DiffAction::RevertFile {
            scope: self.scope,
            path,
            expected_disk_hash,
        }
    }

    fn submit_review(&mut self) -> DiffAction {
        if self.comments.is_empty() {
            self.status = Some(
                "No inline comments yet · press c on any diff line to add a comment first.".into(),
            );
            return DiffAction::None;
        }
        let prompt = format_review_prompt(&self.comments);
        self.comments.clear();
        DiffAction::SubmitReview { prompt }
    }

    pub fn draw(&self, f: &mut Frame<'_>, t: &Theme, g: &Glyphs, ascii: bool) {
        let full = f.area();
        let margin_x = if full.width >= 96 { 2 } else { 0 };
        let margin_y = if full.height >= 28 { 1 } else { 0 };
        let area = Rect {
            x: full.x + margin_x,
            y: full.y + margin_y,
            width: full.width.saturating_sub(margin_x * 2).max(20),
            height: full.height.saturating_sub(margin_y * 2).max(10),
        };
        f.render_widget(Clear, area);

        let scope_label = self.scope.label();
        let comment_badge = if self.comments.is_empty() {
            String::new()
        } else {
            format!(
                " · {} comment{}",
                self.comments.len(),
                if self.comments.len() == 1 { "" } else { "s" }
            )
        };
        let title = match &self.report {
            Some(r) => format!(
                " Review Changes ({scope_label} · {} file{} · +{} -{}{comment_badge}) ",
                r.files.len(),
                if r.files.len() == 1 { "" } else { "s" },
                r.total_adds,
                r.total_dels,
            ),
            None => format!(" Review Changes ({scope_label} · loading…) "),
        };
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(t.accent)
            .title(Line::from(Span::styled(title, t.accent)));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let compose_rows = if self.composing.is_some() { 5 } else { 0 };
        let status_rows = u16::from(self.status.is_some());
        let [body_area, compose_area, status_area, footer_area] = Layout::vertical([
            Constraint::Min(3),
            Constraint::Length(compose_rows),
            Constraint::Length(status_rows),
            Constraint::Length(1),
        ])
        .areas(inner);

        match &self.report {
            None => {
                f.render_widget(
                    Paragraph::new(Line::styled(" Computing net diff…", t.dim)),
                    body_area,
                );
            }
            Some(r) if r.files.is_empty() => {
                let msg = format!(
                    " No active file changes in {}. Press s to switch to {}, or Esc to close.",
                    self.scope.label(),
                    self.scope.toggle().label()
                );
                f.render_widget(Paragraph::new(Line::styled(msg, t.dim)), body_area);
            }
            Some(r) => {
                let wide = body_area.width >= 88;
                if wide {
                    let left_w = (body_area.width * 30 / 100).clamp(24, 38);
                    let [files_area, diff_area] =
                        Layout::horizontal([Constraint::Length(left_w), Constraint::Min(20)])
                            .areas(body_area);
                    self.draw_files(f, files_area, &r.files, t, g, ascii);
                    self.draw_diff(f, diff_area, &r.files[self.file_index], t, g, ascii);
                } else if self.focus_files {
                    self.draw_files(f, body_area, &r.files, t, g, ascii);
                } else {
                    self.draw_diff(f, body_area, &r.files[self.file_index], t, g, ascii);
                }
            }
        }

        if let Some(draft) = &self.composing {
            self.draw_composer(f, compose_area, draft, t, g);
        }
        if let Some(status) = &self.status {
            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(status.as_str(), t.warn),
                ])),
                status_area,
            );
        }

        let footer = if self.composing.is_some() {
            " Enter save comment · Shift-Enter newline · Esc cancel".to_owned()
        } else {
            let navigation = if self.focus_files {
                "↑↓/jk select file · Tab focus diff"
            } else {
                "↑↓/jk scroll diff · Tab focus files"
            };
            format!(
                " {navigation} · n/p hunk · x reject hunk · X revert file · c comment · e/d edit/del · S send review · s scope · t tour · Esc close"
            )
        };
        f.render_widget(
            Paragraph::new(Line::styled(
                crate::ui::truncate(&footer, usize::from(footer_area.width)),
                t.dim,
            )),
            footer_area,
        );
    }

    fn draw_files(
        &self,
        f: &mut Frame<'_>,
        area: Rect,
        files: &[NetFileDiff],
        t: &Theme,
        g: &Glyphs,
        ascii: bool,
    ) {
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(if self.focus_files { t.accent } else { t.border })
            .title(Line::from(Span::styled(
                " Files ",
                if self.focus_files { t.accent } else { t.dim },
            )));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let check = if ascii { "[x]" } else { "✓" };
        let empty_check = if ascii { "[ ]" } else { " " };
        let visible = usize::from(inner.height).max(1);
        let start = self
            .file_scroll
            .get()
            .clamp(self.file_index.saturating_sub(visible - 1), self.file_index)
            .min(files.len().saturating_sub(visible));
        self.file_scroll.set(start);
        let lines: Vec<Line<'_>> = files
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
            .map(|(i, file)| {
                let selected = i == self.file_index;
                let reviewed = self.reviewed.contains(&file.path);
                let comments = self.comments.iter().filter(|c| c.path == file.path).count();
                let status_style = match file.status {
                    FileChangeStatus::Created => t.ok,
                    FileChangeStatus::Deleted => t.error,
                    FileChangeStatus::Modified => t.accent,
                };
                let mut suffix = format!(" +{} -{}", file.adds, file.dels);
                if comments > 0 {
                    suffix.push_str(&format!(" [{comments}]"));
                }
                if file.externally_modified {
                    suffix.push_str(" !");
                }
                let max_name =
                    usize::from(inner.width).saturating_sub(suffix.width() + check.width() + 5);
                let name = tail_truncate(&file.path, max_name.max(6));
                let row_style = if selected {
                    Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
                } else {
                    Style::new()
                };
                let mut spans = vec![
                    Span::styled(if selected { ">" } else { " " }, row_style),
                    Span::styled(
                        format!("{} ", if reviewed { check } else { empty_check }),
                        if reviewed { t.ok } else { t.dim },
                    ),
                    Span::styled(format!("{} ", file.status.badge()), status_style),
                    Span::styled(name, row_style),
                    Span::styled(suffix, t.dim),
                ];
                if selected {
                    for s in &mut spans {
                        s.style = s.style.add_modifier(Modifier::REVERSED);
                    }
                }
                Line::from(spans)
            })
            .collect();
        f.render_widget(Paragraph::new(lines), inner);
    }

    fn draw_diff(
        &self,
        f: &mut Frame<'_>,
        area: Rect,
        file: &NetFileDiff,
        t: &Theme,
        g: &Glyphs,
        ascii: bool,
    ) {
        let ext = if file.externally_modified {
            " · modified on disk!"
        } else {
            ""
        };
        let title = format!(" {} (+{} -{}{ext}) ", file.path, file.adds, file.dels);
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(if !self.focus_files {
                t.accent
            } else {
                t.border
            })
            .title(Line::from(Span::styled(
                crate::ui::truncate(&title, usize::from(area.width).saturating_sub(2)),
                if !self.focus_files { t.accent } else { t.dim },
            )));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let vis = usize::from(inner.height).max(1);
        self.visible_rows.set(vis);
        self.ensure_cursor_visible();
        let start = self.scroll.get();
        let rows = self.build_rows(file);
        let max_w = usize::from(inner.width);
        let comment_tag = if ascii { "NOTE" } else { "💬" };

        let rendered: Vec<Line<'_>> = rows
            .iter()
            .enumerate()
            .skip(start)
            .take(vis)
            .map(|(idx, row)| {
                let selected = !self.focus_files && idx == self.row_cursor;
                let mut line = match row {
                    DiffRow::Notice(msg) => Line::from(vec![
                        Span::raw(" "),
                        Span::styled(crate::ui::truncate(msg, max_w.saturating_sub(1)), t.warn),
                    ]),
                    DiffRow::HunkHeader { header, .. } => Line::from(vec![Span::styled(
                        crate::ui::truncate(&format!(" {header}  [x reject · c comment]"), max_w),
                        t.accent.add_modifier(Modifier::BOLD),
                    )]),
                    DiffRow::CodeLine { hunk_idx, line_idx } => {
                        let dl = &file.hunks[*hunk_idx].lines[*line_idx];
                        let old_s = dl
                            .old_line
                            .map_or_else(|| "    ".into(), |n| format!("{n:>4}"));
                        let new_s = dl
                            .new_line
                            .map_or_else(|| "    ".into(), |n| format!("{n:>4}"));
                        let (sign, style) = match dl.kind {
                            DiffLineKind::Add => ("+", t.ok),
                            DiffLineKind::Remove => ("-", t.error),
                            DiffLineKind::Context => (" ", t.dim),
                        };
                        let text_w = max_w.saturating_sub(13);
                        let body = dl.text.replace('\t', "    ");
                        let body = if dl.no_newline {
                            format!("{body} [no newline]")
                        } else {
                            body
                        };
                        Line::from(vec![
                            Span::styled(format!(" {old_s} {new_s} "), t.dim),
                            Span::styled(format!("{sign} "), style),
                            Span::styled(crate::ui::truncate(&body, text_w), style),
                        ])
                    }
                    DiffRow::Comment { comment_id, .. } => {
                        let body = self
                            .comments
                            .iter()
                            .find(|c| c.id == *comment_id)
                            .map(|c| {
                                format!(
                                    "   {comment_tag} {}: {}",
                                    c.line_label,
                                    c.body.replace('\n', " ")
                                )
                            })
                            .unwrap_or_default();
                        Line::from(Span::styled(crate::ui::truncate(&body, max_w), t.warn))
                    }
                };
                if selected {
                    for s in &mut line.spans {
                        s.style = s.style.add_modifier(Modifier::REVERSED);
                    }
                }
                line
            })
            .collect();

        f.render_widget(Paragraph::new(rendered), inner);
    }

    fn draw_composer(
        &self,
        f: &mut Frame<'_>,
        area: Rect,
        draft: &CommentDraft,
        t: &Theme,
        g: &Glyphs,
    ) {
        let title = if draft.editing_id.is_some() {
            format!(" Edit comment on {}:{} ", draft.path, draft.line_label)
        } else {
            format!(" Comment on {}:{} ", draft.path, draft.line_label)
        };
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(t.warn)
            .title(Line::from(Span::styled(title, t.warn)));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let mut lines = Vec::new();
        if !draft.snippet.is_empty() && inner.height >= 2 {
            lines.push(Line::styled(
                format!(
                    "  {}",
                    crate::ui::truncate(&draft.snippet, usize::from(inner.width).saturating_sub(2))
                ),
                t.dim,
            ));
        }
        let text_w = usize::from(inner.width).saturating_sub(2).max(1);
        let layout = draft.input.layout(text_w);
        let avail = usize::from(inner.height).saturating_sub(lines.len()).max(1);
        let (cur_row, cur_col) = layout.cursor;
        let first = cur_row.saturating_sub(avail - 1);
        for (i, row) in layout.rows.into_iter().enumerate().skip(first).take(avail) {
            let lead = if i == 0 { "> " } else { "  " };
            lines.push(Line::from(vec![Span::styled(lead, t.warn), Span::raw(row)]));
        }
        f.render_widget(Paragraph::new(lines), inner);
        let offset_y = u16::from(!draft.snippet.is_empty() && inner.height >= 2);
        let x = inner.x + 2 + u16::try_from(cur_col).unwrap_or(0);
        let y = inner.y + offset_y + u16::try_from(cur_row - first).unwrap_or(0);
        f.set_cursor_position((
            x.min(inner.right().saturating_sub(1)),
            y.min(inner.bottom().saturating_sub(1)),
        ));
    }
}

fn code_line_label(line: &quack_protocol::DiffLine) -> String {
    match (line.new_line, line.old_line) {
        (Some(n), _) => format!("L{n}"),
        (None, Some(o)) => format!("old L{o}"),
        (None, None) => "line".into(),
    }
}

fn hunk_line_label(hunk: &DiffHunk) -> String {
    if hunk.new_count == 0 {
        format!("old L{}", hunk.old_start)
    } else if hunk.new_count == 1 {
        format!("L{}", hunk.new_start)
    } else {
        format!(
            "L{}-L{}",
            hunk.new_start,
            hunk.new_start + hunk.new_count - 1
        )
    }
}

fn tail_truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_owned();
    }
    if max <= 1 {
        return "…".into();
    }
    let tail: String = s
        .chars()
        .rev()
        .take(max - 1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("…{tail}")
}

/// Format pinned inline review comments into one structured follow-up prompt.
pub(crate) fn format_review_prompt(comments: &[ReviewComment]) -> String {
    let mut out = String::from("Please address these review comments on the current changes:\n");
    for c in comments {
        if c.snippet.is_empty() {
            out.push_str(&format!("\n- `{}:{}`:\n", c.path, c.line_label));
        } else {
            out.push_str(&format!(
                "\n- `{}:{}` (`{}`):\n",
                c.path,
                c.line_label,
                c.snippet.replace('`', "'")
            ));
        }
        for line in c.body.lines() {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
