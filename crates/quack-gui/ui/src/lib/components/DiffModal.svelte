<script lang="ts">
	import { splitDiffLines, type DiffLine } from '#lib/diff';
	import type { EditedFile } from '#lib/session.svelte';

	let {
		file,
		closed = false,
		onFileAction,
		onClose
	}: {
		file: EditedFile;
		closed?: boolean;
		onFileAction: (openFile: boolean) => Promise<string | null>;
		onClose: () => void;
	} = $props();

	const uid = $props.id();
	let mode = $state<'inline' | 'split'>('inline');
	let editId = $state<number | null>(null);
	let viewport: HTMLDivElement | undefined = $state();
	let actionError = $state<string | null>(null);

	const latest = $derived(file.edits.at(-1));
	const edit = $derived(file.edits.find((e) => e.id === editId) ?? latest);
	const hunks = $derived(edit?.sections.flatMap((section) => section.hunks) ?? []);
	const split = $derived(mode === 'split' ? hunks.map((hunk) => splitDiffLines(hunk.lines)) : []);
	const adds = $derived(edit?.sections.reduce((n, section) => n + section.adds, 0) ?? 0);
	const dels = $derived(edit?.sections.reduce((n, section) => n + section.dels, 0) ?? 0);
	const incomplete = $derived(edit?.sections.some((section) => section.incomplete));
	const gutter = $derived.by(() => {
		let largest = 0;
		for (const { lines } of hunks) {
			for (const { before, after } of lines) largest = Math.max(largest, before ?? 0, after ?? 0);
		}
		return `${Math.max(2, String(largest).length) + 2}ch`;
	});

	function show(dialog: HTMLDialogElement) {
		dialog.showModal();
		return () => dialog.close();
	}

	function chooseEdit(event: Event & { currentTarget: HTMLSelectElement }) {
		editId = event.currentTarget.value ? Number(event.currentTarget.value) : null;
		if (viewport) viewport.scrollTop = 0;
	}

	function jump(event: Event & { currentTarget: HTMLSelectElement }) {
		const index = event.currentTarget.selectedIndex - 1;
		viewport?.querySelectorAll('.hunk')[index]?.scrollIntoView({ block: 'start' });
		event.currentTarget.selectedIndex = 0;
	}

	async function fileAction(openFile: boolean) {
		actionError = await onFileAction(openFile);
	}
</script>

