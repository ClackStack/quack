//! Headless client: `quack exec` (docs/plan/12-headless-and-acp.md).
//!
//! The answer goes to stdout; tool activity and errors go to stderr in text mode.
//! Nobody can answer an approval prompt here, so anything that would ask is denied and
//! the model is told why. `--approvals allow` or `[permissions] allow` rules permit eligible
//! actions; Plan restrictions and explicit ask/deny rules still apply.

#![allow(clippy::print_stdout)]

pub mod eval;
pub mod output;

use std::io::{self, Write};

use quack_core::EngineHandle;
use quack_protocol::{
    ApprovalDecision, DiffScope, Event, InputItem, LoadState, Op, ReviewStatus, Subsystem,
    TurnOverrides, Usage,
};
use tokio::sync::{broadcast, mpsc};

pub use output::OutputFormat;

/// Exit codes (docs/plan/12-headless-and-acp.md#behaviour).
pub mod exit {
    pub const OK: i32 = 0;
    pub const AGENT_ERROR: i32 = 1;
    pub const CONFIG_ERROR: i32 = 2;
    pub const INTERRUPTED: i32 = 130;
}

const HEADLESS_DENIAL: &str = "this run is headless and nobody can approve actions. \
Continue without it if you can; otherwise explain what you would run. \
(For eligible actions, the user can use --approvals allow or a [permissions] allow rule.)";

/// Answer an approval request without a user: redact possible secrets rather than
/// blocking the turn, and deny everything else with feedback explaining why.
pub(crate) fn headless_decision(
    request: &quack_protocol::ApprovalRequest,
    feedback: &str,
) -> ApprovalDecision {
    if matches!(
        request,
        quack_protocol::ApprovalRequest::EgressSecrets { .. }
    ) {
        ApprovalDecision::RedactAndSend
    } else {
        ApprovalDecision::DenyWithFeedback {
            feedback: feedback.to_owned(),
        }
    }
}

/// Outcome of a headless run (`run_with_outcome`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    pub exit_code: i32,
    pub session_id: Option<String>,
}

/// Run a single prompt to completion. Returns the process exit code.
pub async fn run(engine: EngineHandle, prompt: String, format: OutputFormat) -> i32 {
    run_with_outcome(engine, prompt, format).await.exit_code
}

/// Run a single prompt to completion and return both the exit code and the session id
/// (when the session was configured before stopping), so callers such as `--atif` can
/// export the recorded trajectory after the engine shuts down cleanly.
pub async fn run_with_outcome(
    engine: EngineHandle,
    prompt: String,
    format: OutputFormat,
) -> RunOutcome {
    run_with_options(engine, prompt, format, false).await
}

