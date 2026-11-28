import type { ApprovalPolicy, WorkMode } from '#lib/protocol';

export type ModalKind =
	| 'model'
	| 'context'
	| 'stats'
	| 'tasks'
	| 'compat'
	| 'egress'
	| 'memory'
	| 'doctor'
	| 'diagnostics'
	| 'instructions'
	| 'profiles';

export interface BuiltinSlashCommand {
	name: string;
	aliases: string[];
	args: string;
	description: string;
	category: 'Session' | 'Inspect' | 'Security' | 'Config';
	shortcut?: string;
}

export const BUILTIN_COMMANDS: BuiltinSlashCommand[] = [
	{
		name: 'models',
		aliases: ['model'],
		args: '',
		description: 'Switch active or planner model and run tool-calling probe',
		category: 'Config'
	},
	{
		name: 'stats',
		aliases: ['usage', 'cost'],
		args: '',
		description: 'Inspect session tokens, cache hits, cost, timing, and tool usage',
		category: 'Inspect'
	},
	{
		name: 'tasks',
		aliases: ['subagents'],
		args: '',
		description: 'Inspect sub-agent runs, tool traces, and final reports',
		category: 'Inspect'
	},
	{
		name: 'context',
		aliases: ['ctx'],
		args: '',
		description: 'Inspect KV-cache prefix vs uncached tail & selectively trim context',
		category: 'Inspect'
	},
	{
		name: 'compact',
		aliases: ['summarize', 'summary'],
		args: '[focus]',
		description: 'Compact older conversation turns into a summary',
		category: 'Session'
	},
	{
		name: 'prune',
		aliases: [],
		args: '',
		description: 'Prune older tool outputs without rewriting the cached system prefix',
		category: 'Inspect'
	},
	{
		name: 'probe',
		aliases: [],
		args: '',
		description: 'Probe whether the active model returns structured tool calls cleanly',
		category: 'Inspect'
	},
	{
		name: 'plan',
		aliases: [],
		args: '[task | accept [fresh] | off]',
		description: 'Enter Plan mode, accept an active plan, or plan a task',
		category: 'Session',
		shortcut: '⇧Tab'
	},
	{
		name: 'edit',
		aliases: [],
		args: '[task]',
		description: 'Switch to Edit mode or run a task directly in Edit mode',
		category: 'Session'
	},
	{
		name: 'permissions',
		aliases: ['mode', 'approvals'],
		args: '[ask|allow]',
		description: 'Toggle Ask/Allow approval policy or set a specific mode',
		category: 'Security',
		shortcut: '⌃Y'
	},
	{
		name: 'sandbox',
		aliases: [],
		args: '[on|off]',
		description: 'Toggle or set the OS command sandbox',
		category: 'Security'
	},
	{
		name: 'yolo',
		aliases: [],
		args: '[on|off]',
		description: 'Allow all edits and commands without the sandbox (or restore)',
		category: 'Security'
	},
	{
		name: 'egress',
		aliases: ['shield', 'network'],
		args: '',
		description: 'View boundary policy, Secret Shield settings, and live egress ledger',
		category: 'Security'
	},
	{
		name: 'diagnostics',
		aliases: ['diag', 'lsp'],
		args: '',
		description: 'Inspect per-file diagnostics from connected language servers',
		category: 'Inspect'
	},
	{
		name: 'doctor',
		aliases: [],
		args: '',
		description: 'Run environment, storage, binary, and provider health checks',
		category: 'Inspect'
	},
	{
		name: 'instructions',
		aliases: ['agents'],
		args: '',
		description: 'Inspect loaded AGENTS.md and instruction files with token sizes',
		category: 'Inspect'
	},
	{
		name: 'compat',
		aliases: [],
		args: '',
		description: 'Import skills and commands discovered in other agent folders',
		category: 'Config'
	},
	{
		name: 'profiles',
		aliases: ['profile'],
		args: '[id]',
		description: 'Inspect or switch model prompt profile',
		category: 'Config'
	},
	{
		name: 'thinking',
		aliases: ['reasoning'],
		args: '[show|hide]',
		description: 'Show, hide, or toggle model field thoughts in the transcript',
		category: 'Config',
		shortcut: '⌃T'
	},
	{
		name: 'settings',
		aliases: ['config'],
		args: '[section]',
		description: 'Open settings & TOML configuration',
		category: 'Config'
	},
	{
		name: 'reload',
		aliases: [],
		args: '',
		description: 'Reload configuration, providers, skills, hooks, and MCP servers',
		category: 'Config'
	},
	{
		name: 'memory',
		aliases: [],
		args: '',
		description: 'Browse, edit, or delete project and global memory notes',
		category: 'Config'
	},
	{
		name: 'providers',
		aliases: ['setup'],
		args: '',
		description: 'Manage configured model providers, keys, and local servers',
		category: 'Config'
	},
	{
		name: 'new',
		aliases: [],
		args: '',
		description: 'Start a fresh conversation in this workspace',
		category: 'Session'
	},
	{
		name: 'fork',
		aliases: [],
		args: '[title]',
		description: 'Fork the conversation into a clean branch session',
		category: 'Session'
	},
	{
		name: 'worktree',
		aliases: ['wt'],
		args: '[name]',
		description: 'Branch this session into a new git worktree workspace tab',
		category: 'Session'
	},
	{
		name: 'rewind',
		aliases: [],
		args: '',
		description: 'Open conversation & file checkpoint rewind picker',
		category: 'Session',
		shortcut: 'Esc Esc'
	},
	{
		name: 'undo',
		aliases: [],
		args: '',
		description: 'Undo the last workspace edit checkpoint',
		category: 'Session'
	},
	{
		name: 'copy',
		aliases: [],
		args: '[code]',
		description: 'Copy the last assistant reply (or its last fenced code block)',
		category: 'Session'
	},
	{
		name: 'title',
		aliases: [],
		args: '<text>',
		description: 'Rename the active session',
		category: 'Session'
	},
	{
		name: 'theme',
		aliases: [],
		args: '[auto|light|dark]',
		description: 'Switch or cycle the desktop UI theme',
		category: 'Config'
	},
	{
		name: 'help',
		aliases: ['?'],
		args: '',
		description: 'Open Command Palette & shortcuts',
		category: 'Session',
		shortcut: '⌘K'
	}
];

