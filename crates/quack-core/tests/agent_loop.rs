//! A full turn against a mock OpenAI-compatible server: tool call → approval → result → answer.

mod common;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use quack_config::{LoadOptions, Loaded, load_with};
use quack_core::protocol::{
    ApprovalDecision, ApprovalRequest, Event, InputItem, ModelId, Op, ProviderId, ReplayItem,
    TurnOverrides,
};
use quack_core::{Engine, Resume};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sse(chunks: &[&str]) -> ResponseTemplate {
    let body: String = chunks
        .iter()
        .map(|c| format!("data: {c}\n\n"))
        .collect::<String>()
        + "data: [DONE]\n\n";
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

fn workspace(root: &Path, base_url: &str) -> Loaded {
    workspace_with(root, base_url, "[\"tiny\"]")
}

fn workspace_with(root: &Path, base_url: &str, models: &str) -> Loaded {
    let toml = format!("base_url = \"{base_url}/v1\"\nmodels = {models}\n");
    workspace_with_provider(root, Some(&toml))
}

fn workspace_with_provider(root: &Path, provider_toml: Option<&str>) -> Loaded {
    let user = root.join("user");
    std::fs::create_dir_all(user.join("providers.d")).expect("mkdir");
    let provider = user.join("providers.d").join("mock.toml");
    match provider_toml {
        // The short provider form: no api, no model list beyond one id.
        Some(body) => std::fs::write(&provider, body).expect("provider"),
        None => {
            let _ = std::fs::remove_file(&provider);
        }
    }
    let mut vars: HashMap<String, OsString> = HashMap::new();
    vars.insert("QUACK_CONFIG_DIR".into(), user.into_os_string());
    for (k, sub) in [
        ("QUACK_SYSTEM_DIR", "system"),
        ("QUACK_DATA_DIR", "data"),
        ("QUACK_CACHE_DIR", "cache"),
    ] {
        vars.insert(k.into(), root.join(sub).into_os_string());
    }
    vars.insert(
        "QUACK_DEFAULTS_DIR".into(),
        common::editing_defaults(root).into_os_string(),
    );
    let ws = root.join("ws");
    std::fs::create_dir_all(&ws).expect("mkdir");
    load_with(&move |k| vars.get(k).cloned(), &LoadOptions::new(ws)).expect("load")
}

async fn collect_startup(mut loaded: Loaded, resume: Resume) -> (bool, Vec<String>) {
    // Isolate resume-warning checks from the unsandboxed-OS startup notice (e.g. Windows).
    loaded.settings.sandbox.mode = quack_config::settings::SandboxMode::Off;
    let mut engine = Engine::spawn_with(Arc::new(loaded), resume);
    let mut configured = false;
    let mut warnings = Vec::new();
    loop {
        match next(&mut engine.events).await {
            Event::SessionConfigured { session } if session.model.is_some() => {
                configured = true;
            }
            Event::Warning { message } => warnings.push(message),
            Event::SessionResumeFailed { reason } => warnings.push(reason),
            Event::Error { error } => panic!("unexpected error: {}", error.message),
            Event::StartupComplete => break,
            _ => {}
        }
    }
    engine.shutdown().await;
    (configured, warnings)
}

async fn mount_models(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"data":[]}"#))
        .mount(server)
        .await;
}

/// Runs one mock turn and shuts down so a saved session exists on disk; returns its id.
async fn save_one_session(loaded: Loaded, server: &MockServer) -> String {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Saved."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(server)
        .await;
    let mut engine = Engine::spawn(Arc::new(loaded));
    let session_id = loop {
        match next(&mut engine.events).await {
            Event::SessionConfigured { session } => break session.id.0,
            Event::StartupComplete => panic!("startup finished without SessionConfigured"),
            _ => {}
        }
    };
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("hello")],
            overrides: TurnOverrides::default(),
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::TurnComplete { .. } => break,
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            Event::Error { error } => panic!("error: {}", error.message),
            _ => {}
        }
    }
    engine.shutdown().await;
    session_id
}

