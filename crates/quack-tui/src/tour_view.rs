//! Full-screen Guided Walkthrough overlay (`/tour`).
//!
//! Walks the user through the net changes in logical reading order (*Cause -> Fix ->
//! Edge case -> Test*), showing verified diff excerpts from disk and letting the user
//! ask questions anchored to any step (`a`) or jump straight into `/diff` (`d`).

use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use quack_protocol::{DiffLineKind, DiffScope, TourReport, TourRole, TourStatus, TourStep};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::highlight::Highlights;
use crate::input::Input;
use crate::theme::{Glyphs, Theme};

#[derive(Debug)]
struct AskDraft {
    file: String,
    lines: String,
    title: String,
    input: Input,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TourAction {
    None,
    Close {
        cancel_running: bool,
    },
    Start {
        scope: DiffScope,
        regenerate: bool,
    },
    OpenInDiff {
        scope: DiffScope,
        file: String,
        line: Option<usize>,
    },
    AskAboutStep {
        prompt: String,
    },
}

#[derive(Debug)]
pub(crate) struct TourView {
    pub scope: DiffScope,
    pub report: Option<TourReport>,
    pub step_index: usize,
    scroll: Cell<usize>,
    max_scroll: Cell<usize>,
    visible_rows: Cell<usize>,
    asking: Option<AskDraft>,
}

impl TourView {
    pub fn open(scope: DiffScope) -> Self {
        Self {
            scope,
            report: None,
            step_index: 0,
            scroll: Cell::new(0),
            max_scroll: Cell::new(0),
            visible_rows: Cell::new(16),
            asking: None,
        }
    }

    pub fn set_report(&mut self, report: TourReport) {
        self.scope = report.scope;
        let len = report.steps.len();
        self.report = Some(report);
        if len == 0 {
            self.step_index = 0;
        } else {
            self.step_index = self.step_index.min(len - 1);
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(ask) = &mut self.asking {
            ask.input.insert_str(text);
        }
    }

    pub fn is_generating(&self) -> bool {
        self.report
            .as_ref()
            .is_none_or(|r| matches!(r.status, TourStatus::Generating))
    }

    fn current_step(&self) -> Option<&TourStep> {
        self.report.as_ref()?.steps.get(self.step_index)
    }

    pub fn on_key(&mut self, key: KeyEvent) -> TourAction {
        if self.asking.is_some() {
            return self.on_ask_key(key);
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => TourAction::Close {
                cancel_running: self.is_generating(),
            },
            KeyCode::Right | KeyCode::Char('n') | KeyCode::Char('l') => {
                self.step_by(1);
                TourAction::None
            }
            KeyCode::Left | KeyCode::Char('p') | KeyCode::Char('h') => {
                self.step_by(-1);
                TourAction::None
            }
            KeyCode::Char(c @ '1'..='9') => {
                let target = (c as usize) - ('1' as usize);
                if let Some(r) = &self.report
                    && target < r.steps.len()
                {
                    self.step_index = target;
                    self.scroll.set(0);
                }
                TourAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll_by(1);
                TourAction::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll_by(-1);
                TourAction::None
            }
            KeyCode::PageDown => {
                let page =
                    isize::try_from(self.visible_rows.get().saturating_sub(2).max(1)).unwrap_or(10);
                self.scroll_by(page);
                TourAction::None
            }
            KeyCode::PageUp => {
                let page =
                    isize::try_from(self.visible_rows.get().saturating_sub(2).max(1)).unwrap_or(10);
                self.scroll_by(-page);
                TourAction::None
            }
            KeyCode::Char('s') => {
                let next = self.scope.toggle();
                self.scope = next;
                self.report = None;
                self.step_index = 0;
                self.scroll.set(0);
                TourAction::Start {
                    scope: next,
                    regenerate: false,
                }
            }
            KeyCode::Char('r') => {
                self.report = None;
                self.step_index = 0;
                self.scroll.set(0);
                TourAction::Start {
                    scope: self.scope,
                    regenerate: true,
                }
            }
            KeyCode::Char('d') => {
                let Some(step) = self.current_step() else {
                    return TourAction::None;
                };
                if step.file.is_empty() {
                    return TourAction::None;
                }
                TourAction::OpenInDiff {
                    scope: self.scope,
                    file: step.file.clone(),
                    line: step.start_line,
                }
            }
            KeyCode::Char('a') => {
                if let Some(step) = self.current_step() {
                    self.asking = Some(AskDraft {
                        file: step.file.clone(),
                        lines: step_line_label(step),
                        title: step.title.clone(),
                        input: Input::default(),
                    });
                }
                TourAction::None
            }
            _ => TourAction::None,
        }
    }

    fn on_ask_key(&mut self, key: KeyEvent) -> TourAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let Some(ask) = &mut self.asking else {
            return TourAction::None;
        };
        match key.code {
            KeyCode::Esc => {
                self.asking = None;
                TourAction::None
            }
            KeyCode::Enter
                if key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
            {
                ask.input.insert('\n');
                TourAction::None
            }
            KeyCode::Char('j') if ctrl => {
                ask.input.insert('\n');
                TourAction::None
            }
            KeyCode::Enter => {
                let question = ask.input.text().trim().to_owned();
                if question.is_empty() {
                    self.asking = None;
                    return TourAction::None;
                }
                let finished = self.asking.take().expect("asking");
                let prompt = format_step_question(
                    &finished.file,
                    &finished.lines,
                    &finished.title,
                    &question,
                );
                TourAction::AskAboutStep { prompt }
            }
            KeyCode::Backspace => {
                ask.input.backspace();
                TourAction::None
            }
            KeyCode::Delete => {
                ask.input.delete();
                TourAction::None
            }
            KeyCode::Left => {
                ask.input.left();
                TourAction::None
            }
            KeyCode::Right => {
                ask.input.right();
                TourAction::None
            }
            KeyCode::Home => {
                ask.input.home();
                TourAction::None
            }
            KeyCode::End => {
                ask.input.end();
                TourAction::None
            }
            KeyCode::Char('a') if ctrl => {
                ask.input.home();
                TourAction::None
            }
            KeyCode::Char('e') if ctrl => {
                ask.input.end();
                TourAction::None
            }
            KeyCode::Char('u') if ctrl => {
                ask.input.clear();
                TourAction::None
            }
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                ask.input.insert(c);
                TourAction::None
            }
            _ => TourAction::None,
        }
    }

