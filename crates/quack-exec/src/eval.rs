//! `quack eval`: run a task suite against one model and profile
//! (docs/plan/13-testing-and-evals.md#quack-eval).
//!
//! A task is a directory: `task.toml` (the prompt and the checks) and `repo/` (the files
//! the model starts with, laid over a shared `base` project when the task names one). Each
//! run gets a fresh copy and its own data directory, so sessions and memory never mix with
//! the user's. `hidden/` (tests the model never sees) is copied in only once the model is
//! done. The task copy is the workspace root. System and user settings still apply: that
//! is the setup being measured.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use quack_config::settings::EditFormat;
use quack_config::{LoadOptions, load_workspace_with};
use quack_core::{Engine, EngineHandle};
use quack_protocol::{
    DiffScope, EngineErrorKind, Event, InputItem, LoadState, Op, PermissionMode, ProgressMetrics,
    ReviewStatus, SessionInfo, StatsReport, Subsystem, TurnOverrides,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

/// `task.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskFile {
    /// `navigate`, `single-edit`, `multi-file`, `fix-test`, `shell`, `long-context`, …
    pub category: String,
    pub prompt: String,
    /// Programs that must be on PATH, else the task is skipped. `python` is satisfied by
    /// `python3` or `python`, and `{python}` in commands becomes the one found.
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// A project folder, relative to the task's, copied in before `repo/` (which then holds
    /// only the files this task changes), so several tasks can share one realistic codebase.
    #[serde(default)]
    pub base: Option<PathBuf>,
    #[serde(rename = "check", default)]
    pub checks: Vec<Check>,
}

fn default_timeout() -> u64 {
    600
}

/// One condition; every check of a task must hold. Each sets one of its fields.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Check {
    /// With `contains`, `not_contains` or `equals`: a file in the workspace.
    pub file: Option<String>,
    pub contains: Option<String>,
    pub not_contains: Option<String>,
    pub equals: Option<String>,
    pub exists: Option<String>,
    pub missing: Option<String>,
    /// The final answer contains this (case-insensitive).
    pub answer_contains: Option<String>,
    /// A command in the workspace that must exit 0.
    pub command: Option<String>,
    /// The model called this tool (internal name, e.g. `shell`).
    pub tool_called: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: String,
    pub dir: PathBuf,
    pub file: TaskFile,
}

impl Task {
    /// Lay out the files the model starts with: `base`, then `repo/` over it.
    pub fn prepare(&self, ws: &Path) -> std::io::Result<()> {
        if let Some(base) = &self.file.base {
            copy_dir(&self.dir.join(base), ws)?;
        }
        let repo = self.dir.join("repo");
        if repo.is_dir() || self.file.base.is_none() {
            copy_dir(&repo, ws)?;
        }
        Ok(())
    }

    /// Copy `hidden/` into a workspace the model is done with, for the checks to use.
    pub fn reveal(&self, ws: &Path) -> std::io::Result<()> {
        let hidden = self.dir.join("hidden");
        if hidden.is_dir() {
            copy_dir(&hidden, ws)?;
        }
        Ok(())
    }

    /// The paths the reference solution touches (`solution/` files and `DELETE` lines),
    /// with `/` separators. Empty for a task that only asks a question.
    pub fn solution_paths(&self) -> Vec<String> {
        let solution = self.dir.join("solution");
        let mut paths: Vec<String> = files_under(&solution)
            .into_iter()
            .filter(|p| p != "ANSWER" && p != "DELETE")
            .collect();
        if let Ok(text) = std::fs::read_to_string(solution.join("DELETE")) {
            paths.extend(
                text.lines()
                    .map(|l| l.trim().replace('\\', "/"))
                    .filter(|l| !l.is_empty()),
            );
        }
        paths.sort();
        paths.dedup();
        paths
    }
}

/// Folders that tools create as they run; changes in them are not the model's work.
const SCRATCH_DIRS: &[&str] = &[
    "__pycache__",
    ".pytest_cache",
    "target",
    "node_modules",
    ".git",
];