{#snippet code(line: DiffLine)}
	<span class="line-content">
		<span class="change-sign">{line.kind === 'add' ? '+' : line.kind === 'remove' ? '−' : ''}</span>
		<span><code>{line.text}</code>{#if line.noNewline}<span class="eof" title="No newline at end of file">No newline at EOF</span>{/if}</span>
	</span>
{/snippet}

{#snippet side(line: DiffLine | undefined, side: 'before' | 'after')}
	<td class={['num', line?.kind, { blank: !line }]}>{line?.[side] ?? ''}</td>
	<td class={['source', line?.kind, { blank: !line }]}>
		{#if line}{@render code(line)}{/if}
	</td>
{/snippet}

<dialog
	aria-labelledby={`${uid}-title`}
	aria-describedby={`${uid}-path`}
	{@attach show}
	oncancel={(e) => { e.preventDefault(); onClose(); }}
>
	<div class="layout">
		<header>
			<div class="heading">
				<h2 id={`${uid}-title`}>File diff</h2>
				<p id={`${uid}-path`} class="path">{file.path}</p>
			</div>
			<button type="button" class="btn close" aria-label="Close file diff" onclick={onClose}>×</button>
		</header>

		<div class="toolbar">
			{#if file.edits.length > 1}
				<label>
					Recorded edit
					<select value={editId ?? ''} onchange={chooseEdit}>
						<option value="">Latest (edit {file.edits.length})</option>
						{#each file.edits.slice(0, -1).reverse() as previous, i (previous.id)}
							<option value={previous.id}>Edit {file.edits.length - i - 1}{previous.sections.length ? '' : ' (no diff)'}</option>
						{/each}
					</select>
				</label>
			{:else}
				<span>Latest recorded edit</span>
			{/if}
			{#if hunks.length > 0}
				<div class="modes" role="group" aria-label="Diff layout">
					<button type="button" class="btn" aria-pressed={mode === 'inline'} onclick={() => (mode = 'inline')}>Inline</button>
					<button type="button" class="btn" aria-pressed={mode === 'split'} onclick={() => (mode = 'split')}>Side by side</button>
				</div>
			{/if}
			{#if hunks.length > 1}
				<select aria-label="Jump to hunk" onchange={jump}>
					<option value="">Jump to hunk ({hunks.length})</option>
					{#each hunks as hunk, i (hunk)}
						<option value={i}>{i + 1} · {hunk.header}</option>
					{/each}
				</select>
			{/if}
		</div>

		<!-- svelte-ignore a11y_no_noninteractive_tabindex (The diff scroll region must be keyboard reachable.) -->
		<div class="diff-view" role="region" aria-label="Diff lines" tabindex="0" bind:this={viewport}>
			{#if incomplete}<p class="notice">The recorded diff is incomplete. Only available lines are shown.</p>{/if}
			{#if hunks.length === 0}
				<p class="notice">No text diff was recorded for this edit.</p>
			{:else}
				<table style:--gutter={gutter} class={{ split: mode === 'split' }}>
					{#if mode === 'split'}
						<colgroup><col class="gutter" /><col /></colgroup>
						<colgroup><col class="gutter" /><col /></colgroup>
					{:else}
						<colgroup><col class="gutter" span="2" /><col /></colgroup>
					{/if}
					<thead>
						<tr>
							{#if mode === 'split'}
								<th colspan="2" scope="colgroup">Before</th>
								<th colspan="2" scope="colgroup">After</th>
							{:else}
								<th scope="col"><abbr title="Before edit">Old</abbr></th>
								<th scope="col"><abbr title="After edit">New</abbr></th>
								<th scope="col">Changes</th>
							{/if}
						</tr>
					</thead>
					{#each hunks as hunk, i (hunk)}
						<tbody>
							<tr class="hunk"><th scope="rowgroup" colspan={mode === 'split' ? 4 : 3}>{hunk.header}</th></tr>
							{#if mode === 'split'}
								{#each split[i] as row (row)}
									<tr>{@render side(row.left, 'before')}{@render side(row.right, 'after')}</tr>
								{/each}
							{:else}
								{#each hunk.lines as line (line)}
									<tr class={line.kind}>
										<td class="num">{line.before ?? ''}</td>
										<td class="num">{line.after ?? ''}</td>
										<td class="source">{@render code(line)}</td>
									</tr>
								{/each}
							{/if}
						</tbody>
					{/each}
				</table>
			{/if}
		</div>

		<footer>
			{#if hunks.length > 0}
				<span class="counts"><span class="add-count">+{adds}</span> <span class="remove-count">−{dels}</span></span>
			{/if}
			{#if actionError}
				<p role="alert">{actionError}</p>
			{:else}
				<p>From job history · not the current file or the whole job diff.</p>
			{/if}
			<div class="actions">
				<button type="button" class="btn" disabled={closed} onclick={() => void fileAction(false)}>Reveal in folder</button>
				<button type="button" class="btn" disabled={closed} onclick={() => void fileAction(true)}>Open file</button>
			</div>
		</footer>
	</div>
</dialog>

<style>
	dialog {
		padding: 0;
		width: min(72rem, calc(100% - 32px));
		max-width: none;
		max-height: calc(100% - 32px);
		border: 1px solid var(--rule);
		border-radius: var(--r-xl);
		background: var(--bg-raised);
		color: var(--ink);
		box-shadow: var(--shadow-pop);
	}
	dialog::backdrop { background: var(--scrim); }
	.layout {
		display: grid;
		grid-template: auto auto minmax(3rem, 1fr) auto / minmax(0, 1fr);
		height: min(50rem, calc(100dvh - 36px));
	}
	header, .toolbar, footer {
		display: flex;
		align-items: center;
		gap: var(--sp-sm);
		padding: var(--sp-sm) var(--sp-md);
	}
	header {
		align-items: flex-start;
		justify-content: space-between;
		border-bottom: 1px solid var(--rule-soft);
	}
	.heading { min-width: 0; }
	h2 { margin: 0; font: 600 1.3125rem/1.3 var(--font-serif); }
	.path {
		margin: var(--sp-xs) 0 0;
		font: 0.8125rem/1.4 var(--font-mono);
		overflow-wrap: anywhere;
		color: var(--ink-2);
	}
	.close { flex: none; font-size: 1rem; }
	.toolbar, footer {
		flex-wrap: wrap;
		color: var(--ink-2);
		font-size: 0.75rem;
	}
	.toolbar { border-bottom: 1px solid var(--rule); }
	.toolbar label, .modes, .actions {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: var(--sp-xs);
	}
	.modes, .actions { margin-inline-start: auto; }
	select {
		min-height: 1.875rem;
		max-width: min(100%, 23ch);
		padding-inline-start: var(--sp-sm);
		border: 1px solid var(--rule);
		border-radius: var(--r-md);
		background-color: var(--bg-panel);
		color: var(--ink);
		font: inherit;
	}
	.modes button[aria-pressed='true'] {
		background: var(--sky-soft);
		border-color: var(--sky);
		color: var(--sky-ink);
	}
	.diff-view {
		overflow: auto;
		overscroll-behavior: contain;
		scroll-padding-block-start: 2.25rem;
		background: var(--bg-panel);
	}
	.diff-view:focus-visible { outline-offset: -2px; }
	table {
		width: 100%;
		table-layout: fixed;
		border-spacing: 0;
		font: 0.8125rem/1.5 var(--font-mono);
	}
	.gutter { width: var(--gutter); }
	thead {
		position: sticky;
		top: 0;
		background: var(--bg-soft);
	}
	th, td { padding: 1px var(--sp-xs); vertical-align: top; }
	th { font-weight: 500; text-align: start; }
	thead th { padding-block: var(--sp-xs); border-bottom: 1px solid var(--rule); }
	.split tbody td:nth-child(3), .split thead th + th { border-inline-start: 1px solid var(--rule-soft); }
	.hunk th {
		padding: var(--sp-xs) var(--sp-sm);
		color: var(--sky-ink);
		background: var(--sky-soft);
		overflow-wrap: anywhere;
	}
	.num {
		color: var(--ink-3);
		text-align: end;
		user-select: none;
	}
	.line-content {
		display: grid;
		grid-template-columns: 2ch minmax(0, 1fr);
	}
	.source code {
		background: none;
		padding: 0;
		font: inherit;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	.change-sign { user-select: none; }
	.add { background: var(--ok-soft); }
	.remove { background: var(--fail-soft); }
	.add-count, .add .change-sign { color: var(--ok); }
	.remove-count, .remove .change-sign { color: var(--fail); }
	.blank { background: var(--bg-soft); }
	.eof {
		margin-inline-start: var(--sp-sm);
		color: var(--ink-3);
		font: 0.6875rem var(--font-ui);
		user-select: none;
	}
	.notice { margin: var(--sp-md); color: var(--ink-2); }
	footer { border-top: 1px solid var(--rule); }
	footer p { margin: 0; overflow-wrap: anywhere; }
	.counts { font-family: var(--font-mono); }
</style>
