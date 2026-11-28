<script lang="ts">
	import type { Session } from '#lib/session.svelte';
	import {
		computeSparkBars,
		computeTimeBreakdown,
		formatDuration,
		formatTokens,
		formatUsd
	} from '#lib/stats';

	let { session, onClose }: { session: Session; onClose: () => void } = $props();

	type TabId = 'overview' | 'tokens' | 'time' | 'tools';

	let dialogEl: HTMLElement | undefined = $state();
	let tab = $state<TabId>('overview');
	let hoveredBar = $state<number | null>(null);

	const stats = $derived(session.stats);
	const bars = $derived(computeSparkBars(stats?.history));
	const timeSlices = $derived(stats ? computeTimeBreakdown(stats) : []);
	const cacheHitPct = $derived.by(() => {
		if (!stats || stats.cache_reported === 0 || stats.prompt_tokens === 0) return null;
		return Math.min(100, Math.round((stats.cached_tokens / stats.prompt_tokens) * 100));
	});
	const activeBar = $derived(
		hoveredBar !== null ? (bars[hoveredBar] ?? null) : (bars.at(-1) ?? null)
	);
	const maxToolCalls = $derived(
		stats && stats.tools.length > 0 ? Math.max(1, ...stats.tools.map((t) => t.calls)) : 1
	);

	$effect(() => {
		dialogEl?.focus();
	});

	$effect(() => {
		if (!session.closed) {
			void session.refreshStats();
		}
	});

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
		aria-labelledby="stats-modal-title"
		tabindex="-1"
		bind:this={dialogEl}
	>
		<div class="modal-head">
			<div>
				<h2 id="stats-modal-title">Session telemetry</h2>
				<p class="sub">
					<span class="mono">{stats?.model ?? session.currentModel ?? 'No model'}</span>
					{#if stats?.resumed}
						<span class="meta-dot" aria-hidden="true">·</span>
						<span>resumed session</span>
					{/if}
				</p>
			</div>
			<button type="button" class="close-btn" aria-label="Close session telemetry" onclick={onClose}>
				×
			</button>
		</div>

		<div class="tabs" role="tablist" aria-label="Telemetry sections">
			{#each [
				{ id: 'overview', label: 'Overview' },
				{ id: 'tokens', label: 'Tokens & Cost' },
				{ id: 'time', label: 'Time' },
				{ id: 'tools', label: stats ? `Tools (${stats.tools.length})` : 'Tools' }
			] as item (item.id)}
				<button
					type="button"
					role="tab"
					aria-selected={tab === item.id}
					class="tab-btn"
					class:active={tab === item.id}
					onclick={() => (tab = item.id as TabId)}
				>
					{item.label}
				</button>
			{/each}
		</div>

		<div class="modal-body">
			{#if !stats}
				<p class="empty">
					No session telemetry yet — complete a turn to record tokens, cache hits, timing, and tools.
				</p>
			{:else if tab === 'overview'}
				<div class="tiles">
					<div class="tile">
						<span class="tile-k">Turns · Requests</span>
						<strong class="tile-v">{stats.turns} <span class="tile-dim">/ {stats.requests}</span></strong>
						<span class="tile-sub">
							{stats.open_ms > 0 ? `${formatDuration(stats.open_ms)} open` : 'just started'}
						</span>
					</div>
					<div class="tile">
						<span class="tile-k">Tokens billed</span>
						<strong class="tile-v">{formatTokens(stats.prompt_tokens + stats.completion_tokens)}</strong>
						<span class="tile-sub">
							{formatTokens(stats.prompt_tokens)} in · {formatTokens(stats.completion_tokens)} out
						</span>
					</div>
					<div class="tile">
						<span class="tile-k">Prompt cache</span>
						<strong class="tile-v" class:ok-ink={cacheHitPct !== null && cacheHitPct >= 50}>
							{cacheHitPct !== null ? `${cacheHitPct}%` : '—'}
						</strong>
						<span class="tile-sub">
							{cacheHitPct !== null
								? `${formatTokens(stats.cached_tokens)} cached`
								: 'server did not report'}
						</span>
					</div>
					<div class="tile">
						<span class="tile-k">{stats.cost !== undefined ? 'Estimated cost' : 'Speed'}</span>
						<strong class="tile-v">
							{#if stats.cost !== undefined}
								{formatUsd(stats.cost)}
							{:else if stats.tokens_per_sec !== undefined}
								{stats.tokens_per_sec.toFixed(1)} tok/s
							{:else}
								—
							{/if}
						</strong>
						<span class="tile-sub">
							{#if stats.cost !== undefined && stats.tokens_per_sec !== undefined}
								{stats.tokens_per_sec.toFixed(1)} tok/s median
							{:else if stats.ttft_ms}
								TTFT {formatDuration(stats.ttft_ms[0])} median
							{:else if stats.unpriced > 0}
								{stats.unpriced} unpriced req{stats.unpriced === 1 ? '' : 's'}
							{:else}
								local / unpriced
							{/if}
						</span>
					</div>
				</div>

				{#if bars.length > 0}
					<div class="chart-card">
						<div class="chart-head">
							<span class="chart-title">Per-request tokens ({bars.length} recent)</span>
							<span class="legend">
								<span class="leg"><i class="sw cached"></i>cached</span>
								<span class="leg"><i class="sw fresh"></i>fresh</span>
								<span class="leg"><i class="sw out"></i>output</span>
							</span>
						</div>
						<svg
							class="bar-svg"
							viewBox={`0 0 ${Math.max(bars.length * 16, 120)} 76`}
							preserveAspectRatio="none"
							role="img"
							aria-label={`Stacked token usage across ${bars.length} model requests`}
							onmouseleave={() => (hoveredBar = null)}
						>
							{#each bars as bar, i (bar.index)}
								{@const x = i * 16 + 2}
								{@const w = 11}
								{@const hTotal = 68}
								{@const hCached = Math.max(bar.cached > 0 ? 1.5 : 0, bar.cachedFrac * hTotal)}
								{@const hFresh = Math.max(bar.freshPrompt > 0 ? 1.5 : 0, bar.freshFrac * hTotal)}
								{@const hOut = Math.max(bar.completion > 0 ? 1.5 : 0, bar.completionFrac * hTotal)}
								{@const yCached = 72 - hCached}
								{@const yFresh = yCached - hFresh}
								{@const yOut = Math.max(2, yFresh - hOut)}
								<g
									class="bar-col"
									class:active={hoveredBar === i}
									style:--i={i}
									tabindex="0"
									role="button"
									aria-label={`Request ${bar.index}: ${formatTokens(bar.totalTokens)} tokens`}
									onmouseenter={() => (hoveredBar = i)}
									onfocus={() => (hoveredBar = i)}
									onblur={() => {
										if (hoveredBar === i) hoveredBar = null;
									}}
								>
									<rect class="bar-hit" x={x - 2} y="0" width={w + 4} height="76" />
									{#if hCached > 0}
										<rect class="seg-cached" {x} y={yCached} width={w} height={hCached} rx="1.5" />
									{/if}
									{#if hFresh > 0}
										<rect class="seg-fresh" {x} y={yFresh} width={w} height={hFresh} rx="1.5" />
									{/if}
									{#if hOut > 0}
										<rect class="seg-out" {x} y={yOut} width={w} height={hOut} rx="1.5" />
									{/if}
								</g>
							{/each}
						</svg>
						{#if activeBar}
							<div class="chart-readout">
								<span class="ro-id">Req #{activeBar.index}</span>
								<span>{formatTokens(activeBar.cached)} cached</span>
								<span>{formatTokens(activeBar.freshPrompt)} fresh</span>
								<span>{formatTokens(activeBar.completion)} out</span>
								{#if activeBar.cacheHitPct !== null}
									<span class="ro-ok">{activeBar.cacheHitPct}% hit</span>
								{/if}
								{#if activeBar.cost !== null}
									<span>{formatUsd(activeBar.cost)}</span>
								{/if}
								{#if activeBar.ttftMs !== null}
									<span>TTFT {formatDuration(activeBar.ttftMs)}</span>
								{/if}
								{#if activeBar.tokensPerSec !== null}
									<span>{activeBar.tokensPerSec.toFixed(1)} tok/s</span>
								{/if}
							</div>
						{/if}
					</div>
				{/if}

				<div class="meta-strip">
					{#if stats.ttft_ms}
						<span class="meta-chip">
							TTFT {formatDuration(stats.ttft_ms[0])} med · {formatDuration(stats.ttft_ms[1])} max
						</span>
					{/if}
					<span class="meta-chip">
						{stats.compactions} compaction{stats.compactions === 1 ? '' : 's'}
					</span>
					<span class="meta-chip">
						{stats.pruned} pruned result{stats.pruned === 1 ? '' : 's'}
					</span>
					{#if stats.sampling && stats.sampling.length > 0}
						{#each stats.sampling as [k, v] (k)}
							<span class="meta-chip mono">{k}={v}</span>
						{/each}
					{/if}
				</div>
			{:else if tab === 'tokens'}
				<div class="kv-grid">
					<div class="kv-row">
						<span>Prompt tokens (billed)</span>
						<span class="mono">{stats.prompt_tokens.toLocaleString()}</span>
					</div>
					<div class="kv-row">
						<span>Served from KV cache</span>
						<span class="mono ok-ink">
							{stats.cached_tokens.toLocaleString()}
							{#if cacheHitPct !== null}({cacheHitPct}%){/if}
						</span>
					</div>
					{#if (stats.cache_write_tokens ?? 0) > 0}
						<div class="kv-row">
							<span>Cache write tokens</span>
							<span class="mono">{(stats.cache_write_tokens ?? 0).toLocaleString()}</span>
						</div>
					{/if}
					<div class="kv-row">
						<span>Completion tokens</span>
						<span class="mono">{stats.completion_tokens.toLocaleString()}</span>
					</div>
					{#if (stats.reasoning_tokens ?? 0) > 0}
						<div class="kv-row">
							<span>Reasoning / thinking tokens</span>
							<span class="mono">{(stats.reasoning_tokens ?? 0).toLocaleString()}</span>
						</div>
					{/if}
					<div class="kv-row">
						<span>Estimated spend</span>
						<span class="mono">
							{#if stats.cost !== undefined}
								{formatUsd(stats.cost)}
								{#if stats.unpriced > 0}
									<span class="muted"> (+{stats.unpriced} unpriced)</span>
								{/if}
							{:else}
								unpriced
							{/if}
						</span>
					</div>
					{#if stats.unreported > 0}
						<div class="kv-row">
							<span>Requests without usage report</span>
							<span class="mono">{stats.unreported}</span>
						</div>
					{/if}
				</div>

				{#if bars.length > 0}
					<div class="table-wrap">
						<table class="req-table">
							<thead>
								<tr>
									<th>#</th>
									<th>Prompt</th>
									<th>Cached</th>
									<th>Out</th>
									<th>Cost</th>
									<th>TTFT</th>
									<th>Speed</th>
								</tr>
							</thead>
							<tbody>
								{#each [...bars].reverse() as bar (bar.index)}
									<tr>
										<td class="mono">{bar.index}</td>
										<td class="mono">{formatTokens(bar.prompt)}</td>
										<td class="mono ok-ink">
											{bar.cacheHitPct !== null ? `${bar.cacheHitPct}%` : '—'}
										</td>
										<td class="mono">{formatTokens(bar.completion)}</td>
										<td class="mono">{bar.cost !== null ? formatUsd(bar.cost) : '—'}</td>
										<td class="mono">{bar.ttftMs !== null ? formatDuration(bar.ttftMs) : '—'}</td>
										<td class="mono">
											{bar.tokensPerSec !== null ? `${bar.tokensPerSec.toFixed(1)}/s` : '—'}
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}
			{:else if tab === 'time'}
				<div class="time-card">
					<div class="time-bar" role="img" aria-label="Session time distribution">
						{#each timeSlices as slice, i (slice.id)}
							{#if slice.pct > 0}
								<div
									class={`time-seg seg-${slice.id}`}
									style:width={`${slice.pct}%`}
									style:--i={i}
									title={`${slice.label}: ${formatDuration(slice.ms)} (${slice.pct}%)`}
								></div>
							{/if}
						{/each}
					</div>
					<div class="time-rows">
						{#each timeSlices as slice (slice.id)}
							<div class="time-row">
								<span class="time-label">
									<i class={`sw seg-${slice.id}`}></i>
									{slice.label}
								</span>
								<span class="mono time-val">
									{formatDuration(slice.ms)}
									<span class="muted">({slice.pct}%)</span>
								</span>
							</div>
						{/each}
					</div>
					{#if stats.resumed}
						<p class="note">Timings reflect activity since this saved session was resumed.</p>
					{/if}
				</div>
			{:else}
				{#if stats.tools.length === 0}
					<p class="empty">No tools have been called in this session yet.</p>
				{:else}
					<div class="tool-list">
						{#each stats.tools as tool, i (tool.name)}
							{@const pct = Math.max(4, Math.round((tool.calls / maxToolCalls) * 100))}
							{@const avg = tool.calls > 0 ? Math.round(tool.ms / tool.calls) : 0}
							<div class="tool-row" style:--i={i}>
								<div class="tool-head">
									<span class="mono tool-name">{tool.name}</span>
									<span class="tool-nums">
										<span class="mono">{tool.calls}×</span>
										{#if tool.failed > 0}
											<span class="fail-pill">{tool.failed} failed</span>
										{/if}
										<span class="mono muted">{formatDuration(tool.ms)}</span>
										<span class="mono muted">({formatDuration(avg)} avg)</span>
									</span>
								</div>
								<div class="tool-track" aria-hidden="true">
									<div
										class="tool-fill"
										class:has-fail={tool.failed > 0}
										style:width={`${pct}%`}
									></div>
								</div>
							</div>
						{/each}
					</div>
				{/if}
			{/if}
		</div>

		<div class="modal-foot">
			<button
				type="button"
				class="btn"
				disabled={session.closed}
				onclick={() => void session.refreshStats()}
			>
				Refresh
			</button>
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
		width: min(640px, 100%);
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
		padding: 16px 20px 12px;
		background: var(--bg-panel);
		border-bottom: 1px solid var(--rule-soft);
	}

	.modal-head h2 {
		margin: 0;
		font-family: var(--font-serif);
		font-size: 1.15rem;
		font-weight: 600;
		color: var(--ink);
	}

	.sub {
		margin: 3px 0 0;
		font-size: 0.75rem;
		color: var(--ink-3);
		display: flex;
		align-items: center;
		gap: 6px;
		flex-wrap: wrap;
	}

	.mono {
		font-family: var(--font-mono);
	}

	.meta-dot,
	.muted {
		color: var(--ink-3);
	}

	.ok-ink {
		color: var(--ok);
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

	.tabs {
		display: flex;
		gap: 4px;
		padding: 0 20px;
		background: var(--bg-panel);
		border-bottom: 1px solid var(--rule);
	}

	.tab-btn {
		padding: 8px 12px;
		font-size: 0.78125rem;
		font-weight: 600;
		color: var(--ink-3);
		border-bottom: 2px solid transparent;
		margin-bottom: -1px;
		transition:
			color 120ms ease-out,
			border-color 140ms ease-out;
	}

	.tab-btn:hover {
		color: var(--ink);
	}

	.tab-btn.active {
		color: var(--ink);
		border-bottom-color: var(--duck);
	}

	.modal-body {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		overscroll-behavior: contain;
		padding: var(--sp-md) 20px;
		display: flex;
		flex-direction: column;
		gap: 14px;
	}

	.tiles {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
		gap: 10px;
	}

	.tile {
		display: flex;
		flex-direction: column;
		gap: 3px;
		padding: 10px 12px;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
	}

	.tile-k {
		font-size: 0.6875rem;
		font-weight: 600;
		letter-spacing: 0.05em;
		text-transform: uppercase;
		color: var(--ink-3);
	}

	.tile-v {
		font-family: var(--font-mono);
		font-size: 1.0625rem;
		font-weight: 600;
		color: var(--ink);
	}

	.tile-dim {
		font-weight: 400;
		font-size: 0.84375rem;
		color: var(--ink-3);
	}

	.tile-sub {
		font-size: 0.71875rem;
		color: var(--ink-2);
	}

	.chart-card {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 12px 14px;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
	}

	.chart-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 10px;
		flex-wrap: wrap;
	}

	.chart-title {
		font-size: 0.78125rem;
		font-weight: 600;
		color: var(--ink);
	}

	.legend {
		display: inline-flex;
		align-items: center;
		gap: 10px;
		font-size: 0.6875rem;
		color: var(--ink-3);
	}

	.leg {
		display: inline-flex;
		align-items: center;
		gap: 4px;
	}

	.sw {
		display: inline-block;
		width: 8px;
		height: 8px;
		border-radius: 2px;
	}

	.sw.cached {
		background: var(--ok);
	}
	.sw.fresh {
		background: var(--sky);
	}
	.sw.out {
		background: var(--duck);
	}

	.bar-svg {
		width: 100%;
		height: 92px;
		display: block;
		overflow: visible;
	}

	.bar-col {
		cursor: pointer;
		outline: none;
		transform-box: fill-box;
		transform-origin: center bottom;
		animation: bar-rise 340ms cubic-bezier(0.22, 1, 0.36, 1) calc(var(--i, 0) * 24ms) both;
	}

	.bar-col.active .seg-cached,
	.bar-col.active .seg-fresh,
	.bar-col.active .seg-out,
	.bar-col:focus-visible .seg-cached,
	.bar-col:focus-visible .seg-fresh,
	.bar-col:focus-visible .seg-out {
		filter: brightness(1.12);
	}

	.bar-hit {
		fill: transparent;
	}

	.seg-cached {
		fill: var(--ok);
	}
	.seg-fresh {
		fill: var(--sky);
	}
	.seg-out {
		fill: var(--duck);
	}

	@keyframes bar-rise {
		from {
			transform: scaleY(0.08);
			opacity: 0.25;
		}
		to {
			transform: scaleY(1);
			opacity: 1;
		}
	}

	.chart-readout {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 10px;
		padding-top: 6px;
		border-top: 1px solid var(--rule-soft);
		font-family: var(--font-mono);
		font-size: 0.71875rem;
		color: var(--ink-2);
	}

	.ro-id {
		font-weight: 600;
		color: var(--ink);
	}

	.ro-ok {
		color: var(--ok);
		font-weight: 600;
	}

	.meta-strip {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.meta-chip {
		padding: 3px 9px;
		border-radius: 999px;
		border: 1px solid var(--rule-soft);
		background: var(--bg-panel);
		font-size: 0.71875rem;
		color: var(--ink-2);
	}

	.kv-grid {
		display: flex;
		flex-direction: column;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
		overflow: hidden;
	}

	.kv-row {
		display: flex;
		align-items: baseline;
		justify-content: space-between;
		gap: 12px;
		padding: 8px 12px;
		font-size: 0.8125rem;
		border-bottom: 1px solid var(--rule-soft);
	}

	.kv-row:last-child {
		border-bottom: none;
	}

	.table-wrap {
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		overflow-x: auto;
		background: var(--bg-panel);
	}

	.req-table {
		width: 100%;
		border-collapse: collapse;
		font-size: 0.75rem;
	}

	.req-table th,
	.req-table td {
		padding: 6px 10px;
		text-align: right;
		border-bottom: 1px solid var(--rule-soft);
		white-space: nowrap;
	}

	.req-table th:first-child,
	.req-table td:first-child {
		text-align: left;
	}

	.req-table th {
		font-size: 0.6875rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--ink-3);
		background: var(--bg-soft);
	}

	.req-table tbody tr:last-child td {
		border-bottom: none;
	}

	.time-card {
		display: flex;
		flex-direction: column;
		gap: 12px;
		padding: 14px;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
	}

	.time-bar {
		display: flex;
		height: 14px;
		border-radius: 999px;
		overflow: hidden;
		background: var(--bg-soft);
		border: 1px solid var(--rule);
	}

	.time-seg {
		height: 100%;
		transform-origin: left center;
		animation: seg-grow 320ms cubic-bezier(0.22, 1, 0.36, 1) calc(var(--i, 0) * 55ms) both;
	}

	@keyframes seg-grow {
		from {
			transform: scaleX(0);
		}
		to {
			transform: scaleX(1);
		}
	}

	.seg-model {
		background: var(--duck);
	}
	.seg-tools {
		background: var(--sky);
	}
	.seg-approval {
		background: var(--beak);
	}
	.seg-idle {
		background: var(--rule);
	}

	.time-rows {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.time-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		font-size: 0.8125rem;
	}

	.time-label {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		color: var(--ink);
	}

	.time-val {
		font-size: 0.78125rem;
		color: var(--ink-2);
	}

	.note {
		margin: 0;
		font-size: 0.75rem;
		color: var(--ink-3);
	}

	.tool-list {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.tool-row {
		display: flex;
		flex-direction: column;
		gap: 5px;
		padding: 9px 12px;
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
	}

	.tool-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 10px;
		flex-wrap: wrap;
	}

	.tool-name {
		font-size: 0.8125rem;
		font-weight: 600;
		color: var(--ink);
	}

	.tool-nums {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		font-size: 0.75rem;
		color: var(--ink-2);
	}

	.fail-pill {
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		font-weight: 600;
		padding: 1px 6px;
		border-radius: 999px;
		background: var(--fail-soft);
		color: var(--fail);
	}

	.tool-track {
		height: 6px;
		border-radius: 999px;
		background: var(--bg-soft);
		overflow: hidden;
	}

	.tool-fill {
		height: 100%;
		border-radius: 999px;
		background: var(--sky);
		transform-origin: left center;
		animation: seg-grow 320ms cubic-bezier(0.22, 1, 0.36, 1) calc(var(--i, 0) * 35ms) both;
	}

	.tool-fill.has-fail {
		background: var(--beak);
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
		margin: 20px 0;
		text-align: center;
		font-size: 0.84375rem;
		color: var(--ink-3);
	}
</style>
