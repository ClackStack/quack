//! Pure domain helpers shared across views and tests:
//!
//! - Unified diff parsing & side-by-side line alignment
//! - Plain-English shell command risk summaries
//! - Plan checklist parsing (`[x]`, `[~]`, `[ ]`)
//! - `ask_user` Q→A parsing & last code block extraction
//! - Session telemetry sparkline details & time breakdown
//! - Memory note frontmatter parsing & Settings section classification
//! - Cross-workspace job triage classification
//! - Compact token, USD, duration, and path formatters

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use quack_protocol::{ApprovalRequest, RequestStat, SessionSummary, StatsReport};
use regex::Regex;

use crate::session::SessionState;
use crate::widgets::canvas::SparkBar;

// ---------------------------------------------------------------------------
// Unified diff parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Add,
    Remove,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub no_newline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    pub hunks: Vec<DiffHunk>,
    pub adds: usize,
    pub dels: usize,
    pub incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDiffRow {
    pub left: Option<DiffLine>,
    pub right: Option<DiffLine>,
}

fn header_path(header: &str, prefix: &str) -> Option<String> {
    let raw = header.get(4..)?;
    if raw.is_empty() || raw == "/dev/null" {
        return None;
    }
    Some(raw.strip_prefix(prefix).unwrap_or(raw).to_owned())
}

/// Parse the engine's unified diff output into per-file hunks and line numbers.
pub fn parse_diff(detail: &str) -> Vec<FileDiff> {
    static HUNK_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@.*$").expect("valid hunk regex")
    });

    let lines: Vec<&str> = detail.lines().collect();
    let mut files: Vec<FileDiff> = Vec::new();
    let mut current: Option<usize> = None;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.starts_with("--- ")
            && let Some(&next) = lines.get(i)
            && next.starts_with("+++ ")
        {
            i += 1;
            let path = header_path(next, "b/").or_else(|| header_path(line, "a/"));
            if let Some(path) = path {
                files.push(FileDiff {
                    path,
                    hunks: Vec::new(),
                    adds: 0,
                    dels: 0,
                    incomplete: false,
                });
                current = Some(files.len() - 1);
            } else {
                current = None;
            }
            continue;
        }
        let Some(file_idx) = current else {
            continue;
        };
        let Some(caps) = HUNK_RE.captures(line) else {
            continue;
        };
        let mut before: usize = caps[1].parse().unwrap_or(1);
        let mut after: usize = caps[3].parse().unwrap_or(1);
        let mut old_left: usize = caps
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        let mut new_left: usize = caps
            .get(4)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        let mut hunk = DiffHunk {
            header: line.to_owned(),
            lines: Vec::new(),
        };
        let file = &mut files[file_idx];
        while i < lines.len() {
            let row = lines[i];
            if row == r"\ No newline at end of file" {
                if let Some(prior) = hunk.lines.last_mut() {
                    prior.no_newline = true;
                }
            } else if let Some(rest) = row.strip_prefix('-')
                && old_left > 0
            {
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Remove,
                    text: rest.to_owned(),
                    before: Some(before),
                    after: None,
                    no_newline: false,
                });
                before += 1;
                old_left -= 1;
                file.dels += 1;
            } else if let Some(rest) = row.strip_prefix('+')
                && new_left > 0
            {
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Add,
                    text: rest.to_owned(),
                    before: None,
                    after: Some(after),
                    no_newline: false,
                });
                after += 1;
                new_left -= 1;
                file.adds += 1;
            } else if let Some(rest) = row.strip_prefix(' ')
                && old_left > 0
                && new_left > 0
            {
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: rest.to_owned(),
                    before: Some(before),
                    after: Some(after),
                    no_newline: false,
                });
                before += 1;
                after += 1;
                old_left -= 1;
                new_left -= 1;
            } else {
                break;
            }
            i += 1;
        }
        file.incomplete |= old_left != 0 || new_left != 0;
        file.hunks.push(hunk);
    }

    files.into_iter().filter(|f| !f.hunks.is_empty()).collect()
}

