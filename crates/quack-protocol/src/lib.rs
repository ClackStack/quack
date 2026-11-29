//! Engine protocol: clients send [`Op`]s, the engine emits [`Event`]s.
//!
//! Modelled on codex's submission/event split (docs/plan/00-architecture.md#engine-protocol).
//! This crate has no async-runtime dependency so it can be used by ACP translation,
//! headless output and tests without pulling in tokio.

mod hooks;
mod ids;
pub mod image;
mod modes;
mod startup;

pub use hooks::*;
pub use ids::{CallId, CheckpointId, EventIndex, ModelId, ProviderId, SessionId, TurnId};
pub use image::Image;
pub use modes::{ApprovalPolicy, PermissionMode, WorkMode};
pub use startup::{LoadState, Subsystem};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A request from a client to the engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    UserTurn {
        items: Vec<InputItem>,
        #[serde(default)]
        overrides: TurnOverrides,
    },
    Interrupt,
    ApprovalResponse {
        call_id: CallId,
        decision: ApprovalDecision,
    },
    /// Answers to an `Event::Questions`, one per question in order. `stop_asking`: the
    /// user wants no more questions this turn.
    AnswerQuestions {
        call_id: CallId,
        answers: Vec<Answer>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stop_asking: bool,
    },
    /// Answers an `Event::StepLimitReached`: `proceed` runs the turn for another
    /// `agent.max_steps` model calls, anything else ends it there.
    ContinueTurn {
        turn: TurnId,
        proceed: bool,
    },
    SetModel {
        provider: ProviderId,
        model: ModelId,
    },
    /// Select a declared reasoning effort for the active model. `None` restores its
    /// configured default. Applies between turns, survives session resume, and is
    /// remembered for the next start.
    SetReasoningEffort {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        effort: Option<String>,
    },
    /// Ask for the model catalogue; answered with `Event::ModelCatalog`.
    ListModels,
    /// Ask which instruction files (AGENTS.md and the like) the model has; answered with
    /// `Event::Instructions`.
    ListInstructions,
    /// Ask for the installed profiles, each previewed for the current model; answered
    /// with `Event::Profiles`.
    ListProfiles,
    /// Use this profile for every model for the rest of the session; `auto` goes back to
    /// each model's own choice. Waits for a running turn.
    SetProfile {
        id: String,
    },
    /// Summarize older history now. `focus` says what the summary should keep.
    Compact {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        focus: Option<String>,
    },
    /// Revert the files changed by the last edit call. `force` also overwrites files that
    /// changed again since.
    Undo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        checkpoint: Option<CheckpointId>,
        #[serde(default)]
        force: bool,
    },
    /// Switch to a saved session (the current one stays saved).
    ResumeSession {
        id: SessionId,
    },
    /// Start a fresh session (the current one stays saved).
    NewSession,
    /// Ask for this project's saved sessions; answered with `Event::SessionList`.
    ListSessions,
    /// Ask what is using the context; answered with `Event::ContextReport`.
    GetContext,
    /// Ask for this session's usage so far; answered with `Event::Stats`.
    GetStats,
    /// Compatibility command: `plan`/`edit` changes work mode; other values change
    /// approvals without changing work mode. Prefer the typed operations below.
    SetPermissionMode {
        mode: PermissionMode,
    },
    SetWorkMode {
        mode: WorkMode,
    },
    SetApprovalPolicy {
        policy: ApprovalPolicy,
    },
    /// Run shell commands without the OS sandbox for the rest of the session (`off`), or
    /// go back to `[sandbox] mode`. Permission modes and approvals are unchanged. Refused
    /// when the system policy locks `sandbox.mode`.
    SetSandbox {
        off: bool,
    },
    /// Switch to Edit and carry out the plan, preserving approvals when `mode` is empty.
    /// When a `[model] planner` wrote it, or when `clear_context` is true, the planning
    /// transcript is replaced with one concise handoff brief.
    AcceptPlan {
        /// Empty preserves the current approval policy; legacy callers may choose one.
        #[serde(default)]
        mode: String,
        /// Replace the planning messages with a concise handoff brief even when no
        /// separate `[model] planner` is configured.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        clear_context: bool,
    },
    /// Run the environment checks; answered with `Event::DoctorReport`.
    RunDoctor,
    /// Ask for the MCP servers' state; answered with `Event::McpServers`.
    ListMcp,
    /// Stop and start an MCP server again.
    RestartMcp {
        id: String,
    },
    /// Start an OAuth 2.1 browser sign-in for a remote HTTP MCP server, or cancel a
    /// pending sign-in with `id = None`.
    McpLogin {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        id: Option<String>,
    },
    /// Revoke and delete saved OAuth credentials for a remote HTTP MCP server.
    McpLogout {
        id: String,
    },
    /// Enable a disabled MCP server (copying a defaults file or setting `enabled = true`
    /// and removing `[mcp] disabled` entries) and reload MCP connections.
    EnableMcp {
        id: String,
    },
    /// Disable an MCP server without deleting its config and reload MCP connections.
    DisableMcp {
        id: String,
    },
    /// Write a `mcp.d/<id>.toml` server in the user or project layer and reload MCP connections.
    AddMcp {
        id: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        bearer_env: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        bearer_token: Option<SecretText>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        scope: Option<WriteScope>,
    },
    /// Create or update `<scope>/mcp.d/<id>.toml`, unlist it from `[mcp] disabled`, and
    /// reload config.
    SaveMcpServer {
        id: String,
        scope: WriteScope,
        #[serde(default)]
        description: String,
        #[serde(default)]
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: String,
        #[serde(default)]
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        sandbox: Option<bool>,
        #[serde(default)]
        env: BTreeMap<String, McpSecretValue>,
        #[serde(default)]
        headers: BTreeMap<String, McpSecretValue>,
    },
    /// Ask for the language servers' state; answered with `Event::LspServers`.
    ListLsp,
    /// `/init`: a turn that writes AGENTS.md, merging other agents' instruction files
    /// into it when there are any.
    InitInstructions,
    /// Look for model servers on this machine (loopback ports only); answered with
    /// `Event::ServersDetected`.
    DetectServers,
    /// Write `providers.d/<id>.toml` to the user layer (unless a provider with this
    /// `base_url` exists), then switch to `model`. It becomes `model.default` when none is set.
    AddProvider {
        id: String,
        base_url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        api: Option<String>,
        model: String,
    },
    /// Ask for the hosted services in `providers.d` using API keys or subscriptions; answered with
    /// `Event::Services`.
    ListServices,
    /// Start a subscription sign-in, or cancel the pending sign-in with `id = None`.
    SignIn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        id: Option<String>,
    },
    /// Store a provider's API key: in the OS credential store when it is reachable,
    /// otherwise in a key file only this user can read. When its key is already read from
    /// the store, the entry is replaced and the provider file left alone
    /// (`Event::ProviderAdded` without a `path`); otherwise its provider file (copied to the
    /// user layer) is pointed at the new key. A session using the provider sends the new
    /// key from its next request. Answered with `Event::ProviderAdded` and then
    /// `Event::ModelCatalog` for that provider alone.
    SetProviderKey {
        id: String,
        key: SecretText,
    },
    /// Add any OpenAI-compatible server by its URL, with its key (if any) in the OS
    /// credential store, or in a key file when there is no Secret Service. Answered like
    /// `SetProviderKey`.
    AddServer {
        base_url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        key: Option<SecretText>,
    },
    /// Read provider connection settings from disk without contacting the providers.
    ListProviderConnections,
    /// Update the supplied settings and reload the configuration.
    SaveProviderConnection {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        http_version: Option<ProviderHttpVersion>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        no_proxy: Option<bool>,
    },
    /// Ask for the memory notes; answered with `Event::MemoryNotes`.
    ListMemory,
    /// Create or update a memory note and reconcile `MEMORY.md`; answered with
    /// `Event::MemoryNotes`. `scope` is `global` or `project`; `kind` is one of
    /// `user`, `project`, `feedback`, `reference`. When `previous_scope` and
    /// `previous_name` name a different existing note, that old note is removed after
    /// writing the replacement so renames and scope moves keep one note.
    SaveMemory {
        scope: String,
        name: String,
        description: String,
        kind: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        previous_scope: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        previous_name: Option<String>,
    },
    /// Delete a memory note. `scope` is `global` or `project`.
    DeleteMemory {
        scope: String,
        name: String,
    },
    SetTitle {
        title: String,
    },
    /// Write a setting to a layer's `config.toml`. `value` is TOML, falling back to a string.
    SaveSetting {
        key: String,
        value: String,
        scope: WriteScope,
    },
    /// Continue in a new session that starts as a copy of this one (`/fork`); the original
    /// stays as it is, to resume later.
    ForkSession,
    /// Create a git worktree (`.quack/worktrees/<name>` on branch `quack/<name>`) and fork
    /// the session into it (`/fork --worktree [name]`).
    ForkWorktree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        name: Option<String>,
    },
    /// Write the transcript to a file (`/export`): `path` relative to the session's folder,
    /// or a name made from the title. Answered with a `Notice` naming the file.
    Export {
        format: ExportFormat,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        path: Option<String>,
    },
    /// Ask for the messages the conversation can go back to; answered with
    /// `Event::RewindPoints`.
    ListRewindPoints,
    /// Go back to before the user message `back` messages from the end (1 = the last one).
    /// `conversation` drops it and everything after; `files` puts back the files changed
    /// since by write and edit calls (`force`: also files changed again since).
    Rewind {
        back: u32,
        conversation: bool,
        files: bool,
        #[serde(default)]
        force: bool,
    },
    /// Read the config files again and rebuild the session around them, keeping the
    /// conversation and the model in use. Waits for a running turn.
    ReloadConfig,
    /// Record a decision about this workspace's `.quack/` (`trusted`,
    /// `settings-only` or `ignored`), then reload.
    TrustProject {
        decision: String,
    },
    /// Enable a folder reported by `CompatFolders`, optionally saving the setting.
    ImportCompat {
        kind: CompatKind,
        path: String,
        save: bool,
    },
    /// Enable a hook and reload, or ask how to handle an existing payload.
    EnableHook {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace_payload: Option<bool>,
    },
    /// Inspect a hook without resolving credentials or running its command.
    InspectHookSetup {
        id: String,
        request: u64,
    },
    SaveHookSetup {
        id: String,
        request: u64,
        revision: String,
        connections: Vec<HookConnectionDraft>,
        /// None keeps the current enabled state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        enable: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        replace_payload: Option<bool>,
    },
    CheckHookSetup {
        id: String,
        request: u64,
        revision: String,
        connection: HookConnectionDraft,
        url: String,
    },
    CancelHookCheck {
        request: u64,
    },
    /// Look for a newer release at the configured `updates.url` now; answered with
    /// `Event::UpdateCheckResult`.
    CheckUpdates,
    /// Ask for the session's outbound HTTP / egress boundary ledger; answered with
    /// `Event::EgressLedger`.
    ListEgress,
    /// Run epoch pruning now (`indices = None`), or manually collapse selected tool-result
    /// history entries (`indices = Some(...)`).
    PruneContext {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        indices: Option<Vec<usize>>,
    },
    /// Explicitly run an on-demand tool-calling diagnostic probe on the active model;
    /// answered with `Event::ToolProbeResult`.
    ProbeToolCalling,
    /// Ask for per-file diagnostics collected by active language servers; answered with
    /// `Event::LspDiagnostics`.
    ListLspDiagnostics {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        server_id: Option<String>,
    },
    Shutdown,
}

