//! Plain diagnostic printing: `error:` / `· path:line:col` / `help:` lines.

use quack_config::{ConfigError, FileDiagnostic};

pub(crate) fn file(d: &FileDiagnostic) {
    eprintln!("error: {}", d.message);
    eprintln!("  · {}", d.location());
    if let Some(help) = &d.help {
        eprintln!("  help: {help}");
    }
}

pub(crate) fn config(e: &ConfigError) {
    eprintln!("error: {e}");
    if let Some(help) = e.help() {
        eprintln!("  help: {help}");
    }
}
