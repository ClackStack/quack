import { render } from 'svelte/server';
import { describe, expect, it, vi } from 'vitest';
import { Session } from '#lib/session.svelte';
import type { AppInfo, Transport } from '#lib/transport/types';
import CompatModal from './CompatModal.svelte';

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

describe('CompatModal', () => {
	it('renders an empty state when no external folders are detected', () => {
		const session = makeSession();
		const html = render(CompatModal, {
			props: { session, onClose: () => {} }
		}).body;

		expect(html).toContain('Import other-agent folders');
		expect(html).toContain('No external agent skill or command folders');
	});

	it('renders discovered folders with Load for this run and Load & save actions', () => {
		const session = makeSession();
		session.onEvent({
			event: 'compat_folders',
			folders: [
				{ kind: 'skills', path: '.claude/skills', scope: 'project', can_save: true },
				{ kind: 'commands', path: '~/.codex/commands', scope: 'user', can_save: false }
			]
		});

		const html = render(CompatModal, {
			props: { session, onClose: () => {} }
		}).body;

		expect(html).toContain('.claude/skills');
		expect(html).toContain('~/.codex/commands');
		expect(html).toContain('Load for this run');
		expect(html).toContain('Load &amp; save');
	});
});
