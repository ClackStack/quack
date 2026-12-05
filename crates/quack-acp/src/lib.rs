//! Agent Client Protocol agent: `quack acp` (docs/plan/12-headless-and-acp.md#acp-agent-client-protocol).
//!
//! An editor starts `quack acp` and speaks JSON-RPC over its stdin and stdout. Each ACP
//! session is one engine, started in the session's folder with the editor's MCP servers
//! added to `mcp.d`. The editor draws the conversation and answers approvals; questions
//! from `ask_user` are skipped, as in `quack exec`. Nothing but protocol goes to stdout.

mod bridge;
mod convert;
mod rpc;
mod session;
mod wire;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use quack_config::{LoadOptions, McpServerFile};
use quack_core::{ClientBridge, EngineHandle, Resume};
use quack_protocol::Event;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use bridge::AcpBridge;
use rpc::{Peer, RpcError};
use session::{Cmd, Startup};
use wire::McpServer;

/// What an editor asked a new session to start with.
#[derive(Debug)]
pub struct SessionStart {
    /// The session's folder, an absolute path.
    pub cwd: PathBuf,
    pub resume: Resume,
    /// The editor's MCP servers, by id, for `LoadOptions::mcp`.
    pub mcp: Vec<(String, McpServerFile)>,
    /// Optional editor capability bridge (`fs/*`, `terminal/*`), active when the editor
    /// advertises those capabilities and `[tools] acp_client_fs` / `acp_client_terminal`
    /// enable them.
    pub client_bridge: Option<Arc<dyn ClientBridge>>,
}

/// Why an ACP session could not be opened or continued.
#[derive(Debug)]
pub enum SessionError {
    /// Opening the session (config, model, replay) did not finish in time.
    Timeout,
    /// The engine task ended before the session was ready.
    EngineStopped,
    /// The engine reported the failure itself, as a sentence.
    Rpc(String),
    /// Anything else, as a sentence.
    Other(String),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Timeout => write!(f, "the session did not open within a minute"),
            SessionError::EngineStopped => write!(f, "the engine stopped"),
            SessionError::Rpc(m) | SessionError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for SessionError {}

/// Loads the config for a session's folder and starts its engine; `Err` says why not.
pub type Spawn = Arc<dyn Fn(SessionStart) -> Result<EngineHandle, SessionError> + Send + Sync>;

/// Serve one editor connection until it closes its end.
pub async fn serve<R, W>(input: R, output: W, spawn: Spawn) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let mut writer = tokio::spawn(async move {
        let mut output = output;
        while let Some(line) = out_rx.recv().await {
            output.write_all(line.as_bytes()).await?;
            output.write_all(b"\n").await?;
            output.flush().await?;
        }
        Ok::<_, std::io::Error>(())
    });
    let mut server = Server {
        peer: Peer::new(out_tx),
        spawn,
        sessions: HashMap::new(),
        client_caps: wire::ClientCapabilities::default(),
    };
    let mut lines = BufReader::new(input).lines();
    let read = async {
        loop {
            match lines.next_line().await {
                Ok(Some(line)) if line.trim().is_empty() => {}
                Ok(Some(line)) => match serde_json::from_str::<Value>(&line) {
                    Ok(msg) => server.handle(msg).await,
                    Err(e) => server.peer.respond(
                        Value::Null,
                        Err(RpcError::new(rpc::PARSE_ERROR, format!("not JSON: {e}"))),
                    ),
                },
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            }
        }
    };
    let (read, written) = tokio::select! {
        result = read => (result, None),
        result = &mut writer => (Ok(()), Some(result)),
    };
    server.peer.close();
    for (_, s) in server.sessions.drain() {
        s.close().await;
    }
    drop(server);
    let written = match written {
        Some(result) => result,
        None => writer.await,
    };
    read.and(written.map_err(std::io::Error::other)?)
}

struct Server {
    peer: Peer,
    spawn: Spawn,
    sessions: HashMap<String, session::Handle>,
    client_caps: wire::ClientCapabilities,
}

/// The answer to a request: now, or later from the session (`session/prompt`).
enum Reply {
    Now(Result<Value, RpcError>),
    Later,
}

fn params<T: DeserializeOwned>(p: Value) -> Result<T, RpcError> {
    serde_json::from_value(p).map_err(|e| RpcError::invalid(e.to_string()))
}

fn empty() -> Result<Value, RpcError> {
    Ok(json!({}))
}

impl Server {
    async fn handle(&mut self, msg: Value) {
        let Some(method) = msg.get("method").and_then(Value::as_str).map(str::to_owned) else {
            // A response to one of our requests.
            self.peer.resolve(&msg);
            return;
        };
        let id = msg.get("id").cloned();
        let p = msg.get("params").cloned().unwrap_or(Value::Null);
        let reply = self.dispatch(&method, p, id.clone()).await;
        if let (Some(id), Reply::Now(result)) = (id, reply) {
            self.peer.respond(id, result);
        }
    }

