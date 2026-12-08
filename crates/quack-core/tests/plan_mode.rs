//! Plan mode: nothing changes while planning; the request asks for a plan.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{bodies, sse_call, sse_raw, sse_text, turn};
use quack_core::protocol::{
    ApprovalDecision, ApprovalPolicy, Event, InputItem, Op, PermissionMode, ReplayItem,
    TurnOverrides, WorkMode,
};
use quack_core::{Engine, EngineHandle, Resume};
use serde_json::json;
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer};

#[tokio::test]
async fn plan_mode_refuses_edits_and_asks_for_a_plan() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("plan mode: no changes"))
        .respond_with(sse_text("1. Write notes.txt"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call(
            "c1",
            "write",
            serde_json::json!({"path": "notes.txt", "content": "hi"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    let ws = loaded.dirs.workspace_root.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    engine
        .submit(Op::SetPermissionMode {
            mode: PermissionMode::Plan,
        })
        .await;
    let mode = loop {
        let e = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
            .await
            .expect("event")
            .expect("open");
        if let Event::PermissionMode { mode } = e
            && mode == PermissionMode::Plan
        {
            break mode;
        }
    };
    assert_eq!(mode, PermissionMode::Plan);

    turn(&mut engine, "add notes").await;
    assert!(!ws.join("notes.txt").exists());
    let first = bodies(&server).await.remove(0);
    assert!(first.contains("add notes\\n\\n[Plan mode]"), "{first}");
    engine.shutdown().await;
}

#[tokio::test]
async fn only_an_explicit_final_plan_is_submitted_for_review() {
    let server = MockServer::start().await;
    let plan = "<proposed_plan>\nAdd an example and check the rendered docs.\n</proposed_plan>";
    let todo = json!({"items": [{"text": "Add an example", "status": "pending"}]});
    let call_with_draft = json!({"choices":[{"delta":{
        "content":plan,
        "tool_calls":[{"index":0,"id":"todo-1","function":{"name":"todo","arguments":todo.to_string()}}]
    },"finish_reason":"tool_calls"}]}).to_string();
    for response in [
        sse_text("Yes, you can."),
        sse_raw(&[call_with_draft]),
        sse_text(plan),
        sse_text("No additional changes are needed."),
        sse_text(plan),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace_in(tmp.path(), &server.uri(), r#"["tiny"]"#, "", None);
    let mut engine = Engine::spawn(Arc::new(loaded));
    let answer = turn(&mut engine, "Can I add an example?").await;
    assert!(!answer.iter().any(is_submission));

    let checklist_plan = turn(&mut engine, "Plan how to add it.").await;
    let started = checklist_plan.iter().find_map(|event| match event {
        Event::TurnStarted { turn } => Some(*turn),
        _ => None,
    });
    assert!(
        checklist_plan
            .iter()
            .any(|event| matches!(event, Event::Plan { .. }))
    );
    assert!(
        matches!(checklist_plan.last(), Some(Event::PlanSubmitted { turn }) if Some(*turn) == started)
    );
    assert_eq!(
        checklist_plan.iter().filter(|e| is_submission(e)).count(),
        1
    );
    assert!(checklist_plan.iter().any(|event| matches!(
        event, Event::AssistantRewrite { text } if text == "Add an example and check the rendered docs."
    )));

    let followup = turn(&mut engine, "Is anything else needed?").await;
    assert!(
        !followup.iter().any(is_submission),
        "an older checklist is not a submission"
    );
    let prose_plan = turn(&mut engine, "Resubmit the plan in prose.").await;
    assert!(prose_plan.iter().any(is_submission));
    assert!(
        !prose_plan
            .iter()
            .any(|event| matches!(event, Event::Plan { .. }))
    );
    assert_eq!(
        bodies(&server).await.len(),
        5,
        "submitting adds no model call"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn a_streamed_plan_with_surrounding_prose_is_submitted_and_replayed_without_tags() {
    let server = MockServer::start().await;
    let parts = [
        "Here is the plan:\n\n<proposed_",
        "plan>\n1. Edit and test.\n</proposed_plan>\n\nReady for review.",
    ];
    let [first, second] = parts.map(|text| {
        json!({"choices":[{"delta":{"content":[{"type":"text","text":text}]}}]}).to_string()
    });
    let finish = json!({"choices":[{"finish_reason":"stop"}]}).to_string();
    Mock::given(method("POST"))
        .respond_with(sse_raw(&[first, second, finish]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("No other changes are needed."))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let spawn = |resume| {
        let loaded = common::workspace_in(
            tmp.path(),
            &server.uri(),
            r#"["mistral-large-4"]"#,
            "",
            None,
        );
        Engine::spawn_with(Arc::new(loaded), resume)
    };
    let mut engine = spawn(Resume::New);
    let events = turn(&mut engine, "Plan a change.").await;
    let display = "Here is the plan:\n\n1. Edit and test.\n\nReady for review.";
    assert!(matches!(events.last(), Some(Event::PlanSubmitted { .. })));
    assert!(events.iter().any(|e| matches!(
        e, Event::AssistantRewrite { text } if text == display
    )));
    engine.shutdown().await;

    let mut resumed = spawn(Resume::Latest);
    let events = turn(&mut resumed, "Anything else?").await;
    assert!(events.iter().any(|e| matches!(e, Event::SessionResumed { items, .. }
        if items.iter().any(|item| matches!(item, ReplayItem::Assistant { text } if text == display))
    )));
    let requests = bodies(&server).await;
    assert_eq!(requests.len(), 2, "submitting adds no model call");
    let request: serde_json::Value = serde_json::from_str(&requests[1]).expect("chat request");
    let original = parts.concat();
    assert!(
        request["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|m| m["role"] == "assistant" && m["content"] == original),
        "provider history keeps the original reply: {request}"
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn a_saved_standalone_plan_without_submission_metadata_renders_on_resume() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("No other changes are needed."))
        .expect(1)
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace_in(tmp.path(), &server.uri(), r#"["tiny"]"#, "", None);
    let (root, _) = quack_core::sessions_dirs(&loaded);
    let sessions = quack_store::session::ProjectSessions::new(&root, &loaded.dirs.workspace_root);
    let plan = "Raise the per-file timeout from **2 minutes to 5 minutes**.\n\n\
        1. Update the default and examples.\n2. Document existing installs.\n\n\
        **Verification after approval**\n- `go test ./internal/config ./internal/extract`";
    let raw = format!("<proposed_plan>\n{plan}\n</proposed_plan>");
    let id = quack_store::session::new_session_id();
    let mut log = sessions.create(&id, "mock/tiny").expect("legacy session");
    log.append(
        "message",
        json!({"message": {"role": "user", "content": "Plan the timeout change."}}),
    )
    .expect("user turn");
    log.append(
        "message",
        json!({"message": {"role": "assistant", "content": &raw}}),
    )
    .expect("old plan reply without a submission flag");
    drop(log);

    let mut resumed = Engine::spawn_with(Arc::new(loaded), Resume::Id(id));
    let events = turn(&mut resumed, "Anything else?").await;
    assert!(events.iter().any(|event| matches!(event, Event::SessionResumed { items, .. }
        if items.iter().any(|item| matches!(item, ReplayItem::Assistant { text } if text == plan))
    )));
    assert!(!events.iter().any(is_submission), "replay is not approval");

    let requests = bodies(&server).await;
    let request: serde_json::Value = serde_json::from_str(&requests[0]).expect("chat request");
    assert!(
        request["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|m| m["role"] == "assistant" && m["content"] == raw),
        "the original provider history must keep its tags"
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn malformed_or_truncated_plans_do_not_submit() {
    let server = MockServer::start().await;
    let truncated = json!({"choices":[{"delta":{"content":"<proposed_plan>\nEdit and test.\n</proposed_plan>"},"finish_reason":"length"}]}).to_string();
    for response in [
        sse_raw(&[truncated]),
        sse_text("<proposed_plan>\nEdit and test."),
    ] {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace_in(tmp.path(), &server.uri(), r#"["tiny"]"#, "", None);
    let mut engine = Engine::spawn(Arc::new(loaded));
    let events = turn(&mut engine, "Plan a change.").await;
    assert!(!events.iter().any(is_submission));
    assert_eq!(
        bodies(&server).await.len(),
        2,
        "retried the truncated reply"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn interrupting_a_planning_turn_does_not_submit() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            sse_text("<proposed_plan>\nEdit and test.\n</proposed_plan>")
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace_in(tmp.path(), &server.uri(), r#"["tiny"]"#, "", None);
    let mut engine = Engine::spawn(Arc::new(loaded));
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("Plan a change.")],
            overrides: TurnOverrides::default(),
        })
        .await;

    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
            .await
            .expect("event")
            .expect("open");
        match event {
            Event::TurnStarted { .. } => {
                assert!(engine.submit(Op::Interrupt).await);
            }
            Event::TurnAborted { .. } => break,
            Event::PlanSubmitted { .. } | Event::TurnComplete { .. } => {
                panic!("interrupted plan finished: {event:?}")
            }
            Event::Error { error } => panic!("engine error: {error:?}"),
            _ => {}
        }
    }
    engine.shutdown().await;
}

fn is_submission(event: &Event) -> bool {
    matches!(event, Event::PlanSubmitted { .. })
}

async fn next_mode(engine: &mut EngineHandle) -> (WorkMode, ApprovalPolicy) {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
            .await
            .expect("mode event")
            .expect("open");
        if let Event::ModeChanged {
            work_mode,
            approvals,
        } = event
        {
            return (work_mode, approvals);
        }
    }
}

#[tokio::test]
async fn new_sessions_use_plan_and_allow_until_defaults_are_changed() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace_in(tmp.path(), &server.uri(), r#"["tiny"]"#, "", None);
    let mut engine = Engine::spawn(Arc::new(loaded));
    let defaults = (WorkMode::Plan, ApprovalPolicy::Allow);
    assert_eq!(next_mode(&mut engine).await, defaults);

    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Edit,
        })
        .await;
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Edit, ApprovalPolicy::Allow)
    );
    engine
        .submit(Op::SetApprovalPolicy {
            policy: ApprovalPolicy::Ask,
        })
        .await;
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Edit, ApprovalPolicy::Ask)
    );

    engine.submit(Op::NewSession).await;
    assert_eq!(next_mode(&mut engine).await, defaults);

    for (key, value) in [
        ("permissions.work_mode", "\"edit\""),
        ("permissions.mode", "\"ask\""),
    ] {
        engine
            .submit(Op::SaveSetting {
                key: key.into(),
                value: value.into(),
                scope: quack_core::protocol::WriteScope::User,
            })
            .await;
    }
    engine.submit(Op::NewSession).await;
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Edit, ApprovalPolicy::Ask)
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn all_four_combinations_enforce_work_mode_before_approvals() {
    for work_mode in [WorkMode::Plan, WorkMode::Edit] {
        for approvals in [ApprovalPolicy::Ask, ApprovalPolicy::Allow] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(body_string_contains("\"role\":\"tool\""))
                .respond_with(sse_text("Proposed tests: cargo test verifies the changes."))
                .mount(&server)
                .await;
            Mock::given(method("POST"))
                .respond_with(sse_call(
                    "write-1",
                    "write",
                    serde_json::json!({"path":"notes.txt", "content":"edited"}),
                ))
                .up_to_n_times(1)
                .mount(&server)
                .await;
            let tmp = tempfile::tempdir().expect("tempdir");
            let mut loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
            loaded.settings.permissions.work_mode = work_mode;
            loaded.settings.permissions.mode = approvals;
            // Neither a matching rule nor auto approval can bypass Plan.
            if work_mode == WorkMode::Plan {
                loaded.settings.permissions.allow.push("edit:**".into());
            }
            let ws = loaded.dirs.workspace_root.clone();
            let mut engine = Engine::spawn(Arc::new(loaded));
            assert_eq!(next_mode(&mut engine).await, (work_mode, approvals));
            engine
                .submit(Op::UserTurn {
                    items: vec![InputItem::text("investigate notes")],
                    overrides: TurnOverrides::default(),
                })
                .await;
            let mut asked = 0;
            loop {
                let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
                    .await
                    .expect("turn event")
                    .expect("open");
                match event {
                    Event::ApprovalRequest { call_id, .. } => {
                        asked += 1;
                        engine
                            .submit(Op::ApprovalResponse {
                                call_id,
                                decision: ApprovalDecision::AllowOnce,
                            })
                            .await;
                    }
                    Event::TurnComplete { .. } => break,
                    Event::Error { error } => panic!("{error:?}"),
                    _ => {}
                }
            }
            assert_eq!(
                ws.join("notes.txt").exists(),
                work_mode == WorkMode::Edit,
                "{work_mode:?}/{approvals:?}"
            );
            assert_eq!(
                asked,
                usize::from(work_mode == WorkMode::Edit && approvals == ApprovalPolicy::Ask)
            );
            if work_mode == WorkMode::Plan {
                let requests = bodies(&server).await;
                assert!(
                    requests[0].contains("exact test commands"),
                    "{}",
                    requests[0]
                );
                assert!(
                    requests[1].contains("plan mode: no changes"),
                    "{}",
                    requests[1]
                );
            }
            engine.shutdown().await;
        }
    }
}

#[tokio::test]
async fn planning_does_not_run_allow_listed_test_commands() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text(
            "Proposed tests: cargo test --workspace (check regressions).",
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call(
            "test-1",
            "shell",
            serde_json::json!({"command":"cargo test --workspace"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    loaded.settings.permissions.work_mode = WorkMode::Plan;
    loaded.settings.permissions.mode = ApprovalPolicy::Allow;
    loaded
        .settings
        .permissions
        .allow
        .push("shell:cargo *".into());
    let mut engine = Engine::spawn(Arc::new(loaded));
    // until_done rejects any approval: this turn should just refuse the command.
    turn(&mut engine, "plan the fix and tests").await;
    let requests = bodies(&server).await;
    assert!(
        requests[1].contains("no changes or test/build commands"),
        "{}",
        requests[1]
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn approval_changes_acceptance_reload_and_resume_preserve_both_controls() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("Proposed tests: cargo test checks behavior."))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    loaded.settings.permissions.work_mode = WorkMode::Plan;
    let config = Arc::new(loaded);
    let mut engine = Engine::spawn(config.clone());
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Plan, ApprovalPolicy::Ask)
    );
    engine
        .submit(Op::SetApprovalPolicy {
            policy: ApprovalPolicy::Allow,
        })
        .await;
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Plan, ApprovalPolicy::Allow)
    );
    turn(&mut engine, "plan a change").await;
    engine.submit(Op::ReloadConfig).await;
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Plan, ApprovalPolicy::Allow)
    );
    engine.shutdown().await;

    let mut engine = Engine::spawn_with(config, Resume::Latest);
    // Restoring approvals may first report Edit, before restoring Plan.
    loop {
        if next_mode(&mut engine).await == (WorkMode::Plan, ApprovalPolicy::Allow) {
            break;
        }
    }
    engine
        .submit(Op::AcceptPlan {
            mode: String::new(),
            clear_context: false,
        })
        .await;
    loop {
        let (work_mode, approvals) = next_mode(&mut engine).await;
        assert_eq!(approvals, ApprovalPolicy::Allow);
        if work_mode == WorkMode::Edit {
            break;
        }
    }
    common::until_done(&mut engine).await;
    engine.shutdown().await;

    // Explicit command-line choices override saved selections on resume.
    let mut configured = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    configured
        .origins
        .insert("permissions.mode".into(), quack_config::Origin::Cli);
    configured
        .origins
        .insert("permissions.work_mode".into(), quack_config::Origin::Cli);
    let mut engine = Engine::spawn_with(Arc::new(configured), Resume::Latest);
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Edit, ApprovalPolicy::Ask)
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn entering_plan_while_an_edit_waits_for_approval_prevents_the_edit() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(sse_text("Proposed tests: cargo test."))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call(
            "pending-edit",
            "write",
            serde_json::json!({"path":"notes.txt", "content":"changed"}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    let ws = loaded.dirs.workspace_root.clone();
    let mut engine = Engine::spawn(Arc::new(loaded));
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("write notes")],
            overrides: TurnOverrides::default(),
        })
        .await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
            .await
            .expect("approval")
            .expect("open");
        if let Event::ApprovalRequest { call_id, .. } = event {
            engine
                .submit(Op::SetWorkMode {
                    mode: WorkMode::Plan,
                })
                .await;
            engine
                .submit(Op::ApprovalResponse {
                    call_id,
                    decision: ApprovalDecision::AllowOnce,
                })
                .await;
            break;
        }
    }
    common::until_done(&mut engine).await;
    assert!(!ws.join("notes.txt").exists());
    assert!(bodies(&server).await[1].contains("plan mode: no changes"));
    engine.shutdown().await;
}

