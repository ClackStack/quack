import { describe, expect, it } from 'vitest';
import { parseDiff, splitDiffLines } from './diff';

describe('parseDiff', () => {
	it('numbers hunks independently and keeps header-like code and EOF markers in the hunk', () => {
		const [file] = parseDiff([
			'--- a/path with spaces.txt', '+++ b/path with spaces.txt',
			'@@ -5,2 +8,3 @@ label', ' shared', '--- option', '+++ option', '+',
			'@@ -23 +28 @@', '-last', '\\ No newline at end of file', '+next'
		].join('\r\n'));
		expect(file).toMatchObject({ path: 'path with spaces.txt', adds: 3, dels: 2, incomplete: false });
		expect(file.hunks[0].lines).toEqual([
			{ kind: 'context', text: 'shared', before: 5, after: 8 },
			{ kind: 'remove', text: '-- option', before: 6, after: null },
			{ kind: 'add', text: '++ option', before: null, after: 9 },
			{ kind: 'add', text: '', before: null, after: 10 }
		]);
		expect(file.hunks[1].lines[0]).toMatchObject({ before: 23, noNewline: true });
	});

	it('separates created and deleted files and reports incomplete hunks', () => {
		const files = parseDiff([
			'--- /dev/null', '+++ b/fresh', '@@ -0,0 +1 @@', '+fresh content',
			'--- a/removed', '+++ /dev/null', '@@ -1,2 +0,0 @@', '-old content'
		].join('\n'));
		expect(files).toMatchObject([
			{ path: 'fresh', adds: 1, dels: 0, incomplete: false },
			{ path: 'removed', adds: 0, dels: 1, incomplete: true }
		]);
		expect(parseDiff('Tool output without a patch')).toEqual([]);
	});
});

it('aligns replacement lines, keeps empty cells, and resynchronizes at context', () => {
	const [file] = parseDiff('--- a/x\n+++ b/x\n@@ -7,3 +8,3 @@\n-old\n+new\n+extra\n context\n-gone');
	const rows = splitDiffLines(file.hunks[0].lines);
	expect(rows.map(({ left, right }) => [left?.before, right?.after])).toEqual([
		[7, 8], [undefined, 9], [8, 10], [9, undefined]
	]);
});
