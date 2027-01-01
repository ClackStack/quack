# 06 — TUI

## Goals

- **First frame in under 50 ms** on a warm cache, measured from process start. Input is accepted immediately.
- Show the user what is loading, what is ready, and what failed, without blocking them.
- Stay smooth while streaming at hundreds of tokens per second, and when scrolling transcripts with thousands of messages.
- **Full-screen** (alternate screen) application, decided 2026-10-17. Configuration is done through **slash commands that open large modals**, as in most harnesses. Editing TOML by hand is always possible but never required for common tasks.
- Look and behave the same on Windows Terminal, iTerm2/WezTerm/Kitty/Alacritty/Ghostty, GNOME Terminal, and VS Code's terminal.

## Startup panel

The startup diagnostics (one row per subsystem, fed by `Event::StartupProgress`) live in the sidebar while it is open (140 columns × 24 rows and above), from the first frame until the user starts working: the first message, command, resumed session or accepted plan swaps the sidebar back to session details. The diagnostics never appear and vanish a moment later; they stay until they are no longer news. On narrower terminals the panel is drawn at the top of the transcript area instead, and `ui.startup_panel = "auto"` shows it only when something needs attention (a failed or needs-attention row), which also stays until the user starts working; a slow but clean start just leaves the status bar's "starting" spinner. `always` keeps the diagnostics up for the whole session, `never` hides them (the status bar still counts `! N startup issue(s)`).

```
 quack 0.1.0 · ~/src/project (main*)
 ✓ config        3 layers · 4 providers · 2 profiles                 12ms
 ✓ provider      corp-vllm · qwen3-coder (262k ctx)                  84ms
 ⠋ tokenizer     loading qwen3-coder.json
 ✓ instructions  AGENTS.md (2) · 5 skills · 3 commands               9ms
 ? compat        1 folder · /compat
 ⠋ mcp           github: starting · jira: ready (14 tools)
 ✗ lsp           rust-analyzer: not found on PATH  (disable: lsp.d/rust-analyzer.toml)
 – web_fetch     disabled (offline)
```

- Each row comes from `Event::StartupProgress`.
- A failed row shows the exact file to edit or delete. Enter on a row opens a detail view with the full error.
- A prompt submitted before the provider is ready is queued: `⏳ queued — waiting for provider`.

## Layout

```
┌ transcript (scrollable, virtualized) ──────────────────────────────────┐
│ › user message                                                        │
│ ● assistant text (markdown rendered)                                  │
│   ▸ thinking (collapsed, 1.2k tok)                                    │
│   ⚙ edit src/main.rs  +12 −3   ✓                         [d]iff       │
│   ⚙ shell cargo test  ✗ exit 101 (2.1s)                  [o]utput     │
├ todo (optional side pane, toggle) ─────────────────────────────────────┤
├ input ─────────────────────────────────────────────────────────────────┤
│ > _                                                                   │
├ status ────────────────────────────────────────────────────────────────┤
│ corp-vllm/qwen3-coder · qwen-code · ask · 41.2k/220k (88% cached) · 63 t/s │
└────────────────────────────────────────────────────────────────────────┘
```

Choice bars (2026-10-19) sit between the transcript and the input, taking rows from the transcript (the startup panel hides while one shows): the model's `ask_user` questions, and the plan review after a plan-mode turn. Both number their choices, preselect one, and keep the input live so the user can type an answer or a revision instead ([04](04-agent-loop-and-tools.md#plan-mode)).

The welcome duck and tips are the first block of the transcript, above startup
notices (including updates) and messages. They scroll away as the conversation
grows; Ctrl-Home returns to them. The welcome is not saved in session history.
The duck paddles once at launch when there is room, then rests; it does not
request redraws when scrolled out of view. Small panes show just the tips.

### Wide-terminal sidebar (2026-11-11)