/// Every file under `root`, relative and with `/` separators, skipping `SCRATCH_DIRS`.
fn files_under(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            match entry.file_type() {
                Ok(t) if t.is_dir() => {
                    if !SCRATCH_DIRS.contains(&name.as_str()) {
                        walk(&entry.path(), &rel, out);
                    }
                }
                Ok(_) => out.push(rel),
                Err(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out.sort();
    out
}

/// The files that differ between two trees: changed, added or removed.
fn changed_files(before: &Path, after: &Path) -> Vec<String> {
    let a = files_under(before);
    let b = files_under(after);
    let mut out: Vec<String> = a.iter().filter(|p| !b.contains(p)).cloned().collect();
    out.extend(
        b.iter()
            .filter(|p| !a.contains(p) || file_differs(before, after, p))
            .cloned(),
    );
    out.sort();
    out
}

/// Whether the same file in two trees differs. A read error on either side counts as a
/// change (a missing file and an unreadable one are not the same); two reads that fail
/// the same way (both missing, say) do not.
fn file_differs(before: &Path, after: &Path, p: &str) -> bool {
    match (std::fs::read(before.join(p)), std::fs::read(after.join(p))) {
        (Ok(a), Ok(b)) => a != b,
        (Err(a), Err(b)) => a.kind() != b.kind(),
        (Ok(_), Err(_)) | (Err(_), Ok(_)) => true,
    }
}

/// Every task under `suite`, sorted by id; `only` keeps the named ones.
pub fn load_tasks(suite: &Path, only: &[String]) -> Result<Vec<Task>, String> {
    let entries = std::fs::read_dir(suite)
        .map_err(|e| format!("cannot read the task suite {}: {e}", suite.display()))?;
    let mut tasks = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        let toml_path = dir.join("task.toml");
        if !toml_path.is_file() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if !only.is_empty() && !only.contains(&id) {
            continue;
        }
        let text = std::fs::read_to_string(&toml_path)
            .map_err(|e| format!("{}: {e}", toml_path.display()))?;
        let file: TaskFile =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", toml_path.display()))?;
        tasks.push(Task { id, dir, file });
    }
    tasks.sort_by(|a, b| a.id.cmp(&b.id));
    if let Some(missing) = only.iter().find(|o| !tasks.iter().any(|t| &t.id == *o)) {
        return Err(format!("no task `{missing}` in {}", suite.display()));
    }
    Ok(tasks)
}

/// What one run of one task did.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunResult {
    pub task: String,
    pub category: String,
    /// One-based trial number within this task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    pub passed: bool,
    /// Set when the task could not run here (a missing program) or the run broke.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<RunErrorKind>,
    #[serde(default)]
    pub step_limited: bool,
    /// The checks that failed, as text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_checks: Vec<String>,
    /// Why a failed run failed, as one label (see `Failure`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// The files the model changed, added or removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// Model requests.
    pub steps: u32,
    pub tool_calls: u32,
    pub tool_errors: u32,
    /// Calls whose arguments were not JSON or that named no offered tool.
    pub parse_failures: u32,
    /// Edit calls that failed (no match, ambiguous, stale).
    pub edit_failures: u32,
    /// Totals across planner, implementation and delegated turns.
    #[serde(flatten)]
    pub progress: ProgressMetrics,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub cache_write_tokens: u64,
    pub completion_tokens: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub reasoning_tokens: u64,
    pub compactions: u32,
    /// Tool results replaced by a placeholder to save room.
    #[serde(default)]
    pub pruned: u32,
    /// The largest single request's prompt tokens: how full the context got.
    #[serde(default)]
    pub peak_prompt: u32,
    pub seconds: f64,
    /// Estimated US dollars, when all requests reported usable usage and prices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// Known subtotal for an incomplete trial. This is not the full cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_cost: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreported_requests: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpriced_requests: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_reported_requests: Option<u32>,
    /// The model and profile the run used, as the engine reported them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sampling: Vec<(String, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u32>,
}

impl RunResult {
    fn record_progress(&mut self, mut event: &Event) {
        // Count delegated work without treating child answers or completion as the parent's.
        while let Event::Agent { inner, .. } = event {
            event = inner;
        }
        let Event::TurnProgress { metrics } = event else {
            return;
        };
        let total = &mut self.progress;
        total.redundant_reads += metrics.redundant_reads;
        total.cycles += metrics.cycles;
        total.repeated_failures += metrics.repeated_failures;
        total.recoveries += metrics.recoveries;
        total.recovery_steps += metrics.recovery_steps;
        total.verification_attempts += metrics.verification_attempts;
        total.verification_passes += metrics.verification_passes;
        total.stale_checks += metrics.stale_checks;
        total.reminders += metrics.reminders;
        total.shell_patches += metrics.shell_patches;
    }

    /// Whether the run is unsuitable for unattended continuation in a paid pilot.
    pub fn incomplete(&self) -> bool {
        self.skipped.is_some()
            || self.error.is_some()
            || self.step_limited
            || self.cost.is_none()
            || self.model.is_empty()
            || self.profile.is_empty()
            || self.edit_format.is_none()
    }
}

/// Where an execution error came from, independent of verifier outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunErrorKind {
    Config,
    Provider,
    Tool,
    Internal,
    Aborted,
    Timeout,
    VerifierSetup,
}

impl From<EngineErrorKind> for RunErrorKind {
    fn from(kind: EngineErrorKind) -> Self {
        match kind {
            EngineErrorKind::Config => Self::Config,
            EngineErrorKind::Provider => Self::Provider,
            EngineErrorKind::Tool => Self::Tool,
            EngineErrorKind::Internal => Self::Internal,
        }
    }
}

/// The whole run: what was measured, and each task's result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub harness: String,
    pub date: String,
    /// The suite's folder name (`tasks`, `hard`, ...).
    #[serde(default = "default_suite")]
    pub suite: String,
    pub model: String,
    pub profile: String,
    /// The model that planned each task (`--planner`), when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner: Option<String>,
    /// Whether each task ran a fresh-session self-review and bounded repair (`--self-review`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub self_review: bool,
    /// The `[context] window` the runs were held to, when one was set: a small-window run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u32>,
    /// The sampling settings sent (`temperature`, ...); empty: the server's defaults.
    #[serde(default)]
    pub sampling: serde_json::Map<String, serde_json::Value>,
    /// Caller-supplied revision of the evaluated build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Includes skips. An interrupted run may have fewer result records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_trials: Option<usize>,
    pub results: Vec<RunResult>,
}

fn default_suite() -> String {
    "tasks".into()
}

impl Report {
    /// `sampling` from a run's settings: whole numbers (`top_k`) as integers.
    pub fn sampling_of(pairs: &[(String, f64)]) -> serde_json::Map<String, serde_json::Value> {
        pairs
            .iter()
            .map(|(k, v)| {
                #[allow(clippy::cast_possible_truncation)]
                let n = if v.fract() == 0.0 && v.abs() < 1e15 {
                    serde_json::Value::from(*v as i64)
                } else {
                    serde_json::Value::from(*v)
                };
                (k.clone(), n)
            })
            .collect()
    }

