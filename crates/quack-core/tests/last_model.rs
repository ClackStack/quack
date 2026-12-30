//! New sessions default to `[model] default`; opting into `model.remember_last = true`
//! restores the last switched model on subsequent starts while it is available.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::workspace;
use quack_core::protocol::{Event, ModelId, Op, ProviderId};
use quack_core::{Engine, EngineHandle};
use wiremock::MockServer;

async fn next(engine: &mut EngineHandle) -> Event {
    tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
        .await
        .expect("event within 10s")
        .expect("channel open")
}

/// The model startup settled on, and the warnings it gave.
async fn started(engine: &mut EngineHandle) -> (String, Vec<String>) {
    let (mut model, mut warnings) = (String::new(), Vec::new());
    loop {
        match next(engine).await {
            Event::SessionConfigured { session } => model = session.model.unwrap_or_default(),
            Event::Warning { message } => warnings.push(message),
            Event::StartupComplete => return (model, warnings),
            _ => {}
        }
    }
}

/// The model of the next `SessionConfigured`.
async fn switched(engine: &mut EngineHandle) -> String {
    loop {
        if let Event::SessionConfigured { session } = next(engine).await {
            return session.model.unwrap_or_default();
        }
    }
}

fn write_model_config(root: &std::path::Path, model: &str, remember_last: Option<bool>) {
    let mut text = format!("[model]\ndefault = \"{model}\"\n");
    if let Some(remember) = remember_last {
        text.push_str(&format!("remember_last = {remember}\n"));
    }
    std::fs::write(root.join("user").join("config.toml"), text).expect("config");
}

#[tokio::test]
async fn new_sessions_default_to_the_configured_default_model() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let models = r#"["small", "big"]"#;
    let start = || {
        let loaded = workspace(tmp.path(), &server.uri(), models, "");
        write_model_config(tmp.path(), "mock/big", None);
        Engine::spawn(Arc::new(loaded.reload().expect("reload")))
    };

    // Even if `state.toml` holds an older `last_model`, startup uses `model.default`.
    std::fs::create_dir_all(tmp.path().join("data")).expect("data dir");
    std::fs::write(
        tmp.path().join("data").join("state.toml"),
        "last_model = \"mock/small\"\n",
    )
    .expect("state");

    let mut engine = start();
    assert_eq!(started(&mut engine).await.0, "mock/big");

    // Switching models in a session only affects that session.
    engine
        .submit(Op::SetModel {
            provider: ProviderId("mock".into()),
            model: ModelId("small".into()),
        })
        .await;
    assert_eq!(switched(&mut engine).await, "mock/small");

    // Opening a new session in-place (`/new`) returns to the default large model.
    engine.submit(Op::NewSession).await;
    assert_eq!(switched(&mut engine).await, "mock/big");

    // Switch again and restart: the next launch also defaults to `model.default`.
    engine
        .submit(Op::SetModel {
            provider: ProviderId("mock".into()),
            model: ModelId("small".into()),
        })
        .await;
    assert_eq!(switched(&mut engine).await, "mock/small");
    engine.shutdown().await;

    let mut engine = start();
    assert_eq!(started(&mut engine).await.0, "mock/big");
    engine.shutdown().await;
}

#[tokio::test]
async fn a_switched_model_is_used_at_the_next_start_when_remember_last_is_enabled() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let models = r#"["small", "big"]"#;
    let start = || {
        let loaded = workspace(tmp.path(), &server.uri(), models, "");
        write_model_config(tmp.path(), "mock/small", Some(true));
        // Read again so the default just written is in effect.
        Engine::spawn(Arc::new(loaded.reload().expect("reload")))
    };

    let mut engine = start();
    assert_eq!(started(&mut engine).await.0, "mock/small");
    engine
        .submit(Op::SetModel {
            provider: ProviderId("mock".into()),
            model: ModelId("big".into()),
        })
        .await;
    assert_eq!(switched(&mut engine).await, "mock/big");

    // With `remember_last = true`, `/new` also keeps the remembered model.
    engine.submit(Op::NewSession).await;
    assert_eq!(switched(&mut engine).await, "mock/big");
    engine.shutdown().await;

    let mut engine = start();
    assert_eq!(started(&mut engine).await.0, "mock/big", "remembered");
    engine.shutdown().await;

    // Its provider is gone: back to the default, with a word about why.
    std::fs::write(
        tmp.path().join("data").join("state.toml"),
        "last_model = \"removed/big\"\n",
    )
    .expect("state");
    let mut engine = start();
    let (model, warnings) = started(&mut engine).await;
    assert_eq!(model, "mock/small");
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("last used model removed/big")),
        "{warnings:?}"
    );
    engine.shutdown().await;
}