At 140 columns × 24 rows and above, the right sidebar shows **Session**,
**Working folder** (with Git branch or short detached commit), **Model** (with
profile), **Context**, **Plan**, **Sub-agents**, **LSP**, **Skills**, and **MCP**, in that
order. Context shows token usage, the summarization threshold, generation speed,
and cache hits. The sidebar is 36 columns wide at 140, takes one of every four
columns past that, and stops at 48; the conversation always keeps at least 104.
Long values wrap within the sidebar with bounded height; long paths keep the
project folder visible. Missing Git metadata is omitted and unreported context
usage is labeled. Themes, `NO_COLOR` and ASCII mode apply to the sidebar too.

Sub-agents shows a spinner and step count while each `task` runs and a summary
when it finishes. At the start of a new turn (including `/compact`), the section
clears if every listed run has finished. The transcript and `/tasks` keep the details.
LSP shows active servers. Skills lists only skills loaded into the current
session (`/skills` lists all available skills). MCP shows used
servers first, including servers removed from configuration, followed by unused
servers. Open `/mcp` for connection status and controls. When the sidebar
overflows, use the mouse wheel over it or Alt-PageUp / Alt-PageDown to scroll
independently of the transcript.

When the model creates a plan (`Event::Plan` / `todo`), a **Plan** section
appears below Context with the completion count and percentage (`Plan · 1/3 (33%)`),
a duck-and-river meter, and the steps (done, active, pending). Steps wrap onto
up to two indented lines when the whole plan fits, or switch to one line per
step and window around the active/next step (with `+N earlier` / `+N more`) when
vertical space is tight. Completed plans remain visible at 100% until cleared
or a new session starts. To leave room for sections below it, the plan can
shrink to a heading with a plain meter and the current step. When the plan fits
in the sidebar, the one-line plan strip above the input steps aside (`/todo`
still expands the full list there); on small terminals without a sidebar, the
main-pane strip stays visible.

The strip and expanded checklist also use the river when there's room. On
narrow terminals, the strip drops the river to keep the count and step readable.
The river widens with the pane, and the duck moves to the terminal column
nearest the completed fraction, not on a timer. It reaches the right edge
only at 100%, and the strip stays visible until the plan clears. The river works
with ASCII and `NO_COLOR`, and behaves the same with reduced motion.

The folder and branch move out of the header, context/speed move out of
the status bar, and the one-line plan strip moves out of the main pane while the
sidebar shows them. Model and thinking level remain next
to each other in the status bar and the sidebar's Model section. Permission mode, sandbox warnings,
activity, approvals and diagnostics stay in the status bar. Resizing below either
minimum restores the single-column layout and its metadata. Popups and approval
bars use the conversation width; modals still use the whole screen.

`ui.sidebar = true` is the default. `/config set ui.sidebar false` (or the boolean
toggle in `/config`) applies immediately, and `/reload` follows file changes.
Title and context updates redraw the sidebar from existing engine events. Local
Git HEAD is refreshed off-thread every two seconds, including external checkouts;
neither drawing nor the first frame waits for the refresh.

Until the user starts working (first message, command, resumed session or accepted
plan), the sidebar's content is the startup diagnostics instead of the session
details, one row per subsystem; `/reload` brings them back while it re-runs startup.

Speed in the status bar: local and on-prem users care more about speed than dollars. The status bar shows the last response's generation speed (tokens per second, from server timings when reported, otherwise measured), and a details line in `/context` shows prompt processing time, time to first token and cache hits. Cost is shown only when the model is priced: by its provider file, or by the `pricing` its provider's models endpoint lists.

## Slash commands & modals

Typing `/` opens a completion popup above the input. It fuzzy-matches built-in commands, custom commands ([08](08-instructions-skills-commands.md)), skills and MCP prompts, and shows a one-line description for each. Ctrl-P opens the same list as a full command palette. Enter runs the command. Commands that need choices open a modal. Commands with arguments (`/title fix auth`) run directly.

### Thinking levels (2026-11-11)

`/thinking` opens a picker of the current model's `reasoning.efforts`, with its active
level marked and selected. `/thinking <level>` selects directly; `/thinking default`
restores `reasoning.effort` (or the server default when unset). Models without declared
levels show an explanation. The picker follows model changes while open, and unsupported
levels are rejected by the engine. `none`, when offered, is a real effort value distinct
from `default`.

