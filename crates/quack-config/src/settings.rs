//! The `config.toml` settings tree. Every field has a compiled default, so any partial
//! file deserializes; unknown keys are errors.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::guards::GuardOverrides;
use crate::list::{self, ListOrAppend};

pub use quack_protocol::{ApprovalPolicy as PermissionMode, WorkMode};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub model: ModelSettings,
    pub agent: AgentSettings,
    pub ui: UiSettings,
    pub context: ContextSettings,
    pub tools: ToolSettings,
    pub permissions: PermissionSettings,
    pub sandbox: SandboxSettings,
    pub memory: MemorySettings,
    pub sessions: SessionSettings,
    pub network: NetworkSettings,
    pub catalog: CatalogSettings,
    pub updates: UpdateSettings,
    pub instructions: InstructionSettings,
    pub skills: SkillSettings,
    pub commands: CommandSettings,
    pub telemetry: TelemetrySettings,
    /// Enterprise tool-execution audit log (docs/plan/11-security.md#audit-log-enterprise).
    pub audit: AuditSettings,
    /// Disable provider files from lower layers without deleting them.
    pub providers: ItemToggles,
    pub mcp: ItemToggles,
    pub lsp: ItemToggles,
    /// Turn off hooks from lower layers; the system layer's hooks cannot be turned off.
    pub hooks: ItemToggles,
    /// Turn off installed bundles (`<layer>/bundles/<name>/`) by folder name.
    pub bundles: ItemToggles,
    pub defaults: DefaultsSettings,
    /// Keybinding overrides: action name → key chord.
    pub keys: BTreeMap<String, String>,
    /// Only honoured in the system layer.
    pub policy: Policy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AgentSettings {
    /// Model calls before a turn pauses and asks whether to keep going; continuing
    /// grants as many again. Headless clients stop instead, and sub-agents have their
    /// own limits in `agents.d`.
    pub max_steps: std::num::NonZeroU32,
    /// Declarative overrides for dose-capped runtime guards (cycle detection, repeated
    /// failures, direct shell file patching, and post-edit verification reminders).
    /// Overrides the active profile's `[guards]`.
    pub guards: GuardOverrides,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            max_steps: std::num::NonZeroU32::new(250).expect("250 is positive"),
            guards: GuardOverrides::default(),
        }
    }
}

