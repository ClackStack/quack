use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::win_policy::RegistryPolicy;
use crate::{APP_NAME, ENV_PREFIX, PROJECT_DIR_NAME};

/// Source of environment variables. Injected so tests never mutate the process
/// environment (`set_var` is `unsafe` in edition 2024).
pub type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// A configuration layer, in precedence order (lowest first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LayerKind {
    /// The separately shipped defaults bundle (docs/plan/14-packaging-and-distribution.md).
    Defaults,
    System,
    User,
    Project,
}

impl LayerKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Defaults => "defaults",
            Self::System => "system",
            Self::User => "user",
            Self::Project => "project",
        }
    }
}

impl fmt::Display for LayerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Resolved directories for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Defaults bundle, if one is installed and not disabled.
    pub defaults: Option<PathBuf>,
    pub system: PathBuf,
    /// `QUACK_SYSTEM_DIR`, when set but not used because the platform's system layer holds
    /// a `[policy]`: a variable must not be able to step around an administrator's locks.
    pub ignored_system_dir: Option<PathBuf>,
    /// Machine-level policy read from `HKLM\SOFTWARE\Policies\quack` on Windows.
    pub registry_policy: RegistryPolicy,
    pub user_config: PathBuf,
    pub user_data: PathBuf,
    pub user_cache: PathBuf,
    /// The directory the harness was started in.
    pub cwd: PathBuf,
    /// The user's home directory; `None` when the environment does not say.
    pub home: Option<PathBuf>,
    /// Git root containing the cwd, or the cwd itself.
    pub workspace_root: PathBuf,
    /// `<workspace_root>/.quack`.
    pub project: PathBuf,
}

impl Dirs {
    /// Resolve directories from the real process environment.
    pub fn discover(cwd: &Path) -> Self {
        Self::discover_with(&|k| std::env::var_os(k), cwd)
    }

    pub fn discover_with(env: Env<'_>, cwd: &Path) -> Self {
        Self::discover_in(env, cwd, find_workspace_root(cwd))
    }

    pub(crate) fn discover_in(env: Env<'_>, cwd: &Path, workspace_root: PathBuf) -> Self {
        Self::discover_in_with_policy(env, cwd, workspace_root, crate::win_policy::read())
    }

    pub(crate) fn discover_in_with_policy(
        env: Env<'_>,
        cwd: &Path,
        workspace_root: PathBuf,
        registry_policy: RegistryPolicy,
    ) -> Self {
        let var = |name: &str| env(&format!("{ENV_PREFIX}{name}")).filter(|v| !v.is_empty());
        let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_default();
        let platform = platform_dirs(env, &home);

        let user_data = user_data_dir(env);
        let user_cache = user_cache_dir(env);
        let defaults = match var("DEFAULTS_DIR") {
            Some(v) if v == "none" => None,
            Some(v) => Some(PathBuf::from(v)),
            None => default_bundle_candidates(env, &home, &user_data)
                .into_iter()
                .find(|p| p.is_dir()),
        };
        let (system, ignored_system_dir) = system_dir_with_policy(
            var("SYSTEM_DIR").map(PathBuf::from),
            platform.system,
            &registry_policy,
        );
        Self {
            defaults,
            system,
            ignored_system_dir,
            registry_policy,
            user_config: var("CONFIG_DIR").map_or(platform.config, PathBuf::from),
            user_cache,
            user_data,
            project: workspace_root.join(PROJECT_DIR_NAME),
            cwd: cwd.to_path_buf(),
            home: Some(home).filter(|h| h.is_absolute()),
            workspace_root,
        }
    }

    pub fn layer_dir(&self, kind: LayerKind) -> Option<&Path> {
        match kind {
            LayerKind::Defaults => self.defaults.as_deref(),
            LayerKind::System => Some(&self.system),
            LayerKind::User => Some(&self.user_config),
            LayerKind::Project => Some(&self.project),
        }
    }

    pub fn log_dir(&self) -> PathBuf {
        self.user_cache.join("logs")
    }
}

/// The system layer's directory: a Windows HKLM `SystemDir` always pins it (immune to
/// both `%ProgramData%` and `QUACK_SYSTEM_DIR`); otherwise `requested` (from
/// `QUACK_SYSTEM_DIR`) wins unless `platform` holds a `[policy]` or `PolicyToml` is set.
fn system_dir_with_policy(
    requested: Option<PathBuf>,
    platform: PathBuf,
    registry: &RegistryPolicy,
) -> (PathBuf, Option<PathBuf>) {
    if let Some(pinned) = &registry.system_dir {
        let ignored = requested.filter(|r| r != pinned);
        return (pinned.clone(), ignored);
    }
    match requested {
        Some(r) if r != platform && (registry.policy_toml.is_some() || has_policy(&platform)) => {
            (platform, Some(r))
        }
        Some(r) => (r, None),
        None => (platform, None),
    }
}

