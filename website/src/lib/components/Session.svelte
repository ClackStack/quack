<script lang="ts">
	import Plate from '#lib/components/Plate.svelte';
	import PlateHeading from '#lib/components/PlateHeading.svelte';

	// Each line is a list of [style, text] runs, laid out like quack-tui's own snapshots.
	type Run = [string, string];
	type Composer = { steer?: boolean; text: string; hint?: string };
	type Scene = {
		id: string;
		label: string;
		short: string;
		caption: string;
		status: Run[];
		composer?: Composer;
		lines: Run[][];
	};

	const duck: Run[] = [['', ' '], ['duck', '_(•)'], ['beak', '>'], ['', ' ']];

	const scenes: Scene[] = [
		{
			id: 'fix',
			label: 'Fix a failing test',
			short: 'Inline diffs & shell approvals',
			caption: 'Every change shows its diff, and commands ask first unless you allow them.',
			status: [['badge-edit', ' edit '], ['badge-ask', ' ask '], ['dim', ' charm/glm-5.3 · 12.3k/104k'], ['spacer', ''], ['warn', 'waiting for approval']],
			lines: [
				[['dim', ' › '], ['', 'the date parser test fails on leap years, fix it']],
				[],
				[['dim', ' ✻ thought for 41 words · ctrl-t shows']],
				[['ok', ' ✓ '], ['tool-read', 'grep'], ['', ' fn days_in_month '], ['dim', '· 2 matches in 1 file']],
				[['ok', ' ✓ '], ['tool-read', 'read'], ['', ' src/date.rs:40-72']],
				[['ok', ' ✓ '], ['tool-edit', 'edit'], ['', ' src/date.rs '], ['dim', '· +3 -1']],
				[['gutter', '    ▎'], ['dim', '@@ -51,7 +51,9 @@']],
				[['gutter', '    ▎'], ['del', '-    2 => 28,']],
				[['gutter', '    ▎'], ['add', '+    2 if is_leap(year) => 29,']],
				[['gutter', '    ▎'], ['add', '+    2 => 28,']],
				[],
				[['box', ' ╭ Run this command? ─────────────────────────────────╮']],
				[['box', ' │ '], ['', '$ cargo test date::'], ['box', '                                 │']],
				[['box', ' │ '], ['accent', 'y'], ['dim', ' allow  '], ['accent', 'a'], ['dim', ' allow for this session  '], ['accent', 'n'], ['dim', ' deny'], ['box', '      │']],
				[['box', ' ╰────────────────────────────────────────────────────╯']]
			]
		},
		{
			id: 'steer',
			label: 'Steer mid-flight',
			short: "Nudge a running turn with '!'",
			caption: "Start input with ! while a turn runs to nudge the agent at the next tool boundary—no abort, no lost KV cache. Plain Enter still queues your next turn.",
			status: [['badge-edit', ' edit '], ['badge-allow', ' allow '], ['dim', ' charm/glm-5.3 · 14.8k/104k · 62 t/s'], ['spacer', ''], ['warn', '1 steer']],
			composer: {
				steer: true,
				text: '!also add a test for 1900-02-29',
				hint: "start with '!' to steer"
			},
			lines: [
				[['dim', ' › '], ['', 'refactor parse_date to return a typed DateError']],
				[],
				[['ok', ' ✓ '], ['tool-read', 'grep'], ['', ' fn parse_date '], ['dim', '· 6 matches in 3 files']],
				[['ok', ' ✓ '], ['tool-read', 'read'], ['', ' src/date.rs:1-84']],
				[['ok', ' ✓ '], ['tool-edit', 'edit'], ['', ' src/date.rs '], ['dim', '· +12 -4']],
				[],
				[['beak', ' ! '], ['badge-steer', ' steer '], ['', ' keep parse_date(&str) for callers']],
				[['ok', ' ✓ '], ['tool-edit', 'edit'], ['', ' src/date.rs '], ['dim', '· +5 -1 · kept &str wrapper']],
				[['warn', ' ⠋ '], ['tool-read', 'shell'], ['', ' cargo test date:: '], ['dim', '· running…']],
				[],
				[...duck, ['', 'Kept parse_date(&str) as a thin wrapper over']],
				[['', '   parse_date_strict(), updated all 3 callers, and']],
				[['', '   re-running the date suite now.']]
			]
		},
		{
			id: 'diff',
			label: 'Review net diff',
			short: 'Hunk reject & inline PR notes',
			caption: '/diff collapses intermediate edits and shell changes into one local PR view. Reject individual hunks safely or pin inline line comments and send them together.',
			status: [['badge-edit', ' edit '], ['badge-ask', ' ask '], ['dim', ' /diff · last turn · 2 files +17 -5'], ['spacer', ''], ['accent', '1 comment']],
			lines: [
				[['box', ' ╭ /diff · src/date.rs (+14 -4) ─────────── hunk 1/2 ╮']],
				[['box', ' │ '], ['dim', '@@ -48,6 +48,9 @@ fn days_in_month(year, month)'], ['box', '   │']],
				[['box', ' │ '], ['dim', ' 50  '], ['', '    1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,'], ['box', '      │']],
				[['box', ' │ '], ['del', '-51      2 => 28,'], ['box', '                                 │']],
				[['box', ' │ '], ['add', '+51      2 if is_leap(year) => 29,'], ['box', '                │']],
				[['box', ' │ '], ['add', '+52      2 => 28,'], ['box', '                                 │']],
				[['box', ' │ '], ['beak', '  ▪ L51 '], ['', 'check century years (1900 vs 2000)'], ['box', '        │']],
				[['box', ' │───────────────────────────────────────────────────│']],
				[['box', ' │ '], ['dim', 'files: '], ['ok', '[✓]'], ['', ' src/api.rs  '], ['accent', '[ ]'], ['', ' src/date.rs '], ['dim', '· 1 note'], ['box', '  │']],
				[['box', ' ╰─ x reject · c comment · S send · t tour · esc ────╯']]
			]
		},
		{
			id: 'tour',
			label: 'Guided walkthrough',
			short: 'Diff-grounded architectural tour',
			caption: '/tour explains the verified net diff as an ordered walkthrough—running off-history and cached by diff fingerprint so your main prompt cache stays untouched.',
			status: [['badge-edit', ' edit '], ['badge-allow', ' allow '], ['dim', ' /tour · cached · off-history'], ['spacer', ''], ['ok', 'stop 2/3']],
			lines: [
				[['box', ' ╭ /tour · Typed DateError refactor ─────── stop 2/3 ╮']],
				[['box', ' │ '], ['accent', '~~~~~~~'], ['duck', '_(•)'], ['beak', '>'], ['accent', '~~~~'], ['dim', '   2 of 3 · Entry point'], ['box', '         │']],
				[['box', ' │                                                   │']],
				[['box', ' │ '], ['warn', 'Keep parse_date(&str) backwards compatible'], ['box', '        │']],
				[['box', ' │ '], ['', 'Wraps parse_date_strict() so existing callers'], ['box', '     │']],
				[['box', ' │ '], ['', 'keep compiling while new code gets DateError.'], ['box', '     │']],
				[['box', ' │                                                   │']],
				[['box', ' │ '], ['dim', 'src/date.rs:48-54 · verified diff excerpt'], ['box', '         │']],
				[['box', ' │ '], ['del', '- pub fn parse_date(s: &str) -> Option<Date>'], ['box', '      │']],
				[['box', ' │ '], ['add', '+ pub fn parse_date(s: &str) -> DateResult'], ['box', '        │']],
				[['box', ' │ '], ['add', '+ pub fn parse_date_strict(s: &str) -> Result'], ['box', '     │']],
				[['box', ' ╰─ ←/→ step · d open diff · a ask · r regen · esc ──╯']]
			]
		},
		{
			id: 'plan',
			label: 'Plan before editing',
			short: 'Read-only plan, one-click start',
			caption: 'Plan + Allow reads and searches automatically, then proposes edits and test commands for review. Approving the plan switches straight to implementation with those same approvals.',
			status: [['badge-plan', ' plan '], ['badge-allow', ' allow '], ['dim', ' charm/qwen3.8-flash · 70k/104k · 48 t/s']],
			lines: [
				[['dim', ' › '], ['', 'make the parser faster']],
				[],
				[['ok', ' ✓ '], ['tool-read', 'grep'], ['', ' token_lookup '], ['dim', '· 4 matches in 2 files']],
				[['ok', ' ✓ '], ['tool-read', 'read'], ['', ' src/parser.rs:40-96']],
				[],
				[...duck, ['', 'Token lookups repeat inside the hot loop.']],
				[['', '   I propose caching them, then running:']],
				[],
				[['accent', '   cargo test parser::']],
				[['dim', '     Verify parsing and error cases still pass.']],
				[['accent', '   cargo bench --bench parser']],
				[['dim', '     Compare throughput with the baseline.']],
				[],
				[['dim', '   No changes made; tests proposed for review.']],
				[],
				[['accent', '   › Implement plan · allow approvals']],
				[['dim', '     Implement plan (fresh context) · allow approvals']],
				[['dim', '     Keep planning']]
			]
		},
		{
			id: 'models',
			label: 'Switch models',
			short: 'Local & hosted in one picker',
			caption: 'Every model across every configured provider in one picker. Switch mid-conversation without losing history.',
			status: [['badge-edit', ' edit '], ['badge-ask', ' ask '], ['dim', ' ollama/qwen3-coder:30b · 8.1k/32k']],
			lines: [
				[['box', ' ╭ models ─────────────────────────────────── 24 ╮']],
				[['box', ' │ '], ['accent', '› '], ['', 'ollama/qwen3-coder:30b       '], ['dim', 'local · 32k'], ['box', '   │']],
				[['box', ' │   '], ['', 'vllm/glm-5.3-air             '], ['dim', 'lab · 128k'], ['box', '   │']],
				[['box', ' │   '], ['', 'charm/kimi-k3                '], ['dim', 'hosted    '], ['box', '   │']],
				[['box', ' │   '], ['', 'deepseek/deepseek-v4-pro     '], ['dim', 'hosted    '], ['box', '   │']],
				[['box', ' │   '], ['', 'anthropic/claude-sonnet-5-5  '], ['dim', 'key set   '], ['box', '   │']],
				[['box', ' │   '], ['', 'lmstudio/devstral-small      '], ['dim', 'local · 64k'], ['box', '  │']],
				[['box', ' │───────────────────────────────────────────────│']],
				[['box', ' │ '], ...duck.slice(1), ['dim', 'profile qwen-code · edit hashline'], ['box', '      │']],
				[['box', ' ╰──────────────── ↑↓ move · ⏎ switch · esc ─────╯']]
			]
		}
	];

	// Close each box row on the same column as its top border.
	for (const sc of scenes) {
		const w = sc.lines.find((l) => l[0]?.[1].includes('╭'))?.reduce((n, [, t]) => n + t.length, 0) ?? 0;
		for (const l of sc.lines) {
			const last = l[l.length - 1];
			if (l.length > 1 && l[0]?.[1].startsWith(' │') && last?.[1].trimStart().startsWith('│')) {
				const used = l.slice(0, -1).reduce((n, [, t]) => n + t.length, 0);
				last[1] = ' '.repeat(Math.max(0, w - used - 1)) + '│';
			}
		}
	}

	let current = $state.raw(scenes[0]);