    fn step_by(&mut self, delta: isize) {
        let len = self.report.as_ref().map_or(0, |r| r.steps.len());
        if len == 0 {
            return;
        }
        let next = self.step_index.saturating_add_signed(delta).min(len - 1);
        if next != self.step_index {
            self.step_index = next;
            self.scroll.set(0);
        }
    }

    fn scroll_by(&self, delta: isize) {
        let cur = self.scroll.get();
        let next = cur.saturating_add_signed(delta).min(self.max_scroll.get());
        self.scroll.set(next);
    }

    pub fn draw(
        &self,
        f: &mut Frame<'_>,
        t: &Theme,
        g: &Glyphs,
        ascii: bool,
        spinner: &str,
        highlights: &Highlights,
    ) {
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

        let step_badge = match &self.report {
            Some(r) if !r.steps.is_empty() => {
                format!(" · Step {} of {}", self.step_index + 1, r.steps.len())
            }
            _ => String::new(),
        };
        let title = format!(" Guided Walkthrough ({}{step_badge}) ", self.scope.label());
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(t.accent)
            .title(Line::from(Span::styled(title, t.accent)));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let summary_rows = match &self.report {
            Some(r) if !r.summary.is_empty() || !r.steps.is_empty() => 3,
            _ => 1,
        };
        let ask_rows = if self.asking.is_some() { 4 } else { 0 };
        let [top_area, body_area, ask_area, footer_area] = Layout::vertical([
            Constraint::Length(summary_rows),
            Constraint::Min(4),
            Constraint::Length(ask_rows),
            Constraint::Length(1),
        ])
        .areas(inner);

        self.draw_header(f, top_area, t, ascii, spinner);

        match &self.report {
            None => {
                f.render_widget(
                    Paragraph::new(Line::styled(
                        format!(
                            " {spinner} Preparing walkthrough of {} changes…",
                            self.scope.label()
                        ),
                        t.accent,
                    )),
                    body_area,
                );
            }
            Some(r) => match &r.status {
                TourStatus::Error { message } => {
                    f.render_widget(
                        Paragraph::new(vec![
                            Line::raw(""),
                            Line::from(vec![
                                Span::raw(" "),
                                Span::styled(message.as_str(), t.warn),
                            ]),
                            Line::styled(
                                format!(
                                    " Press s to switch to {}, r to retry, or Esc to close.",
                                    self.scope.toggle().label()
                                ),
                                t.dim,
                            ),
                        ]),
                        body_area,
                    );
                }
                TourStatus::Generating if r.steps.is_empty() => {
                    f.render_widget(
                        Paragraph::new(Line::styled(
                            format!(" {spinner} Walking through the net diff…"),
                            t.accent,
                        )),
                        body_area,
                    );
                }
                TourStatus::Generating | TourStatus::Ready => {
                    let wide = body_area.width >= 88;
                    if wide {
                        let rail_w = (body_area.width * 32 / 100).clamp(24, 38);
                        let [rail_area, stage_area] =
                            Layout::horizontal([Constraint::Length(rail_w), Constraint::Min(24)])
                                .areas(body_area);
                        self.draw_step_rail(f, rail_area, &r.steps, t, g);
                        if let Some(step) = r.steps.get(self.step_index) {
                            self.draw_step_stage(f, stage_area, step, t, g, ascii, highlights);
                        }
                    } else if let Some(step) = r.steps.get(self.step_index) {
                        self.draw_step_stage(f, body_area, step, t, g, ascii, highlights);
                    }
                }
            },
        }

        if let Some(ask) = &self.asking {
            self.draw_ask_box(f, ask_area, ask, t, g);
        }

        let footer = if self.asking.is_some() {
            " Enter ask in conversation · Shift-Enter newline · Esc cancel"
        } else {
            " ←/→ or n/p step · 1-9 jump · ↑↓/jk scroll · a ask about step · d open in diff · s scope · r regenerate · Esc close"
        };
        f.render_widget(
            Paragraph::new(Line::styled(
                crate::ui::truncate(footer, usize::from(footer_area.width)),
                t.dim,
            )),
            footer_area,
        );
    }

