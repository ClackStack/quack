import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import { Session } from '#lib/session.svelte';
import type { AppInfo, Transport } from '#lib/transport/types';
import StatsModal from './StatsModal.svelte';

const baseInfo: AppInfo = {
	version: 'test',
	cwd: '/workspace',
	branch: 'main',
	model: 'mock/glm-5',
	planner_model: null,
	planner_locked: false,
	permission_mode: 'ask',
	work_mode: 'edit',
	ui: { theme: 'auto', reduced_motion: false, show_reasoning: 'collapsed' },
	egress: {
		offline: false,
		offline_locked: false,
		egress_allow: [],
		providers: [],
		mcp_remote: [],
		http1_only: false,
		has_proxy: false,
		updates_check: false,
		catalog_refresh: false,
		telemetry_enabled: false
	},
	sandbox: {
		mode: 'auto',
		os_supported: true,
		status_detail: 'active',
		writable: [],
		locked: false
	},
	settings: [],
	layers: [],
	rules: [],
	bundles: [],
	bundles_disabled: [],
	history: []
};

function makeSession() {
	const transport: Transport = {
		kind: 'tauri',
		pickFolder: vi.fn(),
		recentFolders: vi.fn(),
		openFolder: vi.fn(),
		sendOp: vi.fn().mockResolvedValue(undefined),
		closeTab: vi.fn(),
		openUrl: vi.fn().mockResolvedValue(undefined),
		listen: () => () => {}
	};
	return new Session(transport, 1, baseInfo);
}

describe('StatsModal', () => {
	it('renders an empty state when no stats report has arrived yet', () => {
		const session = makeSession();
		const html = render(StatsModal, {
			props: { session, onClose: () => {} }
		}).body;

		expect(html).toContain('Session telemetry');
		expect(html).toContain('No session telemetry yet');
	});

	it('renders summary tiles, stacked SVG chart, and sampling chips when stats exist', () => {
		const session = makeSession();
		session.onEvent({
			event: 'stats',
			report: {
				model: 'mock/glm-5',
				turns: 3,
				requests: 5,
				unreported: 0,
				prompt_tokens: 20_000,
				completion_tokens: 1_200,
				cached_tokens: 15_000,
				cache_reported: 5,
				cost: 0.042,
				unpriced: 0,
				ttft_ms: [240, 510],
				tokens_per_sec: 46.5,
				open_ms: 90_000,
				model_ms: 30_000,
				tools_ms: 10_000,
				approval_ms: 5_000,
				tools: [{ name: 'read', calls: 6, failed: 0, ms: 420 }],
				compactions: 0,
				pruned: 2,
				resumed: false,
				sampling: [['temperature', 0.2]],
				history: [
					{ prompt: 4000, cached: 3000, completion: 300, cost: 0.01, ttft_ms: 240, tokens_per_sec: 46.5 }
				]
			}
		});

		const html = render(StatsModal, {
			props: { session, onClose: () => {} }
		}).body;

		expect(html).toContain('75%');
		expect(html).toContain('$0.04');
		expect(html).toContain('temperature=0.2');
		expect(html).toContain('Tools (1)');
		expect(html).toContain('Per-request tokens (1 recent)');
	});
});