/// Like [`run_with_outcome`], optionally followed by a fresh-session self-review and at
/// most one bounded repair turn when `self_review` is true.
pub async fn run_with_options(
    mut engine: EngineHandle,
    prompt: String,
    format: OutputFormat,
    self_review: bool,
) -> RunOutcome {
    let mut stderr = io::stderr();
    let mut session_id = None;
    let result = drive(
        &mut engine.events,
        &engine.ops,
        prompt,
        format,
        self_review,
        &mut io::stdout().lock(),
        &mut stderr,
        &mut session_id,
    )
    .await;
    engine.shutdown().await;
    let exit_code = match result {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(stderr, "error: headless run failed: {error}");
            exit::AGENT_ERROR
        }
    };
    RunOutcome {
        exit_code,
        session_id,
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive(
    events: &mut broadcast::Receiver<Event>,
    ops: &mpsc::Sender<Op>,
    prompt: String,
    format: OutputFormat,
    self_review: bool,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
    session_id: &mut Option<String>,
) -> io::Result<i32> {
    // A headless run is one turn, so wait for MCP servers to connect (each within its
    // own startup timeout) and their tools to be there before sending the prompt.
    let mut prompt = Some(prompt);
    let text_mode = format == OutputFormat::Text;
    let mut text = String::new();
    let mut failed = false;
    let mut pending_review = self_review;
    let mut reviewing = false;
    let mut total_usage = Usage::default();
    loop {
        let event = tokio::select! {
            biased;
            event = events.recv() => event.map_err(io::Error::other)?,
            // The handle itself holds an event sender, so engine exit may not close the stream.
            () = ops.closed() => return Err(io::Error::other("engine stopped before the turn finished")),
        };
        if format == OutputFormat::StreamJson {
            writeln!(stdout, "{}", serde_json::to_string(&event)?)?;
        }
        if let Event::StartupProgress {
            subsystem: Subsystem::Mcp,
            state,
        } = &event
            && state.is_settled()
            && let Some(prompt) = prompt.take()
        {
            if let LoadState::NeedsAttention { detail } = state
                && text_mode
            {
                let _ = writeln!(stderr, "warning: MCP: {detail}");
            }
            let op = Op::UserTurn {
                items: vec![InputItem::text(prompt)],
                overrides: TurnOverrides::default(),
            };
            ops.send(op).await.map_err(io::Error::other)?;
        }
        match event {
            Event::SessionConfigured { session } => *session_id = Some(session.id.0),
            Event::AssistantDelta { text: delta } => {
                if text_mode {
                    write!(stdout, "{delta}")?;
                    stdout.flush()?;
                }
                text.push_str(&delta);
            }
            Event::AssistantRewrite { text: rewritten } => {
                text = rewritten;
            }
            Event::ToolCallBegin { call } => {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                    if text_mode {
                        writeln!(stdout)?;
                    }
                }
                if text_mode {
                    let _ = writeln!(stderr, "› {}", call.summary);
                }
            }
            Event::ToolCallEnd { result, .. } => {
                if text_mode && !result.ok {
                    let _ = writeln!(stderr, "  ✗ {}", result.summary);
                }
            }
            Event::ApprovalRequest {
                call_id, request, ..
            } => {
                let decision = headless_decision(&request, HEADLESS_DENIAL);
                let redacted = matches!(decision, ApprovalDecision::RedactAndSend);
                ops.send(Op::ApprovalResponse { call_id, decision })
                    .await
                    .map_err(io::Error::other)?;
                if text_mode && !redacted {
                    let _ = writeln!(stderr, "  ✗ denied: needs approval (see --approvals)");
                } else if text_mode && redacted {
                    let _ = writeln!(stderr, "  › redacted potential secret(s) before sending");
                }
            }
            Event::Questions { call_id, .. } => {
                // Nobody to answer: the model decides and says what it assumed.
                ops.send(Op::AnswerQuestions {
                    call_id,
                    answers: Vec::new(),
                    stop_asking: true,
                })
                .await
                .map_err(io::Error::other)?;
                if text_mode {
                    let _ = writeln!(stderr, "  › questions skipped (headless)");
                }
            }
            Event::StepLimitReached { turn, .. } => {
                // Nobody to ask: stop at the limit. Raise agent.max_steps to run longer.
                ops.send(Op::ContinueTurn {
                    turn,
                    proceed: false,
                })
                .await
                .map_err(io::Error::other)?;
                if text_mode {
                    let _ = writeln!(
                        stderr,
                        "  › stopped at the agent.max_steps limit (raise it to run longer)"
                    );
                }
            }
            Event::Compacting { reason } => {
                if text_mode {
                    let _ = writeln!(stderr, "› summarizing earlier conversation ({reason})");
                }
            }
            Event::Warning { message } => {
                if text_mode {
                    let _ = writeln!(stderr, "warning: {message}");
                }
            }
            Event::SessionResumeFailed { reason } => {
                if text_mode {
                    let _ = writeln!(stderr, "warning: {reason}");
                }
            }
            Event::Notice { message } => {
                if text_mode {
                    let _ = writeln!(stderr, "note: {message}");
                }
            }
            Event::ReviewUpdated { report } if reviewing => match &report.status {
                ReviewStatus::Running => {
                    if text_mode {
                        let _ = writeln!(stderr, "› running fresh-session self-review…");
                    }
                }
                ReviewStatus::Ready => {
                    reviewing = false;
                    if text_mode {
                        let _ = writeln!(
                            stderr,
                            "› self-review: {} ({} finding{})",
                            report.verdict.label(),
                            report.findings.len(),
                            if report.findings.len() == 1 { "" } else { "s" }
                        );
                    }
                    if report.repair_started {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                            if text_mode {
                                writeln!(stdout)?;
                            }
                        }
                        if text_mode {
                            let _ = writeln!(stderr, "› starting bounded repair pass…");
                        }
                    } else {
                        finish(
                            stdout,
                            format,
                            &text,
                            session_id.as_deref(),
                            total_usage,
                            "complete",
                        )?;
                        return Ok(exit::OK);
                    }
                }
                ReviewStatus::Error { message } => {
                    if text_mode && !message.contains("No active file changes") {
                        let _ = writeln!(stderr, "warning: self-review: {message}");
                    }
                    finish(
                        stdout,
                        format,
                        &text,
                        session_id.as_deref(),
                        total_usage,
                        "complete",
                    )?;
                    return Ok(exit::OK);
                }
            },
            Event::TurnComplete { usage, .. } => {
                accumulate_usage(&mut total_usage, usage);
                if pending_review {
                    pending_review = false;
                    reviewing = true;
                    ops.send(Op::StartReview {
                        scope: DiffScope::Session,
                        repair: true,
                    })
                    .await
                    .map_err(io::Error::other)?;
                    continue;
                }
                finish(
                    stdout,
                    format,
                    &text,
                    session_id.as_deref(),
                    total_usage,
                    "complete",
                )?;
                return Ok(exit::OK);
            }
            Event::TurnAborted { .. } => {
                let (reason, code) = if failed {
                    ("error", exit::AGENT_ERROR)
                } else {
                    ("interrupted", exit::INTERRUPTED)
                };
                finish(
                    stdout,
                    format,
                    &text,
                    session_id.as_deref(),
                    Usage::default(),
                    reason,
                )?;
                return Ok(code);
            }
            Event::Error { error } => {
                failed = true;
                if format != OutputFormat::StreamJson {
                    let _ = writeln!(stderr, "error: {}", error.message);
                }
            }
            _ => {}
        }
    }
}

