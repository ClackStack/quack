<script lang="ts">
	import { renderMarkdown } from '#lib/markdown';
	import { getTransport, type HighlightSpan } from '#lib/transport';

	let { text, streaming = false }: { text: string; streaming?: boolean } = $props();

	const blocks = $derived.by(() => {
		const list = renderMarkdown(text);
		const first = list.findIndex((block) => block.type !== 'hr');
		const last = list.findLastIndex((block) => block.type !== 'hr');
		if (first === -1) return [];
		return list.slice(first, last + 1).filter((block, i, visible) =>
			block.type !== 'hr' || visible[i - 1]?.type !== 'hr'
		);
	});
	const spanCache = new Map<string, HighlightSpan[] | null>();
	let highlighted = $state<Record<string, HighlightSpan[] | null>>({});
	let copiedIndex = $state<number | null>(null);

	$effect(() => {
		const list = blocks;
		const isStreaming = streaming;
		const hl = getTransport().highlightCode;
		if (!hl) return;

		for (let i = 0; i < list.length; i++) {
			const block = list[i];
			if (block.type !== 'code' || !block.lang) continue;
			// Wait until the fence stabilizes or streaming ends before invoking tree-sitter.
			if (isStreaming && i === list.length - 1) continue;
			const key = `${block.lang}\0${block.text}`;
			if (spanCache.has(key)) continue;
			spanCache.set(key, null);
			void hl(block.lang, block.text)
				.then((spans) => {
					spanCache.set(key, spans);
					if (spans) highlighted = { ...highlighted, [key]: spans };
				})
				.catch(() => {
					spanCache.set(key, null);
				});
		}
	});

	function spansFor(lang: string, code: string): HighlightSpan[] | null {
		if (!lang) return null;
		return highlighted[`${lang}\0${code}`] ?? spanCache.get(`${lang}\0${code}`) ?? null;
	}

	async function copyCode(code: string, index: number) {
		try {
			await navigator.clipboard.writeText(code);
			copiedIndex = index;
			setTimeout(() => {
				if (copiedIndex === index) copiedIndex = null;
			}, 1600);
		} catch {
			// Ignore clipboard failures in restricted environments.
		}
	}
</script>

