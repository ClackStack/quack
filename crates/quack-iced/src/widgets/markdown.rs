//! Incremental streaming Markdown widget adapted from `hecrj/icebreaker`.
//!
//! Uses Bitter serif for prose, Spline Sans Mono for inline and fenced code,
//! Field Guide terminal styling for fenced blocks, and a hover-revealed Copy
//! action over every code block.

use iced::border::Radius;
use iced::widget::{
    button, column, container, hover, markdown, rich_text, right, row, scrollable, space, text,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Padding, Theme};

use crate::assets::fonts;
use crate::icons;
use crate::theme::Tokens;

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

    pub fn view<'a>(&'a self, theme: &Theme) -> Element<'a, Interaction> {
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
        let mut settings = markdown::Settings::with_text_size(15, style);
        settings.h1_size = 22.0.into();
        settings.h2_size = 19.0.into();
        settings.h3_size = 16.5.into();
        settings.h4_size = 15.0.into();
        settings.code_size = 13.0.into();
        settings.spacing = 10.0.into();

        markdown::view_with(
            self.content.items(),
            settings,
            &FieldGuideViewer { tokens: t },
        )
    }
}

#[derive(Debug, Clone)]
pub enum Interaction {
    OpenLink(markdown::Uri),
    CopyCode(String),
}

struct FieldGuideViewer {
    tokens: Tokens,
}

impl<'a> markdown::Viewer<'a, Interaction> for FieldGuideViewer {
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

        let code_lines = column(lines.iter().map(|line| {
            rich_text(line.spans(settings.style))
                .on_link_click(Self::on_link_click)
                .font(fonts::MONO)
                .size(settings.code_size)
                .color(t.term_text)
                .into()
        }))
        .spacing(2);

        let body = scrollable(container(code_lines).padding([10, 12])).direction(
            scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(5).scroller_width(5),
            ),
        );

        let header = language.filter(|l| !l.trim().is_empty()).map(|lang| {
            container(
                row![
                    text(lang).font(fonts::MONO).size(11).color(t.term_dim),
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
                    .size(11)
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