    fn draw_header(&self, f: &mut Frame<'_>, area: Rect, t: &Theme, ascii: bool, spinner: &str) {
        let mut lines = Vec::new();
        let max_w = usize::from(area.width).saturating_sub(2);
        if let Some(r) = &self.report {
            let status_prefix = if matches!(r.status, TourStatus::Generating) {
                format!("{spinner} ")
            } else {
                String::new()
            };
            if !r.summary.is_empty() {
                lines.push(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(status_prefix, t.accent),
                    Span::styled(crate::ui::truncate(&r.summary, max_w), t.user),
                ]));
            }
            if !r.steps.is_empty() {
                lines.push(step_river_line(
                    self.step_index + 1,
                    r.steps.len(),
                    max_w,
                    t,
                    ascii,
                ));
            }
        }
        f.render_widget(Paragraph::new(lines), area);
    }

    fn draw_step_rail(
        &self,
        f: &mut Frame<'_>,
        area: Rect,
        steps: &[TourStep],
        t: &Theme,
        g: &Glyphs,
    ) {
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(t.border)
            .title(Line::from(Span::styled(" Steps ", t.dim)));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let max_w = usize::from(inner.width);
        let mut lines = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            let selected = i == self.step_index;
            let role_style = role_style(step.role, t);
            let num = format!("{}. ", step.index);
            let role = format!("[{}] ", step.role.label());
            let title_w = max_w.saturating_sub(num.width() + role.width() + 2);
            let mut spans = vec![
                Span::styled(if selected { ">" } else { " " }, role_style),
                Span::styled(num, t.dim),
                Span::styled(role, role_style),
                Span::raw(crate::ui::truncate(&step.title, title_w)),
            ];
            if selected {
                for s in &mut spans {
                    s.style = s.style.add_modifier(Modifier::BOLD | Modifier::REVERSED);
                }
            }
            lines.push(Line::from(spans));
            if !step.file.is_empty() {
                let loc = format!("   {}", step_location(step));
                lines.push(Line::styled(crate::ui::truncate(&loc, max_w), t.dim));
            }
        }
        f.render_widget(Paragraph::new(lines), inner);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_step_stage(
        &self,
        f: &mut Frame<'_>,
        area: Rect,
        step: &TourStep,
        t: &Theme,
        g: &Glyphs,
        ascii: bool,
        highlights: &Highlights,
    ) {
        let loc = step_location(step);
        let title = if loc.is_empty() {
            format!(" {} · {} ", step.role.label(), step.title)
        } else {
            format!(" {} · {} ({loc}) ", step.role.label(), step.title)
        };
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(t.accent)
            .title(Line::from(Span::styled(
                crate::ui::truncate(&title, usize::from(area.width).saturating_sub(2)),
                role_style(step.role, t).add_modifier(Modifier::BOLD),
            )));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let body_w = usize::from(inner.width).saturating_sub(2).max(16);
        let mut rows: Vec<Line<'static>> = Vec::new();
        for md_row in crate::markdown::render(&step.explanation, body_w, t, ascii, Some(highlights))
        {
            let mut spans = vec![Span::raw(" ")];
            spans.extend(md_row);
            rows.push(Line::from(spans));
        }

        if !step.excerpt.is_empty() {
            rows.push(Line::raw(""));
            let rule_label = if loc.is_empty() {
                " Verified diff ".to_owned()
            } else {
                format!(" Verified diff · {loc} ")
            };
            rows.push(Line::styled(
                format!(" {} {}", g.rule.repeat(2), rule_label),
                t.accent,
            ));
            let code_w = usize::from(inner.width).saturating_sub(14);
            for dl in &step.excerpt {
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
                let text = dl.text.replace('\t', "    ");
                rows.push(Line::from(vec![
                    Span::styled(format!(" {old_s} {new_s} "), t.dim),
                    Span::styled(format!("{sign} "), style),
                    Span::styled(crate::ui::truncate(&text, code_w), style),
                ]));
            }
        }

        let vis = usize::from(inner.height).max(1);
        self.visible_rows.set(vis);
        let max_s = rows.len().saturating_sub(vis);
        self.max_scroll.set(max_s);
        let start = self.scroll.get().min(max_s);
        self.scroll.set(start);

        let slice: Vec<Line<'static>> = rows.into_iter().skip(start).take(vis).collect();
        f.render_widget(Paragraph::new(slice), inner);
    }

    fn draw_ask_box(&self, f: &mut Frame<'_>, area: Rect, ask: &AskDraft, t: &Theme, g: &Glyphs) {
        let loc = if ask.file.is_empty() {
            ask.title.clone()
        } else if ask.lines.is_empty() {
            ask.file.clone()
        } else {
            format!("{}:{}", ask.file, ask.lines)
        };
        let block = Block::bordered()
            .border_set(g.border)
            .border_style(t.warn)
            .title(Line::from(Span::styled(
                format!(" Ask about {loc} "),
                t.warn,
            )));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let text_w = usize::from(inner.width).saturating_sub(2).max(1);
        let layout = ask.input.layout(text_w);
        let avail = usize::from(inner.height).max(1);
        let (cur_row, cur_col) = layout.cursor;
        let first = cur_row.saturating_sub(avail - 1);
        let lines: Vec<Line<'_>> = layout
            .rows
            .into_iter()
            .enumerate()
            .skip(first)
            .take(avail)
            .map(|(i, row)| {
                let lead = if i == 0 { "? " } else { "  " };
                Line::from(vec![Span::styled(lead, t.warn), Span::raw(row)])
            })
            .collect();
        f.render_widget(Paragraph::new(lines), inner);
        let x = inner.x + 2 + u16::try_from(cur_col).unwrap_or(0);
        let y = inner.y + u16::try_from(cur_row - first).unwrap_or(0);
        f.set_cursor_position((
            x.min(inner.right().saturating_sub(1)),
            y.min(inner.bottom().saturating_sub(1)),
        ));
    }
}

