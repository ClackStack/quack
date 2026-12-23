use futures::future::BoxFuture;
use quack_protocol::ApprovalRequest;
use serde_json::{Value, json};

use crate::{Subject, Tool, ToolCtx, ToolKind, ToolOutput};

pub(crate) struct Scratchpad;

const SECTIONS: [&str; 4] = ["findings", "attempts", "hypotheses", "remaining"];
const MAX_BYTES: usize = 4096;
const PREFIX: &str = "[Session scratchpad · model notes] ";

// A single JSON line keeps embedded newlines separate from engine reminders and
// summary sections. The result itself is the snapshot, not a write to shared state.
fn snapshot(args: &Value) -> Result<String, &'static str> {
    let notes = args.as_object().ok_or("expected a scratchpad object")?;
    for (key, value) in notes {
        if !SECTIONS.contains(&key.as_str()) {
            return Err("use only findings, attempts, hypotheses and remaining");
        }
        if !value.is_string() {
            return Err("each scratchpad section must be a string");
        }
    }
    let encoded = args.to_string();
    if encoded.len() > MAX_BYTES {
        return Err("scratchpad exceeds 4096 JSON bytes · shorten the notes and retry");
    }
    Ok(format!("{PREFIX}{encoded}"))
}

pub fn is_snapshot(line: &str) -> bool {
    line.strip_prefix(PREFIX).is_some_and(|json| {
        json.len() <= MAX_BYTES
            && serde_json::from_str::<Value>(json).is_ok_and(|args| snapshot(&args).is_ok())
    })
}

impl Tool for Scratchpad {
    fn name(&self) -> &str {
        "scratchpad"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::ReadOnly
    }

    fn description(&self, _ctx: &ToolCtx) -> String {
        "Replace your session scratchpad (4096 JSON bytes; {} clears it). Keep brief factual \
         findings, attempts and outcomes, hypotheses to check, and remaining work. The latest \
         snapshot survives compaction. Not persistent memory; omit secrets."
            .into()
    }

    fn schema(&self) -> Value {
        let properties = SECTIONS.map(|key| (key.to_owned(), json!({"type": "string"})));
        json!({"type": "object", "properties": Value::Object(properties.into_iter().collect()),
            "additionalProperties": false})
    }

    fn subject(&self, _args: &Value, _ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(Subject::Plan)
    }

    fn summary(&self, _args: &Value, _ctx: &ToolCtx) -> String {
        "replace session scratchpad".into()
    }

    fn preview(&self, args: &Value, ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        Ok(ApprovalRequest::Tool {
            name: self.name().into(),
            arguments: self.summary(args, ctx),
        })
    }

    fn run<'a>(&'a self, args: Value, _ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move {
            match snapshot(&args) {
                Ok(line) => ToolOutput::ok(line, "session scratchpad replaced"),
                Err(e) => ToolOutput::error(e),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_are_bounded_single_lines() {
        let line = snapshot(&json!({"attempts": "one\ntwo", "remaining": "🦆"})).expect("notes");
        assert_eq!(line.lines().count(), 1);
        assert!(is_snapshot(&line));
        assert!(is_snapshot(&snapshot(&json!({})).expect("clear")));
        assert!(snapshot(&json!({"findings": "🦆".repeat(1024)})).is_err());
        assert!(snapshot(&json!({"unknown": "text"})).is_err());
        assert!(snapshot(&json!({"hypotheses": 42})).is_err());
    }
}