    /// `(passed, ran)`; skipped runs are not counted.
    pub fn score(&self) -> (usize, usize) {
        let ran: Vec<&RunResult> = self
            .results
            .iter()
            .filter(|r| r.skipped.is_none())
            .collect();
        (ran.iter().filter(|r| r.passed).count(), ran.len())
    }

    /// What the priced runs cost in all, in US dollars. `None` when none was priced.
    pub fn cost(&self) -> Option<f64> {
        self.results
            .iter()
            .filter_map(|r| r.cost)
            .reduce(|a, b| a + b)
    }
}

#[derive(Debug, Clone)]
pub struct EvalOptions {
    /// What the user started quack with: `-m`, `-c` and `--profile` apply to every run.
    pub load: LoadOptions,
    pub repeat: u32,
    /// Keep each run's workspace for inspection.
    pub keep: bool,
    /// Plan with this model first, then accept the plan (`[model] planner`).
    pub planner: Option<String>,
    /// Run a fresh-session self-review and bounded single-pass repair after the turn.
    pub self_review: bool,
    /// Where the runs' workspaces go.
    pub scratch: PathBuf,
    /// Variables that replace the process environment's (tests isolate config this way).
    pub env: HashMap<String, OsString>,
}

/// The environment with the data directory moved to `data`.
fn env_with_data(
    data: PathBuf,
    vars: &HashMap<String, OsString>,
) -> impl Fn(&str) -> Option<OsString> {
    move |k: &str| match k {
        "QUACK_DATA_DIR" => Some(data.clone().into_os_string()),
        _ => vars.get(k).cloned().or_else(|| std::env::var_os(k)),
    }
}

/// Copy a directory tree.
pub fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: Vec<String> = if cfg!(windows) {
        vec![".exe".into(), ".cmd".into(), ".bat".into(), String::new()]
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).any(|dir| {
        exts.iter()
            .any(|e| dir.join(format!("{program}{e}")).is_file())
    })
}

/// The program names to substitute in commands, or the first requirement not met.
fn requirements(task: &TaskFile) -> Result<HashMap<String, String>, String> {
    let mut found = HashMap::new();
    for r in &task.requires {
        let candidates: &[&str] = match r.as_str() {
            "python" => &["python3", "python"],
            other => &[other],
        };
        match candidates.iter().find(|c| on_path(c)) {
            Some(c) => {
                found.insert(r.clone(), (*c).to_owned());
            }
            None => return Err(format!("needs `{r}` on PATH")),
        }
    }
    Ok(found)
}

fn run_command(cmd: &str, dir: &Path) -> Result<(), String> {
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").arg(cmd);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    };
    let out = c
        .current_dir(dir)
        .output()
        .map_err(|e| format!("`{cmd}` did not start: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let tail = |b: &[u8]| {
        let s = String::from_utf8_lossy(b);
        let lines: Vec<&str> = s.lines().collect();
        lines[lines.len().saturating_sub(8)..].join("\n")
    };
    Err(format!(
        "`{cmd}` failed ({}):\n{}{}",
        out.status,
        tail(&out.stdout),
        tail(&out.stderr)
    ))
}

/// Normalized file text: `\n` newlines, so checks behave the same on Windows.
fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|t| t.replace("\r\n", "\n"))
}

/// Run the checks; returns the ones that failed.
fn check(
    checks: &[Check],
    ws: &Path,
    answer: &str,
    tools: &[String],
    programs: &HashMap<String, String>,
) -> Vec<String> {
    let mut failed = Vec::new();
    for c in checks {
        if let Some(f) = &c.file {
            let text = read_text(&ws.join(f));
            let Some(text) = text else {
                failed.push(format!("{f} is missing"));
                continue;
            };
            if let Some(want) = &c.contains
                && !text.contains(want.as_str())
            {
                failed.push(format!("{f} does not contain {want:?}"));
            }
            if let Some(bad) = &c.not_contains
                && text.contains(bad.as_str())
            {
                failed.push(format!("{f} still contains {bad:?}"));
            }
            if let Some(want) = &c.equals
                && text.trim_end() != want.trim_end()
            {
                failed.push(format!("{f} is not {want:?}"));
            }
        }
        if let Some(p) = &c.exists
            && !ws.join(p).exists()
        {
            failed.push(format!("{p} was not created"));
        }
        if let Some(p) = &c.missing
            && ws.join(p).exists()
        {
            failed.push(format!("{p} still exists"));
        }
        if let Some(want) = &c.answer_contains
            && !answer.to_lowercase().contains(&want.to_lowercase())
        {
            failed.push(format!("the answer does not mention {want:?}"));
        }
        if let Some(t) = &c.tool_called
            && !tools.iter().any(|n| n == t)
        {
            failed.push(format!("`{t}` was never called"));
        }
        if let Some(cmd) = &c.command {
            let mut cmd = cmd.clone();
            for (name, program) in programs {
                cmd = cmd.replace(&format!("{{{name}}}"), program);
            }
            if let Err(e) = run_command(&cmd, ws) {
                failed.push(e);
            }
        }
    }
    failed
}

