//! The reminder is an ordinary history nudge, not a shell command or a new turn.
mod common;

use quack_core::{Engine, protocol::Event};
use std::sync::Arc;
use wiremock::{Mock, MockServer, matchers::method};

#[tokio::test]
async fn unverified_edit_gets_only_one_follow_up() {
    let server = MockServer::start().await;
    for response in [
        common::sse_call(
            "a",
            "write",
            serde_json::json!({"path":"main.rs", "content":"fn main() {}"}),
        ),
        common::sse_text("Done."),
        common::sse_text("Not tested."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("workspace");
    let mut config = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    config.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    let mut engine = Engine::spawn(Arc::new(config));
    let events = common::turn(&mut engine, "create main.rs").await;
    let requests = common::bodies(&server).await;
    assert_eq!(requests.len(), 3);
    assert!(requests[2].contains("No successful build"));
    assert!(events.iter().any(|e| matches!(e, Event::TurnProgress {metrics} if metrics.reminders == 1 && metrics.verification_attempts == 0)));
    engine.shutdown().await;
}

#[tokio::test]
async fn non_trivial_prod_edits_passing_existing_checks_trigger_falsifying_test_reminder() {
    let server = MockServer::start().await;
    for response in [
        common::sse_call(
            "a",
            "write",
            serde_json::json!({"path": "src/a.rs", "content": "pub fn a() -> u32 { 1 }\n"}),
        ),
        common::sse_call(
            "b",
            "write",
            serde_json::json!({"path": "src/b.rs", "content": "pub fn b() -> u32 { 2 }\n"}),
        ),
        common::sse_call(
            "c",
            "shell",
            serde_json::json!({"command": "cargo --version"}),
        ),
        common::sse_text("Done."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("workspace");
    let mut config = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    config.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    // Turn off all guards via declarative config: even unverified edits get zero follow-ups.
    config.settings.agent.guards.enabled = Some(false);
    let mut engine = Engine::spawn(Arc::new(config));
    let events = common::turn(&mut engine, "create a and b").await;
    let requests = common::bodies(&server).await;
    assert_eq!(requests.len(), 4);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::TurnProgress { metrics } if metrics.reminders > 0)),
        "disabled guards must suppress reminders: {events:?}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn passing_existing_check_after_multi_file_prod_edits_nudges_for_falsifying_test() {
    let python = if std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        "python3"
    } else if std::process::Command::new("python")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        "python"
    } else {
        return;
    };
    let server = MockServer::start().await;
    for response in [
        common::sse_call(
            "a",
            "write",
            serde_json::json!({"path": "a.py", "content": "def a():\n    return 1\n"}),
        ),
        common::sse_call(
            "b",
            "write",
            serde_json::json!({"path": "b.py", "content": "def b():\n    return 2\n"}),
        ),
        common::sse_call(
            "c",
            "shell",
            serde_json::json!({"command": format!("{python} -m compileall -q .")}),
        ),
        common::sse_text("Done."),
        common::sse_text("Existing coverage is sufficient."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("workspace");
    let mut config = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    config.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    config.settings.sandbox.mode = quack_config::settings::SandboxMode::Off;
    let mut engine = Engine::spawn(Arc::new(config));
    let events = common::turn(&mut engine, "implement a and b").await;
    let requests = common::bodies(&server).await;
    assert_eq!(requests.len(), 5);
    assert!(
        requests[4].contains("no new or updated test was recognised"),
        "expected falsifying-test nudge: {}",
        requests[4]
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::TurnProgress { metrics }
            if metrics.verification_attempts == 1
                && metrics.verification_passes == 1
                && metrics.reminders == 1
    )));
    engine.shutdown().await;
}

#[tokio::test]
async fn shell_file_patch_nudges_once_to_prefer_edit_tool() {
    let server = MockServer::start().await;
    let cmd = if cfg!(windows) {
        "Set-Content -Path patched.rs -Value 'fn main() {}'"
    } else {
        "printf 'fn main() {}\\n' > patched.rs"
    };
    let cmd2 = if cfg!(windows) {
        "Set-Content -Path patched2.rs -Value 'fn two() {}'"
    } else {
        "printf 'fn two() {}\\n' > patched2.rs"
    };
    for response in [
        common::sse_call("s1", "shell", serde_json::json!({"command": cmd})),
        common::sse_call("s2", "shell", serde_json::json!({"command": cmd2})),
        common::sse_text("Done."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("workspace");
    let mut config = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    config.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    config.settings.sandbox.mode = quack_config::settings::SandboxMode::Off;
    config.settings.agent.guards.verification_max_doses = Some(0);
    let mut engine = Engine::spawn(Arc::new(config));
    let events = common::turn(&mut engine, "patch via shell").await;
    let requests = common::bodies(&server).await;
    assert_eq!(requests.len(), 3);
    // First shell code edit injects the one-shot shell-patch nudge; second does not repeat it.
    assert!(
        requests[1].contains("this shell command modified workspace code files directly"),
        "expected shell-patch nudge in request 2: {}",
        requests[1]
    );
    assert!(requests[1].contains("Prefer `edit`"));
    let occurrences = requests[2]
        .matches("this shell command modified workspace code files directly")
        .count();
    assert_eq!(
        occurrences, 1,
        "shell_patch_max_doses=1 should inject at most one nudge"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::TurnProgress { metrics } if metrics.shell_patches == 2)),
        "{events:?}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn model_meter_and_max_timeout_reach_requests_and_respect_config() {
    let server = MockServer::start().await;
    for response in [
        common::sse_call("r1", "list_dir", serde_json::json!({})),
        common::sse_text("Listed."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("workspace");
    let mut config = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 100000 }]"#,
        "",
    );
    config.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    config.settings.tools.max_timeout_secs = 2400;
    let mut engine = Engine::spawn(Arc::new(config));
    common::turn(&mut engine, "list files").await;
    let requests = common::bodies(&server).await;
    assert_eq!(requests.len(), 2);
    assert!(
        requests[0].contains("maximum 2400s"),
        "max_timeout_secs must appear in shell tool description"
    );
    assert!(
        requests[1].contains("[meter] step 1/250"),
        "expected resource meter in tool result: {}",
        requests[1]
    );
    engine.shutdown().await;

    // Disabling `context.model_meter` omits the footer cleanly.
    let server2 = MockServer::start().await;
    for response in [
        common::sse_call("r1", "list_dir", serde_json::json!({})),
        common::sse_text("Listed."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server2)
            .await;
    }
    let tmp2 = tempfile::tempdir().expect("workspace");
    let mut config2 = common::workspace(tmp2.path(), &server2.uri(), r#"["tiny"]"#, "");
    config2.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    config2.settings.context.model_meter = false;
    let mut engine2 = Engine::spawn(Arc::new(config2));
    common::turn(&mut engine2, "list files").await;
    let requests2 = common::bodies(&server2).await;
    assert!(!requests2[1].contains("[meter]"));
    engine2.shutdown().await;
}
