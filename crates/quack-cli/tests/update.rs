//! End-to-end checks for `quack update` when no update source is configured.

use std::path::Path;
use std::process::{Command, Output};

fn run_update(bin: &Path, root: &Path, defaults: Option<&Path>, user_config: &str) -> Output {
    let user = root.join("config");
    std::fs::create_dir_all(&user).expect("mkdir config");
    std::fs::write(user.join("config.toml"), user_config).expect("write config.toml");

    let mut command = Command::new(bin);
    command.current_dir(root).env_clear();
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    match defaults {
        Some(dir) => {
            command.env("QUACK_DEFAULTS_DIR", dir);
        }
        None => {
            command.env("QUACK_DEFAULTS_DIR", "none");
        }
    }
    command
        .env("QUACK_CONFIG_DIR", &user)
        .env("QUACK_SYSTEM_DIR", root.join("system"))
        .env("QUACK_CACHE_DIR", root.join("cache"))
        .env("QUACK_DATA_DIR", root.join("data"))
        .arg("update")
        .output()
        .expect("run quack update")
}

fn copy_installed_binary(root: &Path) -> std::path::PathBuf {
    let src = Path::new(env!("CARGO_BIN_EXE_quack"));
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let dst = bin_dir.join(src.file_name().expect("binary filename"));
    std::fs::copy(src, &dst).expect("copy quack binary");
    dst
}

fn expected_script_command(plucked: bool) -> &'static str {
    if cfg!(windows) {
        if plucked {
            "& ([scriptblock]::Create((irm https://github.com/ClackStack/quack/releases/latest/download/install.ps1))) -Plucked"
        } else {
            "irm https://github.com/ClackStack/quack/releases/latest/download/install.ps1 | iex"
        }
    } else if plucked {
        "curl -fsSL https://github.com/ClackStack/quack/releases/latest/download/install.sh | sh -s -- --plucked"
    } else {
        "curl -fsSL https://github.com/ClackStack/quack/releases/latest/download/install.sh | sh"
    }
}

#[test]
fn update_without_source_prints_plucked_manual_command_for_plucked_install() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = copy_installed_binary(tmp.path());

    let defaults = tmp.path().join("defaults");
    std::fs::create_dir_all(defaults.join("providers.d")).expect("mkdir providers.d");
    std::fs::create_dir_all(defaults.join("profiles.d")).expect("mkdir profiles.d");
    std::fs::write(
        defaults.join("providers.d").join("ollama.toml"),
        "base_url = \"http://127.0.0.1:11434\"\n",
    )
    .expect("write ollama.toml");

    let out = run_update(&bin, tmp.path(), Some(&defaults), "");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(stdout.is_empty(), "unexpected stdout: {stdout}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        vec![
            "error: no update source is set · set updates.url",
            &format!(
                "  help: to update manually, run: {}",
                expected_script_command(true)
            ),
        ],
        "stderr:\n{stderr}"
    );
}

#[test]
fn update_without_source_prints_standard_manual_command_when_not_plucked() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = copy_installed_binary(tmp.path());

    // No defaults bundle at all.
    let out = run_update(&bin, tmp.path(), None, "");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        vec![
            "error: no update source is set · set updates.url",
            &format!(
                "  help: to update manually, run: {}",
                expected_script_command(false)
            ),
        ],
        "stderr:\n{stderr}"
    );

    // Full defaults bundle (with hosted provider + config.toml), but user cleared updates.url.
    let defaults = tmp.path().join("full-defaults");
    std::fs::create_dir_all(defaults.join("providers.d")).expect("mkdir providers.d");
    std::fs::write(
        defaults.join("providers.d").join("openai.toml"),
        "base_url = \"https://api.openai.com/v1\"\n",
    )
    .expect("write openai.toml");
    std::fs::write(
        defaults.join("config.toml"),
        "[updates]\nurl = \"https://github.com/ClackStack/quack/releases/latest\"\n",
    )
    .expect("write defaults config.toml");

    let out = run_update(
        &bin,
        tmp.path(),
        Some(&defaults),
        "[updates]\nurl = \"  \"\n",
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        vec![
            "error: no update source is set · set updates.url",
            &format!(
                "  help: to update manually, run: {}",
                expected_script_command(false)
            ),
        ],
        "stderr:\n{stderr}"
    );
}

#[test]
fn update_from_target_dir_without_source_mentions_building_from_source() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = Path::new(env!("CARGO_BIN_EXE_quack"));
    let out = run_update(bin, tmp.path(), None, "");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        vec![
            "error: no update source is set · set updates.url",
            "  help: to update manually, pull and build from source again",
        ],
        "stderr:\n{stderr}"
    );
}

#[test]
fn update_error_with_configured_source_does_not_print_missing_source_hint() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = copy_installed_binary(tmp.path());
    let out = run_update(
        &bin,
        tmp.path(),
        None,
        "[network]\noffline = true\n[updates]\nurl = \"https://releases.example/latest\"\n",
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(stderr.contains("offline"), "stderr:\n{stderr}");
    assert!(
        !stderr.contains("to update manually"),
        "should not print missing-source hint when a source is configured:\n{stderr}"
    );
}
