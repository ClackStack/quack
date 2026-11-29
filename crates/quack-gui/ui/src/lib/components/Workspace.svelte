<script lang="ts">
	import { tick } from 'svelte';
	import { parsePlanSteps, summarizeJobs, type JobActionTarget } from '#lib/jobs';
	import { isHttpUrl, type Session } from '#lib/session.svelte';
	import type { SidebarProject } from '#lib/workspaces.svelte';
	import { theme } from '#lib/theme.svelte';
	import Header from './Header.svelte';
	import SetupPanel from './SetupPanel.svelte';
	import TrustPanel from './TrustPanel.svelte';
	import Sidebar from './Sidebar.svelte';
	import ContextRail from './ContextRail.svelte';
	import Transcript from './Transcript.svelte';
	import ApprovalCard from './ApprovalCard.svelte';
	import QuestionsCard from './QuestionsCard.svelte';
	import Composer from './Composer.svelte';
	import ModelModal from './ModelModal.svelte';
	import ContextModal from './ContextModal.svelte';
	import DiffModal from './DiffModal.svelte';
	import EgressModal from './EgressModal.svelte';
	import MemoryModal from './MemoryModal.svelte';
	import SettingsPanel from './SettingsPanel.svelte';
	import CommandPalette from './CommandPalette.svelte';
	import DoctorModal from './DoctorModal.svelte';
	import DiagnosticsModal from './DiagnosticsModal.svelte';
	import InstructionsModal from './InstructionsModal.svelte';
	import ProfileModal from './ProfileModal.svelte';
	import StatsModal from './StatsModal.svelte';
	import TasksModal from './TasksModal.svelte';
	import CompatModal from './CompatModal.svelte';
	import type { CommandUiHost, ModalKind } from '#lib/commands';

	let {
		session,
		sessions,
		projects,
		opening = false,
		openingCwd = null,
		openError = null,
		railTab = $bindable<'projects' | 'jobs'>('projects'),
		onDismissOpenError,
		onSelectProject,
		onCloseProject,
		onSelectJob,
		onReopenJob,
		onCloseJob,
		onNewTab
	}: {
		session: Session;
		sessions: Session[];
		projects: SidebarProject[];
		opening?: boolean;
		openingCwd?: string | null;
		openError?: string | null;
		railTab?: 'projects' | 'jobs';
		onDismissOpenError?: () => void;
		onSelectProject: (cwd: string) => void;
		onCloseProject: (cwd: string) => void;
		onSelectJob: (tab: number, target?: JobActionTarget) => void;
		onReopenJob: (tab: number) => void;
		onCloseJob: (tab: number) => void;
		onNewTab: () => void;
	} = $props();

	let sidebarOpen = $state(false);
	let contextCollapsed = $state(false);
	let contextDrawerOpen = $state(false);
	let windowWidth = $state(typeof window !== 'undefined' ? window.innerWidth : 1200);
	let activeModal = $state<ModalKind | 'diff' | null>(null);
	let diffTarget = $state.raw<{ path: string; job: string | null; trigger: HTMLButtonElement } | null>(null);
	let paletteOpen = $state(false);
	let memoryTarget = $state<{ scope: string; name: string; create?: boolean } | null>(null);
	let compatBannerDismissed = $state(false);
	let lastEscAt = 0;

	const compactContext = $derived(windowWidth <= 1080);
	const showContextRailSlot = $derived(!session.trust && !session.settingsOpen && !session.setupOpen);
	const contextRailOpen = $derived(
		showContextRailSlot && (compactContext ? contextDrawerOpen : !contextCollapsed)
	);
	const showContextRailDesktop = $derived(
		showContextRailSlot && !compactContext && !contextCollapsed
	);

	function toggleContextRail() {
		if (compactContext) {
			contextDrawerOpen = !contextDrawerOpen;
			if (contextDrawerOpen) sidebarOpen = false;
		} else {
			contextCollapsed = !contextCollapsed;
		}
	}

	function openMemory(target?: { scope: string; name: string; create?: boolean }) {
		memoryTarget = target ?? null;
		activeModal = 'memory';
	}

	async function copyText(text: string, label: string) {
		if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
			try {
				await navigator.clipboard.writeText(text);
			} catch {
				// Still surface status feedback if clipboard permissions fail in headless mode.
			}
		}
		session.notifyCopied(label);
	}

	const commandUiHost: CommandUiHost = $derived({
		openModal(modal: ModalKind) {
			if (awaiting || session.trust || session.setupOpen) return;
			if (modal === 'memory') openMemory();
			else activeModal = modal;
		},
		openPalette() {
			if (session.trust) return;
			paletteOpen = true;
		},
		openRewind() {
			session.requestRewind();
		},
		setTheme(mode?: string) {
			if (mode === 'light' || mode === 'dark') theme.set(mode);
			else if (mode === 'auto' || mode === 'system') theme.set('system');
			else theme.cycle();
		},
		copyText
	});
	const attentionCount = $derived(summarizeJobs(sessions).attention);

	const pendingPlanText = $derived(
		parsePlanSteps(session.plan)
			.filter((step) => step.state !== 'x')
			.map((step) => `[${step.state}] ${step.text}`)
			.join('\n')
	);
	const planReady = $derived(
		session.planReviewReady &&
			session.workMode === 'plan' &&
			!session.streaming &&
			!session.turnPending
	);
	// While a decision is on the table, the rest of the room steps back: the log,
	// the rail and the composer dim so the specimen plate holds the only full-strength ink.
	const awaiting = $derived(!!session.approval || !!session.questions || !!session.stepLimit);
	const diffFile = $derived.by(() => {
		const target = diffTarget;
		if (target && target.job === session.sessionId) {
			return session.editedFiles.find((file) => file.path === target.path);
		}
	});

	async function closeDiff() {
		activeModal = null;
		const trigger = diffTarget?.trigger;
		diffTarget = null;
		// The composer refocuses when a modal closes; return to the file instead.
		await tick();
		if (trigger?.isConnected) trigger.focus({ preventScroll: true });
	}

	$effect(() => {
		if (awaiting || session.trust || session.setupOpen) {
			activeModal = null;
			paletteOpen = false;
			contextDrawerOpen = false;
		} else if (session.settingsOpen) {
			contextDrawerOpen = false;
		}
	});

	$effect(() => {
		if (session.modelPickerAfterFork) {
			session.modelPickerAfterFork = false;
			if (!awaiting && !session.trust && !session.setupOpen) activeModal = 'model';
		}
	});

	$effect(() => {
		if (session.egressOpen) {
			session.egressOpen = false;
			if (!awaiting && !session.trust && !session.setupOpen) activeModal = 'egress';
		}
	});

	$effect(() => {
		void session.tab;
		activeModal = null;
		paletteOpen = false;
		contextDrawerOpen = false;
		diffTarget = null;
		memoryTarget = null;
		compatBannerDismissed = false;
		lastEscAt = 0;
	});

	$effect(() => {
		if (activeModal === 'diff' && !diffFile) {
			activeModal = null;
			diffTarget = null;
		}
	});

	$effect(() => {
		if (session.compatFolders.length === 0) {
			compatBannerDismissed = false;
		}
	});

	$effect(() => {
		if (session.info?.ui.theme) {
			theme.initFromSession(session.info.ui.theme);
		}
	});

	$effect(() => {
		if (typeof document === 'undefined' || !document.documentElement) return;
		const reduced = Boolean(session.info?.ui.reduced_motion);
		if (reduced) {
			document.documentElement.dataset.reducedMotion = 'true';
		} else {
			delete document.documentElement.dataset.reducedMotion;
		}
		return () => {
			delete document.documentElement.dataset.reducedMotion;
		};
	});

	function isNonComposerInput(target: EventTarget | null): boolean {
		if (!(target instanceof HTMLElement)) return false;
		return (
			target.isContentEditable ||
			target.tagName === 'INPUT' ||
			target.tagName === 'SELECT'
		);
	}

	function onWindowKeydown(event: KeyboardEvent) {
		if (activeModal === 'diff') return;
		if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
			if (session.trust) return;
			event.preventDefault();
			paletteOpen = !paletteOpen;
			return;
		}
		if (
			event.defaultPrevented ||
			event.isComposing ||
			session.trust ||
			session.setupOpen ||
			session.settingsOpen ||
			activeModal !== null ||
			paletteOpen ||
			awaiting ||
			isNonComposerInput(event.target)
		) {
			return;
		}
		// TUI parity shortcuts: Shift-Tab (Plan/Edit), Ctrl-Y (Ask/Allow), Ctrl-T (field thoughts),
		// Esc (interrupt active turn), Esc Esc (rewind checkpoint within 600ms).
		if (event.key === 'Tab' && event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey) {
			if (session.closed || session.starting) return;
			event.preventDefault();
			void session.setWorkMode(session.workMode === 'plan' ? 'edit' : 'plan');
			return;
		}
		if (
			event.ctrlKey &&
			!event.metaKey &&
			!event.altKey &&
			!event.shiftKey &&
			event.key.toLowerCase() === 'y'
		) {
			if (session.closed || session.starting) return;
			event.preventDefault();
			void session.setApprovals(session.approvals === 'allow' ? 'ask' : 'allow');
			return;
		}
		if (
			event.ctrlKey &&
			!event.metaKey &&
			!event.altKey &&
			!event.shiftKey &&
			event.key.toLowerCase() === 't'
		) {
			if (session.closed) return;
			event.preventDefault();
			session.toggleReasoning();
			return;
		}
		if (
			event.key === 'Escape' &&
			!event.ctrlKey &&
			!event.metaKey &&
			!event.altKey &&
			!event.shiftKey
		) {
			if (sidebarOpen || contextDrawerOpen) {
				event.preventDefault();
				sidebarOpen = false;
				contextDrawerOpen = false;
				return;
			}
			if (session.streaming || session.turnPending) {
				lastEscAt = 0;
				event.preventDefault();
				void session.interrupt();
				return;
			}
			if (session.closed || session.starting) return;
			const now = Date.now();
			if (now - lastEscAt <= 600) {
				lastEscAt = 0;
				event.preventDefault();
				session.requestRewind();
			} else {
				lastEscAt = now;
			}
		}
	}
