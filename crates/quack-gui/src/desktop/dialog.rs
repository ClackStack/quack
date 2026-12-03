//! Native file and folder dialogs with Linux/WSL fallback handling.
//!
//! `rfd` with `xdg-portal` silently returns `None` when neither an XDG Desktop
//! Portal backend nor `zenity` is available (common on WSL and minimal Linux
//! setups), and its built-in `zenity` fallback passes `--no-markup` to
//! `--file-selection`. On Linux/BSD we probe `org.freedesktop.portal.FileChooser`
//! first, then fall back cleanly to `zenity` (without `--no-markup`) and
//! `kdialog`, returning an actionable error when no dialog provider is installed.

use std::path::PathBuf;

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
use std::ffi::OsString;
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DialogKind {
    PickFolder,
    PickFile,
    SaveFile {
        file_name: String,
        filter: Option<FileFilter>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DialogRequest {
    pub title: String,
    pub directory: Option<PathBuf>,
    pub kind: DialogKind,
}

/// Open a native folder picker.
pub(crate) async fn pick_folder(
    title: impl Into<String>,
    directory: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    run(DialogRequest {
        title: title.into(),
        directory,
        kind: DialogKind::PickFolder,
    })
    .await
}

/// Open a native single-file picker.
pub(crate) async fn pick_file(
    title: impl Into<String>,
    directory: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    run(DialogRequest {
        title: title.into(),
        directory,
        kind: DialogKind::PickFile,
    })
    .await
}

/// Open a native Save As dialog.
pub(crate) async fn save_file(
    title: impl Into<String>,
    directory: Option<PathBuf>,
    file_name: impl Into<String>,
    filter_label: impl Into<String>,
    filter_ext: impl Into<String>,
) -> Result<Option<PathBuf>, String> {
    run(DialogRequest {
        title: title.into(),
        directory,
        kind: DialogKind::SaveFile {
            file_name: file_name.into(),
            filter: Some(FileFilter {
                name: filter_label.into(),
                extensions: vec![filter_ext.into()],
            }),
        },
    })
    .await
}

async fn run_rfd(req: &DialogRequest) -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(&req.title);
    if let Some(dir) = &req.directory
        && dir.is_dir()
    {
        dialog = dialog.set_directory(dir);
    }
    match &req.kind {
        DialogKind::PickFolder => dialog.pick_folder().await.map(|h| h.path().to_path_buf()),
        DialogKind::PickFile => dialog.pick_file().await.map(|h| h.path().to_path_buf()),
        DialogKind::SaveFile { file_name, filter } => {
            if !file_name.is_empty() {
                dialog = dialog.set_file_name(file_name);
            }
            if let Some(filter) = filter {
                let exts: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                dialog = dialog.add_filter(&filter.name, &exts);
            }
            dialog.save_file().await.map(|h| h.path().to_path_buf())
        }
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
async fn run(req: DialogRequest) -> Result<Option<PathBuf>, String> {
    Ok(run_rfd(&req).await)
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn run(req: DialogRequest) -> Result<Option<PathBuf>, String> {
    if portal_file_chooser_available().await {
        return Ok(run_rfd(&req).await);
    }

    match run_cli_program("zenity", &zenity_args(&req)).await {
        CliOutcome::Picked(path) => return Ok(Some(path)),
        CliOutcome::Cancelled => return Ok(None),
        CliOutcome::Unavailable => {}
    }

    let fallback_dir = default_start_dir();
    match run_cli_program("kdialog", &kdialog_args(&req, &fallback_dir)).await {
        CliOutcome::Picked(path) => return Ok(Some(path)),
        CliOutcome::Cancelled => return Ok(None),
        CliOutcome::Unavailable => {}
    }

    Err("No system file dialog is available · install zenity or xdg-desktop-portal-gtk".to_owned())
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn portal_file_chooser_available() -> bool {
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        probe_portal_file_chooser(),
    )
    .await
    .unwrap_or(false)
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn probe_portal_file_chooser() -> bool {
    let Ok(bus) = zbus::Connection::session().await else {
        return false;
    };
    let reply = bus
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.portal.FileChooser", "version"),
        )
        .await;
    match reply {
        Ok(msg) => msg
            .body()
            .deserialize::<zbus::zvariant::OwnedValue>()
            .is_ok(),
        Err(err) => {
            tracing::debug!(%err, "XDG file chooser portal unavailable");
            false
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn default_start_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum CliOutcome {
    Picked(PathBuf),
    Cancelled,
    Unavailable,
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn dir_with_trailing_slash(dir: &Path) -> OsString {
    let mut out = dir.as_os_str().to_os_string();
    let sep = std::path::MAIN_SEPARATOR.to_string();
    if !dir.to_string_lossy().ends_with(std::path::MAIN_SEPARATOR) {
        out.push(sep);
    }
    out
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn zenity_args(req: &DialogRequest) -> Vec<OsString> {
    let mut args = vec![OsString::from("--file-selection")];
    if !req.title.is_empty() {
        args.push(OsString::from("--title"));
        args.push(OsString::from(&req.title));
    }
    match &req.kind {
        DialogKind::PickFolder => {
            args.push(OsString::from("--directory"));
            if let Some(dir) = &req.directory {
                args.push(OsString::from("--filename"));
                args.push(dir_with_trailing_slash(dir));
            }
        }
        DialogKind::PickFile => {
            if let Some(dir) = &req.directory {
                args.push(OsString::from("--filename"));
                args.push(dir_with_trailing_slash(dir));
            }
        }
        DialogKind::SaveFile { file_name, filter } => {
            args.push(OsString::from("--save"));
            let target = match (&req.directory, file_name.is_empty()) {
                (Some(dir), false) => Some(dir.join(file_name).into_os_string()),
                (Some(dir), true) => Some(dir_with_trailing_slash(dir)),
                (None, false) => Some(OsString::from(file_name)),
                (None, true) => None,
            };
            if let Some(path) = target {
                args.push(OsString::from("--filename"));
                args.push(path);
            }
            if let Some(filter) = filter {
                let globs: Vec<String> = filter
                    .extensions
                    .iter()
                    .map(|ext| {
                        if ext.is_empty() || ext == "*" {
                            "*".to_owned()
                        } else {
                            format!("*.{ext}")
                        }
                    })
                    .collect();
                if !globs.is_empty() {
                    args.push(OsString::from("--file-filter"));
                    args.push(OsString::from(format!(
                        "{} | {}",
                        filter.name,
                        globs.join(" ")
                    )));
                }
            }
        }
    }
    args
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn kdialog_args(req: &DialogRequest, fallback_dir: &Path) -> Vec<OsString> {
    let mut args = Vec::new();
    if !req.title.is_empty() {
        args.push(OsString::from("--title"));
        args.push(OsString::from(&req.title));
    }
    let start_dir = req.directory.as_deref().unwrap_or(fallback_dir);
    match &req.kind {
        DialogKind::PickFolder => {
            args.push(OsString::from("--getexistingdirectory"));
            args.push(start_dir.as_os_str().to_os_string());
        }
        DialogKind::PickFile => {
            args.push(OsString::from("--getopenfilename"));
            args.push(start_dir.as_os_str().to_os_string());
        }
        DialogKind::SaveFile { file_name, filter } => {
            args.push(OsString::from("--getsavefilename"));
            let target = if file_name.is_empty() {
                start_dir.to_path_buf()
            } else {
                start_dir.join(file_name)
            };
            args.push(target.into_os_string());
            if let Some(filter) = filter {
                let globs: Vec<String> = filter
                    .extensions
                    .iter()
                    .filter(|ext| !ext.is_empty())
                    .map(|ext| {
                        if ext == "*" {
                            "*".to_owned()
                        } else {
                            format!("*.{ext}")
                        }
                    })
                    .collect();
                if !globs.is_empty() {
                    args.push(OsString::from(format!(
                        "{}|{}",
                        globs.join(" "),
                        filter.name
                    )));
                }
            }
        }
    }
    args
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn parse_cli_output(exit_code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> CliOutcome {
    match exit_code {
        Some(0) => {
            let trimmed = strip_trailing_newlines(stdout);
            if trimmed.is_empty() {
                CliOutcome::Cancelled
            } else {
                CliOutcome::Picked(bytes_to_path(trimmed))
            }
        }
        Some(1) => {
            let err = String::from_utf8_lossy(stderr).to_ascii_lowercase();
            if err.contains("failed to open display")
                || err.contains("cannot open display")
                || err.contains("could not connect to display")
            {
                CliOutcome::Unavailable
            } else {
                CliOutcome::Cancelled
            }
        }
        Some(5) => CliOutcome::Cancelled,
        _ => CliOutcome::Unavailable,
    }
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn strip_trailing_newlines(mut bytes: &[u8]) -> &[u8] {
    while let Some(last) = bytes.last() {
        if *last == b'\n' || *last == b'\r' {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn bytes_to_path(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn run_cli_program(program: &str, args: &[OsString]) -> CliOutcome {
    use std::process::Stdio;
    let output = match tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
    {
        Ok(output) => output,
        Err(err) => {
            tracing::debug!(program, %err, "CLI file dialog unavailable");
            return CliOutcome::Unavailable;
        }
    };
    let outcome = parse_cli_output(output.status.code(), &output.stdout, &output.stderr);
    if outcome == CliOutcome::Unavailable {
        let stderr = String::from_utf8_lossy(&output.stderr);
        tracing::debug!(
            program,
            code = ?output.status.code(),
            stderr = stderr.trim(),
            "CLI file dialog failed"
        );
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn zenity_folder_args_omit_no_markup_and_include_directory() {
        let req = DialogRequest {
            title: "Open project folder".to_owned(),
            directory: Some(PathBuf::from("/home/paul")),
            kind: DialogKind::PickFolder,
        };
        let args = to_strings(&zenity_args(&req));
        assert!(!args.iter().any(|a| a == "--no-markup"), "{args:?}");
        assert!(args.contains(&"--file-selection".to_owned()), "{args:?}");
        assert!(args.contains(&"--directory".to_owned()), "{args:?}");
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--title" && w[1] == "Open project folder"),
            "{args:?}"
        );
        let expected_dir = format!("/home/paul{}", std::path::MAIN_SEPARATOR);
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--filename" && w[1] == expected_dir),
            "{args:?}"
        );
    }

    #[test]
    fn zenity_save_args_include_filename_and_filter() {
        let req = DialogRequest {
            title: "Export session".to_owned(),
            directory: Some(PathBuf::from("/tmp/repo")),
            kind: DialogKind::SaveFile {
                file_name: "quack-session.md".to_owned(),
                filter: Some(FileFilter {
                    name: "Markdown".to_owned(),
                    extensions: vec!["md".to_owned()],
                }),
            },
        };
        let args = to_strings(&zenity_args(&req));
        assert!(!args.iter().any(|a| a == "--no-markup"), "{args:?}");
        assert!(args.contains(&"--save".to_owned()), "{args:?}");
        let expected = PathBuf::from("/tmp/repo")
            .join("quack-session.md")
            .to_string_lossy()
            .into_owned();
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--filename" && w[1] == expected),
            "{args:?}"
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--file-filter" && w[1] == "Markdown | *.md"),
            "{args:?}"
        );
    }

    #[test]
    fn kdialog_args_cover_folder_file_and_save() {
        let fallback = Path::new("/home/paul");
        let folder = to_strings(&kdialog_args(
            &DialogRequest {
                title: "Open project folder".to_owned(),
                directory: None,
                kind: DialogKind::PickFolder,
            },
            fallback,
        ));
        assert_eq!(
            folder,
            [
                "--title",
                "Open project folder",
                "--getexistingdirectory",
                "/home/paul"
            ]
        );

        let save = to_strings(&kdialog_args(
            &DialogRequest {
                title: "Export session".to_owned(),
                directory: Some(PathBuf::from("/tmp/repo")),
                kind: DialogKind::SaveFile {
                    file_name: "quack-session.json".to_owned(),
                    filter: Some(FileFilter {
                        name: "JSON".to_owned(),
                        extensions: vec!["json".to_owned()],
                    }),
                },
            },
            fallback,
        ));
        let expected = PathBuf::from("/tmp/repo")
            .join("quack-session.json")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            save,
            [
                "--title",
                "Export session",
                "--getsavefilename",
                &expected,
                "*.json|JSON"
            ]
        );
    }

    #[test]
    fn parse_cli_output_distinguishes_pick_cancel_and_unavailable() {
        assert_eq!(
            parse_cli_output(Some(0), b"/home/paul/my repo\n", b""),
            CliOutcome::Picked(PathBuf::from("/home/paul/my repo"))
        );
        assert_eq!(parse_cli_output(Some(0), b"\n", b""), CliOutcome::Cancelled);
        assert_eq!(
            parse_cli_output(
                Some(1),
                b"",
                b"Gtk-Message: Failed to load module \"canberra-gtk-module\"\n"
            ),
            CliOutcome::Cancelled
        );
        assert_eq!(
            parse_cli_output(
                Some(1),
                b"",
                b"(zenity:21): Gtk-WARNING **: Failed to open display\n"
            ),
            CliOutcome::Unavailable
        );
        assert_eq!(
            parse_cli_output(Some(255), b"", b"This option is not available.\n"),
            CliOutcome::Unavailable
        );
        assert_eq!(parse_cli_output(Some(5), b"", b""), CliOutcome::Cancelled);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[tokio::test]
    async fn run_cli_program_reads_picked_path_and_handles_missing_binary() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().expect("tempdir");
        let script = tmp.path().join("fake-dialog");
        std::fs::write(&script, "#!/bin/sh\nprintf '/tmp/selected folder\\n'\n").expect("write");
        let mut perms = std::fs::metadata(&script).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod");

        let picked = run_cli_program(script.to_str().expect("utf8 path"), &[]).await;
        assert_eq!(
            picked,
            CliOutcome::Picked(PathBuf::from("/tmp/selected folder"))
        );

        let missing = run_cli_program("/nonexistent/quack-dialog-helper", &[]).await;
        assert_eq!(missing, CliOutcome::Unavailable);
    }
}