impl Settings {
    /// Whether quack may fetch `url` for itself (the model catalog, the version check):
    /// `network.offline` applies, and a system policy that limits provider or MCP hosts
    /// limits this too.
    pub fn check_fetch(&self, url: &str) -> Result<(), String> {
        use crate::items::glob_match;
        self.network.check_egress(url)?;
        let (providers, mcp) = (&self.policy.providers.hosts, &self.policy.mcp.hosts);
        let host = crate::url_host(url);
        if providers.is_empty() && mcp.is_empty()
            || providers.iter().chain(mcp).any(|g| glob_match(g, host))
        {
            Ok(())
        } else {
            Err(format!(
                "`{host}` is not among the hosts the system policy allows"
            ))
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ModelSettings {
    /// `<provider-id>/<model-id>` or `<provider-id>/<alias>`. Empty: pick with `/models`.
    pub default: String,
    /// Model for titles, summaries and cheap subtasks. Empty: use `default`.
    pub small: String,
    /// Model that writes plans in plan mode, e.g. a larger one. Accepting the plan hands it
    /// to the session's model as one message, instead of the planner's transcript. Empty:
    /// plan with the session's model.
    pub planner: String,
    /// Start new sessions with the model last switched to instead of a personal
    /// `model.default`, when it is still available. Off by default so new sessions use
    /// `model.default`. A project's `model.default`, `QUACK_MODEL`, `-m` and policy locks
    /// still win; `default` is the fallback.
    pub remember_last: bool,
    /// A profile id for every model this session, e.g. `qwen-code`. Empty: each model's
    /// own `profile` (normally `auto`).
    pub profile: String,
    /// Reasoning effort override for the active model (e.g. `"none"`, `"low"`, `"medium"`,
    /// `"high"`, `"xhigh"`). Empty: use the model's default or remembered selection.
    /// Honored even when a proxied or unlisted model declares no `reasoning.efforts`.
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct UiSettings {
    /// `auto`, `dark`, `light`, or a theme name from `themes/`.
    pub theme: String,
    pub show_reasoning: ShowReasoning,
    pub startup_panel: StartupPanel,
    /// Use ASCII instead of box-drawing and spinner glyphs.
    pub ascii: bool,
    /// Capture the mouse for wheel scrolling, clicks in the input and selecting text to copy.
    /// The terminal's own selection then needs Shift held; turn this off to leave it to the
    /// terminal.
    pub mouse: bool,
    /// Replace spinners with static indicators.
    pub reduced_motion: bool,
    /// Set the terminal's window title to the duck and the session title, restoring the
    /// old one on exit.
    pub terminal_title: bool,
    /// Show session details in a right sidebar on terminals at least 140 columns wide
    /// and 24 rows tall.
    pub sidebar: bool,
    /// Restore previously opened workspace tabs when launching `quack-gui`.
    pub gui_restore_tabs: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: "auto".into(),
            show_reasoning: ShowReasoning::Collapsed,
            startup_panel: StartupPanel::Auto,
            ascii: false,
            mouse: true,
            reduced_motion: false,
            terminal_title: true,
            sidebar: true,
            gui_restore_tabs: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ShowReasoning {
    Hidden,
    Collapsed,
    Expanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StartupPanel {
    /// Show the startup diagnostics in the sidebar until the first turn; without room for
    /// one, show the transcript panel only when something needs attention.
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ContextSettings {
    /// Fraction of the model's context window we plan to use.
    pub budget_ratio: f64,
    pub cache_strategy: CacheStrategy,
    pub compaction_threshold: f64,
    /// Use at most this many tokens of the model's context window, also when nothing
    /// reports one: to try a small window, or to keep a local server's memory down (Ollama
    /// gets it as `num_ctx`). Unset: the model's whole window.
    pub window: Option<u32>,
    /// Shared prompt-cache routing key (overrides the per-session UUID sent as
    /// `prompt_cache_key` or `affinity_header`). Useful for parallel `quack exec` or CI
    /// runs sharing a repository and `AGENTS.md` (keep traffic under ~15 RPM per key on
    /// OpenAI). Can also be set via `--cache-key` or `QUACK_PROMPT_CACHE_KEY`.
    pub cache_key: Option<String>,
    /// Append a compact one-line resource meter (step count, context fill, compaction
    /// threshold, cumulative tokens/cost, and elapsed time) to the last tool result of
    /// each step. Strictly append-only so KV prefix caching and `/resume` stay intact.
    pub model_meter: bool,
}

impl Default for ContextSettings {
    fn default() -> Self {
        Self {
            budget_ratio: 0.85,
            cache_strategy: CacheStrategy::Auto,
            compaction_threshold: 0.80,
            window: None,
            cache_key: None,
            model_meter: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CacheStrategy {
    Preserve,
    Aggressive,
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ToolSettings {
    pub edit_format: EditFormat,
    /// `auto`, `bash`, `zsh`, `pwsh`, `powershell`, `cmd`, or a path.
    pub shell: String,
    pub default_timeout_secs: u64,
    /// Upper bound on model-requested `shell` `timeout_secs` and background `wait_secs`.
    /// Raised automatically to at least `default_timeout_secs`.
    pub max_timeout_secs: u64,
    /// `read` without a line range shows the outline of source files larger than this
    /// (in tokens), so the model reads only the part it needs. 0: always the whole file.
    pub read_outline_tokens: u32,
    /// Opt-in SSRF-protected HTTP fetch tool (disabled by default and when offline).
    pub web_fetch: WebFetchSettings,
    /// When running under ACP (`quack acp`) and the editor advertises `fs` capabilities,
    /// route `read` and `write` through the editor (`fs/read_text_file`, `fs/write_text_file`)
    /// so unsaved editor buffers are visible.
    pub acp_client_fs: bool,
    /// When running under ACP (`quack acp`) and the editor advertises `terminal` support,
    /// run foreground `shell` commands inside the editor's terminal (`terminal/*`).
    pub acp_client_terminal: bool,
    /// Leave `shell` jobs started with `background: true` running when the session exits
    /// instead of killing them on shutdown. Useful for headless tasks that start a daemon
    /// for an external verifier.
    pub keep_background_on_exit: bool,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            edit_format: EditFormat::Auto,
            shell: "auto".into(),
            default_timeout_secs: 120,
            max_timeout_secs: 1800,
            read_outline_tokens: 2000,
            web_fetch: WebFetchSettings::default(),
            acp_client_fs: false,
            acp_client_terminal: false,
            keep_background_on_exit: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WebFetchSettings {
    /// Register the `web_fetch` tool. Off by default; always disabled when
    /// `network.offline = true`.
    pub enabled: bool,
    /// Allow fetching loopback, RFC1918 private, link-local, and cloud-metadata IPs.
    /// Off by default for SSRF protection; enable only for internal documentation hosts.
    pub allow_private: bool,
    /// Maximum response body size in bytes (default 2 MiB).
    pub max_bytes: usize,
    /// Per-request timeout in seconds (default 20 s).
    pub timeout_secs: u64,
}

impl Default for WebFetchSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_private: false,
            max_bytes: 2 * 1024 * 1024,
            timeout_secs: 20,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditFormat {
    /// The profile's choice, else `str_replace`.
    Auto,
    /// `edit`: replace a unique snippet.
    StrReplace,
    /// Hash-anchored edits: `read` tags each line, and edits name lines by tag.
    Hashline,
    /// `apply_patch`: the Codex patch format, several files per call.
    ApplyPatch,
    /// No edit tool: files are rewritten whole with `write`.
    WholeFile,
    /// `edit_blocks`: SEARCH/REPLACE blocks under each file's path.
    SearchReplaceBlocks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionSettings {
    /// Approval policy for a new session: `allow` or `ask`, independent of work mode.
    pub mode: PermissionMode,
    /// Work mode for a new session: `plan` or `edit`.
    pub work_mode: WorkMode,
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub allow: Vec<String>,
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub ask: Vec<String>,
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub deny: Vec<String>,
}

impl Default for PermissionSettings {
    fn default() -> Self {
        Self {
            mode: PermissionMode::Allow,
            work_mode: WorkMode::Plan,
            allow: Vec::new(),
            ask: Vec::new(),
            deny: Vec::new(),
        }
    }
}

/// The OS sandbox for shell commands (docs/plan/11-security.md#os-sandboxing).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SandboxSettings {
    pub mode: SandboxMode,
    /// More folders commands may write to, besides the workspace and temp folders
    /// (e.g. `["~/.cargo", "~/.cache"]`).
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub writable: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    /// `workspace-write` where this OS supports it (Linux with Landlock, macOS);
    /// elsewhere commands run without a sandbox, with a notice.
    #[default]
    Auto,
    /// Commands run without a sandbox.
    Off,
    /// Commands may write only in the workspace and temp folders, with no network.
    WorkspaceWrite,
    /// Like `workspace-write`, with network access.
    WorkspaceWriteNet,
    /// Commands may not write anywhere, and have no network.
    ReadOnly,
}

impl SandboxMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::WorkspaceWrite => "workspace-write",
            Self::WorkspaceWriteNet => "workspace-write-net",
            Self::ReadOnly => "read-only",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MemorySettings {
    /// Enable cross-session memory notes and the `memory` tool. In one-shot headless
    /// `quack exec` runs, memory is disabled unless explicitly enabled here or via `-c`.
    pub enabled: bool,
    /// Where memory notes live. Empty: `<user data>/memory`.
    pub path: String,
    pub project_scope: MemoryScope,
    /// Whether the model's memory writes need approval.
    pub writes: MemoryWrites,
    /// Cap on the memory index in the prompt.
    pub index_max_tokens: u32,
    /// Remind the model to save a note when a message sounds like a correction or a lasting
    /// preference ("from now on", "I prefer", "no, ...").
    pub nudge: bool,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            path: String::new(),
            project_scope: MemoryScope::default(),
            writes: MemoryWrites::default(),
            index_max_tokens: 1_500,
            nudge: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryWrites {
    /// Writes show in the transcript and are easy to undo.
    #[default]
    Auto,
    Ask,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryScope {
    #[default]
    DataDir,
    /// Store project memory under `.quack/memory` so it can be committed.
    Repo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SessionSettings {
    /// Empty: `<user data>/sessions`.
    pub path: String,
    /// 0 keeps sessions forever.
    pub retention_days: u32,
    /// Record per-turn file undo checkpoints and shadow-git shell snapshots for `/undo`,
    /// `/rewind`, and `/diff`. Set `false` in one-shot headless or benchmark runs to skip
    /// snapshot I/O on large workspaces.
    pub checkpoints: bool,
}

impl Default for SessionSettings {
    fn default() -> Self {
        Self {
            path: String::new(),
            retention_days: 0,
            checkpoints: true,
        }
    }
}

/// What the pre-egress secret shield does when it finds potential secrets in outbound
/// prompts, attachments, or tool results.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SecretGuardMode {
    Off,
    Redact,
    Block,
    #[default]
    Ask,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkSettings {
    /// Block all egress except provider base URLs and `egress_allow`.
    pub offline: bool,
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub egress_allow: Vec<String>,
    /// Empty uses scheme-specific environment proxies, `ALL_PROXY`, or system settings.
    /// Hosts in `NO_PROXY` go direct.
    pub proxy: String,
    /// Extra PEM roots, in addition to the OS store.
    pub ca_bundle: String,
    /// Force HTTP/1.1. Try it when a VPN or proxy leaves HTTP/2 connections stale.
    pub http1_only: bool,
    /// Pre-egress secret scanning policy (`ask`, `redact`, `block`, or `off`). Non-interactive
    /// clients automatically fall back from `ask` to `redact`.
    pub secret_guard: SecretGuardMode,
    /// Apply `secret_guard` even when talking to loopback servers (`127.0.0.1`/`localhost`).
    pub secret_guard_local: bool,
    /// SHA-256 fingerprints (`sha256:...`) trusted to pass without secret-guard prompts.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub secret_allowlist: Vec<String>,
}

impl NetworkSettings {
    /// In offline mode only this machine and `egress_allow` hosts can be reached. Provider
    /// base URLs are configured destinations and don't come through here.
    pub fn check_egress(&self, url: &str) -> Result<(), String> {
        use crate::items::glob_match;
        if !self.offline || crate::is_loopback(url) {
            return Ok(());
        }
        let host = crate::url_host(url);
        if self.egress_allow.iter().any(|g| glob_match(g, host)) {
            Ok(())
        } else {
            Err(format!(
                "blocked by network.offline: add `{host}` to network.egress_allow to use it"
            ))
        }
    }
}

/// Prices and context windows for models their provider doesn't describe.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogSettings {
    /// Refresh the model catalog from `url` in the background, at most once a day. Off: the
    /// catalog changes only with `quack catalog refresh` or a new install.
    pub refresh: bool,
    /// Where the catalog comes from, in the models.dev format. Empty: nowhere.
    pub url: String,
}

/// Looking for new versions of quack.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateSettings {
    /// Look for a new version at `url` at most once a day, and say so in the TUI. Off: only
    /// `quack update` looks.
    pub check: bool,
    /// Answers with a redirect to `.../<version>`, as GitHub's `releases/latest` does, or
    /// with the version as text. Empty: nowhere.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct InstructionSettings {
    /// Instruction file names, in order of preference; the first one in a folder is read.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub files: Vec<String>,
    /// Also read other agents' files listed in `compat.toml` (CLAUDE.md, GEMINI.md,
    /// .cursorrules, …) where there is no file from `files`.
    pub other_agents: bool,
    pub max_bytes: u64,
}

impl Default for InstructionSettings {
    fn default() -> Self {
        Self {
            files: vec!["AGENTS.md".into()],
            other_agents: true,
            max_bytes: 32 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SkillSettings {
    /// More skill folders, e.g. another harness's `.claude/skills` once you accept it.
    /// Relative paths are from the workspace root.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub compat_paths: Vec<String>,
    /// Skill names to skip.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub disabled: Vec<String>,
    /// Cap on the skill list in the system prompt.
    pub index_max_tokens: u32,
}

impl Default for SkillSettings {
    fn default() -> Self {
        Self {
            compat_paths: Vec::new(),
            disabled: Vec::new(),
            index_max_tokens: 1_500,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CommandSettings {
    /// More Markdown command folders, e.g. `.claude/commands` once you accept it.
    /// Relative paths are from the workspace root.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub compat_paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TelemetrySettings {
    /// Empty disables telemetry. Never enabled implicitly.
    pub otel_endpoint: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AuditSettings {
    /// JSONL file to append one record per tool execution. Empty disables auditing.
    pub path: String,
    /// Include tool arguments and result summaries in audit records. Off by default so
    /// file contents and model text stay out of audit logs.
    pub include_content: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ItemToggles {
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub disabled: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct DefaultsSettings {
    /// Override the defaults bundle location; `none` disables it.
    pub dir: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    /// Dotted settings keys that lower-precedence layers cannot change.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub locked: Vec<String>,
    pub providers: AllowList,
    pub mcp: AllowList,
    pub project_config: ProjectConfigPolicy,
    pub max_permission_mode: Option<PermissionMode>,
}

impl Policy {
    /// Whether changing `key` would change a locked setting: the key itself is locked, it
    /// sits inside a locked table, or it is a table holding a locked key.
    pub fn locks(&self, key: &str) -> bool {
        let under = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.starts_with('.'));
        self.locked
            .iter()
            .any(|l| l == key || under(key, l) || under(l, key))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AllowList {
    /// Id globs. Empty allows everything.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub allowed: Vec<String>,
    /// Host globs a provider's `base_url` or a remote MCP server's `url` must match, e.g.
    /// `["llm.corp.example", "127.0.0.1"]`. Empty allows every host.
    #[serde(deserialize_with = "list::de")]
    #[schemars(with = "ListOrAppend")]
    pub hosts: Vec<String>,
}

impl AllowList {
    /// Whether policy allows an item with this id and, for a network item, this URL.
    pub fn allows(&self, id: &str, url: Option<&str>) -> bool {
        use crate::items::glob_match;
        let id_ok = self.allowed.is_empty() || self.allowed.iter().any(|g| glob_match(g, id));
        let host_ok = match url {
            Some(url) if !self.hosts.is_empty() => {
                let host = crate::url_host(url);
                self.hosts.iter().any(|g| glob_match(g, host))
            }
            _ => true,
        };
        id_ok && host_ok
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectConfigPolicy {
    #[default]
    TrustedOnly,
    Never,
    Always,
}
