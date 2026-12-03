//! Mid-flight whisper steering (`Op::Steer`) integration tests:
//! injection at tool boundaries, coalescing, KV-prefix stability, idle fallback,
//! Pre-Egress Secret Shield scanning, and byte-identical `/resume` replay.

mod common;

use std::sync::Arc;
use std::time::Duration;

use quack_config::settings::SecretGuardMode;
use quack_core::protocol::{ApprovalDecision, Event, InputItem, Op, ReplayItem, TurnOverrides};
use quack_core::{Engine, Resume};
use serde_json::Value;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn next_event(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Event {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("event within 10s")
        .expect("event channel open")
}

async fn wait_startup(engine: &mut quack_core::EngineHandle) {
    loop {
        if matches!(next_event(&mut engine.events).await, Event::StartupComplete) {
            break;
        }
    }
}

async fn mount_models(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"data":[]}"#))
        .mount(server)
        .await;
}

#[tokio::test]
async fn steer_injects_after_tool_calls_preserves_prefix_and_replays_on_resume() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    // Step 2: only matches once the steer message is present after the tool result.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("\"role\":\"tool\""))
        .and(body_string_contains("edit v2 instead"))
        .and(body_string_contains("also keep tests green"))
        .respond_with(common::sse_text("Switched to v2 and kept tests green."))
        .mount(&server)
        .await;

    // Step 1: triggers a write call (which pauses on Ask approval so we can deterministically
    // submit two steers while the turn is actively running).
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(common::sse_call(
            "call_write_1",
            "write",
            serde_json::json!({ "path": "v1.txt", "content": "hello\n" }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("update the file")],
            overrides: TurnOverrides::default(),
        })
        .await;

    // Wait for the write approval request — the turn is now mid-flight inside run_tool_calls.
    let call_id = loop {
        match next_event(&mut engine.events).await {
            Event::ApprovalRequest { call_id, .. } => break call_id,
            Event::Error { error } => panic!("unexpected error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("unexpected abort: {reason}"),
            _ => {}
        }
    };

    // Send two steers while paused inside the tool call; they should coalesce into one injection.
    engine
        .submit(Op::Steer {
            text: "edit v2 instead".into(),
        })
        .await;
    engine
        .submit(Op::Steer {
            text: "also keep tests green".into(),
        })
        .await;

    // Approve the tool call so run_tool_calls finishes and the engine injects the coalesced steer.
    engine
        .submit(Op::ApprovalResponse {
            call_id,
            decision: ApprovalDecision::AllowOnce,
        })
        .await;

    let mut queued = Vec::new();
    let mut applied = Vec::new();
    let mut assistant = String::new();
    loop {
        match next_event(&mut engine.events).await {
            Event::SteerQueued { text, .. } => queued.push(text),
            Event::SteerApplied { text, .. } => applied.push(text),
            Event::AssistantDelta { text } => assistant.push_str(&text),
            Event::TurnComplete { .. } => break,
            Event::Error { error } => panic!("unexpected error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("unexpected abort: {reason}"),
            _ => {}
        }
    }

    assert_eq!(queued, vec!["edit v2 instead", "also keep tests green"]);
    assert_eq!(applied, vec!["edit v2 instead\n\nalso keep tests green"]);
    assert_eq!(assistant, "Switched to v2 and kept tests green.");

    // Verify prefix stability: request 2's messages strictly extend request 1's messages,
    // followed by assistant(tool_call) -> tool(result) -> user([User steer mid-turn]: ...).
    let reqs = common::bodies(&server).await;
    assert_eq!(reqs.len(), 2, "expected 2 model requests");
    let r1: Value = serde_json::from_str(&reqs[0]).expect("req1 json");
    let r2: Value = serde_json::from_str(&reqs[1]).expect("req2 json");
    let m1 = r1["messages"].as_array().expect("m1 array");
    let m2 = r2["messages"].as_array().expect("m2 array");
    assert_eq!(
        &m2[..m1.len()],
        &m1[..],
        "KV prefix must stay byte-identical"
    );
    assert_eq!(m2[m1.len()]["role"], "assistant");
    assert_eq!(m2[m1.len() + 1]["role"], "tool");
    assert_eq!(m2[m1.len() + 2]["role"], "user");
    let steer_wire = m2[m1.len() + 2]["content"].as_str().expect("steer string");
    assert!(steer_wire.contains("edit v2 instead"));
    assert!(steer_wire.contains("also keep tests green"));

    engine.shutdown().await;

    // Resume the session and verify ReplayItem::Steer is replayed AND a follow-up request
    // keeps the exact wire prefix including the steered Message::Nudge.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("follow up"))
        .respond_with(common::sse_text("All set."))
        .mount(&server)
        .await;

    let loaded2 = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let mut resumed = Engine::spawn_with(Arc::new(loaded2), Resume::Latest);
    let mut replayed_items = Vec::new();
    loop {
        match next_event(&mut resumed.events).await {
            Event::SessionResumed { items, .. } => replayed_items = items.into_vec(),
            Event::StartupComplete => break,
            Event::Error { error } => panic!("resume error: {}", error.message),
            _ => {}
        }
    }
    assert!(
        replayed_items
            .iter()
            .any(|i| matches!(i, ReplayItem::Steer { text } if text == "edit v2 instead\n\nalso keep tests green")),
        "expected ReplayItem::Steer in resumed transcript: {replayed_items:?}"
    );

    common::turn(&mut resumed, "follow up").await;
    let reqs_after = common::bodies(&server).await;
    assert_eq!(reqs_after.len(), 3);
    let r3: Value = serde_json::from_str(&reqs_after[2]).expect("req3 json");
    let m3 = r3["messages"].as_array().expect("m3 array");
    assert_eq!(
        &m3[..m2.len()],
        &m2[..],
        "resumed request must reproduce steered wire history byte-for-byte"
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn steer_when_idle_falls_back_to_user_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("quick question"))
        .respond_with(common::sse_text("Quick answer."))
        .mount(&server)
        .await;

    let loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    engine
        .submit(Op::Steer {
            text: "quick question".into(),
        })
        .await;

    let events = common::until_done(&mut engine).await;
    assert!(
        events.iter().any(|e| matches!(e, Event::UserTurnStarting)),
        "idle steer should seamlessly run as a user turn"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::AssistantDelta { text } if text.contains("Quick answer."))),
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn steer_is_scanned_by_secret_shield() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    // A synthetic high-confidence secret pattern (GitHub PAT format: ghp_ + 36 chars).
    let fake_secret = "ghp_SYNTHETICREVOKED00000000000000000000";

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(common::sse_text("Done safely."))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(common::sse_call(
            "call_write_secret",
            "write",
            serde_json::json!({ "path": "a.txt", "content": "hi\n" }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    loaded.settings.network.secret_guard = SecretGuardMode::Redact;
    loaded.settings.network.secret_guard_local = true;

    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("write a file")],
            overrides: TurnOverrides::default(),
        })
        .await;

    let call_id = loop {
        match next_event(&mut engine.events).await {
            Event::ApprovalRequest { call_id, .. } => break call_id,
            Event::Error { error } => panic!("unexpected error: {}", error.message),
            _ => {}
        }
    };

    engine
        .submit(Op::Steer {
            text: format!("use token {fake_secret} for tests"),
        })
        .await;
    engine
        .submit(Op::ApprovalResponse {
            call_id,
            decision: ApprovalDecision::AllowOnce,
        })
        .await;

    let events = common::until_done(&mut engine).await;
    let applied_text = events.iter().find_map(|e| match e {
        Event::SteerApplied { text, .. } => Some(text.clone()),
        _ => None,
    });
    let applied_text = applied_text.expect("steer should be applied after redaction");
    assert!(
        !applied_text.contains(fake_secret),
        "raw secret must be redacted from applied steer: {applied_text}"
    );

    let reqs = common::bodies(&server).await;
    assert_eq!(reqs.len(), 2);
    assert!(
        !reqs[1].contains(fake_secret),
        "raw secret must never leave over HTTP"
    );
    engine.shutdown().await;
}
