//! "The Field Guide, Evolved" color tokens and iced styles.
//!
//! Implements the Day Survey and Night Survey tokens from `DESIGN.md`.

use iced::border::{self, Radius};
use iced::theme::{self, Palette};
use iced::widget::{button, container, scrollable, text_editor, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector, color};

/// User-selected theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn from_config(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" | "day" => Self::Light,
            "dark" | "night" => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Auto",
            Self::Light => "Day",
            Self::Dark => "Night",
        }
    }

    pub fn resolve(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// Complete Field Guide design token table for one survey mode (Day or Night).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub is_dark: bool,

    // Cream paper / Night survey ground
    pub bg: Color,
    pub bg_soft: Color,
    pub bg_panel: Color,
    pub bg_raised: Color,
    pub user_row: Color,

    // Survey inks
    pub ink: Color,
    pub ink_2: Color,
    pub ink_3: Color,
    pub rule: Color,
    pub rule_soft: Color,

    // Deep pond water binding the rails
    pub cloth: Color,
    pub cloth_deep: Color,
    pub cloth_card: Color,
    pub cloth_job: Color,
    pub cloth_ink: Color,
    pub cloth_dim: Color,
    pub cloth_mut: Color,
    pub cloth_ok: Color,
    pub cloth_fail: Color,

    // Earned chroma
    pub duck: Color,
    pub duck_bright: Color,
    pub duck_line: Color,
    pub duck_soft: Color,
    pub duck_ink: Color,
    pub duck_deep_ink: Color,

    pub sky: Color,
    pub sky_soft: Color,
    pub sky_ink: Color,

    pub beak: Color,
    pub beak_ink: Color,
    pub beak_soft: Color,

    pub ok: Color,
    pub ok_soft: Color,
    pub fail: Color,
    pub fail_soft: Color,
    pub warn: Color,

    // Specimen plate frame & inset ring
    pub plate_line: Color,
    pub plate_ring: Color,

    // Terminal / machine output
    pub term: Color,
    pub term_text: Color,
    pub term_dim: Color,

    // Focus, selection, and overlays
    pub focus: Color,
    pub selection: Color,
    pub scrim: Color,
    pub card_shadow: Color,
    pub plate_shadow: Color,
}

impl Tokens {
    /// Day Survey (light) canonical palette.
    pub const LIGHT: Self = Self {
        is_dark: false,
        bg: color!(0xf7f3e8),
        bg_soft: color!(0xf0ead9),
        bg_panel: color!(0xfbf7ec),
        bg_raised: color!(0xfffdf4),
        user_row: color!(0xf0ead9),

        ink: color!(0x2f2a20),
        ink_2: color!(0x57503f),
        ink_3: color!(0x6b6353),
        rule: color!(0xb3a98e),
        rule_soft: color!(0xd9d0ba),

        cloth: color!(0x264457),
        cloth_deep: color!(0x182e3d),
        cloth_card: color!(0x1d3646),
        cloth_job: color!(0x162a38),
        cloth_ink: color!(0xebf1f5),
        cloth_dim: color!(0xc8d7e0),
        cloth_mut: color!(0xa7becb),
        cloth_ok: color!(0xa9d186),
        cloth_fail: color!(0xf09c75),

        duck: color!(0xe8b21a),
        duck_bright: color!(0xf0c23a),
        duck_line: color!(0xb98a06),
        duck_soft: color!(0xf6ecd0),
        duck_ink: color!(0x6b5410),
        duck_deep_ink: color!(0x2b240f),

        sky: color!(0x5e8ba3),
        sky_soft: color!(0xe7eef1),
        sky_ink: color!(0x35586b),

        beak: color!(0xd07c24),
        beak_ink: color!(0x8a4a08),
        beak_soft: color!(0xf7ecdd),

        ok: color!(0x4a7031),
        ok_soft: color!(0xeaf0dd),
        fail: color!(0xb6401f),
        fail_soft: color!(0xf7e8e0),
        warn: color!(0x8a6a00),

        plate_line: color!(0x3c3526),
        plate_ring: color!(0xe2d8bd),

        term: color!(0x1b2431),
        term_text: color!(0xd8d3c0),
        term_dim: color!(0x8f8a76),

        focus: color!(0x35586b),
        selection: Color::from_rgba(0.208, 0.345, 0.420, 0.24),
        scrim: Color::from_rgba(0.071, 0.125, 0.165, 0.44),
        card_shadow: Color::from_rgba(0.090, 0.165, 0.216, 0.10),
        plate_shadow: Color::from_rgba(0.090, 0.165, 0.216, 0.34),
    };

