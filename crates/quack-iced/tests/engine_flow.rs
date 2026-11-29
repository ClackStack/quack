//! End-to-end integration test driving a real `quack-core` engine through
//! `quack-gui::Registry` into `quack_iced::session::SessionState` against a
//! local wiremock server (never touching real config or calling live models).

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use quack_config::{LoadOptions, Loaded, load_with};
use quack_core::Resume;
use quack_gui::registry::Loader;
use quack_gui::{Payload, Registry, Sink, TabMessage};
use quack_iced::domain::{JobCategory, describe_job};
use quack_iced::session::{SessionState, TranscriptItem};
use quack_protocol::{
    ApprovalDecision, ApprovalPolicy, Event, InputItem, Op, TurnOverrides, WorkMode,
};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sse_raw(chunks: &[String]) -> ResponseTemplate {
    let body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body + "data: [DONE]\n\n")
}

fn isolated_workspace(root: &Path, base_url: &str) -> Loaded {
    let user = root.join("user");
    std::fs::create_dir_all(user.join("providers.d")).expect("mkdir providers.d");
    std::fs::write(
        user.join("providers.d").join("mock.toml"),
        format!("base_url = \"{base_url}/v1\"\nmodels = [\"tiny\"]\n"),
    )
    .expect("write mock provider");
    let mut vars: HashMap<String, OsString> = HashMap::new();
    vars.insert("QUACK_CONFIG_DIR".into(), user.into_os_string());
    for (k, sub) in [
        ("QUACK_SYSTEM_DIR", "system"),
        ("QUACK_DATA_DIR", "data"),
        ("QUACK_CACHE_DIR", "cache"),
    ] {
        vars.insert(k.into(), root.join(sub).into_os_string());
    }
    vars.insert("QUACK_DEFAULTS_DIR".into(), "none".into());
    let ws = root.join("ws");
    std::fs::create_dir_all(&ws).expect("mkdir ws");
    load_with(&move |k| vars.get(k).cloned(), &LoadOptions::new(ws)).expect("load config")
}

async fn next_msg(rx: &mut tokio::sync::mpsc::UnboundedReceiver<TabMessage>) -> TabMessage {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("tab message within 10s")
        .expect("channel open")
}

#[tokio::test]
async fn typed_ops_approval_and_diff_flow_through_session_state() {
    let server = MockServer::start().await;

    // Step 2: after tool result, reply with final prose.
    let final_reply = sse_raw(&[
        serde_json::json!({"choices":[{"delta":{"content":"Created `notes.txt` in the pond."}}]})
            .to_string(),
        serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":120,"completion_tokens":14}})
            .to_string(),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(final_reply)
        .mount(&server)
        .await;

    // Step 1: issue a `write` tool call that requires approval in Ask mode.
    let args = serde_json::json!({"path": "notes.txt", "content": "hello pond\n"}).to_string();
    let first_reply = sse_raw(&[
        serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"write","arguments":args}}]},"finish_reason":"tool_calls"}]}).to_string(),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(first_reply)
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = isolated_workspace(tmp.path(), &server.uri());
    let ws = loaded.dirs.workspace_root.clone();
    let loader: Loader = Arc::new(move |_| Ok(loaded.clone()));
    let registry = Registry::with_parts(loader, tmp.path().join("gui"));
    let client = registry.connect().await.expect("connect");

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let sink: Arc<dyn Sink> = Arc::new(move |m| {
        let _ = tx.send(m);
    });

    let tab = registry
        .open_for(client, ws.clone(), Resume::New, sink)
        .await
        .expect("open workspace");

    let mut session = SessionState::new(tab, ws.display().to_string());

    // Wait for StartupComplete so the session is ready.
    loop {
        let msg = next_msg(&mut rx).await;
        let is_done = matches!(
            &msg.payload,
            Payload::Event { event } if matches!(**event, Event::StartupComplete)
        );
        session.apply_payload(msg.payload);
        if is_done {
            break;
        }
    }
    assert!(!session.starting);
    assert_eq!(session.current_model.as_deref(), Some("mock/tiny"));

    // Switch to Edit + Ask so `write` raises an ApprovalRequest specimen plate.
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::SetWorkMode {
                mode: WorkMode::Edit,
            },
        )
        .await
        .expect("set edit mode");
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::SetApprovalPolicy {
                policy: ApprovalPolicy::Ask,
            },
        )
        .await
        .expect("set ask policy");

    session.push_user_message("Create notes.txt".into(), Vec::new(), Vec::new());
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::UserTurn {
                items: vec![InputItem::text("Create notes.txt")],
                overrides: TurnOverrides::default(),
            },
        )
        .await
        .expect("submit turn");

    // Drive events until the ApprovalRequest specimen plate arrives.
    loop {
        let msg = next_msg(&mut rx).await;
        session.apply_payload(msg.payload);
        if session.approval.is_some() {
            break;
        }
    }
    assert!(session.awaiting_decision());
    assert_eq!(describe_job(&session).category, JobCategory::Input);

    // Approve the write call.
    let pending = session.approval.take().expect("approval present");
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::ApprovalResponse {
                call_id: pending.call_id,
                decision: ApprovalDecision::AllowOnce,
            },
        )
        .await
        .expect("approve");

    // Drive events until TurnComplete.
    loop {
        let msg = next_msg(&mut rx).await;
        let done = matches!(
            &msg.payload,
            Payload::Event { event } if matches!(**event, Event::TurnComplete { .. })
        );
        session.apply_payload(msg.payload);
        if done {
            break;
        }
    }

    assert!(!session.is_busy());
    assert!(
        session.items.iter().any(|item| matches!(
            item,
            TranscriptItem::Assistant { text, .. } if text.contains("notes.txt")
        )),
        "expected assistant confirmation in transcript"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes.txt")).expect("written file"),
        "hello pond\n"
    );

    registry.close_all().await;
}
