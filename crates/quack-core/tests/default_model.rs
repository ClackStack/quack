//! Changing `model.default` adopts the new model immediately when the open session has
//! no activity yet, and leaves existing conversations untouched.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{bodies, sse_text, turn, workspace};
use quack_core::protocol::{Event, InputItem, Op, TurnOverrides, WorkMode, WriteScope};
use quack_core::{Engine, EngineHandle, Resume};
use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer};

async fn next(engine: &mut EngineHandle) -> Event {
    tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
        .await
        .expect("event within 10s")
        .expect("channel open")
}

async fn wait_startup(engine: &mut EngineHandle) -> String {
    let mut model = String::new();
    loop {
        match next(engine).await {
            Event::SessionConfigured { session } => model = session.model.unwrap_or_default(),
            Event::StartupComplete => return model,
            _ => {}
        }
    }
}

async fn wait_setting_saved(engine: &mut EngineHandle, expected_key: &str) -> Option<String> {
    loop {
        match next(engine).await {
            Event::SettingSaved { key, note, .. } if key == expected_key => return note,
            Event::Error { error } => panic!("unexpected engine error: {}", error.message),
            _ => {}
        }
    }
}

async fn wait_model(engine: &mut EngineHandle) -> String {
    loop {
        match next(engine).await {
            Event::SessionConfigured { session } => return session.model.unwrap_or_default(),
            Event::Error { error } => panic!("unexpected engine error: {}", error.message),
            _ => {}
        }
    }
}

fn set_user_default(root: &std::path::Path, model: &str) {
    let user = root.join("user");
    std::fs::create_dir_all(&user).expect("user config dir");
    std::fs::write(
        user.join("config.toml"),
        format!("[model]\ndefault = \"{model}\"\n"),
    )
    .expect("write user config");
}

async fn chat_models(server: &MockServer) -> Vec<String> {
    bodies(server)
        .await
        .into_iter()
        .filter_map(|body| {
            serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["model"].as_str().map(str::to_owned))
        })
        .collect()
}

#[tokio::test]
async fn changing_default_large_model_switches_active_model_on_fresh_session() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded.clone()));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/big\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);
    assert_eq!(wait_model(&mut engine).await, "mock/big");

    turn(&mut engine, "hello").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["big"]);

    // Subsequent launches also start on the newly adopted default model.
    let mut next_engine = Engine::spawn(Arc::new(loaded.reload().expect("reload")));
    assert_eq!(wait_startup(&mut next_engine).await, "mock/big");
    next_engine.shutdown().await;
}

#[tokio::test]
async fn changing_default_large_model_keeps_active_model_after_activity_and_switches_after_new() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big", "huge"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    // Activity occurs in the session.
    turn(&mut engine, "first message").await;

    // Changing the default large model must not switch mid-conversation.
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/big\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);
    turn(&mut engine, "second message").await;
    assert_eq!(chat_models(&server).await, ["small", "small"]);

    // Starting a fresh session with `/new` adopts the new default large model (`mock/big`),
    // and allows a further default change before activity to switch immediately too.
    engine.submit(Op::NewSession).await;
    assert_eq!(wait_model(&mut engine).await, "mock/big");

    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/huge\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);
    assert_eq!(wait_model(&mut engine).await, "mock/huge");

    turn(&mut engine, "fresh session message").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["small", "small", "huge"]);
}

#[tokio::test]
async fn changing_default_large_model_does_not_switch_on_resumed_session() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big"]"#, "");

    let mut first = Engine::spawn(Arc::new(loaded.clone()));
    assert_eq!(wait_startup(&mut first).await, "mock/small");
    turn(&mut first, "saved turn").await;
    first.shutdown().await;

    let mut resumed = Engine::spawn_with(Arc::new(loaded), Resume::Latest);
    assert_eq!(wait_startup(&mut resumed).await, "mock/small");

    resumed
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/big\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(
        wait_setting_saved(&mut resumed, "model.default").await,
        None
    );

    turn(&mut resumed, "continue saved session").await;
    resumed.shutdown().await;

    assert_eq!(chat_models(&server).await, ["small", "small"]);
}