    /// Night Survey (dark) canonical palette.
    pub const DARK: Self = Self {
        is_dark: true,
        bg: color!(0x151b23),
        bg_soft: color!(0x10151d),
        bg_panel: color!(0x1a212b),
        bg_raised: color!(0x222b36),
        user_row: color!(0x1c242e),

        ink: color!(0xe8e3d0),
        ink_2: color!(0xb8b29c),
        ink_3: color!(0x948f7a),
        rule: color!(0x3d4959),
        rule_soft: color!(0x2b3542),

        cloth: color!(0x0d1722),
        cloth_deep: color!(0x070e16),
        cloth_card: color!(0x132130),
        cloth_job: color!(0x0e1926),
        cloth_ink: color!(0xe2ebf0),
        cloth_dim: color!(0xb8cad4),
        cloth_mut: color!(0x91a8b5),
        cloth_ok: color!(0xa3c47e),
        cloth_fail: color!(0xe08356),

        duck: color!(0xe8b21a),
        duck_bright: color!(0xf0c23a),
        duck_line: color!(0x8a6a10),
        duck_soft: color!(0x2e2812),
        duck_ink: color!(0xedc65a),
        duck_deep_ink: color!(0x2b240f),

        sky: color!(0x7fb3c9),
        sky_soft: color!(0x1d2f38),
        sky_ink: color!(0x9cc4d6),

        beak: color!(0xd99a52),
        beak_ink: color!(0xe3b283),
        beak_soft: color!(0x33270f),

        ok: color!(0xa3c47e),
        ok_soft: color!(0x25301a),
        fail: color!(0xe08356),
        fail_soft: color!(0x3a2118),
        warn: color!(0xd3ab3e),

        plate_line: color!(0x4a5a6c),
        plate_ring: color!(0x2d3a49),

        term: color!(0x10161f),
        term_text: color!(0xd8d3c0),
        term_dim: color!(0x8f8a76),

        focus: color!(0x9cc4d6),
        selection: Color::from_rgba(0.498, 0.702, 0.788, 0.30),
        scrim: Color::from_rgba(0.016, 0.035, 0.055, 0.62),
        card_shadow: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
        plate_shadow: Color::from_rgba(0.0, 0.0, 0.0, 0.56),
    };

    pub const fn for_mode(dark: bool) -> Self {
        if dark { Self::DARK } else { Self::LIGHT }
    }

    pub fn from_theme(theme: &Theme) -> Self {
        Self::for_mode(theme.extended_palette().is_dark)
    }

    pub fn card_shadow(self) -> Shadow {
        Shadow {
            color: self.card_shadow,
            offset: Vector::new(0.0, 1.0),
            blur_radius: 3.0,
        }
    }

    pub fn plate_shadow(self) -> Shadow {
        Shadow {
            color: self.plate_shadow,
            offset: Vector::new(0.0, 10.0),
            blur_radius: 26.0,
        }
    }

    /// Subtle translucent diff wash matching `color-mix(..., 11%, transparent)`.
    pub fn add_wash(self) -> Color {
        Color {
            a: if self.is_dark { 0.16 } else { 0.12 },
            ..self.ok
        }
    }

    pub fn del_wash(self) -> Color {
        Color {
            a: if self.is_dark { 0.16 } else { 0.12 },
            ..self.fail
        }
    }

    pub fn pond_border(self) -> Color {
        Color {
            a: if self.is_dark { 0.34 } else { 0.28 },
            ..self.sky
        }
    }
}

/// Build the `iced::Theme` for Day Survey or Night Survey.
pub fn iced_theme(dark: bool) -> Theme {
    let t = Tokens::for_mode(dark);
    let name = if dark { "Night Survey" } else { "Day Survey" };
    let palette = Palette {
        background: t.bg,
        text: t.ink,
        primary: t.sky_ink,
        success: t.ok,
        warning: t.duck,
        danger: t.fail,
    };
    Theme::custom_with_fn(name, palette, move |pal| {
        let mut ext = theme::palette::Extended::generate(pal);
        ext.is_dark = t.is_dark;
        ext.background.base = theme::palette::Pair::new(t.bg, t.ink);
        ext.background.weakest = theme::palette::Pair::new(t.bg_soft, t.ink);
        ext.background.weaker = theme::palette::Pair::new(t.bg_panel, t.ink);
        ext.background.weak = theme::palette::Pair::new(t.bg_raised, t.ink);
        ext.background.neutral = theme::palette::Pair::new(t.bg_soft, t.ink_2);
        ext.background.strong = theme::palette::Pair::new(t.rule_soft, t.ink);
        ext.background.stronger = theme::palette::Pair::new(t.rule, t.ink);
        ext.background.strongest = theme::palette::Pair::new(t.cloth, t.cloth_ink);
        ext.primary.base = theme::palette::Pair::new(t.duck, t.duck_deep_ink);
        ext.primary.strong = theme::palette::Pair::new(t.duck_bright, t.duck_deep_ink);
        ext.primary.weak = theme::palette::Pair::new(t.duck_soft, t.duck_ink);
        ext
    })
}

