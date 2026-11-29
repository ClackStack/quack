<script lang="ts">
	import { transcriptActivity } from '#lib/duck';
	import type { AgentRun, Session } from '#lib/session.svelte';
	import { formatDuration } from '#lib/stats';
	import AssistantMessage from './AssistantMessage.svelte';
	import ToolCard from './ToolCard.svelte';
	import WelcomeDuck from './WelcomeDuck.svelte';

	let {
		session,
		onOpenTasks = () => {}
	}: {
		session: Session;
		onOpenTasks?: () => void;
	} = $props();

	let scroller: HTMLElement | undefined = $state();
	let pinned = $state(true);
	let rewindTargetBack = $state<number | null>(null);
	let reasoningOverrides = $state<Record<number, boolean>>({});
	let now = $state(Date.now());
	let scrollJob: string | undefined;

	const idle = $derived(
		!session.closed &&
			!session.starting &&
			!session.switching &&
			!session.streaming &&
			!session.turnPending &&
			!session.approval &&
			!session.questions &&
			!session.stepLimit
	);

	const userBackById = $derived.by(() => {
		const map = new Map<number, number>();
		let back = 0;
		for (let i = session.items.length - 1; i >= 0; i--) {
			const it = session.items[i];
			if (it.kind === 'user') {
				back += 1;
				map.set(it.id, back);
			}
		}
		return map;
	});

	const agentByCallId = $derived.by(() => {
		const map = new Map<string, AgentRun>();
		for (const run of session.agents) {
			if (run.callId) map.set(run.callId, run);
		}
		return map;
	});

	let lastRewindNonce = 0;

	$effect(() => {
		const nonce = session.rewindTriggerNonce;
		if (nonce > 0 && nonce !== lastRewindNonce) {
			lastRewindNonce = nonce;
			if (idle && userBackById.size > 0) {
				rewindTargetBack = 1;
				void session.listRewindPoints();
			}
		}
	});

	$effect(() => {
		void session.showReasoning;
		reasoningOverrides = {};
	});

	function isReasoningOpen(id: number): boolean {
		if (id in reasoningOverrides) return reasoningOverrides[id];
		return session.showReasoning === 'expanded';
	}

	function toggleReasoningItem(id: number) {
		reasoningOverrides = { ...reasoningOverrides, [id]: !isReasoningOpen(id) };
	}

	function wordCount(text: string): number {
		const trimmed = text.trim();
		return trimmed ? trimmed.split(/\s+/).length : 0;
	}

	async function copyAssistant(text: string) {
		if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
			try {
				await navigator.clipboard.writeText(text);
			} catch {
				// Still surface toast feedback when clipboard permission is unavailable.
			}
		}
		session.notifyCopied(`copied ${text.length.toLocaleString()} chars`);
	}

	function toggleRewind(back: number) {
		if (!idle) return;
		if (rewindTargetBack === back) {
			rewindTargetBack = null;
			session.clearRewind();
			return;
		}
		rewindTargetBack = back;
		void session.listRewindPoints();
	}

	function cancelRewind() {
		rewindTargetBack = null;
		session.clearRewind();
	}

	const reducedMotion = $derived(Boolean(session.info?.ui.reduced_motion));
	const working = $derived(session.streaming || session.turnPending);
	const activity = $derived(
		session.turnQueued ? `queued · waiting for ${session.turnQueued}` : transcriptActivity(session.items)
	);
	const turnElapsedMs = $derived(
		working && session.turnStartedAt !== null ? Math.max(0, now - session.turnStartedAt) : 0
	);

	$effect(() => {
		if (!working) return;
		now = Date.now();
		const id = setInterval(() => {
			now = Date.now();
		}, 1000);
		return () => clearInterval(id);
	});

	function onScroll() {
		if (!scroller) return;
		pinned = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 48;
	}

	function jumpToLatest() {
		if (!scroller) return;
		pinned = true;
		scroller.scrollTo({
			top: scroller.scrollHeight,
			behavior: reducedMotion ? 'auto' : 'smooth'
		});
	}

	$effect(() => {
		if (!idle && rewindTargetBack !== null) {
			rewindTargetBack = null;
		}
	});

	$effect(() => {
		const job = `${session.tab}:${session.sessionId ?? ''}`;
		const count = session.items.length;
		const last = count > 0 ? session.items[count - 1] : null;
		// Track streaming payload growth on the tail entry so pinned scrolling follows deltas.
		void (last && 'text' in last
			? last.text.length
			: last?.kind === 'tool'
				? last.output.length + (last.detail?.length ?? 0)
				: 0);
		void session.streaming;
		if (job !== scrollJob) {
			scrollJob = job;
			pinned = true;
		}
		if (pinned && scroller) scroller.scrollTop = scroller.scrollHeight;
	});