fn accumulate_usage(total: &mut Usage, add: Usage) {
    total.prompt_tokens = total.prompt_tokens.saturating_add(add.prompt_tokens);
    total.completion_tokens = total
        .completion_tokens
        .saturating_add(add.completion_tokens);
    if let Some(c) = add.cached_prompt_tokens {
        total.cached_prompt_tokens =
            Some(total.cached_prompt_tokens.unwrap_or(0).saturating_add(c));
    }
    if let Some(w) = add.cache_write_tokens {
        total.cache_write_tokens = Some(total.cache_write_tokens.unwrap_or(0).saturating_add(w));
    }
    if let Some(r) = add.reasoning_tokens {
        total.reasoning_tokens = Some(total.reasoning_tokens.unwrap_or(0).saturating_add(r));
    }
}

fn finish(
    out: &mut impl Write,
    format: OutputFormat,
    text: &str,
    session: Option<&str>,
    usage: Usage,
    reason: &str,
) -> io::Result<()> {
    match format {
        OutputFormat::Text => {
            if !text.is_empty() {
                writeln!(out)?;
            }
        }
        OutputFormat::Json => {
            let obj = serde_json::json!({
                "result": text,
                "session_id": session,
                "usage": usage,
                "exit_reason": reason,
            });
            writeln!(out, "{obj}")?;
        }
        OutputFormat::StreamJson => {}
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use quack_protocol::TurnId;

    fn complete() -> Event {
        Event::TurnComplete {
            turn: TurnId(1),
            usage: Usage::default(),
            diff_summary: None,
        }
    }

    #[tokio::test]
    async fn lost_events_fail_even_if_turn_complete_is_still_in_the_stream() {
        let (tx, mut events) = broadcast::channel(1);
        let (ops, _receiver) = mpsc::channel(1);
        tx.send(Event::AssistantDelta {
            text: "lost".into(),
        })
        .expect("send delta");
        tx.send(complete()).expect("send complete");
        let mut stdout = Vec::new();
        let mut sid = None;
        let error = drive(
            &mut events,
            &ops,
            String::new(),
            OutputFormat::Json,
            false,
            &mut stdout,
            &mut io::sink(),
            &mut sid,
        )
        .await
        .expect_err("incomplete result must fail");
        assert!(error.to_string().contains("lagged"), "{error}");
        assert!(
            stdout.is_empty(),
            "must not write an incomplete JSON result"
        );
    }

    #[tokio::test]
    async fn engine_exit_fails_even_if_an_event_sender_is_still_alive() {
        let (_tx, mut events) = broadcast::channel(1);
        let (ops, receiver) = mpsc::channel(1);
        drop(receiver);
        let mut sid = None;
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            drive(
                &mut events,
                &ops,
                String::new(),
                OutputFormat::Text,
                false,
                &mut io::sink(),
                &mut io::sink(),
                &mut sid,
            ),
        )
        .await
        .expect("must not wait for more events")
        .expect_err("engine exit must fail");
        assert!(error.to_string().contains("engine stopped"), "{error}");
    }

    struct FailingOutput {
        fail_on_write: bool,
    }

    impl Write for FailingOutput {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.fail_on_write {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::WriteZero.into())
        }
    }

    #[tokio::test]
    async fn stdout_write_and_flush_errors_fail_in_all_formats() {
        for format in [
            OutputFormat::Text,
            OutputFormat::Json,
            OutputFormat::StreamJson,
        ] {
            for (fail_on_write, expected) in [
                (true, io::ErrorKind::BrokenPipe),
                (false, io::ErrorKind::WriteZero),
            ] {
                let (tx, mut events) = broadcast::channel(2);
                let (ops, _receiver) = mpsc::channel(1);
                tx.send(Event::AssistantDelta {
                    text: "answer".into(),
                })
                .expect("send delta");
                tx.send(complete()).expect("send complete");
                let mut sid = None;
                let error = drive(
                    &mut events,
                    &ops,
                    String::new(),
                    format,
                    false,
                    &mut FailingOutput { fail_on_write },
                    &mut io::sink(),
                    &mut sid,
                )
                .await
                .expect_err("broken output must fail");
                assert_eq!(error.kind(), expected, "{format:?}");
            }
        }
    }
}
