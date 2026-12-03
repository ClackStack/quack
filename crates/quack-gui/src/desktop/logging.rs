//! File logging for `quack-gui`. Writes to `<log_dir>/quack-gui.log`, matching
//! `quack-cli/src/logging.rs`, so diagnostics from startup, engines, and dialogs
//! are captured even when launched detached via `quack gui` or a desktop entry.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

/// Initialize tracing into `<dir>/quack-gui.log`. Level from `QUACK_LOG`,
/// falling back to `RUST_LOG` (default `info`).
pub fn init(dir: &Path) -> Option<WorkerGuard> {
    std::fs::create_dir_all(dir).ok()?;
    let appender = tracing_appender::rolling::never(dir, "quack-gui.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    // Tungstenite's trace output includes raw conversation frames.
    let filter = EnvFilter::try_from_env("QUACK_LOG")
        .or_else(|_| EnvFilter::try_from_env("RUST_LOG"))
        .unwrap_or_else(|_| EnvFilter::new("info"))
        .add_directive("tungstenite=off".parse().expect("static log directive"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .try_init()
        .ok()?;
    Some(guard)
}
