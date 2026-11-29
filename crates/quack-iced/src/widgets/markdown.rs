//! Incremental streaming Markdown widget adapted from `hecrj/icebreaker`,
//! with tree-sitter syntax highlighting backed by `quack-core`'s built-in grammars.
//!
//! Uses Bitter serif for prose, Spline Sans Mono for inline and fenced code,
//! Field Guide terminal styling and `.code` token colors (`app.css`) for fenced
//! blocks, and a hover-revealed Copy action over every code block.
//!
//! Rendering (`view`) never invokes tree-sitter: it only reads from
//! [`CodeHighlights`], which highlights small warm blocks on content updates and
//! offloads cold grammar compilation or large blocks to `spawn_blocking`.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use iced::border::Radius;
use iced::widget::{
    button, column, container, hover, markdown, rich_text, right, row, scrollable, space, span,
    text,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Padding, Theme, color};
use quack_core::grammar::{Grammars, Highlighted, language_for_tag};

use crate::assets::fonts;
use crate::icons;
use crate::theme::Tokens;

/// Small blocks whose grammar is already compiled are highlighted inline on update.
const INLINE_MAX: usize = 8 * 1024;
/// Very large fenced blocks stay plain to keep layout responsive.
const HIGHLIGHT_MAX: usize = 256 * 1024;
/// Bounded number of highlighted code blocks kept in memory.
const CACHE_KEEP: usize = 512;

/// One line of highlighted slices as `(byte_range_in_code, highlight_kind)`.
pub type HighlightedLine = Vec<(Range<usize>, Option<&'static str>)>;

/// Pre-split highlighted lines for a single code block.
pub type HighlightedLines = Arc<[HighlightedLine]>;

/// Background tree-sitter highlighting work item returned by [`CodeHighlights::scan_markdown`].
#[derive(Debug, Clone)]
pub struct HighlightJob {
    pub key: u64,
    pub lang: &'static str,
    pub code: String,
}

/// Bounded syntax-highlight cache for Markdown fenced code blocks.
///
/// Reuses `quack_core::grammar::Grammars::builtin()` (the same tree-sitter
/// grammars compiled for the engine's `index` tool and `quack-gui`), avoiding
/// duplicate TextMate/syntect grammars in the binary.
#[derive(Debug)]
pub struct CodeHighlights {
    grammars: Arc<Grammars>,
    ready: HashMap<u64, HighlightedLines>,
    pending: HashSet<u64>,
}

impl Default for CodeHighlights {
    fn default() -> Self {
        Self::new()
    }
}

impl CodeHighlights {
    pub fn new() -> Self {
        Self {
            grammars: Grammars::builtin(),
            ready: HashMap::new(),
            pending: HashSet::new(),
        }
    }

    pub fn grammars(&self) -> Arc<Grammars> {
        Arc::clone(&self.grammars)
    }

    /// Look up cached highlighted lines for a fenced code block (O(1), safe in `view`).
    pub fn get(&self, tag: &str, code: &str) -> Option<&HighlightedLines> {
        let lang = canonical_lang(tag)?;
        self.ready.get(&highlight_key(lang, code))
    }

    /// Scan `md` for fenced code blocks that need highlighting.
    ///
    /// Small blocks whose language queries are already compiled are highlighted
    /// immediately; cold grammars and large blocks are returned as [`HighlightJob`]s
    /// for execution on `tokio::task::spawn_blocking`.
    pub fn scan_markdown(&mut self, md: &Markdown, streaming: bool) -> Vec<HighlightJob> {
        if !Grammars::compiled_in() {
            return Vec::new();
        }
        let mut jobs = Vec::new();
        let items = md.content.items();
        for (idx, item) in items.iter().enumerate() {
            let is_trailing_stream = streaming && idx + 1 == items.len();
            self.scan_item(item, is_trailing_stream, &mut jobs);
        }
        jobs
    }

    fn scan_item(
        &mut self,
        item: &markdown::Item,
        is_trailing_stream: bool,
        jobs: &mut Vec<HighlightJob>,
    ) {
        match item {
            markdown::Item::CodeBlock {
                language: Some(tag),
                code,
                ..
            } => {
                self.scan_code_block(tag, code, is_trailing_stream, jobs);
            }
            markdown::Item::Quote(inner) => {
                for (i, child) in inner.iter().enumerate() {
                    let child_trailing = is_trailing_stream && i + 1 == inner.len();
                    self.scan_item(child, child_trailing, jobs);
                }
            }
            markdown::Item::List { bullets, .. } => {
                for (bi, bullet) in bullets.iter().enumerate() {
                    let (markdown::Bullet::Point { items } | markdown::Bullet::Task { items, .. }) =
                        bullet;
                    for (ii, child) in items.iter().enumerate() {
                        let child_trailing =
                            is_trailing_stream && bi + 1 == bullets.len() && ii + 1 == items.len();
                        self.scan_item(child, child_trailing, jobs);
                    }
                }
            }
            _ => {}
        }
    }

    fn scan_code_block(
        &mut self,
        tag: &str,
        code: &str,
        is_trailing_stream: bool,
        jobs: &mut Vec<HighlightJob>,
    ) {
        let Some(lang) = canonical_lang(tag) else {
            return;
        };
        if code.is_empty() || code.len() > HIGHLIGHT_MAX {
            return;
        }
        let key = highlight_key(lang, code);
        if self.ready.contains_key(&key) || self.pending.contains(&key) {
            return;
        }
        if self.ready.len() >= CACHE_KEEP {
            self.ready.clear();
        }
        if self.grammars.highlight_ready(lang) && code.len() <= INLINE_MAX {
            if let Some(lines) = highlight_to_lines(&self.grammars, lang, code) {
                self.ready.insert(key, lines);
            }
        } else if !is_trailing_stream || !self.grammars.highlight_ready(lang) {
            self.pending.insert(key);
            jobs.push(HighlightJob {
                key,
                lang,
                code: code.to_owned(),
            });
        }
    }

    /// Store the result of a background [`HighlightJob`].
    pub fn finish(&mut self, key: u64, lines: Option<HighlightedLines>) {
        self.pending.remove(&key);
        if let Some(lines) = lines {
            if self.ready.len() >= CACHE_KEEP {
                self.ready.clear();
            }
            self.ready.insert(key, lines);
        }
    }
}

/// Resolve a Markdown fence info string (e.g. `"rust,no_run"` or `"ts title=foo"`)
/// to its canonical built-in tree-sitter language name.
pub fn canonical_lang(tag: &str) -> Option<&'static str> {
    let primary = tag.trim().split([',', ' ', '\t']).next()?;
    if primary.is_empty() {
        return None;
    }
    language_for_tag(primary)
}