fn role_style(role: TourRole, t: &Theme) -> Style {
    match role {
        TourRole::Cause => t.error,
        TourRole::Fix => t.ok,
        TourRole::EdgeCase => t.warn,
        TourRole::Test => t.accent,
        TourRole::Cleanup | TourRole::Overview => t.magenta,
    }
}

fn step_river_line(
    current: usize,
    total: usize,
    width: usize,
    t: &Theme,
    ascii: bool,
) -> Line<'static> {
    let duck = if ascii { ">" } else { "_(•)>" };
    let wake_ch = if ascii { '=' } else { '≈' };
    let water_ch = if ascii { '-' } else { '─' };
    let label = format!(" {current}/{total} ");
    let track_w = width
        .saturating_sub(label.width() + duck.width() + 2)
        .min(40);
    if track_w < 4 {
        return Line::from(vec![Span::styled(label, t.dim)]);
    }
    let pos = if total <= 1 {
        track_w
    } else {
        ((current - 1) * track_w) / (total - 1)
    };
    let left: String = std::iter::repeat_n(wake_ch, pos).collect();
    let right: String = std::iter::repeat_n(water_ch, track_w.saturating_sub(pos)).collect();
    let (body_style, _) = t.duck();
    Line::from(vec![
        Span::raw(" "),
        Span::styled(left, t.accent),
        Span::styled(duck.to_owned(), body_style),
        Span::styled(right, t.dim),
        Span::styled(label, t.dim),
    ])
}

pub(crate) fn step_line_label(step: &TourStep) -> String {
    match (step.start_line, step.end_line) {
        (Some(s), Some(e)) if e > s => format!("L{s}-L{e}"),
        (Some(s), _) => format!("L{s}"),
        _ => String::new(),
    }
}

pub(crate) fn step_location(step: &TourStep) -> String {
    let lines = step_line_label(step);
    if step.file.is_empty() {
        String::new()
    } else if lines.is_empty() {
        step.file.clone()
    } else {
        format!("{}:{lines}", step.file)
    }
}

pub(crate) fn format_step_question(file: &str, lines: &str, title: &str, question: &str) -> String {
    let anchor = if file.is_empty() {
        format!("walkthrough step \"{title}\"")
    } else if lines.is_empty() {
        format!("`{file}` (walkthrough step \"{title}\")")
    } else {
        format!("`{file}:{lines}` (walkthrough step \"{title}\")")
    };
    format!("Question about {anchor}:\n\n{question}")
}