</script>

<div class="transcript" bind:this={scroller} onscroll={onScroll}>
	{#if session.starting}
		<div class="starting">
			<WelcomeDuck {reducedMotion} caption="starting the engine…" />
		</div>
	{:else if session.items.length === 0}
		<div class="empty">
			<WelcomeDuck {reducedMotion} caption="ask quack to do something in this folder" />
		</div>
	{:else}
		{#each session.items as item (item.id)}
			{#if item.kind === 'user'}
				{@const back = userBackById.get(item.id) ?? 0}
				<div class="user-row" class:rewinding={rewindTargetBack === back}>
					<div class="user-head">
						<div class="cap">You</div>
						{#if idle && back > 0}
							<div class="turn-tools">
								<button
									type="button"
									class="turn-btn"
									onclick={() => toggleRewind(back)}
								>
									{rewindTargetBack === back ? 'Close restore' : 'Restore to here…'}
								</button>
								{#if back === 1}
									<button
										type="button"
										class="turn-btn"
										disabled={session.forking}
										title="Fork this conversation into a fresh copy and switch models"
										onclick={() => void session.forkSession(true)}
									>
										{session.forking ? 'Forking…' : 'Try another model'}
									</button>
								{/if}
							</div>
						{/if}
					</div>
					<p>{item.text}</p>
					{#if item.files.length > 0}
						<div class="chips">
							{#each item.files as file (file)}<span class="chip mono">{file}</span>{/each}
						</div>
					{/if}
					{#if item.images.length > 0}
						<div class="chips">
							{#each item.images as image (image)}<span class="chip mono">🖼 {image}</span>{/each}
						</div>
					{/if}
					{#if rewindTargetBack === back}
						{@const point = session.rewindPoints?.find((p) => p.back === back) ?? null}
						{@const conflict = session.rewindConflict?.back === back ? session.rewindConflict : null}
						<div class="rewind-box" role="region" aria-label="Restore checkpoint">
							{#if session.rewindLoading && !session.rewindPoints}
								<p class="rewind-note">Inspecting checkpoint files…</p>
							{:else if point && point.files.length > 0}
								<p class="rewind-note">
									Modified after this note ({point.files.length}):
								</p>
								<div class="chips">
									{#each point.files as file (file)}<span class="chip mono">{file}</span>{/each}
								</div>
							{:else if point}
								<p class="rewind-note">No edited files tracked after this note.</p>
							{:else}
								<p class="rewind-note">No file diff snapshot for this earlier note; conversation history can still rewind.</p>
							{/if}

							{#if conflict}
								<div class="rewind-conflict" role="alert">
									<span>
										External edits detected in <code>{conflict.conflicts.join(', ')}</code>. Overwrite them or cancel?
									</span>
									<div class="rewind-actions">
										<button
											type="button"
											class="btn danger-btn"
											onclick={() => void session.rewind(conflict.back, conflict.conversation, conflict.files, true)}
										>
											Overwrite external changes
										</button>
										<button type="button" class="btn" onclick={cancelRewind}>Cancel</button>
									</div>
								</div>
							{:else}
								<div class="rewind-actions">
									{#if !point || point.files.length > 0}
										<button
											type="button"
											class="btn btn-primary"
											onclick={() => void session.rewind(back, true, true)}
										>
											Files + conversation
										</button>
									{/if}
									<button
										type="button"
										class="btn"
										onclick={() => void session.rewind(back, true, false)}
									>
										Conversation only
									</button>
									{#if point && point.files.length > 0}
										<button
											type="button"
											class="btn"
											onclick={() => void session.rewind(back, false, true)}
										>
											Files only
										</button>
									{/if}
									<button type="button" class="btn" onclick={cancelRewind}>Cancel</button>
								</div>
							{/if}
						</div>
					{/if}
				</div>
			{:else if item.kind === 'assistant'}
				<article class="assistant">
					<div class="who" class:streaming={item.streaming}>
						<svg viewBox="0 0 24 24" aria-hidden="true"
							><circle cx="8.7" cy="6" r="2.7" fill="none" stroke="currentColor" stroke-width="1.7"/>
							<path d="M6.3 4.9 3.4 6l2.9 1.1" fill="none" stroke="currentColor" stroke-width="1.7"
								stroke-linecap="round" stroke-linejoin="round"/>
							<path d="M3.4 14.4c0-3 2.4-5.4 5.4-5.4h2.3c3.5 0 6.3 2.3 6.3 5.1 0 2.4-2.1 4.3-5.3 4.3H7.1c-2 0-3.7-1.7-3.7-4z" fill="none"
								stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>
							<path d="M12 15.2a3.2 3.2 0 0 0-3.2-3.2" fill="none" stroke="currentColor" stroke-width="1.7"/>
							<path d="M19.6 18.8h1.9" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/></svg
						>
						<span>quack</span>
						{#if !item.streaming && item.text.trim()}
							<button
								type="button"
								class="copy-msg-btn"
								title="Copy assistant reply"
								onclick={() => void copyAssistant(item.text)}
							>
								Copy
							</button>
						{/if}
					</div>
					<AssistantMessage text={item.text} streaming={item.streaming} />
				</article>
			{:else if item.kind === 'reasoning'}
				{#if session.showReasoning !== 'hidden'}
					{@const open = isReasoningOpen(item.id)}
					{@const words = wordCount(item.text)}
					<div class="reasoning" class:open class:live={item.streaming}>
						<button
							type="button"
							class="reasoning-head"
							aria-expanded={open}
							onclick={() => toggleReasoningItem(item.id)}
						>
							<span class="chev" aria-hidden="true">▸</span>
							<span class="reasoning-title">
								{#if item.streaming}
									thinking… {#if words > 0}<span class="reasoning-count">{words} words</span>{/if}
								{:else}
									field thoughts {#if words > 0}<span class="reasoning-count">· {words} words</span>{/if}
								{/if}
							</span>
							<span class="reasoning-hint">⌃T</span>
						</button>
						<div class="drawer" class:open>
							<div class="drawer-inner">
								<p>{item.text}</p>
							</div>
						</div>
					</div>
				{/if}
			{:else if item.kind === 'tool'}
				<ToolCard
					{item}
					agentRun={agentByCallId.get(item.callId) ?? null}
					{now}
					{onOpenTasks}
				/>
			{:else if item.kind === 'turn_summary'}
				<div class="turn-summary" role="separator" aria-label={`Turn summary: ${item.text}`}>
					<span>{item.text}</span>
				</div>
			{:else if item.kind === 'compacted'}
				<div class="compacted">older notes summarized for the trail ahead</div>
			{:else if item.kind === 'pruned'}
				<details class="pruned">
					<summary>
						trimmed ~{item.removedTokens.toLocaleString()} tokens from earlier context
						{#if item.items.length > 0}({item.items.length} items){/if}
					</summary>
					{#if item.items.length > 0}
						<ul class="pruned-list">
							{#each item.items as prunedItem, idx (`${item.id}-${idx}`)}
								<li>{prunedItem}</li>
							{/each}
						</ul>
					{/if}
				</details>
			{:else}
				<div class="system {item.tone}" role={item.tone === 'error' ? 'alert' : 'status'}>
					{item.text}
				</div>
			{/if}
		{/each}
		{#if working && !session.approval}
			<div class="status" role="status" aria-live="polite">
				<span class="activity-wave" aria-hidden="true">
					<span></span>
					<span></span>
					<span></span>
				</span>
				<span class="activity-label">{activity}</span>
				{#if turnElapsedMs >= 1000}
					<span class="measure">· {formatDuration(turnElapsedMs)}</span>
				{/if}
				{#if session.speed}<span class="measure"> · first token {session.speed.ttftMs} ms{session.speed.tokensPerSec ? ` · ${session.speed.tokensPerSec.toFixed(0)} tok/s` : ''}</span>{/if}
				<button class="btn stop" onclick={() => session.interrupt()}>Interrupt</button>
			</div>
		{/if}
		{#if !pinned}
			<div class="jump-wrap">
				<button type="button" class="jump-latest" onclick={jumpToLatest}>
					<span aria-hidden="true">↓</span>
					<span>{working ? 'Jump to live output' : 'Jump to latest'}</span>
				</button>
			</div>
		{/if}
	{/if}
</div>

<style>
	.transcript {
		flex: 1 1 0;
		min-height: 0;
		min-width: 0;
		overflow-y: auto;
		overflow-x: hidden;
		overscroll-behavior: contain;
		padding: var(--sp-lg) var(--sp-lg) var(--sp-md);
		display: flex;
		flex-direction: column;
		gap: var(--sp-md);
	}

	/* Keep every transcript row at its intrinsic height when the scroll column overflows. */
	.transcript > :global(*) {
		flex-shrink: 0;
		min-width: 0;
	}

	.starting,
	.empty {
		color: var(--ink-3);
		font-family: var(--font-mono);
		padding-top: var(--sp-xl);
		text-align: center;
	}

	/* Your notes: the vermilion edge of a field entry. */
	.user-row {
		background: var(--user-row);
		border: 1px solid var(--rule-soft);
		border-left: 1px solid var(--ver);
		border-radius: var(--r-lg);
		padding: 10px 14px;
		max-width: min(76ch, 100%);
		animation: entry-in 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	.cap {
		font-size: 0.65625rem;
		font-weight: 700;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		color: var(--ver);
	}

	.user-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 10px;
	}

	.turn-tools {
		display: flex;
		align-items: center;
		gap: 6px;
		opacity: 0;
		transition: opacity 140ms ease;
	}

	.user-row:hover .turn-tools,
	.user-row:focus-within .turn-tools,
	.user-row.rewinding .turn-tools {
		opacity: 1;
	}

	.turn-btn {
		font-size: 0.6875rem;
		color: var(--ink-3);
		padding: 1px 7px;
		border-radius: var(--r-md);
		border: 1px solid transparent;
	}

	.turn-btn:hover:not(:disabled) {
		color: var(--ink);
		background: var(--bg-panel);
		border-color: var(--rule);
	}

	.rewind-box {
		margin-top: 10px;
		padding-top: 10px;
		border-top: 1px solid var(--rule-soft);
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.rewind-note {
		margin: 0;
		font-family: var(--font-sans);
		font-size: 0.75rem;
		color: var(--ink-2);
	}

	.rewind-actions {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}

	.rewind-actions .btn {
		font-size: 0.75rem;
		padding: 4px 10px;
	}

	.rewind-conflict {
		padding: 8px 10px;
		border-radius: var(--r-md);
		border: 1px solid color-mix(in srgb, var(--fail) 45%, var(--rule));
		background: var(--fail-soft);
		color: var(--fail);
		font-family: var(--font-sans);
		font-size: 0.75rem;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.danger-btn {
		border-color: var(--fail);
		color: var(--fail);
	}

	.user-row p {
		margin: 4px 0 0;
		font-family: var(--font-serif);
		font-size: var(--text-prose);
		line-height: var(--leading-prose);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}

	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: var(--sp-xs);
		margin-top: var(--sp-sm);
	}

	.chip {
		font-size: 0.71875rem;
		background: var(--bg-panel);
		border: 1px solid var(--rule);
		border-radius: var(--r-md);
		padding: 2px 8px;
		color: var(--ink-2);
	}

	.mono {
		font-family: var(--font-mono);
	}

	/* quack's notes: the blue-ink entries, serif like the guide's prose. */
	.assistant {
		width: 100%;
		max-width: min(76ch, 100%);
		animation: entry-in 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	.who {
		display: flex;
		align-items: center;
		gap: 7px;
		font-size: 0.65625rem;
		font-weight: 700;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		color: var(--sky-ink);
		margin-bottom: 2px;
	}

	.who svg {
		width: 16px;
		height: 16px;
		flex: none;
		transform-origin: center 75%;
	}

	.who.streaming svg {
		animation: duck-talk 1.3s ease-in-out infinite;
	}

	@keyframes duck-talk {
		0%,
		100% {
			transform: translateY(0) rotate(0deg);
		}
		50% {
			transform: translateY(-1.5px) rotate(-3deg);
		}
	}

	.copy-msg-btn {
		margin-left: auto;
		font-family: var(--font-ui);
		font-size: 0.6875rem;
		font-weight: 500;
		letter-spacing: 0;
		text-transform: none;
		color: var(--ink-3);
		padding: 1px 7px;
		border-radius: var(--r-md);
		border: 1px solid transparent;
		opacity: 0;
		transition:
			opacity 140ms ease,
			color 120ms ease,
			background-color 120ms ease,
			border-color 120ms ease;
	}

	.assistant:hover .copy-msg-btn,
	.assistant:focus-within .copy-msg-btn {
		opacity: 1;
	}

	.copy-msg-btn:hover {
		color: var(--ink);
		background: var(--bg-panel);
		border-color: var(--rule);
	}

	.assistant :global(.prose) {
		font-family: var(--font-serif);
		font-size: var(--text-prose);
		line-height: var(--leading-prose);
	}

	.reasoning {
		width: 100%;
		max-width: min(76ch, 100%);
		color: var(--ink-3);
		font-size: 0.8125rem;
		border-left: 1px solid var(--rule);
		padding-left: 12px;
		transition: border-color 180ms ease-out;
	}

	.reasoning.live {
		border-left-color: var(--duck-line);
	}

	.reasoning-head {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		color: var(--ink-2);
		font-style: italic;
		font-family: var(--font-serif);
		user-select: none;
		padding: 1px 0;
	}

	.reasoning-head:hover {
		color: var(--ink);
	}

	.chev {
		display: inline-block;
		font-style: normal;
		font-size: 0.75rem;
		transition: transform 180ms cubic-bezier(0.22, 1, 0.36, 1);
	}

	.reasoning.open .chev {
		transform: rotate(90deg);
	}

	.reasoning-count {
		font-family: var(--font-mono);
		font-style: normal;
		font-size: 0.6875rem;
		color: var(--ink-3);
	}

	.reasoning-hint {
		font-family: var(--font-mono);
		font-style: normal;
		font-size: 0.625rem;
		color: var(--ink-3);
		opacity: 0;
		margin-left: 4px;
		transition: opacity 140ms ease;
	}

	.reasoning-head:hover .reasoning-hint,
	.reasoning-head:focus-visible .reasoning-hint {
		opacity: 0.8;
	}

	.drawer {
		display: grid;
		grid-template-rows: 0fr;
		opacity: 0;
		transition:
			grid-template-rows 200ms cubic-bezier(0.22, 1, 0.36, 1),
			opacity 180ms ease-out;
	}

	.drawer.open {
		grid-template-rows: 1fr;
		opacity: 1;
	}

	.drawer-inner {
		overflow: hidden;
		min-height: 0;
	}

	.reasoning p {
		white-space: pre-wrap;
		margin: 6px 0 2px;
	}

	.turn-summary {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		max-width: min(76ch, 100%);
		margin: 2px 0;
		color: var(--ink-3);
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		animation: entry-in 180ms ease-out both;
	}

	.turn-summary::before,
	.turn-summary::after {
		content: '';
		flex: 1;
		height: 1px;
		background: var(--rule-soft);
	}

	.turn-summary span {
		white-space: nowrap;
	}

	.compacted {
		align-self: center;
		color: var(--ink-3);
		font-size: 0.75rem;
		font-family: var(--font-serif);
		font-style: italic;
		border: 1px dashed var(--rule);
		border-radius: 999px;
		padding: 3px 12px;
	}

	.pruned {
		align-self: center;
		max-width: 72ch;
		border: 1px dashed var(--rule);
		border-radius: var(--r-lg);
		padding: 4px 12px;
		color: var(--ink-3);
		font-size: 0.75rem;
	}

	.pruned summary {
		cursor: pointer;
		font-family: var(--font-serif);
		font-style: italic;
		user-select: none;
	}

	.pruned-list {
		margin: 6px 0 2px;
		padding-left: 18px;
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--ink-2);
	}

	.system {
		font-size: 0.8125rem;
		padding: 8px 12px;
		border-radius: var(--r-md);
		border: 1px solid var(--rule);
		color: var(--ink-2);
		animation: entry-in 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	.system.warning {
		border-color: var(--duck-line);
		background: var(--duck-soft);
		color: var(--duck-ink);
	}

	.system.error {
		border-color: var(--fail);
		background: var(--fail-soft);
		color: var(--fail);
	}

	.status {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
		color: var(--ink-3);
		font-size: 0.78125rem;
		animation: entry-in 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	.activity-wave {
		display: inline-flex;
		align-items: center;
		gap: 3px;
		height: 12px;
	}

	.activity-wave span {
		width: 5px;
		height: 5px;
		border-radius: 50%;
		background: var(--duck);
		animation: ripple-dot 1.1s ease-in-out infinite;
	}

	.activity-wave span:nth-child(2) {
		animation-delay: 140ms;
	}

	.activity-wave span:nth-child(3) {
		animation-delay: 280ms;
	}

	.activity-label {
		color: var(--ink-2);
		font-weight: 500;
	}

	.measure {
		font-family: var(--font-mono);
		font-size: 0.71875rem;
	}

	.stop {
		border-color: var(--fail);
		color: var(--fail);
		padding: 2px 10px;
	}

	.stop:hover:not(:disabled) {
		background: var(--fail-soft);
	}

	.jump-wrap {
		position: sticky;
		bottom: 0;
		height: 0;
		overflow: visible;
		display: flex;
		justify-content: flex-end;
		align-items: flex-end;
		pointer-events: none;
		z-index: 5;
	}

	.jump-latest {
		pointer-events: auto;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 12px;
		border-radius: 999px;
		border: 1px solid var(--sky);
		background: var(--bg-raised);
		color: var(--sky-ink);
		font-size: 0.75rem;
		font-weight: 600;
		box-shadow: var(--shadow-card);
		animation: entry-in 150ms cubic-bezier(0.22, 1, 0.36, 1) both;
		transition:
			background-color 120ms ease-out,
			border-color 120ms ease-out,
			transform 120ms ease-out;
	}

	.jump-latest:hover {
		background: var(--sky-soft);
		border-color: var(--sky-ink);
		transform: translateY(-1px);
	}

	@keyframes entry-in {
		from {
			opacity: 0;
			transform: translateY(4px);
		}
		to {
			opacity: 1;
			transform: translateY(0);
		}
	}

	@keyframes ripple-dot {
		0%,
		80%,
		100% {
			opacity: 0.32;
			transform: translateY(0) scale(0.85);
		}
		40% {
			opacity: 1;
			transform: translateY(-2.5px) scale(1);
		}
	}

	@media (prefers-reduced-motion: reduce) {
		.activity-wave span,
		.who.streaming svg {
			animation: none;
		}
		.activity-wave span {
			opacity: 0.9;
		}
		.activity-wave span:nth-child(2),
		.activity-wave span:nth-child(3) {
			opacity: 0.45;
		}
		.drawer,
		.chev {
			transition: none;
		}
	}

	:global(:root[data-reduced-motion='true']) .activity-wave span,
	:global(:root[data-reduced-motion='true']) .who.streaming svg {
		animation: none;
	}

	:global(:root[data-reduced-motion='true']) .activity-wave span {
		opacity: 0.9;
	}

	:global(:root[data-reduced-motion='true']) .activity-wave span:nth-child(2),
	:global(:root[data-reduced-motion='true']) .activity-wave span:nth-child(3) {
		opacity: 0.45;
	}

	:global(:root[data-reduced-motion='true']) .drawer,
	:global(:root[data-reduced-motion='true']) .chev {
		transition: none;
	}
</style>
