export interface DiffLine {
	kind: 'add' | 'remove' | 'context';
	text: string;
	before: number | null;
	after: number | null;
	noNewline?: boolean;
}

export interface DiffHunk {
	header: string;
	lines: DiffLine[];
}

export interface FileDiff {
	path: string;
	hunks: DiffHunk[];
	adds: number;
	dels: number;
	incomplete: boolean;
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@.*$/;

function headerPath(header: string, prefix: 'a/' | 'b/'): string | null {
	const path = header.slice(4);
	if (!path || path === '/dev/null') return null;
	return path.startsWith(prefix) ? path.slice(2) : path;
}

/** Parse the engine's unified diff. Hunk ranges distinguish source text like
 * `--- option` and `+++ option` from the next pair of file headers. */
export function parseDiff(detail: string): FileDiff[] {
	const files: FileDiff[] = [];
	const lines = detail.split(/\r?\n/);
	let file: FileDiff | undefined;
	let i = 0;
	while (i < lines.length) {
		const line = lines[i++];
		if (line.startsWith('--- ') && lines[i]?.startsWith('+++ ')) {
			const path = headerPath(lines[i++], 'b/') ?? headerPath(line, 'a/');
			file = path ? { path, hunks: [], adds: 0, dels: 0, incomplete: false } : undefined;
			if (file) files.push(file);
			continue;
		}
		const match = file && HUNK.exec(line);
		if (!file || !match) continue;
		let before = Number(match[1]);
		let after = Number(match[3]);
		let oldLeft = Number(match[2] ?? 1);
		let newLeft = Number(match[4] ?? 1);
		const hunk: DiffHunk = { header: line, lines: [] };
		while (i < lines.length) {
			const row = lines[i];
			const mark = row[0];
			const text = row.slice(1);
			if (row === '\\ No newline at end of file') {
				const prior = hunk.lines.at(-1);
				if (prior) prior.noNewline = true;
			} else if (mark === '-' && oldLeft > 0) {
				hunk.lines.push({ kind: 'remove', text, before: before++, after: null });
				oldLeft--;
				file.dels++;
			} else if (mark === '+' && newLeft > 0) {
				hunk.lines.push({ kind: 'add', text, before: null, after: after++ });
				newLeft--;
				file.adds++;
			} else if (mark === ' ' && oldLeft > 0 && newLeft > 0) {
				hunk.lines.push({ kind: 'context', text, before: before++, after: after++ });
				oldLeft--;
				newLeft--;
			} else break;
			i++;
		}
		file.incomplete ||= oldLeft !== 0 || newLeft !== 0;
		file.hunks.push(hunk);
	}
	return files.filter((f) => f.hunks.length > 0);
}

export function splitDiffLines(lines: DiffLine[]): { left?: DiffLine; right?: DiffLine }[] {
	const rows: { left?: DiffLine; right?: DiffLine }[] = [];
	let removed: DiffLine[] = [];
	let added: DiffLine[] = [];
	function flush() {
		for (let i = 0; i < Math.max(removed.length, added.length); i++) {
			rows.push({ left: removed[i], right: added[i] });
		}
		removed = [];
		added = [];
	}
	for (const line of lines) {
		if (line.kind === 'remove') removed.push(line);
		else if (line.kind === 'add') added.push(line);
		else {
			flush();
			rows.push({ left: line, right: line });
		}
	}
	flush();
	return rows;
}