/// A notification from the engine to its clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    HookSetup {
        request: u64,
        info: Box<HookSetupInfo>,
    },
    HookSetupSaved {
        request: u64,
        info: HookSetupInfo,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        note: Option<String>,
    },
    HookSetupPending {
        request: u64,
    },
    HookSetupFailed {
        request: u64,
        message: String,
    },
    HookCheckResult {
        request: u64,
        status: String,
        message: String,
    },
    // lifecycle
    StartupProgress {
        subsystem: Subsystem,
        state: LoadState,
    },
    StartupComplete,
    SessionConfigured {
        /// Boxed: `SessionInfo` is large, and every event clone would copy it.
        session: Box<SessionInfo>,
    },
    /// The session's title changed: taken from the first prompt, set with `SetTitle`, or
    /// none for a new session.
    SessionTitle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        title: Option<String>,
    },
    /// Every configured provider with its models (declared and discovered).
    ModelCatalog {
        providers: Vec<ProviderModels>,
        /// `<provider>/<model>` in use, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        current: Option<String>,
    },
    /// The instruction files in the system prompt, then those attached to tool results
    /// so far.
    Instructions {
        files: Vec<InstructionFile>,
    },
    /// Custom slash commands found at startup.
    Commands {
        commands: Vec<CommandInfo>,
    },
    /// Prompts of the ready MCP servers, run as `/<server>:<prompt> args`. Sent again
    /// whenever the list changes (a server connects, stops or re-lists).
    McpPrompts {
        prompts: Vec<CommandInfo>,
    },
    /// The installed profiles, previewed for the current model.
    Profiles {
        /// The profile in use.
        active: String,
        /// Set with `/profiles <id>` or `[model] profile`, rather than chosen per model.
        forced: bool,
        profiles: Vec<ProfileInfo>,
    },
    /// A saved session was loaded; `items` is its transcript for display.
    SessionResumed {
        /// Boxed: both fields are large, and every event clone would copy them.
        session: Box<SessionInfo>,
        items: Box<[ReplayItem]>,
    },
    /// A saved session was asked for but could not be loaded; `reason` is the sentence
    /// to show. The session itself still starts, empty.
    SessionResumeFailed {
        reason: String,
    },
    /// This project's saved sessions, most recent first.
    SessionList {
        sessions: Vec<SessionSummary>,
    },
    /// A setting was written to `path`; `note` says if something still overrides it.
    SettingSaved {
        key: String,
        value: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        note: Option<String>,
    },
    /// Enabling this hook needs a choice about the existing payload.
    HookPayloadChoice {
        id: String,
        path: String,
    },
    /// A hook was enabled and loaded into the engine.
    HookEnabled {
        id: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// An MCP server was enabled (`mcp.d/` updated or unlisted from `[mcp] disabled`).
    McpEnabled {
        id: String,
        path: String,
    },
    /// An MCP server file (`<layer>/mcp.d/<id>.toml`) was written and queued for reload.
    McpServerSaved {
        id: String,
        path: String,
    },
    ShutdownComplete,
    /// The config files were read again; startup progress follows, then `StartupComplete`.
    ConfigReloaded,
    /// The workspace has a `.quack/` that needs a trust decision (`Op::TrustProject`).
    /// `summary` says what it holds; `changed` when it was trusted before and changed since.
    ProjectTrust {
        path: String,
        summary: String,
        changed: bool,
    },
    /// Other agents' folders that have not been loaded or configured yet.
    CompatFolders {
        folders: Vec<CompatFolder>,
    },
    // turn
    TurnStarted {
        turn: TurnId,
    },
    TurnQueued {
        waiting_for: String,
    },
    AssistantDelta {
        text: String,
    },
    ReasoningDelta {
        text: String,
    },
    /// Replaces the text streamed so far in this step, e.g. after tool calls printed as
    /// text were turned into real calls.
    AssistantRewrite {
        text: String,
    },
    ToolCallBegin {
        call: ToolCallInfo,
    },
    ToolCallOutputDelta {
        call_id: CallId,
        chunk: String,
    },
    ToolCallEnd {
        call_id: CallId,
        result: ToolResultSummary,
    },
    ApprovalRequest {
        call_id: CallId,
        request: ApprovalRequest,
        /// The allow rules "always allow" would save (`shell:cargo test`); empty when no
        /// rule can allow this call, so only "allow for this session" is offered.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        always: Vec<String>,
    },
    /// The model asks the user (`ask_user`); answered with `Op::AnswerQuestions`.
    Questions {
        call_id: CallId,
        questions: Vec<Question>,
    },
    /// The turn reached `agent.max_steps` model calls and paused; answered with
    /// `Op::ContinueTurn`, or by interrupting. Sub-agents never send this: they stop at
    /// their own limits and report back to the model that called them.
    StepLimitReached {
        turn: TurnId,
        /// The limit reached; continuing grants as many model calls again.
        limit: u32,
    },
    /// The model explicitly submitted a plan for review. Precedes `TurnComplete` for
    /// this turn; checklist progress alone (`Plan`) does not signal a submission.
    PlanSubmitted {
        turn: TurnId,
    },
    TurnComplete {
        turn: TurnId,
        usage: Usage,
    },
    TurnAborted {
        turn: TurnId,
        reason: String,
    },
    // context
    ContextUpdate {
        used: u32,
        budget: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        window: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        cache_hit_tokens: Option<u32>,
        /// Session-wide prompt cache hit percentage (`cached / prompt`, 0..=100), when any
        /// request in this session has reported cached prompt tokens.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        cache_hit_percent: Option<u8>,
        /// Above this the next request is pruned, then compacted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        threshold: Option<u32>,
    },
    ContextPruned {
        report: PruneReport,
    },
    /// Timing of one model call: time to the first token, and generation speed after it.
    Speed {
        ttft_ms: u32,
        /// Output tokens per second; `None` when the reply was too short to measure.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        tokens_per_sec: Option<f32>,
    },
    /// A summary is being written; `reason` says why (e.g. `/compact`, the threshold).
    Compacting {
        reason: String,
    },
    /// What is using the context, segment by segment.
    ContextReport {
        report: Box<ContextReport>,
    },
    /// This session's usage: tokens, cost, timings, tools.
    Stats {
        report: Box<StatsReport>,
    },
    MemoryNotes {
        notes: Vec<MemoryNote>,
        /// How full the memory index is, as a percentage of `memory.index_max_tokens`.
        #[serde(default)]
        index_fill: u32,
    },
    DoctorReport {
        checks: Vec<DoctorCheck>,
    },
    McpServers {
        servers: Vec<McpServerInfo>,
    },
    McpChanged {
        id: String,
        message: String,
    },
    LspServers {
        servers: Vec<LspServerInfo>,
    },
    ServersDetected {
        servers: Vec<DetectedServer>,
    },
    /// The hosted services setup offers, grouped as they should be listed.
    Services {
        services: Vec<ServiceInfo>,
    },
    /// A browser sign-in address, followed by a result when it completes.
    SignInUrl {
        id: String,
        url: String,
    },
    SignInResult {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        error: Option<String>,
    },
    /// A provider file was written (`path`), or an existing one reused (`path` is `None`).
    /// `note` says why the key is not in the OS credential store, when it is not.
    ProviderAdded {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    ProviderConnections {
        connections: Vec<ProviderConnection>,
    },
    ProviderConnectionSaved {
        connection: ProviderConnection,
        path: String,
    },
    /// Skills the model can load, and the user can run as `/<name> [args]`.
    Skills {
        skills: Vec<SkillInfo>,
    },
    /// Skills loaded into this session so far (via the `skill` tool or `/<skill>`),
    /// in load order. Empty when none are loaded or after starting a new session.
    LoadedSkills {
        skills: Vec<String>,
    },
    /// User messages `/rewind` can go back to, most recent first.
    RewindPoints {
        points: Vec<RewindPoint>,
    },
    /// The conversation went back to before a user message (`text`, so a client can offer
    /// it for editing). Files are reported by `FilesRestored`.
    Rewound {
        back: u32,
        text: String,
    },
    /// Files put back by `/undo`; `conflicts` changed since and were left alone.
    FilesRestored {
        restored: Vec<String>,
        conflicts: Vec<String>,
    },
    /// The session's permission mode, e.g. `ask` or `plan`.
    PermissionMode {
        mode: PermissionMode,
    },
    /// Authoritative state of both controls; clients need not remember a previous mode.
    ModeChanged {
        work_mode: WorkMode,
        approvals: ApprovalPolicy,
    },
    /// Whether the user turned the sandbox off for this session (`Op::SetSandbox`).
    Sandbox {
        off: bool,
    },
    Compacted {
        summary_tokens: u32,
        /// History messages the summary replaced.
        #[serde(default)]
        replaced: u32,
    },
    /// A hook ran (docs/plan/11-security.md#hooks) on event `on`. `outcome` is `ok`, `context` (it
    /// added context for the model), `allowed`, `denied`, `asked`, `updated` (it changed a
    /// tool call's arguments) or `failed`.
    HookRan {
        id: String,
        /// The hook's event, e.g. `user_prompt`.
        on: String,
        outcome: HookOutcome,
        ms: u64,
        /// What the hook said, or why it failed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        message: Option<String>,
        /// Estimated tokens of context it added.
        #[serde(default)]
        context_tokens: u32,
    },
    // sub-agents and the plan
    /// A sub-agent (`agents.d`) started for the `task` call `call_id`. `id` names this run,
    /// e.g. `explore-2`; `agent` is the agent's id.
    AgentStarted {
        id: String,
        agent: String,
        description: String,
        call_id: CallId,
        /// `<provider>/<model>` it runs on.
        model: String,
    },
    /// An event of a sub-agent's own turn, for clients to show apart from the conversation.
    /// Its approval requests are sent unwrapped instead, so every client answers them.
    Agent {
        id: String,
        inner: Box<Event>,
    },
    AgentFinished {
        id: String,
        ok: bool,
        /// e.g. `12 steps · 34.5k tokens`.
        summary: String,
    },
    /// The plan (`todo`) changed: one `[x]`, `[~]` or `[ ]` line per item; empty when cleared.
    Plan {
        checklist: String,
    },
    /// Errors and warnings the language servers report, sent when the totals change
    /// (the status bar's `✗1 ⚠3`).
    Diagnostics {
        errors: u32,
        warnings: u32,
    },
    // diagnostics
    /// Something worth knowing that is not a problem, e.g. an offer.
    Notice {
        message: String,
    },
    /// The opt-in version check (`updates.check`) found a later release.
    UpdateAvailable {
        current: String,
        latest: String,
    },
    /// Result of an explicit [`Op::CheckUpdates`] release check.
    UpdateCheckResult {
        current: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        latest: Option<String>,
        update_available: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        error: Option<String>,
    },
    Warning {
        message: String,
    },
    Error {
        error: EngineError,
    },
    /// Current session egress ledger snapshot, answering [`Op::ListEgress`].
    EgressLedger {
        entries: Vec<EgressEntry>,
        stats: EgressStats,
    },
    /// Incremental live outbound/blocked request recorded during the session.
    EgressRecorded {
        entry: EgressEntry,
    },
    /// On-demand tool-calling probe result, answering [`Op::ProbeToolCalling`].
    ToolProbeResult {
        report: ToolProbeReport,
    },
    /// A git worktree session was created via [`Op::ForkWorktree`].
    WorktreeCreated {
        path: String,
        branch: String,
        session_id: SessionId,
    },
    /// Per-file LSP diagnostics snapshot, answering [`Op::ListLspDiagnostics`].
    LspDiagnostics {
        items: Vec<LspDiagnosticItem>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputItem {
    Text {
        text: String,
    },
    /// An image file to send with the turn; the engine probes and encodes it, and
    /// the turn warns instead when the model has no vision.
    Image {
        path: String,
    },
    File {
        path: String,
    },
}

impl InputItem {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// Per-turn overrides of session settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TurnOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    #[default]
    Markdown,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WriteScope {
    Session,
    Project,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CompatKind {
    Skills,
    Commands,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CompatFolder {
    pub kind: CompatKind,
    pub path: String,
    pub scope: WriteScope,
    pub can_save: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum ApprovalDecision {
    AllowOnce,
    AllowSession,
    AlwaysAllow { scope: WriteScope },
    RedactAndSend,
    Deny,
    DenyWithFeedback { feedback: String },
}

/// A question from the model to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Question {
    /// A word or two naming the topic, e.g. `Storage`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub header: String,
    pub question: String,
    /// Choices; empty means a free-text answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
    /// The option the model recommends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub recommended: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct QuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub description: Option<String>,
}

/// The user's answer to one [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    /// An option, by index.
    Picked {
        index: usize,
    },
    Text {
        text: String,
    },
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalRequest {
    Shell {
        command: String,
        cwd: String,
        /// The sandbox is on, but this command would run outside it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outside_sandbox: bool,
    },
    Edit {
        path: String,
        diff: String,
    },
    Tool {
        name: String,
        arguments: String,
    },
    EgressSecrets {
        provider: String,
        host: String,
        findings: Vec<SecretFinding>,
    },
}

/// Masked credential or high-entropy match flagged before outbound transmission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretFinding {
    pub id: String,
    /// Detector family / rule id (e.g. `aws_access_key_id`, `active_credential`).
    pub kind: String,
    /// Scanner source label (`user_prompt`, `history:user`, or `tool:shell`).
    pub location: String,
    /// Masked preview (`sk-live-••••9f2a`), never the plaintext secret.
    pub preview: String,
    /// SHA-256 fingerprint for allowlisting.
    pub fingerprint: String,
    /// One-based line in the scanned text, not necessarily a source-file line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub context: Option<SecretFindingContext>,
}

/// Human-readable context derived from detector and source metadata, not the matched text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretFindingContext {
    pub label: String,
    pub source: String,
    pub impact: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolCallInfo {
    pub call_id: CallId,
    pub name: String,
    /// One-line description for the transcript, e.g. `edit src/main.rs`.
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolResultSummary {
    pub ok: bool,
    pub summary: String,
    /// Full diff or output for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub detail: Option<String>,
}

/// A custom slash command (`commands/<name>.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CommandInfo {
    /// Without the slash, e.g. `review` or `test:flaky`.
    pub name: String,
    pub description: String,
    /// What to type after the name, e.g. `[focus]`.
    pub args: String,
    /// The layer it came from.
    pub source: String,
    pub path: String,
}

/// One instruction file the model has seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InstructionFile {
    /// The path as shown to the model, relative to the workspace when inside it.
    pub source: String,
    /// In the system prompt (`false`: attached to a tool result when the model first
    /// worked in its folder).
    pub in_prompt: bool,
    /// Estimated tokens.
    pub tokens: u32,
    pub text: String,
}

/// A profile as it would shape the current model's session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProfileInfo {
    pub id: String,
    pub description: String,
    /// Where its prompt and tool shapes come from.
    pub source: String,
    /// `auto` would pick it for the current model.
    pub matches: bool,
    pub edit_format: String,
    /// The tool names the model would see.
    pub tools: Vec<String>,
    /// The rendered system prompt, or why it does not render.
    pub system: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderModels {
    pub id: String,
    /// False when the provider cannot be used right now (missing key, unreachable).
    pub available: bool,
    /// Why it is unavailable, or a short status.
    pub note: String,
    pub models: Vec<ModelInfo>,
    /// From the defaults bundle and not changed by the user: when unavailable it is an
    /// offer (a key not set, a server not running), not a problem.
    #[serde(default)]
    pub bundled: bool,
    /// Where its key is read from, when it takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub key: Option<KeySource>,
}

/// HTTP negotiation override for one provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum ProviderHttpVersion {
    Inherit,
    Http1Only,
    Negotiate,
}

/// Provider connection settings that can be shown without resolving any secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderConnection {
    pub id: String,
    pub http_version: ProviderHttpVersion,
    pub no_proxy: bool,
    pub inherited_http1_only: bool,
}

/// A language server from `lsp.d/` and its state (one per project folder it serves).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LspServerInfo {
    pub id: String,
    /// The command line.
    pub command: String,
    pub extensions: Vec<String>,
    /// `not installed`, `idle`, `starting`, `ready`, `indexing`, `failed` or `exited`.
    pub state: LspServerState,
    /// The program's path, what it is working on, or why it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The project folder it serves, relative to the workspace.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub root: String,
    pub errors: u32,
    pub warnings: u32,
    /// Last stderr lines.
    pub log: Vec<String>,
}

/// An MCP server from `mcp.d/` and its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct McpServerInfo {
    pub id: String,
    /// `stdio` or `http`.
    pub transport: String,
    /// The command line or the URL.
    pub target: String,
    pub description: String,
    /// `starting`, `ready`, `failed` or `stopped`.
    pub state: McpServerState,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub tools: Vec<String>,
    /// Prompts the user can run as `/<server>:<prompt>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts: Vec<String>,
    /// Resource URIs and URI templates the model can read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<String>,
    /// Whether its tools are behind `tool_search` to save context.
    pub deferred: bool,
    /// Estimated tokens of its tool definitions.
    pub tool_tokens: u32,
    /// Last stderr lines.
    pub log: Vec<String>,
}

