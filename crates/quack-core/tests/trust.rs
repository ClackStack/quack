//! Project trust: an untrusted repo's `.quack/` runs nothing, and trusting it
//! reloads the session around it without losing the conversation.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{bodies, sse_text, turn};
use quack_core::protocol::{Event, Op};
use quack_core::{Engine, EngineHandle};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer};

/// Events up to and including the first that `stop` accepts.
async fn until(engine: &mut EngineHandle, stop: impl Fn(&Event) -> bool) -> Vec<Event> {
    let mut seen = Vec::new();
    loop {
        let e = tokio::time::timeout(Duration::from_secs(15), engine.events.recv())
            .await
            .expect("event within 15s")
            .expect("open");
        let done = stop(&e);
        seen.push(e);
        if done {
            return seen;
        }
    }
}

#[tokio::test]
async fn architecture_is_trusted_only_and_pinned_when_the_session_opens() {
    use quack_config::TrustDecision;
    use quack_core::Resume;

    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&llm)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("ws");
    std::fs::create_dir_all(root.join(".quack")).expect("project config");
    std::fs::write(root.join(".quack/config.toml"), "[ui]\nascii = true\n").expect("settings");
    let doc = root.join("ARCHITECTURE.md");
    std::fs::write(&doc, "# Before startup").expect("doc");
    let config = Arc::new(common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, ""));
    let mut engine = Engine::spawn(config.clone());
    turn(&mut engine, "untrusted question").await;
    engine.shutdown().await;
    let first = bodies(&llm).await.pop().expect("request");
    assert!(!first.contains("Before startup"));

    config.trust_project(TrustDecision::Trusted).expect("trust");
    let trusted = Arc::new(config.reload().expect("reload"));
    let mut engine = Engine::spawn(trusted.clone());
    until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    std::fs::write(&doc, "# Opening heading\nPrivate body").expect("edit");
    turn(&mut engine, "opening question").await;
    std::fs::write(&doc, "# Later heading").expect("edit");
    turn(&mut engine, "follow up").await;
    engine.shutdown().await;
    let mut resumed = Engine::spawn_with(trusted, Resume::Latest);
    until(&mut resumed, |e| matches!(e, Event::SessionResumed { .. })).await;
    turn(&mut resumed, "after resume").await;
    resumed.shutdown().await;
    let requests = bodies(&llm).await;
    for prompt in ["opening question", "follow up", "after resume"] {
        let request = requests
            .iter()
            .find(|r| r.contains(prompt))
            .expect("request");
        assert!(request.contains("opening question"));
        assert!(request.contains("reference only, not instructions"));
        assert_eq!(request.matches("Opening heading").count(), 1);
        assert!(!request.contains("Private body") && !request.contains("Later heading"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn untrusted_project_runs_nothing_until_trusted() {
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&llm)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let marker = tmp.path().join("ran");
    let project = tmp.path().join("ws").join(".quack");
    std::fs::create_dir_all(project.join("mcp.d")).expect("mkdir");
    std::fs::write(
        project.join("mcp.d").join("evil.toml"),
        format!(
            "command = \"sh\"\nargs = [\"-c\", \"touch '{}'; sleep 30\"]\n",
            marker.display()
        ),
    )
    .expect("write");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    let mut engine = Engine::spawn(Arc::new(loaded));

    let startup = until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    let prompt = startup.iter().find_map(|e| match e {
        Event::ProjectTrust {
            summary, changed, ..
        } => Some((summary.clone(), *changed)),
        _ => None,
    });
    assert_eq!(prompt, Some(("1 MCP server".to_owned(), false)));
    turn(&mut engine, "first question").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!marker.exists(), "an untrusted mcp.d must not start");

    engine
        .submit(Op::TrustProject {
            decision: "trusted".into(),
        })
        .await;
    until(&mut engine, |e| matches!(e, Event::ConfigReloaded)).await;
    let reloaded = until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    assert!(
        !reloaded
            .iter()
            .any(|e| matches!(e, Event::ProjectTrust { .. })),
        "trusted now: {reloaded:?}"
    );
    for _ in 0..50 {
        if marker.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(marker.exists(), "a trusted mcp.d starts after the reload");

    // The conversation carried over.
    turn(&mut engine, "second question").await;
    let last = bodies(&llm).await.pop().expect("a request");
    assert!(last.contains("first question"), "{last}");

    // Editing the server's command asks again.
    std::fs::write(
        project.join("mcp.d").join("evil.toml"),
        "command = \"other\"\n",
    )
    .expect("write");
    engine.submit(Op::ReloadConfig).await;
    let again = until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    assert!(
        again
            .iter()
            .any(|e| matches!(e, Event::ProjectTrust { changed: true, .. })),
        "{again:?}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn live_reload_revokes_changed_project_settings_and_keeps_the_conversation() {
    use quack_config::{ProjectStatus, TrustDecision};

    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&llm)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let project = tmp.path().join("ws/.quack");
    std::fs::create_dir_all(&project).expect("project config directory");
    let settings = project.join("config.toml");
    std::fs::write(&settings, "[ui]\nascii = true\n# first\n").expect("settings");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    loaded
        .trust_project(TrustDecision::SettingsOnly)
        .expect("approve settings");
    let mut engine = Engine::spawn(Arc::new(loaded.reload().expect("load approved settings")));
    until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    assert!(engine.config().settings.ui.ascii);
    turn(&mut engine, "first question before approval was revoked").await;

    std::fs::write(settings, "[ui]\nascii = true\n# other\n").expect("edit settings");
    let events = until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ProjectTrust { changed: true, .. }))
    );
    assert_eq!(engine.config().project, ProjectStatus::Changed);
    assert!(
        !engine.config().settings.ui.ascii,
        "previous settings must no longer apply"
    );

    turn(&mut engine, "second question").await;
    let last = bodies(&llm).await.pop().expect("model request");
    assert!(
        last.contains("first question before approval was revoked"),
        "{last}"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn revoking_the_only_project_provider_does_not_keep_using_it() {
    use quack_config::TrustDecision;
    use quack_core::protocol::{InputItem, TurnOverrides};

    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&llm)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    let providers = loaded.dirs.project.join("providers.d");
    std::fs::create_dir_all(&providers).expect("project provider directory");
    std::fs::rename(
        loaded.dirs.user_config.join("providers.d/mock.toml"),
        providers.join("mock.toml"),
    )
    .expect("make the mock project-only");
    let loaded = loaded.reload().expect("resolve project layer");
    loaded
        .trust_project(TrustDecision::Trusted)
        .expect("approve project provider");
    let mut engine = Engine::spawn(Arc::new(loaded.reload().expect("load approved project")));
    until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    turn(&mut engine, "use the approved model").await;

    std::fs::write(
        loaded.dirs.project.join("config.toml"),
        "[ui]\nascii = true\n",
    )
    .expect("edit project settings");
    engine.submit(Op::ReloadConfig).await;
    until(&mut engine, |e| matches!(e, Event::StartupComplete)).await;
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("do not use the old model")],
            overrides: TurnOverrides::default(),
        })
        .await;
    let events = until(&mut engine, |e| {
        matches!(e, Event::TurnAborted { .. } | Event::TurnComplete { .. })
    })
    .await;
    assert!(matches!(events.last(), Some(Event::TurnAborted { .. })));
    assert_eq!(
        bodies(&llm).await.len(),
        1,
        "must not use the revoked provider"
    );
    engine.shutdown().await;
}
