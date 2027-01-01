//! Pruning against a mock server: an old whole-file read keeps only its outline.

mod common;

use std::sync::Arc;

use common::{bodies, sse_call, sse_text, turn};
use quack_core::Engine;
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer};

#[tokio::test]
async fn an_old_read_is_replaced_by_its_outline() {
    if !quack_tools::outline::supported(std::path::Path::new("a.rs")) {
        return; // built without grammars
    }
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("read the file"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text("Read it."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("read the file"))
        .respond_with(sse_call(
            "c1",
            "read",
            serde_json::json!({"path": "big.rs"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("user")).expect("mkdir");
    // Prune before every request; reads return whole files.
    std::fs::write(
        tmp.path().join("user").join("config.toml"),
        "[context]\ncache_strategy = \"aggressive\"\n[tools]\nread_outline_tokens = 0\n",
    )
    .expect("config");
    let loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 200000 }]"#,
        "",
    );
    let mut src = String::new();
    for i in 0..60 {
        src.push_str(&format!("pub fn f{i}() -> u32 {{\n"));
        for k in 0..5 {
            src.push_str(&format!("    let v{k} = {i} * {k};\n"));
        }
        src.push_str("    0\n}\n\n");
    }
    std::fs::write(loaded.dirs.workspace_root.join("big.rs"), &src).expect("write");
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "read the file").await;
    let first = bodies(&server).await.pop().expect("request");
    assert!(first.contains("let v4 = 50 * 4"), "the whole file was read");
    for n in 0..5 {
        turn(&mut engine, &format!("question {n}")).await;
    }
    let last = bodies(&server).await.pop().expect("request");
    assert!(last.contains("only its outline is kept"), "{last}");
    assert!(last.contains("pub fn f50() -> u32 {"), "{last}");
    assert!(!last.contains("let v4 = 50 * 4"), "{last}");
    engine.shutdown().await;
}

#[tokio::test]
async fn auto_cache_strategy_prunes_eagerly_when_prefix_cache_is_false() {
    if !quack_tools::outline::supported(std::path::Path::new("a.rs")) {
        return; // built without grammars
    }
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("read the file"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text("Read it."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("read the file"))
        .respond_with(sse_call(
            "c1",
            "read",
            serde_json::json!({"path": "big.rs"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("user")).expect("mkdir");
    // Default cache_strategy = "auto", no manual "aggressive" override.
    std::fs::write(
        tmp.path().join("user").join("config.toml"),
        "[tools]\nread_outline_tokens = 0\n",
    )
    .expect("config");
    let loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 200000, serving = { prefix_cache = false } }]"#,
        "",
    );
    let mut src = String::new();
    for i in 0..60 {
        src.push_str(&format!("pub fn f{i}() -> u32 {{\n"));
        for k in 0..5 {
            src.push_str(&format!("    let v{k} = {i} * {k};\n"));
        }
        src.push_str("    0\n}\n\n");
    }
    std::fs::write(loaded.dirs.workspace_root.join("big.rs"), &src).expect("write");
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "read the file").await;
    for n in 0..5 {
        turn(&mut engine, &format!("question {n}")).await;
    }
    let last = bodies(&server).await.pop().expect("request");
    assert!(
        last.contains("only its outline is kept"),
        "auto cache_strategy should prune eagerly when serving.prefix_cache = false: {last}"
    );
    assert!(!last.contains("let v4 = 50 * 4"), "{last}");
    engine.shutdown().await;
}

#[tokio::test]
async fn auto_cache_strategy_preserves_prefix_when_slow_local_server_has_prefix_cache() {
    if !quack_tools::outline::supported(std::path::Path::new("a.rs")) {
        return; // built without grammars
    }
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("read the file"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text("Read it."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("read the file"))
        .respond_with(sse_call(
            "c1",
            "read",
            serde_json::json!({"path": "big.rs"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("user")).expect("mkdir");
    std::fs::write(
        tmp.path().join("user").join("config.toml"),
        "[tools]\nread_outline_tokens = 0\n",
    )
    .expect("config");
    // Slow prefill with prefix_cache = true (typical local GPU): auto must NOT eager-prune
    // and force slow re-prefills on every step.
    let loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 200000, serving = { prefix_cache = true, prefill_tps = 120 } }]"#,
        "",
    );
    let mut src = String::new();
    for i in 0..60 {
        src.push_str(&format!("pub fn f{i}() -> u32 {{\n"));
        for k in 0..5 {
            src.push_str(&format!("    let v{k} = {i} * {k};\n"));
        }
        src.push_str("    0\n}\n\n");
    }
    std::fs::write(loaded.dirs.workspace_root.join("big.rs"), &src).expect("write");
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "read the file").await;
    for n in 0..5 {
        turn(&mut engine, &format!("question {n}")).await;
    }
    let last = bodies(&server).await.pop().expect("request");
    assert!(
        !last.contains("only its outline is kept"),
        "slow local server with prefix_cache = true must keep its prefix intact: {last}"
    );
    assert!(last.contains("let v4 = 50 * 4"), "{last}");
    engine.shutdown().await;
}

