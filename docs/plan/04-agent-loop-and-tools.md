# 04 — Agent Loop & Tools

## Turn lifecycle

```
Op::UserTurn
  │
  ├─ 1. expand input: @file mentions, /command templates, pasted images
  ├─ 2. build request: profile.render(history, tools)  → ChatRequest       (03)
  ├─ 3. budget check: context.plan(request)  → maybe prune/compact first    (05)
  ├─ 4. adapter.stream(request)                                            (02)
  │      └─ emit AssistantDelta / ReasoningDelta / ToolCallBegin as they arrive
  ├─ 5. on finish:
  │      ├─ no tool calls          → TurnComplete
  │      └─ tool calls             → 6
  ├─ 6. for each call: profile maps name/params → internal call
  │      ├─ permission engine: allow / deny / ask (ApprovalRequest)         (11)
  │      ├─ pre-tool hooks                                                  (11)
  │      ├─ execute (parallel for read-only, sequential for mutating)
  │      ├─ post-tool hooks, LSP diagnostics collection                     (10)
  │      └─ format result via profile, append to history
  ├─ 7. persist events to session log                                      (07)
  └─ 8. loop to step 2 until: no tool calls | max_steps | interrupt | fatal error
```

### Plan mode

The [user guide](../modes.md) covers the controls, combinations and migration from older settings.

Work mode (`plan` / `edit`) and approval policy (`ask` / `allow`) are independent (2026-11-11). New sessions default to Plan + Allow (2026-11-27). The TUI and desktop settings write `[permissions] work_mode` and `mode`; the CLI takes `--mode plan|edit --approvals ask|allow`, and the old `--permission-mode` flag remains an alias. Standard pickers and CLI help offer only Ask/Allow. `/yolo` and `--yolo` remain explicit shortcuts. `full-auto` remains an alias for `allow`; older `auto-edit` and `read-only` settings keep their behavior but are compatibility-only. Active legacy values stay visible until the user chooses Ask or Allow, without silently granting additional access. Ask with scoped edit allow rules covers automatic edits; Plan covers read/search-only work.

| Work mode | Ask | Allow |
|---|---|---|
| Plan | Read/search; unapproved tools ask; changes and tests are refused | Read/search automatically; changes and tests are refused |
| Edit | Unapproved edits and commands ask | Tools run automatically within configured permissions |

- Plan only reads and searches. It refuses edits, memory writes, test/build commands, arbitrary scripts, mutating MCP tools and mutating agents **before** allow rules, session approvals or yolo. Read-only shell arguments are checked too (for example `git branch new-name`, `git log --output=...`, `find -fprintf` and `rg --pre` do not qualify). Permission rules and OS sandboxing remain separate layers; MCP read-only hints are server declarations, not an OS guarantee.
- Every plan-mode user message includes a request to present the exact proposed test commands and what each verifies, even with a profile's custom `plan.md`. Proposed steps stay pending; tests are not executed during planning. If no tests apply the model should explain why. This request lives in user history, keeping the system/tools prefix stable across turns and on resume.
- `/plan [task]` enters Plan; `/edit [task]` enters Edit. Shift-Tab toggles Plan/Edit while preserving approvals. `/permissions ask|allow` changes approvals while preserving work mode. `/yolo` also preserves work mode; its sandbox and approval bypass never authorizes a Plan mutation.
- A ready plan is an explicit submission: the model is asked to put `<proposed_plan>` and `</proposed_plan>` on their own lines around the final Markdown plan. A single complete, nonempty block on a successful Plan-mode turn emits `Event::PlanSubmitted` before `TurnComplete`, even when the tags touch the plan text or surrounding prose. Tags in code examples aren't submission markers. `Event::Plan` still tracks checklist progress independently. This needs no additional model call and does not rewrite provider history; the interactive transcript hides the tags (including non-submitting `<proposed_plan>` blocks emitted in Edit mode, commentary, or alongside tool calls, logged with `plan_markup` for resume) while preserving surrounding prose, whereas a handoff uses only the plan body.
- On Responses routes, a final-answer item with validated message boundaries is parsed separately from progress commentary. Draft tags and Markdown in commentary don't determine whether the final answer is a submitted plan. The original message phases are kept for provider replay.
- When replaying a saved conversation, standalone plan tags wrapped around a whole tool-free assistant reply or its final-answer item render as Markdown even if the log has no `plan_submitted` flag. This changes only the displayed transcript: the raw reply stays in provider history, and replay does not reopen approval. Tags in code examples or partial wrappers stay literal.
- The TUI shows separate work-mode and approval pills. The review bar only opens for a submitted plan, not a plain answer, an old checklist, an Edit turn, or `/compact`. It shows unfinished checklist steps updated on that turn, if any, and offers **Implement plan · <policy> approvals**, **Implement plan (fresh context) · <policy> approvals**, or **Keep planning**. Typing submits a revision; Esc keeps planning. `/plan accept` also works as a manual fallback for an unmarked plan. Implementing (`Op::AcceptPlan { mode, clear_context }` with an empty legacy `mode` field) switches to Edit, keeps approvals, performs a handoff brief when `[model] planner` is set or `clear_context` is true, and submits the implementation turn. `/plan off` leaves without executing the plan.
- `Op::SetWorkMode` and `Op::SetApprovalPolicy` are typed operations. `Event::ModeChanged` reports both authoritative values. The old string operation/notification remain for compatibility: `plan`/`edit` change work mode; other values change only approvals.
- The session log records both settings as `mode`; reload/resume restore them under the current policy, never restoring remembered per-call approvals. Locking `permissions.work_mode` to Plan prevents switching to Edit or accepting the plan; entering Plan remains possible when the configured default is locked to Edit because it only narrows access. The existing approval-policy lock and maximum continue to apply independently.