/// Credential/value binding used when saving an `mcp.d/<id>.toml` server entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpSecretValue {
    Plain {
        value: SecretText,
    },
    Env {
        env: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        format: Option<String>,
    },
    Keyring {
        keyring: String,
    },
}

/// The state of a language server, as `/lsp` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum LspServerState {
    #[serde(rename = "not installed")]
    NotInstalled,
    #[serde(rename = "idle")]
    Idle,
    #[serde(rename = "starting")]
    Starting,
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "indexing")]
    Indexing,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "exited")]
    Exited,
}

impl LspServerState {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "not installed",
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Indexing => "indexing",
            Self::Failed => "failed",
            Self::Exited => "exited",
        }
    }
}

impl std::str::FromStr for LspServerState {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "not installed" => Ok(Self::NotInstalled),
            "idle" => Ok(Self::Idle),
            "starting" => Ok(Self::Starting),
            "ready" => Ok(Self::Ready),
            "indexing" => Ok(Self::Indexing),
            "failed" => Ok(Self::Failed),
            "exited" => Ok(Self::Exited),
            _ => Err(()),
        }
    }
}

impl std::fmt::Display for LspServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// The state of an MCP server, as `/mcp` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum McpServerState {
    Starting,
    Ready,
    Failed,
    Stopped,
}

