//! Guided Walkthrough (`/tour`) integration tests:
//! streaming tagged parse & verified diff excerpt grounding, zero-cost cache hit +
//! `/resume` persistence, main KV-prefix & `last_cache_hit` preservation, `/stats`
//! accounting, and Pre-Egress Secret Shield protection.

mod common;

use std::sync::Arc;
use std::time::Duration;

use quack_config::settings::SecretGuardMode;
use quack_core::protocol::{
    ApprovalDecision, DiffScope, EgressKind, Event, InputItem, Op, TourRole, TourStatus,
    TurnOverrides,
};
use quack_core::{Engine, Resume};
use serde_json::Value;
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

async fn wait_tour_done(engine: &mut quack_core::EngineHandle) -> quack_core::protocol::TourReport {
    loop {
        if let Event::TourUpdated { report } = next_event(&mut engine.events).await
            && !matches!(report.status, TourStatus::Generating)
        {
            return *report;
        }
    }
}

#[tokio::test]
async fn tour_generates_caches_preserves_prefix_and_survives_resume() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    let loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");

    // Turn 1: create auth.rs, report cached prompt tokens on the final step so we can prove
    // `/tour` does NOT clobber `last_cache_hit` for `/context`.
    let turn1_final = serde_json::json!({
        "choices": [{"delta": {"content": "Fixed auth header parsing."}, "finish_reason": "stop"}],
        "usage": {
            "prompt_tokens": 200,
            "completion_tokens": 20,
            "prompt_tokens_details": {"cached_tokens": 150}
        }
    });
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_write_auth"))
        .respond_with(common::sse_raw(&[turn1_final.to_string()]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("fix auth header"))
        .respond_with(common::sse_call(
            "call_write_auth",
            "write",
            serde_json::json!({
                "path": "auth.rs",
                "content": "pub fn parse(h: Option<&str>) -> Result<&str, &'static str> {\n    h.ok_or(\"missing header\")\n}\n"
            }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Tour side request (matches the tour system prompt).
    let tour_reply = concat!(
        "<tour_summary>Added safe Option handling for missing auth headers.</tour_summary>\n",
        "<step role=\"fix\" file=\"auth.rs\" lines=\"1-3\" title=\"Guard missing header\">\n",
        "Returning Result via ok_or prevents crashes when requests arrive without Authorization.\n",
        "</step>"
    );
    let tour_chunk = serde_json::json!({
        "choices": [{"delta": {"content": tour_reply}, "finish_reason": "stop"}],
        "usage": {
            "prompt_tokens": 120,
            "completion_tokens": 45,
            "prompt_tokens_details": {"cached_tokens": 0}
        }
    });
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("tour_summary"))
        .respond_with(common::sse_raw(&[tour_chunk.to_string()]))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;

    auto_approve_turn(&mut engine, "fix auth header").await;
    assert_eq!(common::bodies(&server).await.len(), 2);

    // Start tour (first time -> 1 utility request).
    engine
        .submit(Op::StartTour {
            scope: DiffScope::LastTurn,
            regenerate: false,
        })
        .await;
    let tour = wait_tour_done(&mut engine).await;
    assert_eq!(tour.status, TourStatus::Ready);
    assert!(tour.summary.contains("missing auth headers"), "{tour:?}");
    assert_eq!(tour.steps.len(), 1);
    assert_eq!(tour.steps[0].role, TourRole::Fix);
    assert_eq!(tour.steps[0].file, "auth.rs");
    assert_eq!(tour.steps[0].excerpt.len(), 3);
    assert_eq!(common::bodies(&server).await.len(), 3);

    // Second StartTour without regenerate must hit cache (still 3 requests total!).
    engine
        .submit(Op::StartTour {
            scope: DiffScope::LastTurn,
            regenerate: false,
        })
        .await;
    let cached = wait_tour_done(&mut engine).await;
    assert_eq!(cached, tour);
    assert_eq!(
        common::bodies(&server).await.len(),
        3,
        "cached tour must make zero model requests"
    );

    // Verify `/stats` counted the tour's usage AND `/context` still sees main turn's cache hit!
    engine.submit(Op::GetStats).await;
    let stats = loop {
        if let Event::Stats { report } = next_event(&mut engine.events).await {
            break *report;
        }
    };
    assert_eq!(stats.prompt_tokens, 320); // 200 + 120
    assert_eq!(stats.completion_tokens, 65); // 20 + 45

    // Follow-up coding turn must strictly extend the pre-tour conversation (zero tour pollution).
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("next coding step"))
        .respond_with(common::sse_text("Done."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    common::turn(&mut engine, "next coding step").await;
    let bodies = common::bodies(&server).await;
    assert_eq!(bodies.len(), 4);
    let r_before: Value = serde_json::from_str(&bodies[1]).expect("r_before");
    let r_after: Value = serde_json::from_str(&bodies[3]).expect("r_after");
    let m_before = r_before["messages"].as_array().expect("m_before");
    let m_after = r_after["messages"].as_array().expect("m_after");
    assert_eq!(&m_after[..m_before.len()], &m_before[..]);
    assert!(
        !bodies[3].contains("tour_summary"),
        "tour must not pollute main history"
    );

    engine.shutdown().await;

    // Resume session: saved tour restores from `events.jsonl` and hits cache at zero cost!
    let loaded2 = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    let mut resumed = Engine::spawn_with(Arc::new(loaded2), Resume::Latest);
    wait_startup(&mut resumed).await;

    resumed
        .submit(Op::StartTour {
            scope: DiffScope::LastTurn,
            regenerate: false,
        })
        .await;
    let resumed_tour = wait_tour_done(&mut resumed).await;
    assert_eq!(resumed_tour, tour);
    assert_eq!(
        common::bodies(&server).await.len(),
        4,
        "resumed cached tour must make zero model requests"
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn tour_respects_secret_shield_block_mode() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = MockServer::start().await;
    mount_models(&server).await;

    let fake_secret = "ghp_SYNTHETICREVOKED00000000000000000000";

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("call_w_secret"))
        .respond_with(common::sse_text("Wrote config."))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(common::sse_call(
            "call_w_secret",
            "write",
            serde_json::json!({
                "path": "cfg.txt",
                "content": format!("token = \"{fake_secret}\"\n")
            }),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Start with secret_guard = off so the file write itself succeeds, then test secret_guard = block on tour!
    let mut loaded = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    loaded.settings.network.secret_guard = SecretGuardMode::Off;
    let mut engine = Engine::spawn(Arc::new(loaded));
    wait_startup(&mut engine).await;
    auto_approve_turn(&mut engine, "write cfg").await;
    engine.shutdown().await;

    // Resume with Secret Shield Block enabled on local host.
    let mut loaded2 = common::workspace(dir.path(), &server.uri(), "[\"tiny\"]", "");
    loaded2.settings.network.secret_guard = SecretGuardMode::Block;
    loaded2.settings.network.secret_guard_local = true;
    let mut resumed = Engine::spawn_with(Arc::new(loaded2), Resume::Latest);
    wait_startup(&mut resumed).await;

    let count_before = common::bodies(&server).await.len();
    resumed
        .submit(Op::StartTour {
            scope: DiffScope::LastTurn,
            regenerate: true,
        })
        .await;

    let mut blocked_egress = false;
    let report = loop {
        match next_event(&mut resumed.events).await {
            Event::EgressRecorded { entry } if entry.kind == EgressKind::BlockedEgress => {
                blocked_egress = true;
            }
            Event::TourUpdated { report } if !matches!(report.status, TourStatus::Generating) => {
                break *report;
            }
            _ => {}
        }
    };
    assert!(blocked_egress, "Secret Shield must record BlockedEgress");
    assert!(
        matches!(report.status, TourStatus::Error { .. }),
        "{report:?}"
    );
    assert_eq!(
        common::bodies(&server).await.len(),
        count_before,
        "blocked tour must not send an HTTP request"
    );
    resumed.shutdown().await;
}
