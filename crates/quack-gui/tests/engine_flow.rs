//! End-to-end integration test driving a real `quack-core` engine through
//! `quack_gui::Registry` into `quack_gui::session::SessionState` against a
//! local wiremock server (never touching real config or calling live models).

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use quack_config::{LoadOptions, Loaded, load_with};
use quack_core::Resume;
use quack_gui::domain::{JobCategory, describe_job};
use quack_gui::registry::Loader;
use quack_gui::session::{SessionState, TranscriptItem};
use quack_gui::{Payload, Registry, Sink, TabMessage};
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

fn isolated_workspace(root: &Path, provider: &str, config: &str) -> Loaded {
    let user = root.join("user");
    std::fs::create_dir_all(user.join("providers.d")).expect("mkdir providers.d");
    std::fs::write(
        user.join("providers.d").join(format!("{provider}.toml")),
        config,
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
    let loaded = isolated_workspace(
        tmp.path(),
        "mock",
        &format!("base_url = \"{}/v1\"\nmodels = [\"tiny\"]\n", server.uri()),
    );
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

#[tokio::test]
async fn changing_default_large_model_updates_active_model_only_for_fresh_tab() {
    use quack_protocol::WriteScope;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_raw(&[
            serde_json::json!({"choices":[{"delta":{"content":"Ready."},"finish_reason":"stop"}]})
                .to_string(),
        ]))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = isolated_workspace(
        tmp.path(),
        "mock",
        &format!(
            "base_url = \"{}/v1\"\nmodels = [\"small\", \"big\"]\n",
            server.uri()
        ),
    );
    std::fs::write(
        loaded.dirs.user_config.join("config.toml"),
        "[model]\ndefault = \"mock/small\"\n",
    )
    .expect("write user config");
    let loaded = loaded.reload().expect("reload with default");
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

    loop {
        let msg = next_msg(&mut rx).await;
        let done = matches!(
            &msg.payload,
            Payload::Event { event } if matches!(**event, Event::StartupComplete)
        );
        session.apply_payload(msg.payload);
        if done {
            break;
        }
    }
    assert_eq!(session.current_model.as_deref(), Some("mock/small"));

    // Fresh tab: changing the default large model switches the active model too.
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::SaveSetting {
                key: "model.default".into(),
                value: "\"mock/big\"".into(),
                scope: WriteScope::User,
            },
        )
        .await
        .expect("save default on fresh tab");
    loop {
        let msg = next_msg(&mut rx).await;
        session.apply_payload(msg.payload);
        if session.current_model.as_deref() == Some("mock/big")
            && session
                .info
                .as_ref()
                .and_then(|i| i.default_model.as_deref())
                == Some("mock/big")
        {
            break;
        }
    }

    // Run a turn so the tab now has activity.
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::UserTurn {
                items: vec![InputItem::text("hello")],
                overrides: TurnOverrides::default(),
            },
        )
        .await
        .expect("submit turn");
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

    // Active tab: changing the default large model updates `default_model` but keeps `current_model`.
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::SaveSetting {
                key: "model.default".into(),
                value: "\"mock/small\"".into(),
                scope: WriteScope::User,
            },
        )
        .await
        .expect("save default on active tab");
    loop {
        let msg = next_msg(&mut rx).await;
        let saved = matches!(
            &msg.payload,
            Payload::Event { event }
                if matches!(&**event, Event::SettingSaved { key, .. } if key == "model.default")
        );
        session.apply_payload(msg.payload);
        if saved {
            break;
        }
    }
    assert_eq!(
        session
            .info
            .as_ref()
            .and_then(|i| i.default_model.as_deref()),
        Some("mock/small")
    );
    assert_eq!(session.current_model.as_deref(), Some("mock/big"));

    registry.close_all().await;
}