impl McpServerState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

impl std::fmt::Display for McpServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// A model server found on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DetectedServer {
    /// Suggested provider id, e.g. `ollama`.
    pub id: String,
    /// Human name, e.g. `Ollama`.
    pub name: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub api: Option<String>,
    /// What this engine needs for tool calls, e.g. a server flag. May be empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub models: Vec<ModelInfo>,
    /// The configured provider that already points here, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub configured: Option<String>,
}

/// A hosted service from `providers.d` using an API key or subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ServiceInfo {
    /// Uses browser sign-in instead of an API key.
    #[serde(default)]
    pub subscription: bool,
    pub id: String,
    pub name: String,
    /// Heading it is listed under.
    pub group: String,
    pub base_url: String,
    /// The variable its key is read from, when it is read from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub env: Option<String>,
    /// Its key is configured, or its saved sign-in allows plan usage.
    pub ready: bool,
    /// Where its key is read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub key: Option<KeySource>,
}

/// Where a provider's `api_key` is read from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "from", rename_all = "kebab-case")]
pub enum KeySource {
    /// The OS credential store, under this name.
    Keyring {
        name: String,
    },
    Env {
        var: String,
    },
    File {
        path: String,
    },
    /// The output of a command.
    Cmd,
    /// The value written in the provider file.
    Value,
}

