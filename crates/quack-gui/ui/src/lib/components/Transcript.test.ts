import { render } from 'svelte/server';
import { expect, it } from 'vitest';
import { Session } from '#lib/session.svelte';
import { devTransport } from '#lib/transport/dev';
import type { AppInfo } from '#lib/transport/types';
import Transcript from './Transcript.svelte';

const appInfo: AppInfo = {
	version: 'test', cwd: '/workspace', branch: null, model: 'mock/tiny',
	planner_model: null, planner_locked: false, permission_mode: 'ask', work_mode: 'edit',
	ui: { theme: 'auto', reduced_motion: false },
	egress: {
		offline: false, offline_locked: false, egress_allow: [], providers: [], mcp_remote: [],
		http1_only: false, has_proxy: false, updates_check: false, catalog_refresh: false, telemetry_enabled: false
	},
	sandbox: { mode: 'auto', os_supported: true, status_detail: 'active', writable: [], locked: false },
	settings: [], layers: [], rules: [], bundles: [], bundles_disabled: [], history: []
};

it('renders reopened chat text, fenced code, and saved tool output in order', () => {
	const session = new Session(devTransport(), 1, appInfo);
	const info = { id: 'saved', cwd: '/workspace', model: 'mock/tiny', profile: 'generic' };
	session.onEvent({ event: 'session_resumed', session: info, items: [
		{ kind: 'user', text: 'Check the count.' },
		{ kind: 'tool', ok: true, summary: 'read notes', result: 'Number of ducks: 5' },
		{ kind: 'assistant', text: '---\n\nHere is the count:\n```c++\nint ducks = 5;\n```\n---\n---\n- Verified\n- Verified\n---' }
	] });
	session.onEvent({ event: 'session_configured', session: info });
	session.onEvent({ event: 'startup_complete' });
	const { body } = render(Transcript, { props: { session } });
	expect(body).toMatch(/Check the count\..*Number of ducks: 5.*Here is the count:.*int ducks = 5;.*Verified.*Verified/s);
	expect(body.match(/<hr\b/g)).toHaveLength(1);
	expect(body).not.toContain('turn-summary');
});

it('renders assistant markdown tables and inline code cleanly', () => {
	const session = new Session(devTransport(), 2, appInfo);
	const info = { id: 'table-test', cwd: '/workspace', model: 'mock/tiny', profile: 'generic' };
	session.onEvent({ event: 'session_configured', session: info });
	session.onEvent({ event: 'startup_complete' });
	session.onEvent({ event: 'turn_started', turn: 1 });
	session.onEvent({
		event: 'assistant_delta',
		text: 'Updated `src/main.rs`:\n\n| File | Result |\n| --- | ---: |\n| `src/main.rs` | **ok** |'
	});
	session.onEvent({ event: 'turn_complete', turn: 1, usage: { prompt_tokens: 100, completion_tokens: 40 } });
	const { body } = render(Transcript, { props: { session } });
	expect(body).toMatch(/<table\b/);
	expect(body).toContain('<code>src/main.rs</code>');
	expect(body).toContain('<strong>ok</strong>');
	expect(body).toContain('text-align: right');
});