`/models` lists each model's declared levels in its details pane (`thinking  low · high`),
so the cost and behaviour trade-off is visible before switching. Selecting a model that
declares levels opens the thinking picker as soon as the engine confirms the switch,
preselected on the model's effective level; `default` in that picker keeps the provider
file's configured effort. The picker opens once per selection and does not nag on resume,
reload or `/thinking` changes.

The engine applies selections between turns and remembers them per provider/model in
the session log. Model switches, planner switches, config reloads, forks and resume
retain the choices, and the last selection per model is also written to `state.toml`,
so a new session and the next start keep it; `/thinking default` is remembered as a
choice too, and a level the provider file no longer declares falls back to its default.
Changing effort leaves the system prompt, tools and conversation intact. The toolbar shows, for example,
`openai/sol · high thinking`; the sidebar's Model heading shows the same level without
taking an extra row from context usage. `Ctrl-T` and `/thinking show|hide` still control
reasoning visibility independently.
Custom levels whose names overlap visibility commands can be selected in the picker
or with `/thinking level <level>`.

### Modal framework

All configuration UIs share one modal widget, so they look and behave the same:

```
┌ Models ─────────────────────────────────────────────── [Session] [Default] ┐
│ filter: qwen_                                                              │
│ ┌ list ───────────────────────────────┐ ┌ details ───────────────────────┐ │
│ │ corp-vllm                    ● ready│ │ Qwen/Qwen3-Coder-480B-A35B     │ │
│ │ ▸ qwen3-coder        262k  qwen-code│ │ provider   corp-vllm           │ │
│ │   qwen3-4b            32k  generic  │ │ protocol   openai-chat         │ │
│ │ local-llama                  ● ready│ │ context    262,144 (max out 32k)│ │
│ │   qwen3-coder-30b    128k  qwen-code│ │ profile    qwen-code (auto)    │ │
│ │ novita                    ✗ no key  │ │ tools      native · qwen3-xml  │ │
│ │   glm-4.6            200k  cc-style │ │ reasoning  none                │ │
│ │                                     │ │ file  ~/.config/quack/ │ │
│ │                                     │ │       providers.d/corp-vllm.toml│ │
│ └─────────────────────────────────────┘ └────────────────────────────────┘ │
│ ↑↓ move  ⏎ use for session  ^D set default  ^E edit file  ^R refresh  esc  │
└────────────────────────────────────────────────────────────────────────────┘
```

- **Size**: about 90% × 85% of the terminal, centred. Below 80×24 it switches to a full-screen single-column layout, with the details pane shown on a separate view.
- **Parts**: title, optional tabs, a filter line (always focused, so typing filters straight away), a list pane, a details/preview pane, and a footer listing the key bindings.
- **Shared behaviour**: fuzzy filter (`nucleo`), ↑/↓ or j/k to move, Tab to switch panes or tabs, Enter for the main action, Esc to close (or go back one level), `?` for help on that modal.
- **Edit file** (Ctrl-E) opens the item's backing TOML file in `$EDITOR`. The file is hot-reloaded when the editor exits.
- **Writes go through `toml_edit`**, so comments and formatting are preserved. Every write asks for a **scope** when more than one applies: *Session only* / *Project* (`.quack/`) / *User*. The system layer is never written from the UI.
- **Policy-locked values** show a 🔒 (ASCII: `[locked]`) with the locking file, and can't be edited.
- **Async data** (model discovery, MCP status) streams in. Rows show a spinner until they are ready, and the modal never blocks.
- Modals are pure views over engine state plus Ops, so headless and ACP clients get the same operations through the protocol.

### Command catalogue

