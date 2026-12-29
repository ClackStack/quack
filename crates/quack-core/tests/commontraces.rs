mod common;

use quack_core::{commontraces::export_session, sessions_dirs};
use quack_store::session::ProjectSessions;
use serde_json::{Value, json};

#[test]
fn exports_only_visible_messages_and_tool_pairs_across_compaction_and_rewind() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = common::workspace(tmp.path(), "http://localhost", r#"["tiny"]"#, "");
    let sessions = ProjectSessions::new(&sessions_dirs(&config).0, &config.dirs.workspace_root);
    let mut log = sessions.create("abc123", "mock/tiny").expect("create");
    log.append("session_context", json!({"text":"private context"}))
        .expect("context");
    for message in [
        json!({"role":"system","content":"private instructions"}),
        json!({"role":"user","content":"Read demo"}),
        json!({"role":"assistant","content":"Checking", "reasoning":"private thoughts",
            "sealed":{"provider":"mock","model":"tiny","fingerprint":"private","items":["private"]},
            "tool_calls":[{"id":"c1","name":"read","arguments":"{}"}]}),
        json!({"role":"tool","call_id":"c1","content":"hello"}),
        json!({"role":"nudge","content":"private retry"}),
    ] {
        log.append("message", json!({"message":message}))
            .expect("message");
    }
    log.append(
        "message",
        json!({"message":{"role":"nudge","content":"private wrapper"},"steer_text":"stop"}),
    )
    .expect("steer");
    log.append(
        "compaction",
        json!({"cut":6,"message":{"role":"user","content":"private summary"}}),
    )
    .expect("compact");
    log.append(
        "message",
        json!({"message":{"role":"user","content":"private removed turn"}}),
    )
    .expect("user");
    log.append("rewind", json!({"to":1})).expect("rewind");
    log.sync(Some("private title"), 1).expect("sync");

    let out = tmp.path().join("trace.json");
    export_session(&config, "abc", &out).expect("export by prefix");
    assert!(export_session(&config, "abc", &out).is_err());
    let trace = std::fs::read_to_string(&out).expect("read");
    assert!(!trace.contains("private"));
    let doc: Value = serde_json::from_str(&trace).expect("json");
    assert_eq!(doc["model"], "mock/tiny");
    assert_eq!(
        doc["messages"],
        json!([
            {"role":"user","content":"Read demo"},
            {"role":"assistant","content":"Checking","tool_calls":[{"id":"c1","type":"function","function":{"name":"read","arguments":"{}"}}]},
            {"role":"tool","content":"hello","tool_call_id":"c1"},
            {"role":"user","content":"stop"}
        ])
    );
}

#[test]
fn missing_or_empty_session_creates_no_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = common::workspace(tmp.path(), "http://localhost", r#"["tiny"]"#, "");
    let out = tmp.path().join("trace.json");
    assert!(export_session(&config, "abc", &out).is_err());
    ProjectSessions::new(&sessions_dirs(&config).0, &config.dirs.workspace_root)
        .create("abc", "mock/tiny")
        .expect("empty session");
    assert!(export_session(&config, "abc", &out).is_err());
    assert!(!out.exists());
}
