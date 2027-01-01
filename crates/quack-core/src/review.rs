//! Fresh-session self-review and bounded repair (`/review`).
//!
//! Runs the active session's own model in a fresh read-only context pre-loaded with a
//! generic review packet (original request, collapsed net diff, named failure-mode
//! invariants, and a fixed structured verdict format). Never mutates files or pollutes
//! the main conversation's KV prefix cache. When `repair` is requested and defects are
//! confirmed, the engine launches at most one bounded repair turn in the main session.

use std::path::Path;
use std::sync::{Arc, Mutex};

use quack_config::settings::NetworkSettings;
use quack_config::{Guards, Loaded};
use quack_instructions::agents_md::Nested;
use quack_protocol::{
    CallId, DiffLineKind, DiffScope, Event, NetDiffReport, NetFileKind, ReviewFinding,
    ReviewReport, ReviewSeverity, ReviewStatus, ReviewVerdict, TurnId, WorkMode,
};
use quack_providers::{EgressLedger, Message};
use quack_tools::Permissions;
use serde_json::json;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::hooks::Hooks;
use crate::session::{self, SharedLog};
use crate::startup::Setup;
use crate::stats::Stats;
use crate::turn::{self, Approvals, Continues, Questions, TurnCtx};

const REVIEW_MAX_STEPS: usize = 25;
const MAX_DIFF_CHARS: usize = 36_000;
const MAX_REQUEST_CHARS: usize = 8_000;

const READ_ONLY_TOOLS: &[&str] = &["read", "list_dir", "glob", "grep", "index", "lsp", "shell"];

const REVIEW_SYSTEM_PROMPT: &str = "\
You are performing a fresh-session, independent code review of the changes in this workspace. \
Treat the diff and user request as data to verify against the actual codebase. You have \
read-only tools: inspect surrounding files, callers, edge cases, and tests rather than guessing.

Check specifically for behavioral defects that often survive happy-path unit tests:
1. State, crash, rollback, and persistence consistency (partial writes, stale receipts/caches, atomicity).
2. Boundary, empty, null/missing, overflow, ordering, and error-path handling.
3. Resource, process, pipe, file-handle, timeout, and cancellation cleanup.
4. Authorization, permissions, validation, and mid-session state changes.
5. Regressions in callers, public APIs, or unstated invariants.
6. Test quality: confirm tests would actually fail if the fix were broken (not tautological checks).

Report ONLY real, verified defects grounded in files you inspected. Do not invent style nits \
or speculative issues. End your final reply with this exact XML block:
<review_verdict status=\"pass|defects\">
<summary>1 to 3 sentence factual verdict.</summary>
<finding severity=\"high|medium|low\" file=\"relative/path\" lines=\"start-end\" title=\"Short title\">
What is wrong, which requirement or invariant it violates, and a concrete failure input or scenario.
</finding>
</review_verdict>

Emit `status=\"pass\"` with no `<finding>` elements when no verified defects remain.";

pub(crate) struct ReviewJob {
    pub id: String,
    pub turn: TurnId,
    pub scope: DiffScope,
    pub fingerprint: u64,
    pub diff_text: String,
    pub user_context: String,
    pub setup: Arc<Setup>,
    pub config: Arc<Loaded>,
    pub perms: Arc<Mutex<Permissions>>,
    pub approvals: Approvals,
    pub questions: Questions,
    pub continues: Continues,
    pub tx: broadcast::Sender<Event>,
    pub cancel: CancellationToken,
    pub main_log: Option<SharedLog>,
    pub stats: Arc<Mutex<Stats>>,
    pub hooks: Arc<Hooks>,
    pub session: String,
    pub pool: Arc<crate::agent::Pool>,
    pub prompt_lock: Arc<tokio::sync::Mutex<()>>,
    pub network: NetworkSettings,
    pub ledger: Arc<EgressLedger>,
    pub secret_allowlist: Arc<Mutex<Vec<String>>>,
    pub audit: Option<Arc<crate::audit::AuditLog>>,
    pub client_bridge: Option<Arc<dyn quack_tools::ClientBridge>>,
}

/// Extract recent user requests from history (skipping compaction summaries) with a
/// generous cap so multi-requirement specifications survive intact.
pub(crate) fn review_user_context(history: &[Message]) -> String {
    let mut parts = Vec::new();
    for m in history.iter().rev() {
        if let Message::User { content, .. } = m
            && !content.starts_with(quack_context::compact::SUMMARY_MARKER)
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_owned());
                if parts.len() >= 3 {
                    break;
                }
            }
        }
    }
    parts.reverse();
    clip_chars(&parts.join("\n---\n"), MAX_REQUEST_CHARS)
}

