//! Local, unredacted input for `commontraces prep`. Never invoke the CLI here.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use quack_config::Loaded;
use quack_providers::Message;
use quack_store::session::Record;
use serde_json::{Value, json};

use crate::session;

/// Export one project's session as OpenAI-style messages without replacing existing files.
pub fn export_session(config: &Loaded, id: &str, out: &Path) -> Result<(), String> {
    let sessions = session::project_sessions(config);
    let entry = sessions.find(id)?;
    let records = sessions
        .read(&entry)
        .map_err(|e| format!("cannot read session: {e}"))?;
    let mut messages = Vec::new();
    session::replay_with_messages(&records, &mut messages, message);
    if messages.is_empty() {
        return Err("no messages to export · choose a session with a conversation".into());
    }
    let data = serde_json::to_vec(&json!({"model": entry.model, "messages": messages}))
        .map_err(|e| format!("cannot encode trace: {e}"))?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(out)
        .map_err(|e| format!("cannot create {}: {e} · choose a new file", out.display()))?;
    file.write_all(&data)
        .map_err(|e| format!("cannot write {}: {e}", out.display()))
}

// Allowlist fields: no images, reasoning, provider seals, or internal instructions.
fn message(m: &Message, record: &Record) -> Option<Value> {
    Some(match m {
        Message::User { content, .. } => json!({"role":"user", "content":content}),
        Message::Nudge { .. } => {
            let text = record.data.get("steer_text")?.as_str()?;
            json!({"role":"user", "content":text})
        }
        Message::Assistant {
            content,
            tool_calls,
            ..
        } => {
            let mut reply = json!({"role":"assistant", "content":content});
            if !tool_calls.is_empty() {
                reply["tool_calls"] = Value::Array(
                    tool_calls
                        .iter()
                        .map(|call| {
                            json!({
                                "id": call.id, "type": "function",
                                "function": {"name":call.name, "arguments":call.arguments}
                            })
                        })
                        .collect(),
                );
            }
            reply
        }
        Message::Tool {
            call_id, content, ..
        } => {
            json!({"role":"tool", "tool_call_id":call_id, "content":content})
        }
        Message::System { .. } | Message::Compaction { .. } => return None,
    })
}
