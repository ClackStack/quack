<script lang="ts">
	import type { Session } from '#lib/session.svelte';

	let { session, onClose }: { session: Session; onClose: () => void } = $props();

	let dialogEl: HTMLElement | undefined = $state();

	const folders = $derived(session.compatFolders);

	$effect(() => {
		dialogEl?.focus();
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
		aria-labelledby="compat-modal-title"
		tabindex="-1"
		bind:this={dialogEl}
	>
		<div class="modal-head">
			<div>
				<h2 id="compat-modal-title">Import other-agent folders</h2>
				<p class="sub">
					Skills and commands found in folders used by other coding agents. quack only loads them
					when you choose to.
				</p>
			</div>
			<button type="button" class="close-btn" aria-label="Close compat import" onclick={onClose}>
				×
			</button>
		</div>

		<div class="modal-body">
			{#if folders.length === 0}
				<p class="empty">
					No external agent skill or command folders are waiting to be imported in this workspace.
				</p>
			{:else}
				<div class="folder-list">
					{#each folders as folder (`${folder.kind}:${folder.path}`)}
						{@const key = `${folder.kind}:${folder.path}`}
						{@const busy = session.compatImporting === key}
						<div class="folder-card">
							<div class="folder-head">
								<span class="kind-pill">{folder.kind}</span>
								<span class="scope-pill">{folder.scope}</span>
							</div>
							<div class="folder-path">{folder.path}</div>
							<div class="folder-actions">
								<button
									type="button"
									class="btn"
									disabled={session.closed || session.compatImporting !== null}
									onclick={() => void session.importCompat(folder.kind, folder.path, false)}
								>
									{busy ? 'Loading…' : 'Load for this run'}
								</button>
								{#if folder.can_save}
									<button
										type="button"
										class="btn btn-primary"
										disabled={session.closed || session.compatImporting !== null}
										onclick={() => void session.importCompat(folder.kind, folder.path, true)}
									>
										{busy ? 'Saving…' : 'Load & save'}
									</button>
								{/if}
							</div>
						</div>
					{/each}
				</div>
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
		width: min(560px, 100%);
		max-height: min(600px, calc(100vh - 32px));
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
		margin: 4px 0 0;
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
		padding: var(--sp-md) 20px;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		gap: 12px;
	}

	.folder-list {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.folder-card {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 12px 14px;
		border: 1px solid var(--rule);
		border-radius: var(--r-lg);
		background: var(--bg-panel);
	}

	.folder-head {
		display: flex;
		align-items: center;
		gap: 6px;
	}

	.kind-pill,
	.scope-pill {
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		padding: 2px 7px;
		border-radius: 999px;
		border: 1px solid var(--rule);
	}

	.kind-pill {
		background: var(--duck-soft);
		color: var(--duck-ink);
	}

	.scope-pill {
		background: var(--sky-soft);
		color: var(--sky-ink);
	}

	.folder-path {
		font-family: var(--font-mono);
		font-size: 0.8125rem;
		color: var(--ink);
		overflow-wrap: anywhere;
	}

	.folder-actions {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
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
		margin: 18px 0;
		text-align: center;
		font-size: 0.84375rem;
		color: var(--ink-3);
	}
</style>
