//! Reusable iced widgets and Field Guide visual primitives.
//!
//! Combines `hecrj/icebreaker` idioms (`tip`, hover copy actions, incremental
//! streaming markdown) with `quack-gui`'s Field Guide vocabulary (double rules,
//! circled field marks, canvas pond/river/gauge/sparkline instruments).

pub mod canvas;
pub mod markdown;

use iced::border::Radius;
use iced::widget::{button, column, container, rule, space, text, tooltip};
use iced::{Alignment, Background, Border, Color, Element, Fill, Theme};

use crate::assets::fonts;
use crate::icons;
use crate::theme::{self, Tokens};

pub use tooltip::Position as TipPosition;

/// Hover tooltip styled with Field Guide deep pond ink (adapted from `icebreaker`).
pub fn tip<'a, Message: 'a>(
    target: impl Into<Element<'a, Message>>,
    label: impl text::IntoFragment<'a>,
    position: TipPosition,
) -> Element<'a, Message> {
    tooltip(
        target,
        container(text(label).font(fonts::UI).size(13.5))
            .padding([5, 8])
            .style(theme::tooltip_box),
        position,
    )
    .gap(4)
    .into()
}

/// Compact hover-revealed copy button (adapted from `icebreaker`).
pub fn copy_button<'a, Message: Clone + 'a>(
    t: Tokens,
    on_press: impl Fn() -> Message + 'a,
) -> Element<'a, Message> {
    tip(
        button(icons::copy(13.0, Some(t.ink_2)))
            .padding([4, 6])
            .style(theme::btn_default)
            .on_press_with(on_press),
        "Copy",
        TipPosition::Bottom,
    )
}

/// The Double Rule Rule (`DESIGN.md`): two 1px horizontal hairlines separated
/// by a 1px gap marking the header base and composer head.
pub fn double_rule<'a, Message: 'a>(t: Tokens) -> Element<'a, Message> {
    let line = move |color: Color| {
        rule::horizontal(1).style(move |_theme: &Theme| rule::Style {
            color,
            radius: Radius::default(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
    };
    column![line(t.rule), space::vertical().height(1), line(t.rule_soft)]
        .width(Fill)
        .into()
}

/// A single 1px horizontal hairline in `--rule-soft`.
pub fn hairline<'a, Message: 'a>(color: Color) -> Element<'a, Message> {
    rule::horizontal(1)
        .style(move |_theme: &Theme| rule::Style {
            color,
            radius: Radius::default(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// A 1px vertical hairline (for user notes' vermilion left edge and field thoughts).
pub fn v_hairline<'a, Message: 'a>(color: Color) -> Element<'a, Message> {
    rule::vertical(1)
        .style(move |_theme: &Theme| rule::Style {
            color,
            radius: Radius::default(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// Small solid status indicator circle.
pub fn status_dot<'a, Message: 'a>(color: Color, size: f32) -> Element<'a, Message> {
    container(space::horizontal())
        .width(size)
        .height(size)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: Radius::from(999.0),
                ..Border::default()
            },
            ..Default::default()
        })
        .into()
}

/// Circled field mark (`17px` circle, `1.5px` ring, Archivo numeral or checkmark).
pub fn field_mark<'a, Message: 'a>(
    label: String,
    ring_color: Color,
    fill_color: Option<Color>,
    text_color: Color,
    size: f32,
) -> Element<'a, Message> {
    container(
        text(label)
            .font(fonts::UI_SEMIBOLD)
            .size((size * 0.58).round())
            .color(text_color)
            .center(),
    )
    .width(size)
    .height(size)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(move |_theme: &Theme| container::Style {
        background: fill_color.map(Background::Color),
        border: Border {
            color: ring_color,
            width: 1.5,
            radius: Radius::from(999.0),
        },
        ..Default::default()
    })
    .into()
}

/// Mono keyboard shortcut chip (`⏎`, `esc`, `Ctrl+K`).
pub fn kbd_chip<'a, Message: 'a>(
    label: &'a str,
    inverted: bool,
    t: Tokens,
) -> Element<'a, Message> {
    let (bg, border_color, fg) = if inverted {
        (
            Color::TRANSPARENT,
            Color {
                a: 0.45,
                ..t.duck_deep_ink
            },
            t.duck_deep_ink,
        )
    } else {
        (t.bg_soft, t.rule, t.ink_2)
    };
    container(text(label).font(fonts::MONO).size(12.5).color(fg))
        .padding([1, 5])
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: Radius::from(4.0),
            },
            ..Default::default()
        })
        .into()
}

/// Uppercase Archivo section kicker (`PROJECTS`, `CONTEXT`, `USAGE`…).
pub fn kicker<'a, Message: 'a>(
    label: impl text::IntoFragment<'a>,
    color: Color,
) -> Element<'a, Message> {
    text(label)
        .font(fonts::UI_SEMIBOLD)
        .size(12.5)
        .color(color)
        .into()
}

/// Small rounded mono/UI pill badge (read-only).
pub fn badge<'a, Message: 'a>(
    label: impl text::IntoFragment<'a>,
    bg: Color,
    border_color: Color,
    fg: Color,
    mono: bool,
) -> Element<'a, Message> {
    container(
        text(label)
            .font(if mono {
                fonts::MONO
            } else {
                fonts::UI_SEMIBOLD
            })
            .size(12.5)
            .color(fg),
    )
    .padding([2, 7])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(999.0),
        },
        ..Default::default()
    })
    .into()
}
