//! Linux/WSL display checks and WSL-safe renderer/backend defaults.
//!
//! WSLg exposes both Wayland (`WAYLAND_DISPLAY`) and X11 (`DISPLAY`), but Mesa's
//! EGL/Zink probe under `wgpu` frequently fails or stalls before mapping a Wayland
//! window. When running under WSL without explicit user overrides, `quack-gui`
//! defaults to Iced's CPU `tiny-skia` renderer and X11 (`DISPLAY`) so the window
//! opens reliably out of the box (and keeps X11 window position and file drops).

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
use std::ffi::OsString;

/// Summary of any platform-specific startup defaults applied before Iced boots.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PlatformEnv {
    pub is_wsl: bool,
    pub set_iced_backend: Option<&'static str>,
    pub cleared_wayland_display: bool,
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn non_empty(get: &dyn Fn(&str) -> Option<OsString>, key: &str) -> bool {
    get(key).is_some_and(|v| !v.is_empty())
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn env_str(get: &dyn Fn(&str) -> Option<OsString>, key: &str) -> Option<String> {
    let val = get(key)?;
    let trimmed = val.to_string_lossy().trim().to_ascii_lowercase();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn is_falsy(get: &dyn Fn(&str) -> Option<OsString>, key: &str) -> bool {
    matches!(
        env_str(get, key).as_deref(),
        Some("0" | "false" | "no" | "off")
    )
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn is_truthy(get: &dyn Fn(&str) -> Option<OsString>, key: &str) -> bool {
    matches!(
        env_str(get, key).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Detect whether the current Linux environment is running inside WSL.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) fn detect_wsl(get: &dyn Fn(&str) -> Option<OsString>, osrelease: Option<&str>) -> bool {
    if non_empty(get, "WSL_DISTRO_NAME") || non_empty(get, "WSL_INTEROP") {
        return true;
    }
    osrelease.is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("microsoft") || lower.contains("wsl")
    })
}

/// Decide which WSL-safe overrides to apply without clobbering explicit user choices.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) fn plan_wsl_env(
    get: &dyn Fn(&str) -> Option<OsString>,
    osrelease: Option<&str>,
) -> PlatformEnv {
    let is_wsl = detect_wsl(get, osrelease);
    if !is_wsl || is_falsy(get, "QUACK_GUI_WSL_DEFAULTS") {
        return PlatformEnv {
            is_wsl,
            ..PlatformEnv::default()
        };
    }

    let set_iced_backend =
        (!non_empty(get, "ICED_BACKEND") && !non_empty(get, "WGPU_BACKEND")).then_some("tiny-skia");

    // Prefer WSLg's Xwayland bridge (`DISPLAY`) when available unless the user
    // explicitly opts into Wayland; X11 avoids WSLg Weston stalls and exposes
    // window position and drag-and-drop in Iced 0.14.
    let cleared_wayland_display = non_empty(get, "DISPLAY")
        && non_empty(get, "WAYLAND_DISPLAY")
        && !is_truthy(get, "QUACK_GUI_WAYLAND");

    PlatformEnv {
        is_wsl,
        set_iced_backend,
        cleared_wayland_display,
    }
}

/// Return an actionable startup error when no X11 or Wayland display is advertised.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) fn display_missing_error(
    get: &dyn Fn(&str) -> Option<OsString>,
    osrelease: Option<&str>,
) -> Option<String> {
    if non_empty(get, "DISPLAY") || non_empty(get, "WAYLAND_DISPLAY") {
        return None;
    }
    if detect_wsl(get, osrelease) {
        Some(
            "no graphical display found (DISPLAY and WAYLAND_DISPLAY are unset) · \
             update WSL (`wsl --update`) for WSLg, start a Windows X server with DISPLAY=:0, \
             or run the `quack` terminal UI"
                .to_owned(),
        )
    } else {
        Some(
            "no graphical display found (DISPLAY and WAYLAND_DISPLAY are unset) · \
             launch from an X11 or Wayland session, or run the `quack` terminal UI"
                .to_owned(),
        )
    }
}

/// Validate display availability and apply WSL-safe defaults before Iced or
/// logging spawns any worker threads.
///
/// Called only by `main` during single-threaded startup.
#[cfg(all(unix, not(target_os = "macos")))]
#[allow(unsafe_code)]
pub fn apply_platform_env() -> Result<PlatformEnv, String> {
    let get = |key: &str| std::env::var_os(key);
    let osrelease = if non_empty(&get, "WSL_DISTRO_NAME") || non_empty(&get, "WSL_INTEROP") {
        None
    } else {
        std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()
    };
    if let Some(error) = display_missing_error(&get, osrelease.as_deref()) {
        return Err(error);
    }
    let plan = plan_wsl_env(&get, osrelease.as_deref());
    // SAFETY: `main` calls this during single-threaded startup before logging,
    // Iced, tokio, or workspace engines spawn any threads.
    unsafe {
        if let Some(backend) = plan.set_iced_backend {
            std::env::set_var("ICED_BACKEND", backend);
        }
        if plan.cleared_wayland_display {
            std::env::remove_var("WAYLAND_DISPLAY");
        }
    }
    Ok(plan)
}

