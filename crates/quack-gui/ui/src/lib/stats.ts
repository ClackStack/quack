import type { RequestStat, StatsReport, Usage } from '#lib/protocol';

/** Format milliseconds compactly (`420 ms`, `3.4s`, `14s`, `2m05s`), matching the TUI. */
export function formatDuration(ms: number): string {
	if (!Number.isFinite(ms) || ms < 0) return '0s';
	if (ms < 1000) return `${Math.round(ms)} ms`;
	const secs = ms / 1000;
	if (secs < 10) return `${secs.toFixed(1)}s`;
	if (secs < 60) return `${Math.round(secs)}s`;
	const total = Math.floor(secs);
	const mins = Math.floor(total / 60);
	const rem = total % 60;
	return `${mins}m${String(rem).padStart(2, '0')}s`;
}

/** Format token counts compactly (`850`, `12.3k`, `256k`, `1.05M`), matching the TUI. */
export function formatTokens(n: number): string {
	if (!Number.isFinite(n) || n <= 0) return '0';
	const trim = (s: string) => (s.includes('.') ? s.replace(/0+$/, '').replace(/\.$/, '') : s);
	if (n >= 1_000_000) return `${trim((n / 1_000_000).toFixed(2))}M`;
	if (n >= 100_000) return `${Math.round(n / 1000)}k`;
	if (n >= 1000) return `${trim((n / 1000).toFixed(1))}k`;
	return `${Math.round(n)}`;
}

/** Format US dollars cleanly (`$0.0042`, `$0.14`, `$2.40`). */
export function formatUsd(usd: number): string {
	if (!Number.isFinite(usd) || usd < 0) return '$0.00';
	if (usd > 0 && usd < 0.01) return `$${usd.toFixed(4)}`;
	return `$${usd.toFixed(2)}`;
}

export interface TimeSlice {
	id: 'model' | 'tools' | 'approval' | 'idle';
	label: string;
	ms: number;
	pct: number;
}

/** Break down session open time into model, tools, approval wait, and idle/thinking-you time. */
export function computeTimeBreakdown(stats: StatsReport): TimeSlice[] {
	const accounted = stats.model_ms + stats.tools_ms + stats.approval_ms;
	const total = Math.max(stats.open_ms, accounted, 1);
	const idleMs = Math.max(0, total - accounted);
	const raw: Omit<TimeSlice, 'pct'>[] = [
		{ id: 'model', label: 'Model', ms: stats.model_ms },
		{ id: 'tools', label: 'Tools', ms: stats.tools_ms },
		{ id: 'approval', label: 'Waiting on you', ms: stats.approval_ms },
		{ id: 'idle', label: 'Between turns', ms: idleMs }
	];
	return raw.map((slice) => ({
		...slice,
		pct: Math.round((slice.ms / total) * 100)
	}));
}

export interface SparkBar {
	index: number;
	cachedFrac: number;
	freshFrac: number;
	completionFrac: number;
	totalTokens: number;
	prompt: number;
	cached: number;
	freshPrompt: number;
	completion: number;
	reasoning: number;
	cost: number | null;
	ttftMs: number | null;
	tokensPerSec: number | null;
	cacheHitPct: number | null;
}

/** Convert per-request history into normalized stacked bar geometry with hover details. */
export function computeSparkBars(history: readonly RequestStat[] | undefined): SparkBar[] {
	if (!history || history.length === 0) return [];
	const max = Math.max(1, ...history.map((r) => r.prompt + r.completion));
	return history.map((r, index) => {
		const cached = Math.min(r.cached, r.prompt);
		const freshPrompt = Math.max(0, r.prompt - cached);
		const totalTokens = r.prompt + r.completion;
		return {
			index: index + 1,
			cachedFrac: cached / max,
			freshFrac: freshPrompt / max,
			completionFrac: r.completion / max,
			totalTokens,
			prompt: r.prompt,
			cached,
			freshPrompt,
			completion: r.completion,
			reasoning: r.reasoning ?? 0,
			cost: r.cost ?? null,
			ttftMs: r.ttft_ms ?? null,
			tokensPerSec: r.tokens_per_sec ?? null,
			cacheHitPct: r.prompt > 0 ? Math.min(100, Math.round((cached / r.prompt) * 100)) : null
		};
	});
}

/** Format a quiet one-line turn summary (`3 tools · 4.2s · 1.8k tokens · 75% cached`). */
export function formatTurnSummary(args: {
	tools: number;
	durationMs: number | null;
	usage: Usage;
}): string | null {
	const parts: string[] = [];
	if (args.tools > 0) {
		parts.push(`${args.tools} tool${args.tools === 1 ? '' : 's'}`);
	}
	if (args.durationMs !== null && args.durationMs >= 1000) {
		parts.push(formatDuration(args.durationMs));
	}
	const totalTokens = args.usage.prompt_tokens + args.usage.completion_tokens;
	if (totalTokens > 0) {
		parts.push(`${formatTokens(totalTokens)} tok`);
	}
	const cached = args.usage.cached_prompt_tokens ?? 0;
	if (args.usage.prompt_tokens > 0 && cached > 0) {
		const pct = Math.min(100, Math.round((cached / args.usage.prompt_tokens) * 100));
		parts.push(`${pct}% cached`);
	}
	return parts.length > 0 ? parts.join(' · ') : null;
}

/** Extract the last fenced code block from markdown text (for `/copy code`). */
export function extractLastCodeBlock(markdown: string): string | null {
	const re = /```[^\n]*\n([\s\S]*?)```/g;
	let last: string | null = null;
	let match: RegExpExecArray | null;
	while ((match = re.exec(markdown)) !== null) {
		last = match[1].replace(/\n$/, '');
	}
	return last;
}

/** Parse `Q: ...` / `A: ...` pairs from an `ask_user` tool result detail. */
export function parseAskUserDetail(detail: string): { question: string; answer: string }[] {
	const pairs: { question: string; answer: string }[] = [];
	let currentQuestion = '';
	for (const line of detail.split('\n')) {
		if (line.startsWith('Q: ')) {
			currentQuestion = line.slice(3).trim();
		} else if (line.startsWith('A: ')) {
			pairs.push({ question: currentQuestion, answer: line.slice(3).trim() });
			currentQuestion = '';
		}
	}
	return pairs;
}
