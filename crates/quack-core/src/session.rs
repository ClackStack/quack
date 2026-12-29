//! Session persistence: what the engine records, and rebuilding history on resume.
//!
//! Record types: `session_start`, `resume`, `message` (one chat message, exactly as sent;
//! `plan_submitted` identifies live submissions and `plan_markup` identifies stripped
//! `<proposed_plan>` display markup in the replayed transcript),
//! `tool` (UI summary of a tool call, with `detail` when the tool returned one), `usage` (with
//! `cost` when priced), `agent_usage` (the
//! same for a sub-agent's request, for `/stats`), `prune` (tool results replaced),
//! `compaction` (history before `cut` replaced by `message`), `rewind` (history cut back
//! to its first `to` messages), `handoff` (a planner's messages after the first `to`
//! dropped; the brief that replaces them follows as a `message`; the transcript keeps
//! them), `approval` and `questions` (what the user answered; replay skips them, since
//! the tool results carry the answers), `model_switch` (also skipped), `agent` (a sub-agent
//! run started; its own records are in `agents/<id>.jsonl`, which replay never reads),
//! `plan` (the `todo` checklist after a change; the last one is the plan on resume),
//! `skill` (a skill loaded into the session via the `skill` tool or `/<skill>`).
//! `mcp_usage` records the first successful use of a server and its history index.
//! `mode` remembers independent work mode and approval defaults (never session grants).
//! `planner_start` marks the planner's history boundary for a resumed handoff.
//! `reasoning_effort` remembers each model's session selection; null restores its default.
//! `session_context` pins the opening `<context>` block so `/resume` reproduces turn 0
//! byte-for-byte even if workspace files, git branch, memory notes, or the date changed.
//! `request_start` / `agent_request_start` identify requests interrupted before usage
//! could be saved. A `usage` / `agent_usage` record may have null usage when unreported.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use quack_config::{Loaded, expand_home};
use quack_context::{compact, prune};
use quack_protocol::{ReplayItem, Usage};
use quack_providers::Message;
use quack_store::session::{IndexEntry, ProjectSessions, Record, SessionLog};
use serde_json::json;

/// Which session to start with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Resume {
    #[default]
    New,
    /// The most recent session in this project.
    Latest,
    /// By id or unique id prefix.
    Id(String),
}

pub(crate) type SharedLog = Arc<Mutex<SessionLog>>;

fn sessions_root_dir(config: &Loaded) -> PathBuf {
    let configured = &config.settings.sessions.path;
    if configured.is_empty() {
        config.dirs.user_data.join("sessions")
    } else {
        expand_home(configured, &|k| std::env::var_os(k))
    }
}

pub(crate) fn project_sessions(config: &Loaded) -> ProjectSessions {
    let root = sessions_root_dir(config);
    ProjectSessions::new(&root, &config.dirs.workspace_root)
}

/// Resolved `(root, project)` session directories for this config and workspace.
pub fn sessions_dirs(config: &Loaded) -> (PathBuf, PathBuf) {
    let root = sessions_root_dir(config);
    let project = ProjectSessions::new(&root, &config.dirs.workspace_root).dir;
    (root, project)
}

/// Sessions of this workspace, most recent first (for `quack sessions`).
pub fn list_sessions(config: &Loaded) -> (PathBuf, Vec<IndexEntry>) {
    let ps = project_sessions(config);
    let list = ps.list();
    (ps.dir, list)
}

/// Remove saved sessions older than `older_than_secs` (for `quack sessions prune` and
/// automatic `[sessions] retention_days` enforcement).
pub fn prune_sessions(
    config: &Loaded,
    older_than_secs: u64,
    all_projects: bool,
    dry_run: bool,
    keep_id: Option<&str>,
) -> std::io::Result<quack_store::session::PruneReport> {
    let cutoff = quack_store::time::unix_now().saturating_sub(older_than_secs);
    if all_projects {
        let root = sessions_root_dir(config);
        quack_store::session::prune_all_projects(&root, cutoff, dry_run, keep_id)
    } else {
        project_sessions(config).prune_older_than(cutoff, dry_run, keep_id)
    }
}