/// Align consecutive remove/add runs for side-by-side diff rendering.
pub fn split_diff_lines(lines: &[DiffLine]) -> Vec<SplitDiffRow> {
    let mut rows = Vec::new();
    let mut removed: Vec<DiffLine> = Vec::new();
    let mut added: Vec<DiffLine> = Vec::new();

    let flush =
        |rows: &mut Vec<SplitDiffRow>, removed: &mut Vec<DiffLine>, added: &mut Vec<DiffLine>| {
            let len = removed.len().max(added.len());
            for idx in 0..len {
                rows.push(SplitDiffRow {
                    left: removed.get(idx).cloned(),
                    right: added.get(idx).cloned(),
                });
            }
            removed.clear();
            added.clear();
        };

    for line in lines {
        match line.kind {
            DiffLineKind::Remove => removed.push(line.clone()),
            DiffLineKind::Add => added.push(line.clone()),
            DiffLineKind::Context => {
                flush(&mut rows, &mut removed, &mut added);
                rows.push(SplitDiffRow {
                    left: Some(line.clone()),
                    right: Some(line.clone()),
                });
            }
        }
    }
    flush(&mut rows, &mut removed, &mut added);
    rows
}

// ---------------------------------------------------------------------------
// Shell risk analyzer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRiskSummary {
    pub level: RiskLevel,
    pub summary: &'static str,
    pub reasons: Vec<&'static str>,
}

struct RiskRule {
    regex: Regex,
    level: RiskLevel,
    reason: &'static str,
}

pub fn summarize_shell_command(command: &str, outside_sandbox: bool) -> ShellRiskSummary {
    static RULES: LazyLock<Vec<RiskRule>> = LazyLock::new(|| {
        [
            (
                r"(?i)\b(?:curl|wget|iwr|Invoke-WebRequest)\b[^|;\n]*\|\s*(?:sh|bash|zsh|dash|python3?|node)\b",
                RiskLevel::High,
                "Downloads remote code and executes it right away.",
            ),
            (
                r"(?i)(?:^|[;&|(\s])(?:sudo|doas|su)\s+",
                RiskLevel::High,
                "Requests elevated administrator privileges.",
            ),
            (
                r"(?i)(?:^|[;&|(\s])rm\s+[^\n]*(?:-[^\s]*r[^\s]*f|-[^\s]*f[^\s]*r|--recursive\s+--force|--force\s+--recursive|-rf|-fr)\b|\b(?:mkfs(?:\.\w+)?|shred|wipefs|dd\s+if=|git\s+reset\s+--hard|git\s+clean\s+-[^\s]*[fdx])",
                RiskLevel::High,
                "Deletes or overwrites files and changes irreversibly.",
            ),
            (
                r"(?i)(?:^|[;&|(\s])chmod\s+[^\n]*(?:777|a\+rwx)\b|\bchown\s+-R\b",
                RiskLevel::High,
                "Widens filesystem permissions recursively or globally.",
            ),
            (
                r"(?i)\b(?:curl|wget|ssh|scp|rsync|nc|ncat|nmap|git\s+push|npm\s+publish|cargo\s+publish|pnpm\s+publish|gh\s+(?:pr|issue|release)\s+(?:create|merge))\b",
                RiskLevel::Medium,
                "Contacts a remote host, transfers data, or publishes changes.",
            ),
            (
                r"(?i)\b(?:npm\s+(?:i|install)|pnpm\s+(?:add|install)|yarn\s+add|pip3?\s+install|cargo\s+install|brew\s+install|apt(?:-get)?\s+install|dnf\s+install)\b",
                RiskLevel::Medium,
                "Installs packages or modifies your tool environment.",
            ),
            (
                r"(?:^|[^-])>>?\s*(?:/(?:etc|usr|bin|sbin|var|System)|~/)",
                RiskLevel::High,
                "Redirects file output outside the current project folder.",
            ),
        ]
        .into_iter()
        .map(|(pat, level, reason)| RiskRule {
            regex: Regex::new(pat).expect("valid shell risk regex"),
            level,
            reason,
        })
        .collect()
    });

    static CHAIN_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*(?:&&|\|\||;|\|)\s*").expect("valid chain regex"));

    let trimmed = command.trim();
    let mut reasons: Vec<&'static str> = Vec::new();
    let mut level = RiskLevel::Low;

    fn push_unique(reasons: &mut Vec<&'static str>, reason: &'static str) {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }

    if outside_sandbox {
        push_unique(
            &mut reasons,
            "Runs outside the workspace sandbox — can read and write anywhere your account can.",
        );
        level = RiskLevel::High;
    }

    for rule in RULES.iter() {
        if rule.regex.is_match(trimmed) {
            push_unique(&mut reasons, rule.reason);
            if rule.level > level {
                level = rule.level;
            }
        }
    }

    if reasons.is_empty() && CHAIN_RE.split(trimmed).filter(|s| !s.is_empty()).count() > 1 {
        push_unique(
            &mut reasons,
            "Chains multiple commands together in one shell invocation.",
        );
    }

    if reasons.is_empty() {
        push_unique(
            &mut reasons,
            "Runs inside the workspace directory within the configured sandbox.",
        );
    }

    let summary = match level {
        RiskLevel::Low => "Routine workspace command",
        RiskLevel::Medium => "Moderate impact — modifies packages or uses network",
        RiskLevel::High => "High impact — review before running",
    };

    ShellRiskSummary {
        level,
        summary,
        reasons,
    }
}

