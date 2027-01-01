//! Fresh-session self-review and bounded repair (`/review`) integration tests:
//! isolated read-only context on the active model, Turn-1 review packet with diff,
//! zero pollution of the main KV prefix cache, `/stats` accounting, and single-pass
//! bounded repair on confirmed defects.

mod common;

use std::sync::Arc;
use std::time::Duration;

use quack_core::Engine;
use quack_core::protocol::{
    ApprovalDecision, DiffScope, Event, InputItem, Op, ReviewReport, ReviewSeverity, ReviewStatus,
    ReviewVerdict, TurnOverrides,
};
use serde_json::{Value, json};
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

async fn auto_approve_turn(engine: &mut quack_core::EngineHandle, text: &str) {
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text(text)],
            overrides: TurnOverrides::default(),
        })
        .await;
    loop {
        match next_event(&mut engine.events).await {
            Event::ApprovalRequest { call_id, .. } => {
                engine
                    .submit(Op::ApprovalResponse {
                        call_id,
                        decision: ApprovalDecision::AllowOnce,
                    })
                    .await;
            }
            Event::Error { error } => panic!("engine error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("turn aborted: {reason}"),
            Event::TurnComplete { .. } => return,
            _ => {}
        }
    }
}

async fn wait_review(engine: &mut quack_core::EngineHandle) -> ReviewReport {
    loop {
        if let Event::ReviewUpdated { report } = next_event(&mut engine.events).await
            && !matches!(report.status, ReviewStatus::Running)
        {
            return *report;
        }
    }
}

