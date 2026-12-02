//! MCP servers in a session: tools join the request once the server is ready, calls go
//! through permissions, large tool sets hide behind `tool_search`, prompts run as slash
//! commands, resources are read with `read_mcp_resource`, and servers' forms and sampling
//! requests reach the user and the model.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{bodies, sse_call, sse_text, turn};
use quack_core::protocol::{
    Answer, ApprovalDecision, ApprovalRequest, Event, InputItem, LoadState, McpServerState, Op,
    Subsystem,
};
use quack_core::{Engine, EngineHandle};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// A stateless MCP server over streamable HTTP that speaks the `initialize` handshake.
/// With `extras`, it also offers a prompt and resources; with `asks`, the tools `deploy`
/// (asks the user through a form) and `summarize` (asks the client's model). Being
/// stateless, it asks the 2026-07-28 way: an `input_required` result, then the retry.
struct McpServer {
    extras: bool,
    asks: bool,
}

impl Respond for McpServer {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let Ok(msg) = serde_json::from_slice::<Value>(&req.body) else {
            return ResponseTemplate::new(400);
        };
        let Some(id) = msg.get("id").cloned() else {
            return ResponseTemplate::new(202); // a notification
        };
        let params = msg.get("params").cloned().unwrap_or_default();
        let result = match msg["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": params["protocolVersion"],
                "capabilities": if self.extras {
                    json!({"tools": {}, "prompts": {}, "resources": {}})
                } else {
                    json!({"tools": {}})
                },
                "serverInfo": {"name": "fx", "version": "1.0.0"}
            }),
            "tools/list" => {
                let mut tools = vec![
                    json!({"name": "echo", "description": "Echo the text back.",
                     "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}},
                     "annotations": {"readOnlyHint": true}}),
                    json!({"name": "drop_table", "description": "Deletes a table.",
                     "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}}}),
                ];
                if self.asks {
                    for name in ["deploy", "summarize"] {
                        tools.push(json!({"name": name, "description": name,
                            "inputSchema": {"type": "object"}}));
                    }
                }
                json!({ "tools": tools })
            }
            "prompts/list" => {
                json!({"prompts": [{"name": "review", "description": "Review a file.",
                "arguments": [{"name": "file", "required": true}]}]})
            }
            "prompts/get" if params["arguments"]["file"] == "missing.rs" => {
                return ResponseTemplate::new(200).set_body_json(json!({
                    "jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "not found"}
                }));
            }
            "prompts/get" => json!({"messages": [{"role": "user", "content": {"type": "text",
                "text": format!("Review {} carefully.", params["arguments"]["file"].as_str().unwrap_or_default())}}]}),
            "resources/list" => json!({"resources": [{"uri": "mem://notes", "name": "notes"}]}),
            "resources/read" if params["uri"] == "mem://missing" => {
                return ResponseTemplate::new(200).set_body_json(json!({
                    "jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "not found"}
                }));
            }
            "resources/read" => {
                json!({"contents": [{"uri": params["uri"], "text": "ship on friday"}]})
            }
            "tools/call" if params["arguments"]["text"] == "fail" => {
                json!({"isError": true, "content": [{"type": "text", "text": "failed"}]})
            }
            "tools/call" => {
                let answers = &params["inputResponses"];
                let text = match params["name"].as_str().unwrap_or_default() {
                    "deploy" if answers.is_null() => json!({"elicitation/create": {"mode": "form",
                        "message": "Deploy where?", "requestedSchema": {"type": "object",
                        "required": ["env"], "properties": {"env": {"type": "string",
                        "enum": ["dev", "prod"]}}}}}),
                    "summarize" if answers.is_null() => json!({"sampling/createMessage": {
                        "maxTokens": 40, "messages": [{"role": "user", "content":
                        {"type": "text", "text": "Summarize: the release notes"}}]}}),
                    "deploy" => json!(format!(
                        "deployed to {}",
                        answers["ask"]["content"]["env"].as_str().unwrap_or("?")
                    )),
                    "summarize" => json!(format!(
                        "summary: {}",
                        answers["ask"]["content"]["text"].as_str().unwrap_or("?")
                    )),
                    _ => json!(format!(
                        "echo: {}",
                        params["arguments"]["text"].as_str().unwrap_or_default()
                    )),
                };
                match text {
                    Value::Object(ask) => {
                        let (method, params) = ask.into_iter().next().expect("one request");
                        json!({"resultType": "input_required", "requestState": "s1",
                            "inputRequests": {"ask": {"method": method, "params": params}}})
                    }
                    text => json!({"content": [{"type": "text", "text": text}]}),
                }
            }
            other => {
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32601, "message": format!("method not found: {other}")}}));
            }
        };
        ResponseTemplate::new(200)
            .set_body_json(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }
}

