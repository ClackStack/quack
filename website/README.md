# quack Marketing Website

Marketing website for `quack`: a terminal coding agent for any model and any provider, tuned for open-weight models, that contacts only what you configure.

Built with **SvelteKit 3** (Svelte 5 runes), **Tailwind CSS v4** and `@sveltejs/adapter-static`. Fonts are self-hosted from `@fontsource-variable` packages, so the page loads nothing from third-party hosts.

## The page

It is laid out as plates in a field guide, with the TUI's own ASCII duck (`_(o)>` and the animated welcome duck) and its colours (duck yellow, beak orange, water sky). Coloured thumb tabs down the right edge are the section nav. It follows the OS light or dark setting, with a toggle in the header (`mode-watcher`); colours are tokens in `src/routes/layout.css`, with the dark values under `:root.dark`.

1. **quack**: "Any model. Any provider. No leaks.", privacy- and open-source-first hero copy, the interactive installer (defaulting to both GUI and TUI together, with standalone TUI/GUI toggles, Plucked zero-external-egress switch, and direct downloads for the visitor's detected platform), and the duck with four field marks linking into Privacy and Grinder.
2. **Privacy**: documented 2026 AI harness privacy incidents (Grok Build full-repo uploads, Claude Desktop's "Umber Finch" hidden system scanner, and Codex Desktop's `codex_turn_diff_event` raw Git diff leaks) with primary source links, side-by-side `--plucked` (zero external egress) vs. full (zero implicit, minimal explicit egress) breakdown, the complete egress manifest documenting every outbound host and trigger in the full defaults bundle, and CI/open-source verification commands (`scripts/no-egress.sh`, `invariants.rs`).
3. **Grinder**: the same models through a generic harness and through quack; pick a failure (including prompt cache / KV zoning, background telemetry & scanners, whole-repo uploads, and Pre-Egress Secret Shield) to see what each does.
4. **In the wild**: example sessions drawn the way the TUI draws them, including mid-flight `!` steering, `/diff` net-diff PR review, `/tour` guided walkthrough, and Plan + Allow proposing tests for review. Work mode and approvals appear separately in the status bar.
5. **Desktop app**: eight interactive screenshots of `quack-gui` (diff-preview & secret-shield approvals, multi-project Jobs queue & `Cmd/Ctrl-K` palette, KV-zoned context & cache telemetry, model/planner/probe picker, 42-provider setup, two-tab Shield & Session Egress Ledger boundary passport, shared Memory notes, and layered Settings + guided hooks/MCP) with Light/Dark theme switching, full-size zoom, `quack gui` / `/gui` handoff, and persistent workspace tab restore.
6. **Field marks**: the Plan/Edit × Ask/Allow matrix, then every other README feature, one line each, grouped (including multi-`base_urls` failover, Responses WebSockets, LSP `code_action` & rename, background shell jobs, git worktree forks, session retention, Windows OS sandboxing, opt-in `web_fetch`, `[audit]`, MCP OAuth 2.1 + PKCE, scoped hot-reload, and ACP editor integration). Mode descriptions follow [`docs/modes.md`](../docs/modes.md); keep the matrix, terminal example and configuration reference in step.
7. **For teams**: what administrators need: nothing built in, host/redirect/failover policy, Session Egress Ledger, locked settings & Windows Registry policy (`HKLM\SOFTWARE\Policies\quack`), enterprise JSONL audit log & session retention, enforced hooks, `--plucked`, Windows MSI, CycloneDX SBOMs, and keyless SLSA build attestations.
8. **Config**: the administrator's path (`--plucked`, a provider file, a locked policy with `[audit]`, `quack doctor`), what is guaranteed, where each layer lives, and every option, folded by file. Its content is in `src/lib/config.ts` and follows the repo README's Configuration section; keep the two in step.
9. **Install** and the footer (including `.msi`, SBOMs, and SLSA attestations).

Every claim should trace to the repo README, the roadmap or a test. Don't add figures that aren't there.

## Install scripts

The build copies `../scripts/install.sh` and `../scripts/install.ps1` into the output
(`vite.config.ts`), so `https://quack.clackstack.dev/install.sh` and `/install.ps1` serve
the same files the release publishes, and `scripts/` stays the single source.

## Development

```sh
cd website
pnpm install
pnpm dev
```

## Static Production Build

```sh
cd website
pnpm build
```

The static HTML, CSS, and JS bundle is output directly to `website/build/`.
To preview the static build:

```sh
pnpm preview
```