#[track_caller]
fn next(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> impl Future<Output = Event> {
    let caller = std::panic::Location::caller();
    async move {
        tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .unwrap_or_else(|_| panic!("no event within 10s at {caller}"))
            .expect("channel open")
    }
}

#[tokio::test]
async fn tool_call_with_approval_then_answer() {
    let server = MockServer::start().await;
    // Step 2: the request carries the tool result; the model answers.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("Created notes.txt"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Done."},"finish_reason":"stop"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":2}}"#,
        ]))
        .mount(&server)
        .await;
    // Step 1: the model asks to write a file.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"write","arguments":"{\"path\":\"notes.txt\","}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"hi\\n\"}"}}]},"finish_reason":"tool_calls"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    let ws = loaded.dirs.workspace_root.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("write notes")],
            overrides: TurnOverrides::default(),
        })
        .await;

    let mut text = String::new();
    let mut ended = None;
    loop {
        match next(&mut engine.events).await {
            Event::ApprovalRequest {
                call_id, request, ..
            } => {
                assert!(
                    matches!(&request, ApprovalRequest::Edit { path, diff } if path == "notes.txt" && diff.contains("+hi")),
                    "{request:?}"
                );
                engine
                    .submit(Op::ApprovalResponse {
                        call_id,
                        decision: ApprovalDecision::AllowOnce,
                    })
                    .await;
            }
            Event::ToolCallEnd { result, .. } => ended = Some(result),
            Event::AssistantDelta { text: t } => text.push_str(&t),
            Event::Error { error } => panic!("engine error: {}", error.message),
            Event::TurnComplete { usage, .. } => {
                assert_eq!(usage.completion_tokens, 2);
                break;
            }
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            _ => {}
        }
    }
    assert_eq!(text, "Done.");
    assert!(ended.is_some_and(|r| r.ok));
    assert_eq!(
        std::fs::read_to_string(ws.join("notes.txt")).expect("written"),
        "hi\n"
    );
    engine.shutdown().await;

    // Resume in a fresh engine: the transcript comes back, and the next request carries
    // the old history (the step-2 mock only matches when the tool result is present).
    let loaded = workspace(tmp.path(), &server.uri());
    let mut engine = Engine::spawn_with(Arc::new(loaded), Resume::Latest);
    let items = loop {
        if let Event::SessionResumed { items, .. } = next(&mut engine.events).await {
            break items;
        }
    };
    assert_eq!(
        items.first(),
        Some(&ReplayItem::User {
            text: "write notes".into()
        })
    );
    assert!(
        items
            .iter()
            .any(|i| matches!(i, ReplayItem::Tool { ok: true, .. }))
    );
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("thanks")],
            overrides: TurnOverrides::default(),
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::TurnComplete { .. } => break,
            Event::Error { error } => panic!("engine error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            _ => {}
        }
    }
    engine.shutdown().await;
}

#[tokio::test]
async fn tool_call_printed_as_text_is_promoted() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("secret-value"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"It says secret-value."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Reading.\n<tool_call>\n<function=read>\n<parameter=path>\nkey.txt\n</parameter>\n</function>\n</tool_call>"},"finish_reason":"stop"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    std::fs::write(loaded.dirs.workspace_root.join("key.txt"), "secret-value\n").expect("write");
    let mut engine = Engine::spawn(Arc::new(loaded));
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("what does key.txt say?")],
            overrides: TurnOverrides::default(),
        })
        .await;
    let mut rewritten = None;
    let mut tool_ok = false;
    let mut streamed = String::new();
    loop {
        match next(&mut engine.events).await {
            Event::AssistantDelta { text } => streamed.push_str(&text),
            Event::AssistantRewrite { text } => rewritten = Some(text),
            Event::ToolCallEnd { result, .. } => tool_ok = result.ok,
            Event::TurnComplete { .. } => break,
            Event::Error { error } => panic!("engine error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            _ => {}
        }
    }
    assert_eq!(rewritten.as_deref(), Some("Reading."));
    assert!(
        !streamed.contains("<tool_call>"),
        "raw call was streamed: {streamed}"
    );
    assert!(tool_ok);
    engine.shutdown().await;
}

