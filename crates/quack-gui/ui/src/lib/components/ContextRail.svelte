<script lang="ts">
	import PlanRiver from '#lib/components/PlanRiver.svelte';
	import { compactCount as fmtTokens, summarizePlan } from '#lib/jobs';
	import { sortMemoryNotes } from '#lib/memory';
	import type { Session } from '#lib/session.svelte';
	import { computeSparkBars, formatDuration, formatUsd } from '#lib/stats';

	let {
		session,
		onOpenDiff,
		onOpenMemory = () => {},
		onOpenDiagnostics = () => {},
		onOpenStats = () => {},
		onOpenTasks = () => {},
		onOpenCompat = () => {}
	}: {
		session: Session;
		onOpenDiff: (path: string, trigger: HTMLButtonElement) => void;
		onOpenMemory?: (target?: { scope: string; name: string; create?: boolean }) => void;
		onOpenDiagnostics?: () => void;
		onOpenStats?: () => void;
		onOpenTasks?: () => void;
		onOpenCompat?: () => void;
	} = $props();

	const sortedMemory = $derived(sortMemoryNotes(session.memoryNotes));

	let contextOpen = $state(false);
	let hoveredSpark = $state<number | null>(null);

	const plan = $derived(summarizePlan(session.plan));
	const busy = $derived(session.streaming || session.turnPending);
	const disabled = $derived(
		session.closed ||
			session.starting ||
			session.switching ||
			session.setupWorking ||
			busy ||
			!!session.trust ||
			!session.currentModel
	);

	// ---- context ----
	const gauge = $derived.by(() => {
		const c = session.context;
		if (!c) return null;
		const base = c.budget ?? c.window;
		if (!base) return null;
		const used = Math.min(1, c.used / base);
		const threshold = c.threshold ? Math.min(1, c.threshold / base) : null;
		const near = c.threshold !== null && c.used >= c.threshold * 0.9;
		return { used, threshold, near, usedTokens: c.used, base };
	});

	// ---- usage ----
	const stats = $derived(session.stats);
	const spark = $derived(computeSparkBars(stats?.history));
	const activeSparkBar = $derived(hoveredSpark !== null ? (spark[hoveredSpark] ?? null) : null);
	const cachedShare = $derived.by(() => {
		if (!stats || stats.prompt_tokens === 0 || stats.cache_reported === 0) return null;
		return stats.cached_tokens / stats.prompt_tokens;
	});
	const liveTokensPerSec = $derived(session.speed?.tokensPerSec ?? stats?.tokens_per_sec ?? null);
	const liveCacheHitPercent = $derived.by(() => {
		if (cachedShare !== null) return Math.min(100, Math.round(cachedShare * 100));
		return session.cacheHitPercent;
	});

	// ---- loaded skills & LSP ----
	const skillByName = $derived(new Map(session.skills.map((skill) => [skill.name, skill])));
	const loadedSkillSet = $derived(new Set(session.loadedSkills));
	const loadedLsp = $derived(
		session.lspServers.filter((srv) => srv.state !== 'idle' && srv.state !== 'not installed')
	);

	// ---- files ----
	const files = $derived(session.editedFiles);

	const profileName = $derived(
		session.currentProfile && session.currentProfile !== 'empty' ? session.currentProfile : null
	);
</script>

