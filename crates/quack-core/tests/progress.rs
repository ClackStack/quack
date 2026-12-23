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
