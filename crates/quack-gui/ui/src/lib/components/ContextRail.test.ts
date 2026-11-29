import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { Session } from '#lib/session.svelte';
import { devTransport } from '#lib/transport/dev';
import type { AppInfo } from '#lib/transport/types';
import ContextRail from './ContextRail.svelte';
import Sidebar from './Sidebar.svelte';

const appInfo: AppInfo = {
	version: 'test',
	cwd: '/workspace/demo-pond',
	branch: 'main',
	model: 'mock/tiny',
	planner_model: null,
	planner_locked: false,
	permission_mode: 'ask',
	work_mode: 'edit',
	ui: { theme: 'auto', reduced_motion: false },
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
	sandbox: { mode: 'auto', os_supported: true, status_detail: 'active', writable: [], locked: false },
	settings: [],
	layers: [],
	rules: [],
	bundles: [],
	bundles_disabled: [],
	history: []
};

function populatedSession(): Session {
	const session = new Session(devTransport(), 1, appInfo, '/workspace/demo-pond');
	session.onEvent({
		event: 'session_configured',
		session: { id: 'sess-1', cwd: '/workspace/demo-pond', model: 'mock/tiny', profile: 'generic' }
	});
	session.onEvent({ event: 'startup_complete' });
	session.onEvent({ event: 'session_title', title: 'Fix pond counter' });
	session.onEvent({
		event: 'context_update',
		used: 8192,
		budget: 26214,
		window: 32768,
		threshold: 24576,
		cache_hit_percent: 72
	});
	session.onEvent({ event: 'speed', ttft_ms: 190, tokens_per_sec: 48.4 });
	session.onEvent({
		event: 'plan',
		checklist: '[x] inspect pond\n[~] patch counter\n[ ] verify tests'
	});
	session.onEvent({
		event: 'tool_call_begin',
		call: { call_id: 'c1', name: 'edit', summary: 'edit src/pond.rs' }
	});
	session.onEvent({
		event: 'tool_call_end',
		call_id: 'c1',
		result: {
			ok: true,
			summary: 'edited src/pond.rs',
			detail: '--- src/pond.rs\n+++ src/pond.rs\n@@ -1,1 +1,2 @@\n-let ducks = 4;\n+let ducks = 5;\n+let geese = 0;\n'
		}
	});
	session.onEvent({
		event: 'agent_started',
		id: 'explore-1',
		call_id: 'c2',
		agent: 'explore',
		description: 'scan callers of pond',
		model: 'mock/tiny'
	});
	session.onEvent({
		event: 'agent_finished',
		id: 'explore-1',
		ok: true,
		summary: '2 callers found'
	});
	session.onEvent({
		event: 'stats',
		report: {
			model: 'mock/tiny',
			turns: 3,
			requests: 5,
			unreported: 0,
			prompt_tokens: 12000,
			completion_tokens: 600,
			cached_tokens: 8640,
			cache_reported: 5,
			cost: 0.04,
			unpriced: 0,
			ttft_ms: [190, 240],
			tokens_per_sec: 48.4,
			open_ms: 42000,
			model_ms: 12000,
			tools_ms: 2000,
			approval_ms: 0,
			tools: [],
			compactions: 0,
			pruned: 0,
			resumed: false,
			history: []
		}
	});
	session.onEvent({
		event: 'lsp_servers',
		servers: [
			{
				id: 'rust-analyzer',
				root: '.',
				command: 'rust-analyzer',
				extensions: ['rs'],
				log: [],
				state: 'ready',
				errors: 0,
				warnings: 1
			}
		]
	});
	session.onEvent({
		event: 'skills',
		skills: [
			{
				name: 'rust-best-practices',
				description: 'Idiomatic Rust checks',
				source: 'user',
				dir: '/home/you/.config/quack/skills/rust-best-practices'
			}
		]
	});
	session.onEvent({ event: 'loaded_skills', skills: ['rust-best-practices'] });
	return session;
}

describe('ContextRail and Sidebar split', () => {
	it('renders active chat context on the right rail', () => {
		const session = populatedSession();
		const { body } = render(ContextRail, {
			props: {
				session,
				onOpenDiff: () => {}
			}
		});

		expect(body).toContain('aria-label="Chat context"');
		expect(body).toContain('72% cache hit');
		expect(body).toContain('48 tokens/s');
		expect(body).toContain('generic');
		expect(body).toContain('patch counter');
		expect(body).toContain('src/pond.rs');
		expect(body).toContain('+2');
		expect(body).toContain('−1');
		expect(body).toContain('$0.04');
		expect(body).toContain('explore');
		expect(body).toContain('rust-analyzer');
		expect(body).toContain('rust-best-practices');
	});

	it('keeps only project folders and jobs in the left sidebar', () => {
		const session = populatedSession();
		const { body } = render(Sidebar, {
			props: {
				session,
				sessions: [session],
				projects: [{ cwd: '/workspace/demo-pond', session, active: true }],
				onSelectProject: () => {},
				onCloseProject: () => {},
				onSelectJob: () => {},
				onInterruptJob: () => {},
				onDismissIssue: () => {},
				onReopenJob: () => {},
				onCloseJob: () => {},
				onNewTab: () => {}
			}
		});

		expect(body).toContain('demo-pond');
		expect(body).toContain('Fix pond counter');
		expect(body).toContain('Open a project…');
		expect(body).not.toContain('72% cache hit');
		expect(body).not.toContain('src/pond.rs');
		expect(body).not.toContain('rust-analyzer');
		expect(body).not.toContain('Sub-agents');
	});
});