/// Check a workspace against a task, as a run would after the model finishes: `hidden/`
/// goes in first. `Err` when the task can't be checked here (a program it needs is missing).
pub fn check_workspace(
    task: &Task,
    ws: &Path,
    answer: &str,
    tools: &[String],
) -> Result<Vec<String>, String> {
    let programs = requirements(&task.file)?;
    task.reveal(ws)
        .map_err(|e| format!("cannot copy hidden/: {e}"))?;
    Ok(check(&task.file.checks, ws, answer, tools, &programs))
}

/// The internal tool behind a call, from the transcript summary's first word.
fn internal_tool(summary: &str) -> String {
    match summary.split_whitespace().next().unwrap_or_default() {
        "patch" => "apply_patch".into(),
        "list" => "list_dir".into(),
        "ask" => "ask_user".into(),
        other => other.to_owned(),
    }
}

fn is_parse_failure(summary: &str) -> bool {
    [
        "arguments are not valid JSON",
        "arguments must be a JSON object",
        "unknown tool `",
    ]
    .iter()
    .any(|p| summary.starts_with(p))
}

/// Why a run failed, read from what the runner saw, so a set of results says what to
/// change in the harness rather than only how often it fails. The first that applies wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Failure {
    /// The task's time ran out.
    Timeout,
    /// The provider or engine failed (a request error, the engine stopping).
    Error,
    /// Tool calls the model sent did not parse; the profile's tool shapes don't suit it.
    BadCalls,
    /// It meant to change files but its edits failed, and it never got them in.
    EditFailed,
    /// The task needed changes and it made none.
    NoChange,
    /// It changed files, but none of the ones the solution changes.
    WrongFiles,
    /// It changed some of the solution's files and missed others.
    MissedFiles,
    /// Only the reply's checks failed: a wrong answer.
    WrongAnswer,
    /// It changed the right files without attempting verification, and the result is wrong.
    Untested,
    /// It changed the right files and the result is still wrong.
    WrongFix,
}

impl Failure {
    pub fn label(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Error => "error",
            Self::BadCalls => "bad-calls",
            Self::EditFailed => "edit-failed",
            Self::NoChange => "no-change",
            Self::WrongFiles => "wrong-files",
            Self::MissedFiles => "missed-files",
            Self::WrongAnswer => "wrong-answer",
            Self::Untested => "untested",
            Self::WrongFix => "wrong-fix",
        }
    }
}

/// What `classify` reads about a finished run.
#[derive(Debug, Clone, Default)]
pub struct Outcome<'a> {
    pub timed_out: bool,
    pub error: bool,
    pub parse_failures: u32,
    pub edit_failures: u32,
    pub tool_calls: u32,
    /// The files the model changed.
    pub changed: &'a [String],
    /// The files the reference solution changes.
    pub solution: &'a [String],
    /// Only checks on the reply failed.
    pub only_answer_failed: bool,
    /// Verification attempts by the model, not the harness's own checks.
    pub verification_attempts: u32,
}

/// The label for a failed run (see `Failure`).
pub fn classify(o: &Outcome<'_>) -> Failure {
    if o.timed_out {
        return Failure::Timeout;
    }
    if o.error {
        return Failure::Error;
    }
    // Half or more of its calls broken: nothing else it did can be read as a choice.
    if o.parse_failures > 0 && o.parse_failures * 2 >= o.tool_calls {
        return Failure::BadCalls;
    }
    if o.only_answer_failed || o.solution.is_empty() {
        return Failure::WrongAnswer;
    }
    let hit = o.solution.iter().filter(|p| o.changed.contains(p)).count();
    if hit < o.solution.len() && o.edit_failures > 0 {
        return Failure::EditFailed;
    }
    if o.changed.is_empty() {
        return Failure::NoChange;
    }
    if hit == 0 {
        return Failure::WrongFiles;
    }
    if hit < o.solution.len() {
        return Failure::MissedFiles;
    }
    if o.verification_attempts > 0 {
        Failure::WrongFix
    } else {
        Failure::Untested
    }
}

/// One run's directories under `EvalOptions::scratch`.
struct RunDirs {
    /// Everything belonging to this run, removed after it unless `--keep` is set.
    root: PathBuf,
    /// The workspace the model works in; also the config's workspace root.
    ws: PathBuf,
    /// An untouched copy, to tell what the model changed.
    start: PathBuf,
}

/// Wipe any earlier run's directory and lay out the task's files for this run.
fn prepare_run_dirs(task: &Task, opts: &EvalOptions, run: u32) -> std::io::Result<RunDirs> {
    let root = opts.scratch.join(format!("{}-{run}", task.id));
    let _ = std::fs::remove_dir_all(&root);
    let dirs = RunDirs {
        ws: root.join("ws"),
        start: root.join("start"),
        root,
    };
    task.prepare(&dirs.ws)
        .and_then(|()| task.prepare(&dirs.start))?;
    Ok(dirs)
}

/// Load the config for one run. System and user settings still apply: that is the
/// setup being measured. Permissions are open and memory stays inside the run.
fn load_run_config(opts: &EvalOptions, dirs: &RunDirs) -> Result<quack_config::Loaded, String> {
    let mut load = opts.load.clone();
    load.cwd = dirs.ws.clone();
    if let Some(p) = &opts.planner {
        load.overrides.push(format!(
            "model.planner={}",
            serde_json::Value::String(p.clone())
        ));
    }
    load.overrides.extend([
        "permissions.mode=\"allow\"".to_owned(),
        "permissions.work_mode=\"edit\"".to_owned(),
        format!(
            "memory.path={}",
            serde_json::Value::String(dirs.root.join("memory").display().to_string())
        ),
    ]);
    let env = env_with_data(dirs.root.join("data"), &opts.env);
    load_workspace_with(&env, &load).map_err(|e| format!("config: {e}"))
}