#[tokio::test]
async fn new_job_and_new_session_default_to_default_large_model_without_thinking_popup() {
    use quack_protocol::{ModelId, ProviderId};

    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = isolated_workspace(
        tmp.path(),
        "mock",
        &format!(
            "base_url = \"{}/v1\"\n\
             [[models]]\n\
             id = \"small\"\n\
             [[models]]\n\
             id = \"big\"\n\
             reasoning = {{ efforts = [\"low\", \"high\"] }}\n",
            server.uri()
        ),
    );
    std::fs::write(
        loaded.dirs.user_config.join("config.toml"),
        "[model]\ndefault = \"mock/big\"\n",
    )
    .expect("write user config");
    let loaded = loaded.reload().expect("reload with default");
    let ws = loaded.dirs.workspace_root.clone();
    let loader: Loader = Arc::new(move |_| Ok(loaded.reload().expect("reload")));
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
    loop {
        let msg = next_msg(&mut rx).await;
        let done = matches!(
            &msg.payload,
            Payload::Event { event } if matches!(**event, Event::StartupComplete)
        );
        session.apply_payload(msg.payload);
        if done {
            break;
        }
    }
    assert_eq!(session.current_model.as_deref(), Some("mock/big"));

    // Switch this session to `mock/small`.
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::SetModel {
                provider: ProviderId("mock".into()),
                model: ModelId("small".into()),
            },
        )
        .await
        .expect("switch model");
    loop {
        let msg = next_msg(&mut rx).await;
        session.apply_payload(msg.payload);
        if session.current_model.as_deref() == Some("mock/small") {
            break;
        }
    }

    // Opening a new job (separate tab) starts on `mock/big`, not the last used `mock/small`.
    let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
    let sink2: Arc<dyn Sink> = Arc::new(move |m| {
        let _ = tx2.send(m);
    });
    let tab2 = registry
        .open_for(client, ws.clone(), Resume::New, sink2)
        .await
        .expect("open new job");
    let mut session2 = SessionState::new(tab2, ws.display().to_string());
    loop {
        let msg = next_msg(&mut rx2).await;
        let done = matches!(
            &msg.payload,
            Payload::Event { event } if matches!(**event, Event::StartupComplete)
        );
        session2.apply_payload(msg.payload);
        if done {
            break;
        }
    }
    assert_eq!(session2.current_model.as_deref(), Some("mock/big"));

    // Starting a new session in-place (`/new`) on tab 1 resets back to `mock/big` without
    // triggering the manual model-switch thinking picker popup.
    let previous_id = session.session_id.clone();
    registry
        .send_typed_op_for(client, tab, Op::NewSession)
        .await
        .expect("new session");
    let mut popped_thinking = false;
    loop {
        let msg = next_msg(&mut rx).await;
        let configured = matches!(
            &msg.payload,
            Payload::Event { event } if matches!(**event, Event::SessionConfigured { .. })
        );
        let outcome = session.apply_payload(msg.payload);
        popped_thinking |= outcome.model_switched_with_efforts;
        if configured {
            break;
        }
    }
    assert_ne!(session.session_id, previous_id);
    assert_eq!(session.current_model.as_deref(), Some("mock/big"));
    assert!(
        !popped_thinking,
        "`/new` resetting to the default model should not open the thinking picker"
    );

    registry.close_all().await;
}

