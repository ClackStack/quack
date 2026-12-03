#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(clippy::print_stderr)]

use std::process::ExitCode;

use quack_gui::app::QuackApp;
use quack_gui::assets::{self, fonts};
use quack_gui::desktop::{Preferences, apply_platform_env, claim_instance, init_logging};

fn main() -> ExitCode {
    let instance_lock = match claim_instance() {
        Ok(Some(lock)) => Ok(Some(lock)),
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => Err(err),
    };

    // Recover login-shell PATH and apply WSL-safe display/renderer defaults
    // while the process is still single-threaded, before logging or Iced
    // spawns any worker threads.
    #[cfg(feature = "path-env")]
    let _ = quack_gui::path_env::apply_login_shell_path();
    let platform_env = apply_platform_env();

    let _log_guard = init_logging();
    let _instance_lock = match instance_lock {
        Ok(lock) => lock,
        Err(err) => {
            tracing::warn!(%err, "desktop launch forwarding unavailable");
            None
        }
    };

    let platform_env = match platform_env {
        Ok(env) => env,
        Err(err) => {
            tracing::error!(%err, "cannot start quack-gui");
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    if platform_env.is_wsl {
        tracing::info!(
            iced_backend = ?platform_env.set_iced_backend,
            cleared_wayland_display = platform_env.cleared_wayland_display,
            "applied WSL desktop startup defaults"
        );
    }

    #[cfg(windows)]
    let _ = quack_sandbox::available();

    let preferences = Preferences::load();
    let settings = preferences.window_settings();
    if let Err(err) = iced::application(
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
    {
        tracing::error!(%err, "quack-gui exited with error");
        eprintln!("error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