async fn mcp_server() -> MockServer {
    serve(McpServer {
        extras: false,
        asks: false,
    })
    .await
}

async fn serve(responder: McpServer) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(responder)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&server)
        .await;
    server
}

async fn mcp_ready(engine: &mut EngineHandle) {
    loop {
        let e = tokio::time::timeout(Duration::from_secs(15), engine.events.recv())
            .await
            .expect("MCP ready within 15s")
            .expect("open");
        match e {
            Event::StartupProgress {
                subsystem: Subsystem::Mcp,
                state: LoadState::Ready { .. },
            } => return,
            Event::StartupProgress {
                subsystem: Subsystem::Mcp,
                state: LoadState::NeedsAttention { detail },
            } => panic!("MCP failed: {detail}"),
            _ => {}
        }
    }
}

fn add_server(root: &std::path::Path, uri: &str, extra: &str) {
    add_named_server(root, "fx", uri, extra);
}

fn add_named_server(root: &std::path::Path, id: &str, uri: &str, extra: &str) {
    let dir = root.join("user").join("mcp.d");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join(format!("{id}.toml")),
        format!("url = \"{uri}/mcp\"\n{extra}"),
    )
    .expect("write");
}

fn usage(events: &[Event]) -> Vec<&[String]> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::McpUsage { servers } => Some(servers.as_slice()),
            _ => None,
        })
        .collect()
}

async fn next_usage(engine: &mut EngineHandle) -> Vec<String> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::McpUsage { servers } = engine.events.recv().await.expect("open") {
                break servers;
            }
        }
    })
    .await
    .expect("MCP usage within 10s")
}

#[tokio::test]
async fn mcp_tools_are_offered_and_called() {
    let mcp = mcp_server().await;
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("echo: hi"))
        .respond_with(sse_text("The server said hi."))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call("c1", "mcp__fx__echo", json!({"text": "hi"})))
        .up_to_n_times(1)
        .mount(&llm)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    add_server(
        tmp.path(),
        &mcp.uri(),
        "[tools]\nauto_approve = [\"echo\"]\n",
    );
    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;

    let events = turn(&mut engine, "say hi through the server").await;
    assert_eq!(usage(&events), [&["fx"]]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ToolCallEnd { result, .. } if result.ok)),
        "{events:?}"
    );
    let first = bodies(&llm).await.remove(0);
    assert!(first.contains("\"mcp__fx__echo\""), "{first}");
    assert!(first.contains("\"mcp__fx__drop_table\""), "{first}");

    engine.submit(Op::ListMcp).await;
    let servers = loop {
        if let Event::McpServers { servers } = engine.events.recv().await.expect("open") {
            break servers;
        }
    };
    assert_eq!(servers[0].state, McpServerState::Ready);
    assert_eq!(servers[0].tools, ["drop_table", "echo"]);
    assert!(!servers[0].deferred);
    engine.shutdown().await;
}

