<script lang="ts">
	import { parsePlanSteps } from '#lib/jobs';
	import type { AgentRun, Item } from '#lib/session.svelte';
	import { formatDuration, parseAskUserDetail } from '#lib/stats';

	let {
		item,
		agentRun = null,
		now = 0,
		onOpenTasks = () => {}
	}: {
		item: Extract<Item, { kind: 'tool' }>;
		agentRun?: AgentRun | null;
		now?: number;
		onOpenTasks?: () => void;
	} = $props();

	let open = $state(false);

	const running = $derived(item.ok === null);
	const rawText = $derived(item.detail || item.output);
	const todoSteps = $derived(
		item.name === 'todo' && rawText ? parsePlanSteps(rawText) : []
	);
	const qaPairs = $derived(
		item.name === 'ask_user' && rawText ? parseAskUserDetail(rawText) : []
	);
	const hasExpandable = $derived(
		item.output.length > 0 || Boolean(item.detail) || Boolean(agentRun && agentRun.steps.length > 0)
	);
	const isDiff = $derived(
		item.detail !== null &&
			item.detail !== '' &&
			(item.name === 'write' || item.name === 'edit' || /^(\+\+\+|---|@@)/m.test(item.detail))
	);
	const elapsedMs = $derived.by(() => {
		if (running && item.startedAt !== undefined && now > 0) {
			return Math.max(0, now - item.startedAt);
		}
		if (!running && item.durationMs !== undefined) {
			return item.durationMs;
		}
		return 0;
	});

	function diffLines(detail: string) {
		return detail.split('\n').map((line, i) => ({
			line,
			i,
			kind: line.startsWith('+++') || line.startsWith('---')
				? 'meta'
				: line.startsWith('+')
					? 'add'
					: line.startsWith('-')
						? 'del'
						: 'ctx'
		}));
	}
</script>