/// Automatically prune expired sessions in the current workspace when
/// `[sessions] retention_days > 0`, protecting an active/resuming session id.
pub(crate) fn spawn_retention_prune(config: Arc<Loaded>, keep_id: Option<String>) {
    let days = config.settings.sessions.retention_days;
    if days == 0 {
        return;
    }
    let older_than_secs = u64::from(days).saturating_mul(86_400);
    tokio::task::spawn_blocking(move || {
        match prune_sessions(&config, older_than_secs, false, false, keep_id.as_deref()) {
            Ok(report) if !report.removed.is_empty() => {
                tracing::info!(
                    removed = report.removed.len(),
                    bytes_freed = report.bytes_freed,
                    retention_days = days,
                    "pruned expired sessions"
                );
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "failed to prune expired sessions");
            }
        }
    });
}

/// Path to this workspace's prompt history file (`<sessions>/<project-key>/history.jsonl`).
pub fn history_path(config: &Loaded) -> PathBuf {
    project_sessions(config).history_path()
}

pub use quack_store::session::{
    append_history_file as append_history, load_history_file as load_history,
};

/// Resolve a resume request to a full saved session ID, without opening its log.
pub fn resolve_resume_id(config: &Loaded, resume: &Resume) -> Result<Option<String>, String> {
    find(config, resume).map(|entry| entry.map(|entry| entry.id))
}

pub(crate) fn find(config: &Loaded, resume: &Resume) -> Result<Option<IndexEntry>, String> {
    let ps = project_sessions(config);
    match resume {
        Resume::New => Ok(None),
        // Nothing saved in this project yet is normal on first open; start a new session silently.
        Resume::Latest => Ok(ps.latest()),
        Resume::Id(id) => ps.find(id).map(Some),
    }
}

pub(crate) fn modes(
    records: &[Record],
) -> Option<(quack_protocol::WorkMode, quack_protocol::ApprovalPolicy)> {
    records
        .iter()
        .rev()
        .filter(|r| r.kind == "mode")
        .find_map(|r| {
            Some((
                serde_json::from_value(r.data.get("work_mode")?.clone()).ok()?,
                serde_json::from_value(r.data.get("approvals")?.clone()).ok()?,
            ))
        })
}

pub(crate) fn reasoning_efforts(records: &[Record]) -> BTreeMap<String, String> {
    let mut efforts = BTreeMap::new();
    for record in records.iter().filter(|r| r.kind == "reasoning_effort") {
        let Some(model) = record.data.get("model").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(effort) = record.data.get("effort").and_then(|v| v.as_str()) {
            efforts.insert(model.to_owned(), effort.to_owned());
        } else {
            efforts.remove(model);
        }
    }
    efforts
}

pub(crate) fn egress_entries(records: &[Record]) -> Vec<quack_protocol::EgressEntry> {
    records
        .iter()
        .filter(|r| r.kind == "egress")
        .filter_map(|r| serde_json::from_value(serde_json::Value::Object(r.data.clone())).ok())
        .collect()
}

/// Skills loaded into a session, in first-load order, keyed by the history index where
/// each skill entered the conversation so rewind and compaction keep the list accurate.
/// Each entry also tracks whether its verbatim `<skill>` body is still present in the
/// active history (cleared when compaction summarizes past its index).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LoadedSkills {
    entries: Vec<(usize, String, bool)>,
}

impl LoadedSkills {
    /// Record `name` at `history_index` if it is not already loaded. If it was previously
    /// compacted away, mark its body verbatim again at `history_index`. Returns whether
    /// the visible list changed.
    pub(crate) fn record(&mut self, history_index: usize, name: String) -> bool {
        if name.is_empty() {
            return false;
        }
        if let Some((idx, _, verbatim)) = self.entries.iter_mut().find(|(_, n, _)| n == &name) {
            if !*verbatim {
                *idx = history_index;
                *verbatim = true;
            }
            return false;
        }
        self.entries.push((history_index, name, true));
        true
    }

    /// True when `name`'s verbatim skill instructions are still in the current history.
    pub(crate) fn is_verbatim(&self, name: &str) -> bool {
        self.entries
            .iter()
            .any(|(_, n, verbatim)| n == name && *verbatim)
    }

    /// Drop skills loaded at or after `to` (after `/rewind` or planner handoff). Returns
    /// whether the visible list changed.
    pub(crate) fn truncate(&mut self, to: usize) -> bool {
        let before = self.entries.len();
        self.entries.retain(|(idx, _, _)| *idx < to);
        self.entries.len() != before
    }