/// Run tree-sitter highlighting and split byte ranges across lines.
pub fn highlight_to_lines(
    grammars: &Grammars,
    canonical_lang: &str,
    code: &str,
) -> Option<HighlightedLines> {
    if code.is_empty() || !Grammars::compiled_in() {
        return None;
    }
    let runs = grammars.highlight(canonical_lang, code)?;
    Some(split_runs_into_lines(code, &runs))
}

fn highlight_key(canonical_lang: &str, code: &str) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    (canonical_lang, code).hash(&mut h);
    h.finish()
}

fn split_runs_into_lines(code: &str, runs: &[Highlighted]) -> HighlightedLines {
    let mut lines: Vec<HighlightedLine> = vec![Vec::new()];
    for (range, kind) in runs {
        let Some(slice) = code.get(range.clone()) else {
            continue;
        };
        let mut offset = range.start;
        for part in slice.split('\n') {
            let part_end = offset + part.len();
            let clean_end = if part.ends_with('\r') {
                part_end.saturating_sub(1)
            } else {
                part_end
            };
            if clean_end > offset
                && let Some(line) = lines.last_mut()
            {
                line.push((offset..clean_end, *kind));
            }
            if part_end < range.end {
                lines.push(Vec::new());
                offset = part_end + 1;
            } else {
                offset = part_end;
            }
        }
    }
    if code.ends_with('\n') && lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    Arc::from(lines)
}

