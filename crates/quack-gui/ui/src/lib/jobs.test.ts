import { describe, expect, it, vi } from 'vitest';
import {
	describeJob,
	parsePlanSteps,
	projectJobs,
	sortJobsForOverview,
	summarizeJobs,
	summarizePlan
} from './jobs';
import { Session } from './session.svelte';
import type { AppInfo, Transport } from './transport/types';

function makeSession(
	tab: number,
	overrides: { cwd?: string; model?: string | null; branch?: string | null } = {}
) {
	const cwd = overrides.cwd ?? `/workspace/proj-${tab}`;
	const model = overrides.model === undefined ? 'mock/model' : overrides.model;
	const info: AppInfo = {
		version: 'test',
		cwd,
		branch: overrides.branch ?? 'main',
		model,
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
	const transport: Transport = {
		kind: 'tauri',
		pickFolder: vi.fn(),
		recentFolders: vi.fn(),
		openFolder: vi.fn(),
		sendOp: vi.fn().mockResolvedValue(undefined),
		closeTab: vi.fn(),
		openUrl: vi.fn(),
		listen: () => () => {}
	};
	const session = new Session(transport, tab, info, cwd);
	session.onEvent({ event: 'session_configured', session: { id: `s-${tab}`, cwd, model: model ?? undefined, profile: 'generic' } });
	session.onEvent({ event: 'startup_complete' });
	return session;
}

describe('projectJobs', () => {
	const job = (id: string, title: string, current = false) => ({
		id, title, current, model: 'mock/model', turns: 1, started: '2026-11-28', age: '1d'
	});

	it('lists each id once and keeps both distinct same-title jobs usable after switching', () => {
		const live = job('abcd111', 'Review exports', true);
		const other = job('abcd222', 'Review exports');
		const rows = [live, other, other, job('dcba333', 'Unrelated')];
		const jobs = projectJobs(rows, live.id, live.title);
		expect(jobs.openReference).toBe('abcd1');
		expect(jobs.saved.map(({ id, reference }) => [id, reference])).toEqual([
			[other.id, 'abcd2'], ['dcba333', null]
		]);
		const switched = projectJobs(rows, other.id, other.title); // the saved flags haven't caught up
		expect(switched.openReference).toBe('abcd2');
		expect(switched.saved.map(({ id }) => id)).toEqual([live.id, 'dcba333']);
	});

	it('uses the saved current marker only before the live id is known', () => {
		const live = job('abcd', 'Open', true);
		expect(projectJobs([live], null, live.title).saved).toEqual([]);
		expect(projectJobs([live], 'new', '').saved.map(({ id }) => id)).toEqual([live.id]);
	});
});

describe('parsePlanSteps and summarizePlan', () => {
	it('parses done, current, and pending plan lines and skips blank lines', () => {
		expect(parsePlanSteps('[x] read files\n\n[~] edit lib\n[ ] run tests')).toEqual([
			{ state: 'x', text: 'read files' },
			{ state: '~', text: 'edit lib' },
			{ state: ' ', text: 'run tests' }
		]);
		expect(parsePlanSteps('   ')).toEqual([]);
	});

	it('summarizes progress counts, fraction, percentage, active step, and completion', () => {
		expect(summarizePlan('')).toEqual({
			steps: [],
			done: 0,
			total: 0,
			current: null,
			fraction: 0,
			percent: 0,
			complete: false
		});

		const inProgress = summarizePlan('[x] read files\n[~] edit lib\n[ ] run tests');
		expect(inProgress).toMatchObject({
			done: 1,
			total: 3,
			current: 'edit lib',
			percent: 33,
			complete: false
		});
		expect(inProgress.fraction).toBeCloseTo(1 / 3);

		const allDone = summarizePlan('[x] read files\n[x] edit lib');
		expect(allDone).toMatchObject({
			done: 2,
			total: 2,
			current: null,
			fraction: 1,
			percent: 100,
			complete: true
		});
	});
});

describe('describeJob', () => {
	it('flags stopped tabs with their reason and allows reopen', () => {
		const session = makeSession(1);
		session.onClosed('Engine panicked cleanly');
		const summary = describeJob(session);
		expect(summary).toMatchObject({
			category: 'error',
			statusLabel: 'Stopped',
			compactStatus: 'stopped',
			detail: 'Engine panicked cleanly',
			canReopen: true
		});
	});

	it('classifies approval requests, questions, trust, and sign-in as input', () => {
		const shellJob = makeSession(1);
		shellJob.onEvent({
			event: 'approval_request',
			call_id: 'c1',
			request: { kind: 'shell', command: 'cargo publish', cwd: '/workspace/proj-1', outside_sandbox: true },
			always: []
		});
		expect(describeJob(shellJob)).toMatchObject({
			category: 'input',
			statusLabel: 'Needs approval',
			actionLabel: 'Review & approve',
			actionTarget: 'workspace'
		});
		expect(describeJob(shellJob).detail).toContain('Outside sandbox: cargo publish');

		const questionJob = makeSession(2);
		questionJob.onEvent({
			event: 'questions',
			call_id: 'q1',
			questions: [{ header: 'DB', question: 'Use sqlite or postgres?', options: [] }]
		});
		expect(describeJob(questionJob)).toMatchObject({
			category: 'input',
			statusLabel: 'Question',
			detail: 'Use sqlite or postgres?',
			actionLabel: 'Answer'
		});

		const trustJob = makeSession(3);
		trustJob.onEvent({
			event: 'project_trust',
			path: '/workspace/.quack',
			summary: '1 local MCP command',
			changed: false
		});
		expect(describeJob(trustJob)).toMatchObject({
			category: 'input',
			statusLabel: 'Needs trust',
			detail: '1 local MCP command'
		});

		const authJob = makeSession(4, { model: null });
		authJob.signingIn = { id: 'openai', url: 'https://example.test' };
		expect(describeJob(authJob)).toMatchObject({
			category: 'input',
			statusLabel: 'Signing in',
			actionTarget: 'providers'
		});
	});

	it('prioritizes errors ahead of approvals and tracks active tools, sub-agents, plan, and stats', () => {
		const working = makeSession(1);
		working.onEvent({ event: 'session_title', title: 'Fix stream bug' });
		working.onEvent({ event: 'turn_started', turn: 1 });
		working.onEvent({ event: 'plan', checklist: '[x] inspect\n[~] patch\n[ ] test' });
		working.onEvent({
			event: 'tool_call_begin',
			call: { call_id: 't1', name: 'shell', summary: 'cargo test -p quack-core' }
		});
		working.onEvent({
			event: 'agent_started',
			id: 'ag1',
			agent: 'explore',
			description: 'find callers',
			call_id: 't2',
			model: 'mock/model'
		});
		working.onEvent({
			event: 'context_update',
			used: 500,
			budget: 1000,
			window: 2000,
			cache_hit_tokens: undefined
		});

		const w = describeJob(working);
		expect(w).toMatchObject({
			category: 'working',
			statusLabel: 'Working',
			detail: 'Running cargo test -p quack-core',
			activeTool: 'cargo test -p quack-core',
			planDone: 1,
			planTotal: 3,
			planPct: 33,
			planCurrent: 'patch',
			contextPct: 50,
			canInterrupt: true
		});
		expect(w.activeAgents).toHaveLength(1);

		working.onEvent({ event: 'error', error: { kind: 'provider', message: 'Rate limited (429)' } });
		expect(describeJob(working)).toMatchObject({
			category: 'error',
			statusLabel: 'Error',
			detail: 'Rate limited (429)',
			canDismissIssue: true,
			canInterrupt: false
		});
	});

	it('identifies missing-model jobs', () => {
		const noModel = makeSession(1, { model: null });
		expect(describeJob(noModel)).toMatchObject({
			category: 'input',
			statusLabel: 'Choose model',
			actionTarget: 'providers'
		});
	});

	it('keeps checklist progress separate from review and counts only fresh pending steps', () => {
		const planned = makeSession(2);
		const usage = { prompt_tokens: 100, completion_tokens: 20 };
		planned.onEvent({ event: 'mode_changed', work_mode: 'plan', approvals: 'ask' });
		planned.onEvent({ event: 'turn_started', turn: 1 });
		planned.onEvent({ event: 'plan', checklist: '[x] step 1\n[ ] step 2' });
		planned.onEvent({ event: 'turn_complete', turn: 1, usage });
		expect(describeJob(planned)).toMatchObject({
			category: 'ready',
			statusLabel: 'Ready',
			planDone: 1,
			planTotal: 2
		});

		planned.onEvent({ event: 'turn_started', turn: 2 });
		planned.onEvent({ event: 'plan', checklist: '[x] step 1\n[ ] revised step 2' });
		planned.onEvent({ event: 'plan_submitted', turn: 2 });
		expect(describeJob(planned).statusLabel).toBe('Working');
		planned.onEvent({ event: 'turn_complete', turn: 2, usage });
		expect(describeJob(planned)).toMatchObject({
			category: 'input',
			statusLabel: 'Plan ready',
			detail: '1 step waiting for review.',
			planDone: 1,
			planTotal: 2
		});
		planned.onEvent({ event: 'mode_changed', work_mode: 'edit', approvals: 'ask' });
		expect(describeJob(planned).statusLabel).toBe('Ready');
	});

	it.each([
		{ label: 'no checklist', checklist: '', fresh: false, total: 0 },
		{ label: 'a stale checklist', checklist: '[ ] earlier step', fresh: false, total: 1 },
		{ label: 'a finished checklist', checklist: '[x] finished step', fresh: true, total: 1 }
	])('shows generic review with $label', ({ checklist, fresh, total }) => {
		const planned = makeSession(2);
		planned.onEvent({ event: 'mode_changed', work_mode: 'plan', approvals: 'ask' });
		if (checklist && !fresh) planned.onEvent({ event: 'plan', checklist });
		planned.onEvent({ event: 'turn_started', turn: 1 });
		if (fresh) planned.onEvent({ event: 'plan', checklist });
		planned.onEvent({ event: 'plan_submitted', turn: 1 });
		planned.onEvent({
			event: 'turn_complete', turn: 1, usage: { prompt_tokens: 100, completion_tokens: 20 }
		});
		expect(describeJob(planned)).toMatchObject({
			category: 'input',
			statusLabel: 'Plan ready',
			detail: 'Plan ready for review.',
			planTotal: total
		});
	});

	it('reads cost and edit stats for settled jobs', () => {
		const done = makeSession(5);
		done.onEvent({ event: 'turn_started', turn: 1 });
		done.onEvent({
			event: 'tool_call_begin',
			call: { call_id: 'e1', name: 'edit', summary: 'edit src/lib.rs' }
		});
		done.onEvent({
			event: 'tool_call_end',
			call_id: 'e1',
			result: {
				ok: true,
				summary: 'edited',
				detail: '--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1,2 @@\n-old\n+one\n+two'
			}
		});
		done.onEvent({ event: 'turn_complete', turn: 1, usage: { prompt_tokens: 100, completion_tokens: 20 } });
		done.onEvent({
			event: 'stats',
			report: {
				model: 'mock/model',
				turns: 3,
				requests: 4,
				unreported: 0,
				prompt_tokens: 1200,
				completion_tokens: 300,
				cached_tokens: 600,
				cache_reported: 4,
				cost: 0.12,
				unpriced: 0,
				open_ms: 1000,
				model_ms: 400,
				tools_ms: 200,
				approval_ms: 0,
				tools: [],
				compactions: 0,
				pruned: 0,
				resumed: false
			}
		});

		expect(describeJob(done)).toMatchObject({
			category: 'ready',
			turns: 3,
			filesCount: 1,
			adds: 2,
			dels: 1,
			costUsd: 0.12
		});
	});
});

describe('sortJobsForOverview and summarizeJobs', () => {
	it('orders input -> error -> working -> ready and counts attention accurately', () => {
		const readyJob = makeSession(1);
		const workingJob = makeSession(2);
		workingJob.onEvent({ event: 'turn_started', turn: 1 });
		const errorJob = makeSession(3);
		errorJob.onEvent({ event: 'error', error: { kind: 'config', message: 'Bad key' } });
		const inputJob = makeSession(4);
		inputJob.onEvent({
			event: 'approval_request',
			call_id: 'a1',
			request: { kind: 'edit', path: 'foo.ts', diff: '+x' },
			always: []
		});

		const list = [readyJob, workingJob, errorJob, inputJob];
		const ordered = sortJobsForOverview(list);
		expect(ordered.map((o) => o.summary.tab)).toEqual([4, 3, 2, 1]);

		expect(summarizeJobs(list)).toEqual({
			total: 4,
			input: 1,
			error: 1,
			working: 1,
			ready: 1,
			attention: 2
		});
	});

	it('marks step-limit pauses as input attention', () => {
		const paused = makeSession(8);
		paused.onEvent({ event: 'turn_started', turn: 2 });
		paused.onEvent({ event: 'step_limit_reached', turn: 2, limit: 25 });
		expect(describeJob(paused)).toMatchObject({
			category: 'input',
			statusLabel: 'Step pause',
			detail: 'Reached 25 model steps — choose continue or stop here.'
		});
		expect(summarizeJobs([paused]).input).toBe(1);
	});
});
