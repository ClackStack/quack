//! Net-diff integration tests: edit aggregation, scope across resume, model notes,
//! and safe per-hunk rejection and whole-file revert.

mod common;

use std::sync::Arc;
use std::time::Duration;

use quack_core::protocol::{
    ApprovalDecision, DiffScope, Event, FileChangeStatus, InputItem, Op, TurnOverrides,
};
use quack_core::{Engine, Resume};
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

async fn auto_approve_turn(engine: &mut quack_core::EngineHandle, text: &str) -> Vec<Event> {
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text(text)],
            overrides: TurnOverrides::default(),
        })
        .await;
    let mut seen = Vec::new();
    loop {
        let ev = next_event(&mut engine.events).await;
        match &ev {
            Event::ApprovalRequest { call_id, .. } => {
                engine
                    .submit(Op::ApprovalResponse {
                        call_id: call_id.clone(),
                        decision: ApprovalDecision::AllowOnce,
                    })
                    .await;
            }
            Event::Error { error } => panic!("engine error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("turn aborted: {reason}"),
            Event::TurnComplete { .. } => {
                seen.push(ev);
                return seen;
            }
            _ => {}
        }
        seen.push(ev);
    }
}

async fn fetch_net_diff(
    engine: &mut quack_core::EngineHandle,
    scope: DiffScope,
) -> quack_core::protocol::NetDiffReport {
    engine.submit(Op::GetNetDiff { scope }).await;
    loop {
        match next_event(&mut engine.events).await {
            Event::NetDiff { report } => return *report,
            Event::Error { error } => panic!("net diff error: {}", error.message),
            _ => {}
        }
    }
}