// ---------------------------------------------------------------------------
// Container styles
// ---------------------------------------------------------------------------

pub fn paper(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg)),
        text_color: Some(t.ink),
        ..Default::default()
    }
}

pub fn panel(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_panel)),
        text_color: Some(t.ink),
        ..Default::default()
    }
}

pub fn raised_card(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_raised)),
        text_color: Some(t.ink),
        border: Border {
            color: t.rule,
            width: 1.0,
            radius: Radius::from(12.0),
        },
        shadow: t.card_shadow(),
        ..Default::default()
    }
}

pub fn raised_card_focused(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        border: Border {
            color: t.sky_ink,
            width: 1.0,
            radius: Radius::from(12.0),
        },
        ..raised_card(theme)
    }
}

pub fn soft_card(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_soft)),
        text_color: Some(t.ink),
        border: Border {
            color: t.rule_soft,
            width: 1.0,
            radius: Radius::from(9.0),
        },
        ..Default::default()
    }
}

pub fn tool_card(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_panel)),
        text_color: Some(t.ink),
        border: Border {
            color: t.rule,
            width: 1.0,
            radius: Radius::from(9.0),
        },
        ..Default::default()
    }
}

pub fn questions_card(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.sky_soft)),
        text_color: Some(t.ink),
        border: Border {
            color: t.sky,
            width: 1.0,
            radius: Radius::from(12.0),
        },
        shadow: t.plate_shadow(),
        ..Default::default()
    }
}

/// Outer mount of the Specimen Plate (1px dark frame, 12px radius, plate lift).
pub fn specimen_plate_outer(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_raised)),
        text_color: Some(t.ink),
        border: Border {
            color: t.plate_line,
            width: 1.0,
            radius: Radius::from(12.0),
        },
        shadow: t.plate_shadow(),
        ..Default::default()
    }
}

/// Inner pale inset ring of the Specimen Plate (5px inset, 8px radius).
pub fn specimen_plate_inner(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_raised)),
        text_color: Some(t.ink),
        border: Border {
            color: t.plate_ring,
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..Default::default()
    }
}

pub fn terminal_box(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.term)),
        text_color: Some(t.term_text),
        border: Border {
            color: Color { a: 0.35, ..t.rule },
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..Default::default()
    }
}

pub fn pond_rail(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.cloth)),
        text_color: Some(t.cloth_ink),
        ..Default::default()
    }
}

pub fn pond_card(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.cloth_card)),
        text_color: Some(t.cloth_ink),
        border: Border {
            color: t.pond_border(),
            width: 1.0,
            radius: Radius::from(10.0),
        },
        ..Default::default()
    }
}

pub fn pond_job(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.cloth_job)),
        text_color: Some(t.cloth_ink),
        border: Border {
            color: Color { a: 0.32, ..t.sky },
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..Default::default()
    }
}

pub fn pond_job_error(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        border: Border {
            color: Color {
                a: 0.72,
                ..t.cloth_fail
            },
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..pond_job(theme)
    }
}

pub fn pond_tabs_track(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.cloth_deep)),
        text_color: Some(t.cloth_dim),
        border: Border {
            color: t.pond_border(),
            width: 1.0,
            radius: Radius::from(9.0),
        },
        ..Default::default()
    }
}

pub fn modal_scrim(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.scrim)),
        ..Default::default()
    }
}

pub fn modal_card(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.bg_raised)),
        text_color: Some(t.ink),
        border: Border {
            color: t.rule,
            width: 1.0,
            radius: Radius::from(12.0),
        },
        shadow: t.plate_shadow(),
        ..Default::default()
    }
}

pub fn tooltip_box(theme: &Theme) -> container::Style {
    let t = Tokens::from_theme(theme);
    container::Style {
        background: Some(Background::Color(t.cloth_deep)),
        text_color: Some(t.cloth_ink),
        border: Border {
            color: t.pond_border(),
            width: 1.0,
            radius: Radius::from(6.0),
        },
        shadow: t.card_shadow(),
        ..Default::default()
    }
}