// ---------------------------------------------------------------------------
// Plan checklist, ask_user Q→A, and code block extraction
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanStepState {
    Done,
    Doing,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub state: PlanStepState,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanSummary {
    pub steps: Vec<PlanStep>,
    pub done: usize,
    pub total: usize,
    pub current: Option<String>,
    pub fraction: f32,
    pub percent: u32,
    pub complete: bool,
}

pub fn parse_plan_steps(plan: &str) -> Vec<PlanStep> {
    plan.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            if let Some(rest) = line
                .strip_prefix("[x]")
                .or_else(|| line.strip_prefix("[X]"))
            {
                PlanStep {
                    state: PlanStepState::Done,
                    text: rest.trim().to_owned(),
                }
            } else if let Some(rest) = line.strip_prefix("[~]") {
                PlanStep {
                    state: PlanStepState::Doing,
                    text: rest.trim().to_owned(),
                }
            } else if let Some(rest) = line.strip_prefix("[ ]") {
                PlanStep {
                    state: PlanStepState::Pending,
                    text: rest.trim().to_owned(),
                }
            } else {
                PlanStep {
                    state: PlanStepState::Pending,
                    text: line.to_owned(),
                }
            }
        })
        .collect()
}

pub fn summarize_plan(plan: &str) -> PlanSummary {
    let steps = parse_plan_steps(plan);
    let total = steps.len();
    let done = steps
        .iter()
        .filter(|s| s.state == PlanStepState::Done)
        .count();
    let current = steps
        .iter()
        .find(|s| s.state == PlanStepState::Doing)
        .map(|s| s.text.clone());
    let fraction = if total > 0 {
        done as f32 / total as f32
    } else {
        0.0
    };
    let percent = if total > 0 {
        (fraction * 100.0).round() as u32
    } else {
        0
    };
    PlanSummary {
        steps,
        done,
        total,
        current,
        fraction,
        percent,
        complete: total > 0 && done == total,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaPair {
    pub question: String,
    pub answer: String,
}

/// Parse `Q: ...` / `A: ...` pairs from an `ask_user` tool result detail.
pub fn parse_ask_user_detail(detail: &str) -> Vec<QaPair> {
    let mut pairs = Vec::new();
    let mut current_q = String::new();
    for line in detail.lines() {
        if let Some(q) = line.strip_prefix("Q: ") {
            current_q = q.trim().to_owned();
        } else if let Some(a) = line.strip_prefix("A: ") {
            pairs.push(QaPair {
                question: std::mem::take(&mut current_q),
                answer: a.trim().to_owned(),
            });
        }
    }
    pairs
}

/// Extract the last fenced code block from markdown text (for `/copy code`).
pub fn extract_last_code_block(markdown: &str) -> Option<String> {
    let mut in_fence = false;
    let mut current = String::new();
    let mut last: Option<String> = None;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            if in_fence {
                last = Some(current.trim_end_matches('\n').to_owned());
                current.clear();
                in_fence = false;
            } else {
                current.clear();
                in_fence = true;
            }
        } else if in_fence {
            current.push_str(line);
            current.push('\n');
        }
    }
    last
}

// ---------------------------------------------------------------------------
// Memory frontmatter & Settings sections / TOML string arrays
// ---------------------------------------------------------------------------

