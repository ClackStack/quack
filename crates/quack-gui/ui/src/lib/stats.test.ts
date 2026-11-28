import { describe, expect, it } from 'vitest';
import type { StatsReport } from '#lib/protocol';
import {
	computeSparkBars,
	computeTimeBreakdown,
	extractLastCodeBlock,
	formatDuration,
	formatTokens,
	formatTurnSummary,
	formatUsd,
	parseAskUserDetail
} from './stats';

describe('stats formatting helpers', () => {
	it('formats durations, tokens, and costs like the TUI', () => {
		expect(formatDuration(450)).toBe('450 ms');
		expect(formatDuration(3420)).toBe('3.4s');
		expect(formatDuration(14_400)).toBe('14s');
		expect(formatDuration(125_000)).toBe('2m05s');

		expect(formatTokens(850)).toBe('850');
		expect(formatTokens(12_345)).toBe('12.3k');
		expect(formatTokens(262_144)).toBe('262k');
		expect(formatTokens(1_048_576)).toBe('1.05M');

		expect(formatUsd(0.0024)).toBe('$0.0024');
		expect(formatUsd(0.1374)).toBe('$0.14');
	});

	it('computes time breakdown slices and sparkline hover metadata', () => {
		const report: StatsReport = {
			model: 'mock/model',
			turns: 3,
			requests: 2,
			unreported: 0,
			prompt_tokens: 10_000,
			completion_tokens: 1_000,
			cached_tokens: 6_000,
			cache_reported: 2,
			cost: 0.05,
			unpriced: 0,
			open_ms: 100_000,
			model_ms: 40_000,
			tools_ms: 20_000,
			approval_ms: 10_000,
			tools: [],
			compactions: 0,
			pruned: 0,
			resumed: false,
			history: [
				{ prompt: 4000, cached: 1000, completion: 500, cost: 0.02, ttft_ms: 320, tokens_per_sec: 48 },
				{ prompt: 6000, cached: 5000, completion: 500, cost: 0.03, ttft_ms: 210, tokens_per_sec: 54 }
			]
		};

		const slices = computeTimeBreakdown(report);
		expect(slices.map((s) => [s.id, s.pct])).toEqual([
			['model', 40],
			['tools', 20],
			['approval', 10],
			['idle', 30]
		]);

		const bars = computeSparkBars(report.history);
		expect(bars).toHaveLength(2);
		expect(bars[1]).toMatchObject({
			index: 2,
			prompt: 6000,
			cached: 5000,
			freshPrompt: 1000,
			completion: 500,
			cacheHitPct: 83,
			cost: 0.03,
			ttftMs: 210,
			tokensPerSec: 54
		});
	});

	it('formats turn summaries, extracts fenced code blocks, and parses ask_user details', () => {
		expect(
			formatTurnSummary({
				tools: 2,
				durationMs: 4200,
				usage: { prompt_tokens: 2000, completion_tokens: 400, cached_prompt_tokens: 1500 }
			})
		).toBe('2 tools · 4.2s · 2.4k tok · 75% cached');

		expect(
			extractLastCodeBlock('First:\n```ts\nconst a = 1;\n```\nSecond:\n```rust\nfn main() {}\n```')
		).toBe('fn main() {}');
		expect(extractLastCodeBlock('no code here')).toBeNull();

		expect(parseAskUserDetail('Q: Target?\nA: Linux\nQ: Scope?\nA: User')).toEqual([
			{ question: 'Target?', answer: 'Linux' },
			{ question: 'Scope?', answer: 'User' }
		]);
	});
});
