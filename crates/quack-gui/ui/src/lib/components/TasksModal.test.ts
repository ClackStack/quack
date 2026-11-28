import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import { Session } from '#lib/session.svelte';
import type { AppInfo, Transport } from '#lib/transport/types';
import TasksModal from './TasksModal.svelte';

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

describe('TasksModal', () => {
	it('renders an empty state before any sub-agent runs', () => {
		const session = makeSession();
		const html = render(TasksModal, {
			props: { session, onClose: () => {} }
		}).body;

		expect(html).toContain('Sub-agent tasks');
		expect(html).toContain('No sub-agents have run in this session yet');
	});

	it('renders sub-agent tool traces and final report', () => {
		const session = makeSession();
		session.onEvent({
			event: 'agent_started',
			id: 'scout-1',
			agent: 'explore',
			description: 'Inspect pond callers',
			call_id: 'task-1',
			model: 'mock/glm-5'
		});
		session.onEvent({
			event: 'agent',
			id: 'scout-1',
			inner: {
				event: 'tool_call_begin',
				call: { call_id: 'sub-1', name: 'grep', summary: 'grep pond' }
			}
		});
		session.onEvent({
			event: 'agent',
			id: 'scout-1',
			inner: {
				event: 'tool_call_end',
				call_id: 'sub-1',
				result: { ok: true, summary: '2 matches in src/pond.rs' }
			}
		});
		session.onEvent({
			event: 'agent',
			id: 'scout-1',
			inner: { event: 'assistant_delta', text: 'Found **2 callers** in `src/pond.rs`.' }
		});
		session.onEvent({
			event: 'agent_finished',
			id: 'scout-1',
			ok: true,
			summary: '1 step · 840 tokens'
		});

		const html = render(TasksModal, {
			props: { session, onClose: () => {} }
		}).body;

		expect(html).toContain('Inspect pond callers');
		expect(html).toContain('Tool trace (1)');
		expect(html).toContain('2 matches in src/pond.rs');
		expect(html).toContain('Found <strong>2 callers</strong>');
	});
});