    /// Adjust recorded indices after `history[..cut]` is replaced by one summary at index 0.
    pub(crate) fn on_compaction(&mut self, cut: usize) {
        for (idx, _, verbatim) in &mut self.entries {
            if *idx >= cut {
                *idx = *idx - cut + 1;
            } else {
                *idx = 0;
                *verbatim = false;
            }
        }
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.entries.iter().map(|(_, n, _)| n.clone()).collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Fallback for session logs written before `skill` records existed: scan user and
    /// tool messages for `<skill name="..." directory="...">` headers from `expand_skill`.
    pub(crate) fn from_history(history: &[Message]) -> Self {
        let mut loaded = Self::default();
        for (idx, m) in history.iter().enumerate() {
            let content = match m {
                Message::User { content, .. } | Message::Tool { content, .. } => content.as_str(),
                _ => continue,
            };
            for line in content.lines() {
                if let Some(rest) = line.strip_prefix("<skill name=\"")
                    && let Some((name, after)) = rest.split_once("\" directory=\"")
                    && after.ends_with("\">")
                {
                    loaded.record(idx, name.to_owned());
                }
            }
        }
        loaded
    }
}

/// Only the first use of each server matters: rewinds and handoffs remove suffixes,
/// and compaction preserves the relative order of the remaining indices.
#[derive(Debug, Default)]
pub(crate) struct McpUsage(BTreeMap<String, usize>);

impl McpUsage {
    pub(crate) fn record(&mut self, at: usize, server: &str) -> bool {
        if self.0.contains_key(server) {
            return false;
        }
        self.0.insert(server.to_owned(), at);
        true
    }

