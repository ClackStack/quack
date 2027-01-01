//! Built-in slash command catalog, composer suggestion resolver, and Command
//! Palette entry builder shared between `app.rs` (keyboard navigation &
//! dispatch) and `views/` (rendering).

use crate::domain::project_name;
use crate::messages::{ModalKind, PaletteAction};
use crate::session::SessionState;

/// Metadata for one client-side built-in slash command.
#[derive(Debug, Clone, Copy)]
pub struct SlashCommandDef {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub args: &'static str,
    pub description: &'static str,
    /// True when the command typically expects arguments (so Tab/Enter inserts
    /// `/<name> ` instead of running bare).
    pub prefers_args: bool,
}

impl SlashCommandDef {
    pub fn matches_query(&self, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        self.name.contains(q)
            || self.aliases.iter().any(|a| a.contains(q))
            || self.description.to_ascii_lowercase().contains(q)
    }

    pub fn match_rank(&self, q: &str) -> u8 {
        if q.is_empty() {
            return 2;
        }
        if self.name == q || self.aliases.contains(&q) {
            return 0;
        }
        if self.name.starts_with(q) || self.aliases.iter().any(|a| a.starts_with(q)) {
            return 1;
        }
        if self.name.contains(q) || self.aliases.iter().any(|a| a.contains(q)) {
            return 2;
        }
        3
    }
}

const fn cmd(
    name: &'static str,
    aliases: &'static [&'static str],
    args: &'static str,
    description: &'static str,
    prefers_args: bool,
) -> SlashCommandDef {
    SlashCommandDef {
        name,
        aliases,
        args,
        description,
        prefers_args,
    }
}