#[cfg(feature = "auth-chatgpt")]
#[tokio::test]
async fn chatgpt_sol_final_plan_opens_gui_review_and_can_be_accepted() {
    use quack_providers::login::Credentials;
    use serde_json::json;
    use wiremock::matchers::header;

    let server = MockServer::start().await;
    let access_token = "fixture-access";
    let authorization = format!("Bearer {access_token}");
    let commentary = "I checked the `docs directory.";
    let plan = "<proposed_plan>\n1. Add an example.\n2. Check the docs.</proposed_plan>";
    let message = |phase: &str, text: &str| {
        json!({"type":"message", "role":"assistant", "phase":phase,
            "content":[{"type":"output_text", "text":text}]})
    };
    let events = [
        json!({"type":"response.output_text.delta", "output_index":0, "delta":commentary}),
        json!({"type":"response.output_item.done", "output_index":0,
            "item":message("commentary", commentary)}),
        json!({"type":"response.output_text.delta", "output_index":1, "delta":"<proposed_"}),
        json!({"type":"response.output_text.delta", "output_index":1,
            "delta":plan.strip_prefix("<proposed_").expect("the remaining text")}),
        json!({"type":"response.output_item.done", "output_index":1,
            "item":message("final_answer", plan)}),
        json!({"type":"response.completed", "response":{"id":"resp_plan", "status":"completed",
            "output":[message("commentary", commentary), message("final_answer", plan)]}}),
    ];
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", authorization.as_str()))
        .and(body_string_contains(r#""model":"gpt-6.2-sol""#))
        .and(body_string_contains("Propose the docs change"))
        .respond_with(sse_raw(&events.map(|event| event.to_string())))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", authorization.as_str()))
        .and(body_string_contains("Carry out the plan above."))
        .respond_with(sse_raw(&[
            json!({"type":"response.output_text.delta", "delta":"Done."}).to_string(),
            json!({"type":"response.completed", "response":{"id":"resp_implementation"}})
                .to_string(),
        ]))
        .expect(1)
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let auth_dir = tmp.path().join("data").join("auth");
    std::fs::create_dir_all(&auth_dir).expect("create auth dir");
    let credentials = Credentials {
        client_id: "fixture-client".into(),
        access_token: access_token.into(),
        refresh_token: "fixture-refresh".into(),
        expires_at: u64::MAX,
        scopes: vec!["chatgpt.tokens.use.direct".into()],
        ..Credentials::default()
    };
    std::fs::write(
        auth_dir.join("chatgpt.json"),
        serde_json::to_vec(&credentials).expect("serialize mock credentials"),
    )
    .expect("save mock credentials");
    let mut loaded = isolated_workspace(
        tmp.path(),
        "chatgpt",
        &format!(
            "api = \"openai-responses\"\nbase_url = \"{0}/v1\"\n\
             auth = {{ type = \"chatgpt\", issuer = \"{0}\" }}\n\
             models = [{{ id = \"gpt-6.2-sol\", alias = \"sol\" }}]\n",
            server.uri()
        ),
    );
    loaded.settings.model.default = "chatgpt/sol".into();
    loaded.settings.permissions.work_mode = WorkMode::Plan;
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
    registry
        .send_typed_op_for(
            client,
            tab,
            Op::UserTurn {
                items: vec![InputItem::text("Propose the docs change")],
                overrides: TurnOverrides::default(),
            },
        )
        .await
        .expect("submit planning turn");
    complete_turn(&mut rx, &mut session).await;

    assert!(!session.is_busy());
    assert!(
        session.plan_review.is_some(),
        "Markdown in a commentary item must not hide the plan in the final answer"
    );
    assert_eq!(describe_job(&session).status_label, "Plan ready");
    let display = format!("{commentary}\n\n1. Add an example.\n2. Check the docs.");
    assert!(session.items.iter().any(|item| matches!(
        item, TranscriptItem::Assistant { text, streaming: false, .. } if text == &display
    )));
    let requests = server.received_requests().await.expect("requests");
    assert_eq!(
        requests
            .iter()
            .filter(|req| req.method.as_str() == "POST" && req.url.path() == "/v1/responses")
            .count(),
        1,
        "the implementation doesn't start before approval"
    );

    registry
        .send_typed_op_for(
            client,
            tab,
            Op::AcceptPlan {
                mode: String::new(),
                clear_context: false,
            },
        )
        .await
        .expect("accept the plan");
    complete_turn(&mut rx, &mut session).await;
    assert_eq!(session.work_mode, WorkMode::Edit);
    assert!(session.plan_review.is_none());
    let requests = server.received_requests().await.expect("requests");
    let followup = requests
        .iter()
        .find(|req| String::from_utf8_lossy(&req.body).contains("Carry out the plan above."))
        .expect("implementation request");
    let body: serde_json::Value = serde_json::from_slice(&followup.body).expect("request JSON");
    let input = body["input"].as_array().expect("Responses input");
    for (phase, text) in [("commentary", commentary), ("final_answer", plan)] {
        assert!(
            input
                .iter()
                .any(|item| item["phase"] == phase && item["content"] == text)
        );
    }
    registry.close_all().await;
}

#[cfg(feature = "auth-chatgpt")]
async fn complete_turn(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<TabMessage>,
    session: &mut SessionState,
) {
    loop {
        let msg = next_msg(rx).await;
        let done = match &msg.payload {
            Payload::Event { event } => match &**event {
                Event::TurnComplete { .. } => true,
                Event::TurnAborted { reason, .. } => panic!("turn aborted: {reason}"),
                Event::Error { error } => panic!("engine error: {}", error.message),
                _ => false,
            },
            _ => false,
        };
        session.apply_payload(msg.payload);
        if done {
            break;
        }
    }
}