#[tokio::test]
async fn switching_models_keeps_history() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains(r#""model":"big""#))
        .and(body_string_contains("first question"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"from big"},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains(r#""model":"small""#))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"from small"},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace_with(tmp.path(), &server.uri(), r#"["small", "big"]"#);
    let mut engine = Engine::spawn(Arc::new(loaded));
    let turn = |text: &str| Op::UserTurn {
        items: vec![InputItem::text(text)],
        overrides: TurnOverrides::default(),
    };
    async fn answer(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> String {
        let mut text = String::new();
        loop {
            match next(rx).await {
                Event::AssistantDelta { text: t } => text.push_str(&t),
                Event::TurnComplete { .. } => return text,
                Event::Error { error } => panic!("engine error: {}", error.message),
                Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
                _ => {}
            }
        }
    }
    engine.submit(turn("first question")).await;
    assert_eq!(answer(&mut engine.events).await, "from small");

    engine
        .submit(Op::SetModel {
            provider: ProviderId("mock".into()),
            model: ModelId("big".into()),
        })
        .await;
    loop {
        if let Event::SessionConfigured { session } = next(&mut engine.events).await
            && session.model.as_deref() == Some("mock/big")
        {
            break;
        }
    }
    // The big-model mock only answers when the earlier question is still in the history.
    engine.submit(turn("second")).await;
    assert_eq!(answer(&mut engine.events).await, "from big");
    engine.shutdown().await;
}

async fn turn(engine: &mut quack_core::EngineHandle, text: &str) {
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text(text)],
            overrides: TurnOverrides::default(),
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::TurnComplete { .. } => return,
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            Event::Error { error } => panic!("engine error: {}", error.message),
            _ => {}
        }
    }
}

