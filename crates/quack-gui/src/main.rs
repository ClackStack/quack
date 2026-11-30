#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use quack_gui::app::QuackApp;
use quack_gui::assets::{self, fonts};
use quack_gui::desktop::{Preferences, claim_instance};

fn main() -> iced::Result {
    let _instance_lock = match claim_instance() {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => return Ok(()),
        Err(err) => {
            tracing::warn!(%err, "desktop launch forwarding unavailable");
            None
        }
    };

    // Recover login-shell PATH when launched from a desktop launcher/dock so
    // engines, MCP servers, LSPs and `secret-tool` match the terminal environment.
    #[cfg(feature = "path-env")]
    quack_gui::path_env::apply_login_shell_path();

    #[cfg(windows)]
    let _ = quack_sandbox::available();

    let preferences = Preferences::load();
    let settings = preferences.window_settings();
    iced::application(
        move || QuackApp::boot_with_preferences(preferences.clone()),
        QuackApp::update,
        QuackApp::view,
    )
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
    .window(settings)
    .exit_on_close_request(false)
    .run()
}