#[tokio::test]
async fn large_tool_sets_are_found_with_tool_search() {
    let mcp = mcp_server().await;
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("echo: found"))
        .respond_with(sse_text("done"))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("now available"))
        .respond_with(sse_call("c2", "mcp__fx__echo", json!({"text": "found"})))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call("c1", "tool_search", json!({"query": "echo text"})))
        .up_to_n_times(1)
        .mount(&llm)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    // A 400-token window: the two tool definitions are over a tenth of the budget.
    let loaded = common::workspace(
        tmp.path(),
        &llm.uri(),
        r#"[{ id = "tiny", context_window = 400 }]"#,
        "",
    );
    add_server(tmp.path(), &mcp.uri(), "[tools]\nauto_approve = [\"*\"]\n");
    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;

    let events = turn(&mut engine, "use the echo tool").await;
    assert_eq!(usage(&events), [&["fx"]]);
    // The tiny window also makes the engine compact; leave out the summary requests.
    let sent: Vec<String> = bodies(&llm)
        .await
        .into_iter()
        .filter(|b| !b.contains("You summarize a coding session"))
        .collect();
    assert!(sent[0].contains("\"tool_search\""), "{}", sent[0]);
    assert!(!sent[0].contains("\"mcp__fx__echo\""), "{}", sent[0]);
    assert!(
        sent[1].contains("\"name\":\"mcp__fx__echo\""),
        "{}",
        sent[1]
    );
    assert!(
        !sent[1].contains("\"name\":\"mcp__fx__drop_table\""),
        "{}",
        sent[1]
    );
    assert!(sent[2].contains("echo: found"), "{}", sent[2]);
    engine.shutdown().await;
}

#[tokio::test]
async fn deferred_tool_search_keeps_resource_tools_ahead_of_activated_tools() {
    let mcp = serve(McpServer {
        extras: true,
        asks: false,
    })
    .await;
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("echo: found"))
        .respond_with(sse_text("done"))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("now available"))
        .respond_with(sse_call("c2", "mcp__fx__echo", json!({"text": "found"})))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call("c1", "tool_search", json!({"query": "echo text"})))
        .up_to_n_times(1)
        .mount(&llm)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(
        tmp.path(),
        &llm.uri(),
        r#"[{ id = "tiny", context_window = 400 }]"#,
        "",
    );
    add_server(tmp.path(), &mcp.uri(), "[tools]\nauto_approve = [\"*\"]\n");
    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;

    turn(&mut engine, "use echo").await;
    let reqs: Vec<Value> = bodies(&llm)
        .await
        .into_iter()
        .filter(|b| !b.contains("You summarize a coding session"))
        .map(|b| serde_json::from_str(&b).expect("json"))
        .collect();
    let names = |v: &Value| -> Vec<String> {
        v["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
            .collect()
    };
    let before = names(&reqs[0]);
    let after = names(&reqs[1]);
    // Activating `mcp__fx__echo` must ONLY append at the end of `tools[]`, leaving
    // `tool_search`, `list_mcp_resources`, and `read_mcp_resource` untouched in front.
    assert_eq!(
        &after[..before.len()],
        before.as_slice(),
        "activating deferred tool shifted earlier tools: before={before:?} after={after:?}"
    );
    assert_eq!(after.last().map(String::as_str), Some("mcp__fx__echo"));
    // `tool_search` description must not embed live tool counts.
    let desc = reqs[0]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|t| t["function"]["name"] == "tool_search")
        .and_then(|t| t["function"]["description"].as_str())
        .expect("tool_search description");
    assert!(!desc.contains("2 tools"), "dynamic count in schema: {desc}");
    engine.shutdown().await;
}

