# 15 — Native desktop client (Iced)

Decision (2026-11-29): the Iced app is `quack-gui`, the only desktop client. It replaces the Tauri/SvelteKit shell and its TypeScript protocol export. The marketing website is a separate project. The default `cargo build` still builds only `quack-cli`.

## The bridge

`quack-gui` is the fourth in-process client of the [Op/Event protocol](00-architecture.md#engine-protocol). There is no webview, listener, IPC server, or separate frontend build. Launch arguments, installed binary names and shared data locations stay the same.

| Piece | Where | Responsibility |
|---|---|---|
| Window & startup | `crates/quack-gui/src/main.rs`, `desktop/display.rs`, `desktop/logging.rs` | Recover login-shell `PATH`, validate Linux display availability, apply WSLg-safe defaults (`tiny-skia` + X11 unless overridden), write `quack-gui.log`, embed fonts and artwork, and start Iced |
| App | `app.rs`, `session.rs`, `views/` | Apply GUI messages and engine events, update session state, and render the Field Guide interface |
| Bridge | `bridge.rs`, `registry.rs`, `coalesce.rs`, `appinfo.rs` | Send typed `Op`s and receive `Event`s over in-process channels; one engine per open job, with session reservations across startup and shutdown, a 16 ms delta coalescer, and static config snapshots |
| Desktop state | `desktop.rs`, `tabs.rs`, `recent.rs` | Forward launches through a per-user file lock and local mailbox, merge launch targets with restored tabs, and remember recent folders, window geometry, theme, zoom, and model speeds |
| Native dialogs | `desktop/dialog.rs` | Run `rfd` file/folder pickers; on Linux/BSD probe `org.freedesktop.portal.FileChooser` first, then fall back to `zenity` or `kdialog` and surface an actionable notice if none is installed |
| Desktop notifications | `desktop/notification.rs` | Send text notifications over the Linux session bus, through macOS Notification Center, or via Windows WinRT; no WebView or Tauri dependencies |

The registry shuts down engines on tab close and app quit. Startup, shutdown, and engine I/O run outside the registry map lock so other jobs stay responsive. Multiple jobs can share a workspace, but the session store permits only one writer per log. The GUI uses the same trust rules, egress gate, sandbox policies, and on-disk `defaults/` as the TUI. Fonts and artwork load from bytes embedded in the binary, not from the network.

## The UI

- Open recent or new workspaces, restore tabs with `[ui] gui_restore_tabs`, or open explicit paths with `quack-gui [PATH...]`, `quack gui [PATH...]`, or the TUI's `/gui`. Later launches focus the running window and forward any folder or session target. `--no-restore` skips the saved tabs on a fresh launch.
- **Projects → New job** opens a separate session even while another job for the same folder is running. Approval and question panels stay in their own job pane so they don't block navigation. The project card lists each open job, and restore keeps their session IDs separate. In **Jobs**, the title, description, and explicit open button all select the same live transcript.
- The composer queues follow-ups, accepts clipboard images and dropped files, and supports keyboard completion for commands and mentions. The transcript keeps its reading position, supports rewind with conflict retry, and exports Markdown or JSON through the native Save As dialog. The Jobs rail groups work by status and links to sub-agent runs.
- The Jobs and Context rails keep the whole sub-agent batch visible through the turn. A new turn, including `/compact`, clears the rows when all listed runs have finished. `/tasks` and the inline transcript traces still show their details.
- Transcript cards retain the action beside its result during live turns and after session resume. Read cards show the file and line range, while search cards show the pattern, search path, and any file filter. The inline sub-agent trace also keeps the action and result together.
- The Context rail shows only skills loaded into the current session. `/skills` opens a searchable picker for available skills; selecting one inserts its slash command in the composer. The rail also shows MCP usage. Used servers stay visible for the session, even if removed from configuration. **Show unused** reveals the other servers. Usage follows the current session in each tab; connection status and controls are in Settings.
- The command palette (`Ctrl-K` / `Cmd-K`) runs slash commands and switches workspaces. Settings provides provider setup, project trust, typed config controls, MCP editing and OAuth, schema-driven hook setup and live checks, and manual version checks. Inspectors cover context, usage, sub-agent output, LSP diagnostics, profiles, instructions, diffs, and the network boundary. Background jobs request OS notifications for decisions, errors and completed turns.
- Iced provides window position and drag-and-drop on supported backends. Its current Wayland backend exposes neither window position nor file-drop events. The composer also provides an attachment picker.
- Under WSL2/WSLg, `quack-gui` automatically defaults to `ICED_BACKEND=tiny-skia` and X11 (`DISPLAY`) when neither `ICED_BACKEND` nor `WGPU_BACKEND` is explicitly set, avoiding Mesa EGL/Zink stalls while keeping X11 window position and drag-and-drop (`QUACK_GUI_WAYLAND=1` keeps Wayland; `QUACK_GUI_WSL_DEFAULTS=0` disables all WSL overrides). When no XDG portal is running, file and folder dialogs fall back to `zenity` or `kdialog`, or report what to install and focus the manual path input on the welcome screen.

## CI and release

`cargo build --locked -p quack-gui` builds the desktop app directly. `task run-gui` uses checkout defaults; `task gui:check` runs the standalone GUI checks. Workspace Clippy, tests and MSRV checks also cover the GUI. The Rust tests drive the bridge and session state against a mock provider, including approvals and diff delivery; they do not require a native window or a paid key.

`task install` explicitly selects both apps. A combined source install builds both in one Cargo invocation, installs one shared defaults bundle, and adds a Linux application-menu entry, a macOS app bundle, or a Windows Start Menu shortcut. Tag releases use the existing `quack-gui` package names for Linux glibc `.deb`/`.rpm`, macOS `.dmg`, and Windows NSIS. Linux uses a `.tar.gz` fallback instead of building a new AppImage; earlier AppImages are still accepted. The release matrix verifies the native packages before upload. See [packaging](14-packaging-and-distribution.md#desktop-gui-bundles-updated-2026-11-29).

### Software-only build

To compile the desktop app with Iced's Tiny Skia renderer and no `wgpu`, build it separately
without the default `gpu` feature. The command keeps the default provider protocols, grammars,
keyring, and desktop path setup:

```sh
cargo build --locked --release -p quack-gui --no-default-features \
  --features proto-openai-chat,proto-openai-responses,proto-anthropic,proto-ollama,auth-chatgpt,lang-common,keyring,path-env
```

This reduces the normal dependency graph by 36 packages on Linux x64 and macOS Arm64.
Release packages still include GPU acceleration and the software fallback.

## Milestones

- **Foundation:** Native client, typed bridge, workspace restore, and mock-engine coverage are in place.
- **Desktop smoke tests:** Verify native startup, file dialogs, and one local-model task in a clean install on Linux, macOS, Windows x64, and Windows ARM64. Exercise package upgrade/uninstall on native runners.
- **Integration and polish:** Launch forwarding and background notifications are wired. Verify native focus, notifications, clipboard and file dialogs on each packaged target. Sign and notarize release bundles alongside the CLI signing work.