    async fn dispatch(&mut self, method: &str, p: Value, id: Option<Value>) -> Reply {
        let now = |r: Result<Value, RpcError>| Reply::Now(r);
        match method {
            "initialize" => now(params::<wire::Initialize>(p).map(|r| {
                self.client_caps = r.client_capabilities.clone();
                initialize(&r)
            })),
            "authenticate" => now(empty()),
            "session/new" => now(match params::<wire::NewSession>(p) {
                Ok(r) => self.new_session(r).await,
                Err(e) => Err(e),
            }),
            "session/load" => now(match params::<wire::LoadSession>(p) {
                Ok(r) => self.load_session(r).await,
                Err(e) => Err(e),
            }),
            "session/list" => now(match params::<wire::ListSessions>(p) {
                Ok(r) => self.list_sessions(r).await,
                Err(e) => Err(e),
            }),
            "session/prompt" => {
                let r = match params::<wire::Prompt>(p) {
                    Ok(r) => r,
                    Err(e) => return now(Err(e)),
                };
                let Some(id) = id else {
                    return now(Err(RpcError::invalid("session/prompt needs an id")));
                };
                let cmd = Cmd::Prompt {
                    id,
                    blocks: r.prompt,
                };
                match self.send(&r.session_id, cmd) {
                    Ok(()) => Reply::Later,
                    Err(e) => now(Err(e)),
                }
            }
            "session/cancel" => {
                if let Ok(r) = params::<wire::SessionRef>(p) {
                    let _ = self.send(&r.session_id, Cmd::Cancel);
                }
                now(Ok(Value::Null))
            }
            "session/set_mode" => now(match params::<wire::SetMode>(p) {
                Ok(r) => {
                    let (reply, rx) = oneshot::channel();
                    match self.send(
                        &r.session_id,
                        Cmd::Mode {
                            value: r.mode_id,
                            reply,
                        },
                    ) {
                        Ok(()) => rx
                            .await
                            .unwrap_or_else(|_| Err(RpcError::internal("the session closed"))),
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(e),
            }),
            "session/set_config_option" => {
                let r = match params::<wire::SetConfigOption>(p) {
                    Ok(r) => r,
                    Err(e) => return now(Err(e)),
                };
                if r.config_id != session::MODEL_OPTION && r.config_id != session::APPROVALS_OPTION
                {
                    return now(Err(RpcError::invalid(format!(
                        "unknown option `{}`",
                        r.config_id
                    ))));
                }
                let Some(value) = r.value.as_str() else {
                    return now(Err(RpcError::invalid("the option takes a string value")));
                };
                let (tx, rx) = oneshot::channel();
                let cmd = if r.config_id == session::APPROVALS_OPTION {
                    Cmd::Approvals {
                        value: value.to_owned(),
                        reply: tx,
                    }
                } else {
                    Cmd::Model {
                        value: value.to_owned(),
                        reply: tx,
                    }
                };
                if let Err(e) = self.send(&r.session_id, cmd) {
                    return now(Err(e));
                }
                now(match rx.await {
                    Ok(Ok(options)) => Ok(json!({"configOptions": options})),
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err(RpcError::internal("the session closed")),
                })
            }
            "session/close" => now(match params::<wire::SessionRef>(p) {
                Ok(r) => match self.sessions.remove(&r.session_id) {
                    Some(s) => {
                        s.close().await;
                        empty()
                    }
                    None => Err(unknown_session(&r.session_id)),
                },
                Err(e) => Err(e),
            }),
            other => now(Err(RpcError::new(
                rpc::METHOD_NOT_FOUND,
                format!("quack does not handle `{other}`"),
            ))),
        }
    }

    fn send(&self, session: &str, cmd: Cmd) -> Result<(), RpcError> {
        let s = self
            .sessions
            .get(session)
            .ok_or_else(|| unknown_session(session))?;
        s.cmds
            .send(cmd)
            .map_err(|_| RpcError::internal("the session has stopped"))
    }

    fn spawn(
        &self,
        cwd: PathBuf,
        resume: Resume,
        servers: Vec<McpServer>,
        bridge: Arc<AcpBridge>,
    ) -> Result<EngineHandle, RpcError> {
        if !cwd.is_absolute() {
            return Err(RpcError::invalid(format!(
                "cwd must be an absolute path, got {}",
                cwd.display()
            )));
        }
        let mut mcp = Vec::new();
        for server in servers {
            match convert::mcp_server(server) {
                Ok(s) => mcp.push(s),
                Err(e) => tracing::warn!(%e, "skipping an editor MCP server"),
            }
        }
        (self.spawn)(SessionStart {
            cwd,
            resume,
            mcp,
            client_bridge: Some(bridge),
        })
        .map_err(|e| RpcError::internal(e.to_string()))
    }

    async fn new_session(&mut self, r: wire::NewSession) -> Result<Value, RpcError> {
        let bridge = AcpBridge::new(self.peer.clone(), self.client_caps.clone());
        let mut engine = self.spawn(r.cwd, Resume::New, r.mcp_servers, bridge.clone())?;
        let mode = engine
            .config()
            .settings
            .permissions
            .work_mode
            .label()
            .to_owned();
        let mut startup = Startup::default();
        let opened = session::wait_for(&mut engine.events, &mut startup, |e| match e {
            Event::SessionConfigured { session } => Some(session.id.0.clone()),
            _ => None,
        })
        .await;
        let id = match opened {
            Ok(id) => id,
            Err(e) => {
                engine.shutdown().await;
                return Err(RpcError::internal(e.to_string()));
            }
        };
        bridge.set_session_id(id.clone());
        let handle = session::start(id.clone(), engine, self.peer.clone(), startup);
        self.sessions.insert(id.clone(), handle);
        Ok(json!({"sessionId": id, "modes": session::modes(&mode)}))
    }

    async fn load_session(&mut self, r: wire::LoadSession) -> Result<Value, RpcError> {
        let id = r.session_id;
        if let Some(old) = self.sessions.remove(&id) {
            old.close().await;
        }
        let bridge = AcpBridge::new(self.peer.clone(), self.client_caps.clone());
        bridge.set_session_id(id.clone());
        let mut engine = self.spawn(r.cwd, Resume::Id(id.clone()), r.mcp_servers, bridge)?;
        let mode = engine
            .config()
            .settings
            .permissions
            .work_mode
            .label()
            .to_owned();
        let mut startup = Startup::default();
        let loaded = session::wait_for(&mut engine.events, &mut startup, |e| match e {
            Event::SessionResumed { items, .. } => Some(Ok(items.clone())),
            Event::SessionResumeFailed { reason } => Some(Err(SessionError::Rpc(reason.clone()))),
            _ => None,
        })
        .await;
        let items = match loaded {
            Ok(Ok(items)) => items,
            Ok(Err(e)) | Err(e) => {
                engine.shutdown().await;
                return Err(RpcError::internal(e.to_string()));
            }
        };
        for update in convert::replay(items.into_vec()) {
            self.peer
                .notify("session/update", json!({"sessionId": id, "update": update}));
        }
        let handle = session::start(id.clone(), engine, self.peer.clone(), startup);
        self.sessions.insert(id, handle);
        Ok(json!({"modes": session::modes(&mode)}))
    }

    async fn list_sessions(&self, r: wire::ListSessions) -> Result<Value, RpcError> {
        if let Some(ref cwd) = r.cwd
            && !cwd.is_absolute()
        {
            return Err(RpcError::invalid(format!(
                "cwd must be an absolute path, got {}",
                cwd.display()
            )));
        }
        let existing = match &r.cwd {
            Some(cwd) => self
                .sessions
                .values()
                .find(|h| h.config.dirs.cwd == *cwd || h.config.dirs.workspace_root == *cwd)
                .map(|h| h.config.clone()),
            None => self.sessions.values().next().map(|h| h.config.clone()),
        };
        let config = match existing {
            Some(cfg) => cfg,
            None => {
                let cwd = match r.cwd {
                    Some(c) => c,
                    None => std::env::current_dir()
                        .map_err(|e| RpcError::internal(format!("current directory: {e}")))?,
                };
                Arc::new(
                    quack_config::load(&LoadOptions::new(cwd))
                        .map_err(|e| RpcError::internal(e.to_string()))?,
                )
            }
        };
        let cwd_str = config.dirs.workspace_root.display().to_string();
        let (_, listed) = tokio::task::spawn_blocking(move || quack_core::list_sessions(&config))
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?;
        let sessions: Vec<Value> = listed
            .into_iter()
            .map(|s| {
                let mut obj = json!({
                    "sessionId": s.id,
                    "cwd": cwd_str,
                });
                if !s.title.is_empty() {
                    obj["title"] = json!(s.title);
                }
                if s.updated > 0 {
                    obj["updatedAt"] = json!(rfc3339_utc(s.updated));
                }
                obj
            })
            .collect();
        Ok(json!({ "sessions": sessions }))
    }
}

/// Format Unix epoch seconds as RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SSZ`) without extra deps.
fn rfc3339_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn unknown_session(id: &str) -> RpcError {
    RpcError::invalid(format!("no session `{id}` · start one with session/new"))
}

/// The `initialize` result: what quack takes and does.
fn initialize(r: &wire::Initialize) -> Value {
    // The agent answers with the version it speaks; a client that can't use it hangs up.
    if r.protocol_version != wire::PROTOCOL_VERSION {
        tracing::info!(
            asked = r.protocol_version,
            "acp client asked for another version"
        );
    }
    json!({
        "protocolVersion": wire::PROTOCOL_VERSION,
        "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true},
            "mcpCapabilities": {"http": true, "sse": false},
            "sessionCapabilities": {"close": {}, "list": {}},
        },
        "authMethods": [],
        "agentInfo": {"name": "quack", "title": "quack", "version": env!("CARGO_PKG_VERSION")},
    })
}