/// What the model did during the engine phase of a run.
struct TurnTrace {
    answer: String,
    /// Internal tool names for task checks.
    tools: Vec<String>,
    /// The task's deadline interrupted the turn.
    interrupted: bool,
}

/// The feedback used when an unattended evaluation run denies an approval.
const EVAL_DENIAL: &str = "this is an unattended evaluation run; nobody can approve this";

/// Drive the engine from the first user turn to the end of the run, including a
/// planning turn and its handoff when a planner is set. Measurements go into `result`.
async fn drive_turn(
    engine: &mut EngineHandle,
    task: &Task,
    planning: bool,
    self_review: bool,
    edit_format: EditFormat,
    deadline: tokio::time::Instant,
    result: &mut RunResult,
) -> TurnTrace {
    let mut answer = String::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut tools: Vec<String> = Vec::new();
    let mut sent = false;
    let mut profile_ready = false;
    let mut session: Option<SessionInfo> = None;
    // With a planner, accepting an explicit submission in the first turn starts the second.
    let mut planning = planning;
    let mut submitted_plan = None;
    let mut pending_review = self_review;
    let mut reviewing = false;
    let mut interrupted = false;
    loop {
        let event = match tokio::time::timeout_at(deadline, engine.events.recv()).await {
            Ok(Ok(e)) => e,
            Ok(Err(RecvError::Lagged(_))) => continue,
            Ok(Err(RecvError::Closed)) => {
                if result.error.is_none() {
                    result.error = Some("the engine stopped".into());
                    result.error_kind = Some(RunErrorKind::Internal);
                }
                break;
            }
            Err(_) if !interrupted => {
                interrupted = true;
                if result.error.is_none() {
                    result.error = Some(format!("timed out after {}s", task.file.timeout_secs));
                    result.error_kind = Some(RunErrorKind::Timeout);
                }
                engine.submit(Op::Interrupt).await;
                continue;
            }
            Err(_) => break,
        };
        result.record_progress(&event);
        match event {
            Event::StartupComplete if !sent => {
                sent = true;
                if let Some(session) = session.take().filter(|_| profile_ready) {
                    result.model = session.model.unwrap_or_default();
                    result.profile = session.profile;
                    result.reasoning_effort = session.reasoning_effort;
                    if edit_format != EditFormat::Auto {
                        result.edit_format = serde_json::to_value(edit_format)
                            .ok()
                            .and_then(|value| value.as_str().map(str::to_owned));
                    } else if result.profile == "empty" {
                        result.edit_format = Some("str_replace".into());
                    } else {
                        result.edit_format = active_edit_format(engine, deadline).await;
                    }
                }
                if planning {
                    engine
                        .submit(Op::SetPermissionMode {
                            mode: PermissionMode::Plan,
                        })
                        .await;
                }
                let op = Op::UserTurn {
                    items: vec![InputItem::text(task.file.prompt.clone())],
                    overrides: TurnOverrides::default(),
                };
                engine.submit(op).await;
            }
            Event::SessionConfigured { session: info } if !sent => session = Some(*info),
            Event::StartupProgress {
                subsystem: Subsystem::Profile,
                state: LoadState::Ready { .. },
            } if !sent => profile_ready = true,
            Event::AssistantDelta { text } => answer.push_str(&text),
            // The rewrite replaces the entire reply (e.g. after stripping plan markers).
            Event::AssistantRewrite { text } => answer = text,
            Event::ToolCallBegin { call } => {
                answer.clear();
                names.insert(call.call_id.0.clone(), call.summary.clone());
            }
            Event::ToolCallEnd { call_id, result: r } => {
                let summary = names.remove(&call_id.0).unwrap_or_default();
                let tool = internal_tool(&summary);
                result.tool_calls += 1;
                if !r.ok {
                    result.tool_errors += 1;
                    if is_parse_failure(&r.summary) {
                        result.parse_failures += 1;
                    } else if matches!(tool.as_str(), "edit" | "apply_patch" | "write") {
                        result.edit_failures += 1;
                    }
                }
                tools.push(tool);
            }
            Event::ApprovalRequest {
                call_id, request, ..
            } => {
                let decision = crate::headless_decision(&request, EVAL_DENIAL);
                engine
                    .submit(Op::ApprovalResponse { call_id, decision })
                    .await;
            }
            Event::Questions { call_id, .. } => {
                let answer = Op::AnswerQuestions {
                    call_id,
                    answers: Vec::new(),
                    stop_asking: true,
                };
                engine.submit(answer).await;
            }
            Event::StepLimitReached { turn, .. } => {
                result.step_limited = true;
                // Unattended run: stop at the limit and let the task fail on its files.
                engine
                    .submit(Op::ContinueTurn {
                        turn,
                        proceed: false,
                    })
                    .await;
            }
            Event::Error { error } if result.error.is_none() => {
                result.error_kind = Some(error.kind.into());
                result.error = Some(error.message);
            }
            Event::ReviewUpdated { report } if reviewing => match report.status {
                ReviewStatus::Running => {}
                ReviewStatus::Ready if report.repair_started => {
                    reviewing = false;
                    answer.clear();
                }
                ReviewStatus::Ready | ReviewStatus::Error { .. } => {
                    break;
                }
            },
            Event::PlanSubmitted { turn } if planning => submitted_plan = Some(turn),
            Event::TurnComplete { turn, .. }
                if planning && !interrupted && submitted_plan == Some(turn) =>
            {
                planning = false;
                answer.clear();
                let mode = "full-auto".to_owned();
                engine
                    .submit(Op::AcceptPlan {
                        mode,
                        clear_context: false,
                    })
                    .await;
            }
            Event::TurnComplete { .. } if pending_review && !interrupted => {
                pending_review = false;
                reviewing = true;
                engine
                    .submit(Op::StartReview {
                        scope: DiffScope::Session,
                        repair: true,
                    })
                    .await;
            }
            Event::TurnComplete { .. } => break,
            Event::TurnAborted { reason, .. } => {
                if result.error.is_none() && !result.step_limited {
                    result.error = Some(reason);
                    result.error_kind = Some(RunErrorKind::Aborted);
                }
                break;
            }
            _ => {}
        }
    }
    TurnTrace {
        answer,
        tools,
        interrupted,
    }
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// Copy the engine's usage report into the result. Incomplete or errored runs keep their
/// known subtotal separate so it is never presented as the full cost.
fn record_stats(result: &mut RunResult, stats: StatsReport) {
    result.steps = stats.requests;
    result.prompt_tokens = stats.prompt_tokens;
    result.cached_tokens = stats.cached_tokens;
    result.cache_write_tokens = stats.cache_write_tokens;
    result.completion_tokens = stats.completion_tokens;
    result.reasoning_tokens = stats.reasoning_tokens;
    result.compactions = stats.compactions;
    result.pruned = stats.pruned;
    result.peak_prompt = stats.history.iter().map(|r| r.prompt).max().unwrap_or(0);
    result.unreported_requests = Some(stats.unreported);
    result.unpriced_requests = Some(stats.unpriced);
    result.cache_reported_requests = Some(stats.cache_reported);
    if stats.unreported == 0 && stats.unpriced == 0 && result.error.is_none() {
        result.cost = stats.cost;
    } else {
        result.observed_cost = stats.cost;
    }
    result.sampling = stats.sampling;
}

/// The workspace diff and checks, collected off the async runtime.
#[derive(Default)]
struct Verification {
    changed: Vec<String>,
    /// Only checks on the reply failed: a wrong answer.
    only_answer_failed: bool,
    /// Failed non-reply checks, followed by failed reply checks.
    failed_checks: Vec<String>,
    /// `hidden/` could not be copied in, as a sentence for `RunResult::error`.
    reveal_error: Option<String>,
}

/// Diff the workspace against its starting copy. When `checks` is set, copy `hidden/`
/// in and run the task's checks. Their commands may block on subprocesses.
fn verify_run(
    task: &Task,
    dirs: &RunDirs,
    answer: &str,
    tools: &[String],
    programs: &HashMap<String, String>,
    checks: bool,
) -> Verification {
    let mut verification = Verification {
        changed: changed_files(&dirs.start, &dirs.ws),
        ..Verification::default()
    };
    if checks {
        if let Err(e) = task.reveal(&dirs.ws) {
            verification.reveal_error = Some(format!("cannot copy hidden/: {e}"));
        }
        let (answers, others): (Vec<Check>, Vec<Check>) = task
            .file
            .checks
            .iter()
            .cloned()
            .partition(|c| c.answer_contains.is_some());
        let others = check(&others, &dirs.ws, answer, tools, programs);
        let answers = check(&answers, &dirs.ws, answer, tools, programs);
        verification.only_answer_failed = others.is_empty() && !answers.is_empty();
        verification.failed_checks = others.into_iter().chain(answers).collect();
    }
    verification
}

/// Remove the run's files unless the user asked to keep them for inspection.
fn cleanup_run(dirs: &RunDirs, keep: bool) {
    if !keep {
        let _ = std::fs::remove_dir_all(&dirs.root);
    }
}

/// Run one task once.
pub async fn run_task(task: &Task, opts: &EvalOptions, run: u32) -> RunResult {
    let mut result = RunResult {
        task: task.id.clone(),
        category: task.file.category.clone(),
        attempt: Some(run + 1),
        ..RunResult::default()
    };
    let programs = match requirements(&task.file) {
        Ok(p) => p,
        Err(why) => {
            result.skipped = Some(why);
            return result;
        }
    };
    let dirs = match prepare_run_dirs(task, opts, run) {
        Ok(dirs) => dirs,
        Err(e) => {
            result.skipped = Some(format!("cannot copy the task's files: {e}"));
            return result;
        }
    };
    let loaded = match load_run_config(opts, &dirs) {
        Ok(loaded) => loaded,
        Err(e) => {
            result.error = Some(e);
            result.error_kind = Some(RunErrorKind::Config);
            result.failure = Some(Failure::Error);
            cleanup_run(&dirs, opts.keep);
            return result;
        }
    };
    result.window = loaded.settings.context.window;
    let edit_format = loaded.settings.tools.edit_format;
    let started = Instant::now();
    let mut engine = Engine::spawn(Arc::new(loaded));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(task.file.timeout_secs);
    let trace = drive_turn(
        &mut engine,
        task,
        opts.planner.is_some(),
        opts.self_review,
        edit_format,
        deadline,
        &mut result,
    )
    .await;
    if let Some(stats) = stats(&mut engine).await {
        record_stats(&mut result, stats);
    }
    engine.shutdown().await;
    result.seconds = started.elapsed().as_secs_f64();

    // Verify on the blocking pool: command checks block on subprocess output.
    let checks = result.error.is_none() || trace.interrupted;
    let verification = {
        let task = task.clone();
        let verify_dirs = RunDirs {
            root: dirs.root.clone(),
            ws: dirs.ws.clone(),
            start: dirs.start.clone(),
        };
        let tools = trace.tools;
        tokio::task::spawn_blocking(move || {
            verify_run(
                &task,
                &verify_dirs,
                &trace.answer,
                &tools,
                &programs,
                checks,
            )
        })
        .await
        .expect("verification runs on Tokio's blocking pool")
    };
    result.changed = verification.changed;
    if checks {
        if let Some(e) = verification.reveal_error
            && result.error.is_none()
        {
            result.error = Some(e);
            result.error_kind = Some(RunErrorKind::VerifierSetup);
        }
        result.failed_checks = verification.failed_checks;
        result.passed = result.error.is_none() && result.failed_checks.is_empty();
    }
    if !result.passed {
        let solution = task.solution_paths();
        result.failure = Some(classify(&Outcome {
            timed_out: result.error_kind == Some(RunErrorKind::Timeout),
            error: result.error.is_some(),
            parse_failures: result.parse_failures,
            edit_failures: result.edit_failures,
            tool_calls: result.tool_calls,
            changed: &result.changed,
            solution: &solution,
            only_answer_failed: verification.only_answer_failed,
            verification_attempts: result.progress.verification_attempts,
        }));
    }
    cleanup_run(&dirs, opts.keep);
    result
}

async fn active_edit_format(
    engine: &mut EngineHandle,
    deadline: tokio::time::Instant,
) -> Option<String> {
    if !engine.submit(Op::ListProfiles).await {
        return None;
    }
    let deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(5));
    loop {
        match tokio::time::timeout_at(deadline, engine.events.recv()).await {
            Ok(Ok(Event::Profiles {
                active, profiles, ..
            })) => {
                return profiles
                    .into_iter()
                    .find(|p| p.id == active)
                    .map(|p| p.edit_format);
            }
            Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
            _ => return None,
        }
    }
}