| Command | Aliases | Opens / does |
|---|---|---|
| `/models` | `/model` | Models modal (above). Switch for session (`Enter`), or press `Ctrl-S` to set the model's default role (**Large** `[model] default`, **Small** `[model] small`, or **Both**, plus clearing configured defaults; `/models default [large\|small\|both] <provider>/<model>` and `/models small <provider>/<model>` run directly), with `large` / `small` / `both` badges shown on configured models. Changing the large default (`model.default`) also switches the active model immediately when the open session has no activity yet. A model with `reasoning.efforts` shows its levels in the details pane and asks for one right after the switch (2026-11-11, 2026-11-16) |
| `/providers` | | Show provider health, connection settings (HTTP version and proxy routing), and models in one list, even when a server is unreachable. Press `Enter` to replace a provider's API key (or edit connection settings when it has no key), or `Ctrl-S` to edit connection settings for any provider. Use `/setup` to add a provider. |
| `/key` | | `/key <provider>`: replace a provider's API key, for example after rotating it (a hidden prompt). A key in the OS credential store is replaced under its own name and the provider file stays as it is; a key read from elsewhere (`env`, `file`, `cmd`, a value) moves to the store, and the provider file in the user layer is pointed at it. Providers in use take the new key at once: clones of a `Provider` share its headers, so a running turn and the planner pick it up too. With no argument it opens `/providers`, where Enter on a provider with a key does the same, as Ctrl-S does on a ready hosted service in `/setup` (2026-10-22) |
| `/setup` | | Find model servers on this machine (loopback ports only) and add one: one row per server and model, Enter writes `providers.d/<id>.toml` to the user layer and switches to the model. Tabs for hosted services (enter the key; it goes to the OS credential store) and any server by its URL. Opens on its own when startup ends with no model ([14](14-packaging-and-distribution.md#setup-in-the-tui-2026-10-20)) |
| `/profiles` | `/profile` | Each profile rendered for the current model: system prompt, tool names, edit format, and which one `auto` picks. Enter switches the session (`/profiles <id>`, `/profiles auto`), Ctrl-S saves `[model] profile`. Built 2026-10-18; pinning per model and the token cost are still to do |
| `/resume` | `/sessions`, `/session` | Session browser for this project (Tab switches to all projects): title, age, turns, model, preview pane with the transcript head. Actions: resume, fork, rename, export, delete (with confirmation) |
| `/new` | `/clear` | Start a fresh session (the current one stays saved) |
| `/rewind` | (Esc Esc) | Pick an earlier user message. Choose conversation / files / both |
| `/undo` | | Revert the last mutating tool call's file changes (including mutating shell commands via private shadow git snapshots) |
| `/diff` | (Ctrl-D) | Review net changes. ↑/↓ select files on open; Tab switches between the file list and scrolling the selected diff. On narrow terminals only the focused pane is visible. |
| `/fork` | | Branch the session from here. `--worktree` runs the branch in its own git worktree ([07](07-sessions-memory-checkpoints.md#parallel-sessions-in-worktrees)) |
| `/edit` | | Enter Edit without changing approvals; optionally send a task |
| `/plan` | | Read/search only; propose changes and exact tests, then review to implement or keep planning ([04](04-agent-loop-and-tools.md#plan-mode)) |
| `/bundles` | | Installed bundles with their contents; turn each on or off ([08](08-instructions-skills-commands.md#bundles)) |
| `/title <text>` | | Rename the session |
| `/export [md\|json]` | | Write transcript to a file |
| `/compact [focus]` | `/summarize`, `/summary` | Compact now, with optional focus instructions |
| `/context` | | Context breakdown modal: segments, tokens, prunable items, cache state; actions: prune now, drop an item |
| `/config` | `/settings` | **Settings editor**: tabs mirror `config.toml` tables (Model, UI, Context, Tools, Permissions, Memory, Sessions, Network). Each row shows the effective value, its source layer and a description from the JSON Schema. Edit inline with type-aware widgets (toggle, enum picker, number, string, list); `Ctrl-L` toggles user config vs `.quack/config.toml` |
| `/scope` | `[user\|project]` | Show or switch the TUI write scope between user config and project `.quack/` (built 2026-11-14) |
| `/permissions [ask\|allow]` | | Ask/Allow approval picker, keeping Plan/Edit, plus allow/ask/deny rule lists per layer; add/remove rules; shows the compiled-in deny floor (read-only). Yolo stays under `/yolo`; an active legacy policy is named in the tab title |
| `/mcp` | | MCP servers: state, tool count, token cost, deferred flag, logs. Actions: restart, enable/disable, add server, OAuth sign-in/out (`/mcp login <id>`, `/mcp logout <id>`) |
| `/lsp` | | LSP servers: state, indexing progress, diagnostics count; restart, enable/disable |
| `/skills` | | Skill list by layer; view SKILL.md; enable/disable; invoke |
| `/commands` | | Custom commands from each layer's `commands/` folder: name, arguments, description, file (built 2026-10-18). Typing `/<name> args` runs one |
| `/memory` | | Memory browser: global/project tabs, view, edit, delete, open folder |
| `/hooks` | `[configure\|test\|toggle <id>]` | Hook connections, masked credentials and explicit access checks. Enter opens bundle-defined setup, Ctrl-S toggles from the list; inside setup Ctrl-S saves and Ctrl-E saves and enables. Applies after the running turn without restarting other services. Custom hooks retain their direct toggle command. See [16](16-hook-setup.md). |
| `/instructions` | | The AGENTS.md files in the system prompt, then those attached to tool results so far, each with its size and text (built 2026-10-18). Opening in an editor is still to do; `/init` generates one |
| `/init` | | Generate AGENTS.md for this repo |
| `/todo` | | Expand the plan line above the input into the whole checklist, and back (built 2026-10-18; above the input rather than a side pane, so it works at any width) |
| `/tasks` | | Sub-agent runs of this session, newest first: model, state, each call and the report (built 2026-10-19). Under a running `task` line the transcript shows the agent's last steps |
| `/theme` | | Theme picker (`auto`, `dark`, `light`) or `/theme <name>`, saved to `[ui] theme` and applied live (built 2026-11-08) |
| `/keys` | | Opens `/help` on the `Keys` tab (built 2026-11-08) |
| `/doctor` | | Runs `quack doctor` checks, shown as a modal report |
| `/stats` | | Session usage: tokens sent and received, cache hits, cost (when priced), where the time went (model, tools, approvals, between turns), latency and speed, per-tool calls and failures. Drawn with ratatui charts: figure tiles, bars, meters, per-request sparklines (the engine keeps the last 200 requests) and a line of the running cost |
| `/egress` | `/network`, `/net` | Session outbound network ledger (`Ledger` and `Fetches` tabs): summary tiles plus every provider request, MCP HTTP call, `web_fetch` page, redirect hop, and block recorded in `EgressLedger` |
| `/reload` | | Read config, providers, MCP servers, instructions and skills again, keeping the conversation ([01](01-configuration.md#hot-reload)) |
| `/trust` | `[trusted\|settings-only\|ignored]` | Decide whether this repo's `.quack/` loads; opens on its own when a decision is needed ([01](01-configuration.md#as-implemented-2026-10-18)) |
| `/copy` | | Copy the last response (or pick a code block) to the clipboard. Implemented as `/copy [code]` through both OSC 52 (works over SSH) and the local OS clipboard helper (`wl-copy`, `xclip`/`xsel`, `pbcopy`, PowerShell `Set-Clipboard`, plus `tmux load-buffer -w` fallback inside tmux) so terminals without OSC 52 such as GNOME Terminal work out of the box |
| `/probe` | | Run a live synthetic tool-calling probe against the active model to verify structured tool calling vs text fallback |
| `/gui` | | Hand off this workspace and session to `quack-gui` |
| `/help` | `?` | Commands and keys |
| `/quit` | `/exit` | Quit |

Built-in commands are implemented in code. Custom commands with the same name are rejected, with a warning naming the file.

### Other modals

The **approval dialog** shows a diff view for edits (side-by-side at 160 columns or wider), a command preview for shell calls with the parsed sub-commands highlighted, and the actions *once / session / always (choose scope) / deny / deny with feedback*. The **startup detail** view opens when you press Enter on a startup panel row.

## Input editor

- Multi-line with Shift-Enter / Alt-Enter for newlines. Ctrl-J also works, for terminals that can't distinguish Shift-Enter. The kitty keyboard protocol is enabled when supported.
- History (↑/↓), persisted per project in `<sessions>/<project-key>/history.jsonl` (up to 100 entries, JSON-encoded per line so multi-line prompts round-trip cleanly; written only when a prompt is submitted so starting and quitting leaves nothing behind; built 2026-11-08).
- `@` fuzzy file completion (via `ignore` walker on `spawn_blocking` after the first frame + `nucleo` matcher, completed in-place with Tab or Enter; built 2026-11-08), `/` command completion (built-in + custom commands + MCP prompts + skills).
- Bracketed paste. Large pastes collapse into a `[pasted 340 lines]` chip that expands on demand. Image paste and drag-drop paths attach images when the model supports vision. As implemented (2026-10-24): a paste whose every path is an existing image file attaches them — the drag-drop case — while anything else inserts as text. Paths split like a shell reads them (quotes group, a backslash escapes outside Windows), a whole paste with bare spaces is tried as one path, and `file://` URLs are percent-decoded. Only the headers are read when attaching (files over 3 MB are refused then); the engine encodes them when the turn is sent. Commands that send a turn (skills, custom commands, `/plan <task>`) take the attachments; other commands leave them waiting. Attachments show as a chips line above the input (`[image] name 1024x768 · …`, Backspace on empty input removes the last), and Enter with attachments but no text sends them alone.
- An external editor (Ctrl-G opens `$EDITOR` / `%EDITOR%` / `notepad`) for long prompts.

## Rendering performance

- **Redraw coalescing**: engine events mark the UI dirty. A frame ticker redraws at most every 16 ms (60 fps), and only when dirty. Streaming deltas append into a buffer and never trigger an immediate draw.
- **Virtualized transcript**: each message caches its rendered `Vec<Line>` keyed by width. Only visible messages are laid out. A resize invalidates layout lazily.
- **Incremental markdown**: during streaming, only the trailing open block is re-parsed. Earlier blocks are frozen.
- **Highlighting**: `tree-sitter-highlight`, reusing the compiled grammars. Highlighting runs off-thread for large code blocks, which render plain first and are highlighted when ready.
  - *As implemented (2026-10-21)*: `quack-tui/src/highlight.rs` keeps a cache of highlighted runs keyed by language and code. `draw` only reads it. The app fills it from `AssistantDelta`, `AssistantRewrite`, `SessionResumed` and `/reload`, for closed fences only (`markdown::code_blocks`), so a block still streaming in stays plain. A block is highlighted on the spot when it is under 8 KiB and its language's queries are already compiled. Otherwise it goes to `spawn_blocking` (the first block in a language compiles its queries, about 25 ms on average in a release build) and comes back over a channel the event loop selects on. Blocks over 256 KiB stay plain. Fence tags map to languages by name or extension (`rust,ignore`, `py`, `sh`). Colours come from the theme's existing styles (`Theme::syntax`), so light, dark and `NO_COLOR` follow. Diffs and tool output are not highlighted yet.
- **No blocking I/O on the render path.** Everything goes through the engine or a background task.
- **Markdown tables**: GFM tables rendered with column alignment (left/center/right), proportional width budget allocation with word-wrapping within cells, and an ASCII fallback.

## Keybindings

Defaults are listed in `quack keys --print`. Users override them in `config.toml [keys]`. Notable defaults: Esc interrupts the turn (double Esc opens the rewind picker), Ctrl-C clears input or interrupts, and a second Ctrl-C quits. Shift-Tab toggles Plan/Edit, keeping Ask/Allow approvals; Ctrl-Y toggles Ask/Allow approvals, keeping Plan/Edit; clicking either mode pill in the status bar toggles it directly without touching the input box; and Ctrl-T shows or hides the model's thinking (`/thinking show|hide`). PageUp/PageDown and Shift-Up/Down scroll the transcript, Ctrl-Home/Ctrl-End jump to its top and bottom, and the todo pane is toggled with `/todo`.

When scrolled up, the transcript shows the number of lines below and how to
jump back. Narrow panes use `↓ 18 lines · Ctrl-End`, then `Ctrl-End` alone if
needed. The hint never covers the scrollbar or clips the shortcut.

## Themes

- `auto` detects light or dark background (OSC 11 query with timeout; `COLORFGBG` fallback).
- Themes are TOML files in `themes/`. Two are compiled in (dark, light) because a broken theme must not break the UI. Others ship in defaults.
- Colour depth is detected (truecolor / 256 / 16), and themes are down-sampled to match.
- `NO_COLOR` is honoured.

## Windows terminals

- crossterm reports both **Press and Release** key events on Windows. Filter to `KeyEventKind::Press` (and `Repeat`) everywhere. This is a common ratatui bug.
- Supported: Windows 10 1809+ and Windows 11, on x64 and ARM64. VT processing is required. On legacy conhost without VT, print a clear message suggesting Windows Terminal.
- Unicode width: use `unicode-width` and avoid ambiguous-width glyphs in chrome. Provide `ui.ascii = true` for fonts that lack box-drawing or spinner glyphs.
- Window title: the reply duck and the session title (`_(•)> fix the login bug`, or `_(•)> quack` before the first prompt), led by the thinking glyph while a turn runs and `?` when an approval or question waits. The engine sends `Event::SessionTitle` whenever the title changes (first prompt, `/title`, `/new`, `/resume`, `/fork`). quack saves the user's title on the xterm title stack at start and restores it on exit; terminals without the stack keep quack's title until something else sets one. `ui.terminal_title = false` leaves the title alone; `/config set ui.terminal_title false` applies it at once, as does `/reload`.
- Clipboard: writes both OSC 52 (instant, works over SSH) and the local OS clipboard helper (`wl-copy`, `xclip`/`xsel`, `pbcopy`, PowerShell `Set-Clipboard` on Windows/WSL, and `tmux load-buffer -w` fallback inside tmux) on a serialized background worker with no extra dependencies.
- Mouse: on by default (`ui.mouse = true`): the wheel scrolls the transcript and a left click places the input cursor. Capture breaks native text selection in most terminals, so quack selects itself (`select.rs`): a drag in the transcript or the input marks the text, and letting go copies it to the system clipboard and through OSC 52, with "copied N chars" kept visible in the status bar even while a turn runs. The selection is kept in content rows and pins the viewport while streaming so text stays put under the cursor (dragging past the top or bottom edge scrolls along). Copied transcript text leaves out each row's lead (duck, `›`, tool icon) and the indent the rows share; input text keeps its real line breaks, not the wrapping. Any key, click or resize clears it (standalone modifier presses leave it intact); `Ctrl-Shift-C` (plus `Super-C` / `Ctrl-Insert`) copies an active selection and never interrupts a running turn, and `Ctrl-C` while a selection shows copies it again instead of interrupting. Shift-drag still gives the terminal's own selection, and `ui.mouse = false` turns capture off live (`/config set ui.mouse false` or `/reload`).

## Accessibility

- `ui.reduced_motion` replaces spinners with static indicators and keeps the welcome duck at rest.
- A screen-reader-friendly mode (`--plain`) disables the alt screen and box drawing, and prints linear output, close to headless text mode with input.

## Testing

- `ratatui::backend::TestBackend` + `insta` snapshot tests for every widget and overlay at 80×24 and 200×50.
- Scripted UI tests: feed a recorded Event stream and keystrokes, then snapshot the frames.
- A startup time check in CI ([13](13-testing-and-evals.md)).

## Open questions

- Text selection in full-screen mode: resolved 2026-10-22, in-app drag-to-copy (see Windows terminals above).
- Should we support a split-pane diff view (side-by-side) for approvals on wide terminals? Proposed: yes, automatically at ≥160 columns.

### Config layer paths (2026-11-10)

The `/config` Layers tab shows status beside each layer and a wider details pane
with the selected file path. The panes have a one-column gap on wide terminals
and stack on narrow terminals. Enter copies the full path through the terminal’s
OSC 52 clipboard support and keeps the modal open. Layers without a file path
have no copy action.

### Project `.quack/` writes and scope toggle (2026-11-14)

The TUI exposes user vs project (`.quack/`) write scope across settings, defaults,
extensions, and `always allow` approvals: `Ctrl-L` toggles scope inside `/config`,
`/models`, `/profiles`, `/theme`, `/bundles`, `/hooks`, `/mcp` (list and add
prompts), and approval bars (`A` saves into trusted/settings-only `.quack/` or user
`config.toml`); `/scope [user|project]` sets the default write scope, and command
forms accept `--project` or `--user` (`--user`/`--project` flags).
