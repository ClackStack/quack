//! Net-diff review and guided walkthrough protocol types.

use serde::{Deserialize, Serialize};

/// Which edits to collapse into a net diff or walkthrough.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffScope {
    /// Net changes from the most recent turn that modified files.
    #[default]
    LastTurn,
    /// Cumulative net changes across the entire active session.
    Session,
}

impl DiffScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::LastTurn => "last turn",
            Self::Session => "whole session",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::LastTurn => Self::Session,
            Self::Session => Self::LastTurn,
        }
    }
}

/// Compact summary attached to `Event::TurnComplete` when a turn modified files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub files: usize,
    pub adds: usize,
    pub dels: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeStatus {
    Modified,
    Created,
    Deleted,
}

impl FileChangeStatus {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Created => "A",
            Self::Deleted => "D",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetFileKind {
    Text,
    Binary,
    Oversized,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLineKind {
    Context,
    Remove,
    Add,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_line: Option<usize>,
    /// Line text with its trailing newline stripped for display.
    pub text: String,
    /// True when this line had no trailing newline in the underlying file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_newline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// Deterministic content hash identifying this hunk for safe rejection.
    pub id: String,
    /// Unified header, e.g. `@@ -10,4 +10,6 @@`.
    pub header: String,
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetFileDiff {
    /// Workspace-relative forward-slash path.
    pub path: String,
    pub status: FileChangeStatus,
    pub kind: NetFileKind,
    pub adds: usize,
    pub dels: usize,
    /// True when the file on disk differs from the agent's latest recorded post-image.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub externally_modified: bool,
    /// FNV-1a hash of the bytes currently on disk (`None` if deleted), used for stale-write checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_hash: Option<u64>,
    pub hunks: Vec<DiffHunk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetDiffReport {
    pub scope: DiffScope,
    /// Stable fingerprint over the files and disk hashes in this report.
    pub fingerprint: u64,
    /// Turn number when `scope == DiffScope::LastTurn` and changes exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    pub files: Vec<NetFileDiff>,
    pub total_adds: usize,
    pub total_dels: usize,
}

/// Lifecycle state of a Guided Walkthrough (`/tour`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TourStatus {
    Generating,
    Ready,
    Error { message: String },
}

/// Logical narrative role of a walkthrough step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TourRole {
    Cause,
    #[default]
    Fix,
    EdgeCase,
    Test,
    Cleanup,
    Overview,
}

impl TourRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cause => "Cause",
            Self::Fix => "Fix",
            Self::EdgeCase => "Edge case",
            Self::Test => "Test",
            Self::Cleanup => "Cleanup",
            Self::Overview => "Overview",
        }
    }
}

/// One ordered step in a Guided Walkthrough, grounded in verified diff lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TourStep {
    /// 1-based step number.
    pub index: usize,
    #[serde(default)]
    pub role: TourRole,
    pub title: String,
    #[serde(default)]
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    pub explanation: String,
    /// Verified diff lines anchored from the live `NetDiffReport`.
    #[serde(default)]
    pub excerpt: Vec<DiffLine>,
}

/// Guided Walkthrough generated for a `NetDiffReport` snapshot (`/tour`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TourReport {
    pub scope: DiffScope,
    pub fingerprint: u64,
    pub status: TourStatus,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub steps: Vec<TourStep>,
}

/// Lifecycle state of a fresh-session code review (`/review`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ReviewStatus {
    Running,
    Ready,
    Error { message: String },
}

/// Overall judgment produced by a fresh-session self-review pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    #[default]
    Pass,
    Defects,
}

impl ReviewVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Defects => "DEFECTS",
        }
    }
}

/// Severity of one confirmed finding from a fresh-session review.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSeverity {
    High,
    #[default]
    Medium,
    Low,
}

impl ReviewSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

/// One concrete defect reported by a fresh-session review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewFinding {
    #[serde(default)]
    pub severity: ReviewSeverity,
    #[serde(default)]
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    pub title: String,
    pub detail: String,
}

/// Result of a fresh-session self-review over the active changes (`/review`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewReport {
    pub scope: DiffScope,
    pub fingerprint: u64,
    pub status: ReviewStatus,
    #[serde(default)]
    pub verdict: ReviewVerdict,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub findings: Vec<ReviewFinding>,
    /// True when a bounded single-pass repair turn was launched automatically.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repair_started: bool,
}