/// Field Guide `.code` plate token colors matching `crates/quack-gui/ui/src/app.css`.
fn token_color(kind: Option<&'static str>, fallback: Color) -> Color {
    match kind {
        Some("keyword" | "tag") => color!(0xedc65a),
        Some("operator") => color!(0xd99a52),
        Some("function" | "function.builtin" | "function.macro" | "constructor") => {
            color!(0x9cc4d6)
        }
        Some("string" | "string.special" | "escape") => color!(0xa9d186),
        Some("comment") => color!(0x8f8a76),
        Some("number" | "constant" | "constant.builtin" | "label") => color!(0xe3b283),
        Some("type" | "type.builtin" | "module" | "attribute") => color!(0xc8d7e0),
        Some("property" | "variable.builtin" | "variable.parameter" | "embedded") => {
            color!(0xe8e3d0)
        }
        Some("punctuation") => color!(0xa8a28d),
        _ => fallback,
    }
}

/// Parsed Markdown state that supports incremental appends during streaming.
#[derive(Debug, Default)]
pub struct Markdown {
    content: markdown::Content,
}

impl Markdown {
    pub fn parse(source: &str) -> Self {
        Self {
            content: markdown::Content::parse(source),
        }
    }

    pub fn push_str(&mut self, chunk: &str) {
        self.content.push_str(chunk);
    }

    pub fn view<'a>(
        &'a self,
        theme: &Theme,
        highlights: &'a CodeHighlights,
    ) -> Element<'a, Interaction> {
        let t = Tokens::from_theme(theme);
        let style = markdown::Style {
            font: fonts::PROSE,
            inline_code_highlight: markdown::Highlight {
                background: Background::Color(t.bg_soft),
                border: Border {
                    color: t.rule_soft,
                    width: 1.0,
                    radius: Radius::from(4.0),
                },
            },
            inline_code_padding: Padding::from([1, 4]),
            inline_code_color: t.sky_ink,
            inline_code_font: fonts::MONO,
            code_block_font: fonts::MONO,
            link_color: t.sky_ink,
        };
        let mut settings = markdown::Settings::with_text_size(16.5, style);
        settings.h1_size = 24.0.into();
        settings.h2_size = 21.0.into();
        settings.h3_size = 18.0.into();
        settings.h4_size = 16.5.into();
        settings.code_size = 14.5.into();
        settings.spacing = 11.0.into();

        markdown::view_with(
            self.content.items(),
            settings,
            &FieldGuideViewer {
                tokens: t,
                highlights,
            },
        )
    }
}

#[derive(Debug, Clone)]
pub enum Interaction {
    OpenLink(markdown::Uri),
    CopyCode(String),
}

struct FieldGuideViewer<'a> {
    tokens: Tokens,
    highlights: &'a CodeHighlights,
}

