//! Application messages, overlay states, and UI enums.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use iced::widget::text_editor;
use iced::{Size, keyboard, theme, window};
use quack_gui::TabId;
use quack_protocol::{
    ApprovalPolicy, CompatKind, ExportFormat, ProviderHttpVersion, SessionId, WorkMode, WriteScope,
};

use crate::bridge::BridgeEvent;
use crate::domain::SettingsSection;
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
    Diff { path: String },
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
    UndoLast,
    ToggleWorkMode,
    ToggleApprovalPolicy,
    ToggleYolo,
    ToggleSandbox,
    CycleTheme,
    CycleReasoning,
    ReloadConfig,
    ExportMarkdown,
    CopyLastReply,
    CopyLastCode,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    OpenFolder,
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
    pub advanced_conn_provider: String,
    pub advanced_conn_http: Option<ProviderHttpVersion>,
    pub advanced_conn_no_proxy: bool,

    // Model modal
    pub model_search: String,
    pub model_write_scope: Option<WriteScope>,

    // Command palette
    pub palette_query: String,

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
    pub mcp_id: String,
    pub mcp_desc: String,
    pub mcp_http: bool,
    pub mcp_cmd: String,
    pub mcp_args: String,
    pub mcp_url: String,
    pub expanded_mcp_logs: HashSet<String>,

    // Sub-agents modal master-detail selection
    pub tasks_selected: Option<usize>,

    // Transcript inline rewind & compat banner
    pub inline_rewind_item: Option<u64>,
    pub compat_banner_dismissed: bool,

    // Composer quick popover toggles
    pub approvals_picker_open: bool,
    pub thinking_picker_open: bool,
}

impl UiForms {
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
    WindowCloseRequested(window::Id),
    Tick(Instant),
    KeyPressed(keyboard::Key, keyboard::Modifiers),
    CycleTheme,
    SetTheme(ThemePreference),
    AdjustUiScale(f32),
    ResetUiScale,

    // Welcome & workspace management
    PickFolder,
    FolderPicked(Option<PathBuf>),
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
    DismissActionError,
    DismissIssue(TabId),
    DismissCompatBanner,

    // Composer & turns
    DraftAction(text_editor::Action),
    SubmitPrompt,
    InterruptTurn,
    InterruptTab(TabId),
    HistoryStep(bool),
    PickAttachment,
    AttachmentPicked(Option<PathBuf>),
    RemoveAttachedFile(usize),
    RemoveAttachedImage(usize),
    InsertMention(String),
    InsertSymbolMention {
        path: String,
        symbol: String,
    },
    InsertSlash(String),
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
    Markdown(markdown::Interaction),
    CodeHighlighted(u64, Option<markdown::HighlightedLines>),
    CopyText(String, String),
    ToggleTool(u64),
    ToggleReasoning(u64),
    ToggleInlineRewind(u64),
    OpenDiff(String),
    OpenTaskRunForCall(String),
    UndoLastEdit,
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
    SelectAdvancedProvider(String),
    SetAdvancedHttpVersion(ProviderHttpVersion),
    ToggleAdvancedNoProxy(bool),
    SaveProviderConnection,
    OpenExternalUrl(String),

    // Context rail & modals
    ToggleContextDrawer,
    ToggleSkillsDrawer,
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
    ClearModelRole {
        key: String,
        scope: WriteScope,
    },
    ProbeToolCalling,
    PaletteQueryChanged(String),
    RunPaletteAction(PaletteAction),
    SetEgressTab(EgressTab),
    ToggleOffline,
    SetSecretGuard(String),
    ToggleSecretGuardLocal(bool),
    RemoveSecretAllowlist(String),
    SetStatsTab(StatsTab),
    SetDiffMode(DiffViewMode),
    SelectDiffEdit(usize),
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
    ToggleAddMcpForm,
    McpFormId(String),
    McpFormDesc(String),
    McpFormHttp(bool),
    McpFormCmd(String),
    McpFormArgs(String),
    McpFormUrl(String),
    SaveCustomMcp,
    EnableHook {
        id: String,
        replace_payload: Option<bool>,
    },
    SelectTaskRun(usize),
    SelectProfile(String),
    RewindTo {
        back: u32,
        conversation: bool,
        files: bool,
    },
    ImportCompat {
        kind: CompatKind,
        path: String,
        save: bool,
    },
    InitInstructions,
    RunDoctor,
    RefreshDiagnostics,
    Noop,
}