/// Text the user typed that must not be shown: serialized as is, but `Debug` hides it, so
/// it never reaches a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(transparent)]
pub struct SecretText(pub String);

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretText(…)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub context_window: Option<u32>,
    /// For showing, e.g. `$0.30 in · $1.20 out per 1M tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub price: Option<String>,
    /// Selectable thinking levels from the provider file's `reasoning.efforts`, in picker
    /// order. Empty means the model declares none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_efforts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SessionSummary {
    pub id: SessionId,
    pub title: String,
    pub model: String,
    pub turns: u32,
    /// Human age of the last update, e.g. `3h ago`.
    pub age: String,
    /// Start date, `YYYY-MM-DD`.
    pub started: String,
    /// The session this client is in.
    pub current: bool,
}

/// A user message the conversation can go back to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RewindPoint {
    /// 1 for the last user message, 2 for the one before, and so on.
    pub back: u32,
    pub text: String,
    /// Files changed by write and edit calls since this message, workspace-relative.
    pub files: Vec<String>,
}

/// A transcript entry of a resumed session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReplayItem {
    User {
        text: String,
    },
    Assistant {
        text: String,
    },
    Tool {
        summary: String,
        ok: bool,
        result: String,
        /// The full diff or output, for a collapsible card in the desktop client.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        detail: Option<String>,
    },
    /// Thinking streamed before an assistant reply, replayed collapsed.
    Reasoning {
        text: String,
    },
    /// Earlier history was summarized here.
    Compacted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub cached_prompt_tokens: Option<u32>,
    /// Prompt tokens written to the server's cache, for servers that bill writes apart
    /// (Anthropic, OpenAI). Part of `prompt_tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub cache_write_tokens: Option<u32>,
    /// Output tokens spent on reasoning/thinking, where the server reports them apart.
    /// Part of `completion_tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub reasoning_tokens: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContextReport {
    /// `<provider>/<model>`.
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub budget: Option<u32>,
    /// Requests estimated above this get pruned, then compacted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub threshold: Option<u32>,
    /// Estimated prompt tokens of the next request.
    pub used: u32,
    /// `[context] cache_strategy`.
    pub strategy: String,
    pub segments: Vec<ContextSegment>,
    /// Optional per-message / tool-output breakdown for interactive inspection and trim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tail_items: Vec<ContextItem>,
    /// Caveats, e.g. that the history is in use by a running turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub note: Option<String>,
}

