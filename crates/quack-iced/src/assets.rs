//! Self-hosted fonts and bundled artwork shared with `quack-gui`.
//!
//! No external hosts are ever contacted: every variable font and PNG icon is
//! compiled directly into the binary from the repository's shared assets.

use std::sync::LazyLock;

use iced::Font;
use iced::font::{Family, Style, Weight};
use iced::widget::image;
use iced::window;

pub const FONT_ARCHIVO: &[u8] = include_bytes!("../../quack-gui/ui/static/fonts/archivo-var.ttf");
pub const FONT_BITTER: &[u8] = include_bytes!("../../quack-gui/ui/static/fonts/bitter-var.ttf");
pub const FONT_BITTER_ITALIC: &[u8] =
    include_bytes!("../../quack-gui/ui/static/fonts/bitter-italic-var.ttf");
pub const FONT_SPLINE_MONO: &[u8] =
    include_bytes!("../../quack-gui/ui/static/fonts/spline-mono-var.ttf");

const ICON_PNG: &[u8] = include_bytes!("../../quack-gui/ui/src/lib/assets/icon.png");
const LOGO_PNG: &[u8] = include_bytes!("../../quack-gui/ui/src/lib/assets/logo.png");
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../quack-gui/icons/128x128.png");

/// Cached image handle for the duck brand icon used in the pond rail.
pub fn duck_icon() -> image::Handle {
    static HANDLE: LazyLock<image::Handle> = LazyLock::new(|| image::Handle::from_bytes(ICON_PNG));
    HANDLE.clone()
}

/// Cached image handle for the full welcome logo rendered on the pond.
pub fn welcome_logo() -> image::Handle {
    static HANDLE: LazyLock<image::Handle> = LazyLock::new(|| image::Handle::from_bytes(LOGO_PNG));
    HANDLE.clone()
}

/// Native window icon decoded from the bundled 128x128 PNG.
pub fn window_icon() -> Option<window::Icon> {
    let rgba = ::image::load_from_memory_with_format(WINDOW_ICON_PNG, ::image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    window::icon::from_rgba(rgba.into_raw(), width, height).ok()
}

/// The three typographic voices from `crates/quack-gui/DESIGN.md`:
/// - **Bitter** speaks prose and names
/// - **Archivo** speaks UI chrome
/// - **Spline Sans Mono** speaks for the machine
pub mod fonts {
    use super::{Family, Font, Style, Weight};

    const ARCHIVO_FAMILY: Family = Family::Name("Archivo");
    const BITTER_FAMILY: Family = Family::Name("Bitter");
    const MONO_FAMILY: Family = Family::Name("Spline Sans Mono");

    pub const UI: Font = Font {
        family: ARCHIVO_FAMILY,
        weight: Weight::Normal,
        ..Font::DEFAULT
    };

    pub const UI_MEDIUM: Font = Font {
        family: ARCHIVO_FAMILY,
        weight: Weight::Medium,
        ..Font::DEFAULT
    };

    pub const UI_SEMIBOLD: Font = Font {
        family: ARCHIVO_FAMILY,
        weight: Weight::Semibold,
        ..Font::DEFAULT
    };

    pub const UI_BOLD: Font = Font {
        family: ARCHIVO_FAMILY,
        weight: Weight::Bold,
        ..Font::DEFAULT
    };

    pub const PROSE: Font = Font {
        family: BITTER_FAMILY,
        weight: Weight::Normal,
        ..Font::DEFAULT
    };

    pub const PROSE_ITALIC: Font = Font {
        family: BITTER_FAMILY,
        weight: Weight::Normal,
        style: Style::Italic,
        ..Font::DEFAULT
    };

    pub const PROSE_SEMIBOLD: Font = Font {
        family: BITTER_FAMILY,
        weight: Weight::Semibold,
        ..Font::DEFAULT
    };

    pub const PROSE_BOLD: Font = Font {
        family: BITTER_FAMILY,
        weight: Weight::Bold,
        ..Font::DEFAULT
    };

    pub const MONO: Font = Font {
        family: MONO_FAMILY,
        weight: Weight::Normal,
        ..Font::DEFAULT
    };

    pub const MONO_MEDIUM: Font = Font {
        family: MONO_FAMILY,
        weight: Weight::Medium,
        ..Font::DEFAULT
    };

    pub const MONO_BOLD: Font = Font {
        family: MONO_FAMILY,
        weight: Weight::Bold,
        ..Font::DEFAULT
    };
}
