//! Application messages, overlay states, and UI enums.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use iced::widget::{scrollable, text_editor};
use iced::{Point, Size, keyboard, theme, window};
use quack_protocol::{
    ApprovalPolicy, CompatKind, DiffScope, ExportFormat, ProviderHttpVersion, SessionId, WorkMode,
    WriteScope,
};

use crate::TabId;
use crate::bridge::BridgeEvent;
use crate::domain::{JobCategory, SettingsSection};
use crate::hooks_ui::{HookSecretMode, HookSetupState, McpBindingRow};
use crate::theme::ThemePreference;
use crate::widgets::markdown;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RailTab {
    #[default]
    Projects,
    Jobs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EgressTab {
    #[default]
    Policy,
    Ledger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatsTab {
    #[default]
    Overview,
    Tokens,
    Time,
    Tools,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffViewMode {
    #[default]
    Inline,
    SideBySide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiagSeverityFilter {
    #[default]
    All,
    Errors,
    Warnings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryScopeFilter {
    #[default]
    All,
    Project,
    Global,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryEditorTab {
    #[default]
    Write,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalKind {
    Models,
    Context,
    Egress,
    Stats,
    Diff {
        path: String,
    },
    /// Full local PR review over the net diff (reject hunks + inline comments).
    DiffReview,
    /// Guided Walkthrough (`/tour`) over the net diff.
    Tour,
    Palette,
    Memory,
    Settings,
    Diagnostics,
    Tasks,
    Doctor,
    Instructions,
    Profiles,
    Rewind,
    Compat,
    Keys,
    HookSetup,
    ProviderKey {
        id: String,
    },
    Trust,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryField {
    Scope,
    Kind,
    Name,
    Description,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    OpenModal(ModalKind),
    OpenSetup,
    NewJob,
    ForkSession,
    ForkWorktree,
    TryAnotherModel,
    CompactContext,
    PruneContext,
    ProbeToolCalling,
    CheckUpdates,
    InitInstructions,
    OpenDiffReview,
    OpenTour,
    UndoLast,
    ToggleWorkMode,
    ToggleApprovalPolicy,
    ToggleYolo,
    ToggleSandbox,
    CycleTheme,
    CycleReasoning,
    ReloadConfig,
    ExportMarkdown,
    ExportJson,
    CopyLastReply,
    CopyLastCode,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    OpenFolder,
    SwitchTab(TabId),
    InsertComposerText(String),
    RunSlash(String),
}

/// Transient form/filter state shared by modals, rails, and decision plates.
#[derive(Debug, Default)]
pub struct UiForms {
    // Welcome manual path input
    pub manual_path: String,

    // Header inline title rename
    pub renaming_title: bool,
    pub rename_draft: String,

    // Specimen plate (approval) inline feedback & scope
    pub approval_feedback_open: bool,
    pub approval_feedback: String,
    pub approval_save_open: bool,
    pub approval_save_scope: Option<WriteScope>,

    // Questions card answers (indexed by question index)
    pub question_picked: HashMap<usize, usize>,
    pub question_text: HashMap<usize, String>,

    // Setup / Providers panel inputs & advanced connection settings
    pub service_keys: HashMap<String, String>,
    pub custom_url: String,
    pub custom_key: String,
    pub setup_advanced_open: bool,
    pub setup_env_open: bool,
    pub advanced_conn_provider: String,
    pub advanced_conn_http: Option<ProviderHttpVersion>,
    pub advanced_conn_no_proxy: bool,

    // Model modal
    pub model_search: String,
    pub model_write_scope: Option<WriteScope>,

    // Command palette
    pub palette_query: String,
    pub palette_selected: usize,

    // Composer suggestion bar keyboard navigation
    pub suggestion_index: usize,
    pub suggestions_dismissed_for: Option<String>,

    // Egress modal
    pub egress_tab: EgressTab,

    // Stats modal & interactive sparkline hover indices
    pub stats_tab: StatsTab,
    pub rail_spark_hover: Option<usize>,
    pub stats_spark_hover: Option<usize>,

    // Diff modal
    pub diff_mode: DiffViewMode,
    pub diff_edit_index: usize,

    // Memory modal
    pub memory_filter: String,
    pub memory_scope_filter: MemoryScopeFilter,
    pub memory_editor_tab: MemoryEditorTab,
    pub memory_selected: Option<usize>,
    pub memory_creating: bool,
    pub memory_scope: String,
    pub memory_kind: String,
    pub memory_name: String,
    pub memory_description: String,
    pub memory_body: text_editor::Content,
    pub memory_preview: markdown::Markdown,
    pub memory_prev_scope: Option<String>,
    pub memory_prev_name: Option<String>,
    pub memory_confirm_delete: bool,

    // Settings modal (2-column sections, custom MCP form, log viewer)
    pub settings_section: SettingsSection,
    pub settings_query: String,
    pub settings_scope: Option<WriteScope>,
    pub settings_drafts: HashMap<String, String>,
    pub show_add_mcp: bool,
    pub mcp_edit_scope: Option<WriteScope>,
    pub mcp_edit_loading: Option<String>,
    pub mcp_saving: bool,
    pub mcp_error: Option<String>,
    pub mcp_id: String,
    pub mcp_desc: String,
    pub mcp_http: bool,
    pub mcp_cmd: String,
    pub mcp_args: String,
    pub mcp_cwd: String,
    pub mcp_sandbox: Option<bool>,
    pub mcp_url: String,
    pub mcp_env_rows: Vec<McpBindingRow>,
    pub mcp_header_rows: Vec<McpBindingRow>,
    pub expanded_mcp_logs: HashSet<String>,
    pub expanded_mcp_caps: HashSet<String>,

    // Declarative Hook Connection Setup wizard
    pub hook_setup: HookSetupState,

    // Sub-agents modal master-detail selection & step expansion
    pub tasks_selected: Option<usize>,
    pub expanded_agent_steps: HashSet<String>,

    // Diagnostics / LSP modal filters & log expansion
    pub diag_severity: DiagSeverityFilter,
    pub expanded_lsp_logs: HashSet<String>,

    // Profiles & Instructions expansion state
    pub expanded_profile_prompt: Option<String>,
    pub expanded_instructions: HashSet<String>,

    // Transcript inline rewind & banners
    pub inline_rewind_item: Option<u64>,
    pub compat_banner_dismissed: bool,
    pub update_banner_dismissed: bool,

    // Composer quick popover toggles
    pub approvals_picker_open: bool,
    pub thinking_picker_open: bool,

    // Net-diff PR review modal state
    pub review_selected_path: Option<String>,
    pub review_comment_anchor: Option<ReviewCommentAnchor>,
    pub review_comment_draft: String,
    pub review_confirm_revert_file: Option<String>,

    // Guided Walkthrough (`/tour`) modal state
    pub tour_step: usize,
    pub tour_ask_open: bool,
    pub tour_ask_draft: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCommentAnchor {
    pub path: String,
    pub line_label: String,
    pub snippet: String,
    pub editing_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCommentItem {
    pub id: u64,
    pub path: String,
    pub line_label: String,
    pub snippet: String,
    pub body: String,
}

impl UiForms {
    pub fn reset_mcp(&mut self) {
        self.show_add_mcp = false;
        self.mcp_edit_scope = None;
        self.mcp_edit_loading = None;
        self.mcp_saving = false;
        self.mcp_error = None;
        self.mcp_id.clear();
        self.mcp_desc.clear();
        self.mcp_http = false;
        self.mcp_cmd.clear();
        self.mcp_args.clear();
        self.mcp_cwd.clear();
        self.mcp_sandbox = None;
        self.mcp_url.clear();
        self.mcp_env_rows.clear();
        self.mcp_header_rows.clear();
    }

    pub fn reset_approval(&mut self) {
        self.approval_feedback_open = false;
        self.approval_feedback.clear();
        self.approval_save_open = false;
        self.approval_save_scope = Some(WriteScope::Project);
    }

    pub fn reset_questions(&mut self) {
        self.question_picked.clear();
        self.question_text.clear();
    }

    pub fn settings_scope(&self) -> WriteScope {
        self.settings_scope.unwrap_or(WriteScope::User)
    }

    pub fn model_scope(&self) -> WriteScope {
        self.model_write_scope.unwrap_or(WriteScope::User)
    }

    pub fn approval_scope(&self) -> WriteScope {
        self.approval_save_scope.unwrap_or(WriteScope::Project)
    }

    pub fn advanced_http(&self) -> ProviderHttpVersion {
        self.advanced_conn_http
            .unwrap_or(ProviderHttpVersion::Inherit)
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    // Lifecycle & platform
    Bridge(BridgeEvent),
    SystemThemeChanged(theme::Mode),
    WindowResized(Size),
    WindowMoved(Point),
    WindowGeometry(Option<Size>, Option<Point>, bool),
    WindowFocused(bool),
    WindowCloseRequested(window::Id),
    FinishWindowClose,
    Tick(Instant),
    KeyPressed(keyboard::Key, keyboard::Modifiers),
    CycleTheme,
    SetTheme(ThemePreference),
    AdjustUiScale(f32),
    ResetUiScale,

    // Welcome & workspace management
    PickFolder,
    FolderPicked(Result<Option<PathBuf>, String>),
    ManualPathChanged(String),
    OpenManualPath,
    OpenFolder {
        cwd: String,
        resume_latest: bool,
    },
    SelectTab(TabId),
    CloseTab(TabId),
    ReopenTab(TabId),
    ToggleProjectCollapsed(TabId),
    SetRailTab(RailTab),
    SetJobFilter(Option<JobCategory>),
    OpenJobAgent {
        tab: TabId,
        index: usize,
    },
    ToggleLeftRail,
    ToggleContextRail,

    // Header & session lifecycle
    StartRename,
    RenameChanged(String),
    CommitRename,
    CancelRename,
    NewJob,
    ResumeSession(SessionId),
    ForkSession,
    ForkWorktree,
    TryAnotherModel,
    RefreshSessions,
    ExportSession(ExportFormat),
    ExportPathPicked {
        tab: TabId,
        session: Option<String>,
        format: ExportFormat,
        result: Result<Option<PathBuf>, String>,
    },
    DismissActionError,
    DismissIssue(TabId),
    DismissCompatBanner,
    DismissUpdateBanner,

    // Composer & turns
    DraftAction(text_editor::Action),
    SubmitPrompt,
    SubmitSteer,
    ToggleSteerMode,
    InterruptTurn,
    InterruptTab(TabId),
    HistoryStep(bool),
    PickAttachment,
    AttachmentPicked(Result<Option<PathBuf>, String>),
    AttachPath(TabId, PathBuf),
    FileDropped(PathBuf),
    PasteComposer,
    ComposerClipboardText(TabId, Option<String>),
    RemoveAttachedFile(usize),
    RemoveAttachedImage(usize),
    InsertMention(String),
    InsertSymbolMention {
        path: String,
        symbol: String,
    },
    InsertSlash(String),
    StepSuggestion(isize),
    AcceptSuggestion,
    AcceptOrSubmitSuggestion,
    DismissSuggestions,
    SetWorkMode(WorkMode),
    ToggleApprovalsPicker,
    SetApprovalPolicy(ApprovalPolicy),
    ToggleYolo(Option<bool>),
    ToggleSandbox,
    ToggleThinkingPicker,
    SetReasoningEffort(Option<String>),
    CycleShowReasoning,
    AcceptPlan(bool),
    ExitPlanMode,

    // Transcript & markdown
    TranscriptScrolled(TabId, scrollable::Viewport),
    JumpToLatest,
    Markdown(markdown::Interaction),
    CodeHighlighted(u64, Option<markdown::HighlightedLines>),
    CopyText(String, String),
    ToggleTool(u64),
    ToggleReasoning(u64),
    ToggleInlineRewind(u64),
    OpenDiff(String),
    OpenTaskRunForCall(String),
    UndoLastEdit,
    ForceRetryRestore,
    DismissRestoreConflict,
    RevealFile(String, bool),

    // Decision plates (Approvals / Questions / Step limit / Trust)
    ApproveOnce,
    ApproveSession,
    ApproveAlways(WriteScope),
    ApproveRedactAndSend,
    DenyApproval,
    ToggleApprovalFeedback,
    ApprovalFeedbackChanged(String),
    SubmitApprovalFeedback,
    ToggleApprovalSave,
    SetApprovalSaveScope(WriteScope),
    SelectQuestionOption(usize, usize),
    QuestionTextChanged(usize, String),
    SubmitQuestions(bool),
    ContinueStepLimit(bool),
    TrustProject(String),
    DeferProjectTrust,

    // Setup / Providers
    ToggleSetup(bool),
    DetectServers,
    AddDetectedServer {
        id: String,
        base_url: String,
        api: Option<String>,
        model: String,
    },
    ServiceKeyChanged(String, String),
    SaveServiceKey(String),
    StartSignIn(String),
    CancelSignIn,
    CustomUrlChanged(String),
    CustomKeyChanged(String),
    AddCustomServer,
    ToggleSetupAdvanced,
    ToggleSetupEnvironment,
    SelectAdvancedProvider(String),
    SetAdvancedHttpVersion(ProviderHttpVersion),
    ToggleAdvancedNoProxy(bool),
    SaveProviderConnection,
    OpenExternalUrl(String),

    // Context rail & modals
    ToggleContextDrawer,
    ToggleSkillsDrawer,
    ToggleMcpDrawer,
    HoverRailSpark(Option<usize>),
    HoverStatsSpark(Option<usize>),
    CompactContext,
    PruneContext(Option<Vec<usize>>),
    OpenModal(ModalKind),
    CloseModal,
    ModelSearchChanged(String),
    SetModelWriteScope(WriteScope),
    SelectModel {
        provider: String,
        model: String,
    },
    SaveModelRole {
        key: String,
        value: String,
        scope: WriteScope,
    },
    SaveModelBothRoles {
        value: String,
        scope: WriteScope,
    },
    ClearModelRole {
        key: String,
        scope: WriteScope,
    },
    ProbeToolCalling,
    PaletteQueryChanged(String),
    PaletteSubmit,
    RunPaletteAction(PaletteAction),
    CheckUpdates,
    SetEgressTab(EgressTab),
    RefreshEgress,
    ToggleOffline,
    SetSecretGuard(String),
    ToggleSecretGuardLocal(bool),
    RemoveSecretAllowlist(String),
    SetStatsTab(StatsTab),
    SetDiffMode(DiffViewMode),
    SelectDiffEdit(usize),
    JumpToDiffHunk(usize),
    MemoryFilterChanged(String),
    SetMemoryScopeFilter(MemoryScopeFilter),
    SetMemoryEditorTab(MemoryEditorTab),
    MemorySelect(usize),
    MemoryNew,
    MemoryFieldChanged(MemoryField, String),
    MemoryBodyAction(text_editor::Action),
    MemorySave,
    MemoryRequestDelete,
    MemoryCancelDelete,
    MemoryDelete {
        scope: String,
        name: String,
    },
    SetSettingsSection(SettingsSection),
    SettingsQueryChanged(String),
    SettingsScopeChanged(WriteScope),
    SettingsToggleBool {
        key: String,
        next: bool,
    },
    SettingsDraftChanged(String, String),
    SettingsSaveRow(String),
    SettingsSaveValue {
        key: String,
        value: String,
    },
    SettingsBrowse {
        key: String,
        path: String,
    },
    SettingsFolderPicked(TabId, String, Result<Option<PathBuf>, String>),
    SettingsListAdd(String),
    SettingsListRemove {
        key: String,
        item: String,
    },
    ToggleBundle {
        id: String,
        enable: bool,
    },
    ReloadConfig,
    RestartMcp(String),
    ToggleMcp {
        id: String,
        enable: bool,
    },
    McpLogin(String),
    McpLogout(String),
    CancelMcpLogin,
    ToggleMcpLog(String),
    ToggleMcpCaps(String),
    ToggleAddMcpForm,
    EditMcp(String),
    McpFormId(String),
    McpFormDesc(String),
    McpFormHttp(bool),
    McpFormCmd(String),
    McpFormArgs(String),
    McpFormCwd(String),
    McpFormSandbox(Option<bool>),
    McpFormUrl(String),
    McpBindingAdd(bool),
    McpBindingRemove(bool, usize),
    McpBindingKey(bool, usize, String),
    McpBindingCycleKind(bool, usize),
    McpBindingValue(bool, usize, String),
    McpBindingFormat(bool, usize, String),
    SaveCustomMcp,
    EnableHook {
        id: String,
        replace_payload: Option<bool>,
    },
    DisableHook(String),
    OpenHookSetup(String),
    HookSetupAddPreset(String),
    HookSetupSelectConn(usize),
    HookSetupRemoveConn,
    HookSetupToggleConnEnabled(bool),
    HookSetupFieldChanged(String, String),
    HookSetupSecretMode(String, HookSecretMode),
    HookSetupSecretValue(String, String),
    HookSetupToggleAdvanced,
    HookSetupSampleUrl(String),
    HookSetupCheck,
    HookSetupCancelCheck,
    HookSetupSave(Option<bool>),
    HookSetupBackToSettings,
    SelectTaskRun(usize),
    ToggleAgentStep(String),
    SelectProfile(String),
    SaveDefaultProfile(String),
    ToggleProfilePrompt(String),
    ToggleInstructionExpanded(String),
    SetDiagSeverity(DiagSeverityFilter),
    ToggleLspLog(String),
    RewindTo {
        back: u32,
        conversation: bool,
        files: bool,
        force: bool,
    },
    ImportCompat {
        kind: CompatKind,
        path: String,
        save: bool,
    },
    InitInstructions,
    RunDoctor,
    RefreshDiagnostics,
    // Net-diff PR review
    OpenDiffReview {
        scope: DiffScope,
        path: Option<String>,
    },
    SetDiffReviewScope(DiffScope),
    SelectDiffReviewFile(String),
    ToggleFileReviewed(String),
    RejectDiffHunk {
        path: String,
        hunk_id: String,
        expected_disk_hash: Option<u64>,
    },
    RequestRevertDiffFile(String),
    ConfirmRevertDiffFile {
        path: String,
        expected_disk_hash: Option<u64>,
    },
    CancelRevertDiffFile,
    StartReviewComment {
        path: String,
        line_label: String,
        snippet: String,
        editing_id: Option<u64>,
        initial: String,
    },
    ReviewCommentDraftChanged(String),
    SaveReviewComment,
    CancelReviewComment,
    DeleteReviewComment(u64),
    ClearReviewComments,
    SubmitReviewComments,
    // Guided Walkthrough (`/tour`)
    OpenTour {
        scope: DiffScope,
        regenerate: bool,
    },
    CancelTour,
    SelectTourStep(usize),
    StepTour(isize),
    OpenTourStepInDiff {
        file: String,
    },
    ToggleTourAsk,
    TourAskDraftChanged(String),
    SubmitTourAsk,
    Noop,
}
