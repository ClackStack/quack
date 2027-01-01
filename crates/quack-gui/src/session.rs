//! Per-workspace session state machine reducing protocol `Event`s into
//! transcript entries, context gauges, approvals, sub-agents, and inspector data.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use iced::widget::text_editor;
use quack_protocol::{
    ApprovalPolicy, ApprovalRequest, CallId, CommandInfo, CompatFolder, ContextReport,
    DetectedServer, DiffScope, DiffSummary, DoctorCheck, EgressEntry, EgressStats, Event,
    HookSetupInfo, InstructionFile, LspDiagnosticItem, LspServerInfo, McpServerInfo, MemoryNote,
    NetDiffReport, ProfileInfo, ProviderConnection, ProviderModels, Question, ReplayItem,
    RewindPoint, ServiceInfo, SessionSummary, SkillInfo, StatsReport, ToolProbeReport, TourReport,
    TurnId, Usage, WorkMode,
};

use crate::domain::{
    FileDiff, PlanStepState, compact_snippet, compact_tokens, format_duration_ms, parse_diff,
    parse_plan_steps,
};
use crate::theme::NoticeTone;
use crate::widgets::markdown::Markdown;
use crate::{AppInfo, Payload, TabId, WorkspaceSymbol};

/// One entry in the workspace's field-notes transcript.
#[derive(Debug)]
pub enum TranscriptItem {
    User {
        id: u64,
        text: String,
        files: Vec<String>,
        images: Vec<String>,
    },
    Steer {
        id: u64,
        text: String,
    },
    Assistant {
        id: u64,
        text: String,
        markdown: Box<Markdown>,
        streaming: bool,
    },
    Reasoning {
        id: u64,
        text: String,
        streaming: bool,
        expanded: bool,
    },
    Tool {
        id: u64,
        call_id: String,
        name: String,
        action: String,
        result: String,
        ok: Option<bool>,
        output: String,
        detail: Option<String>,
        open: bool,
        started_at: Option<Instant>,
        duration_ms: Option<u64>,
    },
    System {
        id: u64,
        tone: NoticeTone,
        text: String,
    },
    Compacted {
        id: u64,
        summary: String,
    },
    Pruned {
        id: u64,
        removed_tokens: u32,
        items: Vec<String>,
    },
    TurnSummary {
        id: u64,
        text: String,
        diff_summary: Option<DiffSummary>,
    },
}

#[derive(Debug, Clone)]
pub struct AgentStep {
    pub call_id: String,
    pub summary: String,
    pub ok: Option<bool>,
    pub result: Option<String>,
    pub output: String,
    pub started_at: Option<Instant>,
    pub duration_ms: Option<u64>,
}

impl AgentStep {
    pub fn label(&self) -> Cow<'_, str> {
        match self
            .result
            .as_deref()
            .filter(|r| !r.is_empty() && *r != self.summary)
        {
            Some(result) => Cow::Owned(format!("{} · {result}", self.summary)),
            None => Cow::Borrowed(&self.summary),
        }
    }
}

