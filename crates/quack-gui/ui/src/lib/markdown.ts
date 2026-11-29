/**
 * A small, dependency-free markdown renderer for transcript prose (docs/plan/15-desktop-client.md#the-ui):
 * headings, paragraphs, fenced code, lists, quotes, rules, and inline bold / italic /
 * code / links / strikethrough. Everything is HTML-escaped before inline transforms
 * run, so model output can never inject markup; links are restricted to known schemes.
 * Syntax highlighting arrives later (the plan's open question: quack's tree-sitter
 * grammars over IPC vs lean shiki).
 */

export type TableAlign = 'left' | 'center' | 'right' | null;

export type Block =
	| { type: 'p'; spans: string }
	| { type: 'h'; level: number; spans: string }
	| { type: 'code'; lang: string; text: string }
	| { type: 'ul'; items: string[] }
	| { type: 'ol'; items: string[] }
	| { type: 'quote'; spans: string }
	| { type: 'table'; headers: string[]; alignments: TableAlign[]; rows: string[][] }
	| { type: 'hr' };

const SAFE_URL = /^(https?:\/\/|mailto:|\/|#)/i;

function esc(text: string): string {
	return text
		.replaceAll('&', '&amp;')
		.replaceAll('<', '&lt;')
		.replaceAll('>', '&gt;')
		.replaceAll('"', '&quot;');
}

/** Inline markdown over already-escaped text; returns HTML for {@html}. */
export function inlineSpans(escaped: string): string {
	let out = escaped;
	// inline code first (double-backtick before single-backtick), so its content is protected
	const codes: string[] = [];
	out = out.replace(/``((?:[^`]|`(?!`))+?)``/g, (_, code: string) => {
		codes.push(code.trim());
		return `\u0000${codes.length - 1}\u0000`;
	});
	out = out.replace(/`([^`]+)`/g, (_, code: string) => {
		codes.push(code);
		return `\u0000${codes.length - 1}\u0000`;
	});
	out = out.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (m, label: string, url: string) => {
		if (!SAFE_URL.test(url)) return m;
		return `<a href="${url}" target="_blank" rel="noreferrer">${label}</a>`;
	});
	out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
	out = out.replace(/__([^_]+)__/g, '<strong>$1</strong>');
	out = out.replace(/(^|[\s(])\*([^*\s](?:[^*]*[^*\s])?)\*/g, '$1<em>$2</em>');
	out = out.replace(/(^|[\s(])_([^_\s](?:[^_]*[^_\s])?)_/g, '$1<em>$2</em>');
	out = out.replace(/~~([^~]+)~~/g, '<del>$1</del>');
	out = out.replace(/\u0000(\d+)\u0000/g, (_, i: string) => `<code>${codes[Number(i)]}</code>`);
	return out;
}

function splitTableCells(line: string): string[] {
	let trimmed = line.trim();
	if (trimmed.startsWith('|')) trimmed = trimmed.slice(1);
	if (trimmed.endsWith('|') && !trimmed.endsWith('\\|')) trimmed = trimmed.slice(0, -1);
	const cells: string[] = [];
	let current = '';
	for (let i = 0; i < trimmed.length; i++) {
		if (trimmed[i] === '\\' && trimmed[i + 1] === '|') {
			current += '|';
			i += 1;
		} else if (trimmed[i] === '|') {
			cells.push(current.trim());
			current = '';
		} else {
			current += trimmed[i];
		}
	}
	cells.push(current.trim());
	return cells;
}

function parseTableSeparator(line: string): TableAlign[] | null {
	if (!line.includes('|') && !/^\s*:?-{3,}:?\s*$/.test(line)) return null;
	const cells = splitTableCells(line);
	if (cells.length === 0) return null;
	const aligns: TableAlign[] = [];
	for (const cell of cells) {
		if (!/^:?-{3,}:?$/.test(cell)) return null;
		const left = cell.startsWith(':');
		const right = cell.endsWith(':');
		aligns.push(left && right ? 'center' : right ? 'right' : left ? 'left' : null);
	}
	return aligns;
}

/** Parse transcript markdown into blocks. Fenced code wins over everything. */
export function renderMarkdown(src: string): Block[] {
	const lines = src.split(/\r?\n/);
	const blocks: Block[] = [];
	let i = 0;

	const isUl = (line: string) => /^\s*[-*+]\s+/.test(line);
	const isOl = (line: string) => /^\s*\d+[.)]\s+/.test(line);
	const isRule = (line: string) => /^\s*(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/.test(line);
	const openingFence = (line: string) => /^ {0,3}(`{3,}(?!`)|~{3,}(?!~))\s*(.*)$/.exec(line);
	const stripMarker = (line: string, re: RegExp) => line.replace(re, '');
	const isTableStart = (idx: number) => {
		if (idx + 1 >= lines.length) return false;
		const head = lines[idx];
		if (!head.includes('|')) return false;
		const aligns = parseTableSeparator(lines[idx + 1]);
		if (!aligns) return false;
		const headerCells = splitTableCells(head);
		return headerCells.length >= 2 && headerCells.length === aligns.length;
	};

	while (i < lines.length) {
		const line = lines[i];

		if (line.trim() === '') {
			i += 1;
			continue;
		}

		const fence = openingFence(line);
		if (fence) {
			const marker = fence[1];
			const lang = fence[2].split(/\s+/, 1)[0];
			const closingFence = new RegExp(`^ {0,3}${marker[0]}{${marker.length},}\\s*$`);
			const body: string[] = [];
			i += 1;
			while (i < lines.length && !closingFence.test(lines[i])) {
				body.push(lines[i]);
				i += 1;
			}
			i += 1; // closing fence (or EOF)
			blocks.push({ type: 'code', lang, text: body.join('\n') });
			continue;
		}

		const heading = /^(#{1,6})\s+(.*)$/.exec(line);
		if (heading) {
			blocks.push({ type: 'h', level: heading[1].length, spans: inlineSpans(esc(heading[2])) });
			i += 1;
			continue;
		}

		if (isRule(line)) {
			blocks.push({ type: 'hr' });
			i += 1;
			continue;
		}

		if (isTableStart(i)) {
			const headers = splitTableCells(lines[i]).map((cell) => inlineSpans(esc(cell)));
			const alignments = parseTableSeparator(lines[i + 1]) ?? headers.map(() => null);
			i += 2;
			const rows: string[][] = [];
			while (
				i < lines.length &&
				lines[i].trim() !== '' &&
				lines[i].includes('|') &&
				!openingFence(lines[i])
			) {
				const raw = splitTableCells(lines[i]);
				const normalized = headers.map((_, col) => inlineSpans(esc(raw[col] ?? '')));
				rows.push(normalized);
				i += 1;
			}
			blocks.push({ type: 'table', headers, alignments, rows });
			continue;
		}

		if (isUl(line)) {
			const items: string[] = [];
			while (i < lines.length && isUl(lines[i])) {
				items.push(inlineSpans(esc(stripMarker(lines[i], /^\s*[-*+]\s+/))));
				i += 1;
			}
			blocks.push({ type: 'ul', items });
			continue;
		}

		if (isOl(line)) {
			const items: string[] = [];
			while (i < lines.length && isOl(lines[i])) {
				items.push(inlineSpans(esc(stripMarker(lines[i], /^\s*\d+[.)]\s+/))));
				i += 1;
			}
			blocks.push({ type: 'ol', items });
			continue;
		}

		if (/^\s*>\s?/.test(line)) {
			const quoted: string[] = [];
			while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
				quoted.push(inlineSpans(esc(lines[i].replace(/^\s*>\s?/, ''))));
				i += 1;
			}
			blocks.push({ type: 'quote', spans: quoted.join('<br>') });
			continue;
		}

		// paragraph: consecutive plain lines
		// The current line has fallen through every block test. Consume it even
		// if a future block classifier and the lookahead disagree.
		const para = [lines[i++]];
		while (
			i < lines.length &&
			lines[i].trim() !== '' &&
			!openingFence(lines[i]) &&
			!isRule(lines[i]) &&
			!isTableStart(i) &&
			!/^(#{1,6})\s+/.test(lines[i]) &&
			!isUl(lines[i]) &&
			!isOl(lines[i]) &&
			!/^\s*>\s?/.test(lines[i])
		) {
			para.push(lines[i]);
			i += 1;
		}
		blocks.push({ type: 'p', spans: inlineSpans(esc(para.join('\n'))) });
	}
	return blocks;
}