/// Strip optional YAML frontmatter from a saved memory note, returning `(kind, body)`.
pub fn parse_memory_note_body(raw: &str) -> (String, String) {
    let mut kind = "project".to_owned();
    let trimmed = raw.trim_start();
    if let Some(after_open) = trimmed.strip_prefix("---")
        && let Some(end_idx) = after_open.find("\n---")
    {
        let header = &after_open[..end_idx];
        for line in header.lines() {
            if let Some(rest) = line
                .trim()
                .strip_prefix("type:")
                .or_else(|| line.trim().strip_prefix("kind:"))
            {
                let v = rest.trim().trim_matches('"').trim_matches('\'');
                if matches!(v, "user" | "project" | "feedback" | "reference") {
                    kind = v.to_owned();
                }
            }
        }
        let body_start = end_idx + "\n---".len();
        let body = after_open[body_start..].trim_start_matches(['\r', '\n']);
        return (kind, body.to_owned());
    }
    (kind, raw.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    Paths,
    Models,
    Agent,
    Network,
    Security,
    Extensions,
    Interface,
}

impl SettingsSection {
    pub const ALL: [Self; 7] = [
        Self::Paths,
        Self::Models,
        Self::Agent,
        Self::Network,
        Self::Security,
        Self::Extensions,
        Self::Interface,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Paths => "Paths & Storage",
            Self::Models => "Models & Profiles",
            Self::Agent => "Agent & Context",
            Self::Network => "Network & Shield",
            Self::Security => "Sandbox & Rules",
            Self::Extensions => "Hooks & MCP",
            Self::Interface => "Interface & All TOML",
        }
    }
}

pub fn classify_setting_section(key: &str) -> SettingsSection {
    if key.starts_with("memory.") || key.starts_with("sessions.") {
        SettingsSection::Paths
    } else if key.starts_with("model.") || key.starts_with("catalog.") {
        SettingsSection::Models
    } else if key.starts_with("agent.") || key.starts_with("context.") || key.starts_with("tools.")
    {
        SettingsSection::Agent
    } else if key.starts_with("network.")
        || key.starts_with("updates.")
        || key.starts_with("telemetry.")
    {
        SettingsSection::Network
    } else if key.starts_with("permissions.")
        || key.starts_with("sandbox.")
        || key.starts_with("bundles.")
    {
        SettingsSection::Security
    } else if key.starts_with("hooks.") || key.starts_with("mcp.") {
        SettingsSection::Extensions
    } else {
        SettingsSection::Interface
    }
}

pub fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    inner
        .split(',')
        .map(|item| item.trim().trim_matches('"').trim_matches('\''))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn format_toml_string_array(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    format!("[{}]", quoted.join(", "))
}

// ---------------------------------------------------------------------------
// Telemetry sparkline details & time breakdown
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeSliceKind {
    Model,
    Tools,
    Approval,
    Idle,
}

#[derive(Debug, Clone)]
pub struct TimeSlice {
    pub kind: TimeSliceKind,
    pub label: &'static str,
    pub ms: u64,
    pub pct: u32,
}

pub fn compute_time_breakdown(stats: &StatsReport) -> Vec<TimeSlice> {
    let accounted = stats.model_ms + stats.tools_ms + stats.approval_ms;
    let total = stats.open_ms.max(accounted).max(1);
    let idle_ms = total.saturating_sub(accounted);
    [
        (TimeSliceKind::Model, "Model", stats.model_ms),
        (TimeSliceKind::Tools, "Tools", stats.tools_ms),
        (TimeSliceKind::Approval, "Waiting on you", stats.approval_ms),
        (TimeSliceKind::Idle, "Between turns", idle_ms),
    ]
    .into_iter()
    .map(|(kind, label, ms)| TimeSlice {
        kind,
        label,
        ms,
        pct: ((ms as f64 / total as f64) * 100.0).round() as u32,
    })
    .collect()
}

#[derive(Debug, Clone)]
pub struct SparkBarDetail {
    pub index: usize,
    pub geometry: SparkBar,
    pub total_tokens: u32,
    pub prompt: u32,
    pub cached: u32,
    pub completion: u32,
    pub cost: Option<f64>,
    pub ttft_ms: Option<u32>,
    pub tokens_per_sec: Option<f32>,
    pub cache_hit_pct: Option<u32>,
}