async fn stats(engine: &mut EngineHandle) -> Option<StatsReport> {
    engine.submit(Op::GetStats).await;
    let wait = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(wait, engine.events.recv()).await {
            Ok(Ok(Event::Stats { report })) => return Some(*report),
            Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
            _ => return None,
        }
    }
}

/// `path`, or `name-2.json`, `name-3.json`, ... beside it when it already exists, so a
/// rerun never overwrites an earlier result.
pub fn unused_path(path: &Path) -> PathBuf {
    if path.symlink_metadata().is_err() {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| path.with_file_name(format!("{stem}-{n}{ext}")))
        .find(|p| p.symlink_metadata().is_err())
        .expect("some numbered name is free")
}

/// Today as `YYYY-MM-DD` (UTC).
pub fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400);
    let days = i64::try_from(days).unwrap_or(0);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A Markdown table of the results, for the terminal and for `docs/compat.md`.
pub fn table(report: &Report) -> String {
    let mut out = String::from(
        "| task | category | result | steps | tool errors | parse | edit | tokens (cached) | cost | time |\n\
         |---|---|---|---|---|---|---|---|---|---|\n",
    );
    for r in &report.results {
        let outcome = match (&r.skipped, r.passed) {
            (Some(why), _) => format!("skipped: {why}"),
            (None, true) => "pass".into(),
            (None, false) => match r.failure {
                Some(f) => format!("FAIL ({})", f.label()),
                None => "FAIL".into(),
            },
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} ({}) | {} | {:.0}s |\n",
            r.task,
            r.category,
            outcome,
            r.steps,
            r.tool_errors,
            r.parse_failures,
            r.edit_failures,
            r.prompt_tokens + r.completion_tokens,
            r.cached_tokens,
            match (r.cost, r.observed_cost) {
                (Some(c), _) => format!("${c:.4}"),
                (None, Some(c)) => format!("${c:.4} observed"),
                _ => "-".into(),
            },
            r.seconds
        ));
    }
    let (passed, ran) = report.score();
    let sampling = if report.sampling.is_empty() {
        "server defaults".to_owned()
    } else {
        let parts: Vec<String> = report
            .sampling
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect();
        parts.join(", ")
    };
    let priced = report.results.iter().filter(|r| r.cost.is_some()).count();
    let cost = match report.cost() {
        Some(c) if priced == ran => format!(" · ${c:.4}"),
        Some(c) => format!(" · ${c:.4} across {priced}/{ran} priced trials"),
        None => String::new(),
    };
    let planner = report
        .planner
        .as_ref()
        .map(|p| format!(" · planned by {p}"))
        .unwrap_or_default();
    out.push_str(&format!(
        "\n{} · profile {}{planner} · suite {} · sampling: {sampling} · {passed}/{ran} passed{cost}\n",
        report.model, report.profile, report.suite
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = today();
        assert_eq!(d.len(), 10, "{d}");
        assert!(d.starts_with("20"), "{d}");
    }

    #[test]
    fn checks_files_answers_and_tools() {
        let tmp = std::env::temp_dir().join(format!("quack-eval-check-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).expect("mkdir");
        std::fs::write(tmp.join("a.txt"), "one\r\ntwo\r\n").expect("write");
        let checks: Vec<Check> = toml::from_str::<TaskFile>(
            r#"
            category = "x"
            prompt = "p"
            [[check]]
            file = "a.txt"
            contains = "one\ntwo"
            not_contains = "three"
            [[check]]
            file = "a.txt"
            equals = "one\ntwo"
            [[check]]
            answer_contains = "SEVEN"
            [[check]]
            missing = "b.txt"
            [[check]]
            tool_called = "read"
            "#,
        )
        .expect("task")
        .checks;
        let none = HashMap::new();
        assert!(check(&checks, &tmp, "it is seven", &["read".into()], &none).is_empty());
        let failed = check(&checks, &tmp, "no", &[], &none);
        assert_eq!(failed.len(), 2, "{failed:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn progress_sums_turns_and_nested_agents() {
        let metrics = ProgressMetrics {
            redundant_reads: 1,
            cycles: 2,
            repeated_failures: 3,
            recoveries: 4,
            recovery_steps: 5,
            verification_attempts: 7,
            verification_passes: 6,
            stale_checks: 8,
            reminders: 9,
            shell_patches: 1,
        };
        let event = Event::TurnProgress { metrics };
        let wire = serde_json::to_value(&event).expect("progress event");
        assert_eq!(wire["event"], "turn_progress");
        assert_eq!(wire["metrics"]["cycles"], 2);
        let mut run = RunResult::default();
        run.record_progress(&event);
        run.record_progress(&event);
        run.record_progress(&Event::Agent {
            id: "child".into(),
            inner: Box::new(Event::Agent {
                id: "grandchild".into(),
                inner: Box::new(event),
            }),
        });
        assert_eq!(
            run.progress,
            ProgressMetrics {
                redundant_reads: 3,
                cycles: 6,
                repeated_failures: 9,
                recoveries: 12,
                recovery_steps: 15,
                verification_attempts: 21,
                verification_passes: 18,
                stale_checks: 24,
                reminders: 27,
                shell_patches: 3,
            }
        );
    }

    #[test]
    fn failures_are_labelled_by_what_went_wrong() {
        fn label(changed: &[&str], set: fn(&mut Outcome<'_>)) -> &'static str {
            let changed: Vec<String> = changed.iter().map(|s| (*s).to_owned()).collect();
            let solution = ["a.py".to_owned(), "b.py".to_owned()];
            let mut o = Outcome {
                changed: &changed,
                solution: &solution,
                tool_calls: 4,
                ..Outcome::default()
            };
            set(&mut o);
            classify(&o).label()
        }
        assert_eq!(label(&[], |o| o.timed_out = true), "timeout");
        assert_eq!(label(&[], |o| o.error = true), "error");
        assert_eq!(label(&[], |o| o.parse_failures = 2), "bad-calls");
        assert_eq!(label(&[], |o| o.parse_failures = 1), "no-change");
        assert_eq!(label(&["a.py"], |o| o.edit_failures = 1), "edit-failed");
        assert_eq!(label(&["c.py"], |_| {}), "wrong-files");
        assert_eq!(label(&["a.py"], |_| {}), "missed-files");
        assert_eq!(label(&["a.py", "b.py"], |_| {}), "untested");
        assert_eq!(
            label(&["a.py", "b.py"], |o| o.verification_attempts = 1),
            "wrong-fix"
        );
        // Edit failures it recovered from don't count against a complete change.
        assert_eq!(
            label(&["a.py", "b.py"], |o| o.edit_failures = 3),
            "untested"
        );
        assert_eq!(
            label(&["a.py", "b.py"], |o| o.only_answer_failed = true),
            "wrong-answer"
        );
        assert_eq!(
            label(&[], |o| o.solution = &[]),
            "wrong-answer",
            "a question has no solution files"
        );
    }

    #[test]
    fn changes_are_files_added_removed_or_edited() {
        let tmp = tempfile_dir("changes");
        let (a, b) = (tmp.join("a"), tmp.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d.join("pkg").join("__pycache__")).expect("mkdir");
            std::fs::write(d.join("same.py"), "x").expect("write");
        }
        std::fs::write(a.join("pkg").join("edit.py"), "1").expect("write");
        std::fs::write(b.join("pkg").join("edit.py"), "2").expect("write");
        std::fs::write(a.join("gone.py"), "").expect("write");
        std::fs::write(b.join("new.py"), "").expect("write");
        std::fs::write(b.join("pkg").join("__pycache__").join("x.pyc"), "").expect("write");
        assert_eq!(changed_files(&a, &b), ["gone.py", "new.py", "pkg/edit.py"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn tempfile_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quack-eval-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("mkdir");
        d
    }

    #[test]
    fn results_are_never_overwritten() {
        let tmp = std::env::temp_dir().join(format!("quack-eval-out-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).expect("mkdir");
        let out = tmp.join("m-generic.json");
        assert_eq!(unused_path(&out), out);
        std::fs::write(&out, "{}").expect("write");
        assert_eq!(unused_path(&out), tmp.join("m-generic-2.json"));
        std::fs::write(tmp.join("m-generic-2.json"), "{}").expect("write");
        assert_eq!(unused_path(&out), tmp.join("m-generic-3.json"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sampling_keeps_whole_numbers_whole() {
        let m = Report::sampling_of(&[("temperature".into(), 0.7), ("top_k".into(), 20.0)]);
        assert_eq!(
            serde_json::Value::Object(m).to_string(),
            r#"{"temperature":0.7,"top_k":20}"#
        );
    }
}
