# 15 — Native desktop client (Iced)

Decision (2026-11-29): the Iced app is `quack-gui`, the only desktop client. It replaces the Tauri/SvelteKit shell and its TypeScript protocol export. The marketing website is a separate project. The default `cargo build` still builds only `quack-cli`.

## The bridge

`quack-gui` is the fourth in-process client of the [Op/Event protocol](00-architecture.md#engine-protocol). There is no webview, listener, IPC server, or separate frontend build. Launch arguments, installed binary names and shared data locations stay the same.

| Piece | Where | Responsibility |
|---|---|---|
| Window | `crates/quack-gui/src/main.rs` | Recover login-shell `PATH`, embed fonts and artwork, and start the Iced application |
| App | `app.rs`, `session.rs`, `views/` | Apply GUI messages and engine events, update session state, and render the Field Guide interface |
| Bridge | `bridge.rs`, `registry.rs`, `coalesce.rs`, `appinfo.rs` | Send typed `Op`s and receive `Event`s over in-process channels; one engine per workspace, with workspace reservations across startup and shutdown, a 16 ms delta coalescer, and static config snapshots |
| Launch state | `tabs.rs`, `recent.rs` | Merge launch folders and session overrides with restored workspace tabs and remember recent folders |

The registry shuts down engines on tab close and app quit. Startup, shutdown, and engine I/O run outside the registry map lock so other workspaces stay responsive. The GUI uses the same trust rules, egress gate, sandbox policies, and on-disk `defaults/` as the TUI. Fonts and artwork load from bytes embedded in the binary, not from the network.

## The UI

- Open recent or new workspaces, restore tabs with `[ui] gui_restore_tabs`, or open explicit paths with `quack-gui [PATH...]`, `quack gui [PATH...]`, or the TUI's `/gui`. `--no-restore` skips the saved tabs for that launch.
- The composer and transcript handle streamed Markdown, highlighted code, image attachments, model and mode selection, tool output, approvals, questions, and plan review. The workspace and job rails expose saved sessions, live activity, diffs, and plan progress.
- The command palette (`Ctrl-K` / `Cmd-K`), settings and inspector views provide provider setup, project trust, context, usage, sub-agent runs, memory, diagnostics, and the network boundary. The [design guide](../../crates/quack-gui/DESIGN.md) records the Field Guide visual direction.

## CI and release

`cargo build --locked -p quack-gui` builds the desktop app directly. `task run-gui` uses checkout defaults; `task gui:check` runs the standalone GUI checks. Workspace Clippy, tests and MSRV checks also cover the GUI. The Rust tests drive the bridge and session state against a mock provider, including approvals and diff delivery; they do not require a native window or a paid key.

The source installers also build with Cargo alone. Tag releases use the existing `quack-gui` package names for Linux glibc `.deb`/`.rpm`, macOS `.dmg`, and Windows NSIS. Linux uses a `.tar.gz` fallback instead of building a new AppImage; earlier AppImages are still accepted. See [packaging](14-packaging-and-distribution.md#desktop-gui-bundles-updated-2026-11-29).

## Milestones

- **Foundation:** Native client, typed bridge, workspace restore, and mock-engine coverage are in place.
- **Desktop smoke tests:** Verify native startup, file dialogs, and one local-model task in a clean install on Linux, macOS, Windows x64, and Windows ARM64. Exercise package upgrade/uninstall on native runners.
- **Integration and polish:** Evaluate restoring the previous shell's single-instance launch forwarding and background OS notifications. Sign and notarize release bundles alongside the CLI signing work.