#[cfg(test)]
fn system_dir(requested: Option<PathBuf>, platform: PathBuf) -> (PathBuf, Option<PathBuf>) {
    system_dir_with_policy(requested, platform, &RegistryPolicy::default())
}

/// Whether a layer directory's `config.toml` has a `[policy]` table.
fn has_policy(dir: &Path) -> bool {
    crate::diagnostic::read_text(&dir.join("config.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
        .is_some_and(|t| t.contains_key("policy"))
}

/// The user data directory alone, without looking at the workspace.
pub fn user_data_dir(env: Env<'_>) -> PathBuf {
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    env(&format!("{ENV_PREFIX}DATA_DIR"))
        .filter(|v| !v.is_empty())
        .map_or_else(|| platform_dirs(env, &home).data, PathBuf::from)
}

/// The user cache directory alone, without looking at the workspace.
pub fn user_cache_dir(env: Env<'_>) -> PathBuf {
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default();
    env(&format!("{ENV_PREFIX}CACHE_DIR"))
        .filter(|v| !v.is_empty())
        .map_or_else(|| platform_dirs(env, &home).cache, PathBuf::from)
}

struct PlatformDirs {
    system: PathBuf,
    config: PathBuf,
    data: PathBuf,
    cache: PathBuf,
}

/// XDG variables are only honoured when absolute, per the spec.
#[cfg(not(windows))]
fn xdg(env: Env<'_>, name: &str) -> Option<PathBuf> {
    env(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

#[cfg(windows)]
fn platform_dirs(env: Env<'_>, home: &Path) -> PlatformDirs {
    let dir = |name: &str, fallback: &[&str]| {
        env(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| fallback.iter().fold(home.to_path_buf(), |p, c| p.join(c)))
    };
    let local = dir("LOCALAPPDATA", &["AppData", "Local"]).join(APP_NAME);
    PlatformDirs {
        system: env("ProgramData")
            .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from)
            .join(APP_NAME),
        config: dir("APPDATA", &["AppData", "Roaming"]).join(APP_NAME),
        cache: local.join("cache"),
        data: local,
    }
}

#[cfg(target_os = "macos")]
fn platform_dirs(env: Env<'_>, home: &Path) -> PlatformDirs {
    // Terminal tools conventionally use ~/.config on macOS; Library is for data only.
    let support = home.join("Library").join("Application Support");
    PlatformDirs {
        system: PathBuf::from("/Library/Application Support").join(APP_NAME),
        config: xdg(env, "XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join(APP_NAME),
        data: xdg(env, "XDG_DATA_HOME").unwrap_or(support).join(APP_NAME),
        cache: xdg(env, "XDG_CACHE_HOME")
            .unwrap_or_else(|| home.join("Library").join("Caches"))
            .join(APP_NAME),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_dirs(env: Env<'_>, home: &Path) -> PlatformDirs {
    PlatformDirs {
        system: PathBuf::from("/etc").join(APP_NAME),
        config: xdg(env, "XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join(APP_NAME),
        data: xdg(env, "XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join(APP_NAME),
        cache: xdg(env, "XDG_CACHE_HOME")
            .unwrap_or_else(|| home.join(".cache"))
            .join(APP_NAME),
    }
}

/// Where an installed defaults bundle may live, most specific first.
fn default_bundle_candidates(env: Env<'_>, home: &Path, user_data: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let push_exe_dir = |out: &mut Vec<PathBuf>, exe_dir: &Path| {
        // Homebrew / tarball: <prefix>/bin/../share/quack/defaults
        if let Some(prefix) = exe_dir.parent() {
            out.push(prefix.join("share").join(APP_NAME).join("defaults"));
        }
        // MSI / zip: next to the executable
        out.push(exe_dir.join("defaults"));
    };
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        push_exe_dir(&mut out, &exe_dir);
    }
    #[cfg(unix)]
    if let Some(appimage) = env("APPIMAGE").filter(|v| !v.is_empty())
        && let Some(appimage_dir) = Path::new(&appimage).parent()
    {
        push_exe_dir(&mut out, appimage_dir);
    }
    if cfg!(unix) {
        out.push(PathBuf::from("/usr/share").join(APP_NAME).join("defaults"));
        out.push(
            PathBuf::from("/usr/local/share")
                .join(APP_NAME)
                .join("defaults"),
        );
    }
    #[cfg(target_os = "macos")]
    {
        out.push(
            PathBuf::from("/opt/homebrew/share")
                .join(APP_NAME)
                .join("defaults"),
        );
    }
    #[cfg(windows)]
    {
        let local = env("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                home.is_absolute()
                    .then(|| home.join("AppData").join("Local"))
            });
        if let Some(local) = local {
            out.push(local.join("Programs").join(APP_NAME).join("defaults"));
        }
    }
    out.push(user_data.join("defaults"));
    #[cfg(unix)]
    if home.is_absolute() {
        out.push(
            home.join(".local")
                .join("share")
                .join(APP_NAME)
                .join("defaults"),
        );
    }
    #[cfg(not(any(unix, windows)))]
    let _ = (env, home);
    out
}

/// The nearest ancestor of `cwd` containing `.git` (directory or worktree file), else `cwd`.
pub fn find_workspace_root(cwd: &Path) -> PathBuf {
    cwd.ancestors()
        .filter(|dir| !dir.as_os_str().is_empty())
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(cwd)
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn env_overrides_win() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = tmp.path().join("cfg");
        let sys = tmp.path().join("sys");
        let env = env_of(&[
            ("QUACK_CONFIG_DIR", cfg.to_str().unwrap_or_default()),
            ("QUACK_SYSTEM_DIR", sys.to_str().unwrap_or_default()),
            ("QUACK_DEFAULTS_DIR", "none"),
        ]);
        let dirs = Dirs::discover_with(&env, tmp.path());
        assert_eq!(dirs.user_config, cfg);
        assert_eq!(dirs.system, sys);
        assert_eq!(dirs.defaults, None);
    }

    #[test]
    fn system_dir_override_cannot_skip_a_policy() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let platform = tmp.path().join("etc");
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&platform).expect("mkdir");
        let file = platform.join("config.toml");

        // No system config, or one without a policy: the variable wins.
        assert_eq!(
            system_dir(Some(elsewhere.clone()), platform.clone()),
            (elsewhere.clone(), None)
        );
        std::fs::write(&file, "[model]\ndefault = \"a/b\"\n").expect("write");
        assert_eq!(
            system_dir(Some(elsewhere.clone()), platform.clone()),
            (elsewhere.clone(), None)
        );

        // A policy keeps the platform directory.
        std::fs::write(&file, "[policy]\nlocked = [\"network.offline\"]\n").expect("write");
        assert_eq!(
            system_dir(Some(elsewhere.clone()), platform.clone()),
            (platform.clone(), Some(elsewhere))
        );
        assert_eq!(system_dir(None, platform.clone()), (platform, None));
    }

    #[test]
    fn workspace_root_is_git_root() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let nested = tmp.path().join("a").join("b");
        std::fs::create_dir_all(&nested).expect("mkdir");
        std::fs::create_dir(tmp.path().join(".git")).expect("mkdir .git");
        assert_eq!(find_workspace_root(&nested), tmp.path());
        let dirs = Dirs::discover_with(&env_of(&[]), &nested);
        assert_eq!(dirs.project, tmp.path().join(".quack"));
    }

    #[test]
    fn workspace_root_ignores_empty_ancestor_on_relative_missing_path() {
        let missing = Path::new("~/not-a-real-folder");
        assert_eq!(find_workspace_root(missing), missing);
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn relative_xdg_is_ignored() {
        let env = env_of(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "relative")]);
        let dirs = Dirs::discover_with(&env, Path::new("/"));
        assert_eq!(dirs.user_config, Path::new("/home/u/.config/quack"));
    }

    #[cfg(unix)]
    #[test]
    fn appimage_and_home_local_candidates_resolve_shared_defaults() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let appimage_bin = tmp.path().join("opt").join("bin").join("quack-gui");
        let appimage_defaults = tmp
            .path()
            .join("opt")
            .join("share")
            .join(APP_NAME)
            .join("defaults");
        std::fs::create_dir_all(appimage_bin.parent().expect("parent")).expect("mkdir bin");
        std::fs::create_dir_all(&appimage_defaults).expect("mkdir appimage defaults");

        let home = tmp.path().join("home");
        let home_defaults = home
            .join(".local")
            .join("share")
            .join(APP_NAME)
            .join("defaults");
        std::fs::create_dir_all(&home_defaults).expect("mkdir home defaults");

        let user_data = tmp.path().join("data");
        let env_with_appimage = env_of(&[("APPIMAGE", appimage_bin.to_str().unwrap_or_default())]);
        let with_appimage = default_bundle_candidates(&env_with_appimage, &home, &user_data);
        assert!(with_appimage.contains(&appimage_defaults));
        assert!(with_appimage.contains(&home_defaults));
        let app_pos = with_appimage
            .iter()
            .position(|p| p == &appimage_defaults)
            .expect("appimage defaults");
        let user_pos = with_appimage
            .iter()
            .position(|p| p == &user_data.join("defaults"))
            .expect("user_data defaults");
        assert!(app_pos < user_pos);
    }

    #[cfg(windows)]
    #[test]
    fn windows_default_prefix_candidates_include_programs_quack() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let local = tmp.path().join("Local");
        let programs_defaults = local.join("Programs").join(APP_NAME).join("defaults");
        let env = env_of(&[("LOCALAPPDATA", local.to_str().unwrap_or_default())]);
        let candidates = default_bundle_candidates(&env, tmp.path(), &local.join(APP_NAME));
        assert!(candidates.contains(&programs_defaults));
    }
}