/// Complete client-side slash command catalog (parity with TUI and legacy GUI).
pub const BUILTIN_COMMANDS: &[SlashCommandDef] = &[
    cmd(
        "models",
        &["model"],
        "[provider/model]",
        "Switch model or assign default / small / planner roles",
        false,
    ),
    cmd(
        "thinking",
        &["think", "reasoning"],
        "[level|default|show|hide]",
        "Set reasoning effort or toggle Field Thoughts visibility",
        false,
    ),
    cmd(
        "providers",
        &["setup"],
        "",
        "Connect local servers, hosted providers, or API keys",
        false,
    ),
    cmd(
        "key",
        &[],
        "[provider]",
        "Open provider setup to set or rotate an API key",
        false,
    ),
    cmd(
        "profiles",
        &["profile"],
        "[id|auto]",
        "Inspect or switch model prompt profile",
        false,
    ),
    cmd(
        "plan",
        &[],
        "[task|accept [fresh]|off]",
        "Enter Plan mode, accept the active plan, or plan a task",
        false,
    ),
    cmd(
        "edit",
        &[],
        "[task]",
        "Switch to Edit mode (optionally send a task)",
        false,
    ),
    cmd(
        "permissions",
        &["mode", "approvals"],
        "[ask|allow|yolo]",
        "Toggle Ask/Allow or choose an explicit approval policy",
        false,
    ),
    cmd(
        "yolo",
        &[],
        "[on|off]",
        "Toggle YOLO mode (auto-approve without the OS sandbox)",
        false,
    ),
    cmd(
        "sandbox",
        &[],
        "[on|off]",
        "Toggle the OS command sandbox for this session",
        false,
    ),
    cmd(
        "context",
        &["ctx"],
        "",
        "Inspect context window, prune tail items, or compact",
        false,
    ),
    cmd(
        "compact",
        &["summarize", "summary"],
        "[focus]",
        "Summarize older conversation into a concise carry",
        false,
    ),
    cmd(
        "prune",
        &[],
        "",
        "Prune stale tool outputs from context",
        false,
    ),
    cmd(
        "diff",
        &["changes"],
        "[session]",
        "Review net file changes like a local PR: reject hunks & add inline comments (Ctrl/Cmd+D)",
        false,
    ),
    cmd(
        "tour",
        &["walkthrough"],
        "[session]",
        "Guided step-by-step walkthrough of the net changes",
        false,
    ),
    cmd(
        "review",
        &[],
        "[session] [fix]",
        "Fresh-session review of net changes; `fix` runs one bounded repair pass",
        false,
    ),
    cmd(
        "steer",
        &["whisper"],
        "<text>",
        "Steer the active turn at the next step (or start input with ! while running)",
        false,
    ),
    cmd(
        "stats",
        &["usage", "cost"],
        "",
        "Session tokens, cost, cache hits, timings, and tools",
        false,
    ),
    cmd(
        "egress",
        &["shield", "network"],
        "",
        "Network boundary, Secret Shield, and live egress ledger",
        false,
    ),
    cmd(
        "probe",
        &[],
        "",
        "Probe whether the active model returns structured tool calls cleanly",
        false,
    ),
    cmd(
        "memory",
        &[],
        "",
        "View, create, edit, or delete shared memory notes",
        false,
    ),
    cmd(
        "settings",
        &["config"],
        "[section]",
        "Configure paths, models, MCP servers, hooks, and TOML",
        false,
    ),
    cmd(
        "scope",
        &[],
        "[user|project]",
        "Choose whether settings save to user config or .quack/",
        false,
    ),
    cmd(
        "mcp",
        &[],
        "",
        "Manage MCP servers in Settings → Extensions",
        false,
    ),
    cmd(
        "hooks",
        &[],
        "",
        "Manage and configure lifecycle hooks in Settings → Extensions",
        false,
    ),
    cmd(
        "bundles",
        &[],
        "",
        "Enable or disable installed extension bundles",
        false,
    ),
    cmd(
        "diagnostics",
        &["diag", "lsp"],
        "",
        "Inspect language server status and diagnostics",
        false,
    ),
    cmd(
        "tasks",
        &["subagents"],
        "",
        "Inspect background sub-agent runs and traces",
        false,
    ),
    cmd(
        "instructions",
        &["agents"],
        "",
        "Inspect loaded AGENTS.md instruction files",
        false,
    ),
    cmd(
        "init",
        &[],
        "",
        "Generate or merge AGENTS.md for this workspace",
        false,
    ),
    cmd(
        "compat",
        &[],
        "",
        "Review and import skills/commands from other coding agents",
        false,
    ),
    cmd("skills", &[], "", "Browse available skills", false),
    cmd(
        "commands",
        &[],
        "",
        "Browse custom commands and MCP prompts in the palette",
        false,
    ),
    cmd(
        "doctor",
        &[],
        "",
        "Run config, provider, shell, git, and sandbox checks",
        false,
    ),
    cmd(
        "new",
        &["clear"],
        "",
        "Start a fresh job in this project",
        false,
    ),
    cmd(
        "resume",
        &["sessions", "session"],
        "[id]",
        "Resume a saved session by id or refresh the job list",
        false,
    ),
    cmd(
        "fork",
        &[],
        "[title|--worktree [name]]",
        "Branch this session (or fork into a git worktree)",
        false,
    ),
    cmd(
        "worktree",
        &["wt"],
        "[name]",
        "Create a git worktree and open it in a new workspace tab",
        false,
    ),
    cmd("title", &[], "<text>", "Rename the active session", true),
    cmd(
        "rewind",
        &[],
        "[n] [both|conversation|files] [--force]",
        "Rewind conversation and/or files to an earlier prompt",
        false,
    ),
    cmd(
        "undo",
        &[],
        "[--force]",
        "Revert files changed by the last edit call",
        false,
    ),
    cmd(
        "copy",
        &[],
        "[code]",
        "Copy the last assistant reply or last fenced code block",
        false,
    ),
    cmd(
        "export",
        &[],
        "[md|json] [path]",
        "Export session transcript to Markdown or JSON",
        false,
    ),
    cmd(
        "reload",
        &[],
        "",
        "Reload config layers, providers, MCP, LSP, and skills",
        false,
    ),
    cmd(
        "trust",
        &[],
        "[trusted|settings-only|ignored]",
        "Set workspace .quack/ trust decision",
        true,
    ),
    cmd(
        "theme",
        &[],
        "[auto|light|dark]",
        "Switch or cycle Day / Night / Auto theme",
        false,
    ),
    cmd("update", &[], "", "Check for a newer quack release", false),
    cmd("keys", &[], "", "View keyboard shortcuts", false),
    cmd(
        "help",
        &["?"],
        "",
        "Open Command Palette & shortcuts",
        false,
    ),
    cmd("quit", &["exit"], "", "Close quack-gui gracefully", false),
];

/// One selectable completion item shown above the composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerSuggestion {
    Slash {
        command: String,
        description: String,
        /// Whether accepting should append a trailing space rather than running bare.
        append_space: bool,
        /// Built-in commands without required args can run immediately on Enter.
        builtin: bool,
    },
    File {
        path: String,
    },
    Symbol {
        path: String,
        symbol: String,
        kind: String,
        start: usize,
        end: usize,
        signature: String,
    },
}

