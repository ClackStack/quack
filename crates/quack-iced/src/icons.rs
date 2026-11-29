//! Crisp monochrome SVG icons embedded at compile time.
//!
//! Uses `iced::widget::svg` with `currentColor` overridden via `svg::Style` so
//! every glyph adapts cleanly to both Day Survey and Night Survey surfaces.

use std::sync::LazyLock;

use iced::widget::{Svg, svg};
use iced::{Color, Theme};

fn icon_svg<'a>(handle: &LazyLock<svg::Handle>, size: f32, color: Option<Color>) -> Svg<'a> {
    let widget = svg((**handle).clone()).width(size).height(size);
    match color {
        Some(c) => widget.style(move |_theme: &Theme, _status| svg::Style { color: Some(c) }),
        None => widget,
    }
}

macro_rules! define_icon {
    ($fn_name:ident, $svg_body:literal) => {
        pub fn $fn_name<'a>(size: f32, color: Option<Color>) -> Svg<'a> {
            static HANDLE: LazyLock<svg::Handle> = LazyLock::new(|| {
                svg::Handle::from_memory(
                    concat!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
                        $svg_body,
                        r#"</svg>"#
                    )
                    .as_bytes(),
                )
            });
            icon_svg(&HANDLE, size, color)
        }
    };
}

define_icon!(
    folder_plus,
    r#"<path d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4.2l2 2.2h7.4c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7z"/><path d="M12.5 11.5v5M10 14h5"/>"#
);
define_icon!(
    folder,
    r#"<path d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4.2l2 2.2h7.4c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7z"/>"#
);
define_icon!(chevron_right, r#"<path d="M9 6l6 6-6 6"/>"#);
define_icon!(chevron_down, r#"<path d="M6 9l6 6 6-6"/>"#);
define_icon!(
    copy,
    r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#
);
define_icon!(check, r#"<path d="M5 13l4 4L19 7"/>"#);
define_icon!(
    refresh,
    r#"<path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/>"#
);
define_icon!(
    branch,
    r#"<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><path d="M6 8.5v7M18 8.5c0 4-3 5.5-12 5.5"/>"#
);
define_icon!(
    settings,
    r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>"#
);
define_icon!(
    shield,
    r#"<path d="M12 3l7 3v5c0 4.5-3 8.2-7 10-4-1.8-7-5.5-7-10V6l7-3z"/>"#
);
define_icon!(
    sun,
    r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>"#
);
define_icon!(
    moon,
    r#"<path d="M20.5 14.5A8.5 8.5 0 0 1 9.5 3.5a8.5 8.5 0 1 0 11 11z"/>"#
);
define_icon!(
    search,
    r#"<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.8-3.8"/>"#
);
define_icon!(send, r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#);
define_icon!(stop, r#"<rect x="7" y="7" width="10" height="10" rx="2"/>"#);
define_icon!(
    sidebar,
    r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/>"#
);
define_icon!(menu, r#"<path d="M4.5 7h15M4.5 12h15M4.5 17h15"/>"#);
define_icon!(close, r#"<path d="M6 6l12 12M18 6L6 18"/>"#);
define_icon!(terminal, r#"<path d="M4 17l6-5-6-5M12 19h8"/>"#);
define_icon!(
    file,
    r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"#
);
define_icon!(
    memory,
    r#"<path d="M4 5.5A2.5 2.5 0 0 1 6.5 3H20v16H6.5A2.5 2.5 0 0 0 4 21.5z"/><path d="M8 7h8M8 11h6"/>"#
);
define_icon!(
    command,
    r#"<path d="M18 3a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3 3 3 0 0 0 3-3 3 3 0 0 0-3-3H6a3 3 0 0 0-3 3 3 3 0 0 0 3 3 3 3 0 0 0 3-3V6a3 3 0 0 0-3-3 3 3 0 0 0-3 3 3 3 0 0 0 3 3h12a3 3 0 0 0 3-3 3 3 0 0 0-3-3z"/>"#
);
define_icon!(plus, r#"<path d="M12 5v14M5 12h14"/>"#);
define_icon!(
    undo,
    r#"<path d="M9 14L4 9l5-5"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/>"#
);
define_icon!(arrow_up_right, r#"<path d="M7 17L17 7M8 7h9v9"/>"#);
define_icon!(
    server,
    r#"<rect x="3" y="4" width="18" height="6" rx="2"/><rect x="3" y="14" width="18" height="6" rx="2"/><path d="M7 7h.01M7 17h.01"/>"#
);
define_icon!(
    clock,
    r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#
);
define_icon!(
    paperclip,
    r#"<path d="M21.4 11.1l-9.2 9.2a5.5 5.5 0 0 1-7.8-7.8l9.2-9.2a3.7 3.7 0 0 1 5.2 5.2l-9.2 9.2a1.8 1.8 0 0 1-2.6-2.6l8.5-8.5"/>"#
);
