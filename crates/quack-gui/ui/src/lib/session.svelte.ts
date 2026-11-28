import type {
	ApprovalRequest,
	CommandInfo,
	CompatFolder,
	CompatKind,
	ContextItem,
	ContextSegment,
	DetectedServer,
	DoctorCheck,
	EgressEntry,
	EgressStats,
	HookConnectionDraft,
	HookSetupInfo,
	InstructionFile,
	LspDiagnosticItem,
	LspServerInfo,
	McpSecretValue,
	McpServerInfo,
	MemoryNote,
	Op,
	ProfileInfo,
	ProviderConnection,
	ProviderHttpVersion,
	ServiceInfo,
	ProviderModels,
	Question,
	ReplayItem,
	RewindPoint,
	SessionSummary,
	SkillInfo,
	StatsReport,
	ToolProbeReport,
	WriteScope
} from '#lib/protocol';
import type {
	AppInfo,
	ClientEvent,
	ClientOp,
	Transport,
	WorkspaceSymbol
} from '#lib/transport/types';
import type { HookRunEntry } from './extensions';
import { parsePlanSteps } from './jobs';
import { recordModelSpeed } from './modelStats';
import { formatTomlStringArray, parseTomlString, type SettingsSectionId } from './settings';
import { extractLastCodeBlock, formatTurnSummary } from './stats';

/**
 * One tab's view of one engine (docs/plan/15-desktop-client.md#the-ui): a reducer from
 * protocol `Event`s to transcript items and header facts, plus the `Op` senders the UI
 * acts through. All engine traffic goes through the `Transport`; nothing here talks to
 * Tauri directly.
 */

export type Item =
	| { kind: 'user'; id: number; text: string; files: string[]; images: string[] }
	| { kind: 'assistant'; id: number; text: string; streaming: boolean }
	| { kind: 'reasoning'; id: number; text: string; streaming: boolean }
	| {
			kind: 'tool';
			id: number;
			callId: string;
			name: string;
			summary: string;
			ok: boolean | null;
			output: string;
			detail: string | null;
			open: boolean;
			/** Files the call's opening summary named; the end summary may reword it. */
			subjects: string[];
			startedAt?: number;
			durationMs?: number;
	  }
	| { kind: 'system'; id: number; tone: 'notice' | 'warning' | 'error'; text: string }
	| { kind: 'compacted'; id: number }
	| { kind: 'pruned'; id: number; removedTokens: number; items: string[] }
	| { kind: 'turn_summary'; id: number; text: string };

export interface AgentStep {
	kind: 'tool' | 'text';
	callId?: string;
	summary: string;
	ok?: boolean | null;
	result?: string;
}

export interface AgentRun {
	id: string;
	callId: string;
	agent: string;
	description: string;
	model: string;
	/** The sub-agent's last assistant text, for the pinned card. */
	text: string;
	toolCalls: number;
	ok: boolean | null;
	summary: string;
	startedAt: number;
	durationMs: number | null;
	steps: AgentStep[];
}

export type ShowReasoningMode = 'hidden' | 'collapsed' | 'expanded';

export interface CreatedWorktree {
	path: string;
	branch: string;
	sessionId: string;
}

export interface ContextState {
	used: number;
	budget: number | null;
	window: number | null;
	threshold: number | null;
}

export interface SpeedState {
	ttftMs: number;
	tokensPerSec: number | null;
}

/** One file the session has written into, for the specimen case. */
export interface EditedFile {
	path: string;
	adds: number;
	dels: number;
	/** Write and edit calls that touched it. */
	ops: number;
	/** The latest diff, for the expanded view. */
	diff: string | null;
}

export type WorkMode = 'plan' | 'edit';
export type ApprovalPolicy = 'read-only' | 'ask' | 'auto-edit' | 'allow' | 'yolo';
export type JobIssue = { kind: 'error' | 'warning' | 'aborted'; message: string };

/** What the agent may do; independent of the approval policy. */
export const WORK_MODES: { id: WorkMode; label: string; about: string }[] = [
	{ id: 'edit', label: 'Edit', about: 'Edit files and run commands, within approvals' },
	{ id: 'plan', label: 'Plan', about: 'Read and search only; propose a plan for review' }
];

/** What runs without asking; independent of the work mode. Ask and Allow are the
 * offered choices; the rest are legacy policies that stay reachable for existing
 * configurations and show only while active. */
export const APPROVALS: {
	id: ApprovalPolicy;
	label: string;
	about: string;
	legacy?: boolean;
}[] = [
	{ id: 'ask', label: 'Ask', about: 'Ask before unapproved edits and commands' },
	{
		id: 'allow',
		label: 'Allow',
		about: 'Run without asking, inside the sandbox; Plan still only reads'
	},
	{
		id: 'yolo',
		label: 'Yolo',
		about: 'Run without asking and without the sandbox',
		legacy: true
	},
	{
		id: 'auto-edit',
		label: 'Auto-edit',
		about: 'Edit without asking; ask before commands (legacy)',
		legacy: true
	},
	{
		id: 'read-only',
		label: 'Read-only',
		about: 'Look around; change nothing (legacy)',
		legacy: true
	}
];

let itemSeq = 0;
const nextId = () => ++itemSeq;

/** File paths named by a unified diff's `+++`/`---` headers. */
/** A unified diff split into per-file sections, each with its own change counts.
 * Header pairs are read together so `--- a/x` + `+++ /dev/null` and the reverse
 * still name the file that changed. */
function diffSections(
	detail: string
): { path: string; adds: number; dels: number }[] {
	const sections: { path: string; adds: number; dels: number }[] = [];
	let current: { path: string; adds: number; dels: number } | null = null;
	const lines = detail.split('\n');
	for (let i = 0; i < lines.length; i++) {
		const line = lines[i];
		const plus = /^\+\+\+ (?:b\/)?(.+)$/.exec(line);
		if (plus) {
			if (plus[1] !== '/dev/null') {
				current = { path: plus[1], adds: 0, dels: 0 };
				sections.push(current);
			} else current = null;
			continue;
		}
		const minus = /^--- (?:a\/)?(.+)$/.exec(line);
		if (minus) {
			const next = /^\+\+\+ (?:b\/)?(.+)$/.exec(lines[i + 1] ?? '');
			const path =
				next && next[1] !== '/dev/null'
					? next[1]
					: minus[1] !== '/dev/null'
						? minus[1]
						: null;
			if (path) {
				current = { path, adds: 0, dels: 0 };
				sections.push(current);
			} else current = null;
			if (next) i++;
			continue;
		}
		if (current) {
			if (line.startsWith('+')) current.adds += 1;
			else if (line.startsWith('-')) current.dels += 1;
		}
	}
	return sections;
}

/** The files an `edit src/x.rs` / `write docs.md` opening summary names. */
function summarySubjects(summary: string): string[] {
	const named = /^(?:edit|write|patch) (.+)$/.exec(summary.trim());
	return named && !named[1].endsWith(' files') ? [named[1]] : [];
}

export interface UpdateNoticeState {
	current: string;
	latest: string | null;
	updateAvailable: boolean;
	url: string | null;
	error: string | null;
	source: 'auto' | 'manual';
	checkedAt: number;
}

function readUpdatesUrl(info: AppInfo | null): string | null {
	const row = info?.settings.find((r) => r.key === 'updates.url');
	if (!row) return null;
	const parsed = parseTomlString(row.value).trim();
	return parsed || null;
}