    pub(crate) fn servers(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    pub(crate) fn truncate(&mut self, to: usize) -> bool {
        let before = self.0.len();
        self.0.retain(|_, at| *at < to);
        self.0.len() != before
    }

    pub(crate) fn on_compaction(&mut self, cut: usize) {
        for at in self.0.values_mut() {
            *at = if *at < cut { 0 } else { *at - cut + 1 };
        }
    }
}

/// A session rebuilt from its records.
#[derive(Debug, Default)]
pub(crate) struct Replayed {
    /// The model's history, as the next request sends it.
    pub history: Vec<Message>,
    /// The display transcript.
    pub items: Vec<ReplayItem>,
    /// User turns in `history`.
    pub turns: u32,
    /// The plan's checklist (`Plan::restore`); empty when there is none.
    pub plan: String,
    /// Skills loaded in this session, in load order.
    pub loaded_skills: LoadedSkills,
    pub mcp_usage: McpUsage,
    pub planner_start: Option<usize>,
    /// Pinned opening `<context>` text recorded at session start, when present.
    pub session_context: Option<String>,
    /// Most recently saved Guided Walkthroughs by scope, restored on `/resume`.
    pub saved_tours:
        std::collections::HashMap<quack_protocol::DiffScope, quack_protocol::TourReport>,
}

/// Rebuild model history, the display transcript and the plan from a session's records.
pub(crate) fn replay(records: &[Record]) -> Replayed {
    replay_with_messages(records, &mut Vec::new(), |_, _| None::<()>)
}

/// Collect original messages alongside the display transcript. Unlike model history,
/// this stream survives pruning and compaction, but follows the same rewinds as `items`.
pub(crate) fn replay_with_messages<T>(
    records: &[Record],
    messages: &mut Vec<T>,
    project: impl Fn(&Message, &Record) -> Option<T>,
) -> Replayed {
    let mut history = Vec::new();
    let mut items = Vec::new();
    let mut turns: u32 = 0;
    // A rewind leaves the plan as it was, as it does live.
    let mut plan = String::new();
    let mut loaded_skills = LoadedSkills::default();
    let mut mcp_usage = McpUsage::default();
    let mut saw_skill_record = false;
    let mut planner_start: Option<usize> = None;
    let mut session_context: Option<String> = None;
    let mut saved_tours = std::collections::HashMap::new();
    // History index and both transcript lengths at each user message.
    let mut marks: Vec<(usize, usize, usize)> = Vec::new();
    for r in records {
        match r.kind.as_str() {
            "message" => {
                let Some(m) = r
                    .data
                    .get("message")
                    .and_then(|v| <Message as serde::Deserialize>::deserialize(v).ok())
                else {
                    continue;
                };
                match &m {
                    Message::User { content, .. } => {
                        turns += 1;
                        marks.push((history.len(), items.len(), messages.len()));
                        items.push(ReplayItem::User {
                            text: content.clone(),
                        });
                    }
                    Message::Assistant {
                        content,
                        reasoning,
                        tool_calls,
                        sealed,
                    } => {
                        // Thinking streamed before the reply; the desktop client shows it
                        // collapsed. Sealed reasoning stays in `sealed` and is not shown.
                        if let Some(text) = reasoning
                            .as_ref()
                            .map(String::as_str)
                            .filter(|text| !text.trim().is_empty())
                        {
                            items.push(ReplayItem::Reasoning {
                                text: text.to_owned(),
                            });
                        }
                        if !content.trim().is_empty() {
                            let plan_text = if r
                                .data
                                .get("plan_submitted")
                                .and_then(|v| v.as_bool())
                                == Some(true)
                            {
                                crate::plan_reply::submitted(content, sealed.as_ref())
                                    .or_else(|| crate::plan_reply::submitted(content, None))
                                    .map(|plan| plan.display())
                                    .or_else(|| {
                                        crate::plan_reply::strip_markup(content, sealed.as_ref())
                                    })
                            } else if r.data.get("plan_markup").and_then(|v| v.as_bool())
                                == Some(true)
                            {
                                crate::plan_reply::strip_markup(content, sealed.as_ref())
                                    .or_else(|| crate::plan_reply::strip_markup(content, None))
                            } else if tool_calls.is_empty() {
                                crate::plan_reply::historical(content, sealed.as_ref())
                                    .map(|plan| plan.display())
                            } else {
                                None
                            };
                            items.push(ReplayItem::Assistant {
                                text: plan_text.unwrap_or_else(|| content.clone()),
                            });
                        }
                    }
                    Message::Nudge { .. } => {
                        if let Some(text) =
                            r.data.get("steer_text").and_then(serde_json::Value::as_str)
                        {
                            items.push(ReplayItem::Steer {
                                text: text.to_owned(),
                            });
                        }
                    }
                    _ => {}
                }
                if let Some(message) = project(&m, r) {
                    messages.push(message);
                }
                history.push(m);
            }
            "tool" => {
                let s = |k: &str| {
                    r.data
                        .get(k)
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_owned()
                };
                items.push(ReplayItem::Tool {
                    summary: s("summary"),
                    ok: r
                        .data
                        .get("ok")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    result: s("result"),
                    detail: r
                        .data
                        .get("detail")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                });
            }
            "prune" => {
                if let Some(ops) = r
                    .data
                    .get("ops")
                    .and_then(|v| <Vec<prune::PruneOp> as serde::Deserialize>::deserialize(v).ok())
                {
                    prune::apply(&mut history, &ops);
                }
            }
            "compaction" => {
                let cut = r.data.get("cut").and_then(serde_json::Value::as_u64);
                let msg = r
                    .data
                    .get("message")
                    .and_then(|v| <Message as serde::Deserialize>::deserialize(v).ok());
                if let (Some(cut), Some(msg)) = (cut, msg) {
                    let cut = usize::try_from(cut)
                        .unwrap_or(usize::MAX)
                        .min(history.len());
                    let native = r.data.get("native").and_then(|v| {
                        <quack_providers::Sealed as serde::Deserialize>::deserialize(v).ok()
                    });
                    apply_compaction(&mut history, cut, msg, native);
                    loaded_skills.on_compaction(cut);
                    mcp_usage.on_compaction(cut);
                    planner_start =
                        planner_start.map(|start| if start >= cut { start - cut + 1 } else { 0 });
                    marks.retain(|(i, ..)| *i >= cut);
                    for (i, ..) in &mut marks {
                        *i = *i - cut + 1;
                    }
                    items.push(ReplayItem::Compacted);
                }
            }
            "rewind" => {
                let Some(to) = r
                    .data
                    .get("to")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|t| usize::try_from(t).ok())
                else {
                    continue;
                };
                if let Some(&(_, len, message_len)) = marks.iter().find(|(i, ..)| *i == to) {
                    items.truncate(len);
                    messages.truncate(message_len);
                }
                let dropped = marks.iter().filter(|(i, ..)| *i >= to).count();
                marks.retain(|(i, ..)| *i < to);
                turns = turns.saturating_sub(u32::try_from(dropped).unwrap_or(u32::MAX));
                history.truncate(to);
                loaded_skills.truncate(to);
                mcp_usage.truncate(to);
                planner_start = planner_start.map(|start| start.min(history.len()));
            }
            "handoff" => {
                planner_start = None;
                if let Some(to) = r
                    .data
                    .get("to")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|t| usize::try_from(t).ok())
                {
                    marks.retain(|(i, ..)| *i < to);
                    history.truncate(to);
                    loaded_skills.truncate(to);
                    mcp_usage.truncate(to);
                }
            }
            // The live session repaired its history when it resumed; do the same at the
            // same point so later prune and compaction records line up.
            "resume" => repair_dangling_calls(&mut history),
            "plan" => {
                if let Some(c) = r.data.get("checklist").and_then(|v| v.as_str()) {
                    c.clone_into(&mut plan);
                }
            }
            "skill" => {
                saw_skill_record = true;
                if let Some(name) = r.data.get("name").and_then(|v| v.as_str()) {
                    loaded_skills.record(history.len(), name.to_owned());
                }
            }
            "mcp_usage" => {
                if let Some(server) = r.data.get("server").and_then(|v| v.as_str())
                    && let Some(at) = r
                        .data
                        .get("at")
                        .and_then(|v| v.as_u64())
                        .and_then(|at| usize::try_from(at).ok())
                    && at < history.len()
                {
                    mcp_usage.record(at, server);
                }
            }
            "planner_start" => {
                planner_start = r
                    .data
                    .get("at")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|at| usize::try_from(at).ok())
                    .map(|at| at.min(history.len()));
            }
            "session_context" => {
                if let Some(text) = r.data.get("text").and_then(|v| v.as_str()) {
                    session_context = Some(text.to_owned());
                }
            }
            "tour" => {
                if let Some(report) = r.data.get("report").and_then(|v| {
                    <quack_protocol::TourReport as serde::Deserialize>::deserialize(v).ok()
                }) {
                    saved_tours.insert(report.scope, report);
                }
            }
            "mode" if r.data.get("work_mode").and_then(|v| v.as_str()) == Some("edit") => {
                planner_start = None;
            }
            _ => {}
        }
    }
    repair_dangling_calls(&mut history);
    if !saw_skill_record {
        loaded_skills = LoadedSkills::from_history(&history);
    }
    Replayed {
        history,
        items,
        turns,
        plan,
        loaded_skills,
        mcp_usage,
        planner_start,
        session_context,
        saved_tours,
    }
}