#[tokio::test]
async fn fresh_session_review_inspects_read_only_and_preserves_main_prefix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    let mut loaded = common::workspace(dir.path(), &server.uri(), r#"["tiny"]"#, "");
    loaded.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    loaded.settings.agent.guards.verification_max_doses = Some(0);

    // Turn 1: write lib.rs.
    let turn1_done = json!({
        "choices": [{"delta": {"content": "Implemented helper."}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10}
    });
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_write_lib"))
        .respond_with(common::sse_raw(&[turn1_done.to_string()]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("implement helper"))
        .respond_with(common::sse_call(
            "call_write_lib",
            "write",
            json!({"path": "lib.rs", "content": "pub fn double(x: i32) -> i32 { x * 2 }\n"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Review pass: first reads lib.rs in isolated context, then emits clean PASS verdict.
    let review_pass = json!({
        "choices": [{"delta": {"content": "<review_verdict status=\"pass\"><summary>Checked lib.rs; implementation is clean.</summary></review_verdict>"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 80, "completion_tokens": 25}
    });
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains(
            "fresh-session, independent code review",
        ))
        .and(body_string_contains("call_review_read"))
        .respond_with(common::sse_raw(&[review_pass.to_string()]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains(
            "fresh-session, independent code review",
        ))
        .respond_with(common::sse_call(
            "call_review_read",
            "read",
            json!({"path": "lib.rs"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    auto_approve_turn(&mut engine, "implement helper").await;

    engine
        .submit(Op::StartReview {
            scope: DiffScope::LastTurn,
            repair: false,
        })
        .await;
    let report = wait_review(&mut engine).await;
    assert_eq!(report.status, ReviewStatus::Ready);
    assert_eq!(report.verdict, ReviewVerdict::Pass);
    assert!(report.findings.is_empty());
    assert!(!report.repair_started);
    assert!(report.summary.contains("clean"), "{report:?}");

    // Verify review request had NO edit/write tools and carried the diff packet.
    let all_bodies = common::bodies(&server).await;
    assert_eq!(all_bodies.len(), 4);
    let review_req: Value = serde_json::from_str(&all_bodies[2]).expect("review req");
    let tool_names: Vec<&str> = review_req["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(tool_names.contains(&"read"), "{tool_names:?}");
    assert!(!tool_names.contains(&"edit"), "{tool_names:?}");
    assert!(!tool_names.contains(&"write"), "{tool_names:?}");
    assert!(
        all_bodies[2].contains("lib.rs"),
        "review packet includes diff"
    );

    // Verify `/stats` counted the review pass usage.
    engine.submit(Op::GetStats).await;
    let stats = loop {
        if let Event::Stats { report } = next_event(&mut engine.events).await {
            break *report;
        }
    };
    assert_eq!(stats.prompt_tokens, 180);
    assert_eq!(stats.completion_tokens, 35);

    // Follow-up main turn strictly extends pre-review history (zero review pollution).
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("follow up"))
        .respond_with(common::sse_text("Still clean."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    auto_approve_turn(&mut engine, "follow up").await;
    let after_bodies = common::bodies(&server).await;
    assert_eq!(after_bodies.len(), 5);
    let before_main: Value = serde_json::from_str(&after_bodies[1]).expect("before");
    let after_main: Value = serde_json::from_str(&after_bodies[4]).expect("after");
    let m_before = before_main["messages"].as_array().expect("m_before");
    let m_after = after_main["messages"].as_array().expect("m_after");
    assert_eq!(&m_after[..m_before.len()], &m_before[..]);
    assert!(!after_bodies[4].contains("review_verdict"));

    engine.shutdown().await;
}

#[tokio::test]
async fn review_with_repair_launches_one_bounded_repair_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    let mut loaded = common::workspace(dir.path(), &server.uri(), r#"["tiny"]"#, "");
    loaded.settings.permissions.mode = quack_config::settings::PermissionMode::Allow;
    loaded.settings.agent.guards.verification_max_doses = Some(0);

    // Turn 1: write buggy calc.rs.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_write_bug"))
        .respond_with(common::sse_text("Wrote calc.rs."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("write divide"))
        .respond_with(common::sse_call(
            "call_write_bug",
            "write",
            json!({"path": "calc.rs", "content": "pub fn div(a: i32, b: i32) -> i32 { a / b }\n"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Review pass reports division-by-zero defect.
    let defects = concat!(
        "<review_verdict status=\"defects\">\n",
        "<summary>div panics on b == 0.</summary>\n",
        "<finding severity=\"high\" file=\"calc.rs\" lines=\"1\" title=\"Division by zero\">\n",
        "Calling div(1, 0) panics instead of returning Option.\n",
        "</finding>\n",
        "</review_verdict>"
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains(
            "fresh-session, independent code review",
        ))
        .respond_with(common::sse_text(defects))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Bounded repair turn edits calc.rs and finishes.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_fix_bug"))
        .respond_with(common::sse_text("Fixed division by zero."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("confirmed defect(s)"))
        .respond_with(common::sse_call(
            "call_fix_bug",
            "edit",
            json!({
                "path": "calc.rs",
                "old_string": "pub fn div(a: i32, b: i32) -> i32 { a / b }",
                "new_string": "pub fn div(a: i32, b: i32) -> Option<i32> { a.checked_div(b) }"
            }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let ws = loaded.dirs.workspace_root.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    auto_approve_turn(&mut engine, "write divide").await;

    engine
        .submit(Op::StartReview {
            scope: DiffScope::Session,
            repair: true,
        })
        .await;
    let report = wait_review(&mut engine).await;
    assert_eq!(report.status, ReviewStatus::Ready);
    assert_eq!(report.verdict, ReviewVerdict::Defects);
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].severity, ReviewSeverity::High);
    assert!(report.repair_started);

    // Wait for the single bounded repair turn to complete.
    loop {
        match next_event(&mut engine.events).await {
            Event::TurnComplete { .. } => break,
            Event::TurnAborted { reason, .. } => panic!("repair aborted: {reason}"),
            Event::Error { error } => panic!("repair error: {}", error.message),
            _ => {}
        }
    }

    let fixed = std::fs::read_to_string(ws.join("calc.rs")).expect("calc.rs");
    assert!(fixed.contains("checked_div"), "{fixed}");
    // Exactly 5 requests: 2 (build) + 1 (review) + 2 (single bounded repair).
    assert_eq!(common::bodies(&server).await.len(), 5);
    engine.shutdown().await;
}