export function isHttpUrl(url: string | null | undefined): url is string {
	return Boolean(url && /^https?:\/\//i.test(url));
}

export class Session {
	tab = $state(0);
	/** Real filesystem folder used to open/reopen this tab (never `~`-collapsed). */
	cwd = $state('');
	info = $state<AppInfo | null>(null);
	title = $state('');
	draft = $state('');
	items = $state<Item[]>([]);
	streaming = $state(false);
	turnPending = $state(false);
	speed = $state<SpeedState | null>(null);
	/** Session-wide prompt cache hit percentage (`cached / prompt`, 0..=100). */
	cacheHitPercent = $state<number | null>(null);
	lastUsage = $state<{ prompt: number; completion: number; cached: number | null } | null>(null);
	approval = $state<{ callId: string; request: ApprovalRequest; always: string[] } | null>(null);
	questions = $state<{ callId: string; questions: Question[] } | null>(null);
	providers = $state<ProviderModels[]>([]);
	currentModel = $state<string | null>(null);
	/** Thinking level in effect for the current model, when it declares any. */
	reasoningEffort = $state<string | null>(null);
	/** Selectable thinking levels of the current model, in picker order. */
	reasoningEfforts = $state<string[]>([]);
	/** Open after a model switch lands: that switch asked for a level. */
	thinkingOpen = $state(false);
	/** The model a pending switch expects, so the picker opens only for it. */
	#pickThinkingFor = $state<string | null>(null);
	workMode = $state<WorkMode>('edit');
	approvals = $state<ApprovalPolicy>('ask');
	/** A subscription sign-in in flight: the service and the browser address. */
	signingIn = $state<{ id: string; url: string | null } | null>(null);
	signInError = $state<{ id: string; message: string } | null>(null);
	sandboxOff = $state(false);
	sandboxAvailable = $state(true);
	context = $state<ContextState | null>(null);
	contextReport = $state<{
		model: string;
		strategy?: string;
		window?: number;
		budget?: number;
		threshold?: number;
		used?: number;
		segments: ContextSegment[];
		tail_items?: ContextItem[];
		note: string | null;
	} | null>(null);
	plan = $state('');
	/** True after a planning turn finishes with a plan ready to review and carry out. */
	planReviewReady = $state(false);
	agents = $state<AgentRun[]>([]);
	sessions = $state<SessionSummary[]>([]);
	resumed = $state(false);
	starting = $state(true);
	startupDetail = $state<string | null>(null);
	closed = $state(false);
	closedReason = $state<string | null>(null);
	sessionId = $state<string | null>(null);
	switching = $state(false);
	sending = $state(false);
	actionError = $state<string | null>(null);
	issue = $state<JobIssue | null>(null);
	trust = $state<{ path: string; summary: string; changed: boolean } | null>(null);
	trustSaving = $state(false);
	setupOpen = $state(false);
	setupWorking = $state(false);
	setupNotice = $state('');
	providerConnections = $state.raw<ProviderConnection[] | null>(null);
	providerConnectionSaving = $state(false);
	providerConnectionNotice = $state('');
	providerConnectionError = $state('');
	services = $state<ServiceInfo[]>([]);
	detectedServers = $state<DetectedServer[] | null>(null);
	detecting = $state(false);
	/** Skills the engine loaded for this project; arrives at startup. */
	skills = $state<SkillInfo[]>([]);
	/** Skills activated into this session so far (via `skill` tool or `/<skill>`). */
	loadedSkills = $state<string[]>([]);
	/** Custom slash commands loaded from command folders. */
	commands = $state<CommandInfo[]>([]);
	/** MCP prompt shortcuts (`/server:prompt`). */
	mcpPrompts = $state<CommandInfo[]>([]);
	mcpServers = $state<McpServerInfo[]>([]);
	lspServers = $state<LspServerInfo[]>([]);
	diagnostics = $state<{ errors: number; warnings: number }>({ errors: 0, warnings: 0 });
	/** Turn paused at `agent.max_steps`; awaiting `Op::ContinueTurn`. */
	stepLimit = $state<{ turn: number; limit: number } | null>(null);
	/** Turn-level rewind points fetched from the engine. */
	rewindPoints = $state<RewindPoint[] | null>(null);
	rewindLoading = $state(false);
	rewindConflict = $state<{ back: number; conversation: boolean; files: boolean; conflicts: string[] } | null>(null);
	forking = $state(false);
	/** Set when "Branch & try another model" asked to open the model picker after fork lands. */
	modelPickerAfterFork = $state(false);
	settingSaving = $state(false);
	settingsOpen = $state(false);
	settingsTab = $state<SettingsSectionId>('paths');
	settingFeedback = $state<{ key: string; value: string; path: string; note?: string } | null>(
		null
	);
	settingError = $state<string | null>(null);
	profiles = $state<{ active: string; forced: boolean; profiles: ProfileInfo[] } | null>(null);
	egressOpen = $state(false);
	egressEntries = $state<EgressEntry[]>([]);
	egressStats = $state<EgressStats | null>(null);
	egressLoading = $state(false);
	doctorChecks = $state<DoctorCheck[] | null>(null);
	doctorLoading = $state(false);
	instructions = $state<InstructionFile[] | null>(null);
	instructionsLoading = $state(false);
	lspDiagnostics = $state<LspDiagnosticItem[]>([]);
	lspDiagnosticsLoading = $state(false);
	toolProbe = $state<ToolProbeReport | null>(null);
	toolProbing = $state(false);
	rewindTriggerNonce = $state(0);
	workspaceFiles = $state<string[] | null>(null);
	loadingFiles = $state(false);
	/** The engine's `/stats` report, fetched after each turn. */
	stats = $state<StatsReport | null>(null);
	memoryNotes = $state<MemoryNote[]>([]);
	memoryLoaded = $state(false);
	memoryIndexFill = $state(0);
	memorySaving = $state(false);
	memoryError = $state<string | null>(null);
	hookRuns = $state<HookRunEntry[]>([]);
	hookPayloadChoice = $state<{ id: string; path: string } | null>(null);
	hookSaving = $state(false);
	hookFeedback = $state<string | null>(null);
	hookError = $state<string | null>(null);
	hookSetup = $state<HookSetupInfo | null>(null);
	hookSetupLoading = $state(false);
	hookSetupSaving = $state(false);
	hookSetupChecking = $state(false);
	hookSetupPendingRequest = $state<number | null>(null);
	hookSetupStatus = $state<{ kind: 'ok' | 'fail' | 'notice'; text: string } | null>(null);
	hookSetupError = $state<string | null>(null);
	updateChecking = $state(false);
	updateState = $state<UpdateNoticeState | null>(null);
	updateDismissed = $state(false);
	mcpSaving = $state(false);
	mcpFeedback = $state<string | null>(null);
	mcpError = $state<string | null>(null);
	mcpSigningIn = $state<{ id: string; url: string | null } | null>(null);
	inputHistory = $state<string[]>([]);
	/** Timestamp (`Date.now()`) when the active turn started, for live duration timers. */
	turnStartedAt = $state<number | null>(null);
	/** Non-null while an engine turn is queued waiting on startup or another subsystem. */
	turnQueued = $state<string | null>(null);
	/** How reasoning (`field thoughts`) is displayed in the transcript. */
	showReasoning = $state<ShowReasoningMode>('collapsed');
	/** Other-agent skills/commands folders offered for import (`/compat`). */
	compatFolders = $state<CompatFolder[]>([]);
	compatImporting = $state<string | null>(null);
	/** Git worktree branching in flight (`Op::ForkWorktree`). */
	forkingWorktree = $state(false);
	/** Newly created worktree awaiting workspace tab open in the shell. */
	pendingWorktree = $state<CreatedWorktree | null>(null);
	/** Transient clipboard confirmation toast (`copied 412 chars`). */
	copyToast = $state<string | null>(null);

	get canSubmit() {
		return (
			!this.closed &&
			!this.starting &&
			!this.switching &&
			!this.sending &&
			!this.setupWorking &&
			!this.streaming &&
			!this.turnPending &&
			!this.approval &&
			!this.questions &&
			!this.stepLimit &&
			!this.trust &&
			!!this.currentModel
		);
	}

	get lastAssistantText(): string | null {
		for (let i = this.items.length - 1; i >= 0; i--) {
			const item = this.items[i];
			if (item.kind === 'assistant' && item.text.trim()) return item.text;
		}
		return null;
	}

	get lastAssistantCode(): string | null {
		const text = this.lastAssistantText;
		return text ? extractLastCodeBlock(text) : null;
	}

	#transport: Transport;
	#progressSinceWarning = false;
	#turnWorkMode: WorkMode | null = null;
	#turnCompacting = false;
	#turnPlanUpdated = false;
	#turnToolCount = 0;
	#planStaleForReview = false;
	#pendingForkOpenPicker = false;
	#pendingSettingSaves = 0;
	#reloadAfterSettingSaved = false;
	#nextHookSetupRequest = 1;
	#activeHookInspectRequest: number | null = null;
	#activeHookSaveRequest: number | null = null;
	#activeHookCheckRequest: number | null = null;
	#lastRewindAttempt: { back: number; conversation: boolean; files: boolean } | null = null;
	#modeBeforeYolo: ApprovalPolicy | null = null;
	#copyToastTimer: ReturnType<typeof setTimeout> | null = null;

	constructor(transport: Transport, tab: number, info: AppInfo, cwd?: string) {
		this.#transport = transport;
		this.tab = tab;
		this.info = info;
		this.cwd = cwd || info.cwd;
		this.currentModel = info.model;
		this.approvals = info.permission_mode as ApprovalPolicy;
		this.workMode = info.work_mode === 'plan' ? 'plan' : 'edit';
		this.sandboxOff = info.sandbox.mode === 'off';
		this.sandboxAvailable = info.sandbox.os_supported;
		this.showReasoning = info.ui.show_reasoning ?? 'collapsed';
		this.inputHistory = [...(info.history ?? [])];
	}

	onInfo(info: AppInfo) {
		const prevShowReasoning = this.info?.ui.show_reasoning;
		this.info = info;
		this.sandboxOff = info.sandbox.mode === 'off';
		this.sandboxAvailable = info.sandbox.os_supported;
		if (info.ui.show_reasoning && info.ui.show_reasoning !== prevShowReasoning) {
			this.showReasoning = info.ui.show_reasoning;
		}
		if (info.history) this.inputHistory = [...info.history];
		if (this.updateState?.source === 'auto' && !info.egress.updates_check) {
			this.updateState = null;
			this.updateDismissed = false;
		} else if (this.updateState && !this.updateState.url) {
			const url = readUpdatesUrl(info);
			if (url) this.updateState = { ...this.updateState, url };
		}
	}

	/** Feed one protocol event; the only place transcript state is written. */
	onEvent(ev: ClientEvent) {
		switch (ev.event) {
			case 'session_configured': {
				const wasForking = this.forking;
				if (this.sessionId !== null && this.sessionId !== ev.session.id && !wasForking) {
					this.#resetConversation();
				}
				this.forking = false;
				this.sessionId = ev.session.id;
				this.switching = false;
				this.currentModel = ev.session.model ?? null;
				this.reasoningEffort = ev.session.reasoning_effort ?? null;
				this.reasoningEfforts = ev.session.reasoning_efforts ?? [];
				if (this.currentModel) {
					this.setupWorking = false;
					this.setupOpen = false;
				}
				if (wasForking) {
					void this.listSessions();
					if (this.#pendingForkOpenPicker) {
						this.#pendingForkOpenPicker = false;
						this.modelPickerAfterFork = true;
					}
				}
				// Switching to a model that declares thinking levels asks for one: the level
				// changes both how the model works and what it costs.
				if (
					this.#pickThinkingFor !== null &&
					this.#pickThinkingFor === this.currentModel &&
					this.reasoningEfforts.length > 0
				) {
					this.thinkingOpen = true;
				}
				this.#pickThinkingFor = null;
				break;
			}
			case 'startup_progress':
				if (ev.state.state === 'running') {
					this.startupDetail = ev.state.detail || ev.subsystem;
				} else if (ev.state.state === 'failed') {
					this.startupDetail = `${ev.subsystem} failed`;
					this.issue = { kind: 'error', message: `${ev.subsystem}: ${ev.state.error}` };
				} else if (ev.state.state === 'needs_attention' && this.issue?.kind !== 'error') {
					this.issue = {
						kind: 'warning',
						message: ev.state.detail || `${ev.subsystem} needs attention`
					};
				}
				break;
			case 'startup_complete':
				this.starting = false;
				this.startupDetail = null;
				this.trustSaving = false;
				if (this.settingsOpen && this.settingsTab === 'extensions') void this.refreshMcp();
				if (!this.currentModel) void this.openSetup();
				break;
			case 'config_reloaded':
				this.trust = null;
				this.starting = true;
				this.startupDetail = null;
				this.issue = null;
				void this.listMemory();
				if (this.setupOpen) void this.#send({ op: 'list_provider_connections' });
				break;
			case 'project_trust':
				this.trust = { path: ev.path, summary: ev.summary, changed: ev.changed };
				break;
			case 'session_resumed':
				this.#resetConversation();
				this.sessionId = ev.session.id;
				this.switching = false;
				this.resumed = true;
				for (const item of ev.items) this.#pushReplay(item);
				break;
			case 'session_resume_failed':
				this.switching = false;
				this.actionError = ev.reason;
				this.items.push({
					kind: 'system',
					id: nextId(),
					tone: 'warning',
					text: `Could not resume session: ${ev.reason}`
				});
				break;
			case 'compat_folders':
				this.compatFolders = ev.folders;
				this.compatImporting = null;
				break;
			case 'worktree_created':
				this.forkingWorktree = false;
				this.pendingWorktree = {
					path: ev.path,
					branch: ev.branch,
					sessionId: ev.session_id
				};
				this.items.push({
					kind: 'system',
					id: nextId(),
					tone: 'notice',
					text: `Created worktree ${ev.branch} at ${ev.path}`
				});
				break;
			case 'session_title':
				this.title = ev.title ?? '';
				// Keep the open job's row in the saved list in step without a new listing.
				if (ev.title)
					this.sessions = this.sessions.map((s) =>
						s.current ? { ...s, title: ev.title ?? s.title } : s
					);
				break;
			case 'assistant_delta':
				this.#progressSinceWarning = true;
				this.#appendStream('assistant', ev.text);
				break;
			case 'assistant_rewrite': {
				const open = this.#openStreaming('assistant');
				if (open && open.kind === 'assistant') open.text = ev.text;
				break;
			}
			case 'reasoning_delta':
				this.#appendStream('reasoning', ev.text);
				break;
			case 'tool_call_begin':
				this.#progressSinceWarning = true;
				this.#turnToolCount += 1;
				this.#sealStreams();
				this.items.push({
					kind: 'tool',
					id: nextId(),
					callId: ev.call.call_id,
					name: ev.call.name,
					summary: ev.call.summary,
					ok: null,
					output: '',
					detail: null,
					open: false,
					subjects: summarySubjects(ev.call.summary),
					startedAt: Date.now()
				});
				break;
			case 'tool_call_output_delta': {
				const tool = this.items.findLast((i) => i.kind === 'tool' && i.callId === ev.call_id) as
					Extract<Item, { kind: 'tool' }> | undefined;
				if (tool) tool.output += ev.chunk;
				break;
			}
			case 'tool_call_end': {
				const tool = this.items.findLast((i) => i.kind === 'tool' && i.callId === ev.call_id) as
					Extract<Item, { kind: 'tool' }> | undefined;
				if (tool) {
					tool.ok = ev.result.ok;
					tool.summary = ev.result.summary || tool.summary;
					tool.detail = ev.result.detail ?? null;
					if (tool.startedAt !== undefined) {
						tool.durationMs = Math.max(0, Date.now() - tool.startedAt);
					}
				}
				break;
			}
			case 'approval_request':
				this.approval = { callId: ev.call_id, request: ev.request, always: ev.always ?? [] };
				break;
			case 'questions':
				this.questions = { callId: ev.call_id, questions: ev.questions };
				break;
			case 'turn_queued':
				this.turnQueued = ev.waiting_for;
				break;
			case 'turn_started':
				this.turnPending = false;
				this.turnQueued = null;
				this.turnStartedAt = Date.now();
				this.#turnToolCount = 0;
				this.streaming = true;
				this.issue = null;
				this.actionError = null;
				this.#progressSinceWarning = false;
				this.planReviewReady = false;
				this.#turnWorkMode = this.workMode;
				this.#turnCompacting = false;
				this.#turnPlanUpdated = false;
				break;
			case 'compacting':
				if (ev.reason === '/compact') this.#turnCompacting = true;
				break;
			case 'turn_complete': {
				const durationMs =
					this.turnStartedAt !== null ? Math.max(0, Date.now() - this.turnStartedAt) : null;
				const toolsCount = this.#turnToolCount;
				this.turnPending = false;
				this.turnQueued = null;
				this.turnStartedAt = null;
				this.#turnToolCount = 0;
				this.streaming = false;
				this.#sealStreams();
				this.approval = null;
				this.questions = null;
				this.stepLimit = null;
				this.workspaceFiles = null;
				const startedMode = this.#turnWorkMode ?? this.workMode;
				const compactOnly = this.#turnCompacting;
				const planUpdated = this.#turnPlanUpdated;
				this.#turnWorkMode = null;
				this.#turnCompacting = false;
				this.#turnPlanUpdated = false;
				if (startedMode === 'edit' && !compactOnly) {
					this.#planStaleForReview = true;
				}
				const steps = parsePlanSteps(this.plan);
				const hasUnfinished = steps.some((step) => step.state !== 'x');
				this.planReviewReady =
					this.workMode === 'plan' &&
					startedMode === 'plan' &&
					!compactOnly &&
					(steps.length > 0 ? hasUnfinished && !this.#planStaleForReview : !planUpdated);
				if (this.issue?.kind === 'warning' && this.#progressSinceWarning) this.issue = null;
				this.lastUsage = {
					prompt: ev.usage.prompt_tokens,
					completion: ev.usage.completion_tokens,
					cached: ev.usage.cached_prompt_tokens ?? null
				};
				if (!compactOnly) {
					const summaryText = formatTurnSummary({
						tools: toolsCount,
						durationMs,
						usage: ev.usage
					});
					if (summaryText) {
						this.items.push({ kind: 'turn_summary', id: nextId(), text: summaryText });
					}
				}
				// Usage and context re-read after every turn.
				void this.#send({ op: 'get_stats' });
				void this.refreshContext();
				void this.listMemory();
				break;
			}
			case 'step_limit_reached':
				this.turnPending = false;
				this.turnQueued = null;
				this.streaming = false;
				this.#sealStreams();
				this.approval = null;
				this.questions = null;
				this.stepLimit = { turn: ev.turn, limit: ev.limit };
				break;
			case 'turn_aborted':
				this.turnPending = false;
				this.turnQueued = null;
				this.turnStartedAt = null;
				this.#turnToolCount = 0;
				this.streaming = false;
				this.#sealStreams();
				this.approval = null;
				this.questions = null;
				this.stepLimit = null;
				this.planReviewReady = false;
				this.#turnWorkMode = null;
				this.#turnCompacting = false;
				this.#turnPlanUpdated = false;
				if (this.issue?.kind !== 'error') this.issue = { kind: 'aborted', message: ev.reason };
				this.items.push({
					kind: 'system',
					id: nextId(),
					tone: 'warning',
					text: `Interrupted: ${ev.reason}`
				});
				break;
			case 'speed':
				this.speed = { ttftMs: ev.ttft_ms, tokensPerSec: ev.tokens_per_sec ?? null };
				if (this.currentModel) {
					recordModelSpeed(this.currentModel, ev.ttft_ms, ev.tokens_per_sec ?? null);
				}
				break;
			case 'context_update':
				this.context = {
					used: ev.used,
					budget: ev.budget ?? null,
					window: ev.window ?? null,
					threshold: ev.threshold ?? null
				};
				if (ev.cache_hit_percent !== undefined) {
					this.cacheHitPercent = ev.cache_hit_percent;
				}
				break;
			case 'context_report':
				this.contextReport = {
					model: ev.report.model,
					strategy: ev.report.strategy,
					window: ev.report.window,
					budget: ev.report.budget,
					threshold: ev.report.threshold,
					used: ev.report.used,
					segments: ev.report.segments,
					tail_items: ev.report.tail_items,
					note: ev.report.note ?? null
				};
				break;
			case 'plan': {
				this.plan = ev.checklist;
				const steps = parsePlanSteps(ev.checklist);
				const hasUnfinished = steps.some((step) => step.state !== 'x');
				if (this.streaming) this.#turnPlanUpdated = true;
				const activeMode = this.#turnWorkMode ?? this.workMode;
				if (activeMode === 'plan' && hasUnfinished) {
					this.#planStaleForReview = false;
				}
				if (!hasUnfinished) {
					this.planReviewReady = false;
				}
				break;
			}
			case 'mode_changed':
				// Authoritative for both controls; no need to remember a previous mode.
				this.workMode = ev.work_mode;
				this.approvals = ev.approvals;
				if (ev.work_mode !== 'plan') this.planReviewReady = false;
				break;
			case 'permission_mode':
				// Legacy single-control notification: `plan` named the work mode.
				if (ev.mode === 'plan') this.workMode = 'plan';
				else {
					this.workMode = 'edit';
					this.approvals = ev.mode as ApprovalPolicy;
					this.planReviewReady = false;
				}
				break;
			case 'sign_in_url':
				if (ev.id.startsWith('mcp:')) {
					const mcpId = ev.id.slice(4);
					if (this.mcpSigningIn?.id === mcpId) {
						this.mcpSigningIn = { id: mcpId, url: ev.url };
						void this.#transport.openUrl(ev.url);
					}
				} else if (this.signingIn?.id === ev.id) {
					this.signingIn = { id: ev.id, url: ev.url };
					void this.#transport.openUrl(ev.url);
				}
				break;
			case 'sign_in_result':
				if (ev.id.startsWith('mcp:')) {
					const mcpId = ev.id.slice(4);
					if (this.mcpSigningIn?.id !== mcpId) break;
					this.mcpSigningIn = null;
					if (ev.error) {
						this.mcpError = `Sign-in failed (${mcpId}): ${ev.error}`;
					} else {
						this.mcpError = null;
						this.mcpFeedback = `Signed in to MCP server ${mcpId}.`;
						void this.refreshMcp();
					}
					break;
				}
				if (this.signingIn?.id !== ev.id) break;
				this.signingIn = null;
				if (ev.error) {
					this.signInError = { id: ev.id, message: ev.error };
					this.items.push({
						kind: 'system',
					id: nextId(),
					tone: 'warning',
					text: `Sign-in failed: ${ev.error}`
					});
				} else {
					this.signInError = null;
					this.setupNotice = `Signed in to ${ev.id}. Choose a model to continue.`;
					void this.#send({ op: 'list_services' });
					void this.#send({ op: 'list_models' });
				}
				break;
			case 'sandbox':
				this.sandboxOff = ev.off;
				break;
			case 'model_catalog':
				// Key/URL setup returns only that provider; retain the other entries.
				this.providers = [
					...this.providers.filter((p) => !ev.providers.some((next) => next.id === p.id)),
					...ev.providers
				];
				this.setupWorking = false;
				break;
			case 'services':
				this.services = ev.services;
				break;
			case 'servers_detected':
				this.detectedServers = ev.servers;
				this.detecting = false;
				break;
			case 'skills':
				this.skills = ev.skills;
				break;
			case 'loaded_skills':
				this.loadedSkills = ev.skills;
				break;
			case 'commands':
				this.commands = ev.commands;
				break;
			case 'mcp_prompts':
				this.mcpPrompts = ev.prompts;
				break;
			case 'mcp_servers':
				this.mcpServers = ev.servers;
				break;
			case 'mcp_changed':
				this.mcpFeedback = `${ev.id}: ${ev.message}`;
				void this.refreshMcp();
				break;
			case 'lsp_servers':
				this.lspServers = ev.servers;
				break;
			case 'diagnostics':
				this.diagnostics = { errors: ev.errors, warnings: ev.warnings };
				break;
			case 'lsp_diagnostics':
				this.lspDiagnosticsLoading = false;
				this.lspDiagnostics = ev.items;
				break;
			case 'doctor_report':
				this.doctorLoading = false;
				this.doctorChecks = ev.checks;
				break;
			case 'instructions':
				this.instructionsLoading = false;
				this.instructions = ev.files;
				break;
			case 'egress_ledger':
				this.egressLoading = false;
				this.egressEntries = ev.entries;
				this.egressStats = ev.stats;
				break;
			case 'egress_recorded':
				if (!this.egressEntries.some((e) => e.seq === ev.entry.seq)) {
					this.egressEntries = [...this.egressEntries, ev.entry];
					const prev = this.egressStats ?? {
						total_requests: 0,
						total_bytes_sent: 0,
						total_bytes_received: 0,
						local_requests: 0,
						remote_requests: 0,
						blocked_count: 0,
						redacted_count: 0
					};
					this.egressStats = {
						total_requests: prev.total_requests + 1,
						total_bytes_sent: prev.total_bytes_sent + ev.entry.bytes_sent,
						total_bytes_received: prev.total_bytes_received + ev.entry.bytes_received,
						local_requests: prev.local_requests + (ev.entry.local ? 1 : 0),
						remote_requests: prev.remote_requests + (ev.entry.local ? 0 : 1),
						blocked_count: prev.blocked_count + (ev.entry.blocked_reason ? 1 : 0),
						redacted_count: prev.redacted_count + ev.entry.redactions
					};
				}
				break;
			case 'tool_probe_result':
				this.toolProbing = false;
				this.toolProbe = ev.report;
				break;
			case 'context_pruned':
				this.#sealStreams();
				this.items.push({
					kind: 'pruned',
					id: nextId(),
					removedTokens: ev.report.removed_tokens,
					items: ev.report.items
				});
				void this.refreshContext();
				break;
			case 'setting_saved': {
				this.#pendingSettingSaves = Math.max(0, this.#pendingSettingSaves - 1);
				this.settingSaving = this.#pendingSettingSaves > 0;
				this.settingError = null;
				this.settingFeedback = {
					key: ev.key,
					value: ev.value,
					path: ev.path,
					...(ev.note ? { note: ev.note } : {})
				};
				if (this.info) {
					const raw = ev.value.trim();
					const unquoted =
						raw === 'null' || raw === '""' ? null : raw.replace(/^"(.*)"$/, '$1') || null;
					const nextSettings = this.info.settings.some((r) => r.key === ev.key)
						? this.info.settings.map((r) =>
								r.key === ev.key
									? { ...r, value: raw === 'null' ? '""' : ev.value, origin: `saved: ${ev.path}` }
									: r
							)
						: this.info.settings;
					this.info = {
						...this.info,
						...(ev.key === 'model.default'
							? { default_model: unquoted, model: unquoted ?? this.info.model }
							: {}),
						...(ev.key === 'model.small' ? { small_model: unquoted } : {}),
						...(ev.key === 'model.planner' ? { planner_model: unquoted } : {}),
						settings: nextSettings
					};
				}
				if (!this.settingSaving && this.#reloadAfterSettingSaved) {
					this.#reloadAfterSettingSaved = false;
					void this.#send({ op: 'reload_config' });
				}
				break;
			}
			case 'profiles':
				this.profiles = {
					active: ev.active,
					forced: ev.forced,
					profiles: ev.profiles
				};
				break;
			case 'stats':
				this.stats = ev.report;
				if (ev.report.cache_reported > 0 && ev.report.prompt_tokens > 0) {
					this.cacheHitPercent = Math.min(
						100,
						Math.round((ev.report.cached_tokens / ev.report.prompt_tokens) * 100)
					);
				}
				break;
			case 'provider_added':
				this.setupNotice = ev.note ?? 'Provider saved. Choose a model to continue.';
				if (this.setupOpen) void this.#send({ op: 'list_provider_connections' });
				break;
			case 'provider_connections':
				this.providerConnections = ev.connections;
				break;
			case 'provider_connection_saved':
				this.providerConnectionSaving = false;
				this.providerConnectionNotice = `Saved connection settings for ${ev.connection.id}.`;
				this.providerConnections = this.providerConnections?.map((item) =>
					item.id === ev.connection.id ? ev.connection : item
				) ?? [ev.connection];
				void this.listModels();
				break;
			case 'session_list':
				this.sessions = ev.sessions;
				break;
			case 'agent_started':
				this.#progressSinceWarning = true;
				this.agents.push({
					id: ev.id,
					callId: ev.call_id,
					agent: ev.agent,
					description: ev.description,
					model: ev.model,
					text: '',
					toolCalls: 0,
					ok: null,
					summary: '',
					startedAt: Date.now(),
					durationMs: null,
					steps: []
				});
				break;
			case 'agent': {
				this.#progressSinceWarning = true;
				const run = this.agents.findLast((a) => a.id === ev.id);
				if (run) {
					if (ev.inner.event === 'assistant_delta') {
						run.text += ev.inner.text;
					} else if (ev.inner.event === 'tool_call_begin') {
						run.toolCalls += 1;
						run.steps.push({
							kind: 'tool',
							callId: ev.inner.call.call_id,
							summary: ev.inner.call.summary,
							ok: null
						});
					} else if (ev.inner.event === 'tool_call_end') {
						const inner = ev.inner;
						const step = run.steps.findLast(
							(s) => s.kind === 'tool' && s.callId === inner.call_id
						);
						if (step) {
							step.ok = inner.result.ok;
							step.summary = inner.result.summary || step.summary;
							if (inner.result.detail) step.result = inner.result.detail;
						}
					}
				}
				break;
			}
			case 'agent_finished': {
				const run = this.agents.findLast((a) => a.id === ev.id);
				if (run) {
					run.ok = ev.ok;
					run.summary = ev.summary;
					run.durationMs = Math.max(0, Date.now() - run.startedAt);
				}
				break;
			}
			case 'compacted':
				this.#sealStreams();
				this.items.push({ kind: 'compacted', id: nextId() });
				break;
			case 'rewind_points':
				this.rewindLoading = false;
				this.rewindPoints = ev.points;
				break;
			case 'files_restored':
				if (ev.conflicts.length > 0 && ev.restored.length === 0) {
					if (this.#lastRewindAttempt) {
						this.rewindConflict = { ...this.#lastRewindAttempt, conflicts: ev.conflicts };
					}
				} else if (ev.restored.length > 0) {
					this.rewindConflict = null;
					this.items.push({
						kind: 'system',
						id: nextId(),
						tone: 'notice',
						text: `Restored ${ev.restored.length} file${ev.restored.length === 1 ? '' : 's'}: ${ev.restored.join(', ')}`
					});
				}
				break;
			case 'rewound': {
				this.#sealStreams();
				this.planReviewReady = false;
				this.rewindConflict = null;
				this.rewindPoints = null;
				this.rewindLoading = false;
				let seenUsers = 0;
				let cutIndex = -1;
				for (let i = this.items.length - 1; i >= 0; i--) {
					if (this.items[i].kind === 'user') {
						seenUsers += 1;
						if (seenUsers === ev.back) {
							cutIndex = i;
							break;
						}
					}
				}
				if (cutIndex >= 0) {
					this.items = this.items.slice(0, cutIndex);
				}
				if (!this.draft.trim() && ev.text) {
					this.draft = ev.text;
				}
				this.items.push({
					kind: 'system',
					id: nextId(),
					tone: 'notice',
					text: `Rewound ${ev.back} turn${ev.back === 1 ? '' : 's'} — edit the prompt below or branch cleanly.`
				});
				void this.refreshContext();
				void this.refreshStats();
				break;
			}
			case 'memory_notes':
				this.memoryNotes = ev.notes;
				this.memoryIndexFill = ev.index_fill;
				this.memoryLoaded = true;
				this.memorySaving = false;
				this.memoryError = null;
				break;
			case 'hook_ran':
				this.hookRuns = [
					{
						id: ev.id,
						on: ev.on,
						outcome: ev.outcome,
						ms: ev.ms,
						...(ev.message ? { message: ev.message } : {}),
						contextTokens: ev.context_tokens ?? 0,
						at: Date.now()
					},
					...this.hookRuns
				].slice(0, 25);
				break;
			case 'hook_payload_choice':
				this.hookSaving = false;
				this.hookPayloadChoice = { id: ev.id, path: ev.path };
				break;
			case 'hook_enabled':
				this.hookSaving = false;
				this.hookError = null;
				this.hookPayloadChoice = null;
				this.hookFeedback = ev.note
					? `Enabled ${ev.id} (${ev.path}): ${ev.note}`
					: `Enabled hook ${ev.id} (${ev.path}).`;
				break;
			case 'mcp_enabled':
				this.mcpSaving = false;
				this.mcpError = null;
				this.mcpFeedback = `Enabled MCP server ${ev.id} (${ev.path}).`;
				break;
			case 'mcp_server_saved':
				this.mcpSaving = false;
				this.mcpError = null;
				this.mcpFeedback = `Saved MCP server ${ev.id} (${ev.path}).`;
				break;
			case 'hook_setup':
				if (this.#activeHookInspectRequest === ev.request) {
					this.#activeHookInspectRequest = null;
					this.hookSetupLoading = false;
					this.hookSetupError = null;
					this.hookSetupStatus = null;
					this.hookSetup = ev.info;
				}
				break;
			case 'hook_setup_saved':
				if (this.#activeHookSaveRequest === ev.request) {
					this.#activeHookSaveRequest = null;
					this.hookSetupSaving = false;
					this.hookSetupPendingRequest = null;
					this.hookSetupError = null;
					this.hookSetup = ev.info;
					this.hookSetupStatus = {
						kind: 'ok',
						text: ev.note || `Saved connections for ${ev.info.id}.`
					};
				}
				break;
			case 'hook_setup_pending':
				if (this.#activeHookSaveRequest === ev.request) {
					this.hookSetupPendingRequest = ev.request;
					this.hookSetupStatus = {
						kind: 'notice',
						text: 'Saved to file; finishing turn before reloading hook configuration…'
					};
				}
				break;
			case 'hook_setup_failed':
				if (this.#activeHookInspectRequest === ev.request) {
					this.#activeHookInspectRequest = null;
					this.hookSetupLoading = false;
					this.hookSetupError = ev.message;
				} else if (this.#activeHookSaveRequest === ev.request) {
					this.#activeHookSaveRequest = null;
					this.hookSetupSaving = false;
					this.hookSetupPendingRequest = null;
					this.hookSetupError = ev.message;
				} else if (this.#activeHookCheckRequest === ev.request) {
					this.#activeHookCheckRequest = null;
					this.hookSetupChecking = false;
					this.hookSetupError = ev.message;
				}
				break;
			case 'hook_check_result':
				if (this.#activeHookCheckRequest === ev.request) {
					this.#activeHookCheckRequest = null;
					this.hookSetupChecking = false;
					this.hookSetupStatus = {
						kind: ev.status === 'ok' ? 'ok' : ev.status === 'cancelled' ? 'notice' : 'fail',
						text: ev.message
					};
				}
				break;
			case 'notice':
				this.#sealStreams();
				this.items.push({ kind: 'system', id: nextId(), tone: 'notice', text: ev.message });
				break;
			case 'update_available': {
				// Auto-check notices apply only when `[updates] check` allows it.
				if (this.info && !this.info.egress.updates_check) break;
				const wasDismissed =
					this.updateDismissed &&
					this.updateState?.updateAvailable === true &&
					this.updateState.latest === ev.latest;
				this.updateState = {
					current: ev.current,
					latest: ev.latest,
					updateAvailable: true,
					url: readUpdatesUrl(this.info),
					error: null,
					source: 'auto',
					checkedAt: Date.now()
				};
				if (!wasDismissed) this.updateDismissed = false;
				break;
			}
			case 'update_check_result':
				this.updateChecking = false;
				this.updateState = {
					current: ev.current,
					latest: ev.latest ?? null,
					updateAvailable: ev.update_available,
					url: ev.url ?? readUpdatesUrl(this.info),
					error: ev.error ?? null,
					source: 'manual',
					checkedAt: Date.now()
				};
				if (ev.update_available) this.updateDismissed = false;
				break;
			case 'warning': {
				const warningItem: Item = {
					kind: 'system',
					id: nextId(),
					tone: 'warning',
					text: ev.message
				};
				const last = this.items[this.items.length - 1];
				const hasOpenStream =
					this.streaming &&
					!!last &&
					(last.kind === 'assistant' || last.kind === 'reasoning') &&
					last.streaming;
				if (!hasOpenStream) {
					this.#sealStreams();
				}
				if (!this.streaming) {
					this.turnPending = false;
				}
				this.#pendingSettingSaves = 0;
				this.settingSaving = false;
				this.hookSaving = false;
				this.mcpSaving = false;
				this.hookSetupLoading = false;
				this.hookSetupSaving = false;
				this.hookSetupChecking = false;
				this.hookSetupPendingRequest = null;
				this.rewindLoading = false;
				this.forking = false;
				this.forkingWorktree = false;
				this.compatImporting = null;
				if (!this.streaming) this.turnQueued = null;
				if (this.memorySaving) {
					this.memorySaving = false;
					this.memoryError = ev.message;
				}
				this.#reloadAfterSettingSaved = false;
				this.#progressSinceWarning = false;
				if (this.switching || this.setupWorking) this.actionError = ev.message;
				if (this.issue?.kind !== 'error') this.issue = { kind: 'warning', message: ev.message };
				this.switching = false;
				this.setupWorking = false;
				if (hasOpenStream) {
					this.items.splice(this.items.length - 1, 0, warningItem);
				} else {
					this.items.push(warningItem);
				}
				break;
			}
			case 'error': {
				const wasMcpSaving = this.mcpSaving;
				const wasHookSaving = this.hookSaving;
				if (this.providerConnectionSaving) {
					this.providerConnectionSaving = false;
					this.providerConnectionError = ev.error.message;
				}
				this.#sealStreams();
				this.turnPending = false;
				if (this.settingSaving || ev.error.kind === 'config') {
					this.settingError = ev.error.message;
				}
				if (wasMcpSaving) this.mcpError = ev.error.message;
				if (wasHookSaving) this.hookError = ev.error.message;
				this.#pendingSettingSaves = 0;
				this.settingSaving = false;
				this.hookSaving = false;
				this.mcpSaving = false;
				this.rewindLoading = false;
				this.forking = false;
				this.forkingWorktree = false;
				this.compatImporting = null;
				this.turnQueued = null;
				this.turnStartedAt = null;
				this.#turnToolCount = 0;
				this.memorySaving = false;
				this.#reloadAfterSettingSaved = false;
				this.actionError = ev.error.message;
				this.issue = { kind: 'error', message: ev.error.message };
				this.switching = false;
				this.setupWorking = false;
				this.trustSaving = false;
				this.egressLoading = false;
				this.doctorLoading = false;
				this.instructionsLoading = false;
				this.lspDiagnosticsLoading = false;
				this.toolProbing = false;
				this.items.push({
					kind: 'system',
					id: nextId(),
					tone: 'error',
					text: ev.error.message
				});
				this.streaming = false;
				break;
			}
			default:
				// Facts the header does not show yet (skills, hooks, LSP, doctor, stats…)
				// arrive here until their surfaces land (G2/G3).
				break;
		}
	}

	onClosed(reason: string | null) {
		this.closed = true;
		this.closedReason = reason;
		this.turnPending = false;
		this.switching = false;
		this.setupWorking = false;
		this.trustSaving = false;
		this.detecting = false;
		this.starting = false;
		this.startupDetail = null;
		this.updateChecking = false;
		this.streaming = false;
		this.turnStartedAt = null;
		this.turnQueued = null;
		this.#turnToolCount = 0;
		this.signingIn = null;
		this.mcpSigningIn = null;
		this.stepLimit = null;
		this.rewindPoints = null;
		this.rewindLoading = false;
		this.rewindConflict = null;
		this.forking = false;
		this.forkingWorktree = false;
		this.compatImporting = null;
		if (this.#copyToastTimer) {
			clearTimeout(this.#copyToastTimer);
			this.#copyToastTimer = null;
		}
		this.copyToast = null;
		this.settingSaving = false;
		this.hookSaving = false;
		this.mcpSaving = false;
		this.hookSetupLoading = false;
		this.hookSetupSaving = false;
		this.hookSetupChecking = false;
		this.hookSetupPendingRequest = null;
		this.memorySaving = false;
		this.egressLoading = false;
		this.doctorLoading = false;
		this.instructionsLoading = false;
		this.lspDiagnosticsLoading = false;
		this.toolProbing = false;
		this.#sealStreams();
		this.approval = null;
		this.questions = null;
		this.planReviewReady = false;
		this.#turnWorkMode = null;
		this.#turnCompacting = false;
		this.#turnPlanUpdated = false;
		if (reason) this.items.push({ kind: 'system', id: nextId(), tone: 'error', text: reason });
	}

	dismissIssue() {
		this.actionError = null;
		this.issue = null;
		this.signInError = null;
	}

	#resetConversation() {
		this.items = [];
		this.draft = '';
		this.plan = '';
		this.planReviewReady = false;
		this.turnStartedAt = null;
		this.turnQueued = null;
		this.#turnToolCount = 0;
		this.#turnWorkMode = null;
		this.#turnCompacting = false;
		this.#turnPlanUpdated = false;
		this.#planStaleForReview = false;
		this.agents = [];
		this.context = null;
		this.contextReport = null;
		this.speed = null;
		this.cacheHitPercent = null;
		this.lastUsage = null;
		this.stats = null;
		this.loadedSkills = [];
		this.egressEntries = [];
		this.egressStats = null;
		this.egressLoading = false;
		this.toolProbe = null;
		this.toolProbing = false;
		this.lspDiagnostics = [];
		this.lspDiagnosticsLoading = false;
		this.approval = null;
		this.questions = null;
		this.stepLimit = null;
		this.rewindPoints = null;
		this.rewindLoading = false;
		this.rewindConflict = null;
		this.resumed = false;
		this.issue = null;
		this.actionError = null;
		this.signInError = null;
		this.#progressSinceWarning = false;
	}

	#pushReplay(item: ReplayItem) {
		if (item.kind === 'user') {
			this.items.push({ kind: 'user', id: nextId(), text: item.text, files: [], images: [] });
		} else if (item.kind === 'assistant') {
			this.items.push({ kind: 'assistant', id: nextId(), text: item.text, streaming: false });
		} else if (item.kind === 'reasoning') {
			this.items.push({ kind: 'reasoning', id: nextId(), text: item.text, streaming: false });
		} else if (item.kind === 'tool') {
			this.items.push({
				kind: 'tool',
				id: nextId(),
				callId: '',
				name: '',
				summary: item.summary,
				ok: item.ok,
				output: item.result,
				detail: item.detail ?? null,
				open: false,
				subjects: summarySubjects(item.summary)
			});
		} else {
			this.items.push({ kind: 'compacted', id: nextId() });
		}
	}

	#appendStream(kind: 'assistant' | 'reasoning', text: string) {
		const open = this.#openStreaming(kind);
		if (open) open.text += text;
		else {
			this.#sealStreams();
			this.items.push({ kind, id: nextId(), text, streaming: true });
		}
	}

	#openStreaming(
		kind: 'assistant' | 'reasoning'
	): (Extract<Item, { kind: 'assistant' }> | Extract<Item, { kind: 'reasoning' }>) | undefined {
		const last = this.items[this.items.length - 1];
		return last && last.kind === kind && last.streaming ? last : undefined;
	}

	#sealStreams() {
		const last = this.items[this.items.length - 1];
		if (last && (last.kind === 'assistant' || last.kind === 'reasoning') && last.streaming) {
			last.streaming = false;
		}
	}

	// ---- actions ----

	/** IPC success means queued; engine events acknowledge the resulting state. */
	async #send(op: ClientOp): Promise<boolean> {
		if (this.closed) {
			this.actionError = 'This workspace has stopped · close and reopen the folder.';
			return false;
		}
		if (!op.op.startsWith('list_') && !op.op.startsWith('get_')) this.actionError = null;
		try {
			await this.#transport.sendOp(this.tab, op);
			return true;
		} catch (error) {
			this.actionError = `${error instanceof Error ? error.message : String(error)} · try again.`;
			return false;
		}
	}

	async submit(text: string, files: string[] = [], images: string[] = []) {
		if (!this.canSubmit) return false;
		const cleanText = text.trim();
		if (!cleanText && files.length === 0 && images.length === 0) return false;
		this.sending = true;
		this.#sealStreams();
		this.planReviewReady = false;
		this.turnPending = true;
		const id = nextId();
		this.items.push({ kind: 'user', id, text: cleanText || text, files, images });
		// Core ignores InputItem::File; inject `@path` mentions into InputItem::Text cleanly.
		const extraRefs = files.filter((f) => !text.includes(`@${f}`)).map((f) => `@${f}`);
		const wireText = [cleanText, extraRefs.join(' ')].filter(Boolean).join('\n\n');
		const sent = await this.#send({
			op: 'user_turn',
			items: [
				...(wireText ? [{ type: 'text' as const, text: wireText }] : []),
				...images.map((path) => ({ type: 'image' as const, path }))
			],
			overrides: {}
		});
		if (!sent) {
			this.items = this.items.filter((item) => item.id !== id);
			this.turnPending = false;
		} else if (wireText.trim() && this.inputHistory.at(-1) !== wireText) {
			this.inputHistory = [...this.inputHistory, wireText].slice(-100);
		}
		this.sending = false;
		return sent;
	}

	async interrupt() {
		return this.#send({ op: 'interrupt' });
	}

	async continueTurn(proceed: boolean) {
		const pending = this.stepLimit;
		if (!pending || this.sending) return false;
		this.sending = true;
		const sent = await this.#send({ op: 'continue_turn', turn: pending.turn, proceed });
		if (sent && this.stepLimit?.turn === pending.turn) {
			this.stepLimit = null;
			if (proceed) this.streaming = true;
		}
		this.sending = false;
		return sent;
	}

	async answerApproval(
		decision: 'allow_once' | 'allow_session' | 'always_allow' | 'redact_and_send' | 'deny',
		feedback?: string,
		scope: WriteScope = 'project'
	) {
		const callId = this.approval?.callId;
		if (!callId || this.sending) return false;
		this.sending = true;
		const wireDecision: import('#lib/protocol').ApprovalDecision =
			decision === 'deny' && feedback?.trim()
				? { decision: 'deny_with_feedback', feedback: feedback.trim() }
				: decision === 'always_allow'
					? { decision: 'always_allow', scope }
					: { decision };
		const sent = await this.#send({
			op: 'approval_response',
			call_id: callId,
			decision: wireDecision
		});
		if (sent && this.approval?.callId === callId) this.approval = null;
		this.sending = false;
		return sent;
	}

	async answerQuestions(answers: { picked?: number; text?: string; skipped?: boolean }[]) {
		const callId = this.questions?.callId;
		if (!callId || this.sending) return false;
		this.sending = true;
		const sent = await this.#send({
			op: 'answer_questions',
			call_id: callId,
			answers: answers.map((a) =>
				a.skipped
					? { answer: 'skipped' }
					: a.picked !== undefined
						? { answer: 'picked', index: a.picked }
						: { answer: 'text', text: a.text ?? '' }
			),
			stop_asking: false
		});
		if (sent && this.questions?.callId === callId) this.questions = null;
		this.sending = false;
		return sent;
	}

	async setModel(providerModel: string) {
		if (this.setupWorking || this.switching || this.streaming || this.turnPending) return false;
		const slash = providerModel.indexOf('/');
		if (slash < 1 || slash === providerModel.length - 1) return false;
		this.setupWorking = true;
		// A model that declares thinking levels asks for one once the switch lands.
		const provider = this.providers.find((p) => p.id === providerModel.slice(0, slash));
		const model = provider?.models.find((m) => m.id === providerModel.slice(slash + 1));
		if (model?.reasoning_efforts?.length) this.#pickThinkingFor = providerModel;
		const sent = await this.#send({
			op: 'set_model',
			provider: providerModel.slice(0, slash),
			model: providerModel.slice(slash + 1)
		});
		if (!sent) {
			this.setupWorking = false;
			this.#pickThinkingFor = null;
		}
		return sent;
	}

	/** Picks a thinking level for the current model; `null` restores its default. */
	async setReasoningEffort(effort: string | null) {
		this.thinkingOpen = false;
		return this.#send({ op: 'set_reasoning_effort', effort: effort ?? undefined });
	}

	async setWorkMode(mode: WorkMode) {
		return this.#send({ op: 'set_work_mode', mode });
	}
	async setApprovals(policy: ApprovalPolicy) {
		return this.#send({ op: 'set_approval_policy', policy });
	}
	async acceptPlan(clearContext = false) {
		this.planReviewReady = false;
		this.#planStaleForReview = true;
		// An empty mode keeps the current approvals; the engine performs the handoff.
		return this.#send({
			op: 'accept_plan',
			mode: '',
			...(clearContext ? { clear_context: true } : {})
		});
	}
	/** Starts a browser subscription sign-in, or cancels the pending one with `null`. */
	async signIn(id: string | null) {
		const before = this.signingIn;
		if (id) {
			this.signInError = null;
			this.signingIn = { id, url: null };
		} else {
			this.signingIn = null; // the engine aborts silently on cancel
		}
		const sent = await this.#send({ op: 'sign_in', id: id ?? undefined });
		if (!sent) this.signingIn = before;
		return sent;
	}
	/** Reopens the browser page of a pending sign-in. */
	async reopenSignIn() {
		const url = this.signingIn?.url;
		if (url) await this.#transport.openUrl(url);
	}
	async refreshContext() {
		return this.#send({ op: 'get_context' });
	}
	async refreshStats() {
		return this.#send({ op: 'get_stats' });
	}
	async compact(focus?: string) {
		return this.#send({ op: 'compact', ...(focus ? { focus } : {}) });
	}
	async pruneContext(indices?: number[]) {
		if (this.closed || this.streaming || this.turnPending) return false;
		return this.#send({ op: 'prune_context', ...(indices ? { indices } : {}) });
	}
	async refreshEgress() {
		if (this.closed) return false;
		this.egressLoading = true;
		const sent = await this.#send({ op: 'list_egress' });
		if (!sent) this.egressLoading = false;
		return sent;
	}
	async probeToolCalling() {
		if (this.closed || this.streaming || this.turnPending || !this.currentModel) return false;
		this.toolProbing = true;
		const sent = await this.#send({ op: 'probe_tool_calling' });
		if (!sent) this.toolProbing = false;
		return sent;
	}
	async runDoctor() {
		if (this.closed) return false;
		this.doctorLoading = true;
		const sent = await this.#send({ op: 'run_doctor' });
		if (!sent) this.doctorLoading = false;
		return sent;
	}
	async listInstructions() {
		if (this.closed) return false;
		this.instructionsLoading = true;
		const sent = await this.#send({ op: 'list_instructions' });
		if (!sent) this.instructionsLoading = false;
		return sent;
	}
	async initInstructions() {
		if (this.closed || this.streaming || this.turnPending) return false;
		return this.#send({ op: 'init_instructions' });
	}
	async refreshLspDiagnostics(serverId?: string) {
		if (this.closed) return false;
		this.lspDiagnosticsLoading = true;
		const sent = await this.#send({
			op: 'list_lsp_diagnostics',
			...(serverId ? { server_id: serverId } : {})
		});
		if (!sent) this.lspDiagnosticsLoading = false;
		return sent;
	}
	async setSessionTitle(title: string) {
		const trimmed = title.trim();
		if (this.closed || !trimmed) return false;
		return this.#send({ op: 'set_title', title: trimmed });
	}
	async listSymbols(path: string, query?: string, limit = 50): Promise<WorkspaceSymbol[]> {
		if (this.closed || !this.#transport.listSymbols) return [];
		try {
			return await this.#transport.listSymbols(this.tab, path, query, limit);
		} catch {
			return [];
		}
	}
	requestRewind() {
		this.rewindTriggerNonce += 1;
	}
	async listModels() {
		return this.#send({ op: 'list_models' });
	}
	async listSessions() {
		return this.#send({ op: 'list_sessions' });
	}

	async newSession() {
		return this.#switchSession({ op: 'new_session' });
	}
	async resumeSession(id: string) {
		if (id === this.sessionId) return false;
		return this.#switchSession({ op: 'resume_session', id });
	}
	async #switchSession(op: Op) {
		if (
			this.switching ||
			this.setupWorking ||
			this.streaming ||
			this.turnPending ||
			this.starting ||
			this.trust ||
			!this.currentModel
		)
			return false;
		this.switching = true;
		if (!(await this.#send(op))) {
			this.switching = false;
			return false;
		}
		await this.listSessions();
		return true;
	}
	async undo() {
		return this.#send({ op: 'undo', checkpoint: undefined, force: false });
	}

	async listRewindPoints() {
		if (this.rewindLoading) return false;
		this.rewindLoading = true;
		this.rewindConflict = null;
		const sent = await this.#send({ op: 'list_rewind_points' });
		if (!sent) this.rewindLoading = false;
		return sent;
	}

	async rewind(back: number, conversation = true, files = true, force = false) {
		if (this.streaming || this.turnPending) return false;
		this.#lastRewindAttempt = { back, conversation, files };
		this.rewindConflict = null;
		return this.#send({ op: 'rewind', back, conversation, files, force });
	}

	clearRewind() {
		this.rewindPoints = null;
		this.rewindLoading = false;
		this.rewindConflict = null;
		this.#lastRewindAttempt = null;
	}

	async forkSession(openModelPicker = false) {
		if (this.forking || this.switching || this.streaming || this.turnPending || this.starting) {
			return false;
		}
		this.forking = true;
		this.#pendingForkOpenPicker = openModelPicker;
		const sent = await this.#send({ op: 'fork_session' });
		if (!sent) {
			this.forking = false;
			this.#pendingForkOpenPicker = false;
		}
		return sent;
	}

	async forkWorktree(name?: string) {
		if (
			this.closed ||
			this.forkingWorktree ||
			this.switching ||
			this.streaming ||
			this.turnPending ||
			this.starting
		) {
			return false;
		}
		this.forkingWorktree = true;
		const trimmed = name?.trim();
		const sent = await this.#send({
			op: 'fork_worktree',
			...(trimmed ? { name: trimmed } : {})
		});
		if (!sent) this.forkingWorktree = false;
		return sent;
	}

	consumePendingWorktree(): CreatedWorktree | null {
		const next = this.pendingWorktree;
		this.pendingWorktree = null;
		return next;
	}

	setShowReasoning(mode: ShowReasoningMode) {
		this.showReasoning = mode;
	}

	toggleReasoning(show?: boolean) {
		if (show === true) {
			this.showReasoning = 'expanded';
		} else if (show === false) {
			this.showReasoning = 'hidden';
		} else {
			this.showReasoning = this.showReasoning === 'expanded' ? 'collapsed' : 'expanded';
		}
	}

	async toggleYolo(enable?: boolean) {
		const target = enable ?? (this.approvals !== 'yolo' || !this.sandboxOff);
		if (target) {
			if (this.approvals !== 'yolo') this.#modeBeforeYolo = this.approvals;
			const a = await this.setApprovals('yolo');
			const b = await this.setSandbox(true);
			return a && b;
		}
		const prev = this.#modeBeforeYolo ?? 'ask';
		this.#modeBeforeYolo = null;
		const a = await this.setApprovals(prev);
		const b = await this.setSandbox(false);
		return a && b;
	}

	async importCompat(kind: CompatKind, path: string, save: boolean) {
		if (this.closed || this.compatImporting) return false;
		const key = `${kind}:${path}`;
		this.compatImporting = key;
		const sent = await this.#send({ op: 'import_compat', kind, path, save });
		if (!sent) this.compatImporting = null;
		return sent;
	}

	notifyCopied(label: string) {
		this.copyToast = label;
		if (this.#copyToastTimer) clearTimeout(this.#copyToastTimer);
		this.#copyToastTimer = setTimeout(() => {
			this.copyToast = null;
			this.#copyToastTimer = null;
		}, 2200);
	}

	async exportTranscript(format: 'markdown' | 'json' = 'markdown') {
		const ext = format === 'json' ? 'json' : 'md';
		const slug = (this.title || 'session').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'session';
		let path: string | undefined;
		if (this.#transport.pickSavePath) {
			const picked = await this.#transport.pickSavePath(`quack-${slug}.${ext}`);
			if (!picked) return false;
			path = picked;
		}
		return this.#send({ op: 'export', format, ...(path ? { path } : {}) });
	}

	async setSandbox(off: boolean) {
		return this.#send({ op: 'set_sandbox', off });
	}

	async saveSetting(
		key: string,
		value: string,
		scope: WriteScope = 'user',
		reload = true
	) {
		if (this.settingSaving || this.streaming || this.turnPending) return false;
		this.#pendingSettingSaves = 1;
		this.settingSaving = true;
		this.settingError = null;
		this.settingFeedback = null;
		this.#reloadAfterSettingSaved = reload;
		const sent = await this.#send({ op: 'save_setting', key, value, scope });
		if (!sent) {
			this.#pendingSettingSaves = 0;
			this.settingSaving = false;
			this.#reloadAfterSettingSaved = false;
		}
		return sent;
	}

	async setDefaultModel(providerModel: string | null, scope: WriteScope = 'user') {
		return this.saveSetting(
			'model.default',
			providerModel ? JSON.stringify(providerModel) : '""',
			scope,
			false
		);
	}

	async setSmallModel(providerModel: string | null, scope: WriteScope = 'user') {
		return this.saveSetting(
			'model.small',
			providerModel ? JSON.stringify(providerModel) : '""',
			scope,
			false
		);
	}

	async setModelDefaults(
		target: 'large' | 'small' | 'both',
		providerModel: string | null,
		scope: WriteScope = 'user'
	) {
		if (target === 'large') return this.setDefaultModel(providerModel, scope);
		if (target === 'small') return this.setSmallModel(providerModel, scope);
		if (this.settingSaving || this.streaming || this.turnPending) return false;
		const value = providerModel ? JSON.stringify(providerModel) : '""';
		this.#pendingSettingSaves = 2;
		this.settingSaving = true;
		this.settingError = null;
		this.settingFeedback = null;
		this.#reloadAfterSettingSaved = false;
		const first = await this.#send({
			op: 'save_setting',
			key: 'model.default',
			value,
			scope
		});
		if (!first) {
			this.#pendingSettingSaves = 0;
			this.settingSaving = false;
			return false;
		}
		const second = await this.#send({
			op: 'save_setting',
			key: 'model.small',
			value,
			scope
		});
		if (!second) {
			this.#pendingSettingSaves = Math.max(0, this.#pendingSettingSaves - 1);
			this.settingSaving = this.#pendingSettingSaves > 0;
			return false;
		}
		return true;
	}

	async setPlannerModel(providerModel: string | null, scope: WriteScope = 'user') {
		return this.saveSetting(
			'model.planner',
			providerModel ? JSON.stringify(providerModel) : '""',
			scope,
			true
		);
	}

	async reloadConfig() {
		if (this.closed || this.streaming || this.turnPending) return false;
		this.settingError = null;
		return this.#send({ op: 'reload_config' });
	}

	async listProfiles() {
		if (this.closed) return false;
		return this.#send({ op: 'list_profiles' });
	}

	async setProfile(id: string) {
		if (this.closed || this.streaming || this.turnPending) return false;
		return this.#send({ op: 'set_profile', id });
	}

	async pickDirectory(): Promise<string | null> {
		return this.#transport.pickFolder();
	}

	clearSettingStatus() {
		this.settingError = null;
		this.settingFeedback = null;
	}

	async refreshMcp() {
		return this.#send({ op: 'list_mcp' });
	}

	async refreshLsp() {
		return this.#send({ op: 'list_lsp' });
	}

	async refreshWorkspaceFiles(force = false) {
		if (!this.#transport.listFiles) return [];
		if (!force && this.workspaceFiles !== null) return this.workspaceFiles;
		if (this.loadingFiles) return this.workspaceFiles ?? [];
		this.loadingFiles = true;
		try {
			const files = await this.#transport.listFiles(this.tab, 5000);
			this.workspaceFiles = files;
			return files;
		} catch {
			return this.workspaceFiles ?? [];
		} finally {
			this.loadingFiles = false;
		}
	}

	async revealFile(path: string, openFile = false) {
		if (!this.#transport.revealPath) return;
		try {
			await this.#transport.revealPath(this.tab, path, openFile);
		} catch (error) {
			this.actionError = error instanceof Error ? error.message : String(error);
		}
	}

	/** Files this session has written into, newest evidence last. Derived from the
	 * transcript's edit and write calls, so it needs no engine round trip. */
	get editedFiles(): EditedFile[] {
		const map = new Map<string, EditedFile>();
		for (const item of this.items) {
			if (item.kind !== 'tool') continue;
			const detail = item.detail ?? '';
			// A real diff attributes each hunk to its own file; anything else falls
			// back to the file the opening summary named, with no counts claimed.
			const byPath = new Map<string, { path: string; adds: number; dels: number }>();
			for (const section of diffSections(detail)) {
				const seen = byPath.get(section.path);
				if (seen) {
					seen.adds += section.adds;
					seen.dels += section.dels;
				} else byPath.set(section.path, section);
			}
			const hits =
				byPath.size > 0
					? [...byPath.values()]
					: [...item.subjects, ...summarySubjects(item.summary)].map((path) => ({
							path,
							adds: 0,
							dels: 0
						}));
			for (const hit of hits) {
				const entry = map.get(hit.path) ?? { path: hit.path, adds: 0, dels: 0, ops: 0, diff: null };
				entry.adds += hit.adds;
				entry.dels += hit.dels;
				entry.ops += 1;
				if (detail) entry.diff = detail;
				map.set(hit.path, entry);
			}
		}
		return [...map.values()];
	}

	async trustProject(decision: 'trusted' | 'settings-only' | 'ignored') {
		if (this.trustSaving) return false;
		this.trustSaving = true;
		const sent = await this.#send({ op: 'trust_project', decision });
		if (!sent) this.trustSaving = false;
		return sent;
	}

	async openSetup() {
		this.settingsOpen = false;
		this.setupOpen = true;
		this.setupNotice = '';
		await Promise.all([
			this.#send({ op: 'list_services' }),
			this.#send({ op: 'list_provider_connections' })
		]);
	}

	async saveProviderConnection(
		connection: ProviderConnection,
		version: ProviderHttpVersion,
		direct: boolean
	) {
		if (this.closed || this.starting || this.providerConnectionSaving) return;
		this.providerConnectionNotice = '';
		this.providerConnectionError = '';
		this.providerConnectionSaving = true;
		const sent = await this.#send({
			op: 'save_provider_connection',
			id: connection.id,
			...(version !== connection.http_version ? { http_version: version } : {}),
			...(direct !== connection.no_proxy ? { no_proxy: direct } : {})
		});
		if (!sent) {
			this.providerConnectionSaving = false;
			this.providerConnectionError = this.actionError ?? 'Could not save connection settings.';
		}
	}

	openSettings(tab?: SettingsSectionId) {
		if (tab) this.settingsTab = tab;
		this.setupOpen = false;
		this.settingsOpen = true;
		this.settingError = null;
		if (!this.profiles) void this.listProfiles();
		if (this.providers.length === 0) void this.listModels();
		if (this.settingsTab === 'extensions') void this.refreshMcp();
	}

	selectSettingsTab(tab: SettingsSectionId) {
		this.settingsTab = tab;
		if (tab === 'extensions') void this.refreshMcp();
	}

	closeSettings() {
		this.settingsOpen = false;
		this.settingError = null;
	}
	async detectServers() {
		if (this.detecting) return;
		this.detecting = true;
		if (!(await this.#send({ op: 'detect_servers' }))) this.detecting = false;
	}
	async connectServer(baseUrl: string, key: string) {
		return this.#setup({ op: 'add_server', base_url: baseUrl.trim(), ...(key ? { key } : {}) });
	}
	async saveProviderKey(id: string, key: string) {
		return this.#setup({ op: 'set_provider_key', id, key });
	}
	async useDetectedServer(server: DetectedServer, model: string) {
		return this.#setup({
			op: 'add_provider',
			id: server.id,
			base_url: server.base_url,
			api: server.api,
			model
		});
	}
	async #setup(op: Op) {
		if (this.setupWorking) return false;
		this.setupWorking = true;
		this.setupNotice = '';
		const sent = await this.#send(op);
		if (!sent) this.setupWorking = false;
		return sent;
	}

	setInputHistory(history: string[]) {
		this.inputHistory = [...history];
	}

	async refreshInputHistory() {
		if (this.closed || !this.#transport.inputHistory) return false;
		try {
			const history = await this.#transport.inputHistory(this.tab);
			if (!this.closed) this.inputHistory = history;
			return true;
		} catch {
			return false;
		}
	}

	async listMemory() {
		return this.#send({ op: 'list_memory' });
	}

	clearMemoryError() {
		this.memoryError = null;
	}

	async saveMemory(args: {
		scope: string;
		name: string;
		description: string;
		kind: string;
		body: string;
		previousScope?: string;
		previousName?: string;
	}) {
		if (this.closed || this.memorySaving) return false;
		this.memorySaving = true;
		this.memoryError = null;
		const sent = await this.#send({
			op: 'save_memory',
			scope: args.scope,
			name: args.name,
			description: args.description,
			kind: args.kind,
			body: args.body,
			...(args.previousScope && args.previousName
				? { previous_scope: args.previousScope, previous_name: args.previousName }
				: {})
		});
		if (!sent) this.memorySaving = false;
		return sent;
	}

	async deleteMemory(scope: string, name: string) {
		if (this.closed || this.memorySaving) return false;
		this.memorySaving = true;
		this.memoryError = null;
		const sent = await this.#send({ op: 'delete_memory', scope, name });
		if (!sent) this.memorySaving = false;
		return sent;
	}

	async restartMcp(id: string) {
		if (this.closed) return false;
		this.mcpError = null;
		const sent = await this.#send({ op: 'restart_mcp', id });
		if (sent) this.mcpFeedback = `Restart requested for ${id}…`;
		return sent;
	}

	async mcpLogin(id: string | null) {
		if (this.closed) return false;
		const before = this.mcpSigningIn;
		if (id) {
			this.mcpError = null;
			this.mcpFeedback = null;
			this.mcpSigningIn = { id, url: null };
		} else {
			this.mcpSigningIn = null;
		}
		const sent = await this.#send({ op: 'mcp_login', id: id ?? undefined });
		if (!sent) this.mcpSigningIn = before;
		return sent;
	}

	async reopenMcpSignIn() {
		const url = this.mcpSigningIn?.url;
		if (url) await this.#transport.openUrl(url);
	}

	async mcpLogout(id: string) {
		if (this.closed) return false;
		this.mcpError = null;
		const sent = await this.#send({ op: 'mcp_logout', id });
		if (sent) this.mcpFeedback = `Signed out of MCP server ${id}.`;
		return sent;
	}

	async enableMcp(id: string) {
		if (this.closed || this.mcpSaving || this.streaming || this.turnPending) return false;
		this.mcpSaving = true;
		this.mcpError = null;
		this.mcpFeedback = null;
		const sent = await this.#send({ op: 'enable_mcp', id });
		if (!sent) this.mcpSaving = false;
		return sent;
	}

	async disableMcp(id: string, scope: WriteScope) {
		const current = this.info?.mcp_disabled ?? [];
		const next = current.includes(id) ? current : [...current, id];
		this.mcpError = null;
		const ok = await this.saveSetting('mcp.disabled', formatTomlStringArray(next), scope, true);
		if (ok) this.mcpFeedback = `Disabled MCP server ${id} in ${scope} config.`;
		return ok;
	}

	async saveMcpServer(args: {
		id: string;
		scope: WriteScope;
		description: string;
		command: string;
		args: string[];
		cwd: string;
		url: string;
		sandbox?: boolean;
		env: Record<string, McpSecretValue>;
		headers: Record<string, McpSecretValue>;
	}) {
		if (this.closed || this.mcpSaving || this.streaming || this.turnPending) return false;
		this.mcpSaving = true;
		this.mcpError = null;
		this.mcpFeedback = null;
		const sent = await this.#send({
			op: 'save_mcp_server',
			id: args.id,
			scope: args.scope,
			description: args.description,
			command: args.command,
			args: args.args,
			cwd: args.cwd,
			url: args.url,
			...(args.sandbox === undefined ? {} : { sandbox: args.sandbox }),
			env: args.env,
			headers: args.headers
		});
		if (!sent) this.mcpSaving = false;
		return sent;
	}

	async enableHook(id: string, replacePayload?: boolean | null) {
		if (this.closed || this.hookSaving || this.streaming || this.turnPending) return false;
		this.hookSaving = true;
		this.hookError = null;
		this.hookFeedback = null;
		const sent = await this.#send({
			op: 'enable_hook',
			id,
			...(replacePayload === undefined ? {} : { replace_payload: replacePayload })
		});
		if (!sent) this.hookSaving = false;
		return sent;
	}

	async disableHook(id: string, scope: WriteScope) {
		const current = this.info?.hooks_disabled ?? [];
		const next = current.includes(id) ? current : [...current, id];
		this.hookError = null;
		const ok = await this.saveSetting('hooks.disabled', formatTomlStringArray(next), scope, true);
		if (ok) this.hookFeedback = `Disabled hook ${id} in ${scope} config.`;
		return ok;
	}

	dismissHookPayloadChoice() {
		this.hookPayloadChoice = null;
	}

	async inspectHookSetup(id: string) {
		if (this.closed || this.hookSetupLoading) return false;
		await this.cancelHookCheck();
		const request = this.#nextHookSetupRequest++;
		this.#activeHookInspectRequest = request;
		this.hookSetupLoading = true;
		this.hookSetupError = null;
		this.hookSetupStatus = null;
		const sent = await this.#send({ op: 'inspect_hook_setup', id, request });
		if (!sent) {
			this.#activeHookInspectRequest = null;
			this.hookSetupLoading = false;
		}
		return sent;
	}

	async saveHookSetup(args: {
		id: string;
		revision: string;
		connections: HookConnectionDraft[];
		enable?: boolean | null;
		replacePayload?: boolean | null;
	}) {
		if (this.closed || this.hookSetupSaving) return false;
		const request = this.#nextHookSetupRequest++;
		this.#activeHookSaveRequest = request;
		this.hookSetupSaving = true;
		this.hookSetupError = null;
		this.hookSetupStatus = null;
		this.hookSetupPendingRequest = null;
		const sent = await this.#send({
			op: 'save_hook_setup',
			id: args.id,
			request,
			revision: args.revision,
			connections: args.connections,
			enable: args.enable ?? undefined,
			replace_payload: args.replacePayload ?? undefined
		});
		if (!sent) {
			this.#activeHookSaveRequest = null;
			this.hookSetupSaving = false;
		}
		return sent;
	}

	async checkHookSetup(args: {
		id: string;
		revision: string;
		connection: HookConnectionDraft;
		url: string;
	}) {
		if (this.closed || this.hookSetupChecking) return false;
		const request = this.#nextHookSetupRequest++;
		this.#activeHookCheckRequest = request;
		this.hookSetupChecking = true;
		this.hookSetupError = null;
		this.hookSetupStatus = { kind: 'notice', text: `Testing connection to ${args.url || args.id}…` };
		const sent = await this.#send({
			op: 'check_hook_setup',
			id: args.id,
			request,
			revision: args.revision,
			connection: args.connection,
			url: args.url
		});
		if (!sent) {
			this.#activeHookCheckRequest = null;
			this.hookSetupChecking = false;
		}
		return sent;
	}

	async cancelHookCheck() {
		const request = this.#activeHookCheckRequest;
		if (request === null) return false;
		this.#activeHookCheckRequest = null;
		this.hookSetupChecking = false;
		this.hookSetupStatus = { kind: 'notice', text: 'Connection check cancelled.' };
		return this.#send({ op: 'cancel_hook_check', request });
	}

	async checkForUpdates() {
		if (this.closed || this.starting || this.updateChecking) return false;
		this.updateChecking = true;
		const sent = await this.#send({ op: 'check_updates' });
		if (!sent) this.updateChecking = false;
		return sent;
	}

	dismissUpdateBanner() {
		this.updateDismissed = true;
	}

	async openReleasePage() {
		const url = this.updateState?.url ?? readUpdatesUrl(this.info);
		if (!isHttpUrl(url)) return false;
		await this.#transport.openUrl(url);
		return true;
	}

	closeHookSetup() {
		void this.cancelHookCheck();
		this.#activeHookInspectRequest = null;
		this.#activeHookSaveRequest = null;
		this.hookSetup = null;
		this.hookSetupLoading = false;
		this.hookSetupSaving = false;
		this.hookSetupChecking = false;
		this.hookSetupPendingRequest = null;
		this.hookSetupStatus = null;
		this.hookSetupError = null;
	}
}
