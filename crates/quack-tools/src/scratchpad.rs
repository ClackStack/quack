use futures::future::BoxFuture;
use quack_protocol::ApprovalRequest;
use serde_json::{Map, Value, json};

use crate::{Subject, Tool, ToolCtx, ToolKind, ToolOutput};

pub(crate) struct Scratchpad;

const SECTIONS: [&str; 4] = ["findings", "attempts", "hypotheses", "remaining"];
const MAX_BYTES: usize = 4096;
const PREFIX: &str = "[Session scratchpad · model notes] ";

/// Optional context-curation request attached to a `scratchpad` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAction {
    /// Drop stale reads, resolved errors, old images, and oversized old tool outputs.
    Prune,
    /// Summarize earlier completed work at a subtask boundary while carrying the
    /// scratchpad forward.
    Compact,
}

fn parse_action(value: &Value) -> Result<Option<ContextAction>, &'static str> {
    match value.as_str() {
        Some("keep") => Ok(None),
        Some("prune") => Ok(Some(ContextAction::Prune)),
        Some("compact") => Ok(Some(ContextAction::Compact)),
        _ => Err("`context_action` must be `keep`, `prune`, or `compact`"),
    }
}

/// Extract any valid context-curation action from raw `scratchpad` JSON arguments.
pub fn requested_action(args: &str) -> Option<ContextAction> {
    let val: Value = serde_json::from_str(args).ok()?;
    let action = val.get("context_action")?;
    parse_action(action).ok().flatten()
}

// A single JSON line keeps embedded newlines separate from engine reminders and
// summary sections. The result itself is the snapshot, not a write to shared state.
fn snapshot(args: &Value) -> Result<(String, Option<ContextAction>), &'static str> {
    let notes = args.as_object().ok_or("expected a scratchpad object")?;
    let mut cleaned = Map::new();
    let mut action = None;
    for (key, value) in notes {
        if key == "context_action" {
            action = parse_action(value)?;
            continue;
        }
        if !SECTIONS.contains(&key.as_str()) {
            return Err(
                "use only findings, attempts, hypotheses, remaining, and optional context_action",
            );
        }
        if !value.is_string() {
            return Err("each scratchpad section must be a string");
        }
        cleaned.insert(key.clone(), value.clone());
    }
    let encoded = Value::Object(cleaned).to_string();
    if encoded.len() > MAX_BYTES {
        return Err("scratchpad exceeds 4096 JSON bytes · shorten the notes and retry");
    }
    Ok((format!("{PREFIX}{encoded}"), action))
}

pub fn is_snapshot(line: &str) -> bool {
    line.strip_prefix(PREFIX).is_some_and(|json| {
        json.len() <= MAX_BYTES
            && serde_json::from_str::<Value>(json)
                .is_ok_and(|args| args.get("context_action").is_none() && snapshot(&args).is_ok())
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
         snapshot survives compaction. Optionally set `context_action` to `\"prune\"` (drop \
         stale reads, resolved failures, old images, and oversized old tool outputs) or \
         `\"compact\"` (summarize earlier completed steps at a subtask boundary while carrying \
         these notes forward). Not persistent memory; omit secrets."
            .into()
    }

    fn schema(&self) -> Value {
        let mut properties: Map<String, Value> = SECTIONS
            .into_iter()
            .map(|key| (key.to_owned(), json!({"type": "string"})))
            .collect();
        properties.insert(
            "context_action".into(),
            json!({
                "type": "string",
                "enum": ["keep", "prune", "compact"],
                "description": "Optional context curation after updating notes (`keep` default, `prune` drops stale outputs/images, `compact` summarizes earlier completed steps)"
            }),
        );
        json!({
            "type": "object",
            "properties": Value::Object(properties),
            "additionalProperties": false
        })
    }

    fn subject(&self, _args: &Value, _ctx: &ToolCtx) -> Result<Subject, String> {
        Ok(Subject::Plan)
    }

    fn summary(&self, args: &Value, _ctx: &ToolCtx) -> String {
        match args.get("context_action").and_then(Value::as_str) {
            Some("prune") => "replace scratchpad and prune context".into(),
            Some("compact") => "replace scratchpad and compact context".into(),
            _ => "replace session scratchpad".into(),
        }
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
                Ok((line, action)) => {
                    let summary = match action {
                        Some(ContextAction::Prune) => "scratchpad replaced · pruning context",
                        Some(ContextAction::Compact) => "scratchpad replaced · compacting context",
                        None => "session scratchpad replaced",
                    };
                    ToolOutput::ok(line, summary)
                }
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
        let (line, action) =
            snapshot(&json!({"attempts": "one\ntwo", "remaining": "🦆"})).expect("notes");
        assert_eq!(line.lines().count(), 1);
        assert_eq!(action, None);
        assert!(is_snapshot(&line));
        assert!(is_snapshot(&snapshot(&json!({})).expect("clear").0));
        assert!(snapshot(&json!({"findings": "🦆".repeat(1024)})).is_err());
        assert!(snapshot(&json!({"unknown": "text"})).is_err());
        assert!(snapshot(&json!({"hypotheses": 42})).is_err());
    }

    #[test]
    fn context_action_is_parsed_without_entering_snapshot_json() {
        let raw = json!({"findings": "done part 1", "context_action": "compact"});
        let (line, action) = snapshot(&raw).expect("valid");
        assert_eq!(action, Some(ContextAction::Compact));
        assert!(!line.contains("context_action"));
        assert!(is_snapshot(&line));
        assert_eq!(
            requested_action(&raw.to_string()),
            Some(ContextAction::Compact)
        );
        assert_eq!(
            requested_action(r#"{"findings":"ok","context_action":"prune"}"#),
            Some(ContextAction::Prune)
        );
        assert_eq!(
            requested_action(r#"{"findings":"ok","context_action":"keep"}"#),
            None
        );
        assert!(snapshot(&json!({"context_action": "drop_all"})).is_err());
    }
}
