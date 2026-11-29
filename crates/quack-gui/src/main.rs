#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use iced::{Size, window};
use quack_gui::app::QuackApp;
use quack_gui::assets::{self, fonts};

fn main() -> iced::Result {
    // Recover login-shell PATH when launched from a desktop launcher/dock so
    // engines, MCP servers, LSPs and `secret-tool` match the terminal environment.
    #[cfg(feature = "path-env")]
    quack_gui::path_env::apply_login_shell_path();

    #[cfg(windows)]
    let _ = quack_sandbox::available();

    iced::application(QuackApp::boot, QuackApp::update, QuackApp::view)
        .title(QuackApp::title)
        .theme(QuackApp::theme)
        .scale_factor(QuackApp::scale_factor)
        .subscription(QuackApp::subscription)
        .antialiasing(true)
        .default_font(fonts::UI)
        .font(assets::FONT_ARCHIVO)
        .font(assets::FONT_BITTER)
        .font(assets::FONT_BITTER_ITALIC)
        .font(assets::FONT_SPLINE_MONO)
        .window(window::Settings {
            size: Size::new(1480.0, 900.0),
            min_size: Some(Size::new(720.0, 480.0)),
            icon: assets::window_icon(),
            ..window::Settings::default()
        })
        .exit_on_close_request(false)
        .run()
}