#[derive(Debug)]
pub struct AgentRun {
    pub id: String,
    pub call_id: String,
    pub agent: String,
    pub description: String,
    pub model: String,
    pub text: String,
    pub reasoning: String,
    pub markdown: Markdown,
    pub tool_calls: usize,
    pub ok: Option<bool>,
    pub summary: String,
    pub steps: Vec<AgentStep>,
    pub started_at: Option<Instant>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct UpdateNotice {
    pub current: String,
    pub latest: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub call_id: CallId,
    pub request: ApprovalRequest,
    pub always: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PendingQuestions {
    pub call_id: CallId,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone)]
pub struct StepLimitPrompt {
    pub turn: TurnId,
    pub limit: u32,
}

#[derive(Debug, Clone)]
pub struct ProjectTrustPrompt {
    pub path: String,
    pub summary: String,
    pub changed: bool,
}

#[derive(Debug, Clone)]
pub struct SignInState {
    pub id: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ContextState {
    pub used: u32,
    pub budget: Option<u32>,
    pub window: Option<u32>,
    pub threshold: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
pub struct SpeedState {
    pub ttft_ms: u32,
    pub tokens_per_sec: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct RecordedEdit {
    pub id: u64,
    pub sections: Vec<FileDiff>,
}

#[derive(Debug, Clone)]
pub struct EditedFile {
    pub path: String,
    pub adds: usize,
    pub dels: usize,
    pub edits: Vec<RecordedEdit>,
}

#[derive(Debug, Clone)]
pub struct JobIssue {
    pub tone: NoticeTone,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct HookRunEntry {
    pub id: String,
    pub on: String,
    pub outcome: String,
    pub ms: u64,
    pub message: Option<String>,
    pub context_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowReasoningMode {
    Hidden,
    Collapsed,
    Expanded,
}

impl ShowReasoningMode {
    pub fn from_label(label: &str) -> Self {
        match label {
            "hidden" => Self::Hidden,
            "expanded" => Self::Expanded,
            _ => Self::Collapsed,
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Collapsed => Self::Expanded,
            Self::Expanded => Self::Hidden,
            Self::Hidden => Self::Collapsed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Collapsed => "collapsed",
            Self::Expanded => "expanded",
        }
    }
}

#[derive(Debug)]
pub struct PlanReview {
    /// Unfinished steps from the checklist updated during the submission turn, if any.
    pub unfinished_steps: usize,
}

#[derive(Debug)]
struct PlanTurn {
    id: TurnId,
    submitted: bool,
    checklist_updated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingRestore {
    Undo,
    Rewind {
        back: u32,
        conversation: bool,
        files: bool,
    },
}

/// Complete live state for one workspace tab.
#[derive(Debug)]
pub struct SessionState {
    pub tab: TabId,
    pub cwd: String,
    workspace_root: Option<String>,
    pub info: Option<AppInfo>,
    pub session_id: Option<String>,
    pub title: String,

    pub starting: bool,
    pub startup_detail: Option<String>,
    pub switching: bool,
    pub closed: bool,
    pub closed_reason: Option<String>,

    // Transcript & turn lifecycle
    next_item_id: u64,
    pub items: Vec<TranscriptItem>,
    pub transcript_pinned: bool,
    pub transcript_scroll_y: f32,
    pub streaming: bool,
    pub turn_pending: bool,
    pub turn_started_at: Option<Instant>,
    pub turn_tools_count: u32,
    pub queued_reason: Option<String>,
    queued_prompts: VecDeque<SubmittedPrompt>,
    /// User toggled composer into mid-turn steer mode (`Tab` or toggle pill while busy).
    pub steer_mode: bool,
    /// Steer notes accepted by the engine and waiting for the next tool boundary.
    pub pending_steers: Vec<String>,
    pub last_usage: Option<Usage>,

    // Net-diff PR review state
    pub net_diff: Option<NetDiffReport>,
    pub net_diff_loading: bool,
    pub net_diff_scope: DiffScope,
    pub reviewed_files: HashSet<String>,
    pub review_comments: Vec<crate::messages::ReviewCommentItem>,
    pub next_review_comment_id: u64,

    // Guided Walkthrough (`/tour`) state
    pub tour: Option<TourReport>,

    // Composer draft & attachments
    pub draft: text_editor::Content,
    pub attached_files: Vec<String>,
    pub attached_images: Vec<String>,
    pub input_history: Vec<String>,
    pub history_cursor: Option<usize>,
    pub stashed_draft: Option<String>,
    pub workspace_files: Vec<String>,
    pub symbol_target_path: Option<String>,
    pub symbol_cache: Vec<WorkspaceSymbol>,

    // Model & mode state
    pub current_model: Option<String>,
    pub current_profile: Option<String>,
    pub reasoning_effort: Option<String>,
    pub reasoning_efforts: Vec<String>,
    pub work_mode: WorkMode,
    pub approvals: ApprovalPolicy,
    pub pre_yolo_approvals: Option<ApprovalPolicy>,
    pub sandbox_off: bool,
    pub show_reasoning: ShowReasoningMode,

    // Decision plates & gates
    pub approval: Option<PendingApproval>,
    pub questions: Option<PendingQuestions>,
    pub step_limit: Option<StepLimitPrompt>,
    pub trust: Option<ProjectTrustPrompt>,
    pub plan_review: Option<PlanReview>,
    plan_turn: Option<PlanTurn>,

    // Context, speed & stats
    pub context: Option<ContextState>,
    pub context_report: Option<ContextReport>,
    pub cache_hit_percent: Option<u8>,
    pub speed: Option<SpeedState>,
    pub stats: Option<StatsReport>,
    pub plan: String,
    pub edited_files: Vec<EditedFile>,

    // Inspector catalogs & runtime state
    pub sessions: Vec<SessionSummary>,
    pub providers: Vec<ProviderModels>,
    pub detected_servers: Vec<DetectedServer>,
    pub services: Vec<ServiceInfo>,
    pub provider_connections: Vec<ProviderConnection>,
    pub signing_in: Option<SignInState>,
    pub sign_in_error: Option<(String, String)>,
    pub tool_probe: Option<ToolProbeReport>,
    pub agents: Vec<AgentRun>,
    first_sidebar_agent: usize,
    pub lsp_servers: Vec<LspServerInfo>,
    pub lsp_diagnostics: Vec<LspDiagnosticItem>,
    pub diagnostics_counts: (u32, u32),
    pub mcp_servers: Vec<McpServerInfo>,
    pub used_mcp_servers: Vec<String>,
    pub skills: Vec<SkillInfo>,
    pub loaded_skills: Vec<String>,
    pub commands: Vec<CommandInfo>,
    pub mcp_prompts: Vec<CommandInfo>,
    pub instructions: Vec<InstructionFile>,
    pub profiles: Option<(String, bool, Vec<ProfileInfo>)>,
    pub memory_notes: Vec<MemoryNote>,
    pub memory_index_fill: u32,
    pub doctor_checks: Vec<DoctorCheck>,
    pub egress_entries: Vec<EgressEntry>,
    pub egress_stats: EgressStats,
    pub rewind_points: Vec<RewindPoint>,
    pub pending_restore: Option<PendingRestore>,
    pub restore_conflicts: Vec<String>,
    pub compat_folders: Vec<CompatFolder>,
    pub compat_importing: Option<String>,
    pub model_speeds: HashMap<String, f32>,
    pub hook_runs: Vec<HookRunEntry>,
    pub hook_payload_choice: Option<(String, String)>,
    pub update_notice: Option<UpdateNotice>,
    pub update_status: Option<String>,

    // Issues & transient UX flags
    pub action_error: Option<String>,
    pub issue: Option<JobIssue>,
    pub setup_open: bool,
    pub setup_working: bool,
    pub context_drawer_open: bool,
    pub mcp_drawer_open: bool,
}

#[derive(Debug)]
pub enum HookSetupSignal {
    Loaded {
        request: u64,
        info: Box<HookSetupInfo>,
    },
    Saved {
        request: u64,
        info: Box<HookSetupInfo>,
        note: Option<String>,
    },
    Pending {
        request: u64,
    },
    Failed {
        request: u64,
        message: String,
    },
    CheckResult {
        request: u64,
        status: String,
        message: String,
    },
}

/// Side-effect signals returned by [`SessionState::apply_payload`] so the top-level
/// app can snap scrollbars or request user attention.
#[derive(Debug, Default)]
pub struct EventOutcome {
    pub scroll_to_end: bool,
    pub attention: Option<&'static str>,
    pub model_speed_sample: Option<f32>,
    pub mcp_saved: Option<String>,
    pub setting_saved: Option<String>,
    pub error: Option<String>,
    pub open_url: Option<String>,
    pub refresh_inspectors: bool,
    pub refresh_mcp: bool,
    pub theme_from_config: Option<String>,
    pub markdown_changed: bool,
    pub focus_composer: bool,
    pub model_switched_with_efforts: bool,
    pub hook_event: Option<HookSetupSignal>,
}

#[derive(Debug)]
struct SubmittedPrompt {
    text: String,
    files: Vec<String>,
    images: Vec<String>,
}

impl SessionState {
    pub fn new(tab: TabId, cwd: String) -> Self {
        Self {
            tab,
            cwd,
            workspace_root: None,
            info: None,
            session_id: None,
            title: String::new(),
            starting: true,
            startup_detail: None,
            switching: false,
            closed: false,
            closed_reason: None,
            next_item_id: 1,
            items: Vec::new(),
            transcript_pinned: true,
            transcript_scroll_y: 0.0,
            streaming: false,
            turn_pending: false,
            turn_started_at: None,
            turn_tools_count: 0,
            queued_reason: None,
            queued_prompts: VecDeque::new(),
            steer_mode: false,
            pending_steers: Vec::new(),
            last_usage: None,
            net_diff: None,
            net_diff_loading: false,
            net_diff_scope: DiffScope::LastTurn,
            reviewed_files: HashSet::new(),
            review_comments: Vec::new(),
            next_review_comment_id: 1,
            tour: None,
            draft: text_editor::Content::new(),
            attached_files: Vec::new(),
            attached_images: Vec::new(),
            input_history: Vec::new(),
            history_cursor: None,
            stashed_draft: None,
            workspace_files: Vec::new(),
            symbol_target_path: None,
            symbol_cache: Vec::new(),
            current_model: None,
            current_profile: None,
            reasoning_effort: None,
            reasoning_efforts: Vec::new(),
            work_mode: WorkMode::Edit,
            approvals: ApprovalPolicy::Ask,
            pre_yolo_approvals: None,
            sandbox_off: false,
            show_reasoning: ShowReasoningMode::Collapsed,
            approval: None,
            questions: None,
            step_limit: None,
            trust: None,
            plan_review: None,
            plan_turn: None,
            context: None,
            context_report: None,
            cache_hit_percent: None,
            speed: None,
            stats: None,
            plan: String::new(),
            edited_files: Vec::new(),
            sessions: Vec::new(),
            providers: Vec::new(),
            detected_servers: Vec::new(),
            services: Vec::new(),
            provider_connections: Vec::new(),
            signing_in: None,
            sign_in_error: None,
            tool_probe: None,
            agents: Vec::new(),
            first_sidebar_agent: 0,
            lsp_servers: Vec::new(),
            lsp_diagnostics: Vec::new(),
            diagnostics_counts: (0, 0),
            mcp_servers: Vec::new(),
            used_mcp_servers: Vec::new(),
            skills: Vec::new(),
            loaded_skills: Vec::new(),
            commands: Vec::new(),
            mcp_prompts: Vec::new(),
            instructions: Vec::new(),
            profiles: None,
            memory_notes: Vec::new(),
            memory_index_fill: 0,
            doctor_checks: Vec::new(),
            egress_entries: Vec::new(),
            egress_stats: EgressStats::default(),
            rewind_points: Vec::new(),
            pending_restore: None,
            restore_conflicts: Vec::new(),
            compat_folders: Vec::new(),
            compat_importing: None,
            model_speeds: HashMap::new(),
            hook_runs: Vec::new(),
            hook_payload_choice: None,
            update_notice: None,
            update_status: None,
            action_error: None,
            issue: None,
            setup_open: false,
            setup_working: false,
            context_drawer_open: false,
            mcp_drawer_open: false,
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_item_id;
        self.next_item_id += 1;
        id
    }

    pub fn is_busy(&self) -> bool {
        self.streaming || self.turn_pending
    }

    pub fn workspace_root(&self) -> &str {
        self.workspace_root.as_deref().unwrap_or(&self.cwd)
    }

    pub fn awaiting_decision(&self) -> bool {
        self.approval.is_some() || self.questions.is_some() || self.step_limit.is_some()
    }

    pub fn can_interact(&self) -> bool {
        self.can_start_job() && !self.is_busy()
    }

    pub fn can_start_job(&self) -> bool {
        !self.closed
            && !self.starting
            && !self.switching
            && !self.setup_working
            && self.trust.is_none()
            && self.current_model.is_some()
    }

    pub fn primary_error_message(&self) -> Option<String> {
        if let Some(issue) = &self.issue
            && issue.tone == NoticeTone::Error
        {
            return Some(issue.message.clone());
        }
        self.action_error.clone()
    }

    pub fn active_tool_summary(&self) -> Option<&str> {
        self.items.iter().rev().find_map(|item| match item {
            TranscriptItem::Tool {
                ok: None, action, ..
            } => Some(action.as_str()),
            _ => None,
        })
    }

    pub fn latest_assistant_snippet(&self, max_chars: usize) -> String {
        self.items
            .iter()
            .rev()
            .find_map(|item| match item {
                TranscriptItem::Assistant { text, .. } if !text.trim().is_empty() => {
                    Some(compact_snippet(text, max_chars))
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn last_assistant_text(&self) -> Option<&str> {
        self.items.iter().rev().find_map(|item| match item {
            TranscriptItem::Assistant { text, .. } if !text.trim().is_empty() => {
                Some(text.as_str())
            }
            _ => None,
        })
    }

    pub fn sidebar_agents(
        &self,
    ) -> impl DoubleEndedIterator<Item = (usize, &AgentRun)> + ExactSizeIterator {
        self.agents
            .iter()
            .enumerate()
            .skip(self.first_sidebar_agent)
    }

    pub fn find_agent_for_call(&self, call_id: &str) -> Option<(usize, &AgentRun)> {
        self.agents
            .iter()
            .enumerate()
            .find(|(_, run)| run.call_id == call_id)
    }

    /// 1-based rewind `back` index counting user messages from the end of the transcript.
    pub fn user_message_back_index(&self, item_id: u64) -> Option<u32> {
        let mut back = 0u32;
        for item in self.items.iter().rev() {
            if let TranscriptItem::User { id, .. } = item {
                back += 1;
                if *id == item_id {
                    return Some(back);
                }
            }
        }
        None
    }

    pub fn submit_user_message(&mut self, text: String, files: Vec<String>, images: Vec<String>) {
        self.queued_prompts.push_back(SubmittedPrompt {
            text,
            files,
            images,
        });
        if !self.streaming {
            self.turn_pending = true;
        }
    }

    pub fn cancel_queued_prompts(&mut self) {
        self.queued_prompts.clear();
        self.queued_reason = None;
        self.steer_mode = false;
        self.pending_steers.clear();
    }

    pub fn push_user_message(&mut self, text: String, files: Vec<String>, images: Vec<String>) {
        let id = self.alloc_id();
        self.items.push(TranscriptItem::User {
            id,
            text,
            files,
            images,
        });
        if !self.streaming {
            self.turn_pending = true;
        }
        self.transcript_pinned = true;
        self.action_error = None;
        self.issue = None;
        self.plan_review = None;
        self.restore_conflicts.clear();
        self.pending_restore = None;
    }

    pub fn push_system_note(&mut self, tone: NoticeTone, text: impl Into<String>) {
        let id = self.alloc_id();
        self.items.push(TranscriptItem::System {
            id,
            tone,
            text: text.into(),
        });
    }

    pub fn toggle_tool(&mut self, id: u64) {
        if let Some(TranscriptItem::Tool { open, .. }) = self
            .items
            .iter_mut()
            .find(|item| matches!(item, TranscriptItem::Tool { id: tid, .. } if *tid == id))
        {
            *open = !*open;
        }
    }

    pub fn toggle_reasoning(&mut self, id: u64) {
        if let Some(TranscriptItem::Reasoning { expanded, .. }) = self
            .items
            .iter_mut()
            .find(|item| matches!(item, TranscriptItem::Reasoning { id: rid, .. } if *rid == id))
        {
            *expanded = !*expanded;
        }
    }

    /// Replace the composer draft and move the caret to the end of the text.
    pub fn set_draft_text(&mut self, text: &str) {
        self.draft = text_editor::Content::with_text(text);
        self.draft
            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
    }

    /// Navigate shared prompt history (`up = true` goes to older prompts).
    pub fn step_history(&mut self, up: bool) {
        if self.input_history.is_empty() {
            return;
        }
        let len = self.input_history.len();
        if up {
            match self.history_cursor {
                None => {
                    self.stashed_draft = Some(self.draft.text());
                    let idx = len - 1;
                    self.history_cursor = Some(idx);
                    let entry = self.input_history[idx].clone();
                    self.set_draft_text(&entry);
                }
                Some(idx) if idx > 0 => {
                    let next = idx - 1;
                    self.history_cursor = Some(next);
                    let entry = self.input_history[next].clone();
                    self.set_draft_text(&entry);
                }
                _ => {}
            }
        } else if let Some(idx) = self.history_cursor {
            if idx + 1 < len {
                let next = idx + 1;
                self.history_cursor = Some(next);
                let entry = self.input_history[next].clone();
                self.set_draft_text(&entry);
            } else {
                self.history_cursor = None;
                let restored = self.stashed_draft.take().unwrap_or_default();
                self.set_draft_text(&restored);
            }
        }
    }

    pub fn apply_payload(&mut self, payload: Payload) -> EventOutcome {
        let mut outcome = EventOutcome::default();
        match payload {
            Payload::Info { info } => {
                let is_first = self.info.is_none();
                if is_first {
                    outcome.theme_from_config = Some(info.ui.theme.clone());
                    self.work_mode = match info.work_mode.as_str() {
                        "plan" => WorkMode::Plan,
                        _ => WorkMode::Edit,
                    };
                    self.approvals = match info.permission_mode.as_str() {
                        "allow" => ApprovalPolicy::Allow,
                        "yolo" => ApprovalPolicy::Yolo,
                        "auto-edit" => ApprovalPolicy::AutoEdit,
                        "read-only" => ApprovalPolicy::ReadOnly,
                        _ => ApprovalPolicy::Ask,
                    };
                }
                self.show_reasoning = ShowReasoningMode::from_label(&info.ui.show_reasoning);
                if self.input_history.is_empty() && !info.history.is_empty() {
                    self.input_history = info.history.clone();
                }
                if self.current_model.is_none() {
                    self.current_model = info.model.clone();
                }
                self.info = Some(*info);
            }
            Payload::History { history } => {
                self.input_history = history;
                self.history_cursor = None;
            }
            Payload::Closed { closed } => {
                self.closed = true;
                self.closed_reason = closed.reason;
                self.streaming = false;
                self.turn_pending = false;
                self.starting = false;
                self.switching = false;
                self.approval = None;
                self.questions = None;
                self.step_limit = None;
                self.plan_review = None;
                self.plan_turn = None;
            }
            Payload::Event { event } => {
                self.apply_event(*event, &mut outcome);
            }
        }
        outcome
    }

    fn apply_event(&mut self, event: Event, outcome: &mut EventOutcome) {
        match event {
            Event::TurnProgress { .. } => {} // Eval counters, not transcript items.
            Event::StartupProgress { subsystem, state } => {
                self.startup_detail = Some(format!("{subsystem:?} ({state:?})"));
            }
            Event::StartupComplete => {
                self.starting = false;
                self.startup_detail = None;
                self.setup_working = false;
                if self.current_model.is_none() && self.trust.is_none() {
                    self.setup_open = true;
                }
                outcome.refresh_inspectors = true;
            }
            Event::ConfigReloaded => {
                self.trust = None;
                self.setup_working = false;
                self.compat_importing = None;
                outcome.refresh_mcp = true;
            }
            Event::ProjectTrust {
                path,
                summary,
                changed,
            } => {
                self.trust = Some(ProjectTrustPrompt {
                    path,
                    summary,
                    changed,
                });
                outcome.attention = Some("Workspace trust decision required");
            }
            Event::CompatFolders { folders } => {
                self.compat_folders = folders;
                self.compat_importing = None;
            }
            Event::SessionConfigured { session } => {
                let switched_session = self
                    .session_id
                    .as_deref()
                    .is_some_and(|prev| prev != session.id.0.as_str());
                let switched_model = self.current_model.is_some()
                    && self.current_model != session.model
                    && !switched_session;
                self.session_id = Some(session.id.0);
                self.workspace_root = Some(session.cwd);
                self.current_model = session.model;
                self.current_profile = Some(session.profile);
                self.reasoning_effort = session.reasoning_effort;
                self.reasoning_efforts = session.reasoning_efforts;
                self.switching = false;
                self.setup_working = false;
                if switched_model && !self.reasoning_efforts.is_empty() {
                    outcome.model_switched_with_efforts = true;
                }
                if self.current_model.is_some() {
                    self.setup_open = false;
                }
                if switched_session {
                    self.clear_conversation_view();
                }
            }
            Event::SessionResumed { session, items } => {
                self.session_id = Some(session.id.0);
                self.workspace_root = Some(session.cwd);
                self.current_model = session.model;
                self.current_profile = Some(session.profile);
                self.reasoning_effort = session.reasoning_effort;
                self.reasoning_efforts = session.reasoning_efforts;
                self.switching = false;
                self.clear_conversation_view();
                for item in items.into_vec() {
                    self.push_replay_item(item);
                }
                outcome.scroll_to_end = true;
                outcome.refresh_inspectors = true;
                outcome.markdown_changed = true;
                outcome.focus_composer = true;
            }
            Event::SessionResumeFailed { reason } => {
                self.switching = false;
                self.action_error = Some(reason);
            }
            Event::SessionTitle { title } => {
                self.title = title.unwrap_or_default();
            }
            Event::SessionList { sessions } => {
                self.sessions = sessions;
            }
            Event::UserTurnStarting => {
                if let Some(prompt) = self.queued_prompts.pop_front() {
                    let pinned = self.transcript_pinned;
                    self.push_user_message(prompt.text, prompt.files, prompt.images);
                    self.transcript_pinned = pinned;
                    outcome.scroll_to_end = true;
                }
                if self.queued_prompts.is_empty() {
                    self.queued_reason = None;
                }
            }
            Event::TurnStarted { turn } => {
                if self.sidebar_agents().all(|(_, run)| run.ok.is_some()) {
                    self.first_sidebar_agent = self.agents.len();
                }
                self.streaming = true;
                self.turn_pending = false;
                self.turn_started_at = Some(Instant::now());
                self.turn_tools_count = 0;
                if self.queued_prompts.is_empty() {
                    self.queued_reason = None;
                }
                self.plan_review = None;
                self.plan_turn = (self.work_mode == WorkMode::Plan).then_some(PlanTurn {
                    id: turn,
                    submitted: false,
                    checklist_updated: false,
                });
                self.issue = None;
                outcome.scroll_to_end = true;
            }
            Event::TurnQueued { waiting_for } => {
                self.queued_reason = Some(waiting_for.clone());
                outcome.scroll_to_end = true;
            }
            Event::SteerQueued { text, .. } => {
                self.pending_steers.push(text);
                outcome.scroll_to_end = true;
            }
            Event::SteerApplied { text, .. } => {
                self.pending_steers.clear();
                let id = self.alloc_id();
                self.items.push(TranscriptItem::Steer { id, text });
                outcome.scroll_to_end = true;
            }
            Event::AssistantDelta { text } => {
                self.streaming = true;
                self.turn_pending = false;
                self.finish_active_reasoning();
                let highlight_trigger = text.contains('\n') || text.contains("```");
                if let Some(TranscriptItem::Assistant {
                    text: existing,
                    markdown,
                    streaming: true,
                    ..
                }) = self.items.iter_mut().rev().find(|item| {
                    matches!(
                        item,
                        TranscriptItem::Assistant {
                            streaming: true,
                            ..
                        }
                    )
                }) {
                    existing.push_str(&text);
                    markdown.push_str(&text);
                } else {
                    let id = self.alloc_id();
                    let markdown = Box::new(Markdown::parse(&text));
                    self.items.push(TranscriptItem::Assistant {
                        id,
                        text,
                        markdown,
                        streaming: true,
                    });
                }
                outcome.scroll_to_end = true;
                outcome.markdown_changed = highlight_trigger;
            }
            Event::AssistantRewrite { text } => {
                self.finish_active_reasoning();
                if let Some(TranscriptItem::Assistant {
                    text: existing,
                    markdown,
                    streaming: true,
                    ..
                }) = self.items.iter_mut().rev().find(|item| {
                    matches!(
                        item,
                        TranscriptItem::Assistant {
                            streaming: true,
                            ..
                        }
                    )
                }) {
                    *existing = text.clone();
                    **markdown = Markdown::parse(&text);
                } else if !text.is_empty() {
                    let id = self.alloc_id();
                    let markdown = Box::new(Markdown::parse(&text));
                    self.items.push(TranscriptItem::Assistant {
                        id,
                        text,
                        markdown,
                        streaming: true,
                    });
                }
                outcome.markdown_changed = true;
                outcome.scroll_to_end = true;
            }
            Event::ReasoningDelta { text } => {
                self.streaming = true;
                self.turn_pending = false;
                if let Some(TranscriptItem::Reasoning {
                    text: existing,
                    streaming: true,
                    ..
                }) = self.items.iter_mut().rev().find(|item| {
                    matches!(
                        item,
                        TranscriptItem::Reasoning {
                            streaming: true,
                            ..
                        }
                    )
                }) {
                    existing.push_str(&text);
                } else {
                    let id = self.alloc_id();
                    let expanded = self.show_reasoning == ShowReasoningMode::Expanded;
                    self.items.push(TranscriptItem::Reasoning {
                        id,
                        text,
                        streaming: true,
                        expanded,
                    });
                }
                outcome.scroll_to_end = true;
            }
            Event::ToolCallBegin { call } => {
                self.finish_active_streams();
                outcome.markdown_changed = true;
                self.turn_tools_count += 1;
                let id = self.alloc_id();
                let action = if call.summary.trim().is_empty() {
                    call.name.clone()
                } else {
                    call.summary
                };
                self.items.push(TranscriptItem::Tool {
                    id,
                    call_id: call.call_id.0,
                    name: call.name,
                    action,
                    result: String::new(),
                    ok: None,
                    output: String::new(),
                    detail: None,
                    open: false,
                    started_at: Some(Instant::now()),
                    duration_ms: None,
                });
                outcome.scroll_to_end = true;
            }
            Event::ToolCallOutputDelta { call_id, chunk } => {
                if let Some(TranscriptItem::Tool { output, .. }) = self.items.iter_mut().rev().find(
                    |i| matches!(i, TranscriptItem::Tool { call_id: cid, .. } if cid == &call_id.0),
                ) {
                    output.push_str(&chunk);
                }
            }
            Event::ToolCallEnd { call_id, result } => {
                let mut parsed_edit: Option<(u64, String)> = None;
                if let Some(TranscriptItem::Tool {
                    id,
                    ok,
                    result: result_label,
                    detail,
                    started_at,
                    duration_ms,
                    ..
                }) = self.items.iter_mut().rev().find(
                    |i| matches!(i, TranscriptItem::Tool { call_id: cid, .. } if cid == &call_id.0),
                ) {
                    *ok = Some(result.ok);
                    *result_label = result.summary;
                    if let Some(start) = started_at.take() {
                        *duration_ms = Some(start.elapsed().as_millis() as u64);
                    }
                    if result.ok
                        && let Some(d) = &result.detail
                    {
                        parsed_edit = Some((*id, d.clone()));
                    }
                    *detail = result.detail;
                }
                if let Some((item_id, detail_text)) = parsed_edit {
                    self.record_diffs_from_detail(item_id, &detail_text);
                }
                outcome.scroll_to_end = true;
            }
            Event::ApprovalRequest {
                call_id,
                request,
                always,
            } => {
                self.approval = Some(PendingApproval {
                    call_id,
                    request,
                    always,
                });
                outcome.attention = Some("Approval required");
                outcome.scroll_to_end = true;
            }
            Event::Questions { call_id, questions } => {
                self.questions = Some(PendingQuestions { call_id, questions });
                outcome.attention = Some("Question waiting for your answer");
                outcome.scroll_to_end = true;
            }
            Event::StepLimitReached { turn, limit } => {
                self.step_limit = Some(StepLimitPrompt { turn, limit });
                outcome.attention = Some("Turn paused at the step limit");
                outcome.scroll_to_end = true;
            }
            Event::TurnComplete {
                turn,
                usage,
                diff_summary,
            } => {
                if self
                    .plan_turn
                    .as_ref()
                    .is_some_and(|active| active.id != turn)
                {
                    return;
                }
                self.finish_active_streams();
                outcome.markdown_changed = true;
                self.streaming = false;
                self.turn_pending = false;
                self.queued_reason = None;
                self.steer_mode = false;
                self.pending_steers.clear();
                self.approval = None;
                self.questions = None;
                self.step_limit = None;
                self.last_usage = Some(usage);
                if let Some(active) = self.plan_turn.take()
                    && active.submitted
                    && self.work_mode == WorkMode::Plan
                {
                    let unfinished_steps = if active.checklist_updated {
                        parse_plan_steps(&self.plan)
                            .iter()
                            .filter(|step| step.state != PlanStepState::Done)
                            .count()
                    } else {
                        0
                    };
                    self.plan_review = Some(PlanReview { unfinished_steps });
                }
                let elapsed = self
                    .turn_started_at
                    .take()
                    .map(|t| t.elapsed().as_millis() as u64);
                let tools_used = std::mem::take(&mut self.turn_tools_count);
                if tools_used > 0
                    || usage.prompt_tokens > 0
                    || usage.completion_tokens > 0
                    || diff_summary.is_some()
                {
                    let mut parts = Vec::new();
                    if tools_used > 0 {
                        parts.push(format!(
                            "{tools_used} tool{}",
                            if tools_used == 1 { "" } else { "s" }
                        ));
                    }
                    if usage.prompt_tokens > 0 || usage.completion_tokens > 0 {
                        parts.push(format!(
                            "{} in · {} out",
                            compact_tokens(u64::from(usage.prompt_tokens)),
                            compact_tokens(u64::from(usage.completion_tokens))
                        ));
                    }
                    if let Some(cached) = usage.cached_prompt_tokens
                        && cached > 0
                        && usage.prompt_tokens > 0
                    {
                        let pct =
                            ((u64::from(cached) * 100) / u64::from(usage.prompt_tokens)).min(100);
                        parts.push(format!("{pct}% cached"));
                    }
                    if let Some(ms) = elapsed
                        && ms >= 1_000
                    {
                        parts.push(format_duration_ms(ms));
                    }
                    let id = self.alloc_id();
                    self.items.push(TranscriptItem::TurnSummary {
                        id,
                        text: parts.join(" · "),
                        diff_summary,
                    });
                }
                outcome.refresh_inspectors = true;
                outcome.scroll_to_end = true;
                outcome.attention = Some("Turn complete");
            }
            Event::TurnAborted { turn, reason } => {
                if self
                    .plan_turn
                    .as_ref()
                    .is_some_and(|active| active.id != turn)
                {
                    return;
                }
                self.finish_active_streams();
                self.streaming = false;
                self.turn_pending = false;
                self.turn_started_at = None;
                self.turn_tools_count = 0;
                self.queued_reason = None;
                self.steer_mode = false;
                self.pending_steers.clear();
                self.approval = None;
                self.questions = None;
                self.step_limit = None;
                self.plan_review = None;
                self.plan_turn = None;
                self.issue = Some(JobIssue {
                    tone: NoticeTone::Warn,
                    message: if reason.is_empty() {
                        "Turn interrupted.".to_owned()
                    } else {
                        reason.clone()
                    },
                });
                self.push_system_note(NoticeTone::Warn, format!("Interrupted: {reason}"));
                outcome.scroll_to_end = true;
            }
            Event::ContextUpdate {
                used,
                budget,
                window,
                cache_hit_percent,
                threshold,
                ..
            } => {
                self.context = Some(ContextState {
                    used,
                    budget: (budget > 0).then_some(budget),
                    window,
                    threshold,
                });
                if cache_hit_percent.is_some() {
                    self.cache_hit_percent = cache_hit_percent;
                }
            }
            Event::ContextPruned { report } => {
                let id = self.alloc_id();
                self.items.push(TranscriptItem::Pruned {
                    id,
                    removed_tokens: report.removed_tokens,
                    items: report.items,
                });
            }
            Event::Compacting { reason } => {
                if reason == "/compact" {
                    self.plan_turn = None;
                }
                self.push_system_note(NoticeTone::Info, format!("Compacting context ({reason})…"));
            }
            Event::Compacted {
                summary_tokens,
                replaced,
            } => {
                let id = self.alloc_id();
                self.items.push(TranscriptItem::Compacted {
                    id,
                    summary: format!(
                        "Earlier conversation summarized ({replaced} messages -> ~{} tokens)",
                        compact_tokens(u64::from(summary_tokens))
                    ),
                });
                outcome.refresh_inspectors = true;
            }
            Event::ContextReport { report } => {
                self.context_report = Some(*report);
            }
            Event::Speed {
                ttft_ms,
                tokens_per_sec,
            } => {
                self.speed = Some(SpeedState {
                    ttft_ms,
                    tokens_per_sec,
                });
                if let Some(tps) = tokens_per_sec
                    && let Some(model) = &self.current_model
                {
                    self.model_speeds.insert(model.clone(), tps);
                    outcome.model_speed_sample = Some(tps);
                }
            }
            Event::Stats { report } => {
                self.stats = Some(*report);
            }
            Event::ModelCatalog { providers, current } => {
                if let Some(cur) = current {
                    self.current_model = Some(cur);
                }
                if providers.len() == 1 && !self.providers.is_empty() {
                    let updated = providers.into_iter().next().expect("len == 1");
                    if let Some(existing) = self.providers.iter_mut().find(|p| p.id == updated.id) {
                        *existing = updated;
                    } else {
                        self.providers.push(updated);
                    }
                } else {
                    self.providers = providers;
                }
                self.setup_working = false;
            }
            Event::ServersDetected { servers } => {
                self.detected_servers = servers;
                self.setup_working = false;
            }
            Event::Services { services } => {
                self.services = services;
            }
            Event::SignInUrl { id, url } => {
                if id.starts_with("mcp:")
                    && self.signing_in.as_ref().is_none_or(|state| state.id != id)
                {
                    return;
                }
                self.signing_in = Some(SignInState {
                    id,
                    url: Some(url.clone()),
                });
                self.sign_in_error = None;
                outcome.open_url = Some(url);
            }
            Event::SignInResult { id, error } => {
                if id.starts_with("mcp:")
                    && self.signing_in.as_ref().is_none_or(|state| state.id != id)
                {
                    return;
                }
                self.signing_in = None;
                self.setup_working = false;
                if let Some(err) = error {
                    self.sign_in_error = Some((id, err));
                } else {
                    self.sign_in_error = None;
                    outcome.refresh_inspectors = true;
                }
            }
            Event::ProviderAdded { id, path, note } => {
                self.setup_working = false;
                let msg = match (path, note) {
                    (Some(p), Some(n)) => format!("Configured {id} ({p}) · {n}"),
                    (Some(p), None) => format!("Configured {id} ({p})"),
                    (None, Some(n)) => format!("Updated credentials for {id} · {n}"),
                    (None, None) => format!("Updated credentials for {id}"),
                };
                self.push_system_note(NoticeTone::Success, msg);
            }
            Event::ProviderConnections { connections } => {
                self.provider_connections = connections;
            }
            Event::ProviderConnectionSaved { connection, path } => {
                if let Some(existing) = self
                    .provider_connections
                    .iter_mut()
                    .find(|c| c.id == connection.id)
                {
                    *existing = connection.clone();
                } else {
                    self.provider_connections.push(connection.clone());
                }
                self.push_system_note(
                    NoticeTone::Success,
                    format!("Saved connection for {} ({path})", connection.id),
                );
            }
            Event::ModeChanged {
                work_mode,
                approvals,
            } => {
                self.work_mode = work_mode;
                self.approvals = approvals;
                if work_mode != WorkMode::Plan {
                    self.plan_review = None;
                    self.plan_turn = None;
                }
            }
            Event::PermissionMode { mode } => {
                if mode == quack_protocol::PermissionMode::Plan {
                    self.work_mode = WorkMode::Plan;
                } else {
                    self.work_mode = WorkMode::Edit;
                    self.plan_review = None;
                    self.plan_turn = None;
                    if mode != quack_protocol::PermissionMode::Edit {
                        self.approvals = match mode {
                            quack_protocol::PermissionMode::Allow => ApprovalPolicy::Allow,
                            quack_protocol::PermissionMode::Yolo => ApprovalPolicy::Yolo,
                            quack_protocol::PermissionMode::AutoEdit => ApprovalPolicy::AutoEdit,
                            quack_protocol::PermissionMode::ReadOnly => ApprovalPolicy::ReadOnly,
                            _ => ApprovalPolicy::Ask,
                        };
                    }
                }
            }
            Event::Sandbox { off } => {
                self.sandbox_off = off;
            }
            Event::Plan { checklist } => {
                self.plan = checklist;
                if let Some(turn) = &mut self.plan_turn {
                    turn.checklist_updated = true;
                }
            }
            Event::PlanSubmitted { turn } => {
                if let Some(active) = self.plan_turn.as_mut().filter(|active| active.id == turn) {
                    active.submitted = true;
                }
            }
            Event::AgentStarted {
                id,
                agent,
                description,
                call_id,
                model,
            } => {
                self.agents.push(AgentRun {
                    id,
                    call_id: call_id.0,
                    agent,
                    description,
                    model,
                    text: String::new(),
                    reasoning: String::new(),
                    markdown: Markdown::default(),
                    tool_calls: 0,
                    ok: None,
                    summary: String::new(),
                    steps: Vec::new(),
                    started_at: Some(Instant::now()),
                    duration_ms: None,
                });
            }
            Event::Agent { id, inner } => {
                if let Some(run) = self.agents.iter_mut().find(|a| a.id == id) {
                    match *inner {
                        Event::AssistantDelta { text } => {
                            let hl = text.contains('\n') || text.contains("```");
                            run.text.push_str(&text);
                            run.markdown.push_str(&text);
                            if hl {
                                outcome.markdown_changed = true;
                            }
                        }
                        Event::AssistantRewrite { text } => {
                            run.text = text.clone();
                            run.markdown = Markdown::parse(&text);
                            outcome.markdown_changed = true;
                        }
                        Event::ReasoningDelta { text } => {
                            run.reasoning.push_str(&text);
                        }
                        Event::ToolCallBegin { call } => {
                            run.tool_calls += 1;
                            run.steps.push(AgentStep {
                                call_id: call.call_id.0,
                                summary: if call.summary.trim().is_empty() {
                                    call.name
                                } else {
                                    call.summary
                                },
                                ok: None,
                                result: None,
                                output: String::new(),
                                started_at: Some(Instant::now()),
                                duration_ms: None,
                            });
                        }
                        Event::ToolCallOutputDelta { call_id, chunk } => {
                            if let Some(step) =
                                run.steps.iter_mut().rev().find(|s| s.call_id == call_id.0)
                            {
                                step.output.push_str(&chunk);
                            }
                        }
                        Event::ToolCallEnd { call_id, result } => {
                            let target =
                                run.steps.iter_mut().rev().find(|s| s.call_id == call_id.0);
                            if let Some(step) = target {
                                step.ok = Some(result.ok);
                                step.result = Some(result.summary);
                                if let Some(start) = step.started_at.take() {
                                    step.duration_ms = Some(start.elapsed().as_millis() as u64);
                                }
                                if step.output.is_empty()
                                    && let Some(detail) = result.detail
                                {
                                    step.output = detail;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::AgentFinished { id, ok, summary } => {
                if let Some(run) = self.agents.iter_mut().find(|a| a.id == id) {
                    run.ok = Some(ok);
                    run.summary = summary;
                    if let Some(start) = run.started_at.take() {
                        run.duration_ms = Some(start.elapsed().as_millis() as u64);
                    }
                    outcome.markdown_changed = true;
                }
            }
            Event::LspServers { servers } => {
                self.lsp_servers = servers;
            }
            Event::Diagnostics { errors, warnings } => {
                self.diagnostics_counts = (errors, warnings);
            }
            Event::LspDiagnostics { items } => {
                self.lsp_diagnostics = items;
            }
            Event::McpServers { servers } => {
                self.mcp_servers = servers;
            }
            Event::McpUsage { servers } => {
                self.used_mcp_servers = servers;
            }
            Event::McpChanged { id, message } => {
                self.push_system_note(NoticeTone::Info, format!("MCP {id}: {message}"));
                outcome.refresh_mcp = true;
            }
            Event::McpEnabled { id, path } => {
                self.push_system_note(NoticeTone::Success, format!("Enabled MCP {id} ({path})"));
            }
            Event::McpServerSaved { id, path } => {
                self.push_system_note(NoticeTone::Success, format!("Saved MCP {id} ({path})"));
                outcome.mcp_saved = Some(id);
            }
            Event::Skills { skills } => {
                self.skills = skills;
            }
            Event::LoadedSkills { skills } => {
                self.loaded_skills = skills;
            }
            Event::Commands { commands } => {
                self.commands = commands;
            }
            Event::McpPrompts { prompts } => {
                self.mcp_prompts = prompts;
            }
            Event::Instructions { files } => {
                self.instructions = files;
            }
            Event::Profiles {
                active,
                forced,
                profiles,
            } => {
                self.current_profile = Some(active.clone());
                self.profiles = Some((active, forced, profiles));
            }
            Event::MemoryNotes { notes, index_fill } => {
                self.memory_notes = notes;
                self.memory_index_fill = index_fill;
            }
            Event::DoctorReport { checks } => {
                self.doctor_checks = checks;
            }
            Event::EgressLedger { entries, stats } => {
                self.egress_entries = entries;
                self.egress_stats = stats;
            }
            Event::EgressRecorded { entry } => {
                self.egress_stats.total_requests += 1;
                self.egress_stats.total_bytes_sent += entry.bytes_sent;
                self.egress_stats.total_bytes_received += entry.bytes_received;
                if entry.local {
                    self.egress_stats.local_requests += 1;
                } else {
                    self.egress_stats.remote_requests += 1;
                }
                if entry.blocked_reason.is_some() {
                    self.egress_stats.blocked_count += 1;
                }
                self.egress_stats.redacted_count += u64::from(entry.redactions);
                self.egress_entries.push(entry);
                if self.egress_entries.len() > 250 {
                    let drop_n = self.egress_entries.len() - 250;
                    self.egress_entries.drain(..drop_n);
                }
            }
            Event::ToolProbeResult { report } => {
                self.tool_probe = Some(report);
            }
            Event::RewindPoints { points } => {
                self.rewind_points = points;
            }
            Event::Rewound { back, text } => {
                // Cut the visible transcript at the same user message (counted from the end).
                let cut_at = self
                    .items
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, item)| matches!(item, TranscriptItem::User { .. }))
                    .nth(back.saturating_sub(1) as usize)
                    .map(|(idx, _)| idx);
                if let Some(idx) = cut_at {
                    self.items.truncate(idx);
                    self.rebuild_edited_files();
                }
                self.plan_review = None;
                self.plan_turn = None;
                self.context = None;
                self.restore_conflicts.clear();
                self.pending_restore = None;
                self.push_system_note(
                    NoticeTone::Info,
                    format!("Rewound {back} message(s) — restored prompt to composer."),
                );
                if !text.trim().is_empty() {
                    self.set_draft_text(&text);
                }
                outcome.refresh_inspectors = true;
                outcome.focus_composer = true;
            }
            Event::NetDiff { report } => {
                self.net_diff_loading = false;
                self.net_diff_scope = report.scope;
                self.net_diff = Some(*report);
            }
            Event::TourUpdated { report } => {
                self.tour = Some(*report);
            }
            Event::ReviewUpdated { report } => {
                use quack_protocol::{ReviewStatus, ReviewVerdict};
                match &report.status {
                    ReviewStatus::Running => {}
                    ReviewStatus::Error { message } => {
                        self.push_system_note(NoticeTone::Warn, format!("Review: {message}"));
                    }
                    ReviewStatus::Ready => {
                        let mut lines = vec![format!(
                            "Fresh-session review ({}) · {}: {}",
                            report.scope.label(),
                            report.verdict.label(),
                            report.summary.trim()
                        )];
                        for (idx, f) in report.findings.iter().enumerate() {
                            let loc = match (f.file.as_str(), f.start_line, f.end_line) {
                                ("", _, _) => String::new(),
                                (file, Some(a), Some(b)) if b > a => format!(" ({file}:{a}-{b})"),
                                (file, Some(a), _) => format!(" ({file}:{a})"),
                                (file, None, _) => format!(" ({file})"),
                            };
                            lines.push(format!(
                                "{}. [{}] {}{loc}: {}",
                                idx + 1,
                                f.severity.label(),
                                f.title.trim(),
                                f.detail.trim()
                            ));
                        }
                        if report.repair_started {
                            lines.push("Starting one bounded repair pass…".into());
                        } else if report.verdict == ReviewVerdict::Defects
                            && !report.findings.is_empty()
                        {
                            lines.push(
                                "Run /review fix (or /review session fix) for one bounded repair pass."
                                    .into(),
                            );
                        }
                        let tone = if report.verdict == ReviewVerdict::Defects {
                            NoticeTone::Warn
                        } else {
                            NoticeTone::Info
                        };
                        self.push_system_note(tone, lines.join("\n"));
                    }
                }
            }
            Event::FilesRestored {
                restored,
                conflicts,
            } => {
                if !restored.is_empty() {
                    self.push_system_note(
                        NoticeTone::Info,
                        format!(
                            "Restored {} file(s): {}",
                            restored.len(),
                            restored.join(", ")
                        ),
                    );
                }
                if !conflicts.is_empty() {
                    self.restore_conflicts = conflicts.clone();
                    self.push_system_note(
                        NoticeTone::Warn,
                        format!(
                            "Skipped {} file(s) modified externally: {}",
                            conflicts.len(),
                            conflicts.join(", ")
                        ),
                    );
                } else {
                    self.restore_conflicts.clear();
                    self.pending_restore = None;
                }
            }
            Event::WorktreeCreated {
                path,
                branch,
                session_id,
            } => {
                self.push_system_note(
                    NoticeTone::Success,
                    format!("Created worktree on branch {branch} at {path}"),
                );
                self.cwd = path.clone();
                self.workspace_root = Some(path);
                self.session_id = Some(session_id.0);
                self.sessions.clear();
                outcome.refresh_inspectors = true;
            }
            Event::SettingSaved {
                key,
                value,
                path,
                note,
            } => {
                let prev = self
                    .info
                    .as_ref()
                    .and_then(|i| i.settings.iter().find(|r| r.key == key))
                    .map(|r| r.value.as_str());
                let change = if value.trim() == "null" {
                    match prev {
                        Some(old) if !old.starts_with("unset") => {
                            format!("Reset {key} (was {old})")
                        }
                        _ => format!("Reset {key}"),
                    }
                } else {
                    match prev {
                        Some(old) if old != value => format!("Saved {key}: {old} → {value}"),
                        _ => format!("Saved {key} = {value}"),
                    }
                };
                let msg = match &note {
                    Some(n) => format!("{change} ({path}) · {n}"),
                    None => format!("{change} ({path})"),
                };
                let toast = match &note {
                    Some(n) => format!("{change} · {n}"),
                    None => change,
                };
                outcome.setting_saved = Some(toast);
                self.push_system_note(NoticeTone::Success, msg);
            }
            Event::Notice { message } => {
                self.push_system_note(NoticeTone::Info, message);
            }
            Event::Warning { message } => {
                self.issue = Some(JobIssue {
                    tone: NoticeTone::Warn,
                    message: message.clone(),
                });
                self.push_system_note(NoticeTone::Warn, message);
            }
            Event::Error { error } => {
                if self.turn_started_at.is_none() {
                    self.turn_pending = false;
                }
                self.setup_working = false;
                self.issue = Some(JobIssue {
                    tone: NoticeTone::Error,
                    message: error.message.clone(),
                });
                outcome.error = Some(error.message.clone());
                self.push_system_note(NoticeTone::Error, error.message);
                outcome.attention = Some("A session error needs attention");
            }
            Event::UpdateAvailable { current, latest } => {
                self.update_notice = Some(UpdateNotice {
                    current: current.clone(),
                    latest: latest.clone(),
                    url: self
                        .info
                        .as_ref()
                        .map(|info| &info.egress.updates_url)
                        .filter(|url| !url.is_empty())
                        .cloned(),
                });
                self.update_status =
                    Some(format!("Update available: {latest} (running {current})"));
                self.push_system_note(
                    NoticeTone::Sky,
                    format!("quack {latest} is available (running {current})."),
                );
            }
            Event::UpdateCheckResult {
                current,
                latest,
                update_available,
                url,
                error,
            } => {
                if let Some(err) = error {
                    self.update_status = Some(format!("Update check failed: {err}"));
                    self.push_system_note(NoticeTone::Warn, format!("Update check failed: {err}"));
                } else if update_available && let Some(latest) = latest {
                    self.update_notice = Some(UpdateNotice {
                        current: current.clone(),
                        latest: latest.clone(),
                        url,
                    });
                    self.update_status =
                        Some(format!("Update available: {latest} (running {current})"));
                    self.push_system_note(
                        NoticeTone::Sky,
                        format!("quack {latest} is available (running {current})."),
                    );
                } else {
                    self.update_status = Some(format!("quack {current} is up to date."));
                    self.push_system_note(
                        NoticeTone::Info,
                        format!("quack {current} is up to date."),
                    );
                }
            }
            Event::HookRan {
                id,
                on,
                outcome: hook_outcome,
                ms,
                message,
                context_tokens,
            } => {
                self.hook_runs.push(HookRunEntry {
                    id,
                    on,
                    outcome: hook_outcome.label().to_owned(),
                    ms,
                    message,
                    context_tokens,
                });
                if self.hook_runs.len() > 24 {
                    let drop_n = self.hook_runs.len() - 24;
                    self.hook_runs.drain(..drop_n);
                }
            }
            Event::HookPayloadChoice { id, path } => {
                self.hook_payload_choice = Some((id, path));
            }
            Event::HookEnabled { id, path, note } => {
                self.hook_payload_choice = None;
                let msg = match note {
                    Some(n) => format!("Enabled hook {id} ({path}) · {n}"),
                    None => format!("Enabled hook {id} ({path})"),
                };
                self.push_system_note(NoticeTone::Success, msg);
            }
            Event::HookSetup { request, info } => {
                outcome.hook_event = Some(HookSetupSignal::Loaded { request, info });
            }
            Event::HookSetupSaved {
                request,
                info,
                note,
            } => {
                outcome.hook_event = Some(HookSetupSignal::Saved {
                    request,
                    info: Box::new(info),
                    note,
                });
            }
            Event::HookSetupPending { request } => {
                outcome.hook_event = Some(HookSetupSignal::Pending { request });
            }
            Event::HookSetupFailed { request, message } => {
                outcome.hook_event = Some(HookSetupSignal::Failed { request, message });
            }
            Event::HookCheckResult {
                request,
                status,
                message,
            } => {
                outcome.hook_event = Some(HookSetupSignal::CheckResult {
                    request,
                    status,
                    message,
                });
            }
            Event::ShutdownComplete => {}
        }
    }

    fn clear_conversation_view(&mut self) {
        self.items.clear();
        self.transcript_pinned = true;
        self.transcript_scroll_y = 0.0;
        self.edited_files.clear();
        self.agents.clear();
        self.first_sidebar_agent = 0;
        self.used_mcp_servers.clear();
        self.mcp_drawer_open = false;
        self.plan.clear();
        self.plan_review = None;
        self.plan_turn = None;
        self.approval = None;
        self.questions = None;
        self.step_limit = None;
        self.issue = None;
        self.action_error = None;
        self.streaming = false;
        self.turn_pending = false;
        self.turn_started_at = None;
        self.turn_tools_count = 0;
        self.queued_reason = None;
        self.steer_mode = false;
        self.pending_steers.clear();
        self.net_diff = None;
        self.net_diff_loading = false;
        self.reviewed_files.clear();
        self.review_comments.clear();
        self.tour = None;
        self.restore_conflicts.clear();
        self.pending_restore = None;
    }

    pub fn unused_mcp_servers(&self) -> impl Iterator<Item = &str> {
        self.mcp_servers
            .iter()
            .filter(|s| !self.used_mcp_servers.contains(&s.id))
            .map(|s| s.id.as_str())
    }

    pub fn visible_mcp_servers(&self) -> impl Iterator<Item = (&str, bool)> {
        self.used_mcp_servers
            .iter()
            .map(|s| (s.as_str(), true))
            .chain(
                self.unused_mcp_servers()
                    .filter(|_| self.mcp_drawer_open)
                    .map(|s| (s, false)),
            )
    }

    fn rebuild_edited_files(&mut self) {
        self.edited_files.clear();
        let entries: Vec<(u64, String)> = self
            .items
            .iter()
            .filter_map(|item| match item {
                TranscriptItem::Tool {
                    id,
                    ok: Some(true),
                    detail: Some(d),
                    ..
                } => Some((*id, d.clone())),
                _ => None,
            })
            .collect();
        for (id, detail) in entries {
            self.record_diffs_from_detail(id, &detail);
        }
    }

    fn finish_active_reasoning(&mut self) {
        for item in self.items.iter_mut().rev() {
            if let TranscriptItem::Reasoning {
                streaming,
                expanded,
                ..
            } = item
                && *streaming
            {
                *streaming = false;
                if self.show_reasoning != ShowReasoningMode::Expanded {
                    *expanded = false;
                }
                break;
            }
        }
    }

    fn finish_active_streams(&mut self) {
        for item in self.items.iter_mut().rev() {
            match item {
                TranscriptItem::Assistant { streaming, .. } if *streaming => {
                    *streaming = false;
                }
                TranscriptItem::Reasoning {
                    streaming,
                    expanded,
                    ..
                } if *streaming => {
                    *streaming = false;
                    if self.show_reasoning != ShowReasoningMode::Expanded {
                        *expanded = false;
                    }
                }
                _ => {}
            }
        }
    }

    fn push_replay_item(&mut self, item: ReplayItem) {
        match item {
            ReplayItem::User { text } => {
                let id = self.alloc_id();
                self.items.push(TranscriptItem::User {
                    id,
                    text,
                    files: Vec::new(),
                    images: Vec::new(),
                });
            }
            ReplayItem::Steer { text } => {
                let id = self.alloc_id();
                self.items.push(TranscriptItem::Steer { id, text });
            }
            ReplayItem::Assistant { text } => {
                let id = self.alloc_id();
                let markdown = Box::new(Markdown::parse(&text));
                self.items.push(TranscriptItem::Assistant {
                    id,
                    text,
                    markdown,
                    streaming: false,
                });
            }
            ReplayItem::Reasoning { text } => {
                let id = self.alloc_id();
                let expanded = self.show_reasoning == ShowReasoningMode::Expanded;
                self.items.push(TranscriptItem::Reasoning {
                    id,
                    text,
                    streaming: false,
                    expanded,
                });
            }
            ReplayItem::Tool {
                summary,
                ok,
                result,
                detail,
            } => {
                let id = self.alloc_id();
                if ok && let Some(d) = &detail {
                    self.record_diffs_from_detail(id, d);
                }
                self.items.push(TranscriptItem::Tool {
                    id,
                    call_id: format!("replay-{id}"),
                    name: String::new(),
                    action: if summary.trim().is_empty() {
                        "Tool call".to_owned()
                    } else {
                        summary
                    },
                    result,
                    ok: Some(ok),
                    output: String::new(),
                    detail,
                    open: false,
                    started_at: None,
                    duration_ms: None,
                });
            }
            ReplayItem::Compacted => {
                let id = self.alloc_id();
                self.items.push(TranscriptItem::Compacted {
                    id,
                    summary: "Earlier conversation was summarized here.".to_owned(),
                });
            }
        }
    }

    fn record_diffs_from_detail(&mut self, item_id: u64, detail: &str) {
        let sections = parse_diff(detail);
        if sections.is_empty() {
            return;
        }
        let mut by_path: Vec<(String, Vec<FileDiff>)> = Vec::new();
        for section in sections {
            if let Some((_, list)) = by_path.iter_mut().find(|(p, _)| p == &section.path) {
                list.push(section);
            } else {
                by_path.push((section.path.clone(), vec![section]));
            }
        }
        for (path, file_sections) in by_path {
            let adds: usize = file_sections.iter().map(|s| s.adds).sum();
            let dels: usize = file_sections.iter().map(|s| s.dels).sum();
            if let Some(existing) = self.edited_files.iter_mut().find(|f| f.path == path) {
                existing.adds += adds;
                existing.dels += dels;
                existing.edits.push(RecordedEdit {
                    id: item_id,
                    sections: file_sections,
                });
            } else {
                self.edited_files.push(EditedFile {
                    path,
                    adds,
                    dels,
                    edits: vec![RecordedEdit {
                        id: item_id,
                        sections: file_sections,
                    }],
                });
            }
        }
    }

    /// Context fill ratio (`0.0..=1.0`), threshold ratio, and whether fill is `>= 90%` of threshold.
    pub fn context_metrics(&self) -> Option<(f32, Option<f32>, bool, u32, u32)> {
        let c = self.context?;
        let base = c.budget.or(c.window)?;
        if base == 0 {
            return None;
        }
        let fill = (c.used as f32 / base as f32).clamp(0.0, 1.0);
        let threshold_frac = c
            .threshold
            .map(|t| (t as f32 / base as f32).clamp(0.0, 1.0));
        let near = c
            .threshold
            .is_some_and(|t| (c.used as f32) >= (t as f32) * 0.9);
        Some((fill, threshold_frac, near, c.used, base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{JobCategory, describe_job};
    use quack_protocol::{SessionId, SessionInfo, ToolCallInfo, ToolResultSummary};

    #[test]
    fn streaming_deltas_and_tool_diffs_update_session_state() {
        let mut session = SessionState::new(1, "/tmp/demo".into());
        session.apply_payload(Payload::Event {
            event: Box::new(Event::SessionConfigured {
                session: Box::new(SessionInfo {
                    id: SessionId::from("sess-1"),
                    cwd: "/tmp/demo".into(),
                    model: Some("mock/tiny".into()),
                    profile: "generic".into(),
                    reasoning_effort: None,
                    reasoning_efforts: vec!["low".into(), "high".into()],
                }),
            }),
        });
        assert_eq!(session.current_model.as_deref(), Some("mock/tiny"));

        session.apply_payload(Payload::Event {
            event: Box::new(Event::AssistantDelta {
                text: "Hello ".into(),
            }),
        });
        session.apply_payload(Payload::Event {
            event: Box::new(Event::AssistantDelta {
                text: "pond!".into(),
            }),
        });
        assert_eq!(session.items.len(), 1);
        match &session.items[0] {
            TranscriptItem::Assistant { text, .. } => assert_eq!(text, "Hello pond!"),
            other => panic!("unexpected item: {other:?}"),
        }

        let diff = "--- a/foo.rs\n+++ b/foo.rs\n@@ -1,1 +1,2 @@\n fn a() {}\n+fn b() {}\n";
        session.apply_payload(Payload::Event {
            event: Box::new(Event::ToolCallBegin {
                call: ToolCallInfo {
                    call_id: CallId::from("c1"),
                    name: "edit".into(),
                    summary: "edit foo.rs".into(),
                },
            }),
        });
        session.apply_payload(Payload::Event {
            event: Box::new(Event::ToolCallEnd {
                call_id: CallId::from("c1"),
                result: ToolResultSummary {
                    ok: true,
                    summary: "edited foo.rs".into(),
                    detail: Some(diff.into()),
                },
            }),
        });
        assert_eq!(session.edited_files.len(), 1);
        assert_eq!(session.edited_files[0].path, "foo.rs");
        assert_eq!(session.edited_files[0].adds, 1);
    }

    fn emit(session: &mut SessionState, event: Event) {
        session.apply_payload(Payload::Event {
            event: Box::new(event),
        });
    }

    #[test]
    fn completed_tools_keep_their_actions_and_results_with_out_of_order_finishes() {
        let mut session = SessionState::new(1, "/tmp/demo".into());
        for (name, action) in [
            ("read", "read src/lib.rs"),
            ("grep", "grep `helper` in src"),
        ] {
            emit(
                &mut session,
                Event::ToolCallBegin {
                    call: ToolCallInfo {
                        call_id: CallId::from(name),
                        name: name.into(),
                        summary: action.into(),
                    },
                },
            );
        }
        for (name, summary, ok) in [
            ("grep", "55 matches in 14 files", true),
            ("read", "Unable to read file", false),
        ] {
            emit(
                &mut session,
                Event::ToolCallEnd {
                    call_id: CallId::from(name),
                    result: ToolResultSummary {
                        ok,
                        summary: summary.into(),
                        detail: None,
                    },
                },
            );
        }

        let labels: Vec<_> = session
            .items
            .iter()
            .filter_map(|item| match item {
                TranscriptItem::Tool {
                    action, result, ok, ..
                } => Some((action.as_str(), result.as_str(), *ok)),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                ("read src/lib.rs", "Unable to read file", Some(false)),
                ("grep `helper` in src", "55 matches in 14 files", Some(true)),
            ]
        );
    }

    #[test]
    fn resumed_reads_keep_the_file_path_and_line_range() {
        let mut session = SessionState::new(1, "/tmp/demo".into());
        emit(
            &mut session,
            Event::SessionResumed {
                session: test_session_info("sess-1"),
                items: Box::new([ReplayItem::Tool {
                    summary: "read src/lib.rs".into(),
                    ok: true,
                    result: "lines 1-94 of 94".into(),
                    detail: None,
                }]),
            },
        );
        assert!(
            matches!(&session.items[..], [TranscriptItem::Tool { action, result, .. }]
                if action == "read src/lib.rs" && result == "lines 1-94 of 94"),
            "{:?}",
            session.items
        );
    }

    fn complete_turn(session: &mut SessionState, turn: TurnId) {
        emit(
            session,
            Event::TurnComplete {
                turn,
                usage: Usage::default(),
                diff_summary: None,
            },
        );
    }

    fn test_session_info(id: &str) -> Box<SessionInfo> {
        Box::new(SessionInfo {
            id: SessionId::from(id),
            cwd: "/tmp/demo".into(),
            model: Some("mock/tiny".into()),
            profile: "generic".into(),
            reasoning_effort: None,
            reasoning_efforts: Vec::new(),
        })
    }

    fn plan_session() -> SessionState {
        let mut session = SessionState::new(1, "/tmp/demo".into());
        session.starting = false;
        session.work_mode = WorkMode::Plan;
        session.current_model = Some("mock/tiny".into());
        session
    }

    #[test]
    fn sidebar_keeps_the_batch_until_all_agents_finish_and_another_turn_starts() {
        let mut session = plan_session();
        let start = |id: &str| Event::AgentStarted {
            id: id.into(),
            call_id: CallId::from(id),
            agent: "explore".into(),
            description: "Inspect the parser".into(),
            model: "mock/tiny".into(),
        };
        let finish = |id: &str, ok| Event::AgentFinished {
            id: id.into(),
            ok,
            summary: "Report".into(),
        };

        emit(&mut session, Event::TurnStarted { turn: TurnId(1) });
        emit(&mut session, start("explore-1"));
        emit(&mut session, finish("explore-1", true));
        emit(&mut session, start("explore-2"));
        emit(&mut session, Event::TurnStarted { turn: TurnId(2) });
        assert_eq!(session.sidebar_agents().len(), 2);

        emit(&mut session, finish("explore-2", false));
        emit(
            &mut session,
            Event::Agent {
                id: "explore-2".into(),
                inner: Box::new(Event::TurnStarted { turn: TurnId(2) }),
            },
        );
        complete_turn(&mut session, TurnId(2));
        assert_eq!(session.sidebar_agents().len(), 2);

        // Explicit compaction starts a top-level turn without UserTurnStarting.
        emit(&mut session, Event::TurnStarted { turn: TurnId(3) });
        assert!(session.sidebar_agents().next().is_none());
        assert_eq!(
            session
                .find_agent_for_call("explore-1")
                .map(|(i, run)| (i, run.ok)),
            Some((0, Some(true)))
        );
        assert_eq!(session.agents[1].ok, Some(false));

        complete_turn(&mut session, TurnId(3));
        emit(&mut session, Event::TurnStarted { turn: TurnId(4) });
        emit(&mut session, start("explore-3"));
        assert_eq!(
            session
                .sidebar_agents()
                .map(|(i, run)| (i, run.id.as_str()))
                .collect::<Vec<_>>(),
            [(2, "explore-3")]
        );
    }

    #[test]
    fn follow_up_enters_the_transcript_only_when_the_engine_starts_it() {
        let mut s = plan_session();
        s.submit_user_message("first".into(), vec![], vec![]);
        emit(&mut s, Event::UserTurnStarting);
        emit(&mut s, Event::TurnStarted { turn: TurnId(1) });
        emit(
            &mut s,
            Event::AssistantDelta {
                text: "First".into(),
            },
        );
        s.submit_user_message("follow up".into(), vec!["notes.txt".into()], vec![]);
        emit(
            &mut s,
            Event::TurnQueued {
                waiting_for: "the current turn".into(),
            },
        );
        emit(
            &mut s,
            Event::AssistantDelta {
                text: " reply".into(),
            },
        );
        assert_eq!(s.items.len(), 2);
        assert!(
            matches!(s.items.last(), Some(TranscriptItem::Assistant { text, .. }) if text == "First reply")
        );
        emit(
            &mut s,
            Event::TurnComplete {
                turn: TurnId(1),
                usage: Usage::default(),
                diff_summary: None,
            },
        );
        emit(&mut s, Event::UserTurnStarting);
        emit(&mut s, Event::TurnStarted { turn: TurnId(2) });
        assert!(
            matches!(s.items.last(), Some(TranscriptItem::User { text, files, .. }) if text == "follow up" && files == &["notes.txt"])
        );
    }

    #[test]
    fn rewind_truncates_at_the_selected_prompt_and_restores_its_draft() {
        let mut s = plan_session();
        s.push_user_message("keep".into(), vec![], vec![]);
        s.push_system_note(NoticeTone::Info, "keep this note");
        s.push_user_message("discard".into(), vec![], vec![]);
        s.push_system_note(NoticeTone::Info, "discard this note");
        s.push_user_message("discard again".into(), vec![], vec![]);

        emit(
            &mut s,
            Event::Rewound {
                back: 2,
                text: "discard".into(),
            },
        );

        assert_eq!(s.draft.text(), "discard");
        assert_eq!(s.items.len(), 3);
        assert!(matches!(&s.items[0], TranscriptItem::User { text, .. } if text == "keep"));
        assert!(
            matches!(&s.items[1], TranscriptItem::System { text, .. } if text == "keep this note")
        );
    }

    #[test]
    fn initial_session_configuration_keeps_completed_checklist_progress() {
        let mut session = plan_session();
        emit(
            &mut session,
            Event::Plan {
                checklist: "[x] Step one\n[x] Step two".into(),
            },
        );
        emit(
            &mut session,
            Event::SessionConfigured {
                session: test_session_info("sess-1"),
            },
        );
        let summary = describe_job(&session);
        assert_eq!(summary.category, JobCategory::Ready);
        assert_eq!(summary.status_label, "Plan complete");
        assert_eq!((summary.plan_done, summary.plan_total), (2, 2));
    }

    #[test]
    fn unfinished_checklist_is_progress_until_a_plan_is_submitted() {
        let mut session = plan_session();
        let turn = TurnId(1);
        emit(&mut session, Event::TurnStarted { turn });
        emit(
            &mut session,
            Event::Plan {
                checklist: "[x] Step one\n[ ] Step two".into(),
            },
        );
        complete_turn(&mut session, turn);
        assert!(session.plan_review.is_none());
        let progress = describe_job(&session);
        assert_eq!(progress.category, JobCategory::Ready);
        assert_eq!(progress.status_label, "Ready");
        assert_eq!((progress.plan_done, progress.plan_total), (1, 2));

        let turn = TurnId(2);
        emit(&mut session, Event::TurnStarted { turn });
        emit(
            &mut session,
            Event::Plan {
                checklist: "[x] Step one\n[ ] Updated step".into(),
            },
        );
        emit(&mut session, Event::PlanSubmitted { turn });
        assert!(session.plan_review.is_none());
        complete_turn(&mut session, turn);
        let review = describe_job(&session);
        assert_eq!(review.category, JobCategory::Input);
        assert_eq!(review.status_label, "Plan ready");
        assert_eq!(review.detail, "1 step waiting for review.");

        emit(
            &mut session,
            Event::PermissionMode {
                mode: quack_protocol::PermissionMode::Ask,
            },
        );
        assert_eq!(session.work_mode, WorkMode::Edit);
        assert!(session.plan_review.is_none());
    }

    #[test]
    fn prose_plan_review_requires_matching_turn_and_ignores_stale_checklist() {
        let mut session = plan_session();
        emit(
            &mut session,
            Event::Plan {
                checklist: "[ ] Old step".into(),
            },
        );
        let turn = TurnId(2);
        emit(&mut session, Event::TurnStarted { turn });
        emit(&mut session, Event::PlanSubmitted { turn: TurnId(1) });
        complete_turn(&mut session, turn);
        assert!(session.plan_review.is_none());

        let turn = TurnId(3);
        emit(&mut session, Event::TurnStarted { turn });
        emit(&mut session, Event::PlanSubmitted { turn });
        complete_turn(&mut session, TurnId(2));
        assert!(session.plan_review.is_none());
        complete_turn(&mut session, turn);
        let review = describe_job(&session);
        assert_eq!(review.category, JobCategory::Input);
        assert_eq!(review.status_label, "Plan ready");
        assert_eq!(
            review.detail,
            "Read the submitted plan in the conversation."
        );
        assert_eq!((review.plan_done, review.plan_total), (0, 1));
    }

    #[test]
    fn plan_submission_is_discarded_on_mode_change_and_resume() {
        let mut session = plan_session();
        let turn = TurnId(1);
        emit(&mut session, Event::TurnStarted { turn });
        emit(&mut session, Event::PlanSubmitted { turn });
        for work_mode in [WorkMode::Edit, WorkMode::Plan] {
            emit(
                &mut session,
                Event::ModeChanged {
                    work_mode,
                    approvals: ApprovalPolicy::Ask,
                },
            );
        }
        complete_turn(&mut session, turn);
        assert!(session.plan_review.is_none());

        let turn = TurnId(2);
        emit(&mut session, Event::TurnStarted { turn });
        emit(&mut session, Event::PlanSubmitted { turn });
        let plan = "Raise the timeout to **5 minutes**.\n\n1. Change the default.";
        emit(
            &mut session,
            Event::SessionResumed {
                session: test_session_info("resumed"),
                items: vec![ReplayItem::Assistant { text: plan.into() }].into(),
            },
        );
        complete_turn(&mut session, turn);
        assert!(session.plan_review.is_none());
        assert!(session.items.iter().any(|item| matches!(
            item, TranscriptItem::Assistant { text, streaming: false, .. } if text == plan
        )));
    }

    #[test]
    fn steer_events_and_replay_render_distinct_steer_items() {
        let mut session = plan_session();
        let turn = TurnId(1);
        emit(&mut session, Event::TurnStarted { turn });
        emit(
            &mut session,
            Event::SteerQueued {
                turn,
                text: "switch to v2".into(),
            },
        );
        assert_eq!(session.pending_steers, vec!["switch to v2"]);

        emit(
            &mut session,
            Event::SteerApplied {
                turn,
                text: "switch to v2".into(),
            },
        );
        assert!(session.pending_steers.is_empty());
        assert!(session.items.iter().any(
            |item| matches!(item, TranscriptItem::Steer { text, .. } if text == "switch to v2")
        ));

        emit(
            &mut session,
            Event::SessionResumed {
                session: test_session_info("resumed-steer"),
                items: vec![
                    ReplayItem::User {
                        text: "fix it".into(),
                    },
                    ReplayItem::Steer {
                        text: "switch to v2".into(),
                    },
                ]
                .into(),
            },
        );
        assert!(session.items.iter().any(
            |item| matches!(item, TranscriptItem::Steer { text, .. } if text == "switch to v2")
        ));
    }

    #[test]
    fn setting_saved_emits_toast_with_old_and_new_values() {
        let mut session = SessionState::new(1, "/repo".into());
        let mut info = AppInfo::from_config(
            &quack_config::load_with(
                &|k| (k == "QUACK_DEFAULTS_DIR").then(|| std::ffi::OsString::from("none")),
                &quack_config::LoadOptions {
                    cwd: std::path::PathBuf::from("/repo"),
                    ..Default::default()
                },
            )
            .expect("load default config"),
        );
        info.settings.retain(|r| r.key == "tools.web_fetch.enabled");
        session.info = Some(info);

        let out = session.apply_payload(Payload::Event {
            event: Box::new(Event::SettingSaved {
                key: "tools.web_fetch.enabled".into(),
                value: "true".into(),
                path: "/u/config.toml".into(),
                note: None,
            }),
        });
        assert_eq!(
            out.setting_saved.as_deref(),
            Some("Saved tools.web_fetch.enabled: false → true")
        );

        let reset = session.apply_payload(Payload::Event {
            event: Box::new(Event::SettingSaved {
                key: "tools.web_fetch.enabled".into(),
                value: "null".into(),
                path: "/u/config.toml".into(),
                note: Some("overridden by env".into()),
            }),
        });
        assert_eq!(
            reset.setting_saved.as_deref(),
            Some("Reset tools.web_fetch.enabled (was false) · overridden by env")
        );
    }
}