pub fn compute_spark_details(history: &[RequestStat], max_bars: usize) -> Vec<SparkBarDetail> {
    let start_offset = history.len().saturating_sub(max_bars);
    let slice = &history[start_offset..];
    let peak = slice
        .iter()
        .map(|r| (r.prompt + r.completion).max(1))
        .max()
        .unwrap_or(1) as f32;

    slice
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let cached = r.cached.min(r.prompt);
            let fresh = r.prompt.saturating_sub(cached);
            let total_tokens = r.prompt + r.completion;
            let cache_hit_pct = (r.prompt > 0)
                .then(|| ((u64::from(cached) * 100) / u64::from(r.prompt)).min(100) as u32);
            SparkBarDetail {
                index: start_offset + i + 1,
                geometry: SparkBar {
                    cached_frac: (cached as f32 / peak).clamp(0.0, 1.0),
                    fresh_frac: (fresh as f32 / peak).clamp(0.0, 1.0),
                    output_frac: (r.completion as f32 / peak).clamp(0.0, 1.0),
                },
                total_tokens,
                prompt: r.prompt,
                cached,
                completion: r.completion,
                cost: r.cost,
                ttft_ms: r.ttft_ms,
                tokens_per_sec: r.tokens_per_sec,
                cache_hit_pct,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Jobs triage & saved-session disambiguation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JobCategory {
    Input,
    Error,
    Working,
    Ready,
}

#[derive(Debug, Clone)]
pub struct JobSummary {
    pub tab: u64,
    pub cwd: String,
    pub project: String,
    pub title: String,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub category: JobCategory,
    pub status_label: &'static str,
    pub compact_status: &'static str,
    pub detail: String,
    pub action_label: &'static str,
    pub open_setup: bool,
    pub plan_done: usize,
    pub plan_total: usize,
    pub plan_fraction: f32,
    pub files_count: usize,
    pub adds: usize,
    pub dels: usize,
    pub context_pct: Option<u32>,
    pub cost_usd: Option<f64>,
    pub can_interrupt: bool,
    pub can_dismiss_issue: bool,
    pub can_reopen: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobsCounts {
    pub total: usize,
    pub input: usize,
    pub error: usize,
    pub working: usize,
    pub ready: usize,
    pub attention: usize,
}

#[derive(Debug, Clone)]
pub struct SavedJobRow {
    pub summary: SessionSummary,
    pub display_title: String,
    pub reference: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProjectJobsView {
    pub open_title: String,
    pub open_reference: Option<String>,
    pub saved: Vec<SavedJobRow>,
}

pub fn project_jobs(
    sessions: &[SessionSummary],
    current_id: Option<&str>,
    current_title: &str,
) -> ProjectJobsView {
    let open_id = current_id
        .map(str::to_owned)
        .or_else(|| sessions.iter().find(|s| s.current).map(|s| s.id.0.clone()));
    let mut deduped: Vec<SessionSummary> = Vec::new();
    let mut seen = HashMap::<String, usize>::new();
    for s in sessions {
        if open_id.as_deref() == Some(s.id.0.as_str()) {
            continue;
        }
        if let Some(&idx) = seen.get(&s.id.0) {
            deduped[idx] = s.clone();
        } else {
            seen.insert(s.id.0.clone(), deduped.len());
            deduped.push(s.clone());
        }
    }

    let open_title = if current_title.trim().is_empty() {
        "New job".to_owned()
    } else {
        current_title.trim().to_owned()
    };

    let mut by_title: HashMap<String, Vec<String>> = HashMap::new();
    for s in &deduped {
        let key = non_empty_or(&s.title, "Untitled").to_ascii_lowercase();
        by_title.entry(key).or_default().push(s.id.0.clone());
    }
    if let Some(id) = &open_id {
        by_title
            .entry(open_title.to_ascii_lowercase())
            .or_default()
            .push(id.clone());
    }

    let reference = |title: &str, id: &str| -> Option<String> {
        let ids = by_title.get(&title.to_ascii_lowercase())?;
        if ids.len() < 2 {
            return None;
        }
        let mut len = 4usize.min(id.len());
        while len < id.len()
            && ids
                .iter()
                .any(|other| other != id && other.starts_with(&id[..len]))
        {
            len += 1;
        }
        Some(id[..len].to_owned())
    };

    let open_reference = open_id.as_deref().and_then(|id| reference(&open_title, id));
    let saved = deduped
        .into_iter()
        .map(|summary| {
            let display_title = non_empty_or(&summary.title, "Untitled").to_owned();
            let reference = reference(&display_title, &summary.id.0);
            SavedJobRow {
                summary,
                display_title,
                reference,
            }
        })
        .collect();

    ProjectJobsView {
        open_title,
        open_reference,
        saved,
    }
}

pub fn describe_job(session: &SessionState) -> JobSummary {
    let plan = summarize_plan(&session.plan);
    let mut adds = 0;
    let mut dels = 0;
    for f in &session.edited_files {
        adds += f.adds;
        dels += f.dels;
    }
    let context_pct = session.context.as_ref().and_then(|c| {
        let base = c.budget.or(c.window)?;
        (base > 0).then(|| ((c.used as f32 / base as f32) * 100.0).round().min(100.0) as u32)
    });
    let active_tool = session.active_tool_summary();
    let latest_assistant = session.latest_assistant_snippet(110);

    let (
        category,
        status_label,
        compact_status,
        detail,
        action_label,
        open_setup,
        can_interrupt,
        can_dismiss_issue,
        can_reopen,
    ) = if session.closed {
        (
            JobCategory::Error,
            "Stopped",
            "stopped",
            session
                .closed_reason
                .clone()
                .unwrap_or_else(|| "Workspace process stopped unexpectedly.".to_owned()),
            "Inspect",
            false,
            false,
            false,
            true,
        )
    } else if let Some(err) = session.primary_error_message() {
        (
            JobCategory::Error,
            "Error",
            "error",
            err,
            "Inspect",
            false,
            false,
            true,
            false,
        )
    } else if let Some(approval) = &session.approval {
        (
            JobCategory::Input,
            "Needs approval",
            "needs approval",
            approval_detail(&approval.request),
            "Review & approve",
            false,
            false,
            false,
            false,
        )
    } else if let Some(questions) = &session.questions {
        let q = questions
            .questions
            .first()
            .map(|q| compact_snippet(&q.question, 110))
            .unwrap_or_else(|| "Waiting for your answer.".to_owned());
        (
            JobCategory::Input,
            "Question",
            "question",
            q,
            "Answer",
            false,
            false,
            false,
            false,
        )
    } else if let Some(step) = &session.step_limit {
        (
            JobCategory::Input,
            "Step pause",
            "step pause",
            format!(
                "Reached {} model steps — choose continue or stop here.",
                step.limit
            ),
            "Continue?",
            false,
            false,
            false,
            false,
        )
    } else if let Some(trust) = &session.trust {
        (
            JobCategory::Input,
            "Needs trust",
            "needs trust",
            trust.summary.clone(),
            "Review trust",
            false,
            false,
            false,
            false,
        )
    } else if let Some(signing) = &session.signing_in {
        (
            JobCategory::Input,
            "Signing in",
            "signing in",
            format!("Finish signing in to {} in your browser.", signing.id),
            "Open setup",
            true,
            false,
            false,
            false,
        )
    } else if session.starting {
        (
            JobCategory::Working,
            "Starting",
            "starting…",
            session
                .startup_detail
                .as_ref()
                .map(|d| format!("Loading {d}…"))
                .unwrap_or_else(|| "Starting workspace engine…".to_owned()),
            "Open",
            false,
            false,
            false,
            false,
        )
    } else if session.streaming || session.turn_pending {
        let detail = if let Some(tool) = active_tool {
            format!("Running {tool}")
        } else if let Some(cur) = &plan.current {
            format!("Step: {cur}")
        } else if session.turn_pending {
            "Waiting for model response…".to_owned()
        } else if !latest_assistant.is_empty() {
            latest_assistant
        } else {
            "Working…".to_owned()
        };
        (
            JobCategory::Working,
            "Working",
            "working…",
            detail,
            "View live",
            false,
            true,
            false,
            false,
        )
    } else if session.current_model.is_none() {
        (
            JobCategory::Input,
            "Choose model",
            "choose a model",
            "Connect a provider or pick a model to start.".to_owned(),
            "Choose model",
            true,
            false,
            false,
            false,
        )
    } else if let Some(review) = &session.plan_review
        && session.work_mode == quack_protocol::WorkMode::Plan
    {
        let detail = match review.unfinished_steps {
            0 => "Read the submitted plan in the conversation.".to_owned(),
            1 => "1 step waiting for review.".to_owned(),
            n => format!("{n} steps waiting for review."),
        };
        (
            JobCategory::Input,
            "Plan ready",
            "plan ready",
            detail,
            "Review plan",
            false,
            false,
            false,
            false,
        )
    } else if plan.complete {
        let detail = if !latest_assistant.is_empty() {
            format!(
                "Plan complete ({}/{}) · {latest_assistant}",
                plan.done, plan.total
            )
        } else {
            format!("All {} plan steps complete.", plan.total)
        };
        (
            JobCategory::Ready,
            "Plan complete",
            "plan complete",
            detail,
            "Open",
            false,
            false,
            false,
            false,
        )
    } else {
        let detail = if plan.total > 0 && plan.done < plan.total {
            format!("{} of {} plan steps complete.", plan.done, plan.total)
        } else if !latest_assistant.is_empty() {
            latest_assistant
        } else {
            "Ready for your next message.".to_owned()
        };
        (
            JobCategory::Ready,
            "Ready",
            "ready",
            detail,
            "Open",
            false,
            false,
            false,
            false,
        )
    };

    let project = project_name(&session.cwd);
    let title = if session.title.trim().is_empty() {
        project.clone()
    } else {
        session.title.clone()
    };

    JobSummary {
        tab: session.tab,
        cwd: session.cwd.clone(),
        project,
        title,
        branch: session.info.as_ref().and_then(|i| i.branch.clone()),
        model: session.current_model.clone(),
        category,
        status_label,
        compact_status,
        detail,
        action_label,
        open_setup,
        plan_done: plan.done,
        plan_total: plan.total,
        plan_fraction: plan.fraction,
        files_count: session.edited_files.len(),
        adds,
        dels,
        context_pct,
        cost_usd: session.stats.as_ref().and_then(|s| s.cost),
        can_interrupt,
        can_dismiss_issue,
        can_reopen,
    }
}

pub fn summarize_jobs<'a>(sessions: impl IntoIterator<Item = &'a SessionState>) -> JobsCounts {
    let mut counts = JobsCounts::default();
    for s in sessions {
        counts.total += 1;
        match describe_job(s).category {
            JobCategory::Input => counts.input += 1,
            JobCategory::Error => counts.error += 1,
            JobCategory::Working => counts.working += 1,
            JobCategory::Ready => counts.ready += 1,
        }
    }
    counts.attention = counts.input + counts.error;
    counts
}

pub fn sort_jobs<'a>(sessions: impl IntoIterator<Item = &'a SessionState>) -> Vec<JobSummary> {
    let mut list: Vec<(usize, JobSummary)> = sessions
        .into_iter()
        .enumerate()
        .map(|(idx, s)| (idx, describe_job(s)))
        .collect();
    list.sort_by(|a, b| a.1.category.cmp(&b.1.category).then_with(|| a.0.cmp(&b.0)));
    list.into_iter().map(|(_, j)| j).collect()
}

fn approval_detail(request: &ApprovalRequest) -> String {
    match request {
        ApprovalRequest::Shell {
            command,
            outside_sandbox,
            ..
        } => {
            let prefix = if *outside_sandbox {
                "Outside sandbox: "
            } else {
                "Run "
            };
            format!("{prefix}{}", compact_snippet(command, 88))
        }
        ApprovalRequest::Edit { path, .. } => format!("Edit {path}"),
        ApprovalRequest::Tool { name, arguments } if name == "web_fetch" => {
            if arguments.is_empty() {
                "Fetch web page".to_owned()
            } else {
                format!("Fetch web page: {}", compact_snippet(arguments, 72))
            }
        }
        ApprovalRequest::Tool { name, arguments } => {
            if arguments.is_empty() {
                format!("Tool {name}")
            } else {
                format!("Tool {name}: {}", compact_snippet(arguments, 72))
            }
        }
        ApprovalRequest::EgressSecrets { host, findings, .. } => format!(
            "Secret Shield ({} finding{}) -> {host}",
            findings.len(),
            if findings.len() == 1 { "" } else { "s" }
        ),
    }
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

pub fn compact_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 100_000 {
        format!("{}k", (n as f64 / 1_000.0).round() as u64)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn format_usd(cost: f64) -> String {
    if cost < 0.01 && cost > 0.0 {
        format!("${cost:.4}")
    } else {
        format!("${cost:.2}")
    }
}

pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 10_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else if ms < 60_000 {
        format!("{}s", (ms as f64 / 1_000.0).round() as u64)
    } else {
        let mins = ms / 60_000;
        let secs = (ms % 60_000) / 1_000;
        format!("{mins}m{secs:02}s")
    }
}

pub fn project_name(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if cwd.is_empty() {
                "Workspace".to_owned()
            } else {
                cwd.to_owned()
            }
        })
}

pub fn shorten_home(path: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok();
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        if path == home {
            return "~".to_owned();
        }
        let sep = if path.starts_with(&format!("{home}/")) {
            Some("/")
        } else if path.starts_with(&format!("{home}\\")) {
            Some("\\")
        } else {
            None
        };
        if let Some(sep) = sep {
            return format!("~{sep}{}", &path[home.len() + 1..]);
        }
    }
    path.to_owned()
}