</script>

<Plate id="session" color="var(--color-sky)">
		<PlateHeading title="Seen in the wild">
			A full-screen terminal UI built to work smoothly over SSH on Linux, macOS, and Windows. These mockups
			match how quack renders sessions in your terminal (with example models and outputs).
		</PlateHeading>

		<div class="grid grid-cols-1 lg:grid-cols-[minmax(0,1fr)_minmax(0,2.2fr)] gap-8 items-start">
			<div class="flex flex-wrap lg:flex-col gap-2" role="tablist" aria-label="Example sessions">
				{#each scenes as s (s.id)}
					<button
						type="button"
						role="tab"
						aria-selected={current.id === s.id}
						onclick={() => (current = s)}
						class="text-left rounded-xl px-3 py-2 lg:px-4 lg:py-2.5 border-2 transition-colors {current.id === s.id
							? 'border-ink bg-sky-soft'
							: 'border-rule lg:border-transparent hover:border-rule'}"
					>
						<span class="block font-display font-bold lg:text-base leading-snug">{s.label}</span>
						<span class="hidden lg:block mt-0.5 text-sm text-ink-2 leading-snug">{s.short}</span>
					</button>
				{/each}
			</div>

			<figure class="-mx-2 sm:mx-0">
				<div class="term rounded-xl overflow-hidden border-2 border-ink shadow-[0_18px_40px_-18px_rgba(29,42,58,0.55)]">
					<div class="flex justify-between px-3 py-1.5 text-term-dim text-[11px] sm:text-[13px]">
						<span><span class="text-term-text">quack 0.4.2</span> · ~/src/calendar</span>
						<span>⎇ main</span>
					</div>
					<div class="screen px-1 pt-2 pb-4 min-h-[24.5em] overflow-x-auto" role="tabpanel">
						{#each current.lines as line (line)}
							<div class="whitespace-pre leading-[1.55]">{#each line as run (run)}<span class={run[0]}>{run[1]}</span>{/each}&nbsp;</div>
						{/each}
					</div>
					{#if current.composer}
						<div class="mx-2 mb-1 rounded-md border px-2 py-1 text-[13px] sm:text-[14px] flex flex-wrap items-center justify-between gap-x-2 {current.composer.steer ? 'border-beak' : 'border-term-dim/50'}">
							<span>
								<span class={current.composer.steer ? 'text-beak' : 'text-sky'}>›</span>
								<span> {current.composer.text}</span><span class="caret">▏</span>
							</span>
							{#if current.composer.hint}
								<span class="text-[11px] sm:text-[12px] text-beak">{current.composer.hint}</span>
							{/if}
						</div>
					{:else}
						<div class="mx-2 mb-1 rounded-md border border-term-dim/50 px-2 py-1 text-[14px]"><span class="text-sky">›</span><span class="caret">▏</span></div>
					{/if}
					<div class="flex flex-wrap gap-x-2 gap-y-1 px-2 py-1.5 text-[11px] sm:text-[13px] whitespace-pre">
						{#each current.status as run (run)}<span class={run[0]}>{run[1]}</span>{/each}
						<span class="ml-auto text-term-dim">/help</span>
					</div>
				</div>
				<figcaption class="mt-3 text-ink-2 leading-relaxed">{current.caption}</figcaption>
			</figure>
		</div>
	</Plate>

<style>
	.term {
		background: var(--color-term);
		color: var(--color-term-text);
		font-family: var(--font-mono);
		font-variant-ligatures: none;
		container-type: inline-size;
	}
	/* Scale the text so the widest line (57 columns at 0.6em each) fits the terminal on a
	   phone, as a screenshot would, instead of clipping the boxes' right edge. */
	.screen {
		font-size: min(14px, (100cqw - 0.5rem) / 34.4);
	}
	.term :global(.dim) { color: var(--color-term-dim); }
	.term :global(.duck) { color: var(--color-duck); }
	.term :global(.beak) { color: var(--color-beak); }
	.term :global(.ok) { color: #7ee08a; }
	.term :global(.err) { color: #ff7a93; }
	.term :global(.accent) { color: var(--color-sky); }
	.term :global(.warn) { color: var(--color-duck); }
	.term :global(.tool-read) { color: var(--color-sky); }
	.term :global(.tool-edit) { color: var(--color-duck); }
	.term :global(.add) { color: #7ee08a; }
	.term :global(.del) { color: #ff7a93; }
	.term :global(.gutter) { color: var(--color-term-dim); }
	.term :global(.box) { color: #6f7b8f; }
	.term :global(.badge-ask) { background: var(--color-sky); color: #0b1a24; font-weight: 700; }
	.term :global(.badge-edit) { background: #7ee08a; color: #0b1a24; font-weight: 700; }
	.term :global(.badge-steer) { background: var(--color-beak); color: #1d1404; font-weight: 700; }
	.term :global(.badge-plan),
	.term :global(.badge-allow) { background: var(--color-duck); color: #1d1a05; font-weight: 700; }
	.term :global(.spacer) { flex: 1; }
	.caret {
		color: var(--color-term-text);
		animation: blink 1.1s steps(1) infinite;
	}
	@keyframes blink {
		50% { opacity: 0; }
	}
</style>
