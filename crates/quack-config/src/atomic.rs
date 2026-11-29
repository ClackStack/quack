//! Atomic file writes: a unique temporary file beside the target, then a rename, so two quacks
//! never leave a half-written file behind. Shared by the settings editor
//! (`config.toml`), the trust records (`trust.toml`) and the remembered state
//! (`state.toml`).

use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Replace the file atomically. The parent directory must already exist.
pub(crate) fn write_via_tmp(file: &Path, text: &str) -> Result<(), String> {
    let dir = file
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let write = || -> io::Result<()> {
        let mut builder = tempfile::Builder::new();
        // Keep the same umask behavior as writing a normal file, including for shared configs.
        #[cfg(unix)]
        builder.permissions(std::fs::Permissions::from_mode(0o666));
        let mut tmp = builder.prefix(".quack-").tempfile_in(dir)?;
        tmp.write_all(text.as_bytes())?;
        #[cfg(windows)]
        persist_windows(tmp.into_temp_path(), file)?;
        #[cfg(not(windows))]
        tmp.persist(file)?;
        Ok(())
    };
    write().map_err(|e| format!("cannot write {}: {e}", file.display()))
}

#[cfg(windows)]
fn persist_windows(mut tmp: tempfile::TempPath, file: &Path) -> io::Result<()> {
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };

    // The staging handle must be closed before publishing, or the next writer
    // can see the new destination while it is still open. Other handles can still
    // briefly block replacement, so retry the rename without deleting the target.
    for delay_ms in [2, 4, 8, 16, 32, 64] {
        match tmp.persist(file) {
            Ok(()) => return Ok(()),
            Err(err)
                if err.error.raw_os_error().is_some_and(|code| {
                    matches!(
                        code as u32,
                        ERROR_ACCESS_DENIED | ERROR_LOCK_VIOLATION | ERROR_SHARING_VIOLATION
                    )
                }) =>
            {
                tmp = err.path;
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            Err(err) => return Err(err.into()),
        }
    }
    tmp.persist(file).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Barrier;
    use std::thread;

    #[test]
    fn concurrent_writers_leave_one_complete_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("config.toml");
        let texts = ["a".repeat(64 * 1024), "b".repeat(128 * 1024)];
        let start = Barrier::new(texts.len());
        thread::scope(|scope| {
            for text in &texts {
                let (file, start) = (&file, &start);
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..16 {
                        write_via_tmp(file, text).expect("replace config file");
                    }
                });
            }
        });

        assert!(texts.contains(&fs::read_to_string(file).expect("read config")));
        assert_eq!(fs::read_dir(dir.path()).expect("list files").count(), 1);
    }

    #[test]
    fn failed_replacement_removes_temporary_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("config.toml");
        fs::create_dir(&target).expect("create directory in place of file");
        write_via_tmp(&target, "new content").expect_err("cannot replace directory");
        assert!(target.is_dir());
        assert_eq!(fs::read_dir(dir.path()).expect("list files").count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn blocked_replacement_leaves_original_file_intact() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("config.toml");
        fs::write(&target, "original content").expect("write existing config");
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&target)
            .expect("hold an exclusive handle to the config");

        write_via_tmp(&target, "new content").expect_err("handle blocks replacement");
        drop(handle);
        assert_eq!(
            fs::read_to_string(&target).expect("read original config"),
            "original content"
        );
        assert_eq!(fs::read_dir(dir.path()).expect("list files").count(), 1);

        write_via_tmp(&target, "new content").expect("replace after releasing the handle");
        assert_eq!(
            fs::read_to_string(target).expect("read new config"),
            "new content"
        );
    }
}