/// Which cache region a context segment or message belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ContextZone {
    CachedPrefix,
    SessionContext,
    UncachedTail,
}

/// One inspectable / individually prunable message in the conversation tail.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContextItem {
    /// Index in the live session history.
    pub index: usize,
    /// `user`, `assistant`, `tool`, or `summary`.
    pub role: String,
    /// Short preview or tool summary.
    pub label: String,
    pub tokens: u32,
    pub pruned: bool,
    pub cached: bool,
    pub prunable: bool,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// Usage of one session. Token totals include earlier runs of a resumed session; timings
/// and tool counts cover only the time since it was opened (`resumed`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StatsReport {
    /// The current `<provider>/<model>`.
    pub model: String,
    pub turns: u32,
    /// Model calls; a turn makes one per step.
    pub requests: u32,
    /// Requests whose server reported no usage, so their tokens are not counted.
    #[serde(default)]
    pub unreported: u32,
    /// Prompt tokens summed over requests: what was billed, not the context size.
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// Prompt tokens the server served from its cache.
    pub cached_tokens: u64,
    /// Prompt tokens written to the server's cache, where reported.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub cache_write_tokens: u64,
    /// Output tokens spent on reasoning/thinking, where reported.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub reasoning_tokens: u64,
    /// Requests that said how much was cached; zero when the server never does.
    #[serde(default)]
    pub cache_reported: u32,
    /// US dollars, from the `cost` of the models used. `None` when none had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub cost: Option<f64>,
    /// Requests to models without a `cost`, left out of `cost`.
    #[serde(default)]
    pub unpriced: u32,
    /// Time to first token, median and slowest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub ttft_ms: Option<(u32, u32)>,
    /// Median generation speed, tokens per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub tokens_per_sec: Option<f32>,
    /// Since the session was opened: in the session, waiting for the model, running tools,
    /// and waiting for the user to approve.
    pub open_ms: u64,
    pub model_ms: u64,
    pub tools_ms: u64,
    pub approval_ms: u64,
    /// Busiest first.
    pub tools: Vec<ToolStat>,
    pub compactions: u32,
    /// Tool results replaced by a placeholder to save room.
    pub pruned: u32,
    /// A saved session that was resumed: timings start at the resume.
    #[serde(default)]
    pub resumed: bool,
    /// The sampling settings the current model's requests carry (`temperature`, `top_p`,
    /// ...), from its model entry and profile. Empty: the server's defaults apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sampling: Vec<(String, f64)>,
    /// Each request, oldest first; at most the last [`StatsReport::HISTORY`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<RequestStat>,
}