#[tokio::test]
async fn a_locked_plan_cannot_be_accepted_or_switched_to_edit() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("system")).expect("system dir");
    std::fs::write(
        tmp.path().join("system").join("config.toml"),
        "[permissions]\nwork_mode = \"plan\"\n[policy]\nlocked = [\"permissions.work_mode\"]\n",
    )
    .expect("policy");
    let loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Plan, ApprovalPolicy::Ask)
    );
    engine
        .submit(Op::SetWorkMode {
            mode: WorkMode::Edit,
        })
        .await;
    assert_eq!(
        next_mode(&mut engine).await,
        (WorkMode::Plan, ApprovalPolicy::Ask)
    );
    engine
        .submit(Op::AcceptPlan {
            mode: "allow".into(),
            clear_context: false,
        })
        .await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
            .await
            .expect("lock warning")
            .expect("open");
        if let Event::Warning { message } = event
            && message.contains("cannot be implemented")
        {
            break;
        }
    }
    assert!(
        server
            .received_requests()
            .await
            .expect("requests")
            .iter()
            .all(|r| r.method != "POST")
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn plan_mode_prompt_guides_followup_and_finished_plans() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text(
            "Everything is already complete; no changes needed.",
        ))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut loaded = common::workspace(tmp.path(), &server.uri(), r#"["tiny"]"#, "");
    loaded.settings.permissions.work_mode = WorkMode::Plan;
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "check whether anything else is needed").await;
    let first = bodies(&server).await.remove(0);
    assert!(
        first.contains("replace the checklist with the new pending follow-up steps")
            && first.contains("do not leave pending steps in the checklist")
            && first.contains("If the user only asks for information, answer normally")
            && first.contains("<proposed_plan>"),
        "{first}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn plan_mode_shell_denial_lists_only_profiles_read_only_tools() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("permission denied:"))
        .respond_with(sse_text("Proposed tests: cargo test."))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call(
            "run-test",
            "shell",
            serde_json::json!({"command": ["bash", "-lc", "cargo test"]}),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut loaded = common::workspace(
        tmp.path(),
        &server.uri(),
        r#"[{ id = "tiny", profile = "codex" }]"#,
        "",
    );
    loaded.dirs.defaults =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../defaults"));
    loaded.settings.permissions.work_mode = WorkMode::Plan;
    let mut engine = Engine::spawn(Arc::new(loaded));
    turn(&mut engine, "run tests").await;
    let second = &bodies(&server).await[1];
    assert!(second.contains("permission denied: plan mode:"), "{second}");
    let expected = if quack_tools::outline::supported(std::path::Path::new("a.rs")) {
        "the dedicated read-only tools (read, grep, glob, index)"
    } else {
        "the dedicated read-only tools (read, grep, glob)"
    };
    assert!(second.contains(expected), "{second}");
    assert!(!second.contains("list_dir"), "{second}");
    engine.shutdown().await;
}

#[tokio::test]
async fn edit_mode_and_commentary_plan_tags_strip_xml_without_submitting() {
    let server = MockServer::start().await;
    let raw = "Here is a plan:\n\n<proposed_plan>\n1. Update `src/lib.rs\n2. Run tests.\n</proposed_plan>\n\nWant me to apply it?";
    let display = "Here is a plan:\n\n1. Update `src/lib.rs\n2. Run tests.\n\nWant me to apply it?";
    Mock::given(method("POST"))
        .respond_with(sse_text(raw))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("Applied."))
        .mount(&server)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let spawn = |resume| {
        let mut loaded = common::workspace_in(tmp.path(), &server.uri(), r#"["tiny"]"#, "", None);
        loaded.settings.permissions.work_mode = WorkMode::Edit;
        Engine::spawn_with(Arc::new(loaded), resume)
    };
    let mut engine = spawn(Resume::New);
    let events = turn(&mut engine, "Outline a refactor first.").await;
    assert!(
        !events.iter().any(is_submission),
        "Edit mode must not open the Plan-mode review bar"
    );
    assert!(events.iter().any(|e| matches!(
        e, Event::AssistantRewrite { text } if text == display
    )));
    engine.shutdown().await;

    let mut resumed = spawn(Resume::Latest);
    let events = turn(&mut resumed, "Go ahead.").await;
    assert!(events.iter().any(|e| matches!(e, Event::SessionResumed { items, .. }
        if items.iter().any(|item| matches!(item, ReplayItem::Assistant { text } if text == display))
    )));
    let requests = bodies(&server).await;
    let followup: serde_json::Value = serde_json::from_str(&requests[1]).expect("followup request");
    assert!(
        followup["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|m| m["role"] == "assistant" && m["content"] == raw),
        "provider history keeps the raw reply: {followup}"
    );
    resumed.shutdown().await;
}