/// Compute ordered composer suggestions for the current draft text.
pub fn composer_suggestions(draft: &str, session: &SessionState) -> Vec<ComposerSuggestion> {
    let trimmed = draft.trim_start();
    if trimmed.starts_with('/') && !trimmed.contains(char::is_whitespace) {
        let q = trimmed[1..].to_ascii_lowercase();
        let mut ranked: Vec<(u8, ComposerSuggestion)> = Vec::new();

        for def in BUILTIN_COMMANDS {
            if def.matches_query(&q) {
                let desc = if def.args.is_empty() {
                    def.description.to_owned()
                } else {
                    format!("{} — {}", def.args, def.description)
                };
                ranked.push((
                    def.match_rank(&q),
                    ComposerSuggestion::Slash {
                        command: format!("/{}", def.name),
                        description: desc,
                        append_space: def.prefers_args,
                        builtin: true,
                    },
                ));
            }
        }

        for skill in &session.skills {
            let lower = skill.name.to_ascii_lowercase();
            if q.is_empty()
                || lower.contains(&q)
                || skill.description.to_ascii_lowercase().contains(&q)
            {
                let rank = if lower == q {
                    0
                } else if lower.starts_with(&q) {
                    1
                } else {
                    2
                };
                ranked.push((
                    rank,
                    ComposerSuggestion::Slash {
                        command: format!("/{}", skill.name),
                        description: skill.description.clone(),
                        append_space: true,
                        builtin: false,
                    },
                ));
            }
        }
        for c in &session.commands {
            let lower = c.name.to_ascii_lowercase();
            if q.is_empty() || lower.contains(&q) || c.description.to_ascii_lowercase().contains(&q)
            {
                let rank = if lower == q {
                    0
                } else if lower.starts_with(&q) {
                    1
                } else {
                    2
                };
                ranked.push((
                    rank,
                    ComposerSuggestion::Slash {
                        command: format!("/{}", c.name),
                        description: c.description.clone(),
                        append_space: true,
                        builtin: false,
                    },
                ));
            }
        }
        for prompt in &session.mcp_prompts {
            let lower = prompt.name.to_ascii_lowercase();
            if q.is_empty()
                || lower.contains(&q)
                || prompt.description.to_ascii_lowercase().contains(&q)
            {
                let rank = if lower == q {
                    0
                } else if lower.starts_with(&q) {
                    1
                } else {
                    2
                };
                ranked.push((
                    rank,
                    ComposerSuggestion::Slash {
                        command: format!("/{}", prompt.name),
                        description: prompt.description.clone(),
                        append_space: true,
                        builtin: false,
                    },
                ));
            }
        }

        ranked.sort_by_key(|(r, _)| *r);
        return ranked.into_iter().take(10).map(|(_, s)| s).collect();
    }

    // Check `@path#symbol` or `@file` mention at the tail of the draft.
    if let Some(last_token) = draft.split_whitespace().last()
        && let Some(rest) = last_token.strip_prefix('@')
    {
        if let Some((path, sym_q)) = rest.split_once('#')
            && session.symbol_target_path.as_deref() == Some(path)
            && !session.symbol_cache.is_empty()
        {
            let q = sym_q.to_ascii_lowercase();
            let mut out: Vec<(u8, ComposerSuggestion)> = session
                .symbol_cache
                .iter()
                .filter_map(|s| {
                    let lower = s.name.to_ascii_lowercase();
                    if !q.is_empty() && !lower.contains(&q) {
                        return None;
                    }
                    let rank = if lower.starts_with(&q) { 0 } else { 1 };
                    Some((
                        rank,
                        ComposerSuggestion::Symbol {
                            path: path.to_owned(),
                            symbol: s.name.clone(),
                            kind: s.kind.clone(),
                            start: s.start,
                            end: s.end,
                            signature: s.signature.clone(),
                        },
                    ))
                })
                .collect();
            out.sort_by_key(|(r, _)| *r);
            return out.into_iter().take(10).map(|(_, s)| s).collect();
        }

        if !session.workspace_files.is_empty() {
            let q = rest.to_ascii_lowercase();
            let mut out: Vec<(u8, &String)> = session
                .workspace_files
                .iter()
                .filter_map(|f| {
                    let lower = f.to_ascii_lowercase();
                    if !q.is_empty() && !lower.contains(&q) {
                        return None;
                    }
                    let base = lower.rsplit('/').next().unwrap_or(&lower);
                    let rank = if q.is_empty() {
                        2
                    } else if base.starts_with(&q) {
                        0
                    } else if lower.starts_with(&q) {
                        1
                    } else {
                        2
                    };
                    Some((rank, f))
                })
                .collect();
            out.sort_by_key(|(r, _)| *r);
            return out
                .into_iter()
                .take(10)
                .map(|(_, path)| ComposerSuggestion::File { path: path.clone() })
                .collect();
        }
    }

    Vec::new()
}

