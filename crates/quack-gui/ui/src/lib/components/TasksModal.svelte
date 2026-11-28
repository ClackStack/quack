<script lang="ts">
	import type { AgentRun, Session } from '#lib/session.svelte';
	import { formatDuration } from '#lib/stats';
	import AssistantMessage from './AssistantMessage.svelte';

	let { session, onClose }: { session: Session; onClose: () => void } = $props();

	let dialogEl: HTMLElement | undefined = $state();
	let selectedId = $state<string | null>(null);
	let now = $state(Date.now());

	const runs = $derived([...session.agents].reverse());
	const activeRun = $derived<AgentRun | null>(
		runs.find((r) => r.id === selectedId) ?? runs[0] ?? null
	);
	const hasRunning = $derived(runs.some((r) => r.ok === null));

	$effect(() => {
		dialogEl?.focus();
	});

	$effect(() => {
		if (!hasRunning) return;
		now = Date.now();
		const id = setInterval(() => {
			now = Date.now();
		}, 1000);
		return () => clearInterval(id);
	});

	function elapsedFor(run: AgentRun): string {
		const ms = run.durationMs ?? Math.max(0, now - run.startedAt);
		return formatDuration(ms);
	}

	function onKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape') {
			event.preventDefault();
			onClose();
		}
	}
</script>

<svelte:window onkeydown={onKeydown} />

<div
	class="backdrop"
	role="presentation"
	onclick={(e) => {
		if (e.target === e.currentTarget) onClose();
	}}