<div class="prose" class:streaming>
	{#each blocks as block, i (i)}
		{#if block.type === 'h'}
			<svelte:element this={`h${block.level}`}>{@html block.spans}</svelte:element>
		{:else if block.type === 'code'}
			{@const spans = spansFor(block.lang, block.text)}
			<div class="code-wrap">
				<div class="code-head">
					<span class="code-lang">{block.lang || 'text'}</span>
					<button
						type="button"
						class="code-copy"
						onclick={() => void copyCode(block.text, i)}
					>
						{copiedIndex === i ? 'Copied' : 'Copy'}
					</button>
				</div>
				<pre class="code" lang={block.lang}><code>{#if spans}{#each spans as span, j (j)}{#if span.kind}<span class={`tok-${span.kind.replace(/\./g, '-')}`}>{span.text}</span>{:else}{span.text}{/if}{/each}{:else}{block.text}{/if}</code></pre>
			</div>
		{:else if block.type === 'ul'}
			<ul>{#each block.items as item}<li>{@html item}</li>{/each}</ul>
		{:else if block.type === 'ol'}
			<ol>{#each block.items as item}<li>{@html item}</li>{/each}</ol>
		{:else if block.type === 'quote'}
			<blockquote>{@html block.spans}</blockquote>
		{:else if block.type === 'table'}
			<div class="table-wrap">
				<table>
					<thead>
						<tr>
							{#each block.headers as header, col (col)}
								<th style:text-align={block.alignments[col] ?? undefined}>{@html header}</th>
							{/each}
						</tr>
					</thead>
					{#if block.rows.length > 0}
						<tbody>
							{#each block.rows as row, r (r)}
								<tr>
									{#each row as cell, col (col)}
										<td style:text-align={block.alignments[col] ?? undefined}>{@html cell}</td>
									{/each}
								</tr>
							{/each}
						</tbody>
					{/if}
				</table>
			</div>
		{:else if block.type === 'hr'}
			<hr />
		{:else}
			<p>{@html block.spans}</p>
		{/if}
	{/each}
	{#if streaming}<span class="tail" aria-hidden="true"></span>{/if}
</div>

<style>
	.prose {
		min-width: 0;
	}

	.prose > :first-child {
		margin-top: 0;
	}
	.prose > :last-child {
		margin-bottom: 0;
	}

	.prose p {
		margin: 0 0 0.8em;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}

	h1,
	h2,
	h3,
	h4,
	h5,
	h6 {
		margin: 1.2em 0 0.4em;
		line-height: 1.25;
		letter-spacing: -0.015em;
	}

	h1 {
		font-size: 1.3em;
	}
	h2 {
		font-size: 1.2em;
	}
	h3 {
		font-size: 1.08em;
	}
	h4,
	h5,
	h6 {
		font-size: 1em;
	}

	ul,
	ol {
		margin: 0 0 0.8em;
		padding-left: 1.4em;
	}

	li {
		margin: 0.2em 0;
	}

	blockquote {
		margin: 0 0 0.8em;
		padding: 2px 0 2px 12px;
		border-left: 2px solid var(--rule);
		color: var(--ink-2);
	}

	.code-wrap {
		background: var(--term);
		color: var(--term-text);
		border-radius: var(--r-lg);
		margin: 0 0 0.8em;
		overflow: hidden;
		border: 1px solid color-mix(in srgb, var(--plate-line) 55%, transparent);
	}

	.code-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 4px 10px 4px 12px;
		background: color-mix(in srgb, var(--term) 78%, #000 22%);
		border-bottom: 1px solid rgba(255, 255, 255, 0.08);
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--term-dim);
	}

	.code-copy {
		color: var(--term-dim);
		font-size: 0.6875rem;
		padding: 1px 6px;
		border-radius: var(--r-sm);
	}

	.code-copy:hover {
		color: var(--term-text);
		background: rgba(255, 255, 255, 0.08);
	}

	.code {
		background: transparent;
		color: var(--term-text);
		padding: 11px 14px;
		overflow-x: auto;
		margin: 0;
		line-height: 1.55;
	}

	.code code {
		background: none;
		padding: 0;
	}

	.prose :global(:not(pre) > code) {
		background: var(--bg-soft);
		border: 1px solid var(--rule-soft);
		border-radius: var(--r-sm);
		padding: 1px 5px;
		overflow-wrap: anywhere;
	}

	.prose :global(a) {
		color: var(--sky-ink);
		text-underline-offset: 2px;
	}

	.table-wrap {
		margin: 0 0 0.8em;
		overflow-x: auto;
		border: 1px solid var(--rule);
		border-radius: var(--r-md);
		background: var(--bg-panel);
	}

	table {
		width: 100%;
		border-collapse: collapse;
		font-family: var(--font-ui);
		font-size: 0.8125rem;
		line-height: 1.45;
	}

	th,
	td {
		padding: 6px 10px;
		text-align: left;
		border-bottom: 1px solid var(--rule-soft);
		vertical-align: top;
	}

	th {
		font-weight: 600;
		color: var(--ink);
		background: var(--bg-soft);
		border-bottom-color: var(--rule);
		white-space: nowrap;
	}

	tbody tr:last-child td {
		border-bottom: none;
	}

	hr {
		border: none;
		border-top: 1px solid var(--rule);
		margin: 1em 0;
	}

	.tail {
		display: inline-block;
		width: 8px;
		height: 1em;
		vertical-align: text-bottom;
		border-radius: 2px;
		background: var(--duck);
		animation: cursor-breathe 1.05s ease-in-out infinite;
	}

	@keyframes cursor-breathe {
		0%,
		100% {
			opacity: 1;
		}
		50% {
			opacity: 0.22;
		}
	}
</style>
