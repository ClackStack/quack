import { render } from 'svelte/server';
import { expect, it } from 'vitest';
import { parseDiff } from '#lib/diff';
import DiffModal from './DiffModal.svelte';

const base = {
	path: 'src/notes.txt', adds: 2, dels: 2,
	onClose: () => {}, onFileAction: async () => null
};

it('shows numbered lines only for the latest edit and exposes the earlier edit', () => {
	const html = render(DiffModal, { props: {
		...base,
		file: { ...base, edits: [
			{ id: 1, sections: parseDiff('--- a/src/notes.txt\n+++ b/src/notes.txt\n@@ -1 +1 @@\n-older value\n+old value') },
			{ id: 2, sections: parseDiff('--- a/src/notes.txt\n+++ b/src/notes.txt\n@@ -29 +33 @@\n-old value\n+<new value>') }
		] }
	} }).body;
	expect(html).toContain('<dialog');
	expect(html).toContain('src/notes.txt');
	expect(html).toContain('Latest (edit 2)');
	expect(html).toContain('Edit 1');
	expect(html).toMatch(/>29<.*old value/s);
	expect(html).toMatch(/>33<.*&lt;new value>/s);
	expect(html).not.toContain('older value');
	expect(html).toContain('Side by side');
	expect(html).toContain('Reveal in folder');
	expect(html).toContain('Open file');
});

it('does not substitute an older diff when the latest edit has no recorded diff', () => {
	const html = render(DiffModal, { props: {
		...base,
		file: { ...base, edits: [{ id: 1, sections: [] }, { id: 2, sections: [] }] }
	} }).body;
	expect(html).toContain('No text diff was recorded for this edit.');
	expect(html).not.toContain('Side by side');
});