### Planner / editor split

`[model] planner = "<provider/model>"` (optional) lets a larger model write the plan and the default model carry it out, or the reverse (a hosted model edits from a plan written by an on-prem one). The planner gets only read-only tools. This builds on the existing `small` role; nothing changes when `planner` is unset.

As implemented (2026-10-19): each model has its own server-side prompt cache, so the two must not take turns on one conversation, since every switch would re-send everything uncached. There is one handoff instead:
- Entering plan mode builds the planner's setup (its own profile, prompt and tools) and keeps the session's own setup aside. Turns wait for it. The planner reads the whole conversation once, uncached, and then caches its own steps. The todo list is shared, so the checklist it writes carries over. `/models` and `/profiles` switches keep the todo list too.
- `Op::AcceptPlan { mode, clear_context }` (the review bar, `/plan accept`, and `/plan accept fresh`) leaves plan mode and puts the session's model back. When `[model] planner` is set or `clear_context` is true, the messages added since plan mode's first turn are replaced by one brief (`quack-core/src/handoff.rs`): the user's requests (without the plan-mode request), their `ask_user` answers, and the last plan reply. The brief is sent as the next turn. The session model's next request extends its own earlier request with the brief, so its cache holds, and planning exploration stays out of implementation context. `/plan off` and Shift-Tab go back without a brief, and the planning messages stay in the history.
- The session log gets a `handoff` record (`to`: the history length to cut back to). The brief follows as an ordinary `message`, so a resume rebuilds the same history. The transcript keeps the planning. `model_switch` records carry a `role`.
- A new session uses the configured work mode. A saved session restores both controls and, if still in Plan, uses the planner again. A `planner_start` record preserves the handoff boundary across reload/resume, so accepting still gives the editor one brief. If the planner cannot load, the session's own model plans, with a warning.
- `quack eval --planner <provider/model>` runs each task in plan mode on the planner and accepts only an explicit submission for that turn, so the split can be compared with either model alone (the result file and `scripts/eval-table.py` carry a `planner` column). Tested with the mock server in `core/tests/planner.rs` and `exec/tests/eval.rs`; not yet measured live.

### Sub-agents