export interface ParsedSlashCommand {
	def: BuiltinSlashCommand;
	args: string;
}

const BY_NAME = new Map<string, BuiltinSlashCommand>();
for (const cmd of BUILTIN_COMMANDS) {
	BY_NAME.set(cmd.name, cmd);
	for (const alias of cmd.aliases) BY_NAME.set(alias, cmd);
}

/**
 * Parse a single-line composer submission into a built-in desktop slash command.
 * Unknown `/commands` (e.g. project skills or MCP prompts) return `null` so they
 * continue straight to the engine as a user turn.
 */
export function parseSlashCommand(raw: string): ParsedSlashCommand | null {
	const trimmed = raw.trim();
	if (!trimmed.startsWith('/') || trimmed.includes('\n')) return null;
	const body = trimmed.slice(1).trim();
	if (!body) return null;
	const space = body.search(/\s/);
	const head = (space < 0 ? body : body.slice(0, space)).toLowerCase();
	const args = space < 0 ? '' : body.slice(space + 1).trim();
	const def = BY_NAME.get(head);
	return def ? { def, args } : null;
}

export interface CommandSessionHost {
	workMode?: WorkMode;
	approvals?: ApprovalPolicy;
	sandboxOff?: boolean;
	lastAssistantText?: string | null;
	lastAssistantCode?: string | null;
	openModels?(): void;
	openSetup(): Promise<unknown>;
	openSettings(
		tab?: 'paths' | 'setup' | 'context' | 'permissions' | 'extensions' | 'network' | 'interface'
	): void;
	refreshContext(): Promise<unknown>;
	refreshStats(): Promise<unknown>;
	compact(focus?: string): Promise<unknown>;
	pruneContext(indices?: number[]): Promise<unknown>;
	probeToolCalling(): Promise<unknown>;
	refreshEgress(): Promise<unknown>;
	runDoctor(): Promise<unknown>;
	refreshLsp(): Promise<unknown>;
	refreshLspDiagnostics(serverId?: string): Promise<unknown>;
	listInstructions(): Promise<unknown>;
	listProfiles(): Promise<unknown>;
	setProfile(id: string): Promise<unknown>;
	newSession(): Promise<unknown>;
	forkSession(openModelPicker?: boolean): Promise<unknown>;
	forkWorktree(name?: string): Promise<unknown>;
	listRewindPoints(): Promise<unknown>;
	undo(): Promise<unknown>;
	setSessionTitle(title: string): Promise<unknown>;
	setWorkMode(mode: WorkMode): Promise<unknown>;
	setApprovals(policy: ApprovalPolicy): Promise<unknown>;
	setSandbox(off: boolean): Promise<unknown>;
	toggleYolo(enable?: boolean): Promise<unknown>;
	acceptPlan(clearContext?: boolean): Promise<unknown>;
	reloadConfig(): Promise<unknown>;
	submit(text: string): Promise<unknown>;
	toggleReasoning(show?: boolean): void;
	notifyCopied(label: string): void;
}

export interface CommandUiHost {
	openModal(modal: ModalKind): void;
	openPalette(): void;
	openRewind(): void;
	setTheme(mode?: string): void;
	copyText?(text: string, label: string): Promise<void> | void;
}

const APPROVAL_POLICIES = new Set<ApprovalPolicy>(['read-only', 'ask', 'auto-edit', 'allow', 'yolo']);

async function writeToClipboard(
	text: string,
	label: string,
	session: CommandSessionHost,
	ui: CommandUiHost
): Promise<void> {
	if (ui.copyText) {
		await ui.copyText(text, label);
		return;
	}
	if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
		try {
			await navigator.clipboard.writeText(text);
			session.notifyCopied(label);
			return;
		} catch {
			// Fall through to status toast if clipboard permission is unavailable.
		}
	}
	session.notifyCopied(label);
}