#[tokio::test]
async fn net_diff_collapses_edits_rejects_hunk_notifies_model_and_survives_resume() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    let loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let ws = loaded.dirs.workspace_root.clone();
    let sample = ws.join("sample.txt");
    std::fs::write(
        &sample,
        "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\n",
    )
    .expect("seed file");

    // Turn 1: read sample.txt, then two writes to `sample.txt` (intermediate churn collapses to 2 net hunks).
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_w2"))
        .respond_with(common::sse_text("Updated sample.txt."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_w1"))
        .respond_with(common::sse_call(
            "call_w2",
            "write",
            serde_json::json!({
                "path": "sample.txt",
                "content": "L1_FINAL\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nL12_FINAL\n"
            }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_r1"))
        .respond_with(common::sse_call(
            "call_w1",
            "write",
            serde_json::json!({
                "path": "sample.txt",
                "content": "L1_TEMP\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\n"
            }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(common::sse_call(
            "call_r1",
            "read",
            serde_json::json!({ "path": "sample.txt" }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    let events = auto_approve_turn(&mut engine, "edit top and bottom").await;
    let summary = events.iter().find_map(|e| match e {
        Event::TurnComplete { diff_summary, .. } => *diff_summary,
        _ => None,
    });
    let summary = summary.expect("TurnComplete should include diff_summary");
    assert_eq!(summary.files, 1);
    assert_eq!(summary.adds, 2);
    assert_eq!(summary.dels, 2);

    let report = fetch_net_diff(&mut engine, DiffScope::LastTurn).await;
    assert_eq!(report.files.len(), 1);
    let file_diff = &report.files[0];
    assert_eq!(file_diff.path, "sample.txt");
    assert_eq!(file_diff.status, FileChangeStatus::Modified);
    assert_eq!(
        file_diff.hunks.len(),
        2,
        "net diff collapses intermediate edit into 2 hunks"
    );
    assert!(!file_diff.externally_modified);

    // Reject only the second hunk (L12_FINAL -> l12), leaving L1_FINAL intact.
    engine
        .submit(Op::RejectHunk {
            scope: DiffScope::LastTurn,
            path: "sample.txt".into(),
            hunk_id: file_diff.hunks[1].id.clone(),
            expected_disk_hash: file_diff.disk_hash,
        })
        .await;
    let updated = loop {
        match next_event(&mut engine.events).await {
            Event::NetDiff { report } => break *report,
            Event::Warning { message } => panic!("unexpected warning: {message}"),
            _ => {}
        }
    };
    assert_eq!(updated.files.len(), 1);
    assert_eq!(updated.files[0].hunks.len(), 1);
    let on_disk = std::fs::read_to_string(&sample).expect("read sample");
    assert!(on_disk.starts_with("L1_FINAL\n"));
    assert!(on_disk.ends_with("\nl12\n"));

    // Next turn's prompt should carry the bracketed note telling the model a hunk was rejected!
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("rejected a diff hunk in sample.txt"))
        .respond_with(common::sse_text("Got it, keeping l12."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    common::turn(&mut engine, "looks good otherwise").await;

    engine.shutdown().await;

    // Resume session and run a new editing turn on a second file: TurnId must NOT collide with Turn 1!
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_w3"))
        .respond_with(common::sse_text("Created extra.txt."))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("create extra"))
        .respond_with(common::sse_call(
            "call_w3",
            "write",
            serde_json::json!({ "path": "extra.txt", "content": "brand new\n" }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let loaded2 = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let mut resumed = Engine::spawn_with(Arc::new(loaded2), Resume::Latest);
    wait_startup(&mut resumed).await;

    auto_approve_turn(&mut resumed, "create extra").await;

    let last_turn = fetch_net_diff(&mut resumed, DiffScope::LastTurn).await;
    assert_eq!(
        last_turn
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec!["extra.txt"],
        "LastTurn after resume must only include the post-resume turn"
    );

    let session_diff = fetch_net_diff(&mut resumed, DiffScope::Session).await;
    assert_eq!(
        session_diff
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec!["extra.txt", "sample.txt"],
        "Session scope includes both pre-resume and post-resume files"
    );

    // Revert the newly created file completely via RevertDiffFile.
    let extra = &last_turn.files[0];
    resumed
        .submit(Op::RevertDiffFile {
            scope: DiffScope::LastTurn,
            path: "extra.txt".into(),
            expected_disk_hash: extra.disk_hash,
        })
        .await;
    let after_revert = loop {
        match next_event(&mut resumed.events).await {
            Event::NetDiff { report } => break *report,
            Event::Warning { message } => panic!("unexpected revert warning: {message}"),
            _ => {}
        }
    };
    assert!(!ws.join("extra.txt").exists());
    // Now only turn 1's sample.txt remains active.
    assert_eq!(
        after_revert
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec!["sample.txt"]
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn stale_review_actions_leave_external_edits_intact_and_refresh_the_diff() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    let loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let sample = loaded.dirs.workspace_root.join("sample.txt");
    let written = "agent edit\n";
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_create_sample"))
        .respond_with(common::sse_text("Created sample.txt."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(common::sse_call(
            "call_create_sample",
            "write",
            serde_json::json!({ "path": "sample.txt", "content": written }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;
    auto_approve_turn(&mut engine, "create a sample file").await;

    let scope = DiffScope::LastTurn;
    let original = fetch_net_diff(&mut engine, scope).await;
    let file = &original.files[0];
    assert!(file.disk_hash.is_some());
    assert!(!file.externally_modified);

    let external = "agent edit\nuser edit\n";
    std::fs::write(&sample, external).expect("edit file outside the engine");
    for op in [
        Op::RejectHunk {
            scope,
            path: file.path.clone(),
            hunk_id: file.hunks[0].id.clone(),
            expected_disk_hash: file.disk_hash,
        },
        Op::RevertDiffFile {
            scope,
            path: file.path.clone(),
            expected_disk_hash: file.disk_hash,
        },
    ] {
        engine.submit(op).await;
        let mut warned = false;
        let refreshed = loop {
            match next_event(&mut engine.events).await {
                Event::Warning { message } => {
                    warned |= message.contains(&file.path) && message.contains("changed on disk");
                }
                Event::NetDiff { report } => break *report,
                Event::Error { error } => panic!("unexpected review error: {}", error.message),
                _ => {}
            }
        };
        assert!(warned, "stale action should warn before refreshing");
        assert_eq!(
            std::fs::read_to_string(&sample).expect("read file"),
            external
        );
        assert_eq!(refreshed.scope, scope);
        assert_ne!(refreshed.fingerprint, original.fingerprint);
        assert_eq!(refreshed.files.len(), 1);
        let updated = &refreshed.files[0];
        assert_eq!(updated.path, file.path);
        assert!(updated.externally_modified);
        assert_ne!(updated.disk_hash, file.disk_hash);
        assert!(
            updated
                .hunks
                .iter()
                .flat_map(|h| &h.lines)
                .any(|l| l.text == "user edit")
        );
    }

    // Reinstating the agent's bytes should recover the original checkpointed diff.
    std::fs::write(&sample, written).expect("restore agent bytes");
    assert_eq!(fetch_net_diff(&mut engine, scope).await, original);
    engine.shutdown().await;
}
