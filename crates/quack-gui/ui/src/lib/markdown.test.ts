import { describe, expect, it } from 'vitest';
import { inlineSpans, renderMarkdown } from './markdown';

describe('inlineSpans', () => {
	it('escapes html before anything else', () => {
		const blocks = renderMarkdown('a <b> & c');
		expect(blocks[0]).toEqual({ type: 'p', spans: 'a &lt;b&gt; &amp; c' });
	});

	it('renders bold, italic, code and links', () => {
		const out = inlineSpans('**bold** and *soft* and `x=1` and [pond](https://example.com)');
		expect(out).toContain('<strong>bold</strong>');
		expect(out).toContain('<em>soft</em>');
		expect(out).toContain('<code>x=1</code>');
		expect(out).toContain('<a href="https://example.com"');
	});

	it('keeps javascript: links out', () => {
		expect(inlineSpans('[click](javascript:alert(1))')).not.toContain('<a ');
	});

	it('protects code spans from other transforms', () => {
		expect(inlineSpans('`a *b* c`')).toBe('<code>a *b* c</code>');
		expect(inlineSpans('``use `ticks` inside``')).toBe('<code>use `ticks` inside</code>');
	});

	it('does not italicize spaces around multiplication asterisks', () => {
		expect(inlineSpans('2 * 3 * 4')).toBe('2 * 3 * 4');
	});
});

describe('renderMarkdown', () => {
	it('splits fenced code with its language', () => {
		const blocks = renderMarkdown('```ts\nconst a = 1;\n```');
		expect(blocks).toEqual([{ type: 'code', lang: 'ts', text: 'const a = 1;' }]);
	});

	it('resumes parsing after punctuation-bearing, indented and longer fences', () => {
		const blocks = renderMarkdown('Before\r\n  ````c++ linenos\r\n```\r\nint n;\r\n  ````\r\nAfter');
		expect(blocks).toEqual([
			{ type: 'p', spans: 'Before' },
			{ type: 'code', lang: 'c++', text: '```\nint n;' },
			{ type: 'p', spans: 'After' }
		]);
	});

	it('renders a rule between paragraphs but leaves rule-like text inside an open fence', () => {
		expect(renderMarkdown('Before\n---\nAfter\n~~~shell-session\n---')).toEqual([
			{ type: 'p', spans: 'Before' },
			{ type: 'hr' },
			{ type: 'p', spans: 'After' },
			{ type: 'code', lang: 'shell-session', text: '---' }
		]);
	});

	it('groups list items and keeps inline spans', () => {
		const blocks = renderMarkdown('- one\n- **two**\n3. three');
		expect(blocks[0]).toEqual({ type: 'ul', items: ['one', '<strong>two</strong>'] });
		expect(blocks[1]).toEqual({ type: 'ol', items: ['three'] });
	});

	it('joins paragraph lines and escapes them', () => {
		const blocks = renderMarkdown('hello\nworld <tag>');
		expect(blocks[0]).toEqual({ type: 'p', spans: 'hello\nworld &lt;tag&gt;' });
	});

	it('renders headings with escaped HTML and inline spans for {@html}', () => {
		const blocks = renderMarkdown('## Step **1**: check <config> & `path`');
		expect(blocks[0]).toEqual({
			type: 'h',
			level: 2,
			spans: 'Step <strong>1</strong>: check &lt;config&gt; &amp; <code>path</code>'
		});
	});

	it('parses GFM tables with alignments and inline formatting', () => {
		const blocks = renderMarkdown(
			'Summary:\n| File | Status | Count |\n| :--- | :---: | ---: |\n| `a.rs` | **ok** | 3 |\n| b\\|c | done | 1 |'
		);
		expect(blocks).toEqual([
			{ type: 'p', spans: 'Summary:' },
			{
				type: 'table',
				headers: ['File', 'Status', 'Count'],
				alignments: ['left', 'center', 'right'],
				rows: [
					['<code>a.rs</code>', '<strong>ok</strong>', '3'],
					['b|c', 'done', '1']
				]
			}
		]);
	});
});