<aside class="context-rail cloth" aria-label="Chat context">
	<section aria-labelledby="ctx-rail-context">
		<h2 id="ctx-rail-context">
			Context
			{#if gauge}
				<span class={['pct', { near: gauge.near }]}>{Math.round(gauge.used * 100)}%</span>
			{/if}
		</h2>
		{#if gauge}
			<button
				type="button"
				class="gauge-wrap"
				aria-expanded={contextOpen}
				onclick={() => {
					if (!contextOpen && !session.contextReport) void session.refreshContext();
					contextOpen = !contextOpen;
				}}
			>
				<div
					class="gauge"
					role="img"
					aria-label={`Context ${fmtTokens(gauge.usedTokens)} of ${fmtTokens(gauge.base)} tokens`}
				>
					<div class={['g-fill', { near: gauge.near }]} style:--fill={gauge.used}></div>
					{#if gauge.threshold !== null}
						<div class="g-thresh" style:--t={gauge.threshold} title="Pruning starts here"></div>
					{/if}
				</div>
				<div class="g-note">{fmtTokens(gauge.usedTokens)} of {fmtTokens(gauge.base)} tokens</div>
			</button>
			<div class={['ctx-drawer', { open: contextOpen }]}>
				<div class="ctx-drawer-inner">
					<div class="segments">
						{#if session.contextReport}
							{#each session.contextReport.segments as segment (segment.name)}
								<div class="segment">
									<span class="s-name">{segment.name}</span>
									<span class="s-tokens">{fmtTokens(segment.tokens)}</span>
									<span class="s-detail">{segment.detail}</span>
								</div>
							{/each}
							{#if session.contextReport.note}
								<p class="s-note">{session.contextReport.note}</p>
							{/if}
						{:else}
							<p class="s-note">reading the context…</p>
						{/if}
						<button
							type="button"
							class="mini wide"
							{disabled}
							onclick={() => void session.compact()}
							title="Summarize older history into a shorter carry"
						>
							Compact now
						</button>
					</div>
				</div>
			</div>
		{:else}
			<p class="s-note">no context yet — send a message</p>
		{/if}
		{#if liveTokensPerSec !== null || liveCacheHitPercent !== null}
			<div class="g-meta">
				{#if liveTokensPerSec !== null}
					<span>{liveTokensPerSec.toFixed(0)} tokens/s</span>
				{/if}
				{#if liveTokensPerSec !== null && liveCacheHitPercent !== null}
					<span class="g-sep" aria-hidden="true">·</span>
				{/if}
				{#if liveCacheHitPercent !== null}
					<span class="g-cache">{liveCacheHitPercent}% cache hit</span>
				{/if}
			</div>
		{/if}
		{#if profileName}
			<div class="profile-note">
				<span class="profile-k">profile</span>
				<span class="profile-v">{profileName}</span>
			</div>
		{/if}
	</section>

	{#if plan.total > 0}
		<section aria-labelledby="ctx-rail-plan">
			<h2 id="ctx-rail-plan">
				Plan
				<span class={['count', { complete: plan.complete }]}>{plan.done}/{plan.total}</span>
				<span class={['pct', { complete: plan.complete }]}>{plan.percent}%</span>
			</h2>
			<PlanRiver
				done={plan.done}
				total={plan.total}
				percent={plan.percent}
				active={plan.steps.some((step) => step.state === '~')}
				complete={plan.complete}
			/>
			<ol class="plan">
				{#each plan.steps as item, i (`${i}:${item.text}`)}
					<li class={{ done: item.state === 'x', doing: item.state === '~' }}>
						<span class="mark" aria-hidden="true">{item.state === 'x' ? '✓' : i + 1}</span>
						<span class="sr-only">
							{item.state === 'x' ? 'Done: ' : item.state === '~' ? 'In progress: ' : 'Pending: '}
						</span>
						<span class="p-text">{item.text}</span>
						{#if item.state === '~'}<span class="tag">now</span>{/if}
					</li>
				{/each}
			</ol>
		</section>
	{/if}

	{#if files.length > 0}
		<section aria-labelledby="ctx-rail-files">
			<h2 id="ctx-rail-files">
				Files
				<span class="count">{files.length}</span>
				<button
					type="button"
					class="mini push-right"
					{disabled}
					onclick={() => void session.undo()}
					title="Undo the last edit call"
				>
					Undo last
				</button>
			</h2>
			<p class="s-note">files this job has changed · select a file to review its edits</p>
			<ul class="files">
				{#each files as file (file.path)}
					<li class="file-row">
						<button
							type="button"
							class="f-open"
							aria-haspopup="dialog"
							title={`Review edits to ${file.path}`}
							disabled={!!session.approval || !!session.questions || !!session.stepLimit || !!session.trust || session.setupOpen}
							onclick={(e) => onOpenDiff(file.path, e.currentTarget)}
						>
							<span class="f-path">{file.path}</span>
							<span class="f-counts">
								<span class="f-add">+{file.adds}</span>
								<span class="f-del">−{file.dels}</span>
							</span>
						</button>
						<button
							type="button"
							class="f-reveal"
							disabled={session.closed}
							title={`Reveal ${file.path} in file manager`}
							aria-label={`Reveal ${file.path} in file manager`}
							onclick={() => void session.revealFile(file.path, false)}
						>
							↗
						</button>
					</li>
				{/each}
			</ul>
		</section>
	{/if}

	{#if stats}
		<section aria-labelledby="ctx-rail-usage">
			<h2 id="ctx-rail-usage">
				Usage
				<button
					type="button"
					class="mini push-right"
					disabled={session.closed}
					onclick={onOpenStats}
					title="Open full session telemetry charts and tool breakdown"
				>
					Details
				</button>
			</h2>
			<dl class="log">
				<div><dt>cost</dt><dd>{stats.cost !== undefined ? formatUsd(stats.cost) : '—'}</dd></div>
				<div><dt>turns</dt><dd>{stats.turns}</dd></div>
				<div><dt>sent</dt><dd>{fmtTokens(stats.prompt_tokens + stats.completion_tokens)}</dd></div>
				<div>
					<dt>cache hit</dt>
					<dd>{cachedShare !== null ? `${Math.round(cachedShare * 100)}%` : '—'}</dd>
				</div>
				{#if (stats.cache_write_tokens ?? 0) > 0}
					<div><dt>cache write</dt><dd>{fmtTokens(stats.cache_write_tokens ?? 0)}</dd></div>
				{/if}
				{#if (stats.reasoning_tokens ?? 0) > 0}
					<div><dt>reasoning</dt><dd>{fmtTokens(stats.reasoning_tokens ?? 0)}</dd></div>
				{/if}
				{#if stats.tokens_per_sec}
					<div><dt>speed</dt><dd>{stats.tokens_per_sec.toFixed(0)} tokens/s</dd></div>
				{/if}
				{#if session.speed}
					<div><dt>last call</dt><dd>{session.speed.ttftMs} ms to first token</dd></div>
				{/if}
			</dl>
			{#if spark.length > 1}
				<svg
					class="spark"
					viewBox="0 0 {spark.length * 8} 26"
					preserveAspectRatio="none"
					role="img"
					aria-label={`Per-request token usage across ${spark.length} calls`}
					onmouseleave={() => (hoveredSpark = null)}
				>
					{#each spark as bar, i (bar.index)}
						{@const cachedH = bar.cachedFrac * 24}
						{@const freshH = (bar.freshFrac + bar.completionFrac) * 24}
						<g
							class={['sp-col', { active: hoveredSpark === i }]}
							tabindex="0"
							role="button"
							aria-label={`Request ${bar.index}: ${fmtTokens(bar.totalTokens)} tokens`}
							onmouseenter={() => (hoveredSpark = i)}
							onfocus={() => (hoveredSpark = i)}
							onblur={() => {
								if (hoveredSpark === i) hoveredSpark = null;
							}}
							onclick={onOpenStats}
							onkeydown={(e) => {
								if (e.key === 'Enter' || e.key === ' ') {
									e.preventDefault();
									onOpenStats();
								}
							}}
						>
							<rect x={i * 8} y="0" width="8" height="26" class="sp-hit" />
							<rect x={i * 8 + 1} y={26 - cachedH} width="6" height={cachedH} class="sp-cached" />
							<rect x={i * 8 + 1} y={26 - cachedH - freshH} width="6" height={freshH} class="sp-fresh" />
						</g>
					{/each}
				</svg>
				{#if activeSparkBar}
					<p class="s-note spark-readout">
						#{activeSparkBar.index} · {fmtTokens(activeSparkBar.cached)} cached · {fmtTokens(activeSparkBar.freshPrompt)} fresh · {fmtTokens(activeSparkBar.completion)} out{#if activeSparkBar.cacheHitPct !== null} · {activeSparkBar.cacheHitPct}%{/if}
					</p>
				{:else}
					<p class="s-note">hover a bar or open Details · lighter share reused from cache</p>
				{/if}
			{:else if cachedShare !== null && cachedShare > 0}
				<p class="s-note">reused from memory — faster &amp; lower cost</p>
			{/if}
		</section>
	{/if}

	{#if session.agents.length > 0}
		<section aria-labelledby="ctx-rail-agents">
			<h2 id="ctx-rail-agents">
				Sub-agents
				<span class="count">{session.agents.length}</span>
				<button
					type="button"
					class="mini push-right"
					onclick={onOpenTasks}
					title="Open full sub-agent traces and reports"
				>
					Inspect
				</button>
			</h2>
			<ul class="agents">
				{#each session.agents as run (run.id)}
					<li>
						<details class="agent-card">
							<summary class="a-head">
								<span
									class={['dot', { still: run.ok !== null, ok: run.ok === true, fail: run.ok === false }]}
									aria-hidden="true"
								></span>
								<span class="a-name">{run.agent}</span>
								{#if run.durationMs !== null}
									<span class="a-dur">{formatDuration(run.durationMs)}</span>
								{:else if run.toolCalls > 0}
									<span class="a-dur">{run.toolCalls} tools</span>
								{/if}
							</summary>
							<p class="a-desc">{run.description}</p>
							{#if run.steps.length > 0}
								<ul class="a-steps">
									{#each run.steps.slice(-4) as step, idx (`${step.callId ?? idx}:${idx}`)}
										<li class={{ ok: step.ok === true, fail: step.ok === false }}>
											{step.summary}
										</li>
									{/each}
								</ul>
							{/if}
							{#if run.text}<p class="a-text">{run.text.slice(-200)}</p>{/if}
							{#if run.summary}
								<p class="a-sum">{run.ok === false ? 'returned with findings' : ''} {run.summary}</p>
							{/if}
						</details>
					</li>
				{/each}
			</ul>
		</section>
	{/if}

	{#if loadedLsp.length > 0}
		<section aria-labelledby="ctx-rail-lsp">
			<h2 id="ctx-rail-lsp">
				LSP
				<span class="count">{loadedLsp.length}</span>
				<button
					type="button"
					class="mini push-right"
					disabled={session.closed}
					onclick={onOpenDiagnostics}
					title="Inspect LSP diagnostics"
				>
					Diagnostics
				</button>
			</h2>
			<ul class="loaded-list">
				{#each loadedLsp as srv (`${srv.id}:${srv.root}`)}
					<li class="loaded-row" title={srv.detail || srv.command}>
						<span
							class={[
								'status-dot',
								{
									ready: srv.state === 'ready',
									busy: srv.state === 'starting' || srv.state === 'indexing',
									fail: srv.state === 'failed' || srv.state === 'exited'
								}
							]}
							aria-hidden="true"
						></span>
						<span class="loaded-main">
							<span class="k-name">
								{srv.root && srv.root !== '.' ? `${srv.id} · ${srv.root}` : srv.id}
							</span>
							{#if srv.state === 'indexing' && srv.detail}
								<span class="k-desc">{srv.detail}</span>
							{/if}
						</span>
						<span class="lsp-meta">
							{#if srv.errors > 0}
								<span class="lsp-err">{srv.errors}e</span>
							{/if}
							{#if srv.warnings > 0}
								<span class="lsp-warn">{srv.warnings}w</span>
							{/if}
							{#if srv.errors === 0 && srv.warnings === 0}
								<span
									class={[
										'lsp-state',
										{
											ready: srv.state === 'ready',
											busy: srv.state === 'starting' || srv.state === 'indexing',
											fail: srv.state === 'failed' || srv.state === 'exited'
										}
									]}
								>
									{srv.state}
								</span>
							{/if}
						</span>
					</li>
				{/each}
			</ul>
		</section>
	{/if}

	{#if session.loadedSkills.length > 0 || session.skills.length > 0 || session.compatFolders.length > 0}
		<section aria-labelledby="ctx-rail-skills">
			{#if session.loadedSkills.length > 0}
				<h2 id="ctx-rail-skills">
					Skills
					<span class="count active-count">{session.loadedSkills.length} loaded</span>
					{#if session.compatFolders.length > 0}
						<button type="button" class="mini push-right" onclick={onOpenCompat}>
							Import ({session.compatFolders.length})
						</button>
					{/if}
				</h2>
				<ul class="loaded-list">
					{#each session.loadedSkills as name (name)}
						{@const info = skillByName.get(name)}
						<li class="loaded-row" title={info?.description || name}>
							<span class="status-dot ready" aria-hidden="true"></span>
							<span class="loaded-main">
								<span class="k-name">{name}</span>
								{#if info?.description}
									<span class="k-desc">{info.description}</span>
								{/if}
							</span>
						</li>
					{/each}
				</ul>
				{#if session.skills.length > 0}
					<details class="kit">
						<summary>
							<span class="kit-label">Available skills<span class="count">{session.skills.length}</span></span>
						</summary>
						<ul class="skills">
							{#each session.skills as skill (skill.name)}
								<li>
									<span class="k-head">
										<span class="k-name">{skill.name}</span>
										{#if loadedSkillSet.has(skill.name)}
											<span class="k-loaded">loaded</span>
										{/if}
									</span>
									<span class="k-desc">{skill.description}</span>
								</li>
							{/each}
						</ul>
					</details>
				{/if}
			{:else if session.skills.length > 0}
				<details class="kit">
					<summary>
						<h2 id="ctx-rail-skills">
							Skills<span class="count">{session.skills.length}</span>
						</h2>
					</summary>
					<ul class="skills">
						{#each session.skills as skill (skill.name)}
							<li>
								<span class="k-name">{skill.name}</span>
								<span class="k-desc">{skill.description}</span>
							</li>
						{/each}
					</ul>
				</details>
				{#if session.compatFolders.length > 0}
					<button type="button" class="mini wide" onclick={onOpenCompat}>
						Import {session.compatFolders.length} other-agent folder{session.compatFolders.length === 1 ? '' : 's'}…
					</button>
				{/if}
			{:else}
				<h2 id="ctx-rail-skills">
					Skills
					<button type="button" class="mini push-right" onclick={onOpenCompat}>
						Import ({session.compatFolders.length})
					</button>
				</h2>
				<p class="s-note">other-agent folders detected for optional import</p>
			{/if}
		</section>
	{/if}

	<section aria-labelledby="ctx-rail-memory">
		<h2 id="ctx-rail-memory">
			Memory
			{#if sortedMemory.length > 0}<span class="count">{sortedMemory.length}</span>{/if}
			<button
				type="button"
				class="mini push-right"
				disabled={session.closed || session.starting}
				onclick={() => onOpenMemory()}
				title="Open memory viewer and editor"
			>
				Manage
			</button>
		</h2>
		{#if session.memoryIndexFill >= 80}
			<p class="s-note mem-warn">Index {session.memoryIndexFill}% full</p>
		{/if}
		{#if sortedMemory.length > 0}
			<ul class="mem-list">
				{#each sortedMemory.slice(0, 6) as note (`${note.scope}:${note.name}`)}
					<li>
						<button
							type="button"
							class="mem-item"
							disabled={session.closed || session.starting}
							title={note.description ? `${note.description} (${note.path})` : note.path}
							onclick={() => onOpenMemory({ scope: note.scope, name: note.name })}
						>
							<span class="mem-name">{note.name}</span>
							<span class={['mem-scope', { project: note.scope === 'project' }]}>{note.scope}</span>
						</button>
					</li>
				{/each}
			</ul>
			{#if sortedMemory.length > 6}
				<button
					type="button"
					class="mini wide"
					disabled={session.closed || session.starting}
					onclick={() => onOpenMemory()}
				>
					Show all {sortedMemory.length} notes
				</button>
			{/if}
		{:else}
			<p class="s-note">no notes saved yet</p>
			<button
				type="button"
				class="mini"
				disabled={session.closed || session.starting}
				onclick={() => onOpenMemory({ scope: 'project', name: '', create: true })}
			>
				+ Add note
			</button>
		{/if}
	</section>
</aside>

<style>
	.context-rail {
		min-width: 0;
		min-height: 0;
		height: 100%;
		overflow-x: hidden;
		overflow-y: auto;
		overscroll-behavior: contain;
		color: var(--cloth-ink);
		padding: 16px 14px 28px;
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		gap: 22px;
		align-content: start;
		border-left: 1px solid var(--cloth-deep);
	}

	section,
	.files,
	.loaded-list,
	.loaded-main,
	.skills,
	.skills li,
	.mem-list,
	.agents,
	.a-steps {
		grid-template-columns: minmax(0, 1fr);
	}

	section {
		display: grid;
		gap: 8px;
		overflow-wrap: anywhere;
	}

	h2 {
		margin: 0;
		font-size: 0.6875rem;
		font-weight: 600;
		letter-spacing: 0.14em;
		text-transform: uppercase;
		color: var(--cloth-dim);
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		min-height: 22px;
	}

	.count {
		font-family: var(--font-mono);
		font-weight: 400;
		letter-spacing: 0;
		color: var(--cloth-mut);
	}

	.mini {
		font-size: 0.71875rem;
		font-weight: 500;
		color: var(--cloth-ink);
		border: 1px solid rgba(219, 228, 233, 0.35);
		border-radius: 999px;
		padding: 2px 9px;
		letter-spacing: 0;
		text-transform: none;
		transition:
			border-color 120ms ease-out,
			background-color 120ms ease-out;
	}

	.mini:hover:not(:disabled) {
		border-color: rgba(219, 228, 233, 0.7);
		background: rgba(240, 248, 252, 0.06);
	}

	.mini.wide {
		width: 100%;
		text-align: center;
		padding: 5px 9px;
	}

	.push-right {
		margin-left: auto;
	}

	/* context */
	.pct {
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: 0.75rem;
		letter-spacing: 0;
		color: var(--cloth-ink);
	}

	.pct.near {
		color: var(--duck);
	}

	.pct.complete,
	.count.complete {
		color: var(--cloth-ok);
	}

	.gauge-wrap {
		display: grid;
		gap: 5px;
		text-align: left;
	}

	.gauge {
		position: relative;
		height: 12px;
		border: 1px solid rgba(219, 228, 233, 0.4);
		border-radius: 999px;
		background: rgba(8, 16, 24, 0.3);
		overflow: hidden;
	}

	.g-fill {
		position: absolute;
		inset: 1px auto 1px 1px;
		width: calc((100% - 2px) * var(--fill));
		border-radius: 999px;
		background: var(--sky);
		transition: width 300ms ease-out;
	}

	.g-fill.near {
		background: var(--duck);
	}

	.g-thresh {
		position: absolute;
		top: -1px;
		bottom: -1px;
		left: calc(100% * var(--t));
		width: 0;
		border-left: 2px dashed var(--cloth-fail);
		opacity: 0.9;
	}

	.g-note {
		font-size: 0.6875rem;
		color: var(--cloth-mut);
	}

	.g-meta {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 5px;
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--cloth-dim);
	}

	.g-sep {
		color: var(--cloth-mut);
	}

	.g-cache {
		color: var(--cloth-ink);
	}

	.profile-note {
		display: flex;
		align-items: baseline;
		gap: 6px;
		font-family: var(--font-mono);
		font-size: 0.6875rem;
	}

	.profile-k {
		color: var(--cloth-mut);
	}

	.profile-v {
		color: var(--cloth-dim);
	}

	.ctx-drawer {
		display: grid;
		grid-template-rows: 0fr;
		opacity: 0;
		transition:
			grid-template-rows 200ms cubic-bezier(0.22, 1, 0.36, 1),
			opacity 180ms ease-out;
	}

	.ctx-drawer.open {
		grid-template-rows: 1fr;
		opacity: 1;
	}

	.ctx-drawer-inner {
		overflow: hidden;
		min-height: 0;
	}

	.segments {
		display: grid;
		gap: 6px;
		padding-top: 4px;
	}

	.segment {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: 0 8px;
		font-size: 0.71875rem;
	}

	.s-name {
		color: var(--cloth-ink);
	}

	.s-tokens {
		font-family: var(--font-mono);
		color: var(--cloth-dim);
	}

	.s-detail {
		grid-column: 1 / -1;
		color: var(--cloth-mut);
		font-size: 0.65625rem;
	}

	.s-note {
		margin: 0;
		font-size: 0.6875rem;
		color: var(--cloth-mut);
	}

	/* usage */
	.log {
		margin: 0;
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 6px 12px;
	}

	.log div {
		display: grid;
		gap: 1px;
	}

	.log dt {
		font-size: 0.65625rem;
		letter-spacing: 0.08em;
		text-transform: uppercase;
		color: var(--cloth-mut);
	}

	.log dd {
		margin: 0;
		font-family: var(--font-mono);
		font-size: 0.78125rem;
		color: var(--cloth-ink);
	}

	.spark {
		width: 100%;
		min-height: 1.625rem;
		display: block;
	}

	.sp-col {
		cursor: pointer;
		outline: none;
	}

	.sp-hit {
		fill: transparent;
	}

	.sp-cached {
		fill: rgba(219, 228, 233, 0.4);
		transition: opacity 120ms ease-out;
	}

	.sp-fresh {
		fill: var(--duck);
		transition: opacity 120ms ease-out;
	}

	.sp-col.active .sp-cached,
	.sp-col:focus-visible .sp-cached {
		fill: rgba(219, 228, 233, 0.78);
	}

	.sp-col.active .sp-fresh,
	.sp-col:focus-visible .sp-fresh {
		filter: brightness(1.18);
	}

	.spark-readout {
		font-family: var(--font-mono);
		color: var(--cloth-ink);
	}

	/* files */
	.files {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 4px;
	}

	.file-row {
		display: flex;
		align-items: flex-start;
		gap: 4px;
	}

	.f-reveal {
		flex: none;
		width: 1.75rem;
		height: 1.875rem;
		display: grid;
		place-items: center;
		border: 1px solid rgba(219, 228, 233, 0.25);
		border-radius: 8px;
		background: rgba(240, 248, 252, 0.04);
		color: var(--cloth-mut);
		font-size: 0.75rem;
	}

	.f-reveal:hover:not(:disabled) {
		color: var(--cloth-ink);
		border-color: rgba(219, 228, 233, 0.65);
		background: rgba(240, 248, 252, 0.08);
	}

	.f-open {
		flex: 1;
		min-width: 0;
		border: 1px solid rgba(219, 228, 233, 0.25);
		border-radius: 8px;
		background: rgba(240, 248, 252, 0.04);
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 8px;
		padding: 7px 10px;
		text-align: start;
	}

	.f-open:hover:not(:disabled) {
		border-color: rgba(219, 228, 233, 0.65);
		background: rgba(240, 248, 252, 0.08);
	}

	.f-path {
		flex: 1;
		min-width: 0;
		font-family: var(--font-mono);
		font-size: 0.71875rem;
		color: var(--cloth-ink);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.f-counts {
		display: inline-flex;
		flex-wrap: wrap;
		gap: 6px;
		font-family: var(--font-mono);
		font-size: 0.6875rem;
	}

	.f-add {
		color: var(--cloth-ok);
	}

	.f-del {
		color: var(--cloth-fail);
	}

	/* skills and LSP */
	.active-count {
		color: var(--cloth-ok);
	}

	.loaded-list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 4px;
	}

	.loaded-row {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 8px;
		border-radius: var(--r-sm);
		background: rgba(240, 248, 252, 0.04);
		border: 1px solid rgba(219, 228, 233, 0.14);
	}

	.loaded-main {
		flex: 1;
		min-width: 0;
		display: grid;
		gap: 1px;
	}

	.loaded-main .k-name,
	.loaded-main .k-desc {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.status-dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		flex: none;
		background: var(--cloth-mut);
	}

	.status-dot.ready {
		background: var(--cloth-ok);
	}

	.status-dot.busy {
		background: var(--duck);
		animation: pulse 1.1s ease-out infinite alternate;
	}

	.status-dot.fail {
		background: var(--cloth-fail);
	}

	.lsp-meta {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 5px;
		font-family: var(--font-mono);
		font-size: 0.65625rem;
	}

	.lsp-err {
		color: var(--cloth-fail);
	}

	.lsp-warn {
		color: var(--duck);
	}

	.lsp-state {
		color: var(--cloth-mut);
	}

	.lsp-state.ready {
		color: var(--cloth-ok);
	}

	.lsp-state.busy {
		color: var(--duck);
	}

	.lsp-state.fail {
		color: var(--cloth-fail);
	}

	.kit-label {
		flex: 1;
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 0.6875rem;
		font-weight: 500;
		color: var(--cloth-dim);
		transition: color 120ms ease-out;
	}

	.kit summary:hover .kit-label {
		color: var(--cloth-ink);
	}

	.k-head {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}

	.k-loaded {
		font-family: var(--font-mono);
		font-size: 0.625rem;
		color: var(--cloth-ok);
		flex: none;
	}

	.kit summary {
		display: flex;
		align-items: center;
		gap: 8px;
		min-height: 22px;
		cursor: pointer;
		list-style: none;
		user-select: none;
	}

	.kit summary::-webkit-details-marker {
		display: none;
	}

	.kit h2 {
		flex: 1;
		display: flex;
		gap: 8px;
		align-items: center;
		transition: color 120ms ease-out;
	}

	.kit summary::after {
		content: '▸';
		color: var(--cloth-dim);
		font-size: 0.6875rem;
		line-height: 1;
		transition: color 120ms ease-out;
	}

	.kit[open] summary::after {
		content: '▾';
	}

	.kit summary:hover h2,
	.kit summary:hover::after {
		color: var(--cloth-ink);
	}

	.skills {
		list-style: none;
		margin: 8px 0 0;
		padding: 0;
		display: grid;
		gap: 8px;
	}

	.skills li {
		display: grid;
		gap: 1px;
	}

	.k-name {
		font-family: var(--font-mono);
		font-size: 0.75rem;
		color: var(--cloth-ink);
	}

	.k-desc {
		font-size: 0.6875rem;
		color: var(--cloth-mut);
	}

	/* plan */
	.plan {
		list-style: none;
		margin: 2px 0 0;
		padding: 0;
		display: grid;
		gap: 7px;
		max-height: 280px;
		overflow-x: hidden;
		overflow-y: auto;
	}

	.plan li {
		display: flex;
		align-items: flex-start;
		gap: 9px;
		font-size: 0.78125rem;
		line-height: 1.35;
		color: var(--cloth-mut);
		transition: color 200ms ease-out;
	}

	.plan .mark {
		width: 16px;
		height: 16px;
		margin-top: 1px;
		color: var(--cloth-dim);
		transition:
			background-color 220ms ease-out,
			border-color 220ms ease-out,
			color 220ms ease-out;
	}

	.p-text {
		flex: 1;
		min-width: 0;
		overflow-wrap: anywhere;
	}

	.plan li.doing {
		color: var(--cloth-ink);
		font-weight: 500;
	}

	.plan li.doing .mark {
		color: var(--duck);
		border-color: var(--duck);
		background: rgba(232, 178, 26, 0.14);
		animation: pulse 1.35s ease-in-out infinite alternate;
	}

	.plan li.done {
		color: var(--cloth-dim);
	}

	.plan li.done .p-text {
		text-decoration: line-through;
		text-decoration-color: rgba(219, 228, 233, 0.4);
	}

	.plan li.done .mark {
		background: var(--cloth-ok);
		border-color: var(--cloth-ok);
		color: #10140a;
		animation: mark-pop 280ms cubic-bezier(0.22, 1, 0.36, 1) 1;
	}

	@keyframes mark-pop {
		0% {
			transform: scale(0.82);
		}
		55% {
			transform: scale(1.16);
		}
		100% {
			transform: scale(1);
		}
	}

	.tag {
		flex: none;
		align-self: flex-start;
		margin-top: 1px;
		margin-left: auto;
		background: var(--duck);
		color: #2b240f;
		font-size: 0.59375rem;
		font-weight: 700;
		letter-spacing: 0.08em;
		text-transform: uppercase;
		border-radius: 999px;
		padding: 1.5px 7px;
	}

	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		padding: 0;
		margin: -1px;
		overflow: hidden;
		clip: rect(0, 0, 0, 0);
		white-space: nowrap;
		border: 0;
	}

	/* agents */
	.dot {
		flex: none;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--duck);
		animation: pulse 1.1s ease-out infinite alternate;
	}

	.dot.ok {
		background: var(--cloth-ok);
	}

	.dot.fail {
		background: var(--cloth-fail);
	}

	.dot.still {
		animation: none;
	}

	.agents {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 8px;
	}

	.agents li {
		border: 1px solid rgba(219, 228, 233, 0.25);
		border-radius: 8px;
		background: rgba(240, 248, 252, 0.04);
		padding: 8px 10px;
	}

	.agent-card {
		display: grid;
		gap: 4px;
	}

	.a-head {
		display: flex;
		align-items: center;
		gap: 7px;
		cursor: pointer;
		list-style: none;
	}

	.a-head::-webkit-details-marker {
		display: none;
	}

	.a-dur {
		margin-left: auto;
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		color: var(--cloth-mut);
	}

	.a-steps {
		list-style: none;
		margin: 3px 0 0;
		padding: 0 0 0 12px;
		border-left: 1px solid rgba(219, 228, 233, 0.22);
		display: grid;
		gap: 2px;
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		color: var(--cloth-dim);
	}

	.a-steps li {
		border: none;
		padding: 0;
		background: none;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.a-steps li.ok {
		color: var(--cloth-ok);
	}

	.a-steps li.fail {
		color: var(--cloth-fail);
	}

	.a-name {
		font-family: var(--font-serif);
		font-weight: 600;
		font-size: 0.8125rem;
		color: var(--cloth-ink);
	}

	.a-desc {
		margin: 0;
		font-size: 0.6875rem;
		color: var(--cloth-mut);
	}

	.a-text {
		margin: 2px 0 0;
		color: var(--cloth-dim);
		font-size: 0.71875rem;
		display: -webkit-box;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		-webkit-box-orient: vertical;
		overflow: hidden;
	}

	.a-sum {
		margin: 2px 0 0;
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		color: var(--cloth-mut);
	}

	.mem-warn {
		color: var(--duck);
	}

	.mem-list {
		list-style: none;
		margin: 6px 0 0;
		padding: 0;
		display: grid;
		gap: 3px;
	}

	.mem-item {
		width: 100%;
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 5px 8px;
		border-radius: var(--r-sm);
		text-align: left;
		color: var(--cloth-ink);
		background: rgba(240, 248, 252, 0.04);
		border: 1px solid rgba(219, 228, 233, 0.14);
	}

	.mem-item:hover:not(:disabled) {
		background: rgba(240, 248, 252, 0.1);
		border-color: rgba(219, 228, 233, 0.28);
	}

	.mem-name {
		font-family: var(--font-mono);
		font-size: 0.71875rem;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.mem-scope {
		font-family: var(--font-mono);
		font-size: 0.625rem;
		color: var(--cloth-mut);
		flex: none;
	}

	.mem-scope.project {
		color: var(--duck);
	}

	@keyframes pulse {
		from {
			opacity: 1;
		}
		to {
			opacity: 0.35;
		}
	}

	@media (prefers-reduced-motion: reduce) {
		.status-dot.busy,
		.dot,
		.plan li.doing .mark,
		.plan li.done .mark {
			animation: none;
		}
		.ctx-drawer,
		.g-fill,
		.plan li,
		.plan .mark {
			transition: none;
		}
	}

	:global(:root[data-reduced-motion='true']) .status-dot.busy,
	:global(:root[data-reduced-motion='true']) .dot,
	:global(:root[data-reduced-motion='true']) .plan li.doing .mark,
	:global(:root[data-reduced-motion='true']) .plan li.done .mark {
		animation: none;
	}

	:global(:root[data-reduced-motion='true']) .ctx-drawer,
	:global(:root[data-reduced-motion='true']) .g-fill,
	:global(:root[data-reduced-motion='true']) .plan li,
	:global(:root[data-reduced-motion='true']) .plan .mark {
		transition: none;
	}
</style>