/// One row displayed in the Command Palette (`Ctrl/Cmd+K`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    pub title: String,
    pub description: String,
    pub category: &'static str,
    pub shortcut: Option<&'static str>,
    pub action: PaletteAction,
}

/// Build the filtered list of Command Palette entries for the active workspace.
pub fn palette_entries(
    active: &SessionState,
    sessions: &[SessionState],
    raw_query: &str,
    skills_only: bool,
) -> Vec<PaletteEntry> {
    let trimmed = raw_query.trim();
    let q = trimmed.to_ascii_lowercase();
    if skills_only {
        return skill_entries(active, &q).collect();
    }
    let mut entries: Vec<PaletteEntry> = Vec::new();

    let slash_name = trimmed
        .strip_prefix('/')
        .and_then(|tail| tail.split_whitespace().next());
    let known_command = slash_name.is_some_and(|name| {
        let builtin = name.to_ascii_lowercase();
        BUILTIN_COMMANDS
            .iter()
            .any(|def| def.match_rank(&builtin) == 0)
            || active.skills.iter().any(|skill| skill.name == name)
            || active.commands.iter().any(|command| command.name == name)
            || active.mcp_prompts.iter().any(|prompt| prompt.name == name)
    });
    if known_command {
        entries.push(PaletteEntry {
            title: format!("Run {trimmed}"),
            description: "Execute this slash command in the active workspace".to_owned(),
            category: "Command",
            shortcut: Some("Enter"),
            action: PaletteAction::RunSlash(trimmed.to_owned()),
        });
    }
    if let Some(prefix) = q.strip_prefix('/')
        && !prefix.contains(char::is_whitespace)
    {
        let mut matching: Vec<_> = BUILTIN_COMMANDS
            .iter()
            .filter(|command| command.matches_query(prefix))
            .collect();
        matching.sort_by_key(|command| command.match_rank(prefix));
        for command in matching {
            let name = format!("/{}", command.name);
            if known_command && name.eq_ignore_ascii_case(trimmed) {
                continue;
            }
            entries.push(PaletteEntry {
                title: name.clone(),
                description: command.description.to_owned(),
                category: "Command",
                shortcut: None,
                action: if command.prefers_args {
                    PaletteAction::InsertComposerText(format!("{name} "))
                } else {
                    PaletteAction::RunSlash(name)
                },
            });
        }
    }

    let builtins: Vec<(
        &str,
        &str,
        &'static str,
        Option<&'static str>,
        PaletteAction,
    )> = vec![
        (
            "Switch model",
            "Choose model or set default / small / planner",
            "Model",
            None,
            PaletteAction::OpenModal(ModalKind::Models),
        ),
        (
            "Probe tool calling",
            "Test whether the active model returns structured tool calls cleanly",
            "Model",
            None,
            PaletteAction::ProbeToolCalling,
        ),
        (
            "Try another model (fork & switch)",
            "Fork this session and pick a different model",
            "Model",
            None,
            PaletteAction::TryAnotherModel,
        ),
        (
            "Inspect context window",
            "View cached prefix, prune tail, or compact",
            "Context",
            None,
            PaletteAction::OpenModal(ModalKind::Context),
        ),
        (
            "Compact context now",
            "Summarize older turns into a carry",
            "Context",
            None,
            PaletteAction::CompactContext,
        ),
        (
            "Prune stale context",
            "Collapse older prunable tool outputs now",
            "Context",
            None,
            PaletteAction::PruneContext,
        ),
        (
            "Network boundary & Secret Shield",
            "Inspect egress ledger, Secret Shield, and offline mode",
            "Security",
            None,
            PaletteAction::OpenModal(ModalKind::Egress),
        ),
        (
            "Check for updates",
            "Check the configured updates URL for a newer quack release",
            "App",
            None,
            PaletteAction::CheckUpdates,
        ),
        (
            "Session telemetry & stats",
            "Cost, 3-band sparkline, timings & tools",
            "Inspect",
            None,
            PaletteAction::OpenModal(ModalKind::Stats),
        ),
        (
            "Shared memory notes",
            "View, create, or edit persistent notes",
            "Memory",
            None,
            PaletteAction::OpenModal(ModalKind::Memory),
        ),
        (
            "Settings",
            "Paths, bundles, MCP servers, hooks, zoom & TOML",
            "Config",
            None,
            PaletteAction::OpenModal(ModalKind::Settings),
        ),
        (
            "Providers & local servers",
            "Scan localhost, set keys, or configure HTTP/proxy",
            "Model",
            None,
            PaletteAction::OpenSetup,
        ),
        (
            "New job",
            "Start a separate session in this project",
            "Session",
            None,
            PaletteAction::NewJob,
        ),
        (
            "Branch conversation",
            "Fork this conversation into a copy",
            "Session",
            None,
            PaletteAction::ForkSession,
        ),
        (
            "Fork into git worktree",
            "Create a new branch worktree and open it",
            "Session",
            None,
            PaletteAction::ForkWorktree,
        ),
        (
            "Toggle Plan / Edit mode",
            "Switch work mode",
            "Mode",
            Some("Shift+Tab"),
            PaletteAction::ToggleWorkMode,
        ),
        (
            "Toggle Ask / Allow approvals",
            "Switch approval policy",
            "Mode",
            Some("Ctrl+Y"),
            PaletteAction::ToggleApprovalPolicy,
        ),
        (
            "Toggle YOLO mode",
            "Auto-approve edits and commands without the OS sandbox (Plan & deny rules still apply)",
            "Mode",
            None,
            PaletteAction::ToggleYolo,
        ),
        (
            "Toggle OS sandbox",
            "Turn shell command sandbox on or off for this session",
            "Security",
            None,
            PaletteAction::ToggleSandbox,
        ),
        (
            "Cycle Field Thoughts visibility",
            "Hidden / Collapsed / Expanded",
            "View",
            Some("Ctrl+T"),
            PaletteAction::CycleReasoning,
        ),
        (
            "Rewind conversation or files",
            "Restore to an earlier prompt checkpoint",
            "Session",
            Some("Esc Esc"),
            PaletteAction::OpenModal(ModalKind::Rewind),
        ),
        (
            "Review net diff (/diff)",
            "Local PR review: reject hunks and pin inline line comments",
            "Session",
            Some("Ctrl/Cmd+D"),
            PaletteAction::OpenDiffReview,
        ),
        (
            "Guided walkthrough (/tour)",
            "Step-by-step plain-English tour of the net changes",
            "Session",
            None,
            PaletteAction::OpenTour,
        ),
        (
            "Undo last file edit",
            "Revert files changed by the last edit call",
            "Session",
            None,
            PaletteAction::UndoLast,
        ),
        (
            "Copy last assistant reply",
            "Copy the latest full Markdown reply (/copy)",
            "Edit",
            None,
            PaletteAction::CopyLastReply,
        ),
        (
            "Copy last code block",
            "Copy the last fenced code block (/copy code)",
            "Edit",
            None,
            PaletteAction::CopyLastCode,
        ),
        (
            "Sub-agent runs",
            "Inspect background agent traces & reports",
            "Inspect",
            None,
            PaletteAction::OpenModal(ModalKind::Tasks),
        ),
        (
            "LSP servers & diagnostics",
            "Review language server status, errors, and warnings",
            "Inspect",
            None,
            PaletteAction::OpenModal(ModalKind::Diagnostics),
        ),
        (
            "Model profiles",
            "Inspect or override prompt profile",
            "Model",
            None,
            PaletteAction::OpenModal(ModalKind::Profiles),
        ),
        (
            "Loaded instructions",
            "Inspect AGENTS.md files seen by the model",
            "Inspect",
            None,
            PaletteAction::OpenModal(ModalKind::Instructions),
        ),
        (
            "Create / update AGENTS.md",
            "Generate starter AGENTS.md or merge other agents' instruction files",
            "Inspect",
            None,
            PaletteAction::InitInstructions,
        ),
        (
            "Environment doctor",
            "Run config and runtime diagnostics",
            "Inspect",
            None,
            PaletteAction::OpenModal(ModalKind::Doctor),
        ),
        (
            "Reload configuration",
            "Re-read TOML layers and rebuild session",
            "Config",
            None,
            PaletteAction::ReloadConfig,
        ),
        (
            "Export field notes (Markdown)",
            "Save transcript to a Markdown file",
            "Session",
            None,
            PaletteAction::ExportMarkdown,
        ),
        (
            "Export field notes (JSON)",
            "Save transcript to a JSON file",
            "Session",
            None,
            PaletteAction::ExportJson,
        ),
        (
            "Cycle Day / Night / Auto theme",
            "Switch survey color palette",
            "View",
            None,
            PaletteAction::CycleTheme,
        ),
        (
            "Increase UI text scale",
            "Zoom interface larger",
            "View",
            Some("Ctrl+="),
            PaletteAction::ZoomIn,
        ),
        (
            "Decrease UI text scale",
            "Zoom interface smaller",
            "View",
            Some("Ctrl+-"),
            PaletteAction::ZoomOut,
        ),
        (
            "Reset UI text scale",
            "Reset interface zoom to 100%",
            "View",
            Some("Ctrl+0"),
            PaletteAction::ResetZoom,
        ),
        (
            "Keyboard shortcuts",
            "View all keyboard shortcuts",
            "Help",
            None,
            PaletteAction::OpenModal(ModalKind::Keys),
        ),
        (
            "Open another project folder…",
            "Pick a folder from disk",
            "Workspace",
            None,
            PaletteAction::OpenFolder,
        ),
    ];

    if !active.compat_folders.is_empty() {
        let title = "Import compatible folders";
        let desc = "Load discovered skills/commands from other coding agents";
        if matches_palette_query(&q, title, desc, "Extensions") {
            entries.push(PaletteEntry {
                title: title.to_owned(),
                description: desc.to_owned(),
                category: "Extensions",
                shortcut: None,
                action: PaletteAction::OpenModal(ModalKind::Compat),
            });
        }
    }

    for (title, desc, category, shortcut, action) in builtins {
        if matches_palette_query(&q, title, desc, category) {
            entries.push(PaletteEntry {
                title: title.to_owned(),
                description: desc.to_owned(),
                category,
                shortcut,
                action,
            });
        }
    }

    // Open workspace tab switching.
    for other in sessions {
        if other.tab == active.tab {
            continue;
        }
        let proj = project_name(&other.cwd);
        let title = format!("Switch to {proj}");
        let desc = if other.title.trim().is_empty() {
            other.cwd.clone()
        } else {
            format!("{} · {}", other.title.trim(), other.cwd)
        };
        if matches_palette_query(&q, &title, &desc, "Workspace") {
            entries.push(PaletteEntry {
                title,
                description: desc,
                category: "Workspace",
                shortcut: None,
                action: PaletteAction::SwitchTab(other.tab),
            });
        }
    }

    // Skills, custom commands, and MCP prompts.
    entries.extend(skill_entries(active, &q));
    for c in &active.commands {
        let title = format!("/{}", c.name);
        if matches_palette_query(&q, &title, &c.description, "Command") {
            entries.push(PaletteEntry {
                title: title.clone(),
                description: c.description.clone(),
                category: "Command",
                shortcut: None,
                action: PaletteAction::InsertComposerText(format!("{title} ")),
            });
        }
    }
    for prompt in &active.mcp_prompts {
        let title = format!("/{}", prompt.name);
        if matches_palette_query(&q, &title, &prompt.description, "MCP") {
            entries.push(PaletteEntry {
                title: title.clone(),
                description: prompt.description.clone(),
                category: "MCP",
                shortcut: None,
                action: PaletteAction::InsertComposerText(format!("{title} ")),
            });
        }
    }

    if active.awaiting_decision() {
        entries.retain(|entry| {
            matches!(
                entry.action,
                PaletteAction::NewJob | PaletteAction::SwitchTab(_)
            )
        });
    }
    entries
}

fn skill_entries(active: &SessionState, q: &str) -> impl Iterator<Item = PaletteEntry> {
    active.skills.iter().filter_map(move |skill| {
        let title = format!("/{}", skill.name);
        matches_palette_query(q, &title, &skill.description, "Skill").then(|| PaletteEntry {
            action: PaletteAction::InsertComposerText(format!("{title} ")),
            title,
            description: skill.description.clone(),
            category: "Skill",
            shortcut: None,
        })
    })
}

fn matches_palette_query(q: &str, title: &str, desc: &str, category: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let clean = q.strip_prefix('/').unwrap_or(q);
    if clean.is_empty() {
        return true;
    }
    title.to_ascii_lowercase().contains(clean)
        || desc.to_ascii_lowercase().contains(clean)
        || category.to_ascii_lowercase().contains(clean)
}