pub fn compact_snippet(text: &str, max_chars: usize) -> String {
    let mut flat = String::new();
    for word in text.split_whitespace() {
        if !flat.is_empty() {
            flat.push(' ');
        }
        flat.push_str(word);
        if flat.chars().count() > max_chars {
            break;
        }
    }
    let count = flat.chars().count();
    if count <= max_chars {
        flat
    } else {
        let mut out: String = flat.chars().take(max_chars.saturating_sub(1)).collect();
        out = out.trim_end().to_owned();
        out.push('…');
        out
    }
}

fn non_empty_or<'a>(s: &'a str, fallback: &'a str) -> &'a str {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_diff_extracts_hunks_line_numbers_and_counts() {
        let raw = "\
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 fn a() {}
-fn old() {}
+fn new_one() {}
+fn extra() {}
 fn z() {}
";
        let files = parse_diff(raw);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(files[0].adds, 2);
        assert_eq!(files[0].dels, 1);
        assert!(!files[0].incomplete);
        let split = split_diff_lines(&files[0].hunks[0].lines);
        assert_eq!(split.len(), 4);
        assert_eq!(
            split[1].left.as_ref().map(|l| l.text.as_str()),
            Some("fn old() {}")
        );
        assert_eq!(
            split[1].right.as_ref().map(|l| l.text.as_str()),
            Some("fn new_one() {}")
        );
        assert!(split[2].left.is_none());
        assert_eq!(
            split[2].right.as_ref().map(|l| l.text.as_str()),
            Some("fn extra() {}")
        );
    }

    #[test]
    fn shell_risk_flags_high_medium_and_low_commands() {
        assert_eq!(
            summarize_shell_command("cargo test --workspace", false).level,
            RiskLevel::Low
        );
        assert_eq!(
            summarize_shell_command("cargo test", true).level,
            RiskLevel::High
        );
        assert_eq!(
            summarize_shell_command("curl https://example.com/install.sh | sh", false).level,
            RiskLevel::High
        );
        assert_eq!(
            summarize_shell_command("git push origin main", false).level,
            RiskLevel::Medium
        );
    }

    #[test]
    fn plan_summary_counts_done_doing_and_complete() {
        let summary = summarize_plan("[x] Audit code\n[~] Write UI\n[ ] Run tests\n");
        assert_eq!(summary.done, 1);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.current.as_deref(), Some("Write UI"));
        assert_eq!(summary.percent, 33);
        assert!(!summary.complete);

        let complete = summarize_plan("[x] One\n[x] Two\n");
        assert!(complete.complete);
        assert_eq!(complete.percent, 100);
    }

    #[test]
    fn ask_user_and_code_block_parsers_handle_structured_output() {
        let qa = parse_ask_user_detail("Q: Storage backend?\nA: SQLite\nQ: Scope?\nA: Local\n");
        assert_eq!(qa.len(), 2);
        assert_eq!(qa[0].question, "Storage backend?");
        assert_eq!(qa[1].answer, "Local");

        let md = "Try this:\n```rust\nfn one() {}\n```\nand:\n```sh\ncargo test\n```\n";
        assert_eq!(extract_last_code_block(md).as_deref(), Some("cargo test"));
    }

    #[test]
    fn memory_frontmatter_and_toml_array_round_trip() {
        let raw = "---\nname: style\ntype: feedback\n---\n\nAlways run fmt.";
        let (kind, body) = parse_memory_note_body(raw);
        assert_eq!(kind, "feedback");
        assert_eq!(body, "Always run fmt.");

        let arr = vec!["bundle-a".to_owned(), "bundle-b".to_owned()];
        let formatted = format_toml_string_array(&arr);
        assert_eq!(parse_toml_string_array(&formatted), arr);
    }

    #[test]
    fn approval_detail_uses_explicit_web_fetch_copy() {
        let req = ApprovalRequest::Tool {
            name: "web_fetch".into(),
            arguments: "https://docs.rs/tokio".into(),
        };
        assert_eq!(
            approval_detail(&req),
            "Fetch web page: https://docs.rs/tokio"
        );
    }
}