</script>

<svelte:window bind:innerWidth={windowWidth} onkeydown={onWindowKeydown} />

<div class={['workspace', { awaiting }]}>
	{#if sidebarOpen}
		<button
			type="button"
			class="drawer-scrim left-scrim"
			aria-label="Close projects drawer"
			onclick={() => (sidebarOpen = false)}
		></button>
	{/if}
	<div id="workspace-sidebar" class={['sidebar', { open: sidebarOpen }]}>
		<Sidebar
			{session}
			{sessions}
			{projects}
			{opening}
			{openingCwd}
			bind:railTab
			onSelectProject={(cwd) => {
				sidebarOpen = false;
				onSelectProject(cwd);
			}}
			{onCloseProject}
			onSelectJob={(tab, target) => {
				sidebarOpen = false;
				onSelectJob(tab, target);
			}}
			onInterruptJob={(tab) => void sessions.find((s) => s.tab === tab)?.interrupt()}
			onDismissIssue={(tab) => sessions.find((s) => s.tab === tab)?.dismissIssue()}
			{onReopenJob}
			{onCloseJob}
			{onNewTab}
		/>
	</div>
	<div class="pane">
		<Header
			{session}
			{sidebarOpen}
			{contextRailOpen}
			showContextToggle={showContextRailSlot}
			{attentionCount}
			onToggleSidebar={() => {
				sidebarOpen = !sidebarOpen;
				if (sidebarOpen) contextDrawerOpen = false;
			}}
			onToggleContextRail={toggleContextRail}
			onOpenEgress={() => (activeModal = 'egress')}
			onOpenMemory={() => openMemory()}
			onOpenDiagnostics={() => {
				void session.refreshLsp();
				void session.refreshLspDiagnostics();
				activeModal = 'diagnostics';
			}}
			onOpenPalette={() => (paletteOpen = true)}
		/>
		<div class={['workspace-body', { 'with-context': showContextRailDesktop }]}>
			<main>
			{#if session.actionError || openError}
				<div class="action-error" role="alert">
					<span>{session.actionError ?? openError}</span><button
						class="btn"
						onclick={() => {
							session.dismissIssue();
							onDismissOpenError?.();
						}}>Dismiss</button
					>
				</div>
			{/if}
			{#if session.updateState?.updateAvailable && !session.updateDismissed}
				<div class="update-banner" role="status">
					<span class="pill pill-info">Update</span>
					<span class="update-banner-text">
						quack <strong>{session.updateState.latest}</strong> is available (running
						<code>{session.updateState.current}</code>).
					</span>
					<div class="update-banner-actions">
						{#if isHttpUrl(session.updateState.url)}
							<button
								type="button"
								class="btn"
								onclick={() => void session.openReleasePage()}
							>
								Open release
							</button>
						{/if}
						<button
							type="button"
							class="btn"
							onclick={() => session.openSettings('setup')}
						>
							Settings
						</button>
						<button
							type="button"
							class="btn"
							onclick={() => session.dismissUpdateBanner()}
						>
							Dismiss
						</button>
					</div>
				</div>
			{/if}
			{#if session.compatFolders.length > 0 && !compatBannerDismissed}
				<div class="update-banner" role="status">
					<span class="pill pill-info">Compat</span>
					<span class="update-banner-text">
						Found <strong>{session.compatFolders.length}</strong> other-agent
						{session.compatFolders.length === 1 ? 'folder' : 'folders'} with skills or commands.
					</span>
					<div class="update-banner-actions">
						<button
							type="button"
							class="btn"
							onclick={() => (activeModal = 'compat')}
						>
							Review &amp; import
						</button>
						<button
							type="button"
							class="btn"
							onclick={() => (compatBannerDismissed = true)}
						>
							Dismiss
						</button>
					</div>
				</div>
			{/if}
			{#if session.trust}
				<TrustPanel {session} />
			{:else if session.settingsOpen}
				{#key session.tab}<SettingsPanel {session} onOpenModels={() => (activeModal = 'model')} />{/key}
			{:else if session.setupOpen}
				{#key session.tab}<SetupPanel {session} />{/key}
			{:else}
				<Transcript {session} onOpenTasks={() => (activeModal = 'tasks')} />
				{#if planReady}
					<div class="plan-bar">
						<span class="pill pill-live">Plan ready</span>
						<p>{pendingPlanText || 'Review the plan above before implementing.'}</p>
						<div class="grow"></div>
						<button class="btn btn-primary" onclick={() => session.acceptPlan()}>
							Carry out the plan
						</button>
						<button class="btn" onclick={() => session.acceptPlan(true)}>
							Carry out (fresh context)
						</button>
						<button class="btn" onclick={() => session.setWorkMode('edit')}>Back to Edit</button>
					</div>
				{/if}
				{#if session.approval || session.questions || session.stepLimit}
					<div class="decision-slot">
						{#if session.approval}
							<ApprovalCard
								approval={session.approval}
								busy={session.sending}
								onAnswer={(d, feedback, scope) => void session.answerApproval(d, feedback, scope)}
							/>
						{/if}
						{#if session.questions}
							{#key session.questions.callId}
								<QuestionsCard
									questions={session.questions.questions}
									busy={session.sending}
									onAnswer={(a) => void session.answerQuestions(a)}
								/>
							{/key}
						{/if}
						{#if !session.approval && !session.questions && session.stepLimit}
							<section class="step-plate" aria-label="Step limit pause">
								<div class="step-head">
									<span class="step-kicker">Step limit</span>
									<h3>Paused after {session.stepLimit.limit} model steps (turn {session.stepLimit.turn})</h3>
								</div>
								<p class="step-body">
									The agent hit its step budget for this turn. Review the transcript above before letting it continue.
								</p>
								<div class="step-actions">
									<button
										type="button"
										class="btn"
										disabled={session.sending}
										onclick={() => void session.continueTurn(false)}
									>
										Stop here
									</button>
									<button
										type="button"
										class="btn btn-primary"
										disabled={session.sending}
										onclick={() => void session.continueTurn(true)}
									>
										Keep going
									</button>
								</div>
							</section>
						{/if}
					</div>
				{/if}
				<Composer
					{session}
					modalOpen={activeModal !== null || paletteOpen}
					{commandUiHost}
					onOpenModels={() => (activeModal = 'model')}
					onOpenContext={() => (activeModal = 'context')}
				/>
			{/if}
			</main>
			{#if showContextRailSlot}
				{#if compactContext && contextDrawerOpen}
					<button
						type="button"
						class="drawer-scrim right-scrim"
						aria-label="Close chat context drawer"
						onclick={() => (contextDrawerOpen = false)}
					></button>
				{/if}
				<div
					id="workspace-context"
					class={[
						'context-sidebar',
						{
							collapsed: !compactContext && contextCollapsed,
							open: compactContext && contextDrawerOpen
						}
					]}
				>
					<ContextRail
						{session}
						onOpenDiff={(path, trigger) => {
							if (awaiting || session.trust || session.setupOpen) return;
							contextDrawerOpen = false;
							diffTarget = { path, job: session.sessionId, trigger };
							activeModal = 'diff';
						}}
						onOpenMemory={(target) => {
							contextDrawerOpen = false;
							openMemory(target);
						}}
						onOpenDiagnostics={() => {
							contextDrawerOpen = false;
							void session.refreshLsp();
							void session.refreshLspDiagnostics();
							activeModal = 'diagnostics';
						}}
						onOpenStats={() => {
							contextDrawerOpen = false;
							void session.refreshStats();
							activeModal = 'stats';
						}}
						onOpenTasks={() => {
							contextDrawerOpen = false;
							activeModal = 'tasks';
						}}
						onOpenCompat={() => {
							contextDrawerOpen = false;
							activeModal = 'compat';
						}}
					/>
				</div>
			{/if}
		</div>
	</div>
</div>

{#if activeModal === 'model'}
	<ModelModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'context'}
	<ContextModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'diff' && diffFile}
	<DiffModal
		file={diffFile}
		closed={session.closed}
		onFileAction={async (openFile) => {
			return (await session.revealFile(diffFile.path, openFile)) ?? null;
		}}
		onClose={() => void closeDiff()}
	/>
{:else if activeModal === 'egress'}
	<EgressModal
		{session}
		onClose={() => (activeModal = null)}
		onOpenSettings={() => {
			activeModal = null;
			session.openSettings('network');
		}}
	/>
{:else if activeModal === 'memory'}
	<MemoryModal
		{session}
		initialTarget={memoryTarget}
		onClose={() => {
			activeModal = null;
			memoryTarget = null;
		}}
		onOpenSettings={() => {
			activeModal = null;
			memoryTarget = null;
			session.openSettings('paths');
		}}
	/>
{:else if activeModal === 'doctor'}
	<DoctorModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'diagnostics'}
	<DiagnosticsModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'instructions'}
	<InstructionsModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'profiles'}
	<ProfileModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'stats'}
	<StatsModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'tasks'}
	<TasksModal {session} onClose={() => (activeModal = null)} />
{:else if activeModal === 'compat'}
	<CompatModal {session} onClose={() => (activeModal = null)} />
{/if}

{#if session.copyToast}
	<div class="copy-toast" role="status" aria-live="polite">
		<span class="toast-dot" aria-hidden="true"></span>
		<span>{session.copyToast}</span>
	</div>
{/if}

{#if paletteOpen}
	<CommandPalette
		{session}
		{sessions}
		uiHost={commandUiHost}
		onClose={() => (paletteOpen = false)}
		onSelectJob={(tab) => onSelectJob(tab)}
	/>
{/if}

<style>
	.workspace {
		position: fixed;
		inset: 0;
		width: 100%;
		height: 100%;
		display: grid;
		/* The left rail runs the full height of the window; the header and the
		   waterline span the active workspace pane (chat + right context rail). */
		grid-template-columns: var(--sidebar-w) minmax(0, 1fr);
		grid-template-rows: minmax(0, 1fr);
		overflow: hidden;
	}

	.action-error {
		flex: none;
		display: flex;
		align-items: center;
		gap: 16px;
		padding: 12px 24px;
		color: var(--fail);
		background: var(--fail-soft);
		overflow-wrap: anywhere;
	}
	.action-error span {
		flex: 1;
	}
	.update-banner {
		flex: none;
		display: flex;
		align-items: center;
		gap: 10px;
		flex-wrap: wrap;
		padding: 8px 24px;
		border-bottom: 1px solid var(--rule);
		background: var(--sky-soft);
		color: var(--sky-ink);
		font-size: 0.8125rem;
	}
	.pill-info {
		background: var(--bg-raised);
		border: 1px solid var(--sky);
		color: var(--sky-ink);
	}
	.update-banner-text {
		flex: 1 1 220px;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.update-banner-actions {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: none;
	}
	.update-banner-actions .btn {
		padding: 3px 10px;
		min-height: 1.625rem;
		font-size: 0.75rem;
	}

	.sidebar {
		min-width: 0;
		min-height: 0;
		height: 100%;
		display: grid;
		grid-template-rows: minmax(0, 1fr);
		overflow: hidden;
	}

	.pane {
		min-width: 0;
		min-height: 0;
		height: 100%;
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		grid-template-rows: auto auto minmax(0, 1fr);
		overflow: hidden;
	}

	.workspace-body {
		position: relative;
		min-width: 0;
		min-height: 0;
		height: 100%;
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		grid-template-rows: minmax(0, 1fr);
		overflow: hidden;
	}

	.workspace-body.with-context {
		grid-template-columns: minmax(0, 1fr) var(--context-w);
	}

	main {
		display: flex;
		flex-direction: column;
		min-height: 0;
		min-width: 0;
		overflow: hidden;
	}

	.context-sidebar {
		min-width: 0;
		min-height: 0;
		height: 100%;
		display: grid;
		grid-template-rows: minmax(0, 1fr);
		overflow: hidden;
	}

	.context-sidebar.collapsed {
		display: none;
	}

	.drawer-scrim {
		display: none;
	}

	.decision-slot {
		flex: 0 1 auto;
		min-height: 0;
		max-height: 55%;
		padding-top: 4px;
		overflow-y: auto;
		overscroll-behavior: contain;
	}

	/* Decision focus: everything but the plate on the table steps back. */
	.awaiting :global(.transcript),
	.awaiting :global(.composer),
	.awaiting :global(.rail),
	.awaiting :global(.context-rail),
	.awaiting :global(header),
	.plan-bar {
		transition:
			opacity 220ms ease-out,
			filter 220ms ease-out;
	}

	.awaiting :global(.transcript),
	.awaiting :global(.composer),
	.awaiting :global(.rail),
	.awaiting :global(.context-rail),
	.awaiting :global(header) {
		opacity: 0.55;
		filter: saturate(0.6);
	}

	.plan-bar {
		flex: none;
		display: flex;
		align-items: center;
		gap: var(--sp-md);
		padding: 10px 16px;
		border-top: 1px solid var(--duck-line);
		background: var(--duck-soft);
		animation: bar-rise 220ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	.awaiting .plan-bar {
		opacity: 0.55;
		filter: saturate(0.6);
	}

	.plan-bar p {
		margin: 0;
		font-family: var(--font-serif);
		font-size: 0.8125rem;
		white-space: pre-wrap;
		color: var(--duck-ink);
		display: -webkit-box;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		-webkit-box-orient: vertical;
		overflow: hidden;
	}

	.grow {
		flex: 1;
	}

	.step-plate {
		margin: 0 auto 10px;
		max-width: min(760px, calc(100% - 32px));
		padding: 14px 18px;
		border: 1px solid var(--duck-line);
		border-left: 4px solid var(--duck);
		border-radius: var(--r-lg);
		background: var(--bg-raised);
		box-shadow: var(--shadow-card);
		display: flex;
		flex-direction: column;
		gap: 10px;
		animation: bar-rise 220ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	@keyframes bar-rise {
		from {
			opacity: 0;
			transform: translateY(8px);
		}
		to {
			opacity: 1;
			transform: translateY(0);
		}
	}

	.step-head {
		display: flex;
		align-items: center;
		gap: 10px;
		flex-wrap: wrap;
	}

	.step-kicker {
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		font-weight: 700;
		text-transform: uppercase;
		letter-spacing: 0.08em;
		padding: 2px 7px;
		border-radius: 999px;
		background: var(--duck-soft);
		color: var(--duck-ink);
		border: 1px solid var(--duck-line);
	}

	.step-head h3 {
		margin: 0;
		font-family: var(--font-serif);
		font-size: 0.9375rem;
		color: var(--ink);
	}

	.step-body {
		margin: 0;
		font-size: 0.8125rem;
		color: var(--ink-2);
	}

	.step-actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}

	.copy-toast {
		position: fixed;
		right: 22px;
		bottom: 22px;
		z-index: 80;
		display: inline-flex;
		align-items: center;
		gap: 8px;
		padding: 7px 14px;
		border-radius: 999px;
		border: 1px solid var(--plate-line);
		background: var(--bg-raised);
		color: var(--ink);
		font-family: var(--font-mono);
		font-size: 0.75rem;
		font-weight: 500;
		box-shadow: var(--shadow-pop);
		pointer-events: none;
		animation: toast-in 170ms cubic-bezier(0.22, 1, 0.36, 1) both;
	}

	.toast-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ok);
	}

	@keyframes toast-in {
		from {
			opacity: 0;
			transform: translateY(8px) scale(0.96);
		}
		to {
			opacity: 1;
			transform: translateY(0) scale(1);
		}
	}

	@media (max-width: 1080px) {
		.workspace-body.with-context {
			grid-template-columns: minmax(0, 1fr);
		}
		.context-sidebar {
			display: none;
		}
		.context-sidebar.open {
			display: grid;
			position: absolute;
			inset: 0 0 0 auto;
			width: var(--context-w);
			max-width: 86vw;
			z-index: 20;
			box-shadow: var(--shadow-pop);
		}
		.right-scrim {
			display: block;
			position: absolute;
			inset: 0;
			background: var(--scrim);
			z-index: 15;
		}
	}

	@media (max-width: 900px) {
		.workspace {
			grid-template-columns: minmax(0, 1fr);
		}
		.sidebar {
			display: none;
		}
		.sidebar.open {
			display: grid;
			position: absolute;
			inset: 0 auto 0 0;
			width: var(--sidebar-w);
			max-width: 86vw;
			z-index: 25;
			box-shadow: var(--shadow-pop);
		}
		.left-scrim {
			display: block;
			position: absolute;
			inset: 0;
			background: var(--scrim);
			z-index: 22;
		}
	}
</style>