pub fn notice_box(tone: NoticeTone) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = Tokens::from_theme(theme);
        let (bg, border_color, text_color) = match tone {
            NoticeTone::Info => (t.bg_panel, t.rule, t.ink_2),
            NoticeTone::Warn => (t.duck_soft, t.duck_line, t.duck_ink),
            NoticeTone::Error => (t.fail_soft, t.fail, t.fail),
            NoticeTone::Success => (t.ok_soft, t.ok, t.ok),
            NoticeTone::Sky => (t.sky_soft, t.sky, t.sky_ink),
        };
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(text_color),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: Radius::from(8.0),
            },
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    Info,
    Warn,
    Error,
    Success,
    Sky,
}

// ---------------------------------------------------------------------------
// Button styles
// ---------------------------------------------------------------------------

pub fn btn_default(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let (bg, border_color, text_color) = match status {
        button::Status::Active => (t.bg_raised, t.rule, t.ink),
        button::Status::Hovered => (t.bg_soft, t.ink_3, t.ink),
        button::Status::Pressed => (t.bg_soft, t.ink_2, t.ink),
        button::Status::Disabled => (t.bg_panel, t.rule_soft, t.ink_3),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(9.0),
        },
        shadow: if matches!(status, button::Status::Active) {
            t.card_shadow()
        } else {
            Shadow::default()
        },
        snap: true,
    }
}

pub fn btn_primary(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let (bg, border_color, text_color) = match status {
        button::Status::Active => (t.duck, t.duck_line, t.duck_deep_ink),
        button::Status::Hovered => (t.duck_bright, t.duck_line, t.duck_deep_ink),
        button::Status::Pressed => (t.duck_line, t.duck_line, t.duck_deep_ink),
        button::Status::Disabled => (t.duck_soft, t.rule_soft, t.ink_3),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(9.0),
        },
        shadow: if matches!(status, button::Status::Disabled) {
            Shadow::default()
        } else {
            t.card_shadow()
        },
        snap: true,
    }
}

pub fn btn_send_circle(theme: &Theme, status: button::Status) -> button::Style {
    let base = btn_primary(theme, status);
    button::Style {
        border: Border {
            radius: Radius::from(999.0),
            ..base.border
        },
        ..base
    }
}

pub fn btn_stop_circle(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => Color { a: 0.90, ..t.fail },
        button::Status::Pressed => t.fail,
        _ => t.fail,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: Color::WHITE,
        border: Border {
            color: t.fail,
            width: 1.0,
            radius: Radius::from(999.0),
        },
        shadow: t.card_shadow(),
        snap: true,
    }
}