#[tokio::test]
async fn prompts_run_as_commands_and_resources_are_read() {
    let mcp = serve(McpServer {
        extras: true,
        asks: false,
    })
    .await;
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("ship on friday"))
        .respond_with(sse_text("It ships on Friday."))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call(
            "c1",
            "read_mcp_resource",
            json!({"server": "notes-box", "uri": "mem://notes"}),
        ))
        .up_to_n_times(1)
        .mount(&llm)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    add_server(tmp.path(), &mcp.uri(), "");
    add_named_server(tmp.path(), "notes-box", &mcp.uri(), "");
    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;
    let prompts = loop {
        let e = tokio::time::timeout(Duration::from_secs(5), engine.events.recv())
            .await
            .expect("prompts within 5s")
            .expect("open");
        if let Event::McpPrompts { prompts } = e
            && prompts.len() == 2
        {
            break prompts;
        }
    };
    assert_eq!(prompts[0].name, "fx:review");
    assert_eq!(prompts[0].args, "<file>");

    // Both a missing argument and a failed fetch leave the conversation untouched.
    for (prompt, expected) in [
        ("/fx:review", "missing file"),
        ("/fx:review missing.rs", "not found"),
    ] {
        engine
            .submit(Op::UserTurn {
                items: vec![InputItem::text(prompt)],
                overrides: Default::default(),
            })
            .await;
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
                .await
                .expect("turn abort within 10s")
                .expect("open");
            match event {
                Event::McpUsage { servers } => panic!("unexpected usage: {servers:?}"),
                Event::TurnAborted { reason, .. } => {
                    assert!(reason.contains(expected), "{reason}");
                    break;
                }
                _ => {}
            }
        }
    }
    assert!(bodies(&llm).await.is_empty());

    let events = turn(&mut engine, "/fx:review src/a.rs").await;
    assert_eq!(usage(&events), [vec!["fx"], vec!["fx", "notes-box"]]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ToolCallEnd { result, .. } if result.ok)),
        "{events:?}"
    );
    let sent = bodies(&llm).await;
    assert!(
        sent[0].contains("Review src/a.rs carefully."),
        "{}",
        sent[0]
    );
    assert!(!sent[0].contains("/fx:review"), "{}", sent[0]);
    assert!(sent[0].contains("\"list_mcp_resources\""), "{}", sent[0]);
    assert!(sent[0].contains("\"read_mcp_resource\""), "{}", sent[0]);
    assert!(sent[1].contains("ship on friday"), "{}", sent[1]);

    engine.submit(Op::ListMcp).await;
    let servers = loop {
        if let Event::McpServers { servers } = engine.events.recv().await.expect("open") {
            break servers;
        }
    };
    assert_eq!(servers[0].prompts, ["review"]);
    assert_eq!(servers[0].resources, ["mem://notes"]);
    engine.shutdown().await;
}

