//! Local desktop state and launch forwarding. Workspace engines stay in-process.

use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::{Point, Size, window};
use serde::{Deserialize, Serialize};

use crate::tabs::{LaunchTarget, parse_argv};
use crate::theme::ThemePreference;

fn data_dir() -> PathBuf {
    quack_config::user_data_dir(&|key| std::env::var_os(key)).join("gui")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub width: f32,
    pub height: f32,
    pub position: Option<(f32, f32)>,
    pub maximized: bool,
    pub theme: Option<ThemePreference>,
    pub scale: f32,
    pub model_speeds: HashMap<String, f32>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            width: 1480.0,
            height: 900.0,
            position: None,
            maximized: false,
            theme: None,
            scale: 1.0,
            model_speeds: HashMap::new(),
        }
    }
}

impl Preferences {
    pub fn load() -> Self {
        let mut prefs: Self = File::open(data_dir().join("desktop.json"))
            .ok()
            .and_then(|file| serde_json::from_reader(file).ok())
            .unwrap_or_default();
        prefs.width = prefs.width.clamp(720.0, 7680.0);
        prefs.height = prefs.height.clamp(480.0, 4320.0);
        prefs.scale = prefs.scale.clamp(0.85, 1.30);
        prefs.model_speeds.retain(|_, speed| *speed > 0.0);
        prefs
    }

    pub fn save(&self) -> io::Result<()> {
        let dir = data_dir();
        fs::create_dir_all(&dir)?;
        let file = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.persist(dir.join("desktop.json"))?;
        Ok(())
    }

    pub fn window_settings(&self) -> window::Settings {
        window::Settings {
            size: Size::new(self.width, self.height),
            min_size: Some(Size::new(720.0, 480.0)),
            position: self.position.map_or(window::Position::Default, |(x, y)| {
                window::Position::Specific(Point::new(x, y))
            }),
            icon: crate::assets::window_icon(),
            ..window::Settings::default()
        }
    }
}

const MAX_LAUNCH_BYTES: u64 = 256 * 1024;

/// Hold the OS lock for the lifetime of the primary GUI. A secondary launch drops
/// a complete request in the mailbox and exits once the primary picks it up.
pub fn claim_instance() -> io::Result<Option<File>> {
    let argv: Vec<String> = std::env::args().collect();
    let cwd = std::env::current_dir().ok();
    let targets = parse_argv(&argv, cwd.as_deref()).targets;
    claim_in(&data_dir(), &targets)
}

fn claim_in(dir: &Path, targets: &[LaunchTarget]) -> io::Result<Option<File>> {
    fs::create_dir_all(dir.join("launches"))?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => return Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(err)) => return Err(err),
    }

    let file = tempfile::NamedTempFile::new_in(dir.join("launches"))?;
    let request = file.path().with_extension("json");
    let payload = serde_json::to_vec(targets)?;
    if payload.len() as u64 > MAX_LAUNCH_BYTES {
        return Err(io::Error::other("desktop launch arguments are too large"));
    }
    use std::io::Write as _;
    file.as_file().write_all(&payload)?;
    file.persist_noclobber(&request)?;

    let deadline = Instant::now() + Duration::from_secs(2);
    while request.exists() && Instant::now() < deadline {
        // If the old instance exits during the handoff, this launch takes its place
        // and opens its own arguments through the usual startup path.
        match lock.try_lock() {
            Ok(()) => {
                fs::remove_file(&request)?;
                return Ok(Some(lock));
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
            Err(TryLockError::Error(err)) => return Err(err),
        }
    }
    Ok(None)
}

pub(crate) fn receive_launches() -> Vec<Vec<LaunchTarget>> {
    receive_from(&data_dir())
}

fn receive_from(dir: &Path) -> Vec<Vec<LaunchTarget>> {
    let Ok(entries) = fs::read_dir(dir.join("launches")) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension()?.to_str()? == "json" && entry.file_type().ok()?.is_file())
                .then(|| (entry.metadata().and_then(|meta| meta.modified()).ok(), path))
        })
        .collect();
    entries.sort_unstable();
    entries
        .into_iter()
        .filter_map(|(_, path)| {
            let request = File::open(&path)
                .ok()
                .and_then(|file| serde_json::from_reader(file.take(MAX_LAUNCH_BYTES)).ok());
            fs::remove_file(path).ok()?;
            request
        })
        .collect()
}

pub(crate) fn clipboard_image() -> Result<Option<Vec<u8>>, String> {
    use image::{ExtendedColorType, ImageEncoder};

    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let img = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(None),
        Err(err) => return Err(err.to_string()),
    };
    let width = u32::try_from(img.width).map_err(|_| "Clipboard image is too wide")?;
    let height = u32::try_from(img.height).map_err(|_| "Clipboard image is too tall")?;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&img.bytes, width, height, ExtendedColorType::Rgba8)
        .map_err(|err| err.to_string())?;
    Ok(Some(png))
}

pub(crate) async fn notify(title: &str, body: &str) {
    let mut notification = notify_rust::Notification::new();
    notification.appname("quack").summary(title).body(body);
    #[cfg(target_os = "linux")]
    let result = notification.show_async().await.map(|_| ());
    #[cfg(not(target_os = "linux"))]
    let result = tokio::task::spawn_blocking(move || notification.show().map(|_| ()))
        .await
        .map_err(|err| err.to_string())
        .and_then(|result| result.map_err(|err| err.to_string()));
    if let Err(err) = result {
        tracing::debug!(%err, "desktop notification unavailable");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secondary_instance_forwards_the_exact_session_target() {
        let dir = tempfile::tempdir().expect("isolated desktop state");
        let primary = claim_in(dir.path(), &[]).expect("claim").expect("primary");
        let targets = vec![LaunchTarget {
            path: dir.path().join("workspace").display().to_string(),
            resume: Some("saved-session".to_owned()),
            continue_latest: false,
            focus: true,
        }];
        let result = std::thread::scope(|scope| {
            let secondary = scope.spawn(|| claim_in(dir.path(), &targets));
            let deadline = Instant::now() + Duration::from_secs(2);
            let received = loop {
                let received = receive_from(dir.path());
                if !received.is_empty() || Instant::now() >= deadline {
                    break received;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            assert!(
                secondary
                    .join()
                    .expect("secondary thread")
                    .expect("forward launch")
                    .is_none()
            );
            received
        });
        assert_eq!(result, vec![targets]);
        drop(primary);
        assert!(
            claim_in(dir.path(), &[])
                .expect("claim after close")
                .is_some()
        );
    }
}