#[tokio::test]
async fn project_default_switches_fresh_session_without_leaking_last_model() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(
        tmp.path(),
        &server.uri(),
        r#"["small", "proj", "user2"]"#,
        "",
    );
    let user_data = loaded.dirs.user_data.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    // Project-scoped default switches the active model without touching global `last_model`.
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/proj\"".into(),
            scope: WriteScope::Project,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);
    assert_eq!(wait_model(&mut engine).await, "mock/proj");
    assert_eq!(quack_config::last_model(&user_data), None);

    // Saving a user default while the project layer overrides it must not switch away.
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/user2\"".into(),
            scope: WriteScope::User,
        })
        .await;
    let note = wait_setting_saved(&mut engine, "model.default").await;
    assert!(
        note.as_deref().is_some_and(|n| n.contains("project")),
        "expected project override note, got {note:?}"
    );

    // Clearing the project override exposes the user default and switches to it.
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "null".into(),
            scope: WriteScope::Project,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);
    assert_eq!(wait_model(&mut engine).await, "mock/user2");

    turn(&mut engine, "check active model").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["user2"]);
}

#[tokio::test]
async fn unavailable_default_model_warns_and_keeps_active_model() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"missing/other\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);

    let warning = loop {
        match next(&mut engine).await {
            Event::Warning { message } => break message,
            Event::Error { error } => panic!("expected warning, got error: {}", error.message),
            _ => {}
        }
    };
    assert!(
        warning.contains("could not switch active model"),
        "{warning}"
    );

    turn(&mut engine, "still works").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["small"]);
}

#[tokio::test]
async fn fresh_session_in_plan_mode_with_planner_updates_editor_model() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let user = tmp.path().join("user");
    std::fs::create_dir_all(&user).expect("user dir");
    std::fs::write(
        user.join("config.toml"),
        "[model]\ndefault = \"mock/small\"\nplanner = \"mock/plan\"\n",
    )
    .expect("config");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big", "plan"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    // Enter plan mode before any activity: the planner becomes active.
    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Plan,
        })
        .await;
    assert_eq!(wait_model(&mut engine).await, "mock/plan");

    // Changing the default large model updates the saved editor model without displacing the planner.
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/big\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);

    // Leaving plan mode settles on the new default large model.
    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Edit,
        })
        .await;
    loop {
        if wait_model(&mut engine).await == "mock/big" {
            break;
        }
    }

    turn(&mut engine, "edit with new default").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["big"]);
}

#[tokio::test]
async fn turn_submitted_right_after_saving_default_uses_new_model() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    // Submit the save and the turn back-to-back without waiting for `SessionConfigured`.
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"mock/big\"".into(),
            scope: WriteScope::User,
        })
        .await;
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("run on big")],
            overrides: TurnOverrides::default(),
        })
        .await;
    common::until_done(&mut engine).await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["big"]);
}

#[tokio::test]
async fn reload_adopts_changed_default_only_when_session_is_fresh() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    // External config edit + reload on a fresh session adopts the new default.
    set_user_default(tmp.path(), "mock/big");
    engine.submit(Op::ReloadConfig).await;
    assert_eq!(wait_startup(&mut engine).await, "mock/big");

    // Once activity occurs, reloading a changed default keeps the session's active model.
    turn(&mut engine, "first turn").await;
    set_user_default(tmp.path(), "mock/small");
    engine.submit(Op::ReloadConfig).await;
    assert_eq!(wait_startup(&mut engine).await, "mock/big");

    turn(&mut engine, "second turn").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["big", "big"]);
}

#[tokio::test]
async fn new_session_resets_to_default_large_model_before_queued_turn() {
    use quack_core::protocol::{ModelId, ProviderId};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/big");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/big");

    // Switch to another model for this session.
    engine
        .submit(Op::SetModel {
            provider: ProviderId("mock".into()),
            model: ModelId("small".into()),
        })
        .await;
    assert_eq!(wait_model(&mut engine).await, "mock/small");
    turn(&mut engine, "first session on small").await;

    // Submit `/new` and a turn back-to-back: the turn waits for the reset to `mock/big`.
    engine.submit(Op::NewSession).await;
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("new session on big")],
            overrides: TurnOverrides::default(),
        })
        .await;
    common::until_done(&mut engine).await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["small", "big"]);
}