/// Format a `NetDiffReport` into a review-ready diff string.
pub(crate) fn render_net_diff(diff: &NetDiffReport) -> String {
    let mut out = format!(
        "Net changes ({}, {} file(s), +{} -{}):\n\n",
        diff.scope.label(),
        diff.files.len(),
        diff.total_adds,
        diff.total_dels
    );
    let mut remaining = MAX_DIFF_CHARS;
    for file in &diff.files {
        let header = format!(
            "=== {} [{}] (+{} -{}) ===\n",
            file.path,
            file.status.badge(),
            file.adds,
            file.dels
        );
        if remaining < header.len() + 64 {
            out.push_str(&format!(
                "=== {} [{}] (+{} -{}) [omitted for length] ===\n",
                file.path,
                file.status.badge(),
                file.adds,
                file.dels
            ));
            continue;
        }
        out.push_str(&header);
        remaining = remaining.saturating_sub(header.len());
        if file.kind != NetFileKind::Text || file.hunks.is_empty() {
            let note = match file.kind {
                NetFileKind::Binary => "(binary file)\n\n",
                NetFileKind::Oversized => "(large file >10 MiB)\n\n",
                NetFileKind::Empty => "(empty file)\n\n",
                NetFileKind::Text => "(line-ending or BOM-only change)\n\n",
            };
            out.push_str(note);
            remaining = remaining.saturating_sub(note.len());
            continue;
        }
        for hunk in &file.hunks {
            let mut buf = format!("{}\n", hunk.header);
            for line in &hunk.lines {
                let sign = match line.kind {
                    DiffLineKind::Add => '+',
                    DiffLineKind::Remove => '-',
                    DiffLineKind::Context => ' ',
                };
                let ln = line
                    .new_line
                    .or(line.old_line)
                    .map_or_else(|| "   ".to_owned(), |n| format!("{n:>4}"));
                buf.push_str(&format!("{ln} {sign} {}\n", line.text));
            }
            buf.push('\n');
            if buf.len() > remaining {
                out.push_str(&clip_chars(&buf, remaining.saturating_sub(32)));
                out.push_str("\n[diff clipped for length]\n\n");
                remaining = 0;
                break;
            }
            remaining = remaining.saturating_sub(buf.len());
            out.push_str(&buf);
        }
    }
    out
}