>
	<div
		class="modal"
		role="dialog"
		aria-modal="true"
		aria-labelledby="tasks-modal-title"
		tabindex="-1"
		bind:this={dialogEl}
	>
		<div class="modal-head">
			<div>
				<h2 id="tasks-modal-title">Sub-agent tasks</h2>
				<p class="sub">
					{runs.length === 0
						? 'Delegated sub-agent runs and tool traces'
						: `${runs.length} run${runs.length === 1 ? '' : 's'} · ${runs.filter((r) => r.ok === null).length} running`}
				</p>
			</div>
			<button type="button" class="close-btn" aria-label="Close sub-agent inspector" onclick={onClose}>
				×
			</button>
		</div>

		<div class="modal-body" class:split={runs.length > 0}>
			{#if runs.length === 0}
				<p class="empty">
					No sub-agents have run in this session yet. When quack delegates exploration or work with
					the <code>task</code> tool, live steps and reports appear here.
				</p>
			{:else}
				<aside class="run-list" aria-label="Sub-agent runs">
					{#each runs as run (run.id)}
						<button
							type="button"
							class="run-row"
							class:selected={activeRun?.id === run.id}
							onclick={() => (selectedId = run.id)}
						>
							<div class="run-top">
								<span
									class="run-dot"
									class:live={run.ok === null}
									class:ok={run.ok === true}
									class:fail={run.ok === false}
									aria-hidden="true"
								></span>
								<span class="run-agent">{run.agent}</span>
								<span class="run-time">{elapsedFor(run)}</span>
							</div>
							<span class="run-desc">{run.description}</span>
							<span class="run-meta">
								{run.summary || `${run.toolCalls} tool call${run.toolCalls === 1 ? '' : 's'}`}
							</span>
						</button>
					{/each}
				</aside>

				{#if activeRun}
					<section class="run-detail" aria-label={`Details for ${activeRun.agent}`}>
						<div class="detail-head">
							<div class="detail-title-row">
								<span class="agent-badge">{activeRun.agent}</span>
								<h3>{activeRun.description}</h3>
							</div>
							<div class="detail-meta">
								<span class="mono">{activeRun.model}</span>
								<span>·</span>
								<span>{elapsedFor(activeRun)}</span>
								<span>·</span>
								<span>
									{activeRun.ok === null
										? 'running…'
										: activeRun.ok
											? activeRun.summary || 'completed'
											: activeRun.summary || 'failed'}
								</span>
							</div>
						</div>

						{#if activeRun.steps.length > 0}
							<div class="trace">
								<div class="section-label">Tool trace ({activeRun.steps.length})</div>
								<ol class="step-list">
									{#each activeRun.steps as step, idx (`${step.callId ?? idx}:${idx}`)}
										<li class="step-item">
											<span
												class="step-dot"
												class:live={step.ok === null || step.ok === undefined}
												class:ok={step.ok === true}
												class:fail={step.ok === false}
												aria-hidden="true"
											></span>
											<div class="step-body">
												<span class="step-summary">{step.summary}</span>
												{#if step.result}
													<details class="step-detail">
														<summary>Output</summary>
														<pre>{step.result}</pre>
													</details>
												{/if}
											</div>
										</li>
									{/each}
								</ol>
							</div>
						{/if}

						<div class="report">
							<div class="section-label">Report</div>
							{#if activeRun.text.trim()}
								<div class="report-prose">
									<AssistantMessage text={activeRun.text} streaming={activeRun.ok === null} />
								</div>
							{:else}
								<p class="muted">
									{activeRun.ok === null ? 'Waiting for sub-agent summary…' : 'No prose report emitted.'}
								</p>
							{/if}
						</div>
					</section>
				{/if}
			{/if}
		</div>

		<div class="modal-foot">
			<div class="grow"></div>
			<button type="button" class="btn" onclick={onClose}>
				Close <span class="kbd">esc</span>
			</button>
		</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 60;
		background: var(--scrim);
		display: grid;
		place-items: center;
		padding: var(--sp-md);
		animation: scrim-in 140ms ease-out both;
	}

	.modal {
		width: min(760px, 100%);
		max-height: min(680px, calc(100vh - 32px));
		display: flex;
		flex-direction: column;
		background: var(--bg-raised);
		border: 1px solid var(--plate-line);
		border-radius: var(--r-xl);
		box-shadow: var(--shadow-pop);
		overflow: hidden;
		outline: none;
		animation: modal-in 170ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	@keyframes scrim-in {
		from {
			opacity: 0;
		}
		to {
			opacity: 1;
		}
	}

	@keyframes modal-in {
		from {
			opacity: 0;
			transform: translateY(6px) scale(0.985);
		}
		to {
			opacity: 1;
			transform: translateY(0) scale(1);
		}
	}

	.modal-head {
		display: flex;
		align-items: flex-start;
		justify-content: space-between;
		gap: var(--sp-md);
		padding: 16px 20px;
		background: var(--bg-panel);
		border-bottom: 1px solid var(--rule);
	}

	.modal-head h2 {
		margin: 0;
		font-family: var(--font-serif);
		font-size: 1.125rem;
		color: var(--ink);
	}

	.sub {
		margin: 3px 0 0;
		font-size: 0.78125rem;
		color: var(--ink-2);
	}

	.close-btn {
		font-size: 1.25rem;
		line-height: 1;
		padding: 2px 8px;
		border-radius: var(--r-md);
		color: var(--ink-2);
	}

	.close-btn:hover {
		background: var(--bg-soft);
		color: var(--ink);
	}

	.modal-body {
		flex: 1;
		min-height: 0;
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}

	.modal-body.split {
		display: grid;
		grid-template-columns: minmax(210px, 240px) minmax(0, 1fr);
	}

	.run-list {
		overflow-y: auto;
		border-right: 1px solid var(--rule-soft);
		background: var(--bg-panel);
		padding: 10px;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.run-row {
		display: flex;
		flex-direction: column;
		gap: 3px;
		text-align: left;
		padding: 9px 10px;
		border: 1px solid transparent;
		border-radius: var(--r-lg);
		transition:
			background-color 120ms ease-out,
			border-color 120ms ease-out;
	}

	.run-row:hover {
		background: var(--bg-soft);
	}

	.run-row.selected {
		background: var(--bg-raised);
		border-color: var(--rule);
		box-shadow: inset 3px 0 0 var(--duck);
	}

	.run-top {
		display: flex;
		align-items: center;
		gap: 7px;
	}

	.run-dot,
	.step-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		flex: none;
		background: var(--ink-3);
	}

	.run-dot.live,
	.step-dot.live {
		background: var(--duck);
		animation: pulse 1.2s ease-in-out infinite;
	}

	.run-dot.ok,
	.step-dot.ok {
		background: var(--ok);
	}

	.run-dot.fail,
	.step-dot.fail {
		background: var(--fail);
	}

	@keyframes pulse {
		0%,
		100% {
			opacity: 1;
		}
		50% {
			opacity: 0.35;
		}
	}

	.run-agent {
		font-family: var(--font-mono);
		font-size: 0.71875rem;
		font-weight: 600;
		color: var(--ink);
	}

	.run-time {
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--ink-3);
	}

	.run-desc {
		font-size: 0.78125rem;
		color: var(--ink);
		overflow: hidden;
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
	}

	.run-meta {
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--ink-3);
	}

	.run-detail {
		overflow-y: auto;
		padding: 16px 20px;
		display: flex;
		flex-direction: column;
		gap: 16px;
		min-width: 0;
	}

	.detail-title-row {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}

	.detail-title-row h3 {
		margin: 0;
		font-family: var(--font-serif);
		font-size: 1rem;
		color: var(--ink);
	}

	.agent-badge {
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		font-weight: 600;
		padding: 2px 7px;
		border-radius: 999px;
		background: var(--duck-soft);
		color: var(--duck-ink);
		border: 1px solid var(--rule);
	}

	.detail-meta {
		margin-top: 5px;
		display: flex;
		align-items: center;
		gap: 6px;
		flex-wrap: wrap;
		font-size: 0.75rem;
		color: var(--ink-3);
	}

	.mono {
		font-family: var(--font-mono);
	}

	.section-label {
		font-size: 0.6875rem;
		font-weight: 700;
		letter-spacing: 0.08em;
		text-transform: uppercase;
		color: var(--ink-3);
		margin-bottom: 8px;
	}

	.step-list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.step-item {
		display: flex;
		align-items: flex-start;
		gap: 9px;
		padding: 7px 10px;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-md);
		background: var(--bg-panel);
	}

	.step-dot {
		margin-top: 5px;
	}

	.step-body {
		min-width: 0;
		flex: 1;
	}

	.step-summary {
		font-family: var(--font-mono);
		font-size: 0.75rem;
		color: var(--ink);
		overflow-wrap: anywhere;
	}

	.step-detail {
		margin-top: 4px;
		font-size: 0.71875rem;
		color: var(--ink-3);
	}

	.step-detail summary {
		cursor: pointer;
	}

	.step-detail pre {
		margin: 6px 0 0;
		padding: 8px;
		border-radius: var(--r-md);
		background: var(--term);
		color: var(--term-text);
		max-height: 160px;
		overflow: auto;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}

	.report-prose {
		padding: 12px 14px;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
	}

	.muted {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--ink-3);
	}

	.modal-foot {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 12px 20px;
		background: var(--bg-panel);
		border-top: 1px solid var(--rule-soft);
	}

	.grow {
		flex: 1;
	}

	.empty {
		margin: 28px 24px;
		text-align: center;
		font-size: 0.84375rem;
		color: var(--ink-3);
	}

	@media (max-width: 640px) {
		.modal-body.split {
			grid-template-columns: 1fr;
		}
		.run-list {
			max-height: 160px;
			border-right: none;
			border-bottom: 1px solid var(--rule-soft);
		}
	}
</style>
