import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import ToolCard from './ToolCard.svelte';

describe('ToolCard', () => {
	it('renders structured checklist steps for todo calls and elapsed durations', () => {
		const html = render(ToolCard, {
			props: {
				item: {
					kind: 'tool',
					id: 1,
					callId: 'c1',
					name: 'todo',
					summary: 'updated plan (2/3)',
					ok: true,
					output: '',
					detail: '[x] inspect parser\n[~] add tests\n[ ] update docs',
					open: false,
					subjects: [],
					durationMs: 2400
				}
			}
		}).body;

		expect(html).toContain('updated plan (2/3)');
		expect(html).toContain('2.4s');
		expect(html).toContain('inspect parser');
		expect(html).toContain('add tests');
		expect(html).toContain('update docs');
		expect(html).toContain('todo-list');
	});

	it('renders structured Q -> A pairs for ask_user tool calls', () => {
		const html = render(ToolCard, {
			props: {
				item: {
					kind: 'tool',
					id: 2,
					callId: 'c2',
					name: 'ask_user',
					summary: 'answered 1 question',
					ok: true,
					output: '',
					detail: 'Q: Target branch?\nA: main',
					open: false,
					subjects: []
				}
			}
		}).body;

		expect(html).toContain('qa-list');
		expect(html).toContain('Target branch?');
		expect(html).toContain('→ main');
	});

	it('renders inline sub-agent trace strip and Tasks link when agentRun is attached', () => {
		const html = render(ToolCard, {
			props: {
				item: {
					kind: 'tool',
					id: 3,
					callId: 'task-1',
					name: 'task',
					summary: 'explore callers',
					ok: null,
					output: '',
					detail: null,
					open: false,
					subjects: [],
					startedAt: 1000
				},
				now: 5200,
				agentRun: {
					id: 'scout-1',
					callId: 'task-1',
					agent: 'explore',
					description: 'find callers',
					model: 'mock/glm',
					text: '',
					toolCalls: 1,
					ok: null,
					summary: '',
					startedAt: 1000,
					durationMs: null,
					steps: [{ kind: 'tool', callId: 's1', summary: 'grep pond', ok: true }]
				}
			}
		}).body;

		expect(html).toContain('4.2s');
		expect(html).toContain('explore');
		expect(html).toContain('grep pond');
		expect(html).toContain('Inspect (1)');
	});
});
