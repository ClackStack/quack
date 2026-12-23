//! Headless tool surface, `--yolo` sandbox description, checkpoint skipping, and native
//! `ATIF-v1.6` trajectory export.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{bodies, sse_call, sse_raw, sse_text, workspace};
use quack_core::protocol::{Event, InputItem, Op, TurnOverrides};
use quack_core::{Engine, EngineHandle, Resume, atif};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer};

async fn next(engine: &mut EngineHandle) -> Event {
    tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
        .await
        .expect("event within 10s")
        .expect("engine open")
}

async fn run_turn(engine: &mut EngineHandle, prompt: &str) -> String {
    let mut sid = None;
    loop {
        match next(engine).await {
            Event::SessionConfigured { session } => sid = Some(session.id.0),
            Event::StartupComplete => break,
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text(prompt)],
            overrides: TurnOverrides::default(),
        })
        .await;
    loop {
        match next(engine).await {
            Event::TurnComplete { .. } => return sid.expect("session id"),
            Event::TurnAborted { .. } => panic!("turn aborted"),
            Event::Error { error } => panic!("{}", error.message),
            _ => {}
        }
    }
}

#[tokio::test]
async fn headless_hides_ask_user_and_disabled_memory_and_yolo_omits_sandbox_caveat() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_text("done"))
        .mount(&server)
        .await;
    let loaded = workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 32768 }]"#,
        "",
    );
    std::fs::write(
        tmp.path().join("user/config.toml"),
        "[permissions]\nwork_mode = \"edit\"\nmode = \"yolo\"\n[memory]\nenabled = false\n[sessions]\ncheckpoints = false\n",
    )
    .expect("config");
    let config = Arc::new(loaded.reload().expect("reload"));
    let mut engine = Engine::spawn_headless(config, Resume::New);
    run_turn(&mut engine, "hello").await;
    engine.shutdown().await;

    let reqs = bodies(&server).await;
    let body: Value = serde_json::from_str(&reqs[0]).expect("json");
    let tools = body["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(
        !names.contains(&"ask_user"),
        "headless hides ask_user: {names:?}"
    );
    assert!(
        !names.contains(&"memory"),
        "memory.enabled=false hides memory: {names:?}"
    );

    let shell = tools
        .iter()
        .find(|t| t["function"]["name"] == "shell")
        .expect("shell tool");
    let shell_desc = shell["function"]["description"].as_str().expect("desc");
    assert!(
        !shell_desc.contains("Commands run in a sandbox"),
        "yolo must not claim commands are sandboxed: {shell_desc}"
    );

    let system = body["messages"][0]["content"].as_str().expect("system");
    assert!(
        !system.contains("memory tool"),
        "system prompt omits disabled memory guidance: {system}"
    );
    assert!(
        !system.contains("Ask the user only when"),
        "system prompt omits disabled ask_user guidance: {system}"
    );
}

#[tokio::test]
async fn checkpoints_disabled_skips_checkpoint_dir_and_atif_exports_full_turn() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_raw(&[
            r#"{"choices":[{"delta":{"content":"Verified."},"finish_reason":"stop"}],"usage":{"prompt_tokens":150,"completion_tokens":12,"prompt_tokens_details":{"cached_tokens":90}}}"#.to_owned(),
        ]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_call(
            "c1",
            "write",
            json!({"path": "out.txt", "content": "ok\n"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let loaded = workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 32768, cost = { input = 1.0, output = 2.0 } }]"#,
        "",
    );
    std::fs::write(
        tmp.path().join("user/config.toml"),
        "[model]\nreasoning_effort = \"high\"\n[permissions]\nwork_mode = \"edit\"\nmode = \"yolo\"\n[sandbox]\nmode = \"off\"\n[sessions]\ncheckpoints = false\n[memory]\nenabled = false\n",
    )
    .expect("config");
    let config = Arc::new(loaded.reload().expect("reload"));
    let mut engine = Engine::spawn_headless(Arc::clone(&config), Resume::New);
    let sid = run_turn(&mut engine, "write out.txt").await;
    engine.shutdown().await;

    let (_, project_dir) = quack_core::sessions_dirs(&config);
    let session_dir = project_dir.join(&sid);
    assert!(
        !session_dir.join("checkpoints").exists(),
        "sessions.checkpoints = false must not create checkpoints/"
    );

    let atif_out = tmp.path().join("trajectory.json");
    let report = atif::export_session(&config, &sid, &atif_out).expect("atif export");
    assert!(
        report.steps >= 3,
        "expected user + 2 agent steps, got {}",
        report.steps
    );
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&atif_out).expect("read"))
        .expect("valid json");
    assert_eq!(doc["schema_version"], "ATIF-v1.6");
    assert_eq!(doc["session_id"], sid);
    assert_eq!(doc["agent"]["name"], "quack");
    assert_eq!(doc["agent"]["extra"]["reasoning_effort"], "high");

    let steps = doc["steps"].as_array().expect("steps");
    let tool_step = steps
        .iter()
        .find(|s| s["source"] == "agent" && s.get("tool_calls").is_some())
        .expect("agent step with tool call");
    assert_eq!(tool_step["tool_calls"][0]["tool_call_id"], "c1");
    assert_eq!(tool_step["tool_calls"][0]["function_name"], "write");
    assert_eq!(
        tool_step["observation"]["results"][0]["source_call_id"],
        "c1"
    );
    assert_eq!(doc["final_metrics"]["total_prompt_tokens"], 150);
    assert_eq!(doc["final_metrics"]["total_cached_tokens"], 90);
}