#[tokio::test]
async fn new_list_resume_title_and_save_setting() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Hi."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    let user_config = loaded.dirs.user_config.join("config.toml");
    let mut engine = Engine::spawn(Arc::new(loaded));

    turn(&mut engine, "first question").await;
    engine
        .submit(Op::SetTitle {
            title: "alpha".into(),
        })
        .await;
    // Clients hear about the change, for the terminal's window title.
    loop {
        if let Event::SessionTitle { title } = next(&mut engine.events).await {
            assert_eq!(title.as_deref(), Some("alpha"));
            break;
        }
    }
    engine.submit(Op::NewSession).await;
    turn(&mut engine, "second question").await;

    engine.submit(Op::ListSessions).await;
    let sessions = loop {
        if let Event::SessionList { sessions } = next(&mut engine.events).await {
            break sessions;
        }
    };
    assert_eq!(sessions.len(), 2, "{sessions:?}");
    assert!(sessions[0].current && sessions[0].title == "second question");
    assert_eq!(sessions[1].title, "alpha");
    let id_0 = sessions[0].id.0.clone();
    let id_1 = sessions[1].id.0.clone();
    assert_eq!(id_0.len(), 12);
    assert_eq!(id_1.len(), 12);
    assert_ne!(id_0, id_1);
    assert!(!id_0.starts_with('0'), "{id_0}");
    assert!(!id_1.starts_with('0'), "{id_1}");

    engine
        .submit(Op::ResumeSession {
            id: quack_core::protocol::SessionId(id_1),
        })
        .await;
    let items = loop {
        match next(&mut engine.events).await {
            Event::SessionResumed { items, .. } => break items,
            Event::SessionResumeFailed { reason } => panic!("unexpected resume failure: {reason}"),
            Event::Error { error } => panic!("engine error: {}", error.message),
            _ => {}
        }
    };
    assert!(
        matches!(items.first(), Some(ReplayItem::User { text }) if text == "first question"),
        "{items:?}"
    );
    turn(&mut engine, "third question").await;
    let requests = server.received_requests().await.unwrap_or_default();
    let last = String::from_utf8_lossy(&requests.last().expect("request").body).into_owned();
    assert!(
        last.contains("first question") && !last.contains("second question"),
        "{last}"
    );

    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/tiny\"".into(),
            scope: quack_core::protocol::WriteScope::User,
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::SettingSaved { key, .. } => {
                assert_eq!(key, "model.default");
                break;
            }
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }
    let text = std::fs::read_to_string(&user_config).expect("config written");
    assert!(text.contains("default = \"mock/tiny\""), "{text}");
    engine.shutdown().await;

    // Also verify `Engine::spawn_with(..., Resume::Id(id))` (the CLI `-s` path).
    let mut resumed = Engine::spawn_with(
        Arc::new(workspace(tmp.path(), &server.uri())),
        Resume::Id(id_0),
    );
    let items = loop {
        match next(&mut resumed.events).await {
            Event::SessionResumed { items, .. } => break items,
            Event::SessionResumeFailed { reason } => panic!("unexpected resume failure: {reason}"),
            Event::StartupComplete => panic!("startup completed without resuming session"),
            _ => {}
        }
    };
    assert!(
        matches!(items.first(), Some(ReplayItem::User { text }) if text == "second question"),
        "{items:?}"
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn project_save_setting_refreshes_config_and_add_mcp_supports_project_scope() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    let project_dir = loaded.dirs.project.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    while !matches!(next(&mut engine.events).await, Event::StartupComplete) {}

    // Writing a project setting refreshes the engine's config snapshot so an immediate
    // user write sees the higher-priority project layer.
    engine
        .submit(Op::SaveSetting {
            key: "ui.theme".into(),
            value: "\"light\"".into(),
            scope: quack_core::protocol::WriteScope::Project,
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::SettingSaved { key, path, .. } => {
                assert_eq!(key, "ui.theme");
                assert_eq!(path, project_dir.join("config.toml").display().to_string());
                break;
            }
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }

    engine
        .submit(Op::SaveSetting {
            key: "ui.theme".into(),
            value: "\"dark\"".into(),
            scope: quack_core::protocol::WriteScope::User,
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::SettingSaved { key, note, .. } => {
                assert_eq!(key, "ui.theme");
                assert!(
                    note.as_deref().is_some_and(|n| n.contains("project")),
                    "expected override note referencing project layer, got {note:?}"
                );
                break;
            }
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }

    // `.quack/` now has `SettingsOnly` trust (from `ui.theme`), so MCP writes require explicit `trusted` approval.
    engine
        .submit(Op::TrustProject {
            decision: "trusted".into(),
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::ConfigReloaded => break,
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }

    engine
        .submit(Op::AddMcp {
            id: "proj-docs".into(),
            url: "https://docs.example.com/mcp".into(),
            command: String::new(),
            args: Vec::new(),
            bearer_env: None,
            bearer_token: None,
            scope: Some(quack_core::protocol::WriteScope::Project),
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::ConfigReloaded => break,
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }
    assert!(project_dir.join("mcp.d/proj-docs.toml").is_file());
    assert_eq!(
        engine.config().project,
        quack_config::ProjectStatus::Trusted
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn add_mcp_with_project_scope_on_clean_repo_creates_and_trusts() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    let project_dir = loaded.dirs.project.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    while !matches!(next(&mut engine.events).await, Event::StartupComplete) {}

    engine
        .submit(Op::AddMcp {
            id: "clean-mcp".into(),
            url: String::new(),
            command: "npx".into(),
            args: vec!["-y".into(), "clean-mcp".into()],
            bearer_env: None,
            bearer_token: None,
            scope: Some(quack_core::protocol::WriteScope::Project),
        })
        .await;
    loop {
        match next(&mut engine.events).await {
            Event::ConfigReloaded => break,
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }
    assert!(project_dir.join("mcp.d/clean-mcp.toml").is_file());
    assert_eq!(
        engine.config().project,
        quack_config::ProjectStatus::Trusted
    );
    engine.shutdown().await;
}

/// The plan belongs to its session: `/new` starts without it and `/resume` brings it back.
#[tokio::test]
async fn the_plan_follows_its_session() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"todo","arguments":"{\"items\":[{\"text\":\"fix the parser\",\"status\":\"in_progress\"}]}"}}]},"finish_reason":"tool_calls"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Hi."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut engine = Engine::spawn(Arc::new(workspace(tmp.path(), &server.uri())));
    let last = || async {
        let requests = server.received_requests().await.unwrap_or_default();
        String::from_utf8_lossy(&requests.last().expect("request").body).into_owned()
    };

    turn(&mut engine, "first question").await;
    assert!(last().await.contains("[~] fix the parser"));
    engine.submit(Op::NewSession).await;
    turn(&mut engine, "second question").await;
    assert!(!last().await.contains("fix the parser"));

    engine.submit(Op::ListSessions).await;
    let sessions = loop {
        if let Event::SessionList { sessions } = next(&mut engine.events).await {
            break sessions;
        }
    };
    engine
        .submit(Op::ResumeSession {
            id: sessions[1].id.clone(),
        })
        .await;
    let checklist = loop {
        match next(&mut engine.events).await {
            Event::Plan { checklist } => break checklist,
            Event::SessionResumeFailed { reason } => panic!("unexpected resume failure: {reason}"),
            Event::Error { error } => panic!("engine error: {}", error.message),
            _ => {}
        }
    };
    assert_eq!(checklist, "[~] fix the parser");
    turn(&mut engine, "third question").await;
    let body = last().await;
    assert!(
        body.contains("third question") && body.contains("[~] fix the parser"),
        "{body}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn an_empty_reply_is_nudged_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("Your last reply was empty"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Recovered."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"reasoning_content":"Hmm."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut engine = Engine::spawn(Arc::new(workspace(tmp.path(), &server.uri())));
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("hello")],
            overrides: TurnOverrides::default(),
        })
        .await;
    let (mut text, mut warnings) = (String::new(), Vec::new());
    loop {
        match next(&mut engine.events).await {
            Event::AssistantDelta { text: t } => text.push_str(&t),
            Event::Warning { message } if message.contains("empty response") => {
                warnings.push(message);
            }
            Event::TurnComplete { .. } => break,
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            _ => {}
        }
    }
    assert_eq!(text, "Recovered.");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let requests: Vec<_> = server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with("/chat/completions"))
        .collect();
    assert_eq!(requests.len(), 2);
    // The empty assistant message is not sent back.
    let body: serde_json::Value = serde_json::from_slice(&requests[1].body).expect("json");
    let roles: Vec<&str> = body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter_map(|m| m["role"].as_str())
        .collect();
    // The built-in generic profile supplies the system message.
    assert_eq!(roles, ["system", "user", "user"]);
    engine.shutdown().await;
}