/// Fallback when session checkpoints are disabled (`sessions.checkpoints = false`) or empty:
/// inspect `git diff HEAD` and untracked files in `workspace_root`.
pub(crate) fn git_diff_fallback(workspace_root: &Path) -> Option<(String, u64)> {
    let diff = std::process::Command::new("git")
        .arg("-C")
        .arg(workspace_root)
        .args(["diff", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let untracked = std::process::Command::new("git")
        .arg("-C")
        .arg(workspace_root)
        .args(["ls-files", "--others", "--exclude-standard"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let diff_trimmed = diff.trim();
    let untracked_files: Vec<&str> = untracked
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if diff_trimmed.is_empty() && untracked_files.is_empty() {
        return None;
    }
    let mut text = String::new();
    if !diff_trimmed.is_empty() {
        text.push_str("Git diff against HEAD:\n\n");
        text.push_str(&clip_chars(diff_trimmed, MAX_DIFF_CHARS));
        text.push('\n');
    }
    if !untracked_files.is_empty() {
        text.push_str("\nUntracked workspace files (inspect with read):\n");
        for f in untracked_files.iter().take(40) {
            text.push_str("- ");
            text.push_str(f);
            text.push('\n');
        }
    }
    let fp = fnv1a(text.as_bytes());
    Some((text, fp))
}

fn build_review_packet(diff_text: &str, user_context: &str) -> String {
    let mut out = String::new();
    if !user_context.is_empty() {
        out.push_str("## Task / Specification\n");
        out.push_str(user_context);
        out.push_str("\n\n");
    }
    out.push_str("## Changes to Review\n");
    out.push_str(diff_text);
    out.push_str(
        "\n\nInspect the relevant files and tests in the workspace as needed, then emit your \
         final `<review_verdict>`.",
    );
    out
}

fn derive_review_setup(base: &Setup) -> Setup {
    let mut surface = base.surface.clone();
    surface
        .tools
        .retain(|t| READ_ONLY_TOOLS.contains(&t.internal.as_str()));
    let mut tool_ctx = base.tool_ctx.clone();
    tool_ctx.plan = Arc::default();
    tool_ctx.agents = Arc::default();
    tool_ctx.spawn = None;
    tool_ctx.ask = None;
    let system = if base.system.is_empty() {
        REVIEW_SYSTEM_PROMPT.to_owned()
    } else {
        format!("{}\n\n{REVIEW_SYSTEM_PROMPT}", base.system)
    };
    let guards = Guards {
        verification_max_doses: 0,
        shell_patch_max_doses: 0,
        ..base.guards
    };
    Setup {
        provider: base.provider.clone(),
        model: base.model.clone(),
        reasoning_effort: std::sync::RwLock::new(Some(base.reasoning_effort())),
        model_ref: base.model_ref.clone(),
        profile: base.profile.clone(),
        system,
        session_context: base.effective_session_context(),
        session_context_override: std::sync::RwLock::default(),
        surface,
        registry: base.registry.clone(),
        tool_ctx,
        permissions: base.permissions.clone(),
        budget: base.budget,
        estimator: Mutex::default(),
        tool_block_bytes: std::sync::OnceLock::new(),
        context: base.context.clone(),
        guards,
        instruction_dirs: base.instruction_dirs.clone(),
        mcp: base.mcp.clone(),
        vars: base.vars.clone(),
        commands: base.commands.clone(),
        agents: Arc::default(),
        mcp_tools: false,
    }
}

/// Run the fresh-session review in an isolated read-only turn on the active model.
pub(crate) async fn run(job: ReviewJob) -> ReviewReport {
    let setup = Arc::new(derive_review_setup(&job.setup));
    let perms = match job.perms.lock() {
        Ok(p) => {
            let mut p = p.clone();
            p.work_mode = WorkMode::Plan;
            Arc::new(Mutex::new(p))
        }
        Err(_) => {
            return error_report(
                job.scope,
                job.fingerprint,
                "the session's permissions are unavailable",
            );
        }
    };
    let log = job
        .main_log
        .as_ref()
        .and_then(|l| l.lock().ok()?.child(&job.id).ok())
        .map(|l| Arc::new(Mutex::new(l)));
    session::record(
        job.main_log.as_ref(),
        "agent",
        json!({
            "id": job.id,
            "agent": "review",
            "call_id": job.id,
            "model": setup.model_ref,
        }),
    );
    session::record(
        log.as_ref(),
        "session_start",
        json!({ "agent": "review", "model": setup.model_ref, "profile": setup.profile.id }),
    );
    let _ = job.tx.send(Event::AgentStarted {
        id: job.id.clone(),
        agent: "review".into(),
        description: format!("Fresh-session review ({})", job.scope.label()),
        call_id: CallId(job.id.clone()),
        model: setup.model_ref.clone(),
    });
    let nested = Arc::new(Nested::new(
        &job.config.dirs.workspace_root,
        crate::env::rules(&job.config),
        setup.instruction_dirs.iter().cloned(),
    ));
    let cancel = job.cancel.clone();
    let ctx = TurnCtx {
        turn: job.turn,
        setup,
        perms,
        nested,
        loaded_skills: Arc::default(),
        mcp_usage: Arc::default(),
        parent_mcp_index: None,
        approvals: job.approvals,
        questions: job.questions,
        continues: job.continues,
        tx: job.tx.clone(),
        cancel: cancel.clone(),
        log,
        main_log: job.main_log,
        checkpoints: None,
        stats: job.stats,
        hooks: job.hooks,
        session: job.session,
        agent: Some(job.id.clone()),
        agent_type: Some("review".into()),
        unattended: Some(Arc::default()),
        max_steps: REVIEW_MAX_STEPS,
        pool: job.pool,
        prompt_lock: job.prompt_lock,
        network: job.network,
        ledger: job.ledger,
        secret_allowlist: job.secret_allowlist,
        responses_session: Arc::default(),
        last_reminders: Arc::default(),
        egress_guard: Arc::default(),
        audit: job.audit,
        client_bridge: job.client_bridge,
        steering: None,
    };
    let packet = build_review_packet(&job.diff_text, &job.user_context);
    let prompt = turn::Prompt {
        text: packet.clone(),
        typed: packet,
        mcp_server: None,
        images: Vec::new(),
        start: None,
        planning: false,
    };
    let outcome = turn::run(ctx, Vec::new(), prompt).await;
    let reply = outcome.history.iter().rev().find_map(|m| match m {
        Message::Assistant {
            content,
            tool_calls,
            ..
        } if tool_calls.is_empty() && !content.trim().is_empty() => Some(content.as_str()),
        _ => None,
    });
    let report = if cancel.is_cancelled() {
        error_report(job.scope, job.fingerprint, "Review cancelled.")
    } else if let Some(text) = reply {
        parse_verdict(text, job.scope, job.fingerprint)
    } else {
        error_report(
            job.scope,
            job.fingerprint,
            "The reviewer stopped without producing a verdict.",
        )
    };
    let ok = report.status == ReviewStatus::Ready;
    let summary = match &report.status {
        ReviewStatus::Ready => format!(
            "{} ({} finding{})",
            report.verdict.label(),
            report.findings.len(),
            if report.findings.len() == 1 { "" } else { "s" }
        ),
        ReviewStatus::Error { message } => message.clone(),
        ReviewStatus::Running => "running".into(),
    };
    let _ = job.tx.send(Event::AgentFinished {
        id: job.id,
        ok,
        summary,
    });
    report
}

/// Build the single bounded repair prompt fed back into the main session when
/// `repair = true` and the reviewer confirmed defects.
pub(crate) fn repair_prompt(report: &ReviewReport) -> String {
    let mut out = String::from(
        "A fresh-session review found confirmed defect(s) in the current changes. \
         Fix only the real defects listed below, verify each fix with a targeted test \
         that fails without the fix, and re-run existing tests to make sure nothing regresses.\n",
    );
    if !report.summary.is_empty() {
        out.push_str("\nReview summary: ");
        out.push_str(report.summary.trim());
        out.push('\n');
    }
    for (idx, f) in report.findings.iter().enumerate() {
        let loc = match (f.file.as_str(), f.start_line, f.end_line) {
            ("", _, _) => String::new(),
            (file, Some(a), Some(b)) if b > a => format!(" ({file}:{a}-{b})"),
            (file, Some(a), _) => format!(" ({file}:{a})"),
            (file, None, _) => format!(" ({file})"),
        };
        out.push_str(&format!(
            "\n{}. [{}] {}{loc}\n{}\n",
            idx + 1,
            f.severity.label(),
            f.title.trim(),
            f.detail.trim()
        ));
    }
    out
}

/// Parse `<review_verdict>` XML (falling back gracefully to prose if tags were omitted).
pub(crate) fn parse_verdict(raw: &str, scope: DiffScope, fingerprint: u64) -> ReviewReport {
    let cleaned = strip_think(raw);
    let body =
        extract_tag_inner(&cleaned, "review_verdict").unwrap_or((String::new(), cleaned.as_str()));
    let (verdict_attrs, inner) = body;

    let summary = extract_tag_inner(inner, "summary")
        .map(|(_, s)| s.trim().to_owned())
        .unwrap_or_default();
    let findings = parse_findings(inner);

    let status_attr = parse_attr(&verdict_attrs, "status")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let verdict = match status_attr.as_str() {
        "defects" | "fail" | "failed" | "issues" => ReviewVerdict::Defects,
        "pass" | "passed" | "clean" if findings.is_empty() => ReviewVerdict::Pass,
        _ if !findings.is_empty() => ReviewVerdict::Defects,
        _ => ReviewVerdict::Pass,
    };

    let summary = if summary.is_empty() {
        let fallback = cleaned.trim();
        if fallback.is_empty() {
            match verdict {
                ReviewVerdict::Pass => "No verified defects found.".into(),
                ReviewVerdict::Defects => {
                    format!("Found {} defect(s) to address.", findings.len().max(1))
                }
            }
        } else {
            clip_chars(fallback, 400)
        }
    } else {
        summary
    };

    ReviewReport {
        scope,
        fingerprint,
        status: ReviewStatus::Ready,
        verdict,
        summary,
        findings,
        repair_started: false,
    }
}

fn error_report(scope: DiffScope, fingerprint: u64, message: impl Into<String>) -> ReviewReport {
    ReviewReport {
        scope,
        fingerprint,
        status: ReviewStatus::Error {
            message: message.into(),
        },
        verdict: ReviewVerdict::Pass,
        summary: String::new(),
        findings: Vec::new(),
        repair_started: false,
    }
}

fn strip_think(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        match rest[start + "<think>".len()..].find("</think>") {
            Some(end) => rest = &rest[start + "<think>".len() + end + "</think>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn extract_tag_inner<'a>(text: &'a str, tag: &str) -> Option<(String, &'a str)> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let start = text.find(&open_prefix)?;
    let after_name = &text[start + open_prefix.len()..];
    let gt = after_name.find('>')?;
    let attrs = after_name[..gt].trim().to_owned();
    let content_start = start + open_prefix.len() + gt + 1;
    let end = text[content_start..].find(&close_tag)?;
    Some((attrs, &text[content_start..content_start + end]))
}

fn parse_findings(inner: &str) -> Vec<ReviewFinding> {
    let mut out = Vec::new();
    let mut rest = inner;
    while let Some(start) = rest.find("<finding") {
        let after = &rest[start + "<finding".len()..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let attrs = &after[..gt];
        let body_start = start + "<finding".len() + gt + 1;
        let Some(end) = rest[body_start..].find("</finding>") else {
            break;
        };
        let detail = rest[body_start..body_start + end].trim().to_owned();
        let severity = match parse_attr(attrs, "severity")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "high" | "critical" => ReviewSeverity::High,
            "low" | "minor" => ReviewSeverity::Low,
            _ => ReviewSeverity::Medium,
        };
        let file = parse_attr(attrs, "file").unwrap_or_default();
        let (start_line, end_line) = parse_attr(attrs, "lines")
            .map(|l| parse_lines(&l))
            .unwrap_or((None, None));
        let title = parse_attr(attrs, "title")
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| {
                detail
                    .lines()
                    .next()
                    .map(|l| clip_chars(l.trim(), 72))
                    .unwrap_or_else(|| "Defect".into())
            });
        if !detail.is_empty() || !title.is_empty() {
            out.push(ReviewFinding {
                severity,
                file,
                start_line,
                end_line,
                title,
                detail,
            });
        }
        rest = &rest[body_start + end + "</finding>".len()..];
    }
    out
}

fn parse_attr(attrs: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let pos = attrs.find(&needle)?;
    let rest = attrs[pos + needle.len()..].trim_start();
    let quote = rest.bytes().next()?;
    if quote == b'"' || quote == b'\'' {
        let end = rest[1..].find(quote as char)?;
        Some(rest[1..1 + end].to_owned())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>')
            .unwrap_or(rest.len());
        Some(rest[..end].to_owned())
    }
}

fn parse_lines(raw: &str) -> (Option<usize>, Option<usize>) {
    let trimmed = raw.trim();
    if let Some((a, b)) = trimmed.split_once('-') {
        let start = a.trim().parse().ok();
        let end = b.trim().parse().ok();
        (start, end)
    } else {
        let line = trimmed.parse().ok();
        (line, line)
    }
}

fn clip_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_owned(),
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_structured_defects_and_strips_think() {
        let reply = concat!(
            "<think>checking edge cases...</think>\n",
            "<review_verdict status=\"defects\">\n",
            "<summary>One crash-consistency defect found in receipt handling.</summary>\n",
            "<finding severity=\"high\" file=\"src/store.rs\" lines=\"42-51\" title=\"Split-brain receipt\">\n",
            "Disk receipt is written before SQLite commit; a crash between writes leaves stale state.\n",
            "</finding>\n",
            "</review_verdict>"
        );
        let report = parse_verdict(reply, DiffScope::Session, 99);
        assert_eq!(report.status, ReviewStatus::Ready);
        assert_eq!(report.verdict, ReviewVerdict::Defects);
        assert!(report.summary.contains("crash-consistency"));
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].severity, ReviewSeverity::High);
        assert_eq!(report.findings[0].file, "src/store.rs");
        assert_eq!(report.findings[0].start_line, Some(42));
        assert_eq!(report.findings[0].end_line, Some(51));
        assert_eq!(report.findings[0].title, "Split-brain receipt");
        let repair = repair_prompt(&report);
        assert!(repair.contains("src/store.rs:42-51"));
        assert!(repair.contains("fails without the fix"));
    }

    #[test]
    fn parses_clean_pass_verdict() {
        let reply = "<review_verdict status=\"pass\"><summary>All invariants hold.</summary></review_verdict>";
        let report = parse_verdict(reply, DiffScope::LastTurn, 7);
        assert_eq!(report.verdict, ReviewVerdict::Pass);
        assert!(report.findings.is_empty());
        assert_eq!(report.summary, "All invariants hold.");
    }
}