pub fn btn_danger(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let (bg, border_color, text_color) = match status {
        button::Status::Active => (t.bg_raised, t.fail, t.fail),
        button::Status::Hovered | button::Status::Pressed => (t.fail_soft, t.fail, t.fail),
        button::Status::Disabled => (t.bg_panel, t.rule_soft, t.ink_3),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(9.0),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn btn_pill(live: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = Tokens::from_theme(theme);
        let (bg, border_color, text_color) = if live {
            match status {
                button::Status::Hovered => (t.duck_soft, t.duck, t.duck_ink),
                button::Status::Disabled => (t.bg_panel, t.rule_soft, t.ink_3),
                _ => (t.duck_soft, t.duck_line, t.duck_ink),
            }
        } else {
            match status {
                button::Status::Active => (t.bg_panel, t.rule, t.ink_2),
                button::Status::Hovered | button::Status::Pressed => (t.bg_soft, t.ink_3, t.ink),
                button::Status::Disabled => (t.bg_panel, t.rule_soft, t.ink_3),
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: Radius::from(999.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn btn_pill_tone(tone: NoticeTone) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = Tokens::from_theme(theme);
        let (bg, border_color, text_color) = match tone {
            NoticeTone::Success => (t.ok_soft, t.ok, t.ok),
            NoticeTone::Error => (t.fail_soft, t.fail, t.fail),
            NoticeTone::Warn => (t.duck_soft, t.duck_line, t.duck_ink),
            NoticeTone::Sky => (t.sky_soft, t.sky, t.sky_ink),
            NoticeTone::Info => (t.bg_panel, t.rule, t.ink_2),
        };
        let bg = match status {
            button::Status::Hovered => Color { a: 0.85, ..bg },
            _ => bg,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: Radius::from(999.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn btn_ghost(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let (bg, text_color) = match status {
        button::Status::Active => (None, t.ink_2),
        button::Status::Hovered | button::Status::Pressed => (Some(t.bg_soft), t.ink),
        button::Status::Disabled => (None, t.ink_3),
    };
    button::Style {
        background: bg.map(Background::Color),
        text_color,
        border: border::rounded(6),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn btn_pond_tab(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = Tokens::from_theme(theme);
        let (bg, text_color) = if active {
            (Some(t.cloth_card), t.cloth_ink)
        } else {
            match status {
                button::Status::Hovered => (
                    Some(Color {
                        a: 0.45,
                        ..t.cloth_card
                    }),
                    t.cloth_ink,
                ),
                _ => (None, t.cloth_mut),
            }
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color,
            border: Border {
                color: if active {
                    t.pond_border()
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: Radius::from(7.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn btn_pond_row(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = Tokens::from_theme(theme);
        let (bg, border_color, text_color) = if active {
            (Some(t.cloth_job), t.pond_border(), t.cloth_ink)
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => {
                    (Some(t.cloth_card), t.pond_border(), t.cloth_ink)
                }
                button::Status::Disabled => (None, Color::TRANSPARENT, t.cloth_mut),
                button::Status::Active => (None, Color::TRANSPARENT, t.cloth_dim),
            }
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: Radius::from(8.0),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn btn_pond_action(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let (bg, border_color, text_color) = match status {
        button::Status::Active => (t.cloth_deep, t.pond_border(), t.cloth_ink),
        button::Status::Hovered | button::Status::Pressed => (t.cloth_card, t.sky, t.cloth_ink),
        button::Status::Disabled => (
            Color {
                a: 0.45,
                ..t.cloth_deep
            },
            Color { a: 0.16, ..t.sky },
            t.cloth_mut,
        ),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(7.0),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn btn_pond_mini(theme: &Theme, status: button::Status) -> button::Style {
    let t = Tokens::from_theme(theme);
    let (bg, border_color, text_color) = match status {
        button::Status::Active => (
            Color {
                a: 0.45,
                ..t.cloth_deep
            },
            t.pond_border(),
            t.cloth_dim,
        ),
        button::Status::Hovered | button::Status::Pressed => (t.cloth_deep, t.sky, t.cloth_ink),
        button::Status::Disabled => (
            Color::TRANSPARENT,
            Color { a: 0.14, ..t.sky },
            Color {
                a: 0.55,
                ..t.cloth_mut
            },
        ),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(6.0),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

// ---------------------------------------------------------------------------
// Input / Editor / Scrollable styles
// ---------------------------------------------------------------------------

pub fn composer_editor(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let t = Tokens::from_theme(theme);
    let _ = status;
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: t.ink_3,
        value: t.ink,
        selection: t.selection,
    }
}

pub fn field_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let t = Tokens::from_theme(theme);
    let border_color = match status {
        text_input::Status::Focused { .. } => t.focus,
        text_input::Status::Hovered => t.ink_3,
        text_input::Status::Disabled => t.rule_soft,
        text_input::Status::Active => t.rule,
    };
    text_input::Style {
        background: Background::Color(t.bg_panel),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: Radius::from(6.0),
        },
        icon: t.ink_3,
        placeholder: t.ink_3,
        value: t.ink,
        selection: t.selection,
    }
}

pub fn scrollable_paper(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let t = Tokens::from_theme(theme);
    let mut style = scrollable::default(theme, status);
    let thumb = match status {
        scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. } => t.ink_3,
        scrollable::Status::Active { .. } => t.rule,
    };
    style.vertical_rail.background = None;
    style.vertical_rail.border = Border::default();
    style.vertical_rail.scroller.background = Background::Color(thumb);
    style.vertical_rail.scroller.border = border::rounded(999);
    style.horizontal_rail.background = None;
    style.horizontal_rail.border = Border::default();
    style.horizontal_rail.scroller.background = Background::Color(thumb);
    style.horizontal_rail.scroller.border = border::rounded(999);
    style
}

pub fn scrollable_pond(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let t = Tokens::from_theme(theme);
    let mut style = scrollable::default(theme, status);
    let thumb = match status {
        scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. } => t.cloth_dim,
        scrollable::Status::Active { .. } => Color {
            a: 0.35,
            ..t.cloth_mut
        },
    };
    style.vertical_rail.background = None;
    style.vertical_rail.border = Border::default();
    style.vertical_rail.scroller.background = Background::Color(thumb);
    style.vertical_rail.scroller.border = border::rounded(999);
    style
}
