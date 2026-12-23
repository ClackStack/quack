//! Native ATIF (Agent Trajectory Interchange Format, `ATIF-v1.6`) exporter.
//!
//! Converts a saved `quack` session directory (`events.jsonl` plus any child
//! `agents/<id>.jsonl` logs) into a Harbor-compatible `ATIF-v1.6` trajectory JSON file.
//! Tool outputs (`Message::Tool`) are paired as `observation.results` onto the emitting
//! agent step via `source_call_id == tool_call_id`, and sub-agent logs are exported as
//! sibling trajectory files linked through `subagent_trajectory_ref`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use quack_config::Loaded;
use quack_protocol::Usage;
use quack_providers::{Message, ToolCall};
use quack_store::session::{Record, read_events};
use serde::Serialize;
use serde_json::{Map, Value, json};

pub const SCHEMA_VERSION: &str = "ATIF-v1.6";

#[derive(Debug, Clone, Serialize)]
pub struct Trajectory {
    pub schema_version: String,
    pub session_id: String,
    pub agent: AgentInfo,
    pub steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_metrics: Option<FinalMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentInfo {
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub step_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    pub source: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<AtifToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<Observation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<StepMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_copied_context: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AtifToolCall {
    pub tool_call_id: String,
    pub function_name: String,
    pub arguments: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Observation {
    pub results: Vec<ObservationResult>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObservationResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_trajectory_ref: Option<Vec<SubagentTrajectoryRef>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubagentTrajectoryRef {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trajectory_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct StepMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FinalMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_completion_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_cached_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    pub total_steps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone)]
pub struct ExportReport {
    pub path: PathBuf,
    pub subagent_paths: Vec<PathBuf>,
    pub steps: u32,
}

#[derive(Debug, Clone)]
struct SubagentMeta {
    id: String,
    agent: String,
    model: Option<String>,
}

/// Export a saved session by ID (from `config`'s project sessions dir) to an `ATIF-v1.6`
/// JSON file at `out_path`.
pub fn export_session(
    config: &Loaded,
    session_id: &str,
    out_path: &Path,
) -> Result<ExportReport, String> {
    let ps = crate::session::project_sessions(config);
    let entry = ps
        .find(session_id)
        .map_err(|e| format!("cannot locate session `{session_id}`: {e}"))?;
    let session_dir = ps.dir.join(&entry.dir);
    export_session_dir(&session_dir, &entry.id, out_path).map_err(|e| {
        format!(
            "cannot export ATIF trajectory to {}: {e}",
            out_path.display()
        )
    })
}

/// Export a session directory containing `events.jsonl` (and optional `agents/<id>.jsonl`
/// sub-agent logs) to `ATIF-v1.6` at `out_path`.
pub fn export_session_dir(
    session_dir: &Path,
    session_id: &str,
    out_path: &Path,
) -> std::io::Result<ExportReport> {
    let records = read_events(&session_dir.join("events.jsonl"))?;
    let mut subagent_paths = Vec::new();
    let mut subagent_refs: HashMap<String, Vec<SubagentTrajectoryRef>> = HashMap::new();

    // Pre-export any child sub-agent logs so their relative paths can be linked on the
    // parent `task` tool observation.
    let out_dir = out_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = out_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("trajectory");

    for r in &records {
        if r.kind != "agent" {
            continue;
        }
        let Some(sub_id) = str_field(r, "id") else {
            continue;
        };
        let Some(call_id) = str_field(r, "call_id") else {
            continue;
        };
        let agent_name = str_field(r, "agent").unwrap_or("subagent").to_owned();
        let model = str_field(r, "model").map(str::to_owned);
        let child_log = session_dir.join("agents").join(format!("{sub_id}.jsonl"));
        if !child_log.is_file() {
            continue;
        }
        let Ok(child_records) = read_events(&child_log) else {
            continue;
        };
        let child_sid = format!("{session_id}-{sub_id}");
        let child_name = format!("{stem}.subagent-{}.json", sanitize_segment(sub_id));
        let child_path = out_dir.join(&child_name);
        let child_meta = SubagentMeta {
            id: sub_id.to_owned(),
            agent: agent_name.clone(),
            model,
        };
        let child_traj = build_trajectory(
            &child_records,
            &child_sid,
            Some(&child_meta),
            &HashMap::new(),
        );
        write_json_atomic(&child_path, &child_traj)?;
        subagent_paths.push(child_path);

        let mut extra = Map::new();
        extra.insert("agent".into(), json!(agent_name));
        extra.insert("run_id".into(), json!(sub_id));
        subagent_refs
            .entry(call_id.to_owned())
            .or_default()
            .push(SubagentTrajectoryRef {
                session_id: child_sid,
                trajectory_path: Some(child_name),
                extra: Some(extra),
            });
    }

    let traj = build_trajectory(&records, session_id, None, &subagent_refs);
    let steps = u32::try_from(traj.steps.len()).unwrap_or(u32::MAX);
    write_json_atomic(out_path, &traj)?;
    Ok(ExportReport {
        path: out_path.to_path_buf(),
        subagent_paths,
        steps,
    })
}

/// Convert parsed `events.jsonl` records into an in-memory `ATIF-v1.6` [`Trajectory`].
pub fn build_from_records(records: &[Record], session_id: &str) -> Trajectory {
    build_trajectory(records, session_id, None, &HashMap::new())
}

fn build_trajectory(
    records: &[Record],
    session_id: &str,
    subagent: Option<&SubagentMeta>,
    subagent_refs: &HashMap<String, Vec<SubagentTrajectoryRef>>,
) -> Trajectory {
    let mut version = env!("CARGO_PKG_VERSION").to_owned();
    let mut model_name: Option<String> = subagent.and_then(|s| s.model.clone());
    let mut profile: Option<String> = None;
    let mut reasoning_effort: Option<String> = None;
    let mut cwd: Option<String> = None;

    for r in records {
        match r.kind.as_str() {
            "session_start" => {
                if let Some(v) = str_field(r, "version") {
                    version = v.to_owned();
                }
                if let Some(m) = str_field(r, "model").filter(|m| !m.is_empty()) {
                    model_name = Some(m.to_owned());
                }
                if let Some(p) = str_field(r, "profile").filter(|p| !p.is_empty()) {
                    profile = Some(p.to_owned());
                }
                if let Some(c) = str_field(r, "cwd").filter(|c| !c.is_empty()) {
                    cwd = Some(c.to_owned());
                }
                if let Some(e) = str_field(r, "reasoning_effort").filter(|e| !e.is_empty()) {
                    reasoning_effort = Some(e.to_owned());
                }
            }
            "reasoning_effort" => {
                reasoning_effort = str_field(r, "effort").map(str::to_owned);
            }
            _ => {}
        }
    }

    let mut steps: Vec<Step> = Vec::new();
    let mut call_to_step: HashMap<String, usize> = HashMap::new();
    let mut current_model = model_name.clone();
    // `events.jsonl` writes `usage` right before `Message::Assistant` for each LLM step.
    let mut pending_usage: Option<StepMetrics> = None;
    let mut totals = UsageTotals::default();

    for r in records {
        let ts = (!r.ts.is_empty()).then(|| r.ts.clone());
        match r.kind.as_str() {
            "session_context" => {
                if let Some(text) = str_field(r, "text").filter(|t| !t.trim().is_empty()) {
                    let mut extra = Map::new();
                    extra.insert("session_context".into(), Value::Bool(true));
                    steps.push(Step {
                        step_id: next_step_id(&steps),
                        timestamp: ts,
                        source: "system",
                        message: text.to_owned(),
                        model_name: None,
                        reasoning_content: None,
                        tool_calls: None,
                        observation: None,
                        metrics: None,
                        is_copied_context: None,
                        extra: Some(extra),
                    });
                }
            }
            "model_switch" => {
                if let Some(m) = str_field(r, "to")
                    .or_else(|| str_field(r, "model"))
                    .filter(|m| !m.is_empty())
                {
                    current_model = Some(m.to_owned());
                }
            }
            "request_start" => {
                totals.request_starts += 1;
            }
            "agent_request_start" => {
                totals.agent_request_starts += 1;
            }
            "usage" => {
                let parsed = parse_usage_record(r);
                totals.add_main(&parsed);
                // Only attach non-side-request usage to the next main assistant step.
                if str_field(r, "side").is_none() {
                    pending_usage = parsed.into_step_metrics();
                }
            }
            "agent_usage" => {
                let parsed = parse_usage_record(r);
                totals.add_agent(&parsed);
            }
            "compaction" => {
                totals.compactions += 1;
            }
            "message" => {
                let Some(msg) = r
                    .data
                    .get("message")
                    .and_then(|v| serde_json::from_value::<Message>(v.clone()).ok())
                else {
                    continue;
                };
                match msg {
                    Message::User { content, .. } => {
                        steps.push(Step {
                            step_id: next_step_id(&steps),
                            timestamp: ts,
                            source: "user",
                            message: content,
                            model_name: None,
                            reasoning_content: None,
                            tool_calls: None,
                            observation: None,
                            metrics: None,
                            is_copied_context: None,
                            extra: None,
                        });
                    }
                    Message::Nudge { content } => {
                        let mut extra = Map::new();
                        if let Some(steer) = str_field(r, "steer_text") {
                            extra.insert("steer".into(), Value::Bool(true));
                            extra.insert("steer_text".into(), Value::String(steer.to_owned()));
                        } else {
                            extra.insert("nudge".into(), Value::Bool(true));
                        }
                        steps.push(Step {
                            step_id: next_step_id(&steps),
                            timestamp: ts,
                            source: "user",
                            message: content,
                            model_name: None,
                            reasoning_content: None,
                            tool_calls: None,
                            observation: None,
                            metrics: None,
                            is_copied_context: None,
                            extra: Some(extra),
                        });
                    }
                    Message::System { content } => {
                        steps.push(Step {
                            step_id: next_step_id(&steps),
                            timestamp: ts,
                            source: "system",
                            message: content,
                            model_name: None,
                            reasoning_content: None,
                            tool_calls: None,
                            observation: None,
                            metrics: None,
                            is_copied_context: None,
                            extra: None,
                        });
                    }
                    Message::Compaction { content, .. } => {
                        steps.push(Step {
                            step_id: next_step_id(&steps),
                            timestamp: ts,
                            source: "system",
                            message: content,
                            model_name: None,
                            reasoning_content: None,
                            tool_calls: None,
                            observation: None,
                            metrics: None,
                            is_copied_context: Some(true),
                            extra: None,
                        });
                    }
                    Message::Assistant {
                        content,
                        reasoning,
                        tool_calls,
                        ..
                    } => {
                        let step_idx = steps.len();
                        let atif_calls = if tool_calls.is_empty() {
                            None
                        } else {
                            let converted: Vec<AtifToolCall> = tool_calls
                                .iter()
                                .map(|tc| {
                                    call_to_step.insert(tc.id.clone(), step_idx);
                                    convert_tool_call(tc)
                                })
                                .collect();
                            Some(converted)
                        };
                        let reasoning_content = reasoning.filter(|t| !t.trim().is_empty());
                        steps.push(Step {
                            step_id: next_step_id(&steps),
                            timestamp: ts,
                            source: "agent",
                            message: content,
                            model_name: current_model.clone(),
                            reasoning_content,
                            tool_calls: atif_calls,
                            observation: None,
                            metrics: pending_usage.take(),
                            is_copied_context: None,
                            extra: None,
                        });
                    }
                    Message::Tool {
                        call_id, content, ..
                    } => {
                        let target_idx = call_to_step.get(&call_id).copied().or_else(|| {
                            steps
                                .iter()
                                .rposition(|s| s.source == "agent" && s.tool_calls.is_some())
                        });
                        let result = ObservationResult {
                            source_call_id: Some(call_id.clone()),
                            content: Some(content),
                            subagent_trajectory_ref: subagent_refs.get(&call_id).cloned(),
                        };
                        if let Some(idx) = target_idx {
                            steps[idx]
                                .observation
                                .get_or_insert_with(Observation::default)
                                .results
                                .push(result);
                        } else {
                            // Orphan tool result (e.g. after truncation): preserve it cleanly.
                            steps.push(Step {
                                step_id: next_step_id(&steps),
                                timestamp: ts,
                                source: "system",
                                message: String::new(),
                                model_name: None,
                                reasoning_content: None,
                                tool_calls: None,
                                observation: Some(Observation {
                                    results: vec![result],
                                }),
                                metrics: None,
                                is_copied_context: None,
                                extra: None,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut agent_extra = Map::new();
    if let Some(p) = profile {
        agent_extra.insert("profile".into(), Value::String(p));
    }
    if let Some(e) = reasoning_effort {
        agent_extra.insert("reasoning_effort".into(), Value::String(e));
    }
    if let Some(sub) = subagent {
        agent_extra.insert("subagent".into(), Value::String(sub.agent.clone()));
        agent_extra.insert("run_id".into(), Value::String(sub.id.clone()));
    }
    let mut traj_extra = Map::new();
    if let Some(c) = cwd {
        traj_extra.insert("cwd".into(), Value::String(c));
    }

    let final_metrics = totals.into_final_metrics(u32::try_from(steps.len()).unwrap_or(u32::MAX));

    Trajectory {
        schema_version: SCHEMA_VERSION.to_owned(),
        session_id: session_id.to_owned(),
        agent: AgentInfo {
            name: "quack".to_owned(),
            version,
            model_name,
            extra: (!agent_extra.is_empty()).then_some(agent_extra),
        },
        steps,
        final_metrics: Some(final_metrics),
        extra: (!traj_extra.is_empty()).then_some(traj_extra),
    }
}

fn next_step_id(steps: &[Step]) -> u32 {
    u32::try_from(steps.len() + 1).unwrap_or(u32::MAX)
}

fn str_field<'a>(r: &'a Record, key: &str) -> Option<&'a str> {
    r.data.get(key).and_then(Value::as_str)
}

fn convert_tool_call(tc: &ToolCall) -> AtifToolCall {
    let arguments = match serde_json::from_str::<Value>(&tc.arguments) {
        Ok(Value::Object(map)) => map,
        Ok(other) => {
            let mut m = Map::new();
            m.insert("value".into(), other);
            m
        }
        Err(_) => {
            let mut m = Map::new();
            m.insert("_raw".into(), Value::String(tc.arguments.clone()));
            m
        }
    };
    AtifToolCall {
        tool_call_id: tc.id.clone(),
        function_name: tc.name.clone(),
        arguments,
    }
}

#[derive(Debug, Default)]
struct ParsedUsage {
    usage: Option<Usage>,
    cost: Option<f64>,
}

impl ParsedUsage {
    fn into_step_metrics(self) -> Option<StepMetrics> {
        let u = self.usage?;
        let mut extra = Map::new();
        if let Some(cw) = u.cache_write_tokens {
            extra.insert("cache_write_tokens".into(), json!(cw));
        }
        if let Some(rt) = u.reasoning_tokens {
            extra.insert("reasoning_tokens".into(), json!(rt));
        }
        Some(StepMetrics {
            prompt_tokens: Some(u64::from(u.prompt_tokens)),
            completion_tokens: Some(u64::from(u.completion_tokens)),
            cached_tokens: u.cached_prompt_tokens.map(u64::from),
            cost_usd: self.cost,
            extra: (!extra.is_empty()).then_some(extra),
        })
    }
}

fn parse_usage_record(r: &Record) -> ParsedUsage {
    let usage = r
        .data
        .get("usage")
        .and_then(|v| serde_json::from_value::<Usage>(v.clone()).ok());
    let cost = r
        .data
        .get("cost")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite());
    ParsedUsage { usage, cost }
}

#[derive(Debug, Default)]
struct UsageTotals {
    request_starts: u64,
    agent_request_starts: u64,
    usage_reports: u64,
    main_calls: u64,
    agent_calls: u64,
    compactions: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_tokens: u64,
    saw_cached: bool,
    cache_write_tokens: u64,
    saw_cache_write: bool,
    reasoning_tokens: u64,
    saw_reasoning: bool,
    cost_usd: f64,
    priced_calls: u64,
}

impl UsageTotals {
    fn add_main(&mut self, p: &ParsedUsage) {
        self.main_calls += 1;
        self.add_common(p);
    }

    fn add_agent(&mut self, p: &ParsedUsage) {
        self.agent_calls += 1;
        self.add_common(p);
    }

    fn add_common(&mut self, p: &ParsedUsage) {
        if let Some(u) = &p.usage {
            self.usage_reports += 1;
            self.prompt_tokens = self
                .prompt_tokens
                .saturating_add(u64::from(u.prompt_tokens));
            self.completion_tokens = self
                .completion_tokens
                .saturating_add(u64::from(u.completion_tokens));
            if let Some(c) = u.cached_prompt_tokens {
                self.saw_cached = true;
                self.cached_tokens = self.cached_tokens.saturating_add(u64::from(c));
            }
            if let Some(cw) = u.cache_write_tokens {
                self.saw_cache_write = true;
                self.cache_write_tokens = self.cache_write_tokens.saturating_add(u64::from(cw));
            }
            if let Some(rt) = u.reasoning_tokens {
                self.saw_reasoning = true;
                self.reasoning_tokens = self.reasoning_tokens.saturating_add(u64::from(rt));
            }
        }
        if let Some(c) = p.cost {
            self.priced_calls += 1;
            self.cost_usd += c;
        }
    }

    fn into_final_metrics(self, total_steps: u32) -> FinalMetrics {
        let total_calls = (self.main_calls + self.agent_calls)
            .max(self.request_starts + self.agent_request_starts);
        let mut extra = Map::new();
        if total_calls > 0 {
            extra.insert("model_calls".into(), json!(total_calls));
        }
        if self.agent_calls > 0 {
            extra.insert("sub_agent_calls".into(), json!(self.agent_calls));
        }
        if self.compactions > 0 {
            extra.insert("compaction_count".into(), json!(self.compactions));
        }
        if self.saw_cache_write {
            extra.insert("cache_write_tokens".into(), json!(self.cache_write_tokens));
        }
        if self.saw_reasoning {
            extra.insert("reasoning_tokens".into(), json!(self.reasoning_tokens));
        }
        let unreported = total_calls.saturating_sub(self.usage_reports);
        if unreported > 0 {
            extra.insert("unreported_calls".into(), json!(unreported));
        }
        FinalMetrics {
            total_prompt_tokens: (self.usage_reports > 0).then_some(self.prompt_tokens),
            total_completion_tokens: (self.usage_reports > 0).then_some(self.completion_tokens),
            total_cached_tokens: self.saw_cached.then_some(self.cached_tokens),
            total_cost_usd: (self.priced_calls > 0).then_some(self.cost_usd),
            total_steps,
            extra: (!extra.is_empty()).then_some(extra),
        }
    }
}

fn sanitize_segment(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    text.push('\n');
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("atif.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    let renamed = match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            let _ = std::fs::remove_file(path);
            std::fs::rename(&tmp, path)
        }
        Err(e) => Err(e),
    };
    renamed.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(kind: &str, ts: &str, data: Value) -> Record {
        Record {
            kind: kind.to_owned(),
            ts: ts.to_owned(),
            data: data.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn converts_messages_usage_tool_observations_and_subagent_refs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let session_dir = dir.path().join("sess");
        std::fs::create_dir_all(session_dir.join("agents")).expect("mkdir");

        let child_lines = [
            json!({"v": 1, "t": "session_start", "ts": "2026-12-22T00:00:02Z", "agent": "explore", "model": "mock/small", "profile": "generic"}),
            json!({"v": 1, "t": "message", "ts": "2026-12-22T00:00:02Z", "message": Message::User { content: "find foo".into(), images: vec![] }}),
            json!({"v": 1, "t": "request_start", "ts": "2026-12-22T00:00:02Z"}),
            json!({"v": 1, "t": "usage", "ts": "2026-12-22T00:00:03Z", "usage": Usage { prompt_tokens: 50, completion_tokens: 10, cached_prompt_tokens: Some(20), cache_write_tokens: None, reasoning_tokens: None }, "cost": 0.01}),
            json!({"v": 1, "t": "message", "ts": "2026-12-22T00:00:03Z", "message": Message::Assistant { content: "found foo in a.rs".into(), reasoning: None, tool_calls: vec![], sealed: None }}),
        ];
        std::fs::write(
            session_dir.join("agents/explore-1.jsonl"),
            child_lines
                .iter()
                .map(|v| serde_json::to_string(v).expect("json"))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .expect("write child");

        let main_lines = [
            json!({"v": 1, "t": "session_start", "ts": "2026-12-22T00:00:00Z", "version": "0.9.0", "cwd": "/app", "model": "harbor/kimi-k3", "profile": "kimi-code"}),
            json!({"v": 1, "t": "reasoning_effort", "ts": "2026-12-22T00:00:00Z", "model": "harbor/kimi-k3", "effort": "high"}),
            json!({"v": 1, "t": "session_context", "ts": "2026-12-22T00:00:00Z", "text": "<context>root</context>"}),
            json!({"v": 1, "t": "message", "ts": "2026-12-22T00:00:01Z", "message": Message::User { content: "fix bug".into(), images: vec![] }}),
            json!({"v": 1, "t": "request_start", "ts": "2026-12-22T00:00:01Z"}),
            json!({"v": 1, "t": "usage", "ts": "2026-12-22T00:00:02Z", "usage": Usage { prompt_tokens: 100, completion_tokens: 25, cached_prompt_tokens: Some(40), cache_write_tokens: None, reasoning_tokens: Some(12) }, "cost": 0.05}),
            json!({"v": 1, "t": "message", "ts": "2026-12-22T00:00:02Z", "message": Message::Assistant { content: "Checking.".into(), reasoning: Some("think first".into()), tool_calls: vec![ToolCall { id: "c1".into(), name: "task".into(), arguments: r#"{"agent":"explore"}"#.into() }], sealed: None }}),
            json!({"v": 1, "t": "agent", "ts": "2026-12-22T00:00:02Z", "id": "explore-1", "agent": "explore", "call_id": "c1", "model": "mock/small"}),
            json!({"v": 1, "t": "agent_request_start", "ts": "2026-12-22T00:00:02Z", "agent": "explore-1"}),
            json!({"v": 1, "t": "agent_usage", "ts": "2026-12-22T00:00:03Z", "agent": "explore-1", "usage": Usage { prompt_tokens: 50, completion_tokens: 10, cached_prompt_tokens: Some(20), cache_write_tokens: None, reasoning_tokens: None }, "cost": 0.01}),
            json!({"v": 1, "t": "message", "ts": "2026-12-22T00:00:03Z", "message": Message::Tool { call_id: "c1".into(), content: "Report: found foo".into(), images: vec![] }}),
            json!({"v": 1, "t": "request_start", "ts": "2026-12-22T00:00:04Z"}),
            json!({"v": 1, "t": "usage", "ts": "2026-12-22T00:00:05Z", "usage": Usage { prompt_tokens: 160, completion_tokens: 15, cached_prompt_tokens: Some(100), cache_write_tokens: None, reasoning_tokens: None }, "cost": 0.04}),
            json!({"v": 1, "t": "message", "ts": "2026-12-22T00:00:05Z", "message": Message::Assistant { content: "All fixed.".into(), reasoning: None, tool_calls: vec![], sealed: None }}),
        ];
        std::fs::write(
            session_dir.join("events.jsonl"),
            main_lines
                .iter()
                .map(|v| serde_json::to_string(v).expect("json"))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .expect("write main");

        let out = dir.path().join("out/trajectory.json");
        let report = export_session_dir(&session_dir, "abc123", &out).expect("export");
        assert_eq!(report.steps, 4);
        assert_eq!(report.subagent_paths.len(), 1);
        assert!(report.subagent_paths[0].is_file());

        let doc: Value = serde_json::from_str(&std::fs::read_to_string(&out).expect("read"))
            .expect("valid json");
        assert_eq!(doc["schema_version"], "ATIF-v1.6");
        assert_eq!(doc["session_id"], "abc123");
        assert_eq!(doc["agent"]["name"], "quack");
        assert_eq!(doc["agent"]["model_name"], "harbor/kimi-k3");
        assert_eq!(doc["agent"]["extra"]["profile"], "kimi-code");
        assert_eq!(doc["agent"]["extra"]["reasoning_effort"], "high");

        let steps = doc["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0]["source"], "system");
        assert_eq!(steps[1]["source"], "user");
        assert_eq!(steps[2]["source"], "agent");
        assert_eq!(steps[2]["reasoning_content"], "think first");
        assert_eq!(steps[2]["metrics"]["prompt_tokens"], 100);
        assert_eq!(steps[2]["metrics"]["cached_tokens"], 40);
        assert_eq!(steps[2]["tool_calls"][0]["tool_call_id"], "c1");
        assert_eq!(steps[2]["tool_calls"][0]["function_name"], "task");
        assert_eq!(steps[2]["tool_calls"][0]["arguments"]["agent"], "explore");
        assert_eq!(
            steps[2]["observation"]["results"][0]["source_call_id"],
            "c1"
        );
        assert_eq!(
            steps[2]["observation"]["results"][0]["content"],
            "Report: found foo"
        );
        assert_eq!(
            steps[2]["observation"]["results"][0]["subagent_trajectory_ref"][0]["trajectory_path"],
            "trajectory.subagent-explore-1.json"
        );
        assert_eq!(steps[3]["source"], "agent");
        assert_eq!(steps[3]["message"], "All fixed.");
        assert_eq!(steps[3]["metrics"]["prompt_tokens"], 160);

        assert_eq!(doc["final_metrics"]["total_prompt_tokens"], 310);
        assert_eq!(doc["final_metrics"]["total_completion_tokens"], 50);
        assert_eq!(doc["final_metrics"]["total_cached_tokens"], 160);
        assert_eq!(doc["final_metrics"]["total_steps"], 4);
        assert!(
            (doc["final_metrics"]["total_cost_usd"]
                .as_f64()
                .expect("cost")
                - 0.10)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn malformed_tool_arguments_still_produce_valid_object() {
        let records = vec![rec(
            "message",
            "2026-12-22T00:00:00Z",
            json!({
                "message": Message::Assistant {
                    content: String::new(),
                    reasoning: None,
                    tool_calls: vec![ToolCall {
                        id: "bad-1".into(),
                        name: "shell".into(),
                        arguments: "{not json".into(),
                    }],
                    sealed: None,
                }
            }),
        )];
        let traj = build_from_records(&records, "s1");
        let tc = &traj.steps[0].tool_calls.as_ref().expect("calls")[0];
        assert_eq!(tc.arguments.get("_raw"), Some(&json!("{not json")));
    }
}