<div class="card" class:running class:failed={item.ok === false}>
	<button
		type="button"
		class="row"
		onclick={() => {
			if (hasExpandable) open = !open;
		}}
		aria-expanded={hasExpandable ? open : undefined}
	>
		<span
			class="marker"
			class:running
			class:ok={item.ok === true}
			class:fail={item.ok === false}
			aria-hidden="true"
		></span>
		<span class="summary">{item.summary}</span>
		{#if elapsedMs >= 1000}
			<span class="dur">{formatDuration(elapsedMs)}</span>
		{/if}
		{#if hasExpandable}
			<span class="hint">{open ? 'hide' : 'show'}</span>
		{/if}
	</button>

	{#if agentRun && !open && agentRun.steps.length > 0}
		<div class="agent-strip">
			<span class="agent-tag">{agentRun.agent}</span>
			<span class="agent-last">
				{agentRun.steps.at(-1)?.summary ?? agentRun.description}
			</span>
			<button type="button" class="inspect-link" onclick={onOpenTasks}>
				Inspect ({agentRun.steps.length})
			</button>
		</div>
	{:else if !open && !running && item.output.length > 0 && todoSteps.length === 0 && qaPairs.length === 0}
		<div class="preview">{item.output.slice(-160)}</div>
	{/if}

	{#if hasExpandable}
		<div class="drawer" class:open>
			<div class="drawer-inner">
				<div class="body">
					{#if agentRun}
						<div class="task-trace">
							<div class="task-head">
								<span class="agent-tag">{agentRun.agent}</span>
								<span class="task-model">{agentRun.model}</span>
								<button type="button" class="inspect-link" onclick={onOpenTasks}>
									Open in Tasks ↗
								</button>
							</div>
							{#if agentRun.steps.length > 0}
								<ol class="task-steps">
									{#each agentRun.steps.slice(-8) as step, idx (`${step.callId ?? idx}:${idx}`)}
										<li>
											<span
												class="step-dot"
												class:live={step.ok === null || step.ok === undefined}
												class:ok={step.ok === true}
												class:fail={step.ok === false}
												aria-hidden="true"
											></span>
											<span>{step.summary}</span>
										</li>
									{/each}
								</ol>
							{/if}
						</div>
					{/if}

					{#if todoSteps.length > 0}
						<ol class="todo-list">
							{#each todoSteps as step, idx (`${idx}:${step.text}`)}
								<li class:done={step.state === 'x'} class:doing={step.state === '~'}>
									<span class="todo-mark" aria-hidden="true">
										{step.state === 'x' ? '✓' : step.state === '~' ? '•' : '○'}
									</span>
									<span>{step.text}</span>
								</li>
							{/each}
						</ol>
					{:else if qaPairs.length > 0}
						<dl class="qa-list">
							{#each qaPairs as pair, idx (`${idx}:${pair.question}`)}
								<div class="qa-row">
									{#if pair.question}<dt>{pair.question}</dt>{/if}
									<dd>→ {pair.answer}</dd>
								</div>
							{/each}
						</dl>
					{:else if isDiff && item.detail}
						<pre class="diff">{#each diffLines(item.detail) as d (d.i)}<span class="line {d.kind}">{d.line}
</span>{/each}</pre>
					{:else if item.detail}
						<pre class="out">{item.detail}</pre>
					{:else if item.output}
						<pre class="out">{item.output}</pre>
					{/if}
				</div>
			</div>
		</div>
	{/if}
</div>

<style>
	.card {
		flex: none;
		min-width: 0;
		border: 1px solid var(--rule);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
		overflow: hidden;
		animation: card-in 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
		transition: border-color 180ms ease-out;
	}

	.card.running {
		border-color: var(--duck-line);
	}

	.card.failed {
		border-color: var(--fail);
	}

	.row {
		width: 100%;
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 6px 12px;
		text-align: left;
		font-family: var(--font-mono);
		font-size: 0.78125rem;
	}

	.row:hover {
		background: var(--bg-soft);
	}

	.marker {
		position: relative;
		width: 8px;
		height: 8px;
		border-radius: 999px;
		background: var(--rule);
		flex: none;
		transition: background-color 180ms ease-out;
	}

	.marker.running {
		background: var(--duck);
		animation: pulse 1.1s ease-out infinite alternate;
	}

	.marker.running::after {
		content: '';
		position: absolute;
		inset: -1px;
		border-radius: 999px;
		border: 1.5px solid var(--duck);
		pointer-events: none;
		animation: tool-ripple 1.4s cubic-bezier(0.22, 1, 0.36, 1) infinite;
	}

	.marker.ok {
		background: var(--ok);
	}

	.marker.fail {
		background: var(--fail);
	}

	@keyframes card-in {
		from {
			opacity: 0;
			transform: translateY(4px);
		}
		to {
			opacity: 1;
			transform: translateY(0);
		}
	}

	@keyframes pulse {
		from {
			opacity: 1;
		}
		to {
			opacity: 0.45;
		}
	}

	@keyframes tool-ripple {
		from {
			transform: scale(1);
			opacity: 0.65;
		}
		to {
			transform: scale(2.35);
			opacity: 0;
		}
	}

	.summary {
		flex: 1;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--ink-2);
	}

	.card.running .summary {
		color: var(--ink);
	}

	.dur {
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--ink-3);
		flex: none;
	}

	.hint {
		color: var(--ink-3);
		font-size: 0.6875rem;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		flex: none;
	}

	.preview {
		padding: 0 12px 8px 30px;
		font-family: var(--font-mono);
		font-size: 0.71875rem;
		color: var(--ink-3);
		white-space: pre-wrap;
		overflow: hidden;
		max-height: 3.2em;
	}

	.agent-strip {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 0 12px 8px 30px;
		font-size: 0.71875rem;
	}

	.agent-tag {
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		font-weight: 600;
		padding: 1px 6px;
		border-radius: 999px;
		background: var(--duck-soft);
		color: var(--duck-ink);
		border: 1px solid var(--rule);
		flex: none;
	}

	.agent-last {
		flex: 1;
		min-width: 0;
		font-family: var(--font-mono);
		color: var(--ink-3);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.inspect-link {
		margin-left: auto;
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--sky-ink);
		padding: 1px 6px;
		border-radius: var(--r-sm);
		flex: none;
	}

	.inspect-link:hover {
		background: var(--sky-soft);
	}

	.drawer {
		display: grid;
		grid-template-rows: 0fr;
		transition: grid-template-rows 200ms cubic-bezier(0.22, 1, 0.36, 1);
	}

	.drawer.open {
		grid-template-rows: 1fr;
	}

	.drawer-inner {
		overflow: hidden;
		min-height: 0;
	}

	.body {
		border-top: 1px solid var(--rule-soft);
	}

	.task-trace {
		padding: 9px 12px;
		border-bottom: 1px solid var(--rule-soft);
		background: var(--bg-raised);
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.task-head {
		display: flex;
		align-items: center;
		gap: 8px;
	}

	.task-model {
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--ink-3);
	}

	.task-steps {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-family: var(--font-mono);
		font-size: 0.71875rem;
		color: var(--ink-2);
	}

	.task-steps li {
		display: flex;
		align-items: center;
		gap: 7px;
	}

	.step-dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--ink-3);
		flex: none;
	}

	.step-dot.live {
		background: var(--duck);
	}
	.step-dot.ok {
		background: var(--ok);
	}
	.step-dot.fail {
		background: var(--fail);
	}

	.todo-list {
		list-style: none;
		margin: 0;
		padding: 10px 12px;
		display: flex;
		flex-direction: column;
		gap: 5px;
		font-size: 0.78125rem;
		color: var(--ink);
	}

	.todo-list li {
		display: flex;
		align-items: baseline;
		gap: 8px;
	}

	.todo-list li.done {
		color: var(--ink-3);
		text-decoration: line-through;
	}

	.todo-list li.doing {
		font-weight: 600;
	}

	.todo-mark {
		font-family: var(--font-mono);
		font-size: 0.75rem;
		color: var(--ink-3);
		flex: none;
	}

	.todo-list li.done .todo-mark {
		color: var(--ok);
	}

	.todo-list li.doing .todo-mark {
		color: var(--duck-ink);
	}

	.qa-list {
		margin: 0;
		padding: 10px 12px;
		display: flex;
		flex-direction: column;
		gap: 8px;
		font-size: 0.78125rem;
	}

	.qa-row dt {
		color: var(--ink-2);
		font-weight: 600;
	}

	.qa-row dd {
		margin: 2px 0 0;
		color: var(--sky-ink);
		font-family: var(--font-mono);
		font-size: 0.75rem;
	}

	.diff,
	.out {
		margin: 0;
		padding: 10px 12px;
		font-family: var(--font-mono);
		font-size: 0.75rem;
		line-height: 1.5;
		overflow-x: auto;
		max-height: 320px;
		overflow-y: auto;
		white-space: pre;
	}

	/* Diffs are plates: paper, ink, and the guide's change colours. */
	.diff {
		background: var(--bg-panel);
		color: var(--ink);
	}

	.out {
		background: var(--term);
		color: var(--term-text);
	}

	.line {
		display: block;
	}

	.line.add {
		background: color-mix(in srgb, var(--grn) 12%, transparent);
		color: color-mix(in srgb, var(--grn) 75%, var(--ink));
	}

	.line.del {
		background: color-mix(in srgb, var(--ver) 10%, transparent);
		color: color-mix(in srgb, var(--ver) 80%, var(--ink));
	}

	.line.meta {
		color: var(--ink-3);
	}

	@media (prefers-reduced-motion: reduce) {
		.marker.running::after {
			display: none;
		}
		.drawer {
			transition: none;
		}
	}

	:global(:root[data-reduced-motion='true']) .marker.running::after {
		display: none;
	}

	:global(:root[data-reduced-motion='true']) .drawer {
		transition: none;
	}
</style>