/// Windows and macOS always provide a native windowing stack.
#[cfg(not(all(unix, not(target_os = "macos"))))]
pub fn apply_platform_env() -> Result<PlatformEnv, String> {
    Ok(PlatformEnv::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), OsString::from(*v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn detects_wsl_from_env_or_kernel_release() {
        assert!(detect_wsl(&env(&[("WSL_DISTRO_NAME", "Ubuntu")]), None));
        assert!(detect_wsl(&env(&[("WSL_INTEROP", "/run/WSL/1")]), None));
        assert!(detect_wsl(
            &env(&[]),
            Some("5.15.167.4-microsoft-standard-WSL2")
        ));
        assert!(!detect_wsl(
            &env(&[("DISPLAY", ":0")]),
            Some("6.12.118+deb13-amd64")
        ));
    }

    #[test]
    fn wsl_defaults_prefer_tiny_skia_and_x11_when_display_is_present() {
        let plan = plan_wsl_env(
            &env(&[
                ("WSL_DISTRO_NAME", "Ubuntu"),
                ("DISPLAY", ":0"),
                ("WAYLAND_DISPLAY", "wayland-0"),
            ]),
            None,
        );
        assert_eq!(
            plan,
            PlatformEnv {
                is_wsl: true,
                set_iced_backend: Some("tiny-skia"),
                cleared_wayland_display: true,
            }
        );
    }

    #[test]
    fn wsl_defaults_keep_wayland_when_display_is_missing() {
        let plan = plan_wsl_env(
            &env(&[
                ("WSL_DISTRO_NAME", "Ubuntu"),
                ("WAYLAND_DISPLAY", "wayland-0"),
            ]),
            None,
        );
        assert_eq!(plan.set_iced_backend, Some("tiny-skia"));
        assert!(!plan.cleared_wayland_display);
    }

    #[test]
    fn wsl_defaults_respect_explicit_user_overrides() {
        let with_iced = plan_wsl_env(
            &env(&[
                ("WSL_DISTRO_NAME", "Ubuntu"),
                ("DISPLAY", ":0"),
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("ICED_BACKEND", "wgpu"),
                ("QUACK_GUI_WAYLAND", "1"),
            ]),
            None,
        );
        assert_eq!(with_iced.set_iced_backend, None);
        assert!(!with_iced.cleared_wayland_display);

        let with_wgpu = plan_wsl_env(
            &env(&[
                ("WSL_DISTRO_NAME", "Ubuntu"),
                ("DISPLAY", ":0"),
                ("WGPU_BACKEND", "gl"),
            ]),
            None,
        );
        assert_eq!(with_wgpu.set_iced_backend, None);

        let disabled = plan_wsl_env(
            &env(&[
                ("WSL_DISTRO_NAME", "Ubuntu"),
                ("DISPLAY", ":0"),
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("QUACK_GUI_WSL_DEFAULTS", "0"),
            ]),
            None,
        );
        assert_eq!(disabled.set_iced_backend, None);
        assert!(!disabled.cleared_wayland_display);
    }

    #[test]
    fn native_linux_leaves_environment_untouched() {
        let plan = plan_wsl_env(
            &env(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0")]),
            Some("6.12.118+deb13-amd64"),
        );
        assert_eq!(plan, PlatformEnv::default());
    }

    #[test]
    fn missing_display_reports_wsl_and_linux_guidance() {
        let wsl_err = display_missing_error(&env(&[("WSL_DISTRO_NAME", "Ubuntu")]), None)
            .expect("missing display on WSL");
        assert!(wsl_err.contains("WSLg"), "{wsl_err}");

        let linux_err = display_missing_error(&env(&[]), Some("6.12.118+deb13-amd64"))
            .expect("missing display on headless Linux");
        assert!(linux_err.contains("X11 or Wayland"), "{linux_err}");

        assert_eq!(
            display_missing_error(&env(&[("DISPLAY", ":0")]), None),
            None
        );
        assert_eq!(
            display_missing_error(&env(&[("WAYLAND_DISPLAY", "wayland-0")]), None),
            None
        );
    }
}