#[tokio::test]
async fn a_stalled_reply_is_sent_again() {
    let server = MockServer::start().await;
    let reply = || sse(&[r#"{"choices":[{"delta":{"content":"Done."},"finish_reason":"stop"}]}"#]);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(reply().set_delay(Duration::from_secs(5)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(reply())
        .mount(&server)
        .await;
    // No provider retries: the stall reaches the engine, which sends the step again.
    let models = "[\"tiny\"]\n[http]\ntimeout_idle_secs = 1\nmax_retries = 0";
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut engine = Engine::spawn(Arc::new(workspace_with(tmp.path(), &server.uri(), models)));
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("hello")],
            overrides: TurnOverrides::default(),
        })
        .await;
    let (mut text, mut warnings) = (String::new(), Vec::new());
    loop {
        match next(&mut engine.events).await {
            Event::AssistantDelta { text: t } => text.push_str(&t),
            Event::Warning { message } if message.contains("sending the step again") => {
                warnings.push(message);
            }
            Event::Error { error } => panic!("error: {}", error.message),
            Event::TurnComplete { .. } => break,
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            _ => {}
        }
    }
    assert_eq!(text, "Done.");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("sending the step again"),
        "{warnings:?}"
    );
}

#[tokio::test]
async fn resume_latest_in_new_directory_emits_no_warning() {
    let server = MockServer::start().await;
    mount_models(&server).await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let (configured, warnings) =
        collect_startup(workspace(tmp.path(), &server.uri()), Resume::Latest).await;
    assert!(configured);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[tokio::test]
async fn resume_missing_id_warns_once_and_preserves_reason() {
    let server = MockServer::start().await;
    mount_models(&server).await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let (configured, warnings) = collect_startup(
        workspace(tmp.path(), &server.uri()),
        Resume::Id("missing-id".into()),
    )
    .await;
    assert!(configured);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("cannot resume:"),
        "expected resume failure warning, got {warnings:?}"
    );
}

#[tokio::test]
async fn resume_latest_warns_when_saved_session_is_unreadable() {
    let server = MockServer::start().await;
    mount_models(&server).await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    let session_id = save_one_session(loaded.clone(), &server).await;

    let (dir, entries) = quack_core::list_sessions(&loaded);
    let entry = entries
        .iter()
        .find(|e| e.id == session_id)
        .expect("saved session");
    std::fs::remove_file(dir.join(&entry.dir).join("events.jsonl")).expect("remove events.jsonl");

    let (configured, warnings) = collect_startup(loaded, Resume::Latest).await;
    assert!(configured);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("cannot read session "),
        "expected read failure warning, got {warnings:?}"
    );
}