#[tokio::test]
async fn discovery_and_unsuccessful_calls_do_not_count_as_mcp_usage() {
    let mcp = serve(McpServer {
        extras: true,
        asks: false,
    })
    .await;
    let llm = MockServer::start().await;
    for (id, tool, args) in [
        ("search", "tool_search", json!({"query": "echo drop_table"})),
        ("list", "list_mcp_resources", json!({"server": "fx"})),
        (
            "read",
            "read_mcp_resource",
            json!({"server": "fx", "uri": "mem://missing"}),
        ),
        ("error", "mcp__fx__echo", json!({"text": "fail"})),
        ("deny", "mcp__fx__drop_table", json!({"name": "notes"})),
    ] {
        Mock::given(method("POST"))
            .respond_with(sse_call(id, tool, args))
            .up_to_n_times(1)
            .mount(&llm)
            .await;
    }
    Mock::given(method("POST"))
        .respond_with(sse_text("done"))
        .mount(&llm)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    add_server(
        tmp.path(),
        &mcp.uri(),
        "defer = \"always\"\n[tools]\nauto_approve = [\"echo\"]\n",
    );
    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("check the server")],
            overrides: Default::default(),
        })
        .await;
    let mut outcomes = Vec::new();
    let mut denied = false;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), engine.events.recv())
            .await
            .expect("turn event within 10s")
            .expect("open");
        match event {
            Event::ApprovalRequest { call_id, .. } => {
                assert_eq!(call_id.0, "deny");
                engine
                    .submit(Op::ApprovalResponse {
                        call_id,
                        decision: ApprovalDecision::Deny,
                    })
                    .await;
                denied = true;
            }
            Event::ToolCallEnd {
                call_id, result, ..
            } => outcomes.push((call_id.0, result.ok)),
            Event::McpUsage { servers } => panic!("unexpected usage: {servers:?}"),
            Event::TurnComplete { .. } => break,
            _ => {}
        }
    }
    assert!(denied, "the MCP call reached approval");
    assert_eq!(
        outcomes
            .iter()
            .map(|(id, ok)| (id.as_str(), *ok))
            .collect::<Vec<_>>(),
        [
            ("search", true),
            ("list", true),
            ("read", false),
            ("error", false),
            ("deny", false)
        ]
    );
    let requests = mcp.received_requests().await.expect("recorded requests");
    for expected in ["resources/read", "tools/call"] {
        assert!(
            requests
                .iter()
                .any(|r| String::from_utf8_lossy(&r.body).contains(expected))
        );
    }
    assert!(
        !requests
            .iter()
            .any(|r| String::from_utf8_lossy(&r.body).contains("drop_table"))
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn subagent_mcp_usage_survives_fork_and_resume_but_not_rewind() {
    let mcp = mcp_server().await;
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("echo: child"))
        .respond_with(sse_text("Child done."))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("SUBAGENT lookup"))
        .respond_with(sse_call(
            "echo",
            "mcp__notes-box__echo",
            json!({"text": "child"}),
        ))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call(
            "spawn",
            "task",
            json!({"agent": "lookup", "description": "look up notes", "prompt": "look up notes"}),
        ))
        .up_to_n_times(1)
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_text("done"))
        .mount(&llm)
        .await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("user").join("agents.d");
    std::fs::create_dir_all(&dir).expect("agents dir");
    std::fs::write(dir.join("lookup.toml"), "description = \"Look up notes\"\nread_only = true\ntools = [\"mcp\"]\nprompt = \"SUBAGENT lookup\"\n").expect("agent config");
    let loaded = Arc::new(common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, ""));
    add_named_server(
        tmp.path(),
        "notes-box",
        &mcp.uri(),
        "[tools]\nauto_approve = [\"echo\"]\n",
    );
    let mut engine = Engine::spawn(loaded);
    mcp_ready(&mut engine).await;
    assert_eq!(
        usage(&turn(&mut engine, "run the agent").await),
        [&["notes-box"]]
    );

    engine
        .submit(Op::ForkSession {
            title: Some("MCP copy".into()),
        })
        .await;
    let fork = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::SessionConfigured { session } = engine.events.recv().await.expect("open")
            {
                break session.id;
            }
        }
    })
    .await
    .expect("fork configured within 10s");
    assert_eq!(next_usage(&mut engine).await, ["notes-box"]);
    engine.submit(Op::NewSession).await;
    assert!(next_usage(&mut engine).await.is_empty());
    engine.submit(Op::ResumeSession { id: fork }).await;
    assert_eq!(next_usage(&mut engine).await, ["notes-box"]);
    engine
        .submit(Op::Rewind {
            back: 1,
            conversation: true,
            files: false,
            force: false,
        })
        .await;
    assert!(next_usage(&mut engine).await.is_empty());
    engine.shutdown().await;
}