#[tokio::test]
async fn new_session_in_plan_mode_resets_underlying_editor_to_default_model() {
    use quack_core::protocol::{ModelId, ProviderId};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let user = tmp.path().join("user");
    std::fs::create_dir_all(&user).expect("user dir");
    std::fs::write(
        user.join("config.toml"),
        "[model]\ndefault = \"mock/big\"\nplanner = \"mock/plan\"\n[permissions]\nwork_mode = \"plan\"\n",
    )
    .expect("config");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small", "big", "plan"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/big");
    // Plan mode starts the planner on top of `mock/big`.
    assert_eq!(wait_model(&mut engine).await, "mock/plan");

    // Leave plan mode, switch to `mock/small`, then re-enter plan mode.
    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Edit,
        })
        .await;
    assert_eq!(wait_model(&mut engine).await, "mock/big");
    engine
        .submit(Op::SetModel {
            provider: ProviderId("mock".into()),
            model: ModelId("small".into()),
        })
        .await;
    assert_eq!(wait_model(&mut engine).await, "mock/small");
    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Plan,
        })
        .await;
    assert_eq!(wait_model(&mut engine).await, "mock/plan");

    // Opening a new session resets the session's editor model to `mock/big` (and activates
    // the planner on top because `permissions.work_mode = "plan"`).
    engine.submit(Op::NewSession).await;
    assert_eq!(wait_model(&mut engine).await, "mock/big");
    assert_eq!(wait_model(&mut engine).await, "mock/plan");

    // Leaving plan mode settles on `mock/big`, not the old session's `mock/small`.
    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Edit,
        })
        .await;
    assert_eq!(wait_model(&mut engine).await, "mock/big");
    turn(&mut engine, "edit on default").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["big"]);
}

#[tokio::test]
async fn new_session_with_unavailable_default_warns_and_keeps_active_model() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    set_user_default(tmp.path(), "mock/small");
    let loaded = workspace(tmp.path(), &server.uri(), r#"["small"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(wait_startup(&mut engine).await, "mock/small");

    // Activity occurs, then `model.default` is pointed at a missing provider.
    turn(&mut engine, "first").await;
    engine
        .submit(Op::SaveSetting {
            key: "model.default".into(),
            value: "\"missing/other\"".into(),
            scope: WriteScope::User,
        })
        .await;
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);

    // `/new` warns about the unavailable default and keeps `mock/small`.
    engine.submit(Op::NewSession).await;
    let mut warned = false;
    let model = loop {
        match next(&mut engine).await {
            Event::Warning { message } if message.contains("could not switch to default model") => {
                warned = true;
            }
            Event::SessionConfigured { session } => break session.model.unwrap_or_default(),
            Event::Error { error } => panic!("expected warning, got error: {}", error.message),
            _ => {}
        }
    };
    assert!(warned, "expected warning about unavailable default model");
    assert_eq!(model, "mock/small");
    turn(&mut engine, "still works").await;
    engine.shutdown().await;

    assert_eq!(chat_models(&server).await, ["small", "small"]);
}

#[tokio::test]
async fn first_model_pick_without_default_sets_user_default_for_next_start() {
    use quack_core::protocol::{ModelId, ProviderId};
    use wiremock::ResponseTemplate;

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"data": [{"id": "big"}]})),
        )
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = workspace(tmp.path(), &server.uri(), "[]", "");
    std::fs::remove_file(
        tmp.path()
            .join("user")
            .join("providers.d")
            .join("mock.toml"),
    )
    .expect("remove mock");

    let mut engine = Engine::spawn(Arc::new(loaded.clone()));
    assert_eq!(wait_startup(&mut engine).await, "");

    engine
        .submit(Op::AddServer {
            base_url: format!("{}/v1", server.uri()),
            key: None,
        })
        .await;
    let provider_id = loop {
        if let Event::ProviderAdded { id, .. } = next(&mut engine).await {
            break id;
        }
    };
    engine
        .submit(Op::SetModel {
            provider: ProviderId(provider_id.clone()),
            model: ModelId("big".into()),
        })
        .await;
    let expected = format!("{provider_id}/big");
    assert_eq!(wait_setting_saved(&mut engine, "model.default").await, None);
    assert_eq!(wait_model(&mut engine).await, expected);
    engine.shutdown().await;

    let mut next_engine = Engine::spawn(Arc::new(loaded.reload().expect("reload")));
    assert_eq!(wait_startup(&mut next_engine).await, expected);
    next_engine.shutdown().await;
}