impl StatsReport {
    /// How many requests `history` keeps.
    pub const HISTORY: usize = 200;
}

/// One model call, for the charts in `/stats`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RequestStat {
    pub prompt: u32,
    pub cached: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub cache_write: u32,
    pub completion: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub reasoning: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub cost: Option<f64>,
    /// Absent for requests from before a resume, and for replies too short to time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub ttft_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub tokens_per_sec: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolStat {
    pub name: String,
    pub calls: u32,
    pub failed: u32,
    pub ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// Where it was found, e.g. `user` or `project (.agents/skills)`.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DoctorCheck {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Info,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MemoryNote {
    /// `global` or `project`.
    pub scope: String,
    pub name: String,
    pub description: String,
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContextSegment {
    pub name: String,
    pub tokens: u32,
    /// One line, e.g. `12 messages, 3 pruned`.
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub zone: Option<ContextZone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prunable_indices: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum EgressKind {
    Inference,
    Models,
    McpHttp,
    Auth,
    Fetch,
    BlockedRedirect,
    BlockedEgress,
}

/// One recorded outbound or blocked network transaction in this session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EgressEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub kind: EgressKind,
    pub host: String,
    pub path: String,
    pub protocol: String,
    pub local: bool,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub status: Option<u16>,
    pub redactions: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EgressStats {
    pub total_requests: u64,
    pub total_bytes_sent: u64,
    pub total_bytes_received: u64,
    pub local_requests: u64,
    pub remote_requests: u64,
    pub blocked_count: u64,
    pub redacted_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolProbeCase {
    pub name: String,
    pub passed: bool,
    pub latency_ms: u64,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolProbeReport {
    pub model: String,
    pub configured_mode: String,
    pub recommended_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub recommended_text_format: Option<String>,
    pub cases: Vec<ToolProbeCase>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LspDiagnosticItem {
    pub server: String,
    pub path: String,
    /// 1-based line number for display.
    pub line: u32,
    /// 1-based column number for display.
    pub column: u32,
    /// `error`, `warning`, `info`, or `hint`.
    pub severity: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PruneReport {
    pub removed_tokens: u32,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SessionInfo {
    pub id: SessionId,
    pub cwd: String,
    /// `<provider-id>/<model-id>`, if a model is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub model: Option<String>,
    pub profile: String,
    /// Effective effort, when the model has an explicit default or session selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Supported levels for the active model, in picker order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_efforts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EngineError {
    pub kind: EngineErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum EngineErrorKind {
    Config,
    Provider,
    Tool,
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_and_events_round_trip_through_json() {
        let op = Op::UserTurn {
            items: vec![InputItem::text("hi")],
            overrides: TurnOverrides::default(),
        };
        let json = serde_json::to_string(&op).unwrap_or_default();
        assert_eq!(
            json,
            r#"{"op":"user_turn","items":[{"type":"text","text":"hi"}],"overrides":{}}"#
        );
        assert_eq!(serde_json::from_str::<Op>(&json).ok(), Some(op));

        let ev = Event::StartupProgress {
            subsystem: Subsystem::Config,
            state: LoadState::Ready {
                detail: "3 layers".into(),
            },
        };
        let json = serde_json::to_string(&ev).unwrap_or_default();
        assert_eq!(serde_json::from_str::<Event>(&json).ok(), Some(ev));
    }

    #[test]
    fn secret_finding_context_is_optional_on_the_wire() {
        let legacy = serde_json::json!({
            "id": "sec-1",
            "kind": "active_credential",
            "location": "user_prompt",
            "preview": "••••••••",
            "fingerprint": "sha256:test",
        });
        let mut finding: SecretFinding =
            serde_json::from_value(legacy.clone()).expect("old finding");
        assert!(finding.context.is_none());
        assert_eq!(serde_json::to_value(&finding).expect("finding"), legacy);

        finding.context = Some(SecretFindingContext {
            label: "Configured credential".into(),
            source: "Prompt text".into(),
            impact: "This exactly matches a configured credential.".into(),
        });
        let enriched = serde_json::to_value(&finding).expect("enriched finding");
        assert_eq!(enriched["context"]["source"], "Prompt text");
        assert_eq!(
            serde_json::from_value::<SecretFinding>(enriched).expect("new finding"),
            finding
        );
    }

    /// The wire shapes the exported TypeScript (crates/quack-gui/ui/src/lib/protocol.ts)
    /// describes: tags as literal fields, transparent string ids, skipped fields absent.
    #[cfg(feature = "ts")]
    #[test]
    fn wire_shapes_agree_with_the_typescript_types() {
        fn wire_json<T: Serialize>(v: &T) -> String {
            serde_json::to_string(v).expect("protocol values always serialize")
        }

        let op = Op::UserTurn {
            items: vec![InputItem::text("hi")],
            overrides: TurnOverrides::default(),
        };
        assert_eq!(
            wire_json(&op),
            r#"{"op":"user_turn","items":[{"type":"text","text":"hi"}],"overrides":{}}"#
        );

        let op = Op::ApprovalResponse {
            call_id: CallId::from("c1"),
            decision: ApprovalDecision::AllowOnce,
        };
        // ApprovalDecision is itself internally tagged, so it nests as an object.
        assert_eq!(
            wire_json(&op),
            r#"{"op":"approval_response","call_id":"c1","decision":{"decision":"allow_once"}}"#
        );

        let op = Op::ApprovalResponse {
            call_id: CallId::from("c1"),
            decision: ApprovalDecision::DenyWithFeedback {
                feedback: "not yet".into(),
            },
        };
        assert_eq!(
            wire_json(&op),
            r#"{"op":"approval_response","call_id":"c1","decision":{"decision":"deny_with_feedback","feedback":"not yet"}}"#
        );

        let ev = Event::ApprovalRequest {
            call_id: CallId::from("c1"),
            request: ApprovalRequest::Shell {
                command: "cargo test".into(),
                cwd: ".".into(),
                outside_sandbox: false,
            },
            always: vec!["shell:cargo test".into()],
        };
        assert_eq!(
            wire_json(&ev),
            r#"{"event":"approval_request","call_id":"c1","request":{"kind":"shell","command":"cargo test","cwd":"."},"always":["shell:cargo test"]}"#
        );

        assert_eq!(
            wire_json(&ToolCallInfo {
                call_id: CallId::from("c1"),
                name: "edit".into(),
                summary: "edit src/main.rs".into(),
            }),
            r#"{"call_id":"c1","name":"edit","summary":"edit src/main.rs"}"#
        );

        // Transparent ids and SecretText serialize as plain JSON strings.
        assert_eq!(wire_json(&SecretText("hunter2".into())), r#""hunter2""#);
        assert_eq!(wire_json(&SessionId::from("0197abcd")), r#""0197abcd""#);

        assert_eq!(
            wire_json(&ToolResultSummary {
                ok: true,
                summary: "patched".into(),
                detail: Some("@@ -1 +1 @@".into()),
            }),
            r#"{"ok":true,"summary":"patched","detail":"@@ -1 +1 @@"}"#
        );
        assert_eq!(
            wire_json(&ToolResultSummary {
                ok: true,
                summary: "patched".into(),
                detail: None,
            }),
            r#"{"ok":true,"summary":"patched"}"#
        );

        assert_eq!(
            wire_json(&ReplayItem::Tool {
                summary: "edit src/main.rs".into(),
                ok: true,
                result: "patched".into(),
                detail: None,
            }),
            r#"{"kind":"tool","summary":"edit src/main.rs","ok":true,"result":"patched"}"#
        );
        assert_eq!(
            wire_json(&ReplayItem::Reasoning {
                text: "thinking".into(),
            }),
            r#"{"kind":"reasoning","text":"thinking"}"#
        );

        assert_eq!(
            wire_json(&Op::SaveMemory {
                scope: "project".into(),
                name: "rust-conventions".into(),
                description: "Workspace style notes".into(),
                kind: "project".into(),
                body: "Prefer Result over unwrap.".into(),
                previous_scope: None,
                previous_name: None,
            }),
            r#"{"op":"save_memory","scope":"project","name":"rust-conventions","description":"Workspace style notes","kind":"project","body":"Prefer Result over unwrap."}"#
        );
        assert_eq!(
            wire_json(&Op::SaveMemory {
                scope: "global".into(),
                name: "rust-conventions".into(),
                description: "Workspace style notes".into(),
                kind: "reference".into(),
                body: "Body".into(),
                previous_scope: Some("project".into()),
                previous_name: Some("old-name".into()),
            }),
            r#"{"op":"save_memory","scope":"global","name":"rust-conventions","description":"Workspace style notes","kind":"reference","body":"Body","previous_scope":"project","previous_name":"old-name"}"#
        );

        assert_eq!(
            wire_json(&Op::AddMcp {
                id: "docs".into(),
                url: "https://example.com/mcp".into(),
                command: String::new(),
                args: vec![],
                bearer_env: None,
                bearer_token: None,
                scope: None,
            }),
            r#"{"op":"add_mcp","id":"docs","url":"https://example.com/mcp","command":"","args":[]}"#
        );
        assert_eq!(
            wire_json(&Op::AddMcp {
                id: "docs".into(),
                url: String::new(),
                command: "npx".into(),
                args: vec!["server".into()],
                bearer_env: None,
                bearer_token: None,
                scope: Some(WriteScope::Project),
            }),
            r#"{"op":"add_mcp","id":"docs","url":"","command":"npx","args":["server"],"scope":"project"}"#
        );

        assert_eq!(
            wire_json(&Event::LoadedSkills {
                skills: vec!["release".into()],
            }),
            r#"{"event":"loaded_skills","skills":["release"]}"#
        );
        assert_eq!(
            wire_json(&Event::ContextUpdate {
                used: 1200,
                budget: 8000,
                window: Some(16000),
                cache_hit_tokens: Some(900),
                cache_hit_percent: Some(75),
                threshold: None,
            }),
            r#"{"event":"context_update","used":1200,"budget":8000,"window":16000,"cache_hit_tokens":900,"cache_hit_percent":75}"#
        );
    }
}