export async function executeBuiltinCommand(
	parsed: ParsedSlashCommand,
	session: CommandSessionHost,
	ui: CommandUiHost
): Promise<void> {
	switch (parsed.def.name) {
		case 'models':
			ui.openModal('model');
			break;
		case 'stats':
			void session.refreshStats();
			ui.openModal('stats');
			break;
		case 'tasks':
			ui.openModal('tasks');
			break;
		case 'compat':
			ui.openModal('compat');
			break;
		case 'context':
			void session.refreshContext();
			ui.openModal('context');
			break;
		case 'compact':
			await session.compact(parsed.args || undefined);
			break;
		case 'prune':
			await session.pruneContext();
			break;
		case 'probe':
			ui.openModal('model');
			await session.probeToolCalling();
			break;
		case 'plan': {
			const low = parsed.args.toLowerCase();
			if (!low) {
				await session.setWorkMode('plan');
			} else if (low === 'off' || low === 'exit' || low === 'done') {
				await session.setWorkMode('edit');
			} else if (low === 'accept' || low === 'go' || low === 'execute') {
				await session.acceptPlan(false);
			} else if (low === 'accept fresh' || low === 'accept clear') {
				await session.acceptPlan(true);
			} else {
				await session.setWorkMode('plan');
				await session.submit(parsed.args);
			}
			break;
		}
		case 'edit':
			await session.setWorkMode('edit');
			if (parsed.args) await session.submit(parsed.args);
			break;
		case 'permissions': {
			const low = parsed.args.toLowerCase();
			if (!low) {
				const next: ApprovalPolicy = session.approvals === 'allow' ? 'ask' : 'allow';
				await session.setApprovals(next);
			} else if (low === 'plan' || low === 'edit') {
				await session.setWorkMode(low);
			} else if (APPROVAL_POLICIES.has(low as ApprovalPolicy)) {
				await session.setApprovals(low as ApprovalPolicy);
			}
			break;
		}
		case 'sandbox': {
			const low = parsed.args.toLowerCase();
			if (low === 'on') await session.setSandbox(false);
			else if (low === 'off') await session.setSandbox(true);
			else await session.setSandbox(!session.sandboxOff);
			break;
		}
		case 'yolo': {
			const low = parsed.args.toLowerCase();
			if (low === 'on') await session.toggleYolo(true);
			else if (low === 'off') await session.toggleYolo(false);
			else await session.toggleYolo();
			break;
		}
		case 'egress':
			void session.refreshEgress();
			ui.openModal('egress');
			break;
		case 'diagnostics':
			void session.refreshLsp();
			void session.refreshLspDiagnostics();
			ui.openModal('diagnostics');
			break;
		case 'doctor':
			void session.runDoctor();
			ui.openModal('doctor');
			break;
		case 'instructions':
			void session.listInstructions();
			ui.openModal('instructions');
			break;
		case 'profiles':
			if (parsed.args) {
				await session.setProfile(parsed.args);
			}
			void session.listProfiles();
			ui.openModal('profiles');
			break;
		case 'thinking': {
			const low = parsed.args.toLowerCase();
			if (low === 'show' || low === 'on' || low === 'expanded') session.toggleReasoning(true);
			else if (low === 'hide' || low === 'off' || low === 'hidden') session.toggleReasoning(false);
			else session.toggleReasoning();
			break;
		}
		case 'settings':
			if (
				parsed.args === 'paths' ||
				parsed.args === 'setup' ||
				parsed.args === 'context' ||
				parsed.args === 'permissions' ||
				parsed.args === 'extensions' ||
				parsed.args === 'network' ||
				parsed.args === 'interface'
			) {
				session.openSettings(parsed.args);
			} else {
				session.openSettings();
			}
			break;
		case 'reload':
			await session.reloadConfig();
			break;
		case 'memory':
			ui.openModal('memory');
			break;
		case 'providers':
			await session.openSetup();
			break;
		case 'new':
			await session.newSession();
			break;
		case 'fork':
			await session.forkSession(false);
			if (parsed.args) await session.setSessionTitle(parsed.args);
			break;
		case 'worktree':
			await session.forkWorktree(parsed.args || undefined);
			break;
		case 'rewind':
			void session.listRewindPoints();
			ui.openRewind();
			break;
		case 'undo':
			await session.undo();
			break;
		case 'copy': {
			const wantsCode = parsed.args.toLowerCase() === 'code';
			const text = wantsCode ? session.lastAssistantCode : session.lastAssistantText;
			if (!text) {
				session.notifyCopied(wantsCode ? 'no code block in last reply' : 'nothing to copy yet');
				break;
			}
			const label = wantsCode
				? `copied code (${text.length.toLocaleString()} chars)`
				: `copied ${text.length.toLocaleString()} chars`;
			await writeToClipboard(text, label, session, ui);
			break;
		}
		case 'title':
			if (parsed.args) await session.setSessionTitle(parsed.args);
			break;
		case 'theme':
			ui.setTheme(parsed.args || undefined);
			break;
		case 'help':
			ui.openPalette();
			break;
	}
}