As implemented (2026-10-19, ahead of M3; runaway limits raised 2026-11-23): the `task` tool starts an agent from `agents.d/<id>.toml` (`description`, `prompt`; optional `tools`, `read_only`, `model`, `max_steps` defaulting to 250; schema `agent.json`). The bundle ships `explore` (read-only search: `read`, `list_dir`, `glob`, `grep`, `index`, `lsp`, `shell`; `model = "small"`, `max_steps = 250`) and `general` (every tool, `max_steps = 500`). With no agents the tool is not offered; a project's `agents.d` loads only when the project is trusted.
- **Running one.** `task` (in `quack-tools`) sends a `TaskRequest` over `ToolCtx.spawn`, the way `ask_user` sends questions, and `run_call` runs it with `agent::run` (`quack-core/src/agent.rs`): an ordinary `turn::run` on a fresh history, with the parent's turn id, its approvals table and its cancellation. Only the final reply goes back, as `Report from the <id> agent: …`; a run that stops early (interrupted, step limit, provider error) returns an error with the last thing the agent said.
- **Its setup.** Built on first use from the model's setup and kept for the session per (agent, parent model, parent profile), so each agent's prefix stays cached from run to run: the profile's system prompt plus the agent's `prompt`, the parent's tool surface (same names and shapes) cut to `tools`, and never `task` or `ask_user`. Edit tools are dropped for read-only agents, and MCP tools come only with `tools = []` or `"mcp"`. `model = "small"` uses `[model] small`; a model that cannot load falls back to the turn's model with a warning. Each agent has its own `Plan`, so its `todo` calls never touch the parent's checklist.
- **Permissions.** Read-only agents run on a copy of the session's permissions with plan mode's rules (edits refused, only reading commands). Others share the session's permissions, so "allow for this session" carries over both ways, and their edits get undo points under the parent's turn. In plan mode `Subject::Agent { read_only: false }` is denied, so only explorers run there; the plan request (`plan_note` in `engine.rs`) points the planner at them when any are installed.
- **Concurrency.** Consecutive `task` calls for read-only agents in one reply run together (`join_all`); results go back in call order. Others run one at a time. A per-turn lock shows one approval or question at a time.
- **Unattended exploration.** With `read_only = true`, `unattended = true` skips actions that need approval and blocks Secret Shield prompts. The report lists what was skipped. Shipped `explore` opts in.
- **Events.** A run's events reach clients wrapped in `Event::Agent { id, inner }` between `AgentStarted` (with the `task` call id) and `AgentFinished`. Approval requests are not wrapped, so every client answers them unchanged; sub-agent call ids are prefixed with the run id (`general-1/call_0`) so they never collide with the parent's. Their usage counts in `/stats`. `UserPrompt` and `TurnEnd` hooks do not run for sub-agents; tool hooks do.
- **The plan.** `task` takes `todo` (an item's number or text): the item goes `in_progress` when the agent starts and `done` when it finishes, or back to `pending` if it fails. `Event::Plan` reports every change to the checklist (from `todo` or `task`), which also fixes the TUI's plan strip for profiles that rename `todo`.
- **Session log.** Each run writes `agents/<run>.jsonl` in the session folder, and the parent's log gets an `agent` record (replay skips it) and an `agent_usage` record per request the agent makes, so `/stats` after a resume counts the agents' tokens and cost as the live session did. Resume needs nothing more: the parent's history holds the report.
- **TUI.** Under a running `task` line, the agent's last steps; when done, the start of its report. `/tasks` lists every run of the session (newest first) with its model, state, each call and its text. Runs are kept in the client, so `/tasks` starts empty after `/resume`.
- Tested with the mock server in `core/tests/agents.rs` (report, plan ticking, plan-mode refusal, parallel runs, approvals, prefix stability of the agent's own requests). Not yet run against a live model or measured with `quack eval`.

### Loop guards

- `agent.max_steps` (default 250), configurable. When reached, the loop pauses and asks the user whether to continue.
  As implemented (2026-11-11): the turn emits `Event::StepLimitReached` and waits; `Op::ContinueTurn` answers it (`true` grants another `max_steps` calls, anything else or an interrupt ends the turn as `step limit reached`). The TUI shows a numbered choice bar (keep going / stop, or type a redirect, which stops the turn and sends the message); `quack exec`, evals and ACP answer stop, so unattended runs keep the old behaviour. Sub-agents never ask: they stop at their own limit and report back to the model that called them. The decision is recorded as a `step_limit` record in the session log.
- **Repetition detection**: the same tool call with identical arguments three times in a row, or the same failing edit twice, injects a short system note ("this call has failed N times; try a different approach"). A further repeat pauses the loop. Small models get stuck in loops often, so this matters.
- **Empty response handling**: a response with no text and no tool calls is retried once with a nudge, then surfaced to the user.
- **Malformed tool call**: the parse or validation error goes back to the model as a tool result. After three consecutive parse failures, the turn switches to `text` tool-calling mode, if the profile allows it, and records that decision for the session.

### Progress, verification, and declarative runtime guards

Runtime nudges are governed by resolved `Guards` (`defaults → profile [guards] → config [agent.guards]`): `enabled`, `repeat_limit` (default 3), `cycle_max_doses` (default 2), `shell_patch_max_doses` (default 1), `verification_max_doses` (default 1), and `require_new_test` (default `true`). Guards add zero tokens to the opening prompt and fire only on watched failure states.

`progress.rs` tracks bounded fingerprints within a turn. Repeating a sequence of 2–6 reads or failures with unchanged results adds advice up to `cycle_max_doses`. When a shell command modifies workspace code files directly (detected by shadow-git) while the active profile exposes a dedicated edit tool, `progress.rs` counts `shell_patches` and injects at most `shell_patch_max_doses` reminders pointing to the edit tool. `Event::TurnProgress` reports counters, not command text.

`verification.rs` heuristically recognises completed foreground checks by command and exit status—allowing safe `cd <dir> &&`, leading `KEY=VALUE` / `env` prefixes, and trailing `2>&1` while rejecting exit-masking operators (`||`, `;`, `|`, subshells, file redirects). A successful code edit invalidates earlier evidence. If the latest check is missing, stale or failed—or, when `require_new_test = true`, if existing checks passed after non-trivial production edits (`>= 2` production files or production edits) with no recognised test-file or inline test update—`turn.rs` can add up to `verification_max_doses` reminders per editing turn asking for a relevant check or a falsifying test input that fails under the broken behavior. This requires a top-level, non-planning turn with shell access and a step left in the current budget.

### Fresh-session self-review and bounded repair (`/review`, 2027-01-01)

`quack-core/src/review.rs` (`Op::StartReview { scope, repair }`, `Op::CancelReview`, `Event::ReviewUpdated`) runs the active session's own model in a fresh read-only context (`WorkMode::Plan`, no edit/write/task/ask tools, 25-step cap, own `agents/review-<n>.jsonl` log, usage counted in `/stats`) pre-loaded with a model-agnostic review packet: the original request(s), the collapsed net diff (falling back to `git diff HEAD` + untracked files when checkpoints are disabled or empty), named behavioral failure invariants, and a fixed `<review_verdict status="pass|defects">` XML format. Because the review runs in an isolated context, it never pollutes the main conversation history or KV prefix cache. When `repair = true` (`/review fix`, `quack exec --self-review`, `quack eval --self-review`) and confirmed defects are returned in Edit mode, the engine launches at most **one** bounded repair turn in the main session.

### Concurrency

- A tool declares `kind: ReadOnly | Mutating | Interactive`. Consecutive read-only calls in one response run in parallel (bounded by `max_parallel_tools`, default 8). Mutating calls run in order. Results are appended in the order the model issued the calls.
- Interrupt (Esc/Ctrl-C in the TUI) cancels the HTTP stream and any running tools. Partial assistant text is kept in history, marked as interrupted.

### Queued input & mid-flight steering

As implemented (2026-12-02): while a turn is running the user can type in both the TUI and desktop GUI:
- **Enter**: queue the message as the next turn (`Op::UserTurn` -> `Event::TurnQueued`).
- **Steer (`Op::Steer`)**: start input with **`!`** while running (e.g. `!edit v2 instead`, with a live hint and accent border/badge in the composer), or press `Tab` to toggle `Queue` ↔ `Steer`, or press `Ctrl-G` (TUI) / `Ctrl+Enter` / `Cmd+Enter` (GUI / enhanced terminals), or run `/steer <text>` (`/whisper <text>`). Multiple steers arriving during a tool batch coalesce cleanly and are injected at the next safe tool-result boundary (or right before turn completion if no tool calls remain) as a `Message::Nudge` after scanning through Pre-Egress Secret Shield (`guard_egress` + `guard_session_and_history`), preserving KV prefix stability, sealed replies, and `current_turn` reasoning. Applied steers emit `Event::SteerApplied` and persist `steer_text` for `ReplayItem::Steer` on `/resume`. If no steerable turn is running when `Op::Steer` arrives, the engine falls back seamlessly to a normal user turn.

## Internal tool registry

Internal tools have stable internal names and schemas. Profiles map onto them ([03](03-model-profiles.md)).

| Internal tool | Kind | Purpose |
|---|---|---|
| `read` | ReadOnly | Read a file or line range. Large files return a tree-sitter skeleton plus a hint, not full contents ([05](05-context-management.md)) |
| `index` | ReadOnly | Tree-sitter skeleton of a file or directory: symbols with line ranges (maki-style) |
| `view_image` | ReadOnly | An image file (png, jpeg, gif, webp, ≤ 3 MB) as vision input: a caption in the result, the pixels as `ToolOutput.images`. Offered only when the model sets `vision = true` ([02](02-providers.md#vision-2026-10-24)) |
| `glob` | ReadOnly | In-process file discovery via `ignore` + `globset`. Respects .gitignore |
| `grep` | ReadOnly | In-process Rust regex or literal search. Results capped, grouped by file, with optional context lines. No shell `rg` or `grep` required |
| `list_dir` | ReadOnly | Shallow tree, capped |
| `write` | Mutating | Create or overwrite a file |
| `edit.str_replace` | Mutating | Single replacement with fuzzy fallback, or a batch of exact replacements |
| `edit.apply_patch` | Mutating | Codex `apply_patch` format (ported, Apache-2.0) |
| `edit.whole_file` | Mutating | Model sends the full new content. The diff is shown for approval |
| `edit.search_replace_blocks` | Mutating | Aider-style `<<<<<<< SEARCH / ======= / >>>>>>> REPLACE` blocks, for text mode |
| `edit.hashline` | Mutating | Snapshot-anchored edits: `read` tags the file version, and edits name lines by number instead of retyping old text (below) |
| `shell` | Mutating | Run a command (see below) |
| `shell.background` | Mutating | Start a long-running process (dev servers, watchers). Tools `shell.output` / `shell.kill` read and stop it |
| `lsp.*` | ReadOnly/Mutating | definition, references, hover, symbols, diagnostics, rename, code_action ([10](10-lsp.md)) |
| `memory` | Mutating | view/create/update/delete notes ([07](07-sessions-memory-checkpoints.md)) |
| `todo` | Mutating | Session task list, shown in the UI |
| `skill` | ReadOnly | Load a skill's body on demand ([08](08-instructions-skills-commands.md)) |
| `tool_search` | ReadOnly | Search deferred tools (MCP) and activate them ([09](09-mcp.md)) |
| `ask_user` | Mutating | Ask the user up to 4 questions with options (built 2026-10-19, below) |
| `web_fetch` | ReadOnly | **Disabled by default** (`[tools.web_fetch] enabled = true`). Unregistered when `network.offline = true` (built 2026-11-26, below) |
| `task` | Mutating | Sub-agent with its own context (built 2026-10-19, [below](#sub-agents)) |

Built-in search (2026-11-27): `grep` treats `pattern` as a regex unless `literal: true` is set, for example `{"pattern":"foo.bar()","literal":true}`. Long matching lines show up to 300 characters around the first match, with ellipses on clipped ends. `grep` and `glob` report invalid paths as errors and distinguish an incomplete traversal from a clean no-match result. `grep` also reports how many eligible files it couldn't read or skipped because they exceeded 5 MiB; binary files are out of scope.

`read` output cap (2026-12-03): a single `read` call caps rendered line content at 64 KiB on a line boundary (in addition to the default 500-line chunk and 2,000-char line truncation in plain mode). When capped, the footer reports the exact lines returned and points the model to `offset`/`limit` or `grep`; in `hashline` mode `ReadTracker` records only the emitted lines (and leaves a single >64 KiB truncated line unmarked).

As implemented (2026-11-26): `web_fetch` (`quack-providers/src/web_fetch.rs` + `quack-tools/src/web_fetch.rs`) is registered only when `[tools.web_fetch] enabled = true` and `[network] offline = false`. It resolves DNS once and pins the validated socket addresses (`resolve_to_addrs`) to defeat DNS rebinding, blocks loopback/RFC1918/link-local/CGNAT/cloud-metadata IPs unless `allow_private = true`, re-validates every redirect hop against `[network]`/`[policy]` and SSRF rules, records every request/block in the session `EgressLedger`, cleans HTML to compact readable text bounded by `max_bytes` (default 2 MiB) and `timeout_secs` (default 20 s), and checks `web_fetch:<host>` permission rules (`Subject::WebFetch`).

As implemented (2026-10-18): `todo` replaces the whole checklist on each call (items with `pending` / `in_progress` / `done`; the shapes models commonly send are accepted). While anything is unfinished, the plan is appended to the last message of every request, not stored in the history, so it survives long tool output and compaction without touching the cached prefix. It needs no approval in any mode. This follows the component study in [arXiv 2609.20804](https://arxiv.org/abs/2609.20804) (persistent plan, re-shown each step: an accuracy aid for weaker models, a cost saver for stronger ones). The TUI shows it as a tool line, a strip above the input, and `/todo` for the whole list.

As implemented (2026-10-19): `ask_user` takes `questions: [{question, header?, options?: [label | {label, description}], recommended?}]`, at most 4 questions and 6 options each; a single `{question, options}`, `choices`, and a `(recommended)` mark in a label are accepted too. It needs no approval in any mode (`Subject::Plan`). The engine sends `Event::Questions` and waits for `Op::AnswerQuestions` (one `Answer` per question: `picked`, `text` or `skipped`, plus `stop_asking`); the wait counts as user time in `/stats`, and a `questions` record goes in the session log. The model reads `Q: … / A: …` lines, a skip as "decide yourself and say what you assumed", and `stop_asking` as no more questions. Headless runs (`quack exec`, `quack eval`) answer at once with everything skipped. The TUI shows a picker above the input: Up/Down or `1`–`9` and Enter pick (the recommendation is preselected), typing answers in the user's own words, Esc skips, Left goes back, Ctrl-S skips the rest and stops the asking. Profiles map it like any tool (`AskUserQuestion` in `cc-style`).

Each tool lives in `quack-tools/src/<tool>.rs` and implements:

```rust
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn kind(&self) -> ToolKind;
    fn schema(&self) -> &schemars::schema::RootSchema;
    fn permission_subject(&self, args: &Value) -> PermissionSubject;   // e.g. Shell("git status"), Edit(path)
    async fn run(&self, args: Value, ctx: ToolCtx) -> ToolResult;       // ctx: cwd, cancel, sandbox, lsp, budget
}
```

`ToolResult` carries both a **model-facing** payload (already budget-trimmed) and a **UI-facing** payload (full diff, full output). The UI never has to re-run anything to show details.

## Edit tools

These are the main source of failures with open models, so they get the most hardening.

- **Fuzzy matching for `str_replace`**, tried in order: exact match → match with trailing whitespace normalized → match with leading indentation normalized (then re-indent the replacement) → line-level match ignoring blank-line differences → line-number prefix stripping (from `read` output copied by smaller models) → unicode punctuation normalization (smart quotes and dashes). Any non-exact match is reported in the result ("matched with whitespace normalization"). Multiple matches are an error unless `count` says otherwise, and the error lists the line numbers of each match.
- **Read-before-edit and stale-read guards**: a change to a file the model never read (by `read`, `write` or an earlier edit) is refused with "read it first", and so is a change to a file that changed on disk since the model last read it (by mtime + size). LSP renames skip the read-first part (the server authors the content) but keep the stale check; `edit_hashline` instead refuses ranges no output showed (below).
- **Line endings and encoding**: detect CRLF/LF and the BOM per file and preserve them. Treat the model's `\n` as the file's newline. Refuse non-UTF-8 files unless forced.
- **Checkpoint before write**: store the pre-image ([07](07-sessions-memory-checkpoints.md)).
- **Post-edit feedback**: return a compact diff summary. When an edit introduces a syntax error into a file that previously parsed cleanly, Tree-sitter adds an immediate soft warning in the tool return pointing to the broken line. When an LSP server is running, also return new diagnostics for the edited file, if any arrive within the settle window ([10](10-lsp.md)).
- **Hashline as implemented (2026-10-18; rebuilt 2026-10-21)**: `[tools] edit_format = "hashline"` turns it on for the session, and `edit_hashline` replaces `edit`. No profile defaults to it: `generic` did for a day, and the measurements below put it back on `str_replace`. The first version tagged every line (`<line>:<hash>|<text>`); on the hard suite that cost 30-50% more prompt tokens than `str_replace`, and models made up tags for lines they had seen only in `grep`. It now follows oh-my-pi's hashline mode (MIT):
  - `read` and `grep` put `[path#tag]` above a file's lines, where the tag is 4 hex characters of FNV-1a over the whole LF-normalized file, and number lines as a plain `read` does. Every version the model was shown, with the lines shown of it, is kept in `ReadTracker::views` (eight per file; versions only edit results showed go first, so the read the numbers come from stays). Clipped `grep` excerpts don't count as a read of the full line. `write` counts as showing the whole file.
  - An edit is `start`/`end` (inclusive) with `content`, `after` (0 for the top, `end` for the bottom) or `before` with `content`, or `delete`. Several go in `edits`, numbered against the same version and applied bottom-up; overlaps are refused. Numbers may come as strings, ranges (`"12-14"`, `[12, 14]`) or older `12:k3x` tags; the action may be the key (`{"insert_after": 12}`); `path` and `tag` may sit inside the edit; `edits` may be a JSON string, even with the line folded into the action; an empty insert is a blank line.
  - `block` edits (2026-10-21, oh-my-pi's `PUT N*:`) name a line, not a range: `block`: N with `content` (or `delete`) replaces the innermost definition around that line (a function, class or method from the file's outline, with decorator lines above pulled in), and `after_block`: N inserts after it at sibling depth. No `end` to count, which is where number edits go wrong most. `end: "block"` and `"action": "replace_block"` spell it too. Resolved against the numbered version before anything else, so its lines remap like any others; with no outline (no `lang-common`, unknown language) the edit is refused with what to send instead.
  - The version the numbers come from is the `tag` given (also accepted as `path#tag`). Without a known tag it is the newest view that showed all the lines named, else the newest that showed any. With no views (after a resume) the numbers are read against the file as it is. A file changed outside the edit tools since its last view is refused unless a tag says which version the numbers are from. Numbers past the end of the tagged version but not of the file (worked out after the model's own inserts, sent with the old tag) are read against the file as it is, with a note.
  - Numbers from an older version are moved through a line diff (patience). The lines replaced must all be unchanged and still together, and a line beside them (or the start or end of the file, in both versions) must have moved with them; otherwise the edit is refused with the current lines there under the new tag, which become a view for the retry.
  - The unseen-lines check (2026-10-21, tightened 2026-11-19) compares replacement and insertion ranges with the stored view. A refusal returns the actual lines and records them as seen for a retry. `force` and ranges re-read against the current file bypass that check. Outline-only reads no longer record the entire file as seen, and insertions are checked via `check_shown` (fixing the gaps reproduced in the [Terra edit-format review](../../evals/results/2026-11-18/terra-edit-formats/README.md#targeting-defects-reproduced-locally)).
  - `content` loses line numbers copied from `read` (only when every line has one and they count up by one) and repeats of the lines just outside the range (only distinctive lines, and only when what is left still fills the range, so a body that ends in `}` keeps it). Each repair is reported in a note.
  - With `lang-common`, an edit that leaves a parse error in a file that parsed cleanly before is first mended (2026-10-21, oh-my-pi's syntax probe): a lone replace whose range stopped short of the closers it orphaned takes up to three closer-only lines below it (or opener lines above it) in, when exactly that restores the parse, with a note saying so. Unmendable breaks are refused, showing the lines as they would read; `"force": true` makes them anyway. tree-sitter-python accepts unexpected indentation, so that slip still gets through.
  - The result is one line, like `edit`'s: what each edit did, the new lines' numbers and the file's new tag (`Edited a.py, now [a.py#1c76]: replaced line 5 with 2 lines (now lines 6-7)`). Showing the changed lines cost prompt tokens on every later step; showing nothing made models guess new numbers.
  - Measured on the hard suite (2026-10-21, `--repeat 3`, deepseek-v4.1-flash and glm-5.3-flash against `str_replace`; roadmap): edit failures fell from 34 and 47 to 0-14. Steps and prompt tokens stayed higher, clearly so for glm. A number one line off can still select different text and produce valid syntax. String replacement checks the old text at the match.
- **Format selection**: `config [tools].edit_format` overrides the model TOML, which overrides the profile default. `auto` uses the profile default.

### As implemented (2026-10-18)

`[tools] edit_format` (or the profile's `[defaults] edit_format` when it is `auto`) picks the one edit tool the model gets:

| Format | Tool | Notes |
|---|---|---|
| `str_replace` (default) | `edit` | One exact or fuzzy replacement, or a batch of exact replacements in one file |
| `hashline` | `edit_hashline` | `read` and `grep` show a `[path#tag]` header per file |
| `apply_patch` | `apply_patch` | Codex format: Add/Delete/Update/Move, `@@` anchors, `*** End of File`. Hunks are found exactly, then ignoring trailing whitespace, then indentation |
| `search_replace_blocks` | `edit_blocks` | SEARCH/REPLACE blocks under each file's path; each SEARCH is matched like `old_string`; an empty SEARCH creates a file |
| `whole_file` | none | `write` alone, described as rewriting the whole file |

`write`'s description names whichever edit tool is offered. A call that changes several files is planned completely before anything is written, so a hunk that does not match leaves every file as it was. It is one permission subject (`Subject::Edits`): the strictest answer for any of its files, and "allow for the session" covers each file. Each file gets its own undo point under the call, so `/undo` restores all of them. Line endings and BOMs are kept. `core/tests/edit_formats.rs` covers the edit formats through the engine.

If applying a multi-file edit fails, Quack attempts to restore the original file contents,
including the file whose write failed. It reports any paths it could not restore. This is
in-process rollback, not a crash-atomic transaction; newly created parent folders may remain.

### Batched exact replacements (2026-11-18)

For several independent changes to one file, use `edit` with one `path` and an `edits`
array instead of the top-level `old_string` and `new_string`:

```json
{"path":"src/options.rs","edits":[
  {"old_string":"const RETRIES: u8 = 2;","new_string":"const RETRIES: u8 = 3;"},
  {"old_string":"const TIMEOUT: u64 = 5;","new_string":"const TIMEOUT: u64 = 10;"}
]}
```

Each old snippet must appear exactly once in the original file. Unlike oh-my-pi's
[replace mode](https://github.com/can1357/oh-my-pi/blob/e1ae2cc998efd1ca151b46ebefc0e0dab6c23c63/crates/pi-edit/src/modes/replace.rs#L177),
entries cannot match text introduced by another entry; order does not matter and overlaps
are refused. An empty `new_string` deletes its match. A rejected entry leaves the file
unchanged. A successful batch uses one diff, approval (when required), and undo point.
The existing single-edit form still supports fuzzy fallbacks and `replace_all` (including
the compatibility alias `expected_replacements > 1`).

`index` outlines a file or a directory (see [05](05-context-management.md#as-implemented-2026-10-18-index-and-pruning-rules)).

## Shell tool

### Command execution

- One command per call, executed by the configured shell:
  - Linux/macOS: `$SHELL -lc` is avoided because login shells are slow. Run `bash -c` / `zsh -c` with a captured environment snapshot taken once at startup from a login shell (codex/maki approach).
  - Windows: `pwsh -NoLogo -NoProfile -NonInteractive -Command` if installed, otherwise `powershell.exe` with the same flags. Fall back to `cmd /C` only if configured. Git Bash is used when `tools.shell = "bash"` and it is found.
- The profile's tool description tells the model which shell it is writing for, rendered from `{{shell}}`. Models default to bash, so this matters a lot on Windows.
- **Working directory** persists across calls in a session (tracked; `cd` is detected by parsing). **Environment** does not persist.
- **Timeouts**: per-call `timeout_secs` parameter, defaulting to `[tools] default_timeout_secs` (120 s) and clamped to `[tools] max_timeout_secs` (default 1,800 s, raised to at least `default_timeout_secs`). On timeout, the whole process tree is killed.
- **Output**: stdout and stderr are interleaved with order preserved and streamed to the UI. The model sees head and tail trimmed to the budget, with the full output saved to `<session dir>/outputs/<call>.log` and a note telling the model how to read more (`read` on that path, or `grep`).
- **Foreground exit**: after the shell exits, allow up to 200 ms for trailing output before killing remaining descendants. Continuous output does not extend that window, and cancellation can end it early. Use a managed background job for a process that should outlive the shell call.
- **Interactive commands**: no stdin by default (`/dev/null` or `NUL`). Commands known to page or prompt get env overrides: `GIT_PAGER=cat`, `PAGER=cat`, `GIT_TERMINAL_PROMPT=0`, `DEBIAN_FRONTEND=noninteractive`. PTY mode is opt-in per call, for tools that need a TTY.
- **Process trees**: Unix uses `setsid` + `killpg`. Windows assigns every child to a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so closing the job kills the whole tree. This also prevents orphaned processes when quack exits or crashes.
- **Managed background jobs (2026-11-19, updated 2026-11-26)**: `shell` accepts `background: true` to spawn long-running dev servers/watchers inside `quack_shell::BackgroundManager` (up to 8 concurrent jobs, 512 KiB ring buffer per job, normal shell permissions and OS sandbox, automatic process-tree cleanup on stop or session drop) and `job_action: "wait" | "output" | "stop" | "list"` (with `job_id`, `wait_secs`, and `tail_bytes`) to block until exit or timeout and return only new delta output since the previous check.

### User shell escape

`!cmd` in the input runs a command directly, and its output is added to context. `!!cmd` runs it without adding the output to context (maki's `!!`).

### Output filters (optional)

maki-style output compression: when a configured filter (e.g. `rtk`) is present, it pipes known-noisy commands (`cargo build`, `npm install`, test runners) through that filter. Filters are configured in TOML. None are installed by default.

## Windows specifics checklist

- [ ] `pwsh` detection and version check in `doctor`
- [ ] Executable resolution with `PATHEXT` (`which` crate) for shell, MCP and LSP commands
- [ ] Job Objects for kill-on-close
- [ ] ConPTY via `portable-pty` for PTY mode
- [ ] CRLF preservation in edit tools
- [ ] Long path support (`\\?\` internally, `dunce` for display). Document enabling `LongPathsEnabled`
- [ ] Case-insensitive path comparison for permission rules and stale-read tracking
- [ ] Ctrl-C delivery to child process groups (`GenerateConsoleCtrlEvent`) before a hard kill
- [ ] `cmd`-style quoting pitfalls documented in the `shell` tool description when `cmd` is used

## Open questions

- Should an `undo_last_edit` tool be exposed to the model? Proposed: no. Undo is user-driven only.
- Should the shell support persistent environment variables across calls (a real long-lived shell session)? Proposed: no in M1 because it is fragile across OSes. Revisit later.