/// A crash between a tool call and its result leaves a call without a result, which
/// servers reject. Give such calls a result saying what happened.
fn repair_dangling_calls(history: &mut Vec<Message>) {
    let answered: std::collections::HashSet<String> = history
        .iter()
        .filter_map(|m| match m {
            Message::Tool { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    let missing: Vec<String> = history
        .iter()
        .flat_map(|m| match m {
            Message::Assistant { tool_calls, .. } => {
                tool_calls.iter().map(|c| c.id.clone()).collect()
            }
            _ => Vec::new(),
        })
        .filter(|id| !answered.contains(id))
        .collect();
    for id in missing {
        // Insert right after the assistant message that made the call.
        let at = history
            .iter()
            .position(|m| matches!(m, Message::Assistant { tool_calls, .. } if tool_calls.iter().any(|c| c.id == id)))
            .map_or(history.len(), |i| i + 1);
        history.insert(
            at,
            Message::Tool {
                call_id: id,
                content: "Not run: the session ended before this call completed.".into(),
                images: Vec::new(),
            },
        );
    }
}

/// Splice the compaction summary into the history at the cut point: a native
/// compaction becomes a `Compaction` message carrying its sealed state, and anything
/// else is the summary message as-is.
pub(crate) fn apply_compaction(
    history: &mut Vec<Message>,
    cut: usize,
    summary: Message,
    native: Option<quack_providers::Sealed>,
) {
    let message = match (summary, native) {
        (Message::User { content, .. }, Some(sealed)) => Message::Compaction {
            content,
            sealed,
            session_context: None,
        },
        (summary, _) => summary,
    };
    compact::apply(history, cut, message);
}

pub(crate) fn record(log: Option<&SharedLog>, kind: &str, payload: serde_json::Value) {
    if let Some(log) = log
        && let Ok(mut l) = log.lock()
        && let Err(e) = l.append(kind, payload)
    {
        tracing::warn!(error = %e, "could not write session log");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanRecord {
    None,
    Submitted,
    Markup,
}

pub(crate) fn record_message(log: Option<&SharedLog>, m: &Message, plan: PlanRecord) {
    let data = match plan {
        PlanRecord::None => json!({ "message": m }),
        PlanRecord::Submitted => json!({ "message": m, "plan_submitted": true }),
        PlanRecord::Markup => json!({ "message": m, "plan_markup": true }),
    };
    record(log, "message", data);
}

pub(crate) fn record_steer_message(log: Option<&SharedLog>, m: &Message, text: &str) {
    record(log, "message", json!({ "message": m, "steer_text": text }));
}

/// One attempted model call's usage (null when unreported), and its price when known.
pub(crate) fn record_usage(log: Option<&SharedLog>, u: Option<&Usage>, cost: Option<f64>) {
    match cost {
        Some(c) => record(log, "usage", json!({ "usage": u, "cost": c })),
        None => record(log, "usage", json!({ "usage": u })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quack_providers::ToolCall;

    fn rec(kind: &str, data: serde_json::Value) -> Record {
        Record {
            kind: kind.into(),
            ts: String::new(),
            data: data.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn replay_applies_prune_and_compaction_in_order() {
        let msg = |m: Message| rec("message", json!({ "message": m }));
        let user = |s: &str| Message::User {
            content: s.into(),
            images: Vec::new(),
        };
        let records = vec![
            msg(user("one")),
            msg(Message::Tool {
                call_id: "a".into(),
                content: "long output".into(),
                images: Vec::new(),
            }),
            rec(
                "prune",
                json!({ "ops": [{ "index": 1, "rule": "large_output", "content": "[pruned]" }] }),
            ),
            msg(user("two")),
            rec(
                "compaction",
                json!({ "cut": 2, "message": user("[compaction summary] S") }),
            ),
            msg(user("three")),
        ];
        let Replayed {
            history,
            items,
            turns,
            ..
        } = replay(&records);
        assert_eq!(
            history,
            [user("[compaction summary] S"), user("two"), user("three")]
        );
        assert_eq!(turns, 3);
        assert_eq!(items[2], ReplayItem::Compacted);
    }

    #[test]
    fn replay_applies_rewind_to_history_and_transcript() {
        let msg = |m: Message| rec("message", json!({ "message": m }));
        let user = |s: &str| Message::User {
            content: s.into(),
            images: Vec::new(),
        };
        let asst = |s: &str| Message::Assistant {
            content: s.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            sealed: None,
        };
        let records = vec![
            msg(user("one")),
            msg(asst("a1")),
            msg(user("two")),
            msg(asst("a2")),
            rec("plan", json!({ "checklist": "[~] two" })),
            rec("rewind", json!({ "to": 2 })),
            msg(user("two again")),
        ];
        let Replayed {
            history,
            items,
            turns,
            plan,
            ..
        } = replay(&records);
        // As live: a rewind changes the conversation, not the plan.
        assert_eq!(plan, "[~] two");
        assert_eq!(history, [user("one"), asst("a1"), user("two again")]);
        assert_eq!(turns, 2);
        assert_eq!(
            items,
            [
                ReplayItem::User { text: "one".into() },
                ReplayItem::Assistant { text: "a1".into() },
                ReplayItem::User {
                    text: "two again".into()
                },
            ]
        );
    }

    #[test]
    fn replay_keeps_reasoning_and_tool_detail() {
        let msg = |m: Message| rec("message", json!({ "message": m }));
        let records = vec![
            msg(Message::User {
                content: "one".into(),
                images: Vec::new(),
            }),
            msg(Message::Assistant {
                content: "done".into(),
                reasoning: Some("read the file first".into()),
                tool_calls: Vec::new(),
                sealed: None,
            }),
            rec(
                "tool",
                json!({
                    "summary": "edit src/main.rs",
                    "ok": true,
                    "result": "patched",
                    "detail": "@@ -1 +1 @@",
                }),
            ),
            rec(
                "tool",
                json!({ "summary": "shell", "ok": true, "result": "ok" }),
            ),
        ];
        let Replayed { items, .. } = replay(&records);
        assert_eq!(
            items,
            [
                ReplayItem::User { text: "one".into() },
                ReplayItem::Reasoning {
                    text: "read the file first".into()
                },
                ReplayItem::Assistant {
                    text: "done".into()
                },
                ReplayItem::Tool {
                    summary: "edit src/main.rs".into(),
                    ok: true,
                    result: "patched".into(),
                    detail: Some("@@ -1 +1 @@".into()),
                },
                ReplayItem::Tool {
                    summary: "shell".into(),
                    ok: true,
                    result: "ok".into(),
                    detail: None,
                },
            ]
        );
    }

    #[test]
    fn dangling_calls_get_results() {
        let mut h = vec![
            Message::User {
                content: "go".into(),
                images: Vec::new(),
            },
            Message::Assistant {
                content: String::new(),
                reasoning: None,
                tool_calls: vec![ToolCall {
                    id: "a".into(),
                    name: "shell".into(),
                    arguments: "{}".into(),
                }],
                sealed: None,
            },
        ];
        repair_dangling_calls(&mut h);
        assert!(matches!(&h[2], Message::Tool { call_id, .. } if call_id == "a"));
    }

    #[test]
    fn replay_mcp_usage_keeps_first_use_across_compaction_rewind_and_handoff() {
        let user = |s: &str| Message::User {
            content: s.into(),
            images: Vec::new(),
        };
        let msg = |s| rec("message", json!({ "message": user(s) }));
        let use_server = |at, server| rec("mcp_usage", json!({ "at": at, "server": server }));
        let mut records = vec![
            msg("first"),
            use_server(0, "old-server"),
            msg("second"),
            rec(
                "compaction",
                json!({ "cut": 1, "message": user("summary") }),
            ),
            use_server(1, "old-server"),
            use_server(1, "second-server"),
            msg("planner"),
            use_server(2, "planner-server"),
        ];
        assert_eq!(
            replay(&records).mcp_usage.servers(),
            ["old-server", "planner-server", "second-server"]
        );
        records.push(rec("handoff", json!({ "to": 2 })));
        assert_eq!(
            replay(&records).mcp_usage.servers(),
            ["old-server", "second-server"]
        );
        records.push(rec("rewind", json!({ "to": 1 })));
        assert_eq!(replay(&records).mcp_usage.servers(), ["old-server"]);
    }

    #[test]
    fn replay_mcp_usage_does_not_infer_usage_from_legacy_tool_records() {
        let records = [rec(
            "tool",
            json!({ "summary": "mcp__server__echo", "ok": true }),
        )];
        assert!(replay(&records).mcp_usage.servers().is_empty());
    }

    #[test]
    fn replay_tracks_loaded_skills_across_compaction_and_rewind() {
        let msg = |m: Message| rec("message", json!({ "message": m }));
        let user = |s: &str| Message::User {
            content: s.into(),
            images: Vec::new(),
        };
        let asst = |s: &str| Message::Assistant {
            content: s.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            sealed: None,
        };
        let records = vec![
            rec("skill", json!({ "name": "rust-best-practices" })),
            msg(user("/rust-best-practices check")),
            msg(asst("checked")),
            rec("skill", json!({ "name": "release" })),
            msg(user("/release now")),
            msg(asst("ready")),
            // Rewind to before the second user message (index 2) drops `release`.
            rec("rewind", json!({ "to": 2 })),
            // Compacting the first turn keeps `rust-best-practices` at index 0.
            rec(
                "compaction",
                json!({ "cut": 2, "message": user("[compaction summary] S") }),
            ),
            msg(user("next")),
            rec("skill", json!({ "name": "svelte-code-writer" })),
            msg(asst("done")),
        ];
        let replayed = replay(&records);
        assert_eq!(
            replayed.loaded_skills.names(),
            vec!["rust-best-practices", "svelte-code-writer"]
        );

        // Legacy logs without `skill` records recover skills from expanded `<skill ...>` blocks.
        let legacy = vec![
            msg(user(
                "<skill name=\"deploy\" directory=\"/skills/deploy\">\nPaths...\n\nRun it.\n</skill>\n\nship",
            )),
            msg(Message::Tool {
                call_id: "c1".into(),
                content:
                    "<skill name=\"lint\" directory=\"/skills/lint\">\nPaths...\n\nCheck.\n</skill>"
                        .into(),
                images: Vec::new(),
            }),
        ];
        assert_eq!(
            replay(&legacy).loaded_skills.names(),
            vec!["deploy", "lint"]
        );
    }
}