#[tokio::test]
async fn resume_without_model_warns_only_when_something_exists_to_resume() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (configured, warnings) =
        collect_startup(workspace_with_provider(tmp.path(), None), Resume::Latest).await;
    assert!(!configured);
    assert!(warnings.is_empty(), "{warnings:?}");

    let (configured, warnings) = collect_startup(
        workspace_with_provider(tmp.path(), None),
        Resume::Id("missing-id".into()),
    )
    .await;
    assert!(!configured);
    assert_eq!(
        warnings,
        vec!["cannot resume: no model is ready".to_owned()]
    );

    let server = MockServer::start().await;
    save_one_session(workspace(tmp.path(), &server.uri()), &server).await;

    let (configured, warnings) =
        collect_startup(workspace_with_provider(tmp.path(), None), Resume::Latest).await;
    assert!(!configured);
    assert_eq!(
        warnings,
        vec!["cannot resume: no model is ready".to_owned()]
    );
}

#[tokio::test]
async fn read_only_tools_run_in_parallel_and_consecutive_target_failures_nudge() {
    let server = MockServer::start().await;
    // Step 5: final answer after seeing the 3rd failing edit nudge.
    Mock::given(method("POST"))
        .and(body_string_contains("failed 3 times in a row"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"content":"Stopped retrying."},"finish_reason":"stop"}]}"#,
        ]))
        .mount(&server)
        .await;
    // Step 4: 3rd failing edit on a.txt with yet another wrong old_string.
    Mock::given(method("POST"))
        .and(body_string_contains("miss-2"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"e3","function":{"name":"edit","arguments":"{\"path\":\"a.txt\",\"old_string\":\"miss-3\",\"new_string\":\"ok\"}"}}]},"finish_reason":"tool_calls"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // Step 3: 2nd failing edit on a.txt with a different wrong old_string.
    Mock::given(method("POST"))
        .and(body_string_contains("miss-1"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"e2","function":{"name":"edit","arguments":"{\"path\":\"a.txt\",\"old_string\":\"miss-2\",\"new_string\":\"ok\"}"}}]},"finish_reason":"tool_calls"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // Step 2: after both parallel reads succeed, 1st failing edit on a.txt.
    Mock::given(method("POST"))
        .and(body_string_contains("BETA_CONTENT"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"e1","function":{"name":"edit","arguments":"{\"path\":\"a.txt\",\"old_string\":\"miss-1\",\"new_string\":\"ok\"}"}}]},"finish_reason":"tool_calls"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // Step 1: two read-only calls emitted in one assistant turn.
    Mock::given(method("POST"))
        .respond_with(sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"r1","function":{"name":"read","arguments":"{\"path\":\"a.txt\"}"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"r2","function":{"name":"read","arguments":"{\"path\":\"b.txt\"}"}}]},"finish_reason":"tool_calls"}]}"#,
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri());
    std::fs::write(loaded.dirs.workspace_root.join("a.txt"), "ALPHA_CONTENT\n").expect("write a");
    std::fs::write(loaded.dirs.workspace_root.join("b.txt"), "BETA_CONTENT\n").expect("write b");

    let mut engine = Engine::spawn(Arc::new(loaded));
    engine
        .submit(Op::SetPermissionMode {
            mode: quack_core::protocol::PermissionMode::Allow,
        })
        .await;
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("read both then edit")],
            overrides: TurnOverrides::default(),
        })
        .await;

    let mut text = String::new();
    loop {
        match next(&mut engine.events).await {
            Event::AssistantDelta { text: t } => text.push_str(&t),
            Event::TurnComplete { .. } => break,
            Event::Error { error } => panic!("error: {}", error.message),
            Event::TurnAborted { reason, .. } => panic!("aborted: {reason}"),
            _ => {}
        }
    }
    assert_eq!(text, "Stopped retrying.");

    let posts: Vec<String> = server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with("/chat/completions"))
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    let step2 = &posts[1];
    let r1_pos = step2.find("\"tool_call_id\":\"r1\"").expect("r1 result");
    let r2_pos = step2.find("\"tool_call_id\":\"r2\"").expect("r2 result");
    assert!(
        r1_pos < r2_pos,
        "parallel read-only tool results must stay in original call order"
    );
    let last = posts.last().expect("last");
    assert!(
        last.contains("`edit` on `a.txt` has failed 3 times in a row"),
        "expected consecutive target-failure nudge: {last}"
    );
    engine.shutdown().await;
}