#[tokio::test]
async fn threshold_pruning_skips_tiny_reclaim_and_compacts_instead() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("You summarize a coding session"))
        .respond_with(sse_text("SUMMARY-TEXT"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("read small"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text("Read small."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("read small"))
        .respond_with(sse_call(
            "c1",
            "read",
            serde_json::json!({"path": "small.txt"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;

    // Budget = 17,000, threshold = 13,600 (80%). Reading a ~4,500-byte file (~1,285 tokens)
    // is prunable by rule 3 (LargeOutput > 3,500 chars), but reclaiming ~1k tokens would
    // leave usage above 85% of threshold (~11,560) once the large turns push past 13,600.
    // The engine must skip the half-measure prune and compact directly instead of busting
    // the prefix cache for a tiny reclaim.
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 20000 }]"#,
        "",
    );
    let small_txt = (0..120)
        .map(|i| format!("line {i:03}: a small prunable output row\n"))
        .collect::<String>();
    std::fs::write(loaded.dirs.workspace_root.join("small.txt"), &small_txt).expect("write");
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "read small").await;
    // Push the read past PROTECT_MESSAGES (8) and cross threshold with large user turns.
    let big = "x".repeat(16_000);
    for n in 0..3 {
        turn(&mut engine, &format!("filler {n}")).await;
    }
    let events = turn(&mut engine, &format!("FIRST {big}")).await;
    let events = if events
        .iter()
        .any(|e| matches!(e, quack_core::protocol::Event::Compacted { .. }))
    {
        events
    } else {
        turn(&mut engine, &format!("SECOND {big}")).await
    };
    let events = if events
        .iter()
        .any(|e| matches!(e, quack_core::protocol::Event::Compacted { .. }))
    {
        events
    } else {
        turn(&mut engine, &format!("THIRD {big}")).await
    };
    assert!(
        events
            .iter()
            .any(|e| matches!(e, quack_core::protocol::Event::Compacted { .. })),
        "should compact directly rather than thrash on a tiny prune: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, quack_core::protocol::Event::ContextPruned { .. })),
        "should not emit a wasteful prune right before compacting: {events:?}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn old_tool_images_are_pruned_even_when_caption_is_short() {
    // Minimal valid 1x1 PNG so `view_image` attaches an image with a short caption (< 400 chars).
    const PNG_1X1: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("see img"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text("Saw it."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("see img"))
        .respond_with(sse_call(
            "img1",
            "view_image",
            serde_json::json!({"path": "dot.png"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("user")).expect("mkdir");
    std::fs::write(
        tmp.path().join("user").join("config.toml"),
        "[context]\ncache_strategy = \"aggressive\"\n",
    )
    .expect("config");
    let loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 200000, vision = true }]"#,
        "",
    );
    std::fs::write(loaded.dirs.workspace_root.join("dot.png"), PNG_1X1).expect("png");
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "see img").await;
    let saw_image = bodies(&server).await.pop().expect("request");
    assert!(saw_image.contains("data:image/png;base64,"), "{saw_image}");

    for n in 0..5 {
        turn(&mut engine, &format!("follow up {n}")).await;
    }
    let last = bodies(&server).await.pop().expect("request");
    assert!(
        last.contains("dropped 1 old image(s)"),
        "expected Rule::OldImage pruning on short view_image caption: {last}"
    );
    assert!(
        !last.contains("data:image/png;base64,"),
        "old image bytes should be cleared after pruning"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn scratchpad_context_action_compacts_at_subtask_boundary() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("You summarize a coding session"))
        .respond_with(sse_text("SUBTASK-SUMMARY"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("SUBTASK-SUMMARY"))
        .respond_with(sse_text("Finished subtask 2."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("call_read_one"))
        .respond_with(sse_call(
            "call_compact_pad",
            "scratchpad",
            serde_json::json!({
                "findings": "subtask 1 complete",
                "remaining": "subtask 2",
                "context_action": "compact"
            }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("do both subtasks"))
        .respond_with(sse_call(
            "call_read_one",
            "read",
            serde_json::json!({"path": "notes.txt"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", context_window = 200000 }]"#,
        "",
    );
    std::fs::write(
        loaded.dirs.workspace_root.join("notes.txt"),
        "hello notes\n",
    )
    .expect("write");
    let mut engine = Engine::spawn(Arc::new(loaded));
    let events = turn(&mut engine, "do both subtasks").await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, quack_core::protocol::Event::Compacted { .. })),
        "scratchpad context_action=compact must trigger compaction mid-turn: {events:?}"
    );
    let last = bodies(&server).await.pop().expect("last request");
    assert!(last.contains("SUBTASK-SUMMARY"), "{last}");
    assert!(last.contains("subtask 1 complete"), "{last}");
    assert!(
        !last.contains("hello notes"),
        "compacted earlier read should be summarized away: {last}"
    );
    engine.shutdown().await;
}