impl<'a> markdown::Viewer<'a, Interaction> for FieldGuideViewer<'a> {
    fn on_link_click(url: markdown::Uri) -> Interaction {
        Interaction::OpenLink(url)
    }

    fn code_block(
        &self,
        settings: markdown::Settings,
        language: Option<&'a str>,
        code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, Interaction> {
        let t = self.tokens;

        let code_lines =
            if let Some(hl_lines) = language.and_then(|tag| self.highlights.get(tag, code)) {
                column(hl_lines.iter().map(|line_runs| {
                    let spans: Vec<text::Span<'a, ()>> = if line_runs.is_empty() {
                        vec![span(" ").font(fonts::MONO)]
                    } else {
                        line_runs
                            .iter()
                            .filter_map(|(range, kind)| {
                                let slice = code.get(range.clone())?;
                                Some(
                                    span(slice)
                                        .font(fonts::MONO)
                                        .color(token_color(*kind, t.term_text)),
                                )
                            })
                            .collect()
                    };
                    rich_text(spans)
                        .font(fonts::MONO)
                        .size(settings.code_size)
                        .color(t.term_text)
                        .into()
                }))
                .spacing(2)
            } else {
                column(lines.iter().map(|line| {
                    rich_text(line.spans(settings.style))
                        .on_link_click(Self::on_link_click)
                        .font(fonts::MONO)
                        .size(settings.code_size)
                        .color(t.term_text)
                        .into()
                }))
                .spacing(2)
            };

        let body = scrollable(container(code_lines).padding([10, 12])).direction(
            scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(5).scroller_width(5),
            ),
        );

        let header = language.filter(|l| !l.trim().is_empty()).map(|lang| {
            container(
                row![
                    text(lang).font(fonts::MONO).size(12.5).color(t.term_dim),
                    space::horizontal(),
                ]
                .align_y(Alignment::Center),
            )
            .padding([5, 12])
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color {
                    a: 0.35,
                    ..Color::BLACK
                })),
                ..Default::default()
            })
        });

        let block_inner = match header {
            Some(head) => column![head, body],
            None => column![body],
        };

        let block = container(block_inner)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(t.term)),
                text_color: Some(t.term_text),
                border: Border {
                    color: Color { a: 0.32, ..t.rule },
                    width: 1.0,
                    radius: Radius::from(8.0),
                },
                ..Default::default()
            });

        let copy_btn = button(
            row![
                icons::copy(12.0, Some(t.cloth_ink)),
                text("Copy")
                    .font(fonts::UI_MEDIUM)
                    .size(12.5)
                    .color(t.cloth_ink),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([4, 8])
        .on_press_with(|| Interaction::CopyCode(code.to_owned()))
        .style(move |_theme: &Theme, status| {
            let bg = match status {
                button::Status::Hovered | button::Status::Pressed => t.cloth_card,
                _ => t.cloth_deep,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: t.cloth_ink,
                border: Border {
                    color: t.pond_border(),
                    width: 1.0,
                    radius: Radius::from(6.0),
                },
                ..Default::default()
            }
        });

        hover(block, right(container(copy_btn).padding(6)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_lang_parses_fence_info_strings() {
        assert_eq!(canonical_lang("rust"), Some("rust"));
        assert_eq!(canonical_lang("rs,no_run"), Some("rust"));
        assert_eq!(canonical_lang("  ts title=\"demo\" "), Some("typescript"));
        assert_eq!(canonical_lang(""), None);
        assert_eq!(canonical_lang("not-a-language"), None);
    }

    #[test]
    fn split_runs_handles_multiline_comments_crlf_and_blank_lines() {
        let code = "fn a() {}\r\n\r\n/* line 1\nline 2 */\n";
        let comment_start = code.find("/*").expect("comment start");
        let comment_end = code.find("*/").expect("comment end") + 2;
        let runs: Vec<Highlighted> = vec![
            (0..comment_start, None),
            (comment_start..comment_end, Some("comment")),
            (comment_end..code.len(), None),
        ];
        let lines = split_runs_into_lines(code, &runs);
        assert_eq!(lines.len(), 4);
        assert_eq!(&code[lines[0][0].0.clone()], "fn a() {}");
        assert!(lines[1].is_empty());
        assert_eq!(
            lines[2],
            vec![(comment_start..comment_start + 9, Some("comment"))]
        );
        assert_eq!(&code[lines[3][0].0.clone()], "line 2 */");
        assert_eq!(lines[3][0].1, Some("comment"));
    }

    #[test]
    fn highlights_rust_code_blocks_with_treesitter() {
        let code = "fn main() {\n    let s = \"café\"; // note\n}\n";
        let grammars = Grammars::builtin();
        let lines = highlight_to_lines(&grammars, "rust", code)
            .expect("rust grammar should be compiled in");
        assert_eq!(lines.len(), 3);
        let rejoined: Vec<String> = lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|(r, _)| &code[r.clone()])
                    .collect::<String>()
            })
            .collect();
        assert_eq!(
            rejoined,
            vec!["fn main() {", "    let s = \"café\"; // note", "}"]
        );
        assert!(
            lines[0]
                .iter()
                .any(|(r, k)| *k == Some("keyword") && &code[r.clone()] == "fn")
        );
        assert!(lines[1].iter().any(|(_, k)| *k == Some("comment")));
        assert!(lines[1].iter().any(|(_, k)| *k == Some("string")));
    }
}