#[tokio::test]
async fn servers_ask_the_user_and_the_model() {
    let mcp = serve(McpServer {
        extras: false,
        asks: true,
    })
    .await;
    let llm = MockServer::start().await;
    // Most specific first: wiremock answers with the first mock that matches.
    Mock::given(method("POST"))
        .and(body_string_contains("summary: Short notes."))
        .respond_with(sse_text("Summarized."))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("Summarize: the release notes"))
        .respond_with(sse_text("Short notes."))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("summarize it"))
        .respond_with(sse_call("c2", "mcp__fx__summarize", json!({})))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("deployed to"))
        .respond_with(sse_text("Deployed."))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse_call("c1", "mcp__fx__deploy", json!({})))
        .up_to_n_times(1)
        .mount(&llm)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    add_server(tmp.path(), &mcp.uri(), "[tools]\nauto_approve = [\"*\"]\n");
    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;

    // The form arrives as questions; the user picks `prod`.
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("deploy please")],
            overrides: Default::default(),
        })
        .await;
    let (call_id, questions) = loop {
        if let Event::Questions { call_id, questions } = engine.events.recv().await.expect("open") {
            break (call_id, questions);
        }
    };
    assert_eq!(questions[0].header, "fx");
    assert!(questions[0].question.starts_with("Deploy where?"));
    engine
        .submit(Op::AnswerQuestions {
            call_id,
            answers: vec![Answer::Picked { index: 1 }],
            stop_asking: false,
        })
        .await;
    common::until_done(&mut engine).await;
    let sent = bodies(&llm).await;
    assert!(sent[1].contains("deployed to prod"), "{}", sent[1]);

    // Sampling asks for approval as `mcp:fx/sampling`, then goes to the model, toolless.
    engine
        .submit(Op::UserTurn {
            items: vec![InputItem::text("summarize it")],
            overrides: Default::default(),
        })
        .await;
    let (call_id, request) = loop {
        if let Event::ApprovalRequest {
            call_id, request, ..
        } = engine.events.recv().await.expect("open")
        {
            break (call_id, request);
        }
    };
    let ApprovalRequest::Tool { name, arguments } = request else {
        panic!("{request:?}")
    };
    assert_eq!(name, "mcp:fx/sampling");
    assert!(
        arguments.contains("Summarize: the release notes"),
        "{arguments}"
    );
    engine
        .submit(Op::ApprovalResponse {
            call_id,
            decision: ApprovalDecision::AllowOnce,
        })
        .await;
    common::until_done(&mut engine).await;
    let sent = bodies(&llm).await;
    let sample = sent
        .iter()
        .find(|b| b.contains("Summarize: the release notes"))
        .expect("the sampling request");
    assert!(!sample.contains("\"tools\""), "{sample}");
    assert!(sent.last().expect("sent").contains("summary: Short notes."));
    engine.shutdown().await;
}

#[tokio::test]
async fn per_server_defer_override_controls_tool_search_independently() {
    let always_srv = mcp_server().await;
    let never_srv = mcp_server().await;
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse_text("ok"))
        .mount(&llm)
        .await;

    let tmp = tempfile::tempdir().expect("tempdir");
    // Tiny context window forces `auto` to defer, while `never` stays direct and `always` defers.
    let loaded = common::workspace(tmp.path(), &llm.uri(), r#"["tiny"]"#, "");
    let mcp_dir = tmp.path().join("user/mcp.d");
    std::fs::create_dir_all(&mcp_dir).expect("mkdir");
    std::fs::write(
        mcp_dir.join("always.toml"),
        format!("url = \"{}/mcp\"\ndefer = \"always\"\n", always_srv.uri()),
    )
    .expect("write");
    std::fs::write(
        mcp_dir.join("never.toml"),
        format!("url = \"{}/mcp\"\ndefer = \"never\"\n", never_srv.uri()),
    )
    .expect("write");

    let mut engine = Engine::spawn(Arc::new(loaded));
    mcp_ready(&mut engine).await;

    engine.submit(Op::ListMcp).await;
    let servers = loop {
        if let Event::McpServers { servers } = engine.events.recv().await.expect("open") {
            break servers;
        }
    };
    let always_info = servers.iter().find(|s| s.id == "always").expect("always");
    let never_info = servers.iter().find(|s| s.id == "never").expect("never");
    assert!(always_info.deferred, "{always_info:?}");
    assert!(!never_info.deferred, "{never_info:?}");

    turn(&mut engine, "hello").await;
    let sent = bodies(&llm).await;
    assert!(sent[0].contains("\"mcp__never__echo\""), "{}", sent[0]);
    assert!(sent[0].contains("\"tool_search\""), "{}", sent[0]);
    assert!(!sent[0].contains("\"mcp__always__echo\""), "{}", sent[0]);
    engine.shutdown().await;
}
